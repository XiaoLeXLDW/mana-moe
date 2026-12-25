use super::*;
use crate::{http, runtime};
use mana_core::{atomic_json, read_json};
use std::{path::PathBuf, time::Duration};
use tokio::net::{TcpListener, TcpStream};

fn fixture(port: u16) -> App {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../../.local/tests")
        .join(format!("desktop-{}", getrandom::u64().unwrap()));
    let mut config = default_config();
    config["server"] = json!({"port":port,"host":"127.0.0.1","token":"private-api"});
    config["ntfy"]["topic"] = json!("private-topic");
    config["ntfy"]["token"] = json!("private-ntfy");
    config["relay"] = json!({"token":"private-relay"});
    config["other"] = json!({"credential":"private-other"});
    atomic_json(&dir.join("config.json"), &config).unwrap();
    App::new(config, dir)
}

#[tokio::test]
async fn read_save_reveal_rotate() -> Result<()> {
    let app = fixture(18746);
    let mut draft = dispatch(&app, "get_config", &Value::Null).await?;
    assert!(!draft.to_string().contains("private-"));
    for field in SECRETS {
        let (section, key) = field.split_once('.').unwrap();
        assert_eq!(draft[section][key], MASK);
        assert_eq!(
            dispatch(&app, "reveal_secret", &json!({"field":field})).await?,
            app.config()[section][key]
        );
    }
    assert!(
        dispatch(&app, "reveal_secret", &json!({"field":"other.credential"}))
            .await
            .is_err()
    );
    draft["rules"]["quiet_hours"]["enabled"] = true.into();
    draft["radar"]["enabled"] = true.into();
    draft["relay"]["token"] = "private-replacement".into();
    let saved = dispatch(&app, "save_config", &draft).await?;
    assert!(!saved.to_string().contains("private-"));
    assert_eq!(app.config()["relay"]["token"], "private-replacement");
    assert_eq!(app.config()["other"]["credential"], "private-other");
    assert_eq!(app.config()["ntfy"]["token"], "private-ntfy");
    assert_eq!(app.snapshot()["radar"]["status"], "unavailable");
    assert_eq!(app.config()["rules"]["quiet_hours"]["enabled"], true);
    assert_eq!(
        dispatch(&app, "regenerate_token", &Value::Null).await?["server"]["token"],
        MASK
    );
    assert_ne!(app.config()["server"]["token"], "private-api");
    assert_eq!(read_json(&app.dir.join("config.json"))?, app.config());
    Ok(())
}

async fn cloud_fixture() -> Result<(App, PathBuf, tokio::task::JoinHandle<()>)> {
    let app = fixture(18746);
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let url = format!("http://{}/", listener.local_addr()?);
    let cloud = app.dir.join("cloud");
    let path = cloud.join("config.json");
    let token = generate_random_token()?;
    atomic_json(&path, &json!({"token":token}))?;
    let router =
        mana_moe_relay::router_with_config(&cloud, &token, &cloud.join("absent"), Some(&path))?;
    let original = app.config();
    let mut next = original.clone();
    next["server"]["token"] = token.into();
    next["relay"] = json!({"enabled":true,"url":url,"token":""});
    app.commit(&original, next)?;
    let task = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    Ok((app, path, task))
}

#[tokio::test]
async fn rotate_shared_then_independent_relay_token() -> Result<()> {
    let (app, path, task) = cloud_fixture().await?;
    let before = app.config();
    let rotated = dispatch(&app, "regenerate_token", &json!({"sync_relay":true})).await?;
    assert_eq!(rotated["server"]["token"], MASK);
    assert_eq!(rotated["relay"]["token"], "");
    let shared = app.config();
    assert_ne!(before["server"]["token"], shared["server"]["token"]);
    assert_eq!(read_json(&path)?["token"], shared["server"]["token"]);
    assert!(relay::sync_relay_once(&app).await?);

    let token = dispatch(&app, "generate_token", &Value::Null).await?;
    let text = token.as_str().unwrap();
    assert_eq!(text.len(), 43);
    assert_eq!(URL_SAFE_NO_PAD.decode(text)?.len(), 32);
    assert_ne!(token, dispatch(&app, "generate_token", &Value::Null).await?);
    assert_eq!(app.config(), shared);
    assert_eq!(read_json(&app.dir.join("config.json"))?, shared);
    let patch = json!({"relay":{"token":token,"interval_seconds":15}});
    let saved = dispatch(&app, "sync_relay_token", &patch).await?;
    assert_eq!(saved["relay"]["token"], MASK);
    assert_eq!(app.config()["server"], shared["server"]);
    assert_eq!(app.config()["relay"]["interval_seconds"], 15);
    assert_eq!(app.config()["relay"]["token"], token);
    assert_eq!(read_json(&path)?["token"], token);
    assert_eq!(read_json(&app.dir.join("config.json"))?, app.config());
    assert!(relay::sync_relay_once(&app).await?);

    // Even a masked, unchanged token must authenticate with the server.
    let again = json!({"relay":saved["relay"]});
    dispatch(&app, "sync_relay_token", &again).await?;
    let wrong = json!({"relay":saved["relay"],"current_relay_token":"wrong"});
    assert!(
        dispatch(&app, "sync_relay_token", &wrong)
            .await
            .unwrap_err()
            .to_string()
            .contains("401")
    );
    dispatch(&app, "regenerate_token", &Value::Null).await?;
    assert_ne!(app.config()["server"]["token"], shared["server"]["token"]);
    assert_eq!(read_json(&path)?["token"], token);
    assert!(relay::sync_relay_once(&app).await?);
    task.abort();
    Ok(())
}

#[tokio::test]
async fn failed_rotation_keeps_local_token_until_explicit_fallback() -> Result<()> {
    let (app, path, task) = cloud_fixture().await?;
    let original = app.config();
    let current = generate_random_token()?;
    relay::rotate_relay_token(
        original["relay"]["url"].as_str().unwrap(),
        relay::effective_token(&original),
        &current,
    )
    .await?;
    for params in [Value::Null, json!({"sync_relay":true})] {
        let error = dispatch(&app, "regenerate_token", &params)
            .await
            .unwrap_err()
            .to_string();
        assert_eq!(
            error,
            "云中继鉴权失败（HTTP 401）：服务器当前令牌与本机旧令牌不一致"
        );
        assert_eq!(app.config(), original);
        assert_eq!(read_json(&app.dir.join("config.json"))?, original);
    }
    for patch in [
        json!({"relay":{"enabled":false,"url":"http://example.org"}}),
        json!({"relay":{"token":"short"}}),
        json!({"relay":{"token":"x".repeat(257)}}),
        json!({"relay":{"token":"x ".repeat(16)}}),
    ] {
        assert!(dispatch(&app, "sync_relay_token", &patch).await.is_err());
        assert_eq!(app.config(), original);
    }
    dispatch(&app, "regenerate_token", &json!({"sync_relay":false})).await?;
    assert_ne!(app.config()["server"]["token"], original["server"]["token"]);
    assert_eq!(read_json(&path)?["token"], current);
    let recover = json!({"relay":{"token":""},"current_relay_token":current});
    dispatch(&app, "sync_relay_token", &recover).await?;
    assert_eq!(read_json(&path)?["token"], app.config()["server"]["token"]);
    assert!(relay::sync_relay_once(&app).await?);
    task.abort();
    Ok(())
}

#[tokio::test]
async fn conflicting_local_change_restores_remote_token() -> Result<()> {
    let (app, path, task) = cloud_fixture().await?;
    let previous = app.config();
    let mut next = previous.clone();
    next["server"]["token"] = generate_random_token()?.into();
    app.patch(&json!({"ntfy":{"fallback_timeout_seconds":30}}))?;
    assert!(
        sync_token(&app, &previous, &next, relay::effective_token(&previous))
            .await
            .is_err()
    );
    assert_eq!(read_json(&path)?["token"], previous["server"]["token"]);
    assert_eq!(app.config()["ntfy"]["fallback_timeout_seconds"], 30);
    assert!(relay::sync_relay_once(&app).await?);
    task.abort();
    Ok(())
}

#[tokio::test]
async fn clear_logs_removes_only_the_log_rotation() -> Result<()> {
    let app = fixture(18746);
    let folder = app.dir.join("logs");
    std::fs::create_dir_all(&folder)?;
    for name in ["server.log", "server.1.log", "server.2.log", "other.log"] {
        std::fs::write(folder.join(name), "INFO test\n")?;
    }
    for _ in 0..2 {
        dispatch(&app, "clear_logs", &Value::Null).await?;
        assert_eq!(std::fs::metadata(folder.join("server.log"))?.len(), 0);
        assert_eq!(dispatch(&app, "tail_logs", &Value::Null).await?, json!([]));
        assert!(!folder.join("server.1.log").exists());
        assert!(!folder.join("server.2.log").exists());
        assert_eq!(
            std::fs::read_to_string(folder.join("other.log"))?,
            "INFO test\n"
        );
    }
    Ok(())
}

#[test]
fn rejects_invalid_desktop_patches_and_preserves_phone_boundary() {
    let config = default_config();
    for patch in [
        json!({"server":{"port":1023}}),
        json!({"server":{"port":65536}}),
        json!({"server":{"host":"localhost"}}),
        json!({"server":{"token":"injected"}}),
        json!({"relay":{"enabled":true}}),
        json!({"relay":{"url":"http://localhost.example"}}),
        json!({"relay":{"url":"https://user:x@example.org"}}),
        json!({"relay":{"url":"http://[::2]"}}),
        json!({"relay":{"url":"https://example.org/?token=foo"}}),
        json!({"relay":{"interval_seconds":2}}),
        json!({"ntfy":{"server_url":"http://example.org"}}),
        json!({"ntfy":{"mode":"always"}}),
        json!({"ntfy":{"token":"abc\r\nxyz"}}),
        json!({"ntfy":{"fallback_timeout_seconds":0}}),
        json!({"antigravity":{"executable":"unknown.exe"}}),
        json!({"codex":{"executable":false}}),
        json!({"rules":{"quiet_hours":{"start":"24:30"}}}),
        json!({"rules":{"excluded_windows":["#"]}}),
        json!({"radar":{"enabled":1}}),
        json!({"other":{}}),
    ] {
        assert!(validate(&config, &patch).is_err(), "{patch}");
    }
    for patch in [
        json!({"server":{"port":1024,"host":"127.0.0.1"}}),
        json!({"ntfy":{"topic":"example","token":"secret","mode":"fallback"}}),
        json!({"relay":{"enabled":true,"url":"http://localhost:18749"}}),
        json!({"relay":{"enabled":true,"url":"https://cloud.example.org"}}),
        json!({"radar":{"enabled":true}}),
    ] {
        assert!(validate(&config, &patch).is_ok());
        assert!(validate_settings(&config, &patch).is_none());
    }
}

async fn health(port: u16) -> Result<()> {
    let url = format!("http://127.0.0.1:{port}/api/v1/health");
    let reply: Value = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(3))
        .build()?
        .get(&url)
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    assert_eq!(reply["ok"], true);
    eprintln!("{url} -> {reply}");
    Ok(())
}

// Set MANA_MOE_LIVE_SMOKE=1 to use the documented ports and run the relay
// failure probe. Neither branch launches external Codex or agy processes.
#[tokio::test]
async fn live_desktop_smoke() -> Result<()> {
    let live = std::env::var("MANA_MOE_LIVE_SMOKE").as_deref() == Ok("1");
    let socket = TcpListener::bind(("127.0.0.1", if live { 18746 } else { 0 })).await?;
    let busy = TcpListener::bind(("127.0.0.1", if live { 18747 } else { 0 })).await?;
    let old = socket.local_addr()?.port();
    let new = busy.local_addr()?.port();
    let app = fixture(old);
    eprintln!("Isolated data directory: {}", app.dir.display());
    let listener = listen(app.clone(), socket)?;
    let service = http::router(app.clone()).into_make_service_with_connect_info::<http::Peer>();
    let task = tokio::spawn(async move { axum::serve(listener, service).await });
    health(old).await?;
    let patch = json!({"server":{"port":new}});
    let error = dispatch(&app, "save_config", &patch).await.unwrap_err();
    assert!(error.to_string().starts_with("server.port"));
    assert_eq!(app.config()["server"]["port"], old);
    assert_eq!(read_json(&app.dir.join("config.json"))?, app.config());
    health(old).await?;
    let keep_alive = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(3))
        .build()?;
    let prior = format!("http://127.0.0.1:{old}/api/v1/health");
    let body: Value = keep_alive.get(&prior).send().await?.json().await?;
    assert_eq!(body["ok"], true);
    drop(busy);
    dispatch(&app, "save_config", &patch).await?;
    if let Ok(response) = keep_alive.get(&prior).send().await {
        assert_eq!(response.status(), reqwest::StatusCode::FORBIDDEN);
    }
    assert!(TcpStream::connect(("127.0.0.1", old)).await.is_err());
    health(new).await?;
    if live {
        for host in ["0.0.0.0", "127.0.0.1"] {
            dispatch(&app, "save_config", &json!({"server":{"host":host}})).await?;
            assert_eq!(app.config()["server"]["host"], host);
            eprintln!("scope {host}");
            health(new).await?;
        }
        let watcher = tokio::spawn(runtime::watch_relay(app.clone()));
        dispatch(
            &app,
            "save_config",
            &json!({"relay":{"enabled":true,"url":"http://127.0.0.1:9"}}),
        )
        .await?;
        tokio::time::timeout(Duration::from_secs(15), async {
            while !app.relay_status()["error"].is_string() {
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        })
        .await?;
        let status = dispatch(&app, "get_overview", &Value::Null).await?;
        eprintln!("relay {}", status["relay"]);
        assert!(status["relay"]["error"].is_string());
        dispatch(&app, "save_config", &json!({"relay":{"enabled":false}})).await?;
        let status = dispatch(&app, "get_overview", &Value::Null).await?;
        eprintln!("relay {}", status["relay"]);
        assert_eq!(status["relay"]["enabled"], false);
        assert!(status["relay"]["error"].is_null());
        watcher.abort();
    }
    task.abort();
    Ok(())
}
