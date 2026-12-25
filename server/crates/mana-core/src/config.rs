//! Shared settings allowlist. Only the public subset is mutable over HTTP.
use serde_json::{Value, json};

fn public_rules() -> Value {
    json!({
        "quota_drop_step_percent":3, "low_quota_threshold_percent":20,
        "low_quota_drop_step_percent":1, "short_window_drop_step_percent":10,
        "short_window_low_drop_step_percent":5, "reset_notifications_enabled":true,
        "reset_time_notifications_enabled":true, "credit_expiry_notifications_enabled":true,
        "radar_notifications_enabled":true, "excluded_windows":[],
        "quiet_hours":{"enabled":false,"start":"01:00","end":"08:00"}
    })
}

/// The caller supplies a unique token before saving this template.
pub fn default_config() -> Value {
    let mut rules = public_rules();
    rules["excluded_windows"] = json!(["codex_bengalfox:primary:300"]);
    json!({
        "server":{"host":"0.0.0.0","port":18745,"token":""},
        "ntfy":{"mode":"off","server_url":"https://ntfy.sh","topic":"","token":"","fallback_timeout_seconds":180},
        "codex":{"executable":"codex","poll_interval_seconds":30,"timeout_seconds":15},
        "antigravity":{"stale_after_seconds":1800,"background_poll_enabled":true,"background_poll_interval_seconds":120},
        "rules":rules,
        "radar":{"enabled":false},
        "radar_notifications":{"enabled":true,"poll_interval_seconds":900}
    })
}

pub fn safe_settings(config: &Value) -> Value {
    let ntfy = &config["ntfy"];
    let mut rules = public_rules();
    for (key, value) in rules.as_object_mut().unwrap() {
        if key == "quiet_hours" {
            for (field, default) in value.as_object_mut().unwrap() {
                if let Some(current) = config["rules"][key].get(field) {
                    *default = current.clone();
                }
            }
        } else if let Some(current) = config["rules"].get(key) {
            *value = current.clone();
        }
    }
    json!({"ntfy":{
        "mode":ntfy.get("mode").cloned().unwrap_or(json!("off")),
        "topic_configured":ntfy["topic"].as_str().is_some_and(|s| !s.is_empty()),
        "fallback_timeout_seconds":ntfy.get("fallback_timeout_seconds").cloned().unwrap_or(json!(180))
    },"rules":rules})
}

fn clock_time(value: &Value) -> bool {
    matches!(
        value.as_str().map(str::as_bytes),
        Some([b'0'..=b'1', b'0'..=b'9', b':', b'0'..=b'5', b'0'..=b'9'])
            | Some([b'2', b'0'..=b'3', b':', b'0'..=b'5', b'0'..=b'9'])
    )
}

fn exclusions(value: &Value) -> bool {
    value.as_array().is_some_and(|windows| {
        windows.len() <= 500
            && windows.iter().all(|window| {
                window.as_str().is_some_and(|s| {
                    (1..=128).contains(&s.len())
                        && s.bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b"_:-".contains(&b))
                })
            })
    })
}

pub fn validate_settings(config: &Value, patch: &Value) -> Option<Value> {
    let defaults = public_rules();
    let mut result = config.clone();
    let root = result.as_object_mut()?;
    for key in patch.as_object()?.keys() {
        if !matches!(key.as_str(), "ntfy" | "rules") {
            return None;
        }
    }
    for section in ["ntfy", "rules"] {
        let target = root
            .entry(section)
            .or_insert_with(|| json!({}))
            .as_object_mut()?;
        let Some(changes) = patch.get(section) else {
            continue;
        };
        for (key, value) in changes.as_object()? {
            let valid = match (section, key.as_str()) {
                ("ntfy", "mode") => matches!(value.as_str(), Some("always" | "fallback" | "off")),
                ("ntfy", "fallback_timeout_seconds") => matches!(value.as_u64(), Some(1..=86400)),
                ("rules", "excluded_windows") => exclusions(value),
                ("rules", "quiet_hours") => {
                    let quiet = target
                        .entry(key.as_str())
                        .or_insert_with(|| defaults[key].clone())
                        .as_object_mut()?;
                    for (field, v) in value.as_object()? {
                        match field.as_str() {
                            "enabled" if v.is_boolean() => {}
                            "start" | "end" if clock_time(v) => {}
                            _ => return None,
                        }
                        quiet.insert(field.clone(), v.clone());
                    }
                    continue;
                }
                ("rules", _) if defaults[key].is_boolean() => value.is_boolean(),
                ("rules", _) if defaults[key].is_number() => {
                    value.as_f64().is_some_and(|x| (0.0..=100.0).contains(&x))
                }
                _ => false,
            };
            if !valid {
                return None;
            }
            target.insert(key.clone(), value.clone());
        }
    }
    Some(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn python_settings_parity() {
        let fixture: Value =
            serde_json::from_str(include_str!("../../../fixtures/settings.json")).unwrap();
        let mut defaults = fixture["defaults"].clone();
        // Unlike the Python daemon, Rust requires explicit opt-in to public polling.
        defaults["radar"] = json!({"enabled":false});
        assert_eq!(default_config(), defaults);
        for case in fixture["cases"].as_array().unwrap() {
            let result = validate_settings(&fixture["config"], &case["patch"]);
            assert_eq!(json!(result), case["expected"], "{}", case["patch"]);
            if let Some(config) = result {
                assert_eq!(safe_settings(&config), case["public"]);
            }
        }
    }
}
