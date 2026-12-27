//! Bounded event history and ntfy delivery policy. No network I/O here.
use crate::config::{FALLBACK_TIMEOUT, MAX_FALLBACK_TIMEOUT, RULE_DEFAULTS};
use crate::{atomic_json, read_json, with_file_lock};
use chrono::{Local, NaiveTime, TimeZone};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    io,
    path::{Path, PathBuf},
};

const HISTORY_LIMIT: usize = 200;
const MAX_HEARTBEATS: usize = 1024;

pub struct EventLog {
    path: PathBuf,
    history: Vec<Value>,
    load_error: Option<io::ErrorKind>,
    heartbeats: HashMap<String, i64>,
    fcm_ready_at: Option<i64>,
    pub last_delivery_at: Option<i64>,
    pub last_error: Option<&'static str>,
}

fn quiet(config: &Value, now: i64, priority: i64) -> bool {
    let q = &config["rules"]["quiet_hours"];
    let field = |key: &str| q.get(key).unwrap_or(&RULE_DEFAULTS["quiet_hours"][key]);
    if field("enabled") != true || priority > 3 {
        return false;
    }
    let parse = |key: &str| NaiveTime::parse_from_str(field(key).as_str()?, "%H:%M").ok();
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

fn load_history(path: &Path) -> io::Result<Vec<Value>> {
    let mut history = match read_json(path) {
        Ok(Value::Array(items)) => items,
        Ok(_) => return Err(io::ErrorKind::InvalidData.into()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e),
    };
    if history
        .iter()
        .any(|item| !item["event_id"].is_string() || !item["created_at"].is_i64())
    {
        return Err(io::ErrorKind::InvalidData.into());
    }
    history.drain(..history.len().saturating_sub(HISTORY_LIMIT));
    Ok(history)
}

impl EventLog {
    pub fn new(path: PathBuf) -> Self {
        let (history, load_error) = match load_history(&path) {
            Ok(history) => (history, None),
            Err(e) => (Vec::new(), Some(e.kind())),
        };
        Self {
            path,
            history,
            load_error,
            heartbeats: HashMap::new(),
            fcm_ready_at: None,
            last_error: load_error.map(|_| "event history unavailable"),
            last_delivery_at: None,
        }
    }

    pub fn heartbeat(&mut self, client: &str, now: i64) {
        let received = chrono::Utc::now().timestamp();
        if !(1..=received).contains(&now)
            || !(1..=128).contains(&client.len())
            || !client
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
        {
            return;
        }
        // Relay batches can arrive out of order. Retain only records that
        // could still count under the longest supported fallback timeout.
        let latest = self
            .heartbeats
            .values()
            .copied()
            .filter(|&t| t <= received)
            .max()
            .unwrap_or(now)
            .max(now);
        let cutoff = latest - MAX_FALLBACK_TIMEOUT;
        self.heartbeats
            .retain(|_, t| (cutoff..=received).contains(t));
        if now < cutoff {
            return;
        }
        let stamp = self.heartbeats.entry(client.to_owned()).or_insert(now);
        *stamp = (*stamp).max(now);
        if self.heartbeats.len() > MAX_HEARTBEATS
            && let Some(oldest) = self
                .heartbeats
                .iter()
                .min_by_key(|(_, t)| **t)
                .map(|(id, _)| id.clone())
        {
            self.heartbeats.remove(&oldest);
        }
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
                let timeout = ntfy["fallback_timeout_seconds"]
                    .as_i64()
                    .filter(|t| (1..=MAX_FALLBACK_TIMEOUT).contains(t))
                    .unwrap_or(FALLBACK_TIMEOUT);
                fcm_failed
                    || !self
                        .fcm_ready_at
                        .iter()
                        .chain(self.heartbeats.values())
                        .any(|&t| (0..=timeout).contains(&now.saturating_sub(t)))
            }
            _ => false,
        }
    }

    // Refresh under the lock: another process may have appended (or the file
    // may have become unreadable) since this instance loaded its snapshot.
    fn update_history(
        &mut self,
        change: impl FnOnce(&mut Vec<Value>) -> io::Result<bool>,
    ) -> io::Result<()> {
        if let Some(kind) = self.load_error {
            return Err(io::Error::new(kind, "event history unavailable"));
        }
        self.history = with_file_lock(&self.path, || {
            let mut next = load_history(&self.path)?;
            if change(&mut next)? {
                atomic_json(&self.path, &json!(next))?;
            }
            Ok(next)
        })?;
        Ok(())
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
        if !item["event_id"].is_string() || !item["created_at"].is_i64() {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        item["delivered_ntfy"] = false.into();
        self.update_history(|next| {
            if let Some(existing) = next
                .iter()
                .rev()
                .find(|v| v["event_id"] == item["event_id"])
            {
                item = existing.clone();
                return Ok(false);
            }
            if next.len() == HISTORY_LIMIT {
                next.remove(0);
            }
            next.push(item.clone());
            Ok(true)
        })?;
        Ok(item)
    }

    pub fn delivery_result(&mut self, id: &str, now: i64, sent: bool) -> io::Result<()> {
        if !sent {
            self.last_error = Some("ntfy delivery failed");
            return Ok(());
        }
        self.update_history(|next| {
            let Some(item) = next.iter_mut().rev().find(|item| item["event_id"] == id) else {
                return Err(io::ErrorKind::NotFound.into());
            };
            item["delivered_ntfy"] = true.into();
            Ok(true)
        })?;
        self.last_delivery_at = Some(now);
        self.last_error = None;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn log() -> EventLog {
        EventLog::new(
            std::env::temp_dir()
                .join(event_id().unwrap())
                .join("events.json"),
        )
    }

    #[test]
    fn bom_history_survives_append_and_bad_history_is_read_only() {
        let path = log().path;
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, "\u{feff}[{\"event_id\":\"old\",\"created_at\":1}]").unwrap();
        let mut log = EventLog::new(path.clone());
        log.append(&json!({}), 2).unwrap();
        assert!(EventLog::new(path.clone()).find("old").is_some());
        for bad in ["[", "{}", r#"[{"event_id":"old","created_at":1},{}]"#] {
            fs::write(&path, bad).unwrap();
            let mut broken = EventLog::new(path.clone());
            assert!(broken.append(&json!({}), 3).is_err());
            assert!(broken.delivery_result("old", 4, true).is_err());
            assert_eq!(fs::read(&path).unwrap(), bad.as_bytes());
        }
        let mut unreadable = EventLog::new(path.parent().unwrap().to_owned());
        assert!(unreadable.delivery_result("old", 4, true).is_err());
    }

    #[test]
    fn writers_merge_current_history_and_reject_later_corruption() {
        let mut a = log();
        let mut b = EventLog::new(a.path.clone());
        a.append(&json!({"event_id":"first"}), 1).unwrap();
        b.append(&json!({"event_id":"second"}), 2).unwrap();
        a.delivery_result("first", 3, true).unwrap();
        let loaded = EventLog::new(a.path.clone());
        assert_eq!(loaded.find("first").unwrap()["delivered_ntfy"], true);
        assert!(loaded.find("second").is_some());
        fs::write(&a.path, "broken").unwrap();
        assert!(a.append(&json!({}), 4).is_err());
        assert!(b.delivery_result("second", 5, true).is_err());
        assert_eq!(fs::read_to_string(a.path).unwrap(), "broken");
    }

    #[test]
    fn delivery_storage_failure_keeps_all_memory_state() {
        let mut log = log();
        log.append(&json!({"event_id":"a"}), 10).unwrap();
        log.delivery_result("a", 11, false).unwrap();
        let before = log.history.clone();
        log.path = log.path.parent().unwrap().to_owned();
        assert!(log.delivery_result("a", 12, true).is_err());
        assert_eq!(log.history, before);
        assert_eq!(log.last_error, Some("ntfy delivery failed"));
        assert_eq!(log.last_delivery_at, None);
        log.path = log.path.join("missing.json");
        assert_eq!(
            log.delivery_result("a", 13, true).unwrap_err().kind(),
            io::ErrorKind::NotFound
        );
        assert_eq!(log.history, before);
        assert_eq!(log.last_delivery_at, None);
    }

    #[cfg(windows)]
    #[test]
    fn failed_atomic_replacement_does_not_commit_delivery() {
        use std::os::windows::fs::OpenOptionsExt;
        let mut log = log();
        log.append(&json!({"event_id":"a"}), 1).unwrap();
        log.delivery_result("a", 2, false).unwrap();
        // Allow reading the candidate but deny replacement of the original.
        let reader = fs::OpenOptions::new()
            .read(true)
            .share_mode(1)
            .open(&log.path)
            .unwrap();
        let bytes = fs::read(&log.path).unwrap();
        assert!(log.delivery_result("a", 3, true).is_err());
        assert_eq!(fs::read(&log.path).unwrap(), bytes);
        assert_eq!(log.find("a").unwrap()["delivered_ntfy"], false);
        assert_eq!(log.last_delivery_at, None);
        assert_eq!(log.last_error, Some("ntfy delivery failed"));
        drop(reader);
        log.delivery_result("a", 4, true).unwrap();
        assert_eq!(log.last_delivery_at, Some(4));
    }

    #[test]
    fn heartbeats_ignore_future_and_late_reports_and_expire() {
        let mut log = log();
        let config = json!({"ntfy":{"mode":"fallback","topic":"t"}});
        let send = |log: &EventLog, now| log.should_send(&config, &json!({}), now, false);
        let now = chrono::Utc::now().timestamp();
        log.heartbeat("device", i64::MAX);
        log.mark_fcm_ready(true, i64::MAX);
        assert!(send(&log, now));
        log.mark_fcm_ready(false, now);
        // A clock adjustment made a previously valid record future-dated.
        log.heartbeats.insert("device".into(), now + 3600);
        log.heartbeat("device", now);
        log.heartbeat("device", now - 300);
        assert!(send(&log, now - 1));
        assert!(!send(&log, now + 180));
        assert!(send(&log, now + 181));
        log.heartbeat("expired", now - 86401);
        log.heartbeat("new", now);
        assert!(!log.heartbeats.contains_key("expired"));
    }

    #[test]
    fn partial_quiet_hours_use_public_defaults() {
        let log = log();
        let mut config = json!({"ntfy":{"topic":"demo","mode":"always"},
            "rules":{"quiet_hours":{"enabled":true}}});
        let now = Local
            .with_ymd_and_hms(2026, 11, 25, 2, 0, 0)
            .unwrap()
            .timestamp();
        assert!(!log.should_send(&config, &json!({}), now, false));
        config["rules"] = json!({});
        assert!(log.should_send(&config, &json!({}), now, false));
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
