use crate::{App, http::contains_secret, now};
use anyhow::{Result, ensure};
use mana_core::config::safe_settings;
use reqwest::{Client, Url, redirect};
use serde_json::{Value, json};
use std::{sync::OnceLock, time::Duration};

fn client(base: &str) -> Result<&'static Client> {
    static DIRECT: OnceLock<reqwest::Result<Client>> = OnceLock::new();
    static DEFAULT: OnceLock<reqwest::Result<Client>> = OnceLock::new();
    let local = Url::parse(base)
        .is_ok_and(|url| matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]")));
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
    match response.status().as_u16() {
        200 => (),
        400 => bail!("云中继拒绝了新令牌格式（HTTP 400）"),
        code @ (401 | 403) => {
            bail!("云中继鉴权失败（HTTP {code}）：服务器当前令牌与本机旧令牌不一致")
        }
        404 => bail!("云中继不支持在线换绑令牌（HTTP 404），请先升级服务器端 mana-moe-relay"),
        code => bail!("云中继返回 HTTP {code}"),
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

pub fn effective_token(config: &Value) -> &str {
    config["relay"]["token"]
        .as_str()
        .filter(|s| !s.is_empty())
        .or_else(|| config["server"]["token"].as_str())
        .unwrap_or_default()
}

pub async fn sync_relay_once(app: &App) -> Result<bool> {
    let config = app.config();
    let relay = &config["relay"];
    let base = relay["url"]
        .as_str()
        .unwrap_or_default()
        .trim()
        .trim_end_matches('/');
    let token = effective_token(&config).trim();
    if relay["enabled"] != true || base.is_empty() || token.is_empty() {
        return Ok(false);
    }
    let payload = json!({"snapshot":app.snapshot(),"settings":safe_settings(&config)});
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
    let current = app.config();
    if current["relay"] != config["relay"]
        || current["server"]["token"] != config["server"]["token"]
    {
        return Ok(false);
    }
    process_reply(app, &reply).await;
    let count = &reply["fcm_status"]["devices"];
    let devices = count.as_u64().or_else(|| count.as_str()?.parse().ok());
    app.update_relay(&config, json!({"last_sync_at":now(),"fcm_devices":devices}));
    Ok(true)
}

async fn process_reply(app: &App, reply: &Value) {
    let config = app.config();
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
        for id in fcm["failed_event_ids"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .filter(|s| !s.is_empty())
        {
            let _ = app.notifier.deliver_ntfy_fallback(&config, id, now()).await;
        }
    }
    let empty = json!({});
    for cmd in reply["pending_commands"].as_array().into_iter().flatten() {
        let body = cmd
            .get("payload")
            .filter(|v| v.is_object())
            .unwrap_or(&empty);
        if contains_secret(&config, body) {
            continue;
        }
        match cmd["type"].as_str() {
            Some("settings_patch") => {
                let _ = app.patch(body);
            }
            Some("antigravity_ingest") => {
                let _ = app.ingest_from(body, true).await;
            }
            Some("test_push") => {
                let channel = body.get("channel").map_or(Some("both"), Value::as_str);
                if let Some(ch @ ("both" | "ntfy" | "event")) = channel {
                    let event = json!({"kind":"test","title":"Mana Moe 云中继测试","message":"来自云中继的测试推送"});
                    let _ = app.notifier.record(&app.config(), &event, ch, now()).await;
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{Json, Router, extract::ConnectInfo, http::HeaderMap, routing::post};
    use std::net::SocketAddr;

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
