use super::*;
use axum::routing::post;
use tokio::net::TcpListener;

fn directory() -> PathBuf {
    std::env::temp_dir().join(format!("mana-relay-{}", getrandom::u64().unwrap()))
}

#[test]
fn python_protocol_and_saved_state() {
    let trace: Value = serde_json::from_str(include_str!("../../../fixtures/relay.json")).unwrap();
    let mut state = State::new(json!({}), true);
    for step in trace["steps"].as_array().unwrap() {
        let path = step["path"].as_str().unwrap();
        let now = step["now"].as_i64().unwrap();
        if step["body"].is_null() {
            assert_eq!(
                state.get(path, 1749999999, 2, now).unwrap(),
                step["reply"],
                "{path}"
            );
        } else {
            let reply = state.post(path, &step["body"], now).unwrap();
            assert_eq!(reply.body, step["reply"], "{path}");
            let ids: Vec<_> = reply.events.iter().map(|e| &e["event_id"]).collect();
            assert_eq!(json!(ids), step["dispatch"]);
        }
    }
    assert_eq!(state.persisted(), trace["saved"]);
    let dir = directory();
    let file = dir.join("relay-state.json");
    atomic_json(&file, &trace["saved"]).unwrap();
    let relay = Relay::open(&dir, "fixture", Fcm::load(&dir.join("absent"))).unwrap();
    let saved = relay.state.lock().unwrap().persisted();
    assert_eq!(saved, trace["saved"]);
    assert_eq!(
        active_tokens(&saved["fcm_tokens"]),
        ["fixture_token_1234567890"]
    );
    std::fs::remove_dir_all(dir).unwrap();
}

async fn serve(app: Router) -> (String, tokio::task::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let task = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (url, task)
}

async fn api(
    client: &reqwest::Client,
    url: &str,
    path: &str,
    token: &str,
    body: Option<Value>,
    status: u16,
) -> Value {
    let endpoint = format!("{url}/api/v1/{path}");
    let mut request = match body {
        Some(payload) => client.post(endpoint).json(&payload),
        None => client.get(endpoint),
    };
    if !token.is_empty() {
        request = request.bearer_auth(token);
    }
    let response = request.send().await.unwrap();
    assert_eq!(response.status(), status, "{path}");
    assert_eq!(response.headers()["cache-control"], "no-store");
    response.json().await.unwrap()
}

#[tokio::test]
async fn invalid_settings_patches_leave_settings_and_queue_unchanged() {
    let dir = directory();
    let (url, task) = serve(router(&dir, "fixture", &dir.join("absent")).unwrap()).await;
    let http = reqwest::Client::builder().no_proxy().build().unwrap();
    let before = api(&http, &url, "settings", "fixture", None, 200).await;
    for patch in [
        json!({"ntfy":{"mode":"invalid"}}),
        json!({"ntfy":{"token":"secret"}}),
        json!({"rules":{"quota_drop_step_percent":999}}),
        json!({"unknown":{}}),
    ] {
        let response = http
            .patch(format!("{url}/api/v1/settings"))
            .bearer_auth("fixture")
            .json(&patch)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 400, "{patch}");
        assert_eq!(
            api(&http, &url, "settings", "fixture", None, 200).await,
            before
        );
    }
    let push = api(&http, &url, "relay/push", "fixture", Some(json!({})), 200).await;
    assert_eq!(push["pending_commands"], json!([]));
    task.abort();
    std::fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn rotation_requires_current_bearer_and_strict_token() {
    let dir = directory();
    let (url, task) = serve(router(&dir, "fixture", &dir.join("absent")).unwrap()).await;
    let http = reqwest::Client::builder().no_proxy().build().unwrap();
    let new = "!".repeat(16);
    for old in ["", "invalid"] {
        let body = Some(json!({"token": new}));
        let reply = api(&http, &url, "relay/token", old, body, 401).await;
        assert_eq!(reply, json!({"error":"unauthorized"}));
    }
    for invalid in [
        json!([]),
        json!({}),
        json!({"token":null}),
        json!({"token":42}),
        json!({"token":"x".repeat(15)}),
        json!({"token":"x".repeat(257)}),
        json!({"token":format!(" {new}")}),
        json!({"token":format!("{new} ")}),
        json!({"token":format!("{new}\n")}),
        json!({"token":format!("{new}中")}),
    ] {
        let reply = api(&http, &url, "relay/token", "fixture", Some(invalid), 400).await;
        assert_eq!(reply, json!({"error":"invalid request"}));
    }
    api(&http, &url, "snapshot", "fixture", None, 200).await;
    assert!(!dir.join("relay-state.json").exists());
    let max = "~".repeat(256);
    for (old, token) in [("fixture", &new), (&new, &max), (&max, &max)] {
        let reply = api(
            &http,
            &url,
            "relay/token",
            old,
            Some(json!({"token":token})),
            200,
        )
        .await;
        assert_eq!(reply["ok"], true);
        assert!(reply["server_time"].is_i64());
        assert_eq!(reply["persisted"], "state");
        assert_eq!(reply.as_object().unwrap().len(), 3);
    }
    task.abort();
    std::fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn rotation_migrates_override_to_config_and_survives_restart() {
    let dir = directory();
    let path = dir.join("config.json");
    let file = dir.join("relay-state.json");
    let start =
        |token: &str| router_with_config(&dir, token, &dir.join("absent"), Some(&path)).unwrap();
    let http = reqwest::Client::builder().no_proxy().build().unwrap();
    let (url, task) = serve(start("fixture")).await;
    // Missing config forces state fallback. Once writable, migrate to config.
    let old = "a".repeat(32);
    let new = "b".repeat(32);
    let body = Some(json!({"token":old}));
    let reply = api(&http, &url, "relay/token", "fixture", body, 200).await;
    assert_eq!(reply["persisted"], "state");
    assert_eq!(read_json(&file).unwrap()["auth_override"]["token"], old);
    atomic_json(&path, &json!({"token":"fixture","host":"localhost"})).unwrap();
    let body = Some(json!({"token":new}));
    let reply = api(&http, &url, "relay/token", &old, body, 200).await;
    assert_eq!(reply["persisted"], "config");
    let config = read_json(&path).unwrap();
    assert_eq!(config, json!({"token":new,"host":"localhost"}));
    assert!(read_json(&file).unwrap().get("auth_override").is_none());
    api(&http, &url, "settings", &old, None, 401).await;
    api(&http, &url, "settings", &new, None, 200).await;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        for p in [&file, &path] {
            assert_eq!(p.metadata().unwrap().permissions().mode() & 0o077, 0);
        }
    }
    task.abort();
    let (url, task) = serve(start(config["token"].as_str().unwrap())).await;
    api(&http, &url, "settings", &old, None, 401).await;
    api(&http, &url, "settings", &new, None, 200).await;
    task.abort();
    std::fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn fallback_uses_latest_config_hash_and_ignores_invalid_override() {
    let dir = directory();
    let path = dir.join("config.json");
    let file = dir.join("relay-state.json");
    atomic_json(&path, &json!({"token":"fixture"})).unwrap();
    let app = router_with_config(&dir, "fixture", &dir.join("absent"), Some(&path)).unwrap();
    let http = reqwest::Client::builder().no_proxy().build().unwrap();
    let (url, task) = serve(app).await;
    let base = "b".repeat(24);
    let active = "c".repeat(24);
    let body = Some(json!({"token":base}));
    let reply = api(&http, &url, "relay/token", "fixture", body, 200).await;
    assert_eq!(reply["persisted"], "config");
    assert!(!file.exists());
    std::fs::rename(&path, dir.join("saved.json")).unwrap();
    let body = Some(json!({"token":active}));
    let reply = api(&http, &url, "relay/token", &base, body, 200).await;
    assert_eq!(reply["persisted"], "state");
    let mut state = read_json(&file).unwrap();
    assert_eq!(state["auth_override"]["base_sha256"], token_hash(&base));
    task.abort();

    state["auth_override"]["token"] = json!(format!("{active} "));
    atomic_json(&file, &state).unwrap();
    let (url, task) = serve(router(&dir, &base, &dir.join("absent")).unwrap()).await;
    api(&http, &url, "settings", &base, None, 200).await;
    assert!(read_json(&file).unwrap().get("auth_override").is_none());
    task.abort();
    std::fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn state_override_is_private_and_yields_to_admin_reset() {
    let dir = directory();
    let file = dir.join("relay-state.json");
    let start = |token: &str| router(&dir, token, &dir.join("absent")).unwrap();
    let http = reqwest::Client::builder().no_proxy().build().unwrap();
    let (url, task) = serve(start("fixture")).await;
    let new = "a".repeat(24);
    let body = Some(json!({"token":new}));
    let reply = api(&http, &url, "relay/token", "fixture", body, 200).await;
    assert_eq!(reply["persisted"], "state");
    let hash = token_hash("fixture");
    assert_eq!(
        read_json(&file).unwrap()["auth_override"],
        json!({"token": new,"base_sha256":hash})
    );
    task.abort();
    let (url, task) = serve(start("fixture")).await;
    api(&http, &url, "settings", "fixture", None, 401).await;
    for path in ["relay/push", "health", "snapshot", "settings", "events"] {
        let body = (path == "relay/push").then(|| json!({}));
        let text = api(&http, &url, path, &new, body, 200).await.to_string();
        for secret in ["auth_override", "base_sha256", &hash, &new] {
            assert!(!text.contains(secret), "{path}");
        }
    }
    assert_eq!(read_json(&file).unwrap()["auth_override"]["token"], new);
    task.abort();
    let (url, task) = serve(start("admin-reset")).await;
    api(&http, &url, "settings", &new, None, 401).await;
    api(&http, &url, "settings", "admin-reset", None, 200).await;
    assert!(read_json(&file).unwrap().get("auth_override").is_none());
    task.abort();
    std::fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn failed_state_save_does_not_change_auth() {
    let dir = directory();
    let (url, task) = serve(router(&dir, "fixture", &dir.join("absent")).unwrap()).await;
    let http = reqwest::Client::builder().no_proxy().build().unwrap();
    std::fs::create_dir_all(dir.join("relay-state.json")).unwrap();
    let new = "b".repeat(32);
    let body = Some(json!({"token":new}));
    let reply = api(&http, &url, "relay/token", "fixture", body, 500).await;
    assert_eq!(reply, json!({"error":"state unavailable"}));
    api(&http, &url, "settings", "fixture", None, 200).await;
    api(&http, &url, "settings", &new, None, 401).await;
    std::fs::remove_dir(dir.join("relay-state.json")).unwrap();
    api(&http, &url, "relay/push", "fixture", Some(json!({})), 200).await;
    assert!(
        read_json(&dir.join("relay-state.json"))
            .unwrap()
            .get("auth_override")
            .is_none()
    );
    task.abort();
    std::fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn competing_rotations_recheck_the_bearer_under_lock() {
    let dir = directory();
    let relay = Arc::new(Relay::open(&dir, "fixture", Fcm::load(&dir.join("absent"))).unwrap());
    let old = HeaderValue::from_static("Bearer fixture");
    let (a, b) = tokio::join!(
        relay.clone().rotate(old.clone(), "a".repeat(32), 1),
        relay.clone().rotate(old, "b".repeat(32), 1)
    );
    assert!(matches!(
        (a, b),
        (Ok(_), Err(Error::Unauthorized)) | (Err(Error::Unauthorized), Ok(_))
    ));
    let saved = read_json(&dir.join("relay-state.json")).unwrap();
    let winner = saved["auth_override"]["token"].as_str().unwrap();
    assert!(
        relay
            .auth
            .read()
            .unwrap()
            .accepts(format!("Bearer {winner}").as_bytes())
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn fcm_failure_survives_restart_and_drains_once() {
    let fake = Router::new()
        .route(
            "/token",
            post(|| async { Json(json!({"access_token":"test"})) }),
        )
        .route(
            "/v1/projects/test/messages:send",
            post(|| async { StatusCode::INTERNAL_SERVER_ERROR }),
        );
    let (url, task) = serve(fake).await;
    let dir = directory();
    let open = || Arc::new(Relay::open(&dir, "fixture", Fcm::for_test(&url)).unwrap());
    let relay = open();
    relay
        .clone()
        .post(
            "fcm/register".into(),
            json!({"fcm_token":"fixture_token_123456789"}),
            1,
        )
        .await
        .unwrap();
    let result = relay
        .post("test-push".into(), json!({"channel":"fcm"}), 2)
        .await
        .unwrap();
    assert_eq!(result["fcm_sent"], false);
    assert_eq!(result["fcm_error"], "fcm_http_500");
    for expected in [json!(["relay_test_2"]), json!([])] {
        let reply = open()
            .post("relay/push".into(), json!({}), 3)
            .await
            .unwrap();
        assert_eq!(reply["fcm_status"]["failed_event_ids"], expected);
    }
    task.abort();
    std::fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn http_contract() {
    let dir = directory();
    let (url, task) = serve(router(&dir, "fixture", &dir.join("absent")).unwrap()).await;
    let http = reqwest::Client::builder().no_proxy().build().unwrap();
    let base = format!("{url}/api/v1");
    let health = http.get(format!("{base}/health")).send().await.unwrap();
    assert_eq!(health.headers()["cache-control"], "no-store");
    assert_eq!(health.json::<Value>().await.unwrap()["pc_online"], false);
    assert_eq!(
        http.get(format!("{base}/snapshot"))
            .send()
            .await
            .unwrap()
            .status(),
        401
    );
    for (method, path, body, status) in [
        ("GET", "unknown", json!({}), 404),
        ("GET", "events?limit=no", json!({}), 400),
        ("POST", "client/heartbeat", json!([]), 400),
        ("POST", "fcm/register", json!({"fcm_token":"short"}), 400),
        ("POST", "test-push", json!({"channel":"unknown"}), 400),
        ("POST", "test-push", json!({}), 200),
        ("GET", "settings", json!({}), 200),
        ("GET", "events?limit=0&since=-10", json!({}), 200),
        (
            "POST",
            "relay/push",
            json!({"payload":"x".repeat(2*1024*1024)}),
            400,
        ),
    ] {
        let res = http
            .request(method.parse().unwrap(), format!("{base}/{path}"))
            .bearer_auth("fixture")
            .json(&body)
            .send()
            .await
            .unwrap();
        assert_eq!(res.status(), status, "{path}");
        if path.starts_with("events?limit=0") {
            assert_eq!(
                res.json::<Value>().await.unwrap()["events"][0]["kind"],
                "test"
            );
        }
    }
    task.abort();
    std::fs::remove_dir_all(dir).unwrap();
}
