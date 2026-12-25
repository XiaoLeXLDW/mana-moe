//! In-process only. The phone and relay APIs keep their smaller allowlist.
mod listener;
pub use listener::{Change, listen};

use crate::{App, agy, codex, logs, notify, relay};
use anyhow::{Context, Result, bail, ensure};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use mana_core::config::{default_config, safe_settings, validate_settings};
use reqwest::Url;
use serde_json::{Value, json};
use std::{
    fs::File,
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
    view["rules"] = safe_settings(config)["rules"].take();
    view
}

fn valid_url(text: &str, relay: bool) -> bool {
    let Ok(url) = Url::parse(text) else {
        return false;
    };
    let local = matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"));
    (url.scheme() == "https" || (relay && local && url.scheme() == "http"))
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
                ("relay", "interval_seconds") => ensure!(
                    matches!(value.as_u64(), Some(3..=86400)),
                    "{field}: 请输入 3 至 86400 的整数"
                ),
                ("relay", "url") => ensure!(
                    value.is_string() && (text.is_empty() || valid_url(text, true)),
                    "{field}: 请填写 HTTPS 地址，本机可使用 HTTP"
                ),
                ("ntfy", "server_url") => {
                    ensure!(valid_url(text, false), "{field}: 请填写有效的 HTTPS 地址")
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
        }
    }
    let next = validate_settings(&next, &public).context("通知规则、通知模式或超时设置无效")?;
    if patch.get("relay").is_some() && next["relay"]["enabled"] == true {
        ensure!(
            next["relay"]["url"]
                .as_str()
                .is_some_and(|s| valid_url(s, true)),
            "relay.url: 请填写有效的中继地址"
        );
    }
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

fn generate_random_token() -> Result<String> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|_| anyhow::anyhow!("生成令牌失败"))?;
    Ok(URL_SAFE_NO_PAD.encode(bytes))
}

async fn sync_token(app: &App, config: &Value, next: &Value, old: &str) -> Result<()> {
    let url = next["relay"]["url"]
        .as_str()
        .filter(|url| valid_url(url, true))
        .context("relay.url: 请填写有效的中继地址")?;
    let new = relay::effective_token(next);
    ensure!(
        (16..=256).contains(&new.len()) && new.bytes().all(|b| b.is_ascii_graphic()),
        "relay.token: 令牌须为 16 至 256 个不含空格的可打印 ASCII 字符"
    );
    relay::rotate_relay_token(url, old, new).await?;
    if next == config {
        app.relay_refresh.notify_one();
    } else if let Err(e) = app.commit(config, next.clone()) {
        // A phone PATCH or disk failure can still prevent publication after remote success.
        if old != new && relay::rotate_relay_token(url, new, old).await.is_err() {
            bail!("本机保存失败，云中继令牌未能恢复，请在服务器上重置令牌");
        }
        return Err(e);
    }
    Ok(())
}

pub async fn dispatch(app: &App, method: &str, params: &Value) -> Result<Value> {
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
            next["server"]["token"] = generate_random_token()?.into();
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
            let old = params["current_relay_token"]
                .as_str()
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| relay::effective_token(&config));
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
