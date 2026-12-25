use crate::fcm::{active_tokens, should_fcm_push_event};
use mana_core::config::{default_config, safe_settings, validate_settings};
use serde_json::{Value, json};
use std::collections::HashSet;

pub struct State {
    pub data: Value,
    pub enabled: bool,
    pub last_delivery_at: Option<i64>,
    pub last_error: Option<String>,
}

#[derive(Default)]
pub struct Reply {
    pub body: Value,
    pub events: Vec<Value>,
    pub synchronous: bool,
}

#[derive(Debug)]
pub enum Error {
    Invalid,
    Unauthorized,
    Missing,
    Storage,
}

fn array(v: &Value) -> &[Value] {
    v.as_array().map_or(&[], Vec::as_slice)
}
fn number(v: &Value) -> Option<i64> {
    v.as_i64()
        .or_else(|| v.as_str()?.parse().ok())
        .or_else(|| v.as_f64().map(|n| n as i64))
}
fn timestamp(v: &Value) -> i64 {
    number(&v["created_at"]).unwrap_or(0)
}
fn tail(list: &mut Vec<Value>, cap: usize) {
    list.drain(..list.len().saturating_sub(cap));
}
fn enqueue(data: &mut Value, kind: &str, payload: &Value, now: i64) {
    data["pending_commands"]
        .as_array_mut()
        .unwrap()
        .push(json!({"type":kind,"payload":payload,"queued_at":now}));
}

impl State {
    pub fn new(mut data: Value, enabled: bool) -> Self {
        for key in [
            "pending_commands",
            "extra_events",
            "fcm_pushed_event_ids",
            "fcm_failed_event_ids",
        ] {
            if !data[key].is_array() {
                data[key] = json!([]);
            }
        }
        for key in ["client_heartbeats", "fcm_tokens"] {
            if !data[key].is_object() {
                data[key] = json!({});
            }
        }
        if !data["settings"].is_object() {
            data["settings"] = safe_settings(&default_config());
            data["settings"]["ntfy"]["mode"] = json!("fallback");
        }
        if !data["snapshot"].is_object() {
            data["snapshot"] = Value::Null;
        }
        if !data["pc_last_push_at"].is_number() {
            data["pc_last_push_at"] = Value::Null;
        }
        Self {
            data,
            enabled,
            last_delivery_at: None,
            last_error: None,
        }
    }

    pub fn persisted(&self) -> Value {
        let mut saved = self.data.clone();
        for (key, cap) in [
            ("pending_commands", 50),
            ("fcm_pushed_event_ids", 200),
            ("fcm_failed_event_ids", 50),
        ] {
            tail(saved[key].as_array_mut().unwrap(), cap);
        }
        saved["extra_events"].as_array_mut().unwrap().truncate(50);
        saved
    }

    fn online(&self, now: i64) -> bool {
        number(&self.data["pc_last_push_at"]).is_some_and(|t| t >= now - 90)
    }

    fn snapshot(&self, now: i64) -> Value {
        let mut snap = self.data["snapshot"].clone();
        let extra = array(&self.data["extra_events"]);
        if !snap.is_object() {
            return json!({
                "schema_version":1,"generated_at":now,
                "daemon":{"status":"waiting_for_pc","stale":true,"poll_latency_seconds":null,
                    "last_codex_sample_at":null,"last_antigravity_sample_at":null,
                    "ntfy_mode":self.data["settings"]["ntfy"]["mode"].as_str().unwrap_or("off"),
                    "ntfy_enabled":false,"ntfy_last_delivery_at":null,"ntfy_last_error":null},
                "quotas":[],"credits":{
                    "codex_credits":{"status":"unavailable","has_credits":false,"unlimited":false,"balance":null,"plan_type":null,"observed_at":null},
                    "codex_reset_credits":{"status":"unavailable","available_count":0,"unknown_expiry_count":0,"items":[]},
                    "antigravity_ai_credits":{"status":"unavailable","remaining_amount":null,"plan_tier":null,"use_g1_credits":false,"observed_at":null}},
                "radar":{"status":"unavailable","updated_at":null,"sources":{},"reset_ledger":[],"news":[],"ratings":[],"speed":[]},
                "recent_events":extra.iter().take(50).collect::<Vec<_>>()
            });
        }
        if !snap["daemon"].is_object() {
            snap["daemon"] = json!({});
        }
        if !self.online(now) {
            snap["daemon"]["stale"] = json!(true);
            snap["daemon"]["status"] = json!("pc_offline");
        }
        let mut events = array(&snap["recent_events"]).to_vec();
        let seen: HashSet<_> = events
            .iter()
            .filter_map(|e| e["event_id"].as_str().map(str::to_owned))
            .collect();
        events.extend(
            extra
                .iter()
                .filter(|e| !seen.contains(e["event_id"].as_str().unwrap_or_default()))
                .cloned(),
        );
        events.sort_by_key(|e| std::cmp::Reverse(timestamp(e)));
        events.truncate(50);
        snap["recent_events"] = Value::Array(events);
        snap
    }

    fn push(&mut self, payload: &Value, now: i64) -> Reply {
        let data = &mut self.data;
        let mut events = Vec::new();
        let snap = &payload["snapshot"];
        if snap.is_object() {
            data["snapshot"] = snap.clone();
            let ids = data["fcm_pushed_event_ids"].as_array_mut().unwrap();
            let baseline = ids.is_empty();
            let mut seen: HashSet<String> = ids
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect();
            for event in array(&snap["recent_events"]) {
                let Some(id) = event["event_id"].as_str().filter(|s| !s.is_empty()) else {
                    continue;
                };
                if !baseline && !seen.insert(id.to_owned()) {
                    continue;
                }
                ids.push(json!(id));
                if !baseline && timestamp(event) >= now - 3600 && should_fcm_push_event(event) {
                    events.push(event.clone());
                }
            }
            tail(ids, 200);
            events.sort_by_key(timestamp);
            tail(&mut events, 5);
        }
        if payload["settings"].is_object() {
            data["settings"] = payload["settings"].clone();
        }
        data["pc_last_push_at"] = json!(now);
        let commands = std::mem::replace(&mut data["pending_commands"], json!([]));
        let failed = std::mem::replace(&mut data["fcm_failed_event_ids"], json!([]));
        Reply {
            events,
            synchronous: false,
            body: json!({
                "ok":true,"server_time":now,"pending_commands":commands,"client_heartbeats":data["client_heartbeats"],
                "fcm_status":{"enabled":self.enabled,"devices":active_tokens(&data["fcm_tokens"]).len(),
                    "failed_event_ids":failed,"last_delivery_at":self.last_delivery_at,"last_error":self.last_error}
            }),
        }
    }

    pub fn get(&self, path: &str, since: i64, limit: usize, now: i64) -> Result<Value, Error> {
        Ok(match path {
            "health" => {
                json!({"ok":true,"app":"mana-moe-relay","version":env!("CARGO_PKG_VERSION"),"server_time":now,
                "pc_online":self.online(now),"pc_last_push_at":self.data["pc_last_push_at"],"fcm_enabled":self.enabled,
                "fcm_devices":active_tokens(&self.data["fcm_tokens"]).len(),"fcm_last_delivery_at":self.last_delivery_at,"fcm_last_error":self.last_error})
            }
            "settings" => self.data["settings"].clone(),
            "snapshot" => self.snapshot(now),
            "events" => {
                json!({"events":array(&self.snapshot(now)["recent_events"]).iter().filter(|e|timestamp(e)>since).take(limit).collect::<Vec<_>>()})
            }
            _ => return Err(Error::Missing),
        })
    }

    pub fn post(&mut self, path: &str, body: &Value, now: i64) -> Result<Reply, Error> {
        let data = &mut self.data;
        let value = match path {
            "relay/push" => return Ok(self.push(body, now)),
            "fcm/register" => {
                let token = body["fcm_token"].as_str().ok_or(Error::Invalid)?.trim();
                if !(20..=512).contains(&token.chars().count()) {
                    return Err(Error::Invalid);
                }
                let id: String = body["client_id"]
                    .as_str()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or("mana-moe-android")
                    .chars()
                    .take(128)
                    .collect();
                let device: String = body["device"]
                    .as_str()
                    .unwrap_or_default()
                    .chars()
                    .take(80)
                    .collect();
                data["fcm_tokens"][id] = json!({"token":token,"device":device,"updated_at":now});
                json!({"ok":true,"server_time":now,"fcm_enabled":self.enabled,"registered_devices":active_tokens(&data["fcm_tokens"]).len()})
            }
            "client/heartbeat" => {
                let id: String = body["client_id"]
                    .as_str()
                    .unwrap_or("android")
                    .chars()
                    .take(128)
                    .collect();
                data["client_heartbeats"][id] = json!(now);
                json!({"ok":true,"server_time":now})
            }
            "settings" => {
                let mut updated =
                    validate_settings(&data["settings"], body).ok_or(Error::Invalid)?;
                // The relay protocol replaces quiet_hours as a unit after validation.
                if let Some(quiet) = body["rules"].get("quiet_hours") {
                    updated["rules"]["quiet_hours"] = quiet.clone();
                }
                data["settings"] = updated;
                enqueue(data, "settings_patch", body, now);
                data["settings"].clone()
            }
            "antigravity/ingest" => ingest(data, body, now)?,
            "test-push" => {
                let channel = body
                    .get("channel")
                    .map_or(Some("both"), Value::as_str)
                    .ok_or(Error::Invalid)?;
                if !matches!(channel, "both" | "ntfy" | "event" | "fcm") {
                    return Err(Error::Invalid);
                }
                let id = json!(format!("relay_test_{now}"));
                let event = json!({"event_id":id,"provider":"system","kind":"test","priority":4,
                    "title":"Mana Moe 云中继测试","message":format!("云中继 → Google FCM 推送连通正常（通道：{channel}）"),
                    "created_at":now,"delivered_ntfy":false});
                let extra = data["extra_events"].as_array_mut().unwrap();
                extra.insert(0, event.clone());
                extra.truncate(50);
                let ids = data["fcm_pushed_event_ids"].as_array_mut().unwrap();
                if !ids.contains(&id) {
                    ids.push(id.clone());
                    tail(ids, 200);
                }
                if matches!(channel, "both" | "ntfy") {
                    enqueue(data, "test_push", &json!({"channel":channel}), now);
                }
                let synchronous = self.enabled && channel != "ntfy";
                return Ok(Reply {
                    synchronous,
                    events: if synchronous { vec![event] } else { vec![] },
                    body: json!({"ok":true,"event_id":id,"ntfy_sent":false,"fcm_sent":false,"fcm_devices":active_tokens(&data["fcm_tokens"]).len(),"fcm_error":null}),
                });
            }
            _ => return Err(Error::Missing),
        };
        Ok(Reply {
            body: value,
            ..Reply::default()
        })
    }
}

fn ingest(data: &mut Value, body: &Value, now: i64) -> Result<Value, Error> {
    let buckets = array(&body["buckets"]);
    let snap = &mut data["snapshot"];
    if snap.is_object() && !buckets.is_empty() {
        let mut quotas = serde_json::Map::new();
        for q in array(&snap["quotas"]).iter().filter(|q| q.is_object()) {
            quotas.insert(q["id"].as_str().unwrap_or_default().to_owned(), q.clone());
        }
        for b in buckets {
            let Some(id) = b["bucket_id"].as_str().filter(|s| !s.is_empty()) else {
                continue;
            };
            let key = format!("antigravity:{id}");
            let duration = number(&b["duration_minutes"])
                .filter(|&v| v != 0)
                .unwrap_or(300);
            let percent = match b.get("remaining_percent") {
                None => 0.0,
                Some(v) => v
                    .as_f64()
                    .or_else(|| v.as_str()?.parse().ok())
                    .filter(|n| n.is_finite())
                    .ok_or(Error::Invalid)?,
            };
            quotas.insert(key.clone(),json!({"id":key,"provider":"antigravity",
                "group":b["group"].as_str().filter(|s|!s.is_empty()).unwrap_or("Gemini"),
                "label":b["label"].as_str().filter(|s|!s.is_empty()).unwrap_or(id),
                "window_label":if duration==10080{"每周额度".to_owned()}else{format!("{} 小时额度",duration.div_euclid(60))},
                "duration_minutes":duration,"remaining_percent":percent,"resets_at":b["resets_at"],
                "reset_status":if number(&b["resets_at"]).unwrap_or(0)!=0{"scheduled"}else{"unknown"},
                "source":"manual","observed_at":now,"stale":false,"muted":false,"pinned":true}));
        }
        snap["quotas"] = Value::Array(quotas.into_values().collect());
        snap["generated_at"] = json!(now);
    }
    enqueue(data, "antigravity_ingest", body, now);
    Ok(json!({"ok":true,"updated_buckets":buckets.len(),"observed_at":now}))
}
