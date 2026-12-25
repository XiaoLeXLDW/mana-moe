//! Bounded event history and ntfy delivery policy. No network I/O here.
use crate::atomic_json;
use chrono::{Local, NaiveTime, TimeZone};
use serde_json::{Value, json};
use std::{collections::HashMap, fs, io, path::PathBuf};

const HISTORY_LIMIT: usize = 200;

pub struct EventLog {
    path: PathBuf,
    history: Vec<Value>,
    heartbeats: HashMap<String, i64>,
    fcm_ready_at: Option<i64>,
    pub last_delivery_at: Option<i64>,
    pub last_error: Option<&'static str>,
}

fn quiet(config: &Value, now: i64, priority: i64) -> bool {
    let q = &config["rules"]["quiet_hours"];
    if q["enabled"] != true || priority > 3 {
        return false;
    }
    let parse = |key: &str| NaiveTime::parse_from_str(q[key].as_str()?, "%H:%M").ok();
    let (Some(start), Some(end), Some(local)) = (
        parse("start"),
        parse("end"),
        Local.timestamp_opt(now, 0).single(),
    ) else {
        return false;
    };
    let current = local.time();
    if start < end {
        start <= current && current < end
    } else {
        current >= start || current < end
    }
}

fn event_id() -> io::Result<String> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).map_err(|_| io::Error::other("event id unavailable"))?;
    // Python generates uuid.uuid4().hex, with no hyphens.
    bytes[6] = bytes[6] & 0x0f | 0x40;
    bytes[8] = bytes[8] & 0x3f | 0x80;
    Ok(format!("evt_{:032x}", u128::from_be_bytes(bytes)))
}

impl EventLog {
    pub fn new(path: PathBuf) -> Self {
        let mut history = fs::read(&path)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Vec<Value>>(&bytes).ok())
            .unwrap_or_default();
        history.retain(|item| item["event_id"].is_string() && item["created_at"].is_i64());
        history.drain(..history.len().saturating_sub(HISTORY_LIMIT));
        Self {
            path,
            history,
            heartbeats: HashMap::new(),
            fcm_ready_at: None,
            last_error: None,
            last_delivery_at: None,
        }
    }

    pub fn heartbeat(&mut self, client: &str, now: i64) {
        self.heartbeats.insert(client.to_owned(), now);
    }

    pub fn mark_fcm_ready(&mut self, ready: bool, now: i64) {
        self.fcm_ready_at = ready.then_some(now);
    }

    pub fn events(&self, since: i64, limit: usize) -> Vec<Value> {
        self.history
            .iter()
            .rev()
            .filter(|item| item["created_at"].as_i64().is_some_and(|t| t > since))
            .take(limit)
            .cloned()
            .collect()
    }

    pub fn find(&self, id: &str) -> Option<&Value> {
        self.history
            .iter()
            .rev()
            .find(|item| item["event_id"] == id)
    }

    /// A reported FCM failure bypasses heartbeat and FCM readiness, but never
    /// bypasses quiet hours, notification settings or duplicate suppression.
    pub fn should_send(&self, config: &Value, item: &Value, now: i64, fcm_failed: bool) -> bool {
        let ntfy = &config["ntfy"];
        if item["delivered_ntfy"] == true
            || ntfy["topic"].as_str().is_none_or(str::is_empty)
            || quiet(config, now, item["priority"].as_i64().unwrap_or(3))
        {
            return false;
        }
        match ntfy["mode"].as_str() {
            Some("always") => true,
            Some("fallback") => {
                let timeout = ntfy["fallback_timeout_seconds"].as_i64().unwrap_or(180);
                fcm_failed
                    || !self
                        .fcm_ready_at
                        .iter()
                        .chain(self.heartbeats.values())
                        .any(|&t| now.saturating_sub(t) <= timeout)
            }
            _ => false,
        }
    }

    pub fn append(&mut self, event: &Value, now: i64) -> io::Result<Value> {
        let mut item = json!({
            "event_id": event_id()?, "provider": "daemon", "kind": "test",
            "priority": 3, "title": "", "message": "", "created_at": now,
        });
        for (key, value) in item.as_object_mut().unwrap() {
            if let Some(field) = event.get(key) {
                *value = field.clone();
            }
        }
        item["delivered_ntfy"] = false.into();
        let mut next = self.history.clone();
        if next.len() == HISTORY_LIMIT {
            next.remove(0);
        }
        next.push(item.clone());
        atomic_json(&self.path, &json!(next))?;
        self.history = next;
        Ok(item)
    }

    pub fn delivery_result(&mut self, id: &str, now: i64, sent: bool) -> io::Result<()> {
        if !sent {
            self.last_error = Some("ntfy delivery failed");
            return Ok(());
        }
        self.last_delivery_at = Some(now);
        self.last_error = None;
        if let Some(item) = self
            .history
            .iter_mut()
            .rev()
            .find(|item| item["event_id"] == id)
        {
            item["delivered_ntfy"] = true.into();
            atomic_json(&self.path, &json!(self.history))?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn log() -> EventLog {
        EventLog::new(
            PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("../../../.local/tests")
                .join(event_id().unwrap())
                .join("events.json"),
        )
    }

    #[test]
    fn modes_and_heartbeat_boundary() {
        let mut log = log();
        let mut config =
            json!({"ntfy":{"topic":"demo","mode":"always","fallback_timeout_seconds":180}});
        let item = json!({});
        assert!(log.should_send(&config, &item, 1000, false));
        config["ntfy"]["mode"] = "off".into();
        assert!(!log.should_send(&config, &item, 1000, false));
        config["ntfy"]["mode"] = "fallback".into();
        log.heartbeat("android-primary", 1000);
        assert!(!log.should_send(&config, &item, 1180, false));
        assert!(log.should_send(&config, &item, 1181, false));
        log.mark_fcm_ready(true, 1181);
        assert!(!log.should_send(&config, &item, 1182, false));
        log.mark_fcm_ready(false, 1183);
        assert!(log.should_send(&config, &item, 1183, false));
    }

    #[test]
    fn failed_fcm_falls_back_once_even_after_restart() {
        let mut log = log();
        let config = json!({"ntfy":{"topic":"demo","mode":"fallback"}});
        log.mark_fcm_ready(true, 1000);
        let item = log.append(&json!({"kind":"drop"}), 1010).unwrap();
        let id = item["event_id"].as_str().unwrap();
        assert!(id.starts_with("evt_") && id.len() == 36);
        assert!(!log.should_send(&config, &item, 1010, false));
        assert!(log.should_send(&config, &item, 1015, true));
        log.delivery_result(id, 1015, true).unwrap();
        assert_eq!(log.last_delivery_at, Some(1015));
        let loaded = EventLog::new(log.path);
        assert!(!loaded.should_send(&config, loaded.find(id).unwrap(), 1016, true));
    }

    #[test]
    fn quiet_hours_include_start_exclude_end_and_allow_critical() {
        let log = log();
        let mut config = json!({"ntfy":{"topic":"demo","mode":"always"},
            "rules":{"quiet_hours":{"enabled":true,"start":"01:00","end":"08:00"}}});
        let at = |h| {
            Local
                .with_ymd_and_hms(2026, 11, 25, h, 0, 0)
                .unwrap()
                .timestamp()
        };
        assert!(!log.should_send(&config, &json!({"priority":3}), at(1), true));
        assert!(log.should_send(&config, &json!({"priority":4}), at(2), false));
        assert!(log.should_send(&config, &json!({}), at(8), false));
        config["rules"]["quiet_hours"]["start"] = "23:00".into();
        assert!(!log.should_send(&config, &json!({}), at(2), false));
        assert!(log.should_send(&config, &json!({}), at(22), false));
    }

    #[test]
    fn bounded_newest_first_after_restart() {
        let mut log = log();
        for i in 0..205 {
            log.append(&json!({"message":i.to_string()}), 1000 + i)
                .unwrap();
        }
        let loaded = EventLog::new(log.path);
        let messages: Vec<_> = loaded
            .events(1199, 3)
            .into_iter()
            .map(|e| e["message"].clone())
            .collect();
        assert_eq!(messages, ["204", "203", "202"]);
        assert_eq!(loaded.events(1203, 3).len(), 1);
        assert_eq!(loaded.events(0, 500).len(), 200);
    }
}
