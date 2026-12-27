use crate::{App, http::contains_secret, now};
use anyhow::{Context, Result, ensure};
use mana_core::config::safe_settings;
use reqwest::{Client, Url, redirect};
use serde_json::{Value, json};
use std::{sync::OnceLock, time::Duration};

fn local(url: &Url) -> bool {
    matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"))
}

pub fn parse_url(text: &str) -> Result<Url> {
    const INVALID: &str = "relay.url: 请填写 HTTPS 地址，仅本机可使用 HTTP";
    let url = Url::parse(text).ok().context(INVALID)?;
    let (scheme, rest) = text.split_once("://").context(INVALID)?;
    let authority = rest.split('/').next().unwrap_or_default();
    ensure!(
        scheme.eq_ignore_ascii_case(url.scheme())
            && !authority.is_empty()
            && url.host().is_some()
            && url.username().is_empty()
            && url.password().is_none()
            && url.query().is_none()
            && url.fragment().is_none()
            && url.port() != Some(0)
            && !text.contains(['\\', '@'])
            && !text.contains(char::is_whitespace)
            && !text.contains(char::is_control),
        INVALID
    );
    // The URL parser also normalizes e.g. 127.1 and integer IPv4 addresses.
    let host = authority.strip_suffix(':').unwrap_or(authority);
    let host = host
        .rsplit_once(':')
        .filter(|(_, port)| port.parse::<u16>().is_ok())
        .map_or(host, |(host, _)| host);
    ensure!(
        url.scheme() == "https"
            || (url.scheme() == "http"
                && local(&url)
                && url.host_str().is_some_and(|s| s.eq_ignore_ascii_case(host))),
        INVALID
    );
    Ok(url)
}

pub fn validate_config(config: &Value) -> Result<()> {
    let relay = &config["relay"];
    if relay["enabled"] != true && (relay.get("url").is_none() || relay["url"] == "") {
        return Ok(());
    }
    parse_url(
        relay["url"]
            .as_str()
            .context("relay.url: 请填写有效的中继地址")?,
    )
    .map(drop)
}

pub fn sync_interval_secs(config: &Value) -> u64 {
    let relay = &config["relay"];
    relay["sync_interval_secs"]
        .as_u64()
        .or_else(|| relay["interval_seconds"].as_u64())
        .unwrap_or(5)
        .max(3)
}

fn client(base: &str) -> Result<&'static Client> {
    static DIRECT: OnceLock<reqwest::Result<Client>> = OnceLock::new();
    static DEFAULT: OnceLock<reqwest::Result<Client>> = OnceLock::new();
    let local = local(&parse_url(base)?);
    let pool = if local { &DIRECT } else { &DEFAULT };
    pool.get_or_init(|| {
        let builder = Client::builder()
            .redirect(redirect::Policy::none())
            .connect_timeout(Duration::from_secs(6))
            .timeout(Duration::from_secs(12))
            .pool_idle_timeout(Duration::from_secs(60))
            .tcp_keepalive(Duration::from_secs(30))
            .user_agent(concat!("ManaMoeDaemon/", env!("CARGO_PKG_VERSION")));
        if local { builder.no_proxy() } else { builder }.build()
    })
    .as_ref()
    .map_err(|_| anyhow::anyhow!("无法初始化云中继连接"))
}

async fn reply_json(mut response: reqwest::Response, limit: usize) -> Result<Value> {
    let mut data = Vec::new();
    while let Some(chunk) = response.chunk().await? {
        ensure!(data.len() + chunk.len() <= limit, "oversize relay reply");
        data.extend_from_slice(&chunk);
    }
    Ok(serde_json::from_slice(&data)?)
}

#[cfg(any(windows, test))]
pub async fn rotate_relay_token(
    base_url: &str,
    current_token: &str,
    new_token: &str,
) -> Result<()> {
    use anyhow::{anyhow, bail};
    let base = base_url.trim_end_matches('/');
    let response = client(base)?
        .post(format!("{base}/api/v1/relay/token"))
        .bearer_auth(current_token)
        .json(&json!({"token":new_token}))
        .send()
        .await
        .map_err(|e| {
            if e.is_timeout() {
                anyhow!("连接云中继超时")
            } else if e.is_connect() {
                anyhow!("无法连接到云中继")
            } else {
                anyhow!("云中继请求失败")
            }
        })?;
    let code = response.status().as_u16();
    if code != 200 {
        let message = match code {
            400 => "云中继拒绝了新令牌格式（HTTP 400）".to_string(),
            401 | 403 => format!("云中继鉴权失败（HTTP {code}）：服务器当前令牌与本机旧令牌不一致"),
            404 => {
                "云中继不支持在线换绑令牌（HTTP 404），请先升级服务器端 mana-moe-relay".to_string()
            }
            _ => bail!("云中继返回 HTTP {code}"),
        };
        // Preserve a definite refusal separately from an ambiguous disconnect.
        return Err(response.error_for_status_ref().unwrap_err().without_url()).context(message);
    }
    // An unrelated HTML 200 from a reverse proxy is not a confirmed rotation.
    let reply = reply_json(response, 4096).await.map_err(|e| {
        if e.downcast_ref::<reqwest::Error>()
            .is_some_and(reqwest::Error::is_timeout)
        {
            anyhow!("连接云中继超时")
        } else {
            anyhow!("云中继返回了无效的令牌同步结果")
        }
    })?;
    ensure!(reply["ok"] == true, "云中继未确认令牌同步");
    Ok(())
}

#[cfg(windows)]
pub async fn probe_token(base: &str, token: &str) -> Result<bool> {
    // Health is public and push consumes commands on older relays.
    let response = client(base)?
        .get(format!("{base}/api/v1/settings"))
        .bearer_auth(token)
        .send()
        .await
        .map_err(|_| anyhow::anyhow!("无法连接云中继，待确认的令牌已保留"))?;
    if matches!(response.status().as_u16(), 401 | 403) {
        return Ok(false);
    }
    ensure!(response.status().is_success(), "云中继暂时无法验证令牌");
    let reply = reply_json(response, 1024 * 1024)
        .await
        .map_err(|_| anyhow::anyhow!("云中继返回了无效的验证结果"))?;
    ensure!(
        reply["ntfy"].is_object() && reply["rules"].is_object(),
        "无法确认中继身份"
    );
    Ok(true)
}

pub fn effective_token(config: &Value) -> &str {
    config["relay"]["token"]
        .as_str()
        .filter(|s| !s.is_empty())
        .or_else(|| config["server"]["token"].as_str())
        .unwrap_or_default()
}

// The relay retains unacknowledged commands. Keep a bounded replay history
// independently of the ids awaiting the next successful push, scoped by URL.
const RECEIPTS: &str = "relay-receipts.json";

#[derive(Debug)]
pub struct Incomplete;

impl std::fmt::Display for Incomplete {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("部分中继命令或通知处理失败，将在下次同步时重试")
    }
}
impl std::error::Error for Incomplete {}

fn id_text(value: &Value) -> Option<&str> {
    value
        .as_str()
        .filter(|s| !s.is_empty() && s.len() <= 256 && !s.contains(char::is_control))
}

fn ids(list: &Value) -> Vec<&str> {
    list.as_array()
        .into_iter()
        .flatten()
        .filter_map(id_text)
        .collect()
}

pub async fn sync_relay_once(app: &App) -> Result<bool> {
    let config = app.config();
    let relay = &config["relay"];
    let token = effective_token(&config).trim();
    if relay["enabled"] != true || token.is_empty() {
        return Ok(false);
    }
    validate_config(&config)?;
    let base = relay["url"].as_str().unwrap().trim_end_matches('/');
    let previous = match mana_core::read_json(&app.dir.join(RECEIPTS)) {
        Ok(data) if data["url"] == base => data,
        Ok(_) => Value::Null,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Value::Null,
        Err(err) => return Err(err.into()),
    };
    let payload = json!({
        "snapshot":app.snapshot(),"settings":safe_settings(&config),
        "ack_command_ids":ids(&previous["commands"]),
        "ack_failed_event_ids":ids(&previous["failed"]),
        "sync_interval_secs":sync_interval_secs(&config)
    });
    ensure!(!contains_secret(&config, &payload), "unsafe relay payload");
    let response = client(base)?
        .post(format!("{base}/api/v1/relay/push"))
        .bearer_auth(token)
        .json(&payload)
        .send()
        .await?;
    response.error_for_status_ref()?;
    ensure!(response.status().is_success(), "relay push failed");
    let reply = reply_json(response, 4 * 1024 * 1024).await?;
    ensure!(
        reply.is_object() && reply["ok"] != false,
        "invalid relay reply"
    );
    let current = app.config();
    if current["relay"] != config["relay"]
        || current["server"]["token"] != config["server"]["token"]
    {
        return Ok(false);
    }
    process_reply(app, &config, &reply, &previous).await?;
    let count = &reply["fcm_status"]["devices"];
    let devices = count.as_u64().or_else(|| count.as_str()?.parse().ok());
    app.update_relay(&config, json!({"last_sync_at":now(),"fcm_devices":devices}));
    Ok(true)
}

fn apply_command(app: &App, config: &Value, cmd: &Value) -> Result<Vec<Value>> {
    let empty = json!({});
    let body = cmd.get("payload").unwrap_or(&empty);
    ensure!(
        body.is_object() && !contains_secret(config, body),
        "invalid relay payload"
    );
    match cmd["type"].as_str() {
        Some("settings_patch") => {
            ensure!(cmd.get("payload").is_some(), "missing settings patch");
            app.patch(body)?;
            Ok(vec![])
        }
        Some("antigravity_ingest") => Ok(app.ingest_from(body, true)?.1),
        Some("test_push") => {
            let channel = body.get("channel").map_or(Some("both"), Value::as_str);
            ensure!(
                matches!(channel, Some("both" | "ntfy" | "event")),
                "invalid push channel"
            );
            let event = json!({"kind":"test","title":"Mana Moe 云中继测试","message":"来自云中继的测试推送"});
            let items = app.notifier.persist(&[event], now())?;
            Ok(if channel == Some("event") {
                vec![]
            } else {
                items
            })
        }
        _ => anyhow::bail!("unknown relay command"),
    }
}

async fn process_reply(app: &App, config: &Value, reply: &Value, previous: &Value) -> Result<()> {
    if let Some(clients) = reply["client_heartbeats"].as_object() {
        for (id, stamp) in clients {
            if let Some(t) = stamp.as_f64() {
                app.notifier.heartbeat(id, t as i64);
            }
        }
    }
    let fcm = &reply["fcm_status"];
    if fcm.is_object() {
        let devices = fcm["devices"]
            .as_i64()
            .or_else(|| fcm["devices"].as_str()?.parse().ok())
            .unwrap_or(0);
        app.notifier
            .mark_fcm_ready(fcm["enabled"] == true && devices > 0, now());
    }
    let mut recent = ids(&previous["applied"]);
    let mut commands = Vec::new();
    let mut deliveries = Vec::new();
    let mut incomplete = false;
    for cmd in reply["pending_commands"].as_array().into_iter().flatten() {
        let id = id_text(&cmd["command_id"]);
        if cmd.get("command_id").is_some()
            && (id.is_none() || contains_secret(config, &cmd["command_id"]))
        {
            incomplete = true;
            continue;
        }
        if !id.is_some_and(|id| recent.contains(&id)) {
            match apply_command(app, config, cmd) {
                Ok(items) => deliveries.extend(items),
                Err(_) => {
                    crate::logs::warn("Relay command rejected or could not be persisted");
                    // Legacy relays remove commands on read, with no ACK support.
                    incomplete |= id.is_some();
                    continue;
                }
            }
            if let Some(id) = id {
                recent.push(id);
            }
        }
        if let Some(id) = id
            && !commands.contains(&id)
        {
            commands.push(id);
        }
    }
    // No await between the local effects and the replay checkpoint. A refresh
    // can cancel a slow ntfy send without replaying committed commands.
    recent.drain(..recent.len().saturating_sub(256));
    let base = config["relay"]["url"]
        .as_str()
        .unwrap()
        .trim_end_matches('/');
    let mut checkpoint = json!({"url":base,"applied":recent,"commands":commands,"failed":[]});
    let path = app.dir.join(RECEIPTS);
    if checkpoint != *previous && (!previous.is_null() || !commands.is_empty()) {
        mana_core::atomic_json(&path, &checkpoint)?;
    }
    let mut failed = Vec::new();
    for id in ids(&fcm["failed_event_ids"]) {
        if failed.contains(&id) {
            continue;
        }
        if contains_secret(config, &json!(id))
            || app.notifier.deliver_ntfy_fallback(app, id).await.is_err()
        {
            incomplete = true;
            crate::logs::warn("Relay FCM fallback failed");
        } else {
            failed.push(id);
        }
    }
    if !failed.is_empty() {
        checkpoint["failed"] = json!(failed);
        mana_core::atomic_json(&path, &checkpoint)?;
    }
    app.notifier.deliver_batch(app, &deliveries).await?;
    ensure!(!incomplete, Incomplete);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{Json, Router, extract::ConnectInfo, http::HeaderMap, routing::post};
    use std::net::SocketAddr;

    #[tokio::test]
    async fn common_topics_allow_real_pushes_and_cleartext_is_rejected() -> Result<()> {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let base = format!("http://{}", listener.local_addr()?);
        let router = Router::new().route(
            "/api/v1/relay/push",
            post(|Json(body): Json<Value>| async move {
                assert_eq!(body["ack_command_ids"], json!([]));
                assert_eq!(body["ack_failed_event_ids"], json!([]));
                assert_eq!(body["sync_interval_secs"], 15);
                assert_eq!(body["snapshot"]["quotas"][0]["id"], "antigravity:codex");
                assert_eq!(
                    body["snapshot"]["credits"]["antigravity_ai_credits"]["status"],
                    "ok"
                );
                Json(json!({"ok":true}))
            }),
        );
        let task = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        for topic in ["ok", "quota", "codex"] {
            let dir =
                std::env::temp_dir().join(format!("mana-topic-{}", getrandom::u64().unwrap()));
            let mut config = json!({"relay":{"url":base,"enabled":true,"token":"fixture-relay","interval_seconds":15},"ntfy":{"topic":topic}});
            let app = App::new(config.clone(), dir.clone());
            app.ingest(&json!({"source":"manual","ai_credits_remaining":10,"buckets":[{"bucket_id":"codex","remaining_percent":50}]})).await?;
            assert!(sync_relay_once(&app).await?);
            config["relay"]["url"] = json!("http://example.invalid");
            let error = sync_relay_once(&App::new(config, dir)).await.unwrap_err();
            assert!(error.to_string().contains("HTTPS"));
        }
        assert!(
            rotate_relay_token("http://example.invalid", "old", "new")
                .await
                .unwrap_err()
                .to_string()
                .contains("HTTPS")
        );
        task.abort();
        Ok(())
    }

    #[tokio::test]
    async fn failed_fallback_is_retried_without_blocking_other_acks() -> Result<()> {
        let dir = std::env::temp_dir().join(format!("mana-fallback-{}", getrandom::u64().unwrap()));
        let config = json!({"relay":{"url":"https://relay.invalid"},"ntfy":{"mode":"always","topic":"demo","server_url":"http://invalid"}});
        let app = App::new(config.clone(), dir.clone());
        app.notifier
            .persist(&[json!({"event_id":"retry"})], now())?;
        let response = json!({"fcm_status":{"failed_event_ids":["retry","expired"]},
            "pending_commands":[{"command_id":"queued","type":"test_push","payload":{"channel":"event"}}]});
        let err = process_reply(&app, &config, &response, &Value::Null)
            .await
            .unwrap_err();
        assert!(err.is::<Incomplete>());
        let saved = mana_core::read_json(&dir.join(RECEIPTS))?;
        assert_eq!(saved["commands"], json!(["queued"]));
        assert_eq!(saved["failed"], json!(["expired"]));
        app.patch(&json!({"ntfy":{"mode":"off"}}))?;
        process_reply(&app, &app.config(), &response, &saved).await?;
        let saved = mana_core::read_json(&dir.join(RECEIPTS))?;
        assert_eq!(saved["failed"], json!(["retry", "expired"]));
        assert_eq!(app.notifier.events(0, 10).len(), 2);
        Ok(())
    }

    #[tokio::test]
    async fn acknowledges_only_committed_work_and_survives_disconnect_and_restart() -> Result<()> {
        use axum::http::StatusCode;
        use std::sync::{
            Arc,
            atomic::{AtomicUsize, Ordering},
        };
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let base = format!("http://{}", listener.local_addr()?);
        let requests = Arc::new(AtomicUsize::new(0));
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let router = Router::new().route("/api/v1/relay/push",post(move |Json(body):Json<Value>| {
            let round = requests.fetch_add(1,Ordering::SeqCst);
            tx.send(body).unwrap();
            async move {
                let replay = json!({"type":"test_push","command_id":"push","payload":{"channel":"event"}});
                let settings = json!({"type":"settings_patch","command_id":"settings","payload":{"ntfy":{"mode":"fallback"}}});
                let reply = match round {
                    0 => json!({"pending_commands":[
                        {"type":"settings_patch","command_id":"invalid","payload":{"server":{}}},
                        settings, replay, replay,
                        {"type":"antigravity_ingest","command_id":"bad_sample","payload":{"product":"unknown"}},
                        {"type":"antigravity_ingest","command_id":"ingest","payload":{"source":"manual","buckets":[{"bucket_id":"a","remaining_percent":80}]}}
                    ], "fcm_status":{"failed_event_ids":["f1","f1","f2"]}}),
                    1 => return (StatusCode::SERVICE_UNAVAILABLE, Json(json!({}))),
                    2 => json!({"pending_commands":[replay, settings,
                        {"type":"settings_patch","command_id":"invalid","payload":{"ntfy":{"fallback_timeout_seconds":90}}}]}),
                    _ => json!({"ok":true}),
                };
                (StatusCode::OK, Json(reply))
            }
        }));
        let task = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        let dir = std::env::temp_dir().join(format!("mana-ack-{}", getrandom::u64().unwrap()));
        let config = json!({"relay":{"url":base,"enabled":true,"token":"fixture-relay","sync_interval_secs":17}});
        let app = App::new(config, dir.clone());
        assert!(sync_relay_once(&app).await.is_err());
        let first = rx.recv().await.unwrap();
        assert_eq!(first["sync_interval_secs"], 17);
        assert_eq!(first["ack_command_ids"], json!([]));
        assert_eq!(first["ack_failed_event_ids"], json!([]));
        assert_eq!(app.config()["ntfy"]["mode"], "fallback");
        assert_eq!(app.snapshot()["quotas"][0]["id"], "antigravity:a");
        app.patch(&json!({"ntfy":{"mode":"off"}}))?;
        assert!(sync_relay_once(&app).await.is_err());
        let app = App::new(mana_core::read_json(&dir.join("config.json"))?, dir);
        assert!(sync_relay_once(&app).await?);
        for _ in 0..2 {
            let request = rx.recv().await.unwrap();
            assert_eq!(
                request["ack_command_ids"],
                json!(["settings", "push", "ingest"])
            );
            assert_eq!(request["ack_failed_event_ids"], json!(["f1", "f2"]));
        }
        assert_eq!(app.config()["ntfy"]["mode"], "off");
        assert_eq!(app.config()["ntfy"]["fallback_timeout_seconds"], 90);
        assert_eq!(app.notifier.events(0, 10).len(), 1);
        assert!(sync_relay_once(&app).await?);
        let last = rx.recv().await.unwrap();
        assert_eq!(
            last["ack_command_ids"],
            json!(["push", "settings", "invalid"])
        );
        assert_eq!(last["ack_failed_event_ids"], json!([]));
        task.abort();
        Ok(())
    }

    #[tokio::test]
    async fn pushes_and_rotation_reuse_one_loopback_connection() -> Result<()> {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let url = format!("http://{}", listener.local_addr()?);
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let handler = move |ConnectInfo(peer): ConnectInfo<SocketAddr>,
                            headers: HeaderMap,
                            Json(_): Json<Value>| {
            let tx = tx.clone();
            async move {
                assert_eq!(
                    headers["user-agent"],
                    concat!("ManaMoeDaemon/", env!("CARGO_PKG_VERSION"))
                );
                tx.send(peer).unwrap();
                Json(json!({"ok":true}))
            }
        };
        let router = Router::new()
            .route("/api/v1/relay/push", post(handler.clone()))
            .route("/api/v1/relay/token", post(handler));
        let task = tokio::spawn(async move {
            axum::serve(
                listener,
                router.into_make_service_with_connect_info::<SocketAddr>(),
            )
            .await
            .unwrap()
        });
        let dir =
            std::env::temp_dir().join(format!("mana-keepalive-{}", getrandom::u64().unwrap()));
        let app = App::new(
            json!({"relay":{"enabled":true,"url":url,"token":"fixture-relay"}}),
            dir,
        );
        assert!(sync_relay_once(&app).await?);
        rotate_relay_token(&url, "fixture-relay", &"x".repeat(16)).await?;
        assert!(sync_relay_once(&app).await?);
        let first = rx.recv().await.unwrap();
        assert_eq!(rx.recv().await, Some(first));
        assert_eq!(rx.recv().await, Some(first));
        task.abort();
        Ok(())
    }

    #[tokio::test]
    async fn rotation_rejects_unconfirmed_success_and_redacts_upstream_errors() -> Result<()> {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let url = format!("http://{}", listener.local_addr()?);
        let router = Router::new().route(
            "/{status}/api/v1/relay/token",
            post(
                |axum::extract::Path(status): axum::extract::Path<u16>| async move {
                    (
                        axum::http::StatusCode::from_u16(status).unwrap(),
                        "private upstream details",
                    )
                },
            ),
        );
        let task = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        for (status, expected) in [
            (200, "无效的令牌同步结果"),
            (302, "HTTP 302"),
            (400, "拒绝了新令牌格式"),
            (401, "鉴权失败"),
            (403, "鉴权失败"),
            (404, "请先升级"),
            (503, "HTTP 503"),
        ] {
            let error =
                rotate_relay_token(&format!("{url}/{status}/"), "private-old", "private-new")
                    .await
                    .unwrap_err()
                    .to_string();
            assert!(error.contains(expected));
            assert!(!error.contains("private") && !error.contains(&url));
        }
        task.abort();
        Ok(())
    }

    #[tokio::test]
    async fn push_snapshot_and_process_commands() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let router=Router::new().route("/api/v1/relay/push",post(|h:HeaderMap,Json(body):Json<Value>|async move{
            assert_eq!(h["authorization"],"Bearer example-relay");
            assert_eq!(body["snapshot"]["schema_version"],1);
            assert!(body["settings"]["rules"].is_object());
            assert!(!body.to_string().contains("example-"));
            Json(json!({"client_heartbeats":{"android":now()},"fcm_status":{"enabled":true,"devices":1,"failed_event_ids":["unknown"]},
                "pending_commands":[{"type":"settings_patch","payload":{"server":{}}},
                {"type":"settings_patch","payload":{"ntfy":{"mode":"fallback"}}},
                {"type":"antigravity_ingest","payload":{"source":"manual","buckets":[{"bucket_id":"test","duration_minutes":300,"remaining_percent":35}]}},
                {"type":"test_push","payload":{"channel":"event"}}]}))
        }));
        let task = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        let dir = std::env::temp_dir().join(format!("mana-relay-{}", getrandom::u64().unwrap()));
        let app = App::new(
            json!({"server":{"token":"example-api"},"relay":{"enabled":true,"url":format!("http://{addr}/"),"token":"example-relay"}}),
            dir.clone(),
        );
        assert!(sync_relay_once(&app).await.unwrap());
        task.abort();
        let snap = app.snapshot();
        assert_eq!(snap["daemon"]["ntfy_mode"], "fallback");
        assert_eq!(snap["quotas"][0]["provider"], "antigravity");
        assert_eq!(snap["recent_events"][0]["title"], "Mana Moe 云中继测试");
        std::fs::remove_dir_all(dir).unwrap();
    }
}

#[cfg(test)]
#[tokio::test]
async fn round_trip_with_rust_relay() {
    let dir = std::env::temp_dir().join(format!("mana-roundtrip-{}", getrandom::u64().unwrap()));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let router =
        mana_moe_relay::router(&dir.join("cloud"), "fixture-relay", &dir.join("absent")).unwrap();
    let task = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    let app = App::new(
        json!({"server":{"token":"fixture-pc"},"relay":{"enabled":true,"url":url,"token":"fixture-relay"}}),
        dir.join("pc"),
    );
    let client = Client::builder().no_proxy().build().unwrap();
    for (method, path, body) in [
        ("PATCH", "settings", json!({"ntfy":{"mode":"fallback"}})),
        (
            "POST",
            "client/heartbeat",
            json!({"client_id":"fixture-android"}),
        ),
        (
            "POST",
            "antigravity/ingest",
            json!({"source":"manual","buckets":[{"bucket_id":"test","duration_minutes":300,"remaining_percent":35}]}),
        ),
        ("POST", "test-push", json!({"channel":"both"})),
    ] {
        client
            .request(method.parse().unwrap(), format!("{url}/api/v1/{path}"))
            .bearer_auth("fixture-relay")
            .json(&body)
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap();
    }
    for _ in 0..2 {
        assert!(sync_relay_once(&app).await.unwrap());
    }
    let snapshot: Value = client
        .get(format!("{url}/api/v1/snapshot"))
        .bearer_auth("fixture-relay")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(snapshot["daemon"]["ntfy_mode"], "fallback");
    assert_eq!(snapshot["quotas"][0]["provider"], "antigravity");
    assert_eq!(snapshot["radar"]["status"], "disabled");
    assert_eq!(app.snapshot()["recent_events"].as_array().unwrap().len(), 1);
    task.abort();
    std::fs::remove_dir_all(dir).unwrap();
}
