//! FCM HTTP v1. Keep credentials in memory, and keep network I/O outside the relay state lock.
use base64::{
    Engine,
    engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD},
};
use reqwest::{Client, StatusCode};
use ring::{
    rand::SystemRandom,
    signature::{RSA_PKCS1_SHA256, RsaKeyPair},
};
use serde_json::{Value, json};
use std::{
    collections::HashSet,
    path::Path,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::sync::Mutex;

const SCOPE: &str = "https://www.googleapis.com/auth/firebase.messaging";
const GRANT: &str = "urn:ietf:params:oauth:grant-type:jwt-bearer";

fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
}

fn number(value: &Value, default: i64) -> i64 {
    value
        .as_i64()
        .or_else(|| value.as_str()?.trim().parse().ok())
        .or_else(|| value.as_f64().map(|n| n as i64))
        .unwrap_or(default)
}

pub fn should_fcm_push_event(event: &Value) -> bool {
    let present = |key: &str| event[key].as_str().is_some_and(|s| !s.is_empty());
    present("event_id")
        && (present("title") || present("message"))
        && (event["provider"] != "radar" || number(&event["priority"], 3) >= 4)
}

pub fn active_tokens(entries: &Value) -> Vec<String> {
    let mut seen = HashSet::new();
    entries
        .as_object()
        .into_iter()
        .flat_map(|map| map.values())
        .filter_map(|entry| entry["token"].as_str().map(str::trim))
        .filter(|s| !s.is_empty() && seen.insert(*s))
        .map(str::to_owned)
        .collect()
}

#[derive(Default)]
pub struct Delivery {
    pub sent: usize,
    pub stale: Vec<String>,
    pub failed_ids: Vec<String>,
    pub error: Option<String>,
    pub last_delivery_at: Option<i64>,
    pub last_error: Option<String>,
}

pub fn apply_delivery(state: &mut Value, delivery: &Delivery) {
    // Check the current token, in case this device re-registered during the send.
    if !delivery.stale.is_empty()
        && let Some(tokens) = state["fcm_tokens"].as_object_mut()
    {
        let stale: HashSet<_> = delivery.stale.iter().map(String::as_str).collect();
        tokens.retain(|_, entry| {
            entry["token"]
                .as_str()
                .is_none_or(|s| !stale.contains(s.trim()))
        });
    }
    if let Some(failed) = state["fcm_failed_event_ids"].as_array_mut() {
        for id in &delivery.failed_ids {
            if !failed.iter().any(|v| v == id) {
                failed.push(json!(id));
            }
        }
        failed.drain(..failed.len().saturating_sub(50));
    }
}

pub struct Fcm(Option<Sender>);

impl Fcm {
    pub fn load(path: &Path) -> Self {
        Self(
            std::fs::read_to_string(path)
                .ok()
                .and_then(|s| serde_json::from_str(s.trim_start_matches('\u{feff}')).ok())
                .and_then(|account| Sender::new(account, "https://fcm.googleapis.com")),
        )
    }

    #[cfg(test)]
    pub(crate) fn for_test(endpoint: &str) -> Self {
        assert!(endpoint.starts_with("http://127.0.0.1:"));
        Self(Sender::new(
            json!({
                "project_id": "test", "client_email": "test@example.invalid",
                "private_key": include_str!("../../../fixtures/fcm-test-only.pem"),
                "token_uri": format!("{endpoint}/token")
            }),
            endpoint,
        ))
    }

    pub fn enabled(&self) -> bool {
        self.0.is_some()
    }

    pub async fn dispatch(&self, tokens: &[String], events: &[Value]) -> Delivery {
        let mut result = Delivery::default();
        for event in events {
            let before = result.sent;
            match &self.0 {
                None => result.error = Some("fcm_disabled".into()),
                Some(_) if tokens.is_empty() => {
                    result.error = Some("no_fcm_device_registered".into())
                }
                Some(sender) => {
                    sender.send(tokens, event, &mut result).await;
                    if result.sent > before {
                        result.last_delivery_at = Some(now());
                        result.last_error = None;
                    } else {
                        result.last_error.clone_from(&result.error);
                    }
                }
            }
            if result.sent == before
                && let Some(id) = event["event_id"].as_str().filter(|s| !s.is_empty())
            {
                result.failed_ids.push(id.to_owned());
            }
        }
        result
    }
}

struct Sender {
    http: Client,
    key: RsaKeyPair,
    email: String,
    token_uri: String,
    endpoint: String,
    cached: Mutex<Option<(String, i64)>>,
}

impl Sender {
    fn new(account: Value, origin: &str) -> Option<Self> {
        let project = account["project_id"].as_str()?.trim();
        let email = account["client_email"].as_str()?.trim();
        let token_uri = account["token_uri"]
            .as_str()
            .unwrap_or("https://oauth2.googleapis.com/token")
            .trim();
        if project.is_empty() || email.is_empty() || token_uri.is_empty() {
            return None;
        }
        let pem = account["private_key"]
            .as_str()?
            .trim()
            .strip_prefix("-----BEGIN PRIVATE KEY-----")?
            .strip_suffix("-----END PRIVATE KEY-----")?;
        let der = STANDARD
            .decode(pem.split_whitespace().collect::<String>())
            .ok()?;
        let key = RsaKeyPair::from_pkcs8(&der).ok()?;
        let http = Client::builder()
            .timeout(Duration::from_secs(12))
            .redirect(reqwest::redirect::Policy::none())
            .https_only(origin.starts_with("https:"))
            .no_proxy()
            .build()
            .ok()?;
        Some(Self {
            http,
            key,
            email: email.into(),
            token_uri: token_uri.into(),
            endpoint: format!("{origin}/v1/projects/{project}/messages:send"),
            cached: Mutex::new(None),
        })
    }

    async fn access_token(&self) -> Result<String, &'static str> {
        // Serialize only refreshes, never concurrent FCM sends.
        let mut cached = self.cached.lock().await;
        let now = now();
        if let Some((token, expiry)) = cached.as_ref()
            && *expiry > now + 120
        {
            return Ok(token.clone());
        }
        let header = URL_SAFE_NO_PAD.encode(br#"{"alg":"RS256","typ":"JWT"}"#);
        let claim = URL_SAFE_NO_PAD.encode(json!({
            "iss": self.email, "scope": SCOPE, "aud": self.token_uri, "iat": now, "exp": now + 3600
        }).to_string());
        let input = format!("{header}.{claim}");
        let mut signature = vec![0; self.key.public().modulus_len()];
        self.key
            .sign(
                &RSA_PKCS1_SHA256,
                &SystemRandom::new(),
                input.as_bytes(),
                &mut signature,
            )
            .map_err(|_| "fcm_oauth_error:sign")?;
        let assertion = format!("{input}.{}", URL_SAFE_NO_PAD.encode(signature));
        let reply = self
            .http
            .post(&self.token_uri)
            .form(&[("grant_type", GRANT), ("assertion", assertion.as_str())])
            .send()
            .await
            .map_err(|_| "fcm_oauth_error:URLError")?;
        if !reply.status().is_success() {
            return Err("fcm_oauth_error:HTTPError");
        }
        let body: Value = reply
            .json()
            .await
            .map_err(|_| "fcm_oauth_error:JSONDecodeError")?;
        let token = body["access_token"]
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or("fcm_oauth_error:RuntimeError")?;
        *cached = Some((
            token.into(),
            now.saturating_add(number(&body["expires_in"], 3600)),
        ));
        Ok(token.into())
    }

    async fn send(&self, tokens: &[String], event: &Value, delivery: &mut Delivery) {
        let access = match self.access_token().await {
            Ok(token) => token,
            Err(e) => {
                delivery.error = Some(e.into());
                return;
            }
        };
        let field = |name: &str, default: &str, limit| {
            event[name]
                .as_str()
                .unwrap_or(default)
                .chars()
                .take(limit)
                .collect::<String>()
        };
        let data = json!({
            "event_id": field("event_id", "", 128),
            "provider": field("provider", "system", 48),
            "kind": field("kind", "info", 48),
            "priority": number(&event["priority"], 3).to_string(),
            "title": field("title", "Mana Moe 通知", 180),
            "message": field("message", "", 1200),
            "created_at": number(&event["created_at"], now()).to_string(),
        });
        for token in tokens {
            let payload = json!({"message": {
                "token": token, "android": {"priority":"high", "ttl":"3600s"}, "data":data
            }});
            let response = self
                .http
                .post(&self.endpoint)
                .bearer_auth(&access)
                .json(&payload)
                .send()
                .await;
            match response {
                Ok(r) if r.status().is_success() => delivery.sent += 1,
                Ok(r) => {
                    let status = r.status();
                    if status == StatusCode::NOT_FOUND
                        || r.text().await.unwrap_or_default().contains("UNREGISTERED")
                    {
                        delivery.stale.push(token.clone());
                        delivery.error = Some("fcm_token_unregistered".into());
                    } else {
                        delivery.error = Some(format!("fcm_http_{}", status.as_u16()));
                    }
                }
                Err(_) => delivery.error = Some("fcm_send_error:URLError".into()),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{Json, Router, http::HeaderMap, routing::post};
    use ring::signature::{KeyPair, RSA_PKCS1_2048_8192_SHA256, UnparsedPublicKey};
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };
    use tokio::net::TcpListener;

    #[test]
    fn python_eligibility() {
        let fixtures: Value =
            serde_json::from_str(include_str!("../../../fixtures/fcm-events.json")).unwrap();
        for item in fixtures.as_array().unwrap() {
            assert_eq!(
                should_fcm_push_event(&item["event"]),
                item["push"],
                "{item}"
            );
        }
    }

    #[tokio::test]
    async fn disabled_and_no_devices_preserve_missed_events() {
        let events = [json!({"event_id":"missed"})];
        let disabled = Fcm::load(Path::new("missing-test-account"))
            .dispatch(&[], &events)
            .await;
        assert_eq!(disabled.error.as_deref(), Some("fcm_disabled"));
        assert_eq!(disabled.failed_ids, ["missed"]);
        let no_device = Fcm::for_test("http://127.0.0.1:0")
            .dispatch(&[], &events)
            .await;
        assert_eq!(no_device.error.as_deref(), Some("no_fcm_device_registered"));
        let mut state =
            json!({"fcm_failed_event_ids": (0..50).map(|i| i.to_string()).collect::<Vec<_>>()});
        apply_delivery(&mut state, &no_device);
        apply_delivery(&mut state, &disabled);
        let failed = state["fcm_failed_event_ids"].as_array().unwrap();
        assert_eq!(failed.len(), 50);
        assert_eq!(failed[0], "1");
        assert_eq!(failed[49], "missed");
    }

    #[tokio::test]
    async fn oauth_signature_refresh_pruning_and_failure() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let origin = format!("http://{}", listener.local_addr().unwrap());
        let fcm = Fcm::for_test(&origin);
        let public = fcm.0.as_ref().unwrap().key.public_key().as_ref().to_vec();
        let requests = Arc::new(AtomicUsize::new(0));
        let count = requests.clone();
        let oauth = move |body: String| async move {
            let form = reqwest::Url::parse(&format!("{origin}/?{body}")).unwrap();
            let mut fields = form.query_pairs();
            assert_eq!(fields.next().unwrap().1, GRANT);
            let (key, assertion) = fields.next().unwrap();
            assert_eq!(key, "assertion");
            let (input, signature) = assertion.rsplit_once('.').unwrap();
            UnparsedPublicKey::new(&RSA_PKCS1_2048_8192_SHA256, public)
                .verify(
                    input.as_bytes(),
                    &URL_SAFE_NO_PAD.decode(signature).unwrap(),
                )
                .unwrap();
            let (header, claim) = input.split_once('.').unwrap();
            let decode = |s: &str| {
                serde_json::from_slice::<Value>(&URL_SAFE_NO_PAD.decode(s).unwrap()).unwrap()
            };
            assert_eq!(decode(header), json!({"alg":"RS256","typ":"JWT"}));
            let jwt = decode(claim);
            assert_eq!(jwt["iss"], "test@example.invalid");
            assert_eq!(jwt["aud"], format!("{origin}/token"));
            assert_eq!(jwt["scope"], SCOPE);
            assert_eq!(jwt["exp"], jwt["iat"].as_i64().unwrap() + 3600);
            match count.fetch_add(1, Ordering::SeqCst) {
                0 => Json(json!({"access_token":"temporary","expires_in":120})),
                1 => Json(json!({"access_token":"cached","expires_in":3600})),
                _ => Json(json!({"error":"ignored confidential details"})),
            }
        };
        let send = |headers: HeaderMap, Json(body): Json<Value>| async move {
            let msg = &body["message"];
            assert_eq!(msg["android"], json!({"priority":"high","ttl":"3600s"}));
            assert_eq!(
                msg["data"],
                json!({
                    "event_id":"abc","priority":"4","provider":"system","kind":"info",
                    "title":"推".repeat(180),"message":"🚀".repeat(1200),"created_at":"123"
                })
            );
            match msg["token"].as_str().unwrap() {
                "ok" => {
                    assert_eq!(headers["authorization"], "Bearer temporary");
                    (StatusCode::OK, "")
                }
                "expired" => (StatusCode::BAD_REQUEST, "UNREGISTERED"),
                "gone" => (StatusCode::NOT_FOUND, ""),
                _ => {
                    assert_eq!(headers["authorization"], "Bearer cached");
                    (StatusCode::INTERNAL_SERVER_ERROR, "")
                }
            }
        };
        let app = Router::new()
            .route("/token", post(oauth))
            .route("/v1/projects/test/messages:send", post(send));
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let mut state = json!({"fcm_tokens":{
            "a":{"token":"ok"}, "b":{"token":"expired"}, "c":{"token":"gone"},
            "d":{"token":"expired"}, "e":{"token":"  "}
        },"fcm_failed_event_ids":[]});
        let tokens = active_tokens(&state["fcm_tokens"]);
        assert_eq!(tokens, ["ok", "expired", "gone"]);
        let events = [
            json!({"event_id":"abc","title":"推".repeat(182),"message":"🚀".repeat(1201),"created_at":123,"priority":"4"}),
        ];
        let partial = fcm.dispatch(&tokens, &events).await;
        assert_eq!(partial.sent, 1);
        assert_eq!(partial.stale, ["expired", "gone"]);
        assert_eq!(partial.error.as_deref(), Some("fcm_token_unregistered"));
        assert!(
            partial.failed_ids.is_empty()
                && partial.last_error.is_none()
                && partial.last_delivery_at.is_some()
        );
        state["fcm_tokens"]["c"]["token"] = json!("renewed");
        apply_delivery(&mut state, &partial);
        assert_eq!(active_tokens(&state["fcm_tokens"]), ["ok", "renewed"]);
        let failed = fcm.dispatch(&["bad".into()], &events).await;
        let _ = fcm.dispatch(&["bad".into()], &events).await;
        assert_eq!(failed.last_error.as_deref(), Some("fcm_http_500"));
        assert_eq!(failed.failed_ids, ["abc"]);
        assert_eq!(requests.load(Ordering::SeqCst), 2);
        *fcm.0.as_ref().unwrap().cached.lock().await = None;
        let rejected = fcm.dispatch(&["bad".into()], &events).await;
        assert_eq!(
            rejected.error.as_deref(),
            Some("fcm_oauth_error:RuntimeError")
        );
        assert_eq!(rejected.failed_ids, ["abc"]);
        server.abort();
    }
}
