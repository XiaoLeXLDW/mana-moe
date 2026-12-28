//! In-process only. The phone and relay APIs keep their smaller allowlist.
mod listener;
pub use listener::{Change, listen};

use crate::{
    App, agy,
    app::{PAIRING_TTL_SECONDS, generate_random_token},
    codex, logs, notify, pairing, relay,
};
use anyhow::{Context, Result, bail, ensure};
use mana_core::config::{default_config, safe_settings, validate_settings};
use qrcodegen::{QrCode, QrCodeEcc};
use reqwest::Url;
use serde_json::{Value, json};
use std::{
    fmt::Write,
    fs::{self, File},
    io::{ErrorKind, Read, Seek, SeekFrom},
    path::Path,
};

const MASK: &str = "••••••••";
const SECRETS: [&str; 4] = ["server.token", "relay.token", "ntfy.token", "ntfy.topic"];

fn masked(config: &Value) -> Value {
    let defaults = default_config();
    let mut view = json!({
        "server":defaults["server"],
        "relay":{"enabled":false,"url":"","token":"","interval_seconds":5},
        "ntfy":defaults["ntfy"],
        "codex":{"executable":"codex"},
        "antigravity":{"executable":""},
        "radar":{"enabled":false},
    });
    for (section, fields) in view.as_object_mut().unwrap() {
        for (field, value) in fields.as_object_mut().unwrap() {
            if let Some(v) = config[section.as_str()].get(field) {
                *value = v.clone();
            }
        }
    }
    for secret in SECRETS {
        let (section, key) = secret.split_once('.').unwrap();
        view[section][key] = if config[section][key].as_str().is_some_and(|s| !s.is_empty()) {
            MASK.into()
        } else {
            "".into()
        };
    }
    view["relay"]["interval_seconds"] = relay::sync_interval_secs(config).into();
    view["rules"] = safe_settings(config)["rules"].take();
    view
}

fn valid_ntfy_url(text: &str) -> bool {
    let Ok(url) = Url::parse(text) else {
        return false;
    };
    url.scheme() == "https"
        && url.host().is_some()
        && url.username().is_empty()
        && url.password().is_none()
        && url.query().is_none()
        && url.fragment().is_none()
        && !text.contains(['\\', '@'])
        && !text.contains(char::is_whitespace)
        && !text.contains(char::is_control)
        && url.port() != Some(0)
}

fn executable(path: &str) -> bool {
    let path = Path::new(path);
    path.is_absolute()
        && path
            .extension()
            .is_some_and(|s| s.eq_ignore_ascii_case("exe"))
        && path.is_file()
}

fn validate(config: &Value, patch: &Value) -> Result<Value> {
    let mut next = config.clone();
    let mut public = json!({});
    for (section, changes) in patch.as_object().context("无效配置")? {
        let section = section.as_str();
        ensure!(
            matches!(
                section,
                "server" | "ntfy" | "relay" | "codex" | "antigravity" | "radar" | "rules"
            ),
            "未知配置分组"
        );
        ensure!(
            next[section].is_object() || next[section].is_null(),
            "配置分组格式无效"
        );
        for (key, value) in changes.as_object().context("无效更改")? {
            let key = key.as_str();
            let field = format!("{section}.{key}");
            if SECRETS.contains(&field.as_str()) && value == MASK {
                continue;
            }
            let text = value.as_str().unwrap_or_default();
            match (section, key) {
                ("rules", _) | ("ntfy", "mode" | "fallback_timeout_seconds") => {
                    public[section][key] = value.clone();
                    continue;
                }
                ("server", "port") => ensure!(
                    matches!(value.as_u64(), Some(1024..=65535)),
                    "server.port: 端口应为 1024 至 65535 的整数"
                ),
                ("server", "host") => ensure!(
                    matches!(text, "127.0.0.1" | "0.0.0.0"),
                    "server.host: 请选择有效的访问范围"
                ),
                ("relay" | "radar", "enabled") => {
                    ensure!(value.is_boolean(), "{field}: 无效的开关值")
                }
                ("relay", "interval_seconds" | "sync_interval_secs") => ensure!(
                    matches!(value.as_u64(), Some(3..=86400)),
                    "{field}: 请输入 3 至 86400 的整数"
                ),
                ("relay", "url") => ensure!(value.is_string(), "{field}: 无效的中继地址"),
                ("ntfy", "server_url") => {
                    ensure!(valid_ntfy_url(text), "{field}: 请填写有效的 HTTPS 地址")
                }
                ("relay" | "ntfy", "token") => ensure!(
                    value.is_string() && text.bytes().all(|b| b.is_ascii_graphic()),
                    "{field}: 令牌须为不含空格的可打印 ASCII 字符"
                ),
                ("ntfy", "topic") => ensure!(
                    value.is_string()
                        && !matches!(text, "." | "..")
                        && !text.contains(char::is_whitespace)
                        && !text.contains(char::is_control),
                    "{field}: 主题格式无效"
                ),
                ("codex" | "antigravity", "executable") => ensure!(
                    value.is_string()
                        && (text.is_empty()
                            || (section == "codex" && text == "codex")
                            || executable(text)),
                    "{field}: 请选择存在的 .exe 文件"
                ),
                _ => bail!("不支持修改此设置"),
            }
            next[section][key] = value.clone();
            if field == "relay.interval_seconds"
                && config["relay"].get("sync_interval_secs").is_some()
            {
                next["relay"]["sync_interval_secs"] = value.clone();
            }
        }
    }
    let next = validate_settings(&next, &public).context("通知规则、通知模式或超时设置无效")?;
    relay::validate_config(&next)?;
    if patch.get("ntfy").is_some()
        && matches!(next["ntfy"]["mode"].as_str(), Some("always" | "fallback"))
    {
        ensure!(
            next["ntfy"]["topic"]
                .as_str()
                .is_some_and(|s| !s.is_empty()),
            "ntfy.topic: 启用通知时请填写主题"
        );
    }
    Ok(next)
}

fn relay_base(config: &Value) -> &str {
    config["relay"]["url"]
        .as_str()
        .unwrap_or_default()
        .trim_end_matches('/')
}

fn check_destination(config: &Value, next: &Value) -> Result<()> {
    let previous = relay_base(config);
    let destination = relay_base(next);
    // A masked value (or the implicit shared token) must not follow a URL edit,
    // even if the user saves the address while the relay is disabled.
    if previous != destination
        && !destination.is_empty()
        && (!previous.is_empty()
            || config["relay"]["token"]
                .as_str()
                .is_some_and(|s| !s.is_empty()))
    {
        ensure!(
            next["relay"]["token"]
                .as_str()
                .is_some_and(|s| !s.is_empty() && s != relay::effective_token(config)),
            "relay.token: 切换中继地址时请填写或生成一个新的独立令牌"
        );
    }
    Ok(())
}

fn tail(dir: &Path) -> Result<Value> {
    let mut file = match File::open(dir.join("logs/server.log")) {
        Ok(f) => f,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(json!([])),
        Err(e) => return Err(e.into()),
    };
    let start = file.metadata()?.len().saturating_sub(65536);
    file.seek(SeekFrom::Start(start))?;
    let mut bytes = Vec::new();
    file.take(65536).read_to_end(&mut bytes)?;
    let text = String::from_utf8_lossy(&bytes);
    let mut lines = text.lines().rev().take(300).collect::<Vec<_>>();
    lines.reverse();
    Ok(json!(lines))
}

pub fn qr(uri: &str) -> Result<String> {
    let code =
        QrCode::encode_text(uri, QrCodeEcc::Medium).map_err(|_| anyhow::anyhow!("配对地址过长"))?;
    let size = code.size() + 8;
    let mut svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="-4 -4 {size} {size}" shape-rendering="crispEdges"><rect x="-4" y="-4" width="{size}" height="{size}" fill="white"/><path fill="black" d=""#
    );
    for y in 0..code.size() {
        for x in 0..code.size() {
            if code.get_module(x, y) {
                write!(svg, "M{x} {y}h1v1h-1z")?;
            }
        }
    }
    svg.push_str("\"/></svg>");
    Ok(svg)
}

fn get_pairing(app: &App, config: &Value) -> Result<Value> {
    let (code, exp) = app.issue_pairing_code(crate::now())?;
    let mut items = Vec::new();
    for c in pairing::candidates_with_code(config, &code, exp)? {
        items
            .push(json!({"name":c.name,"label":c.label,"lan":c.lan,"uri":c.uri,"svg":qr(&c.uri)?}));
    }
    Ok(json!({"candidates":items,"expires_at":exp,"ttl_seconds":PAIRING_TTL_SECONDS}))
}

const PENDING: &str = "pending-relay-rotation.json";

fn pending_rotation(app: &App) -> Result<Option<Value>> {
    match mana_core::read_json(&app.dir.join(PENDING)) {
        Ok(state) => Ok(Some(state)),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(_) => bail!("无法读取待确认的中继换绑记录"),
    }
}

fn clear_rotation(app: &App) -> Result<()> {
    fs::remove_file(app.dir.join(PENDING)).context("无法清理中继换绑记录")
}

pub async fn recover_rotation(app: &App) -> Result<bool> {
    let _guard = app.rotation.lock().await;
    let Some(state) = pending_rotation(app)? else {
        return Ok(false);
    };
    recover_locked(app, &state).await
}

async fn recover_locked(app: &App, state: &Value) -> Result<bool> {
    let config = app.config();
    let url = state["url"].as_str().context("中继换绑记录缺少地址")?;
    let token = state["token"]
        .as_str()
        .filter(|t| valid_token(t))
        .context("中继换绑记录无效")?;
    relay::parse_url(url)?;
    // Merge only the intended relay fields, preserving phone edits and other settings.
    let mut next = config.clone();
    for key in ["url", "enabled", "interval_seconds", "sync_interval_secs"] {
        if let Some(value) = state["relay"].get(key) {
            next["relay"][key] = value.clone();
        }
    }
    if state["shared"] == true {
        next["relay"]["token"] = "".into();
        if state["server_rotation"] == true {
            next["server"]["token"] = token.into();
        }
        ensure!(
            next["server"]["token"] == token,
            "本机令牌已更改，已保留待确认的换绑记录"
        );
    } else {
        next["relay"]["token"] = token.into();
    }
    ensure!(
        relay_base(&next) == url
            && (next == config || state["previous_url"] == relay_base(&config)),
        "中继地址已更改，已保留待确认的换绑记录"
    );
    relay::validate_config(&next)?;
    if !relay::probe_token(url, token).await? {
        clear_rotation(app)?;
        return Ok(false);
    }
    if next != config {
        app.commit(&config, next)?;
    }
    clear_rotation(app)?;
    logs::info("Pending relay token rotation confirmed");
    Ok(true)
}

fn valid_token(token: &str) -> bool {
    (16..=256).contains(&token.len()) && token.bytes().all(|b| b.is_ascii_graphic())
}

async fn sync_token(app: &App, config: &Value, next: &Value, old: &str) -> Result<()> {
    let url = relay_base(next);
    relay::parse_url(url)?;
    check_destination(config, next)?;
    let new = relay::effective_token(next);
    ensure!(
        valid_token(new),
        "relay.token: 令牌须为 16 至 256 个不含空格的可打印 ASCII 字符"
    );
    let mut pending = json!({"url":url, "previous_url":relay_base(config), "token":new,
        "created_at":crate::now(), "shared":next["relay"]["token"].as_str().unwrap_or_default().is_empty(),
        "server_rotation":next["server"]["token"] != config["server"]["token"],
        "relay":{}});
    for key in ["url", "enabled", "interval_seconds", "sync_interval_secs"] {
        if next["relay"][key] != config["relay"][key] {
            pending["relay"][key] = next["relay"][key].clone();
        }
    }
    // create_json publishes atomically and never overwrites an unresolved token.
    mana_core::create_json(&app.dir.join(PENDING), &pending).context("无法保存待确认的换绑记录")?;
    if let Err(e) = relay::rotate_relay_token(url, old, new).await {
        if e.downcast_ref::<reqwest::Error>()
            .is_some_and(|err| err.status().is_some())
        {
            clear_rotation(app)?;
            return Err(e);
        }
        bail!("{e}，已保存待确认的令牌，重试或重启时将验证换绑结果");
    }
    if let Err(e) = app.commit(config, next.clone()) {
        // A phone PATCH or disk failure can still prevent publication after remote success.
        if old != new && relay::rotate_relay_token(url, new, old).await.is_err() {
            bail!("本机保存失败，已保留待确认的令牌，请重试或重启");
        }
        clear_rotation(app)?;
        return Err(e);
    }
    if next == config {
        app.relay_refresh.notify_one();
    }
    clear_rotation(app)
}

pub async fn dispatch(app: &App, method: &str, params: &Value) -> Result<Value> {
    if method == "get_pairing" {
        // Issue the code and choose its addresses from the same committed settings.
        let _guard = app.rotation.lock().await;
        return get_pairing(app, &app.config());
    }
    let guard = if matches!(
        method,
        "save_config" | "sync_relay_token" | "regenerate_token"
    ) {
        Some(app.rotation.lock().await)
    } else {
        None
    };
    let pending = if guard.is_some() {
        pending_rotation(app)?
    } else {
        None
    };
    if let Some(state) = &pending
        && (method == "sync_relay_token"
            || (method == "regenerate_token" && params["sync_relay"] != false))
        && recover_locked(app, state).await?
    {
        let restored = app.config();
        let same_request = if method == "sync_relay_token" {
            validate(&restored, &json!({"relay":params["relay"]}))?["relay"] == restored["relay"]
        } else {
            state["server_rotation"] == true
        };
        ensure!(same_request, "已恢复上次中继换绑，请核对设置后再提交新更改");
        return Ok(masked(&restored));
    }
    let config = app.config();
    match method {
        "get_overview" => {
            let mut snapshot = app.snapshot();
            snapshot["relay"] = app.relay_status();
            snapshot["rules"] = safe_settings(&config)["rules"].take();
            snapshot["paths"] = json!({
                "codex":codex::resolve_codex_executable("").is_some(),
                "antigravity":agy::resolve_agy_executable("").is_some(),
            });
            Ok(snapshot)
        }
        "get_config" => Ok(masked(&config)),
        "reveal_secret" => {
            let field = params["field"].as_str().context("未指定字段")?;
            ensure!(SECRETS.contains(&field), "不可查看此字段");
            let (section, key) = field.split_once('.').unwrap();
            Ok(config[section][key].as_str().unwrap_or_default().into())
        }
        "save_config" => {
            let next = validate(&config, params)?;
            check_destination(&config, &next)?;
            ensure!(
                pending.is_none()
                    || next["relay"] == config["relay"]
                    || params["relay"] == json!({"enabled":false}),
                "上次换绑尚未确认，请先重试同步中继令牌"
            );
            if next["server"]["host"] != config["server"]["host"]
                || next["server"]["port"] != config["server"]["port"]
            {
                listener::change(app, config, next).await?;
            } else {
                app.commit(&config, next)?;
            }
            logs::info("Settings applied");
            Ok(masked(&app.config()))
        }
        "generate_token" => Ok(generate_random_token()?.into()),
        "regenerate_token" => {
            let relay = &config["relay"];
            let shared = relay["enabled"] == true
                && relay["url"].as_str().is_some_and(|s| !s.trim().is_empty())
                && relay["token"].as_str().unwrap_or_default().is_empty();
            let sync = match params["sync_relay"] {
                Value::Null => shared,
                Value::Bool(sync) => sync && shared,
                _ => bail!("无效的同步选项"),
            };
            let mut next = config.clone();
            // Explicit local-only fallback after a lost reply uses the same random token.
            next["server"]["token"] = match pending_rotation(app)? {
                Some(p)
                    if !sync && p["server_rotation"] == true && p["url"] == relay_base(&config) =>
                {
                    p["token"]
                        .as_str()
                        .filter(|t| valid_token(t))
                        .context("中继换绑记录无效")?
                        .into()
                }
                Some(_) => bail!("上次换绑尚未确认，请先重试同步中继令牌"),
                None => generate_random_token()?.into(),
            };
            if sync {
                sync_token(app, &config, &next, relay::effective_token(&config)).await?;
                logs::info("Token rotated and synced to relay");
            } else {
                app.commit(&config, next)?;
                logs::info("Server token regenerated");
            }
            Ok(masked(&app.config()))
        }
        "sync_relay_token" => {
            let next = validate(&config, &json!({"relay":params["relay"]}))?;
            let current = params["current_relay_token"]
                .as_str()
                .filter(|s| !s.is_empty() && *s != MASK && s.bytes().all(|b| b.is_ascii_graphic()));
            ensure!(
                relay_base(&config) == relay_base(&next) || current.is_some(),
                "切换中继地址时请单独填写目标中继当前令牌"
            );
            let old = current.unwrap_or_else(|| relay::effective_token(&config));
            sync_token(app, &config, &next, old).await?;
            logs::info("Relay token synced");
            Ok(masked(&app.config()))
        }
        "test_ntfy" => {
            let next = validate(&config, params)?;
            ensure!(
                next["ntfy"]["topic"]
                    .as_str()
                    .is_some_and(|s| !s.is_empty()),
                "ntfy.topic: 测试前请填写主题"
            );
            notify::send_ntfy(
                &next["ntfy"],
                &json!({"title":"Mana Moe","message":"这是一条来自 Mana Moe 的测试通知"}),
            )
            .await
            .map_err(|_| anyhow::anyhow!("测试失败，请检查 ntfy 地址、主题、令牌和网络连接"))?;
            Ok(true.into())
        }
        "refresh_now" => {
            app.refresh();
            Ok(true.into())
        }
        "tail_logs" => tail(&app.dir),
        "clear_logs" => {
            logs::clear(&app.dir).context("清空日志失败，请检查目录权限")?;
            Ok(true.into())
        }
        _ => bail!("未知操作"),
    }
}

#[cfg(test)]
mod tests;
