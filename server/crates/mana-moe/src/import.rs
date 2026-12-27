//! Local-only migration. Never print values, arbitrary JSON keys or parse errors.
use anyhow::{Context, Result, anyhow, ensure};
use mana_core::{
    atomic_json,
    config::{default_config, validate_settings},
    create_json, read_json,
};
use serde_json::{Value, json};
use std::{io, path::Path};

const SECTIONS: [&str; 7] = [
    "server",
    "ntfy",
    "rules",
    "relay",
    "codex",
    "antigravity",
    "radar_notifications",
];

fn migrate(current: &Value, source: &Value) -> Result<Value> {
    ensure!(current.is_object(), "invalid destination config");
    let mut next = current.clone();
    ensure!(
        source["server"]["token"]
            .as_str()
            .is_some_and(|s| { !s.is_empty() && s.trim() == s && !s.contains(char::is_control) }),
        "invalid server.token"
    );
    if next.get("server").is_none() {
        next["server"] = default_config()["server"].take();
    }
    ensure!(next["server"].is_object(), "invalid destination server");
    for field in ["token", "port", "host"] {
        if let Some(value) = source["server"].get(field) {
            next["server"][field] = value.clone();
        }
    }
    crate::port(&next)?;
    ensure!(
        next["server"]
            .get("host")
            .is_none_or(|v| v.as_str().is_some_and(|s| {
                !s.is_empty()
                    && !s.contains(['/', '?', '#', '@'])
                    && !s.contains(char::is_whitespace)
                    && !s.contains(char::is_control)
            })),
        "invalid server.host"
    );

    // Never combine an imported endpoint with an old credential, or send
    // the new server token to a relay absent from the source.
    next.as_object_mut().unwrap().remove("relay");
    for &section in &SECTIONS[1..] {
        if let Some(value) = source.get(section) {
            ensure!(value.is_object(), "invalid {section} section");
            next[section] = value.clone();
        }
    }
    for (section, field) in [
        ("ntfy", "topic"),
        ("ntfy", "token"),
        ("ntfy", "server_url"),
        ("relay", "token"),
        ("relay", "url"),
        ("codex", "executable"),
        ("antigravity", "executable"),
    ] {
        ensure!(
            next[section]
                .get(field)
                .is_none_or(|v| v.as_str().is_some_and(|s| !s.contains(char::is_control))),
            "invalid {section}.{field}"
        );
    }

    crate::relay::validate_config(&next)?;
    // Use exactly the HTTP validator for the public subset. The daemon also
    // stores local-only recovery thresholds and credentials in these sections.
    let mut patch = json!({"ntfy": {}, "rules": {}});
    for field in ["mode", "fallback_timeout_seconds"] {
        if let Some(value) = next["ntfy"].get(field) {
            patch["ntfy"][field] = value.clone();
        }
    }
    for field in default_config()["rules"].as_object().unwrap().keys() {
        if let Some(value) = next["rules"].get(field) {
            patch["rules"][field] = value.clone();
        }
    }
    validate_settings(&next, &patch).context("invalid rules or ntfy settings")
}

fn changes(current: &Value, next: &Value) -> String {
    let mut keys = std::collections::BTreeSet::new();
    let mut schema = default_config();
    schema["relay"] = json!({"enabled":false,"url":"","token":"","interval_seconds":5});
    schema["antigravity"]["executable"] = json!("");
    for section in SECTIONS {
        if current.get(section) == next.get(section) {
            continue;
        }
        let count = keys.len();
        let fields = [&current[section], &next[section]]
            .into_iter()
            .filter_map(Value::as_object)
            .flat_map(|obj| obj.keys());
        for field in fields {
            if current[section].get(field) != next[section].get(field) {
                // Private extensions may have arbitrary or sensitive keys.
                let name = if schema[section].get(field).is_some() {
                    field.as_str()
                } else {
                    "*"
                };
                keys.insert(format!("{section}.{name}"));
            }
        }
        if keys.len() == count {
            keys.insert(section.to_owned());
        }
    }
    keys.into_iter().collect::<Vec<_>>().join(", ")
}

pub fn run(dir: &Path, path: &Path, apply: bool) -> Result<()> {
    let source = read_json(path).map_err(|_| anyhow!("cannot read Python config JSON"))?;
    let target = dir.join("config.json");
    let (current, existing) = match read_json(&target) {
        Ok(value) => (value, true),
        Err(e) if e.kind() == io::ErrorKind::NotFound => (default_config(), false),
        Err(_) => anyhow::bail!("cannot read Rust config JSON"),
    };
    let next = migrate(&current, &source)?;
    if current == next {
        println!("No changes.");
        return Ok(());
    }
    println!("Changed keys (values masked): {}", changes(&current, &next));
    if !apply {
        println!("Dry run. Use --apply to write config.json.");
        return Ok(());
    }
    if existing {
        let name = format!("config.json.{}.bak", chrono::Utc::now().timestamp_micros());
        create_json(&dir.join(&name), &current)?;
        println!("Backup: {name}");
        atomic_json(&target, &next)?;
    } else {
        create_json(&target, &next)?;
    }
    println!("Imported config.json.");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn maps_only_daemon_sections_and_never_displays_sensitive_data() -> Result<()> {
        let mut current = default_config();
        current["rust_only"] = true.into();
        current["relay"] = json!({"enabled": true, "token": "private-old"});
        let source = json!({
            "server": {"token":"private-api","port":19001,"host":"127.0.0.1","extra":true},
            "ntfy": {"mode":"fallback","token":"private-ntfy","topic":"private-topic",
                "server_url":"https://private.invalid","private-key":"private-value"},
            "relay": {"enabled":true,"url":"https://private.invalid"},
            "codex": {"executable":"private-codex"},
            "antigravity": {"background_poll_enabled":false},
            "rules": {"quota_drop_step_percent":5,"recovery_min_samples":4},
            "radar_notifications":{"enabled":false},
            "unexpected":true
        });
        let next = migrate(&current, &source)?;
        assert_eq!(
            next["server"],
            json!({"token":"private-api","port":19001,"host":"127.0.0.1"})
        );
        assert_eq!(next["rust_only"], true);
        assert!(next.get("unexpected").is_none());
        for &section in &SECTIONS[1..] {
            assert_eq!(next[section], source[section]);
        }
        let report = changes(&current, &next);
        for field in [
            "server.token",
            "relay.url",
            "ntfy.token",
            "ntfy.topic",
            "rules.quota_drop_step_percent",
        ] {
            assert!(report.contains(field));
        }
        assert!(!report.contains("private"));
        assert_eq!(next, migrate(&next, &source)?);
        Ok(())
    }

    #[test]
    fn relay_url_must_be_secure_even_when_imported_disabled() {
        let mut source = json!({"server":{"token":"test"},"relay":{"enabled":false}});
        for url in [
            "http://example.org",
            "http://localhost.example",
            "http://127.0.0.2",
            "http://[::2]",
            "http://127.1",
            "http://2130706433",
            "https://example.org/?token=x",
        ] {
            source["relay"]["url"] = json!(url);
            assert!(migrate(&default_config(), &source).is_err(), "{url}");
        }
        source["relay"]["enabled"] = true.into();
        for url in [
            "https://example.org/path",
            "http://localhost:80",
            "http://127.0.0.1:1234",
            "http://[::1]:80",
        ] {
            source["relay"]["url"] = json!(url);
            assert!(migrate(&default_config(), &source).is_ok(), "{url}");
        }
    }

    #[test]
    fn rejects_bad_credentials_ports_and_public_settings() {
        for source in [
            json!({"server":{"token":" "}}),
            json!({"server":{"token":"test","port":65536}}),
            json!({"server":{"token":"test"},"ntfy":{"mode":"never"}}),
            json!({"server":{"token":"test"},"rules":{"quiet_hours":{"start":"25:00"}}}),
            json!({"server":{"token":"test"},"relay":5}),
        ] {
            assert!(migrate(&default_config(), &source).is_err());
        }
    }

    #[test]
    fn preview_is_read_only_and_apply_backs_up_once() -> Result<()> {
        let root = std::env::temp_dir().join(format!("mana-import-{}", getrandom::u64().unwrap()));
        let dir = root.join("rust");
        let target = dir.join("config.json");
        let path = root.join("python.json");
        create_json(&path, &json!({"server":{"token":"migrated"}}))?;
        run(&dir, &path, false)?;
        assert!(!dir.exists());
        let previous =
            json!({"server":{"token":"old"},"relay":{"enabled":true,"url":"https://old.invalid"}});
        create_json(&target, &previous)?;
        run(&dir, &path, false)?;
        assert_eq!(read_json(&target)?, previous);
        run(&dir, &path, true)?;
        run(&dir, &path, true)?;
        let saved = read_json(&target)?;
        assert_eq!(saved["server"]["token"], "migrated");
        assert!(saved.get("relay").is_none());
        let files = fs::read_dir(&dir)?.collect::<io::Result<Vec<_>>>()?;
        assert_eq!(files.len(), 2);
        let backup = files
            .iter()
            .find(|f| f.path().extension().is_some_and(|ext| ext == "bak"))
            .unwrap();
        assert_eq!(read_json(&backup.path())?, previous);
        fs::remove_dir_all(root)?;
        Ok(())
    }
}
