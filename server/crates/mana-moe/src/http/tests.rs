use super::*;
use mana_core::{atomic_json, read_json};
use reqwest::Client;
use std::{fs, path::PathBuf};

const TOKEN: &str = "api-private-token";

struct Server {
    app: App,
    base: String,
    client: Client,
    dir: PathBuf,
    task: tokio::task::JoinHandle<()>,
}

impl Drop for Server {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl Server {
    async fn start() -> Self {
        Self::with_topic("private-topic").await
    }

    async fn with_topic(topic: &str) -> Self {
        let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../../.local/tests")
            .join(format!("http-{}", getrandom::u64().unwrap()));
        let config = json!({
            "server":{"token":TOKEN},
            "ntfy":{"mode":"off","topic":topic,"token":"ntfy-private-token"},
            "relay":{"token":"relay-private-token"},
            "rules":{}
        });
        atomic_json(&dir.join("config.json"), &config).unwrap();
        let app = App::new(config, dir.clone());
        let api = router(app.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}/api/v1", listener.local_addr().unwrap());
        let task = tokio::spawn(async move {
            axum::serve(listener, api.into_make_service_with_connect_info::<Peer>())
                .await
                .unwrap()
        });
        let client = Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(5))
            .build()
            .unwrap();
        Self {
            app,
            base,
            client,
            dir,
            task,
        }
    }

    async fn request(&self, method: &str, path: &str, body: Value, expected: u16) -> Value {
        let response = self
            .client
            .request(method.parse().unwrap(), format!("{}{path}", self.base))
            .bearer_auth(TOKEN)
            .json(&body)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), expected, "{method} {path}");
        assert_eq!(response.headers()["cache-control"], "no-store");
        let raw = response.text().await.unwrap();
        for secret in [
            TOKEN,
            "private-topic",
            "ntfy-private-token",
            "relay-private-token",
        ] {
            assert!(!raw.contains(secret));
        }
        serde_json::from_str(&raw).unwrap()
    }

    async fn get(&self, path: &str) -> Value {
        self.request("GET", path, Value::Null, 200).await
    }

    async fn exchange(&self, code: &str) -> (u16, Value) {
        let response = self
            .client
            .post(format!("{}/pairing/exchange", self.base))
            .json(&json!({"code":code}))
            .send()
            .await
            .unwrap();
        assert_eq!(response.headers()["cache-control"], "no-store");
        (response.status().as_u16(), response.json().await.unwrap())
    }
}

#[tokio::test]
async fn pairing_exchange_redeems_once_and_keeps_other_responses_filtered() {
    let srv = Server::start().await;
    let (code, _) = srv.app.issue_pairing_code(now()).unwrap();
    let denied = (401, json!({"error":"unauthorized"}));
    assert_eq!(srv.exchange(&format!("{code} ")).await, denied);
    assert_eq!(
        srv.exchange(&code).await,
        (
            200,
            json!({"ok":true,"token":TOKEN,"name":pairing::pc_name()})
        )
    );
    assert_eq!(srv.exchange(&code).await, denied);
    let (expired, _) = srv.app.issue_pairing_code(now() - 300).unwrap();
    assert_eq!(srv.exchange(&expired).await, denied);
    assert_eq!(srv.exchange(TOKEN).await, denied);

    // Seed a sensitive response directly, bypassing the normal ingest input filter.
    srv.app
        .notifier
        .persist(&[json!({"message":TOKEN})], now())
        .unwrap();
    assert!(contains_secret(&srv.app.config(), &srv.app.snapshot()));
    for path in ["/snapshot", "/events"] {
        assert_eq!(srv.request("GET", path, Value::Null, 500).await, json!({}));
    }
}

#[tokio::test]
async fn simultaneous_pairing_requests_have_exactly_one_winner() {
    let srv = Server::start().await;
    let (code, _) = srv.app.issue_pairing_code(now()).unwrap();
    let (a, b) = tokio::join!(srv.exchange(&code), srv.exchange(&code));
    let (success, failure) = if a.0 == 200 { (a, b) } else { (b, a) };
    assert_eq!(success.0, 200);
    assert_eq!(success.1["token"], TOKEN);
    assert_eq!(failure, (401, json!({"error":"unauthorized"})));
}

#[cfg(windows)]
#[tokio::test]
async fn token_rotation_revokes_all_codes_and_new_exchange_only_returns_shared_remote() {
    let srv = Server::start().await;
    let old = srv.app.issue_pairing_code(now()).unwrap().0;
    let another = srv.app.issue_pairing_code(now()).unwrap().0;
    crate::desktop::dispatch(&srv.app, "regenerate_token", &json!({}))
        .await
        .unwrap();
    for code in [old, another] {
        assert_eq!(
            srv.exchange(&code).await,
            (401, json!({"error":"unauthorized"}))
        );
    }
    let previous = srv.app.config();
    let mut next = previous.clone();
    next["relay"] = json!({"enabled":true, "url":"https://relay.example.org/base/", "token":""});
    srv.app.commit(&previous, next).unwrap();
    let fresh = srv.app.issue_pairing_code(now()).unwrap().0;
    assert_eq!(
        srv.exchange(&fresh).await,
        (
            200,
            json!({
                "ok":true, "name":pairing::pc_name(), "token":previous["server"]["token"],
                "remote":"https://relay.example.org/base"
            })
        )
    );
}

#[tokio::test]
async fn pairing_exchange_checks_json_and_limits_bytes_before_spending_code() {
    let srv = Server::start().await;
    let (code, _) = srv.app.issue_pairing_code(now()).unwrap();
    let mut valid = json!({"code":code}).to_string();
    valid.push_str(&" ".repeat(PAIRING_BODY_LIMIT - valid.len()));
    for body in [
        "{".to_owned(),
        "[]".to_owned(),
        "{}".to_owned(),
        json!({"code":42}).to_string(),
        format!("{valid} "),
        valid.clone(),
    ] {
        let response = srv
            .client
            .post(format!("{}/pairing/exchange", srv.base))
            .body(body.clone())
            .send()
            .await
            .unwrap();
        if body == valid {
            assert_eq!(response.status(), 200);
        } else {
            assert_eq!(response.status(), 400);
            assert_eq!(
                response.json::<Value>().await.unwrap(),
                json!({"error":"invalid request"})
            );
        }
    }
}

#[tokio::test]
async fn pairing_failures_are_rate_limited_by_peer_before_consuming_a_valid_code() {
    let srv = Server::start().await;
    let (code, _) = srv.app.issue_pairing_code(now()).unwrap();
    for i in 0..=MAX_FAILURES {
        let response = srv
            .client
            .post(format!("{}/pairing/exchange", srv.base))
            .header("X-Forwarded-For", format!("192.0.2.{i}"))
            .json(&json!({"code":"A".repeat(43)}))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), if i == MAX_FAILURES { 429 } else { 401 });
    }
    assert_eq!(
        srv.exchange(&code).await,
        (429, json!({"error":"too many requests"}))
    );
    srv.request("GET", "/settings", Value::Null, 429).await;
    assert_eq!(srv.get("/health").await["ok"], true);
    assert!(srv.app.exchange_pairing_code(&code, now()));
}

#[test]
fn only_values_and_dynamic_quota_names_are_scanned_for_tokens() {
    let config = json!({"server":{"token":"api"},"relay":{"token":"relay"},"ntfy":{"topic":"quota","token":"ntfy"}});
    assert!(!contains_secret(
        &config,
        &json!({"api":1,"relay":{},"ntfy_mode":"off","quota":{}})
    ));
    for token in ["api", "relay", "ntfy"] {
        assert!(contains_secret(
            &config,
            &json!([{"value":format!("prefix-{token}-suffix")}])
        ));
        assert!(contains_secret(
            &config,
            &json!({"quota":{(format!("bucket-{token}")):{}}})
        ));
    }
    let config = json!({"ntfy":{"topic":"private-topic"}});
    assert!(contains_secret(
        &config,
        &json!({"title":"leaked private-topic!"})
    ));
}

#[tokio::test]
async fn ordinary_topics_never_block_the_snapshot() {
    for topic in ["codex", "quota", "ok"] {
        let srv = Server::with_topic(topic).await;
        srv.request(
            "POST",
            "/antigravity/ingest",
            json!({"product":"antigravity","quota":{}}),
            200,
        )
        .await;
        srv.request("POST", "/antigravity/ingest",
            json!({"source":"manual","ai_credits_remaining":10,"buckets":[{"bucket_id":"codex","remaining_percent":50}]}),200).await;
        let snapshot = srv.get("/snapshot").await;
        assert_eq!(
            snapshot["credits"]["antigravity_ai_credits"]["status"],
            "ok"
        );
        assert_eq!(snapshot["quotas"][0]["id"], "antigravity:codex");
    }
}

#[tokio::test]
async fn only_health_and_post_pairing_exchange_are_public() {
    let srv = Server::start().await;
    let body: Value = srv
        .client
        .get(format!("{}/health", srv.base))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(body["app"], "mana-moe-daemon");
    for (method, path) in [
        ("GET", "/pairing/exchange"),
        ("GET", "/snapshot"),
        ("GET", "/events"),
        ("GET", "/settings"),
        ("PATCH", "/settings"),
        ("POST", "/antigravity/ingest"),
        ("POST", "/client/heartbeat"),
        ("POST", "/test-push"),
    ] {
        for token in [None, Some("wrong-token")] {
            let mut req = srv
                .client
                .request(method.parse().unwrap(), format!("{}{path}", srv.base));
            if let Some(t) = token {
                req = req.bearer_auth(t);
            }
            assert_eq!(req.send().await.unwrap().status(), 401);
        }
        // A valid Bearer resets the peer's failure count between route checks.
        assert_eq!(srv.get("/snapshot").await["schema_version"], 1);
    }
    srv.request("GET", "/pairing/exchange", Value::Null, 404)
        .await;
    srv.request("GET", "/other", Value::Null, 404).await;
}

#[tokio::test]
async fn repeated_failures_throttled_without_trusting_forwarded_addresses() {
    let srv = Server::start().await;
    for i in 0..=MAX_FAILURES {
        let response = srv
            .client
            .get(format!("{}/settings", srv.base))
            .header("X-Forwarded-For", format!("192.0.2.{i}"))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), if i == MAX_FAILURES { 429 } else { 401 });
    }
    assert_eq!(srv.get("/health").await["ok"], true);
}

#[tokio::test]
async fn settings_are_safe_atomic_and_reject_invalid_input() {
    let srv = Server::start().await;
    assert_eq!(srv.get("/settings").await["ntfy"]["topic_configured"], true);
    let patch = json!({"ntfy":{"mode":"fallback"},"rules":{"low_quota_threshold_percent":15}});
    let settings = srv.request("PATCH", "/settings", patch, 200).await;
    assert_eq!(settings["ntfy"]["mode"], "fallback");
    let path = srv.dir.join("config.json");
    let saved = read_json(&path).unwrap();
    assert_eq!(saved["rules"]["low_quota_threshold_percent"], 15);
    assert_eq!(saved["server"]["token"], TOKEN);
    let before = fs::read(&path).unwrap();
    for patch in [
        json!({"ntfy":{"token":"fake"}}),
        json!({"rules":{"quiet_hours":{"secret":"demo"}}}),
        json!({"rules":{"excluded_windows":[TOKEN]}}),
        json!({"rules":{"excluded_windows":["relay-private-token"]}}),
        json!([]),
    ] {
        srv.request("PATCH", "/settings", patch, 400).await;
    }
    assert_eq!(fs::read(path).unwrap(), before);
    assert_eq!(srv.get("/settings").await, settings);
}

#[tokio::test]
async fn manual_ingest_and_partial_update_apply_patched_rules() {
    let srv = Server::start().await;
    let payload = json!({"source":"manual","plan_tier":"Pro","use_g1_credits":false,
    "ai_credits_remaining":42,"buckets":[
        {"bucket_id":"gemini-5h","label":"Gemini 5h","group":"Gemini","duration_minutes":300,
            "remaining_percent":90,"resets_at":1800000000},
        {"bucket_id":"gemini-weekly","remaining_percent":80}
    ]});
    let reply = srv
        .request("POST", "/antigravity/ingest", payload, 200)
        .await;
    assert_eq!(reply["updated_buckets"], 2);
    let snapshot = srv.get("/snapshot").await;
    assert_eq!(
        snapshot["credits"]["antigravity_ai_credits"]["remaining_amount"].as_f64(),
        Some(42.0)
    );
    assert_eq!(
        snapshot["quotas"][0]["remaining_percent"].as_f64(),
        Some(90.0)
    );
    srv.request(
        "PATCH",
        "/settings",
        json!({"rules":{"quota_drop_step_percent":1}}),
        200,
    )
    .await;
    let partial =
        json!({"source":"manual","buckets":[{"bucket_id":"gemini-5h","remaining_percent":88}]});
    let reply = srv
        .request("POST", "/antigravity/ingest", partial, 200)
        .await;
    assert_eq!(reply["updated_buckets"], 1);
    let events = srv.get("/events").await;
    assert_eq!(events["events"].as_array().unwrap().len(), 1);
    assert_eq!(events["events"][0]["kind"], "drop");
}

#[tokio::test]
async fn ingest_rejects_nested_secrets_and_oversized_body() {
    let srv = Server::start().await;
    for key in ["label", "group", "bucket_id"] {
        let mut bucket = json!({"bucket_id":"gemini-5h","remaining_percent":75});
        bucket[key] = TOKEN.into();
        srv.request(
            "POST",
            "/antigravity/ingest",
            json!({"source":"manual","buckets":[bucket]}),
            400,
        )
        .await;
    }
    for bad in [
        json!({"source":"manual","buckets":[],"plan_tier":"ntfy-private-token"}),
        json!({"source":"manual","buckets":[],"private-topic":true}),
        json!({"source":"manual","buckets":[],"extra":"x".repeat(BODY_LIMIT)}),
        json!({"product":"unknown"}),
    ] {
        srv.request("POST", "/antigravity/ingest", bad, 400).await;
    }
    assert_eq!(srv.get("/snapshot").await["quotas"], json!([]));
}

#[tokio::test]
async fn heartbeat_push_and_event_filters() {
    let srv = Server::start().await;
    let heartbeat = srv
        .request(
            "POST",
            "/client/heartbeat",
            json!({"client_id":"android-primary"}),
            200,
        )
        .await;
    assert_eq!(heartbeat["ok"], true);
    srv.request(
        "POST",
        "/client/heartbeat",
        json!({"client_id":"bad id"}),
        400,
    )
    .await;
    srv.request("POST", "/test-push", json!({"channel":"invalid"}), 400)
        .await;
    let event = srv
        .request("POST", "/test-push", json!({"channel":"event"}), 200)
        .await;
    assert_eq!(event["ntfy_sent"], false);
    let events = srv.get("/events?since=0&limit=1").await;
    assert_eq!(events["events"][0]["event_id"], event["event_id"]);
    assert_eq!(
        srv.get("/events?since=9999999999").await["events"],
        json!([])
    );
    for path in ["/events?limit=201", "/events?since=-1", "/events?limit=x"] {
        srv.request("GET", path, Value::Null, 400).await;
    }
}
