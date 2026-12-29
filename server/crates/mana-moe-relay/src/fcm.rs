//! FCM HTTP v1. Keep credentials in memory, and keep network I/O outside the relay state lock.
use crate::state::{Error, FAILED_LIMIT};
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
    collections::{HashMap, HashSet},
    path::Path,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::sync::Mutex;
use tokio::time::{Instant, timeout_at};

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

const PAYLOAD_LIMIT: usize = 4096;

// Budget the serialized JSON, including the per-device envelope and escaping.
fn payload(token: &str, event: &Value) -> Result<Vec<u8>, &'static str> {
    let mut body = json!({"message":{
        "token":token,"android":{"priority":"high","ttl":"3600s"},
        "data":{
            "event_id":event["event_id"].as_str().unwrap_or_default(),
            "priority":number(&event["priority"], 3).to_string(),
            "created_at":number(&event["created_at"], now()).to_string(),
            "provider":"","kind":"","title":"","message":""
        }
    }});
    let mut left = PAYLOAD_LIMIT
        .checked_sub(body.to_string().len())
        .ok_or("fcm_payload_too_large")?;
    for (field, default, cap) in [
        ("provider", "system", 48),
        ("kind", "info", 48),
        ("title", "Mana Moe 通知", 768),
        ("message", "", PAYLOAD_LIMIT),
    ] {
        let text = event[field].as_str().unwrap_or(default);
        let budget = left.min(cap);
        let mut end = text.len().min(budget);
        let mut start = 0;
        // JSON string quotes were already included in the empty envelope.
        let encoded_len = |n| {
            serde_json::to_vec(&text[..text.floor_char_boundary(n)])
                .unwrap()
                .len()
                - 2
        };
        if encoded_len(end) > budget {
            while start < end {
                let mid = (start + end).div_ceil(2);
                if encoded_len(mid) <= budget {
                    start = mid;
                } else {
                    end = mid - 1;
                }
            }
        }
        left -= encoded_len(end);
        body["message"]["data"][field] = json!(&text[..text.floor_char_boundary(end)]);
    }
    let bytes = serde_json::to_vec(&body).unwrap();
    if bytes.len() > PAYLOAD_LIMIT {
        return Err("fcm_payload_too_large");
    }
    Ok(bytes)
}

fn invalid_registration(error: &Value) -> bool {
    let error = &error["error"];
    let mut invalid_argument = error["status"] == "INVALID_ARGUMENT";
    let mut token_field = false;
    let mut invalid_token = false;
    for detail in error["details"].as_array().into_iter().flatten() {
        match detail["@type"].as_str() {
            Some("type.googleapis.com/google.firebase.fcm.v1.FcmError") | None => {
                match detail["errorCode"].as_str() {
                    Some("UNREGISTERED") => return true,
                    Some("INVALID_ARGUMENT") => {
                        invalid_argument = true;
                        let message = error["message"]
                            .as_str()
                            .unwrap_or_default()
                            .to_ascii_lowercase();
                        invalid_token = message.contains("not a valid fcm registration token")
                            || message.contains("invalid registration token")
                            || message.contains("registration token is invalid");
                    }
                    _ => {}
                }
            }
            Some("type.googleapis.com/google.rpc.BadRequest") => {
                token_field |= detail["fieldViolations"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .any(|v| v["field"] == "message.token");
            }
            _ => {}
        }
    }
    invalid_token || (invalid_argument && token_field)
}

fn retry_after(response: &reqwest::Response) -> Option<Duration> {
    let value = response
        .headers()
        .get(reqwest::header::RETRY_AFTER)?
        .to_str()
        .ok()?
        .trim();
    if !value.is_empty() && value.bytes().all(|b| b.is_ascii_digit()) {
        return Some(Duration::from_secs(value.parse().unwrap_or(u64::MAX)));
    }
    let date = chrono::DateTime::parse_from_rfc2822(value).ok()?;
    Some(Duration::from_secs(
        date.timestamp().saturating_sub(now()).max(0) as u64,
    ))
}

enum SendError {
    Unregistered,
    Failed(String),
}

async fn send_with_retry(
    request: reqwest::RequestBuilder,
    deadline: Instant,
) -> Result<(), SendError> {
    let mut attempt = 0;
    loop {
        let response = request
            .try_clone()
            .expect("FCM body is buffered")
            .send()
            .await;
        let (error, minimum) = match response {
            Ok(r) if r.status().is_success() => return Ok(()),
            Ok(r) => {
                let status = r.status();
                let error = SendError::Failed(format!("fcm_http_{}", status.as_u16()));
                if !matches!(status.as_u16(), 429 | 500 | 502 | 503 | 504) {
                    if matches!(status, StatusCode::NOT_FOUND | StatusCode::BAD_REQUEST)
                        && r.json::<Value>()
                            .await
                            .is_ok_and(|body| invalid_registration(&body))
                    {
                        return Err(SendError::Unregistered);
                    }
                    return Err(error);
                }
                let minimum = retry_after(&r).unwrap_or_else(|| {
                    if status == StatusCode::TOO_MANY_REQUESTS {
                        Duration::from_secs(60)
                    } else {
                        Duration::ZERO
                    }
                });
                (error, minimum)
            }
            Err(_) => (
                SendError::Failed("fcm_send_error:URLError".into()),
                Duration::ZERO,
            ),
        };
        // Never shorten Retry-After. Stop if it exceeds the remaining send budget.
        let jitter = Duration::from_millis(getrandom::u64().unwrap_or(0) % 250);
        let delay = minimum.max(Duration::from_secs(1 << attempt) + jitter);
        if attempt == 2
            || delay > Duration::from_secs(60)
            || delay >= deadline.saturating_duration_since(Instant::now())
        {
            return Err(error);
        }
        tokio::time::sleep(delay).await;
        attempt += 1;
    }
}

#[derive(Default)]
pub struct Delivery {
    pub sent: usize,
    pub stale: Vec<String>,
    pub failed_ids: Vec<String>,
    device_failures: HashMap<String, Vec<String>>,
    pub error: Option<String>,
    pub last_delivery_at: Option<i64>,
    pub last_error: Option<String>,
}

impl Delivery {
    fn fail(&mut self, event: &Value, token: Option<&str>, error: String) {
        self.error = Some(error);
        if let Some(id) = event["event_id"].as_str().filter(|s| !s.is_empty()) {
            if !self.failed_ids.iter().any(|failed| failed == id) {
                self.failed_ids.push(id.to_owned());
            }
            if let Some(token) = token {
                self.device_failures
                    .entry(token.to_owned())
                    .or_default()
                    .push(id.to_owned());
            }
        }
    }
}

pub fn apply_delivery(state: &mut Value, delivery: &Delivery) -> Result<(), Error> {
    // A concurrent test-push may have taken a fallback slot during network I/O.
    // Keep the batch pending instead of evicting an unacknowledged failure.
    let failed = state["fcm_failed_event_ids"].as_array_mut().unwrap();
    let additions: Vec<_> = delivery
        .failed_ids
        .iter()
        .filter(|id| !failed.iter().any(|v| v == *id))
        .map(|id| json!(id))
        .collect();
    if failed.len() + additions.len() > FAILED_LIMIT {
        return Err(Error::QueueFull);
    }
    failed.extend(additions);
    // Check the current token, in case this device re-registered during the send.
    if let Some(tokens) = state["fcm_tokens"].as_object_mut() {
        let stale: HashSet<_> = delivery.stale.iter().map(String::as_str).collect();
        tokens.retain(|_, entry| {
            let Some(token) = entry["token"].as_str().map(str::trim) else {
                return false;
            };
            if stale.contains(token) {
                return false;
            }
            if let Some(ids) = delivery.device_failures.get(token) {
                entry["last_failed_event_ids"] = json!(ids);
            }
            true
        });
    }
    Ok(())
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
        // Fit synchronous test-push within the phone's 8 s timeout.
        let synchronous = matches!(events, [e] if e["kind"] == "test");
        let deadline = Instant::now() + Duration::from_secs(if synchronous { 7 } else { 75 });
        for event in events {
            let before = result.sent;
            match &self.0 {
                None => result.fail(event, None, "fcm_disabled".into()),
                Some(_) if tokens.is_empty() => {
                    result.fail(event, None, "no_fcm_device_registered".into())
                }
                Some(sender) => sender.send(tokens, event, &mut result, deadline).await,
            }
            if result.sent > before {
                result.last_delivery_at = Some(now());
            }
        }
        result.last_error.clone_from(&result.error);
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

    async fn send(
        &self,
        tokens: &[String],
        event: &Value,
        delivery: &mut Delivery,
        deadline: Instant,
    ) {
        let access = match timeout_at(deadline, self.access_token())
            .await
            .unwrap_or(Err("fcm_oauth_timeout"))
        {
            Ok(token) => token,
            Err(e) => return delivery.fail(event, None, e.into()),
        };
        // Each device retries independently. One throttled token must not stall healthy peers.
        let mut sends = tokio::task::JoinSet::new();
        for token in tokens {
            if delivery.stale.contains(token) {
                delivery.fail(event, Some(token), "fcm_token_unregistered".into());
                continue;
            }
            let bytes = match payload(token, event) {
                Ok(bytes) => bytes,
                Err(e) => {
                    delivery.fail(event, Some(token), e.into());
                    continue;
                }
            };
            let request = self
                .http
                .post(&self.endpoint)
                .bearer_auth(&access)
                .header(reqwest::header::CONTENT_TYPE, "application/json")
                .body(bytes);
            let token = token.clone();
            sends.spawn(async move {
                let result = timeout_at(deadline, send_with_retry(request, deadline))
                    .await
                    .unwrap_or_else(|_| Err(SendError::Failed("fcm_send_timeout".into())));
                (token, result)
            });
        }
        while let Some(result) = sends.join_next().await {
            match result {
                Ok((_, Ok(()))) => delivery.sent += 1,
                Ok((token, Err(SendError::Unregistered))) => {
                    delivery.fail(event, Some(&token), "fcm_token_unregistered".into());
                    delivery.stale.push(token);
                }
                Ok((token, Err(SendError::Failed(error)))) => {
                    delivery.fail(event, Some(&token), error)
                }
                Err(_) => delivery.fail(event, None, "fcm_send_error".into()),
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
    fn radar_payload_preserves_event_identity_and_provider() {
        let wire: Value =
            serde_json::from_str(include_str!("../../../fixtures/radar-notification.json"))
                .unwrap();
        let event = &wire["event"];
        assert!(should_fcm_push_event(event));
        let body: Value = serde_json::from_slice(&payload("example", event).unwrap()).unwrap();
        let data = &body["message"]["data"];
        for key in ["event_id", "provider", "kind", "title", "message"] {
            assert_eq!(data[key], event[key]);
        }
        assert_eq!(data["priority"], "4");
    }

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
        assert!(matches!(
            apply_delivery(&mut state, &no_device),
            Err(Error::QueueFull)
        ));
        assert_eq!(state["fcm_failed_event_ids"][0], "0");
        state["fcm_failed_event_ids"]
            .as_array_mut()
            .unwrap()
            .remove(0);
        apply_delivery(&mut state, &no_device).unwrap();
        apply_delivery(&mut state, &disabled).unwrap();
        let failed = state["fcm_failed_event_ids"].as_array().unwrap();
        assert_eq!(failed.len(), 50);
        assert_eq!(failed[0], "1");
        assert_eq!(failed[49], "missed");
    }

    #[tokio::test]
    async fn utf8_budget_applies_to_entire_fcm_wire_body_including_escapes() {
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let fake = Router::new()
            .route(
                "/token",
                post(|| async { Json(json!({"access_token":"test"})) }),
            )
            .route(
                "/v1/projects/test/messages:send",
                post(move |body: String| async move {
                    tx.send(body).unwrap();
                    StatusCode::OK
                }),
            );
        let (url, task) = crate::tests::serve(fake).await;
        let fcm = Fcm::for_test(&url);
        let token = "x".repeat(512);
        for text in ["额度提醒", "🔥🚀", "引号\"、斜杠\\\n\u{0001}😀"] {
            let event = json!({"event_id":"原始ID","message":text.repeat(5000),"title":"提醒🎯".repeat(1000)});
            let result = fcm
                .dispatch(std::slice::from_ref(&token), std::slice::from_ref(&event))
                .await;
            assert_eq!(result.sent, 1);
            let raw = rx.recv().await.unwrap();
            assert!(
                (4090..=4096).contains(&raw.len()),
                "wire bytes: {}",
                raw.len()
            );
            let body: Value = serde_json::from_str(&raw).unwrap();
            assert_eq!(body["message"]["token"], token);
            let data = &body["message"]["data"];
            assert_eq!(data["event_id"], "原始ID");
            for field in ["title", "message"] {
                let value = data[field].as_str().unwrap();
                assert!(!value.is_empty() && event[field].as_str().unwrap().starts_with(value));
            }
        }
        let huge = json!({"event_id":"x".repeat(4096),"title":"ID must stay intact"});
        let result = fcm.dispatch(&[token], &[huge]).await;
        assert_eq!(result.error.as_deref(), Some("fcm_payload_too_large"));
        assert!(rx.try_recv().is_err());
        task.abort();
    }

    #[tokio::test]
    async fn fcm_v1_only_prunes_confirmed_registration_errors_and_respects_long_retry_after() {
        let sends = Arc::new(AtomicUsize::new(0));
        let calls = sends.clone();
        let handler = move |Json(body): Json<Value>| async move {
            calls.fetch_add(1, Ordering::SeqCst);
            let fcm_type = "type.googleapis.com/google.firebase.fcm.v1.FcmError";
            let invalid = json!({"@type":fcm_type,"errorCode":"INVALID_ARGUMENT"});
            let bad = |field: &str| {
                json!({"@type":"type.googleapis.com/google.rpc.BadRequest",
                "fieldViolations":[{"field":field}]})
            };
            let (status, message, detail) = match body["message"]["token"].as_str().unwrap() {
                "expired" => (
                    404,
                    "expired",
                    json!({"@type":fcm_type,"errorCode":"UNREGISTERED"}),
                ),
                "invalid" => (
                    400,
                    "The registration token is not a valid FCM registration token",
                    invalid,
                ),
                "field" => (400, "invalid field", bad("message.token")),
                "bad-data" => (400, "invalid data", bad("message.data[0].value")),
                "ambiguous" => (400, "invalid request", invalid),
                "project" => (404, "UNREGISTERED", json!({})),
                "quota" => {
                    return (
                        StatusCode::TOO_MANY_REQUESTS,
                        [("retry-after", "3600")],
                        Json(json!({})),
                    );
                }
                "date" => {
                    return (
                        StatusCode::SERVICE_UNAVAILABLE,
                        [("retry-after", "Thu, 01 Jan 2099 00:00:00 GMT")],
                        Json(json!({})),
                    );
                }
                _ => (200, "", json!({})),
            };
            (
                StatusCode::from_u16(status).unwrap(),
                [("retry-after", "0")],
                Json(
                    json!({"error":{"message":message,"status":"INVALID_ARGUMENT","details":[detail]}}),
                ),
            )
        };
        let fake = Router::new()
            .route(
                "/token",
                post(|| async { Json(json!({"access_token":"test"})) }),
            )
            .route("/v1/projects/test/messages:send", post(handler));
        let (url, task) = crate::tests::serve(fake).await;
        let mut state = json!({"fcm_tokens":{},"fcm_failed_event_ids":[]});
        for id in [
            "expired",
            "invalid",
            "field",
            "bad-data",
            "ambiguous",
            "project",
            "quota",
            "date",
            "good",
        ] {
            state["fcm_tokens"][id] = json!({"token":id});
        }
        let tokens = active_tokens(&state["fcm_tokens"]);
        let result = Fcm::for_test(&url)
            .dispatch(&tokens, &[json!({"event_id":"event"})])
            .await;
        assert_eq!(sends.load(Ordering::SeqCst), 9);
        assert_eq!(result.sent, 1);
        assert!(result.last_error.is_some() && result.last_delivery_at.is_some());
        state["fcm_tokens"]["expired"]["token"] = json!("new");
        apply_delivery(&mut state, &result).unwrap();
        assert_eq!(
            active_tokens(&state["fcm_tokens"]),
            [
                "new",
                "bad-data",
                "ambiguous",
                "project",
                "quota",
                "date",
                "good"
            ]
        );
        assert_eq!(
            state["fcm_tokens"]["quota"]["last_failed_event_ids"],
            json!(["event"])
        );
        assert!(state["fcm_tokens"]["good"]["last_failed_event_ids"].is_null());
        assert_eq!(state["fcm_failed_event_ids"], json!(["event"]));
        task.abort();
    }

    #[tokio::test]
    async fn temporary_failures_retry_only_the_affected_device() {
        let attempts = Arc::new(AtomicUsize::new(0));
        let count = attempts.clone();
        let ok = Arc::new(AtomicUsize::new(0));
        let successes = ok.clone();
        let send = move |Json(body): Json<Value>| async move {
            if body["message"]["token"] == "healthy" {
                successes.fetch_add(1, Ordering::SeqCst);
                return (StatusCode::OK, [("retry-after", "0")]);
            }
            match count.fetch_add(1, Ordering::SeqCst) {
                0 => (StatusCode::TOO_MANY_REQUESTS, [("retry-after", "1")]),
                1 => (StatusCode::SERVICE_UNAVAILABLE, [("retry-after", "0")]),
                _ => (StatusCode::OK, [("retry-after", "0")]),
            }
        };
        let fake = Router::new()
            .route(
                "/token",
                post(|| async { Json(json!({"access_token":"test"})) }),
            )
            .route("/v1/projects/test/messages:send", post(send));
        let (url, task) = crate::tests::serve(fake).await;
        let start = tokio::time::Instant::now();
        let result = Fcm::for_test(&url)
            .dispatch(
                &["healthy".into(), "busy".into()],
                &[json!({"event_id":"a","title":"test"})],
            )
            .await;
        assert_eq!(attempts.load(Ordering::SeqCst), 3);
        assert_eq!(ok.load(Ordering::SeqCst), 1);
        assert!(start.elapsed() >= Duration::from_secs(3));
        assert_eq!(result.sent, 2);
        assert!(result.failed_ids.is_empty() && result.last_error.is_none());
        task.abort();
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
                    "title":"推","message":"🚀","created_at":"123"
                })
            );
            match msg["token"].as_str().unwrap() {
                "ok" => {
                    assert_eq!(headers["authorization"], "Bearer temporary");
                    (StatusCode::OK, "")
                }
                "expired" => (
                    StatusCode::NOT_FOUND,
                    r#"{"error":{"details":[{"@type":"type.googleapis.com/google.firebase.fcm.v1.FcmError","errorCode":"UNREGISTERED"}]}}"#,
                ),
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
        let events =
            [json!({"event_id":"abc","title":"推","message":"🚀","created_at":123,"priority":"4"})];
        let partial = fcm.dispatch(&tokens, &events).await;
        assert_eq!(partial.sent, 1);
        assert_eq!(partial.stale, ["expired"]);
        assert_eq!(partial.failed_ids, ["abc"]);
        assert!(partial.last_error.is_some() && partial.last_delivery_at.is_some());
        state["fcm_tokens"]["c"]["token"] = json!("renewed");
        apply_delivery(&mut state, &partial).unwrap();
        assert_eq!(active_tokens(&state["fcm_tokens"]), ["ok", "renewed"]);
        assert_eq!(state["fcm_failed_event_ids"], json!(["abc"]));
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
