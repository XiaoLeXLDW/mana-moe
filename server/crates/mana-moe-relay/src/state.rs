use crate::fcm::{Delivery, active_tokens, apply_delivery, should_fcm_push_event};
use mana_core::agy::normalize_payload;
use mana_core::config::{default_config, safe_settings, validate_settings};
use serde_json::{Value, json};
use std::collections::HashSet;

const MAX_INTERVAL_SECS: u64 = 86_400;
const COMMAND_LIMIT: usize = 50;
const PENDING_LIMIT: usize = 200;
pub(super) const FAILED_LIMIT: usize = 50;
const DAY: i64 = 86_400;

#[derive(Clone)]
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
    QueueFull,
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

fn prune_clients(data: &mut Value, now: i64) {
    for (key, ttl, cap) in [
        ("client_heartbeats", DAY, 128),
        ("fcm_tokens", 90 * DAY, 64),
    ] {
        let clients = data[key].as_object_mut().unwrap();
        let updated = |v: &Value| {
            number(if key == "fcm_tokens" {
                &v["updated_at"]
            } else {
                v
            })
        };
        clients.retain(|_, v| updated(v).is_some_and(|t| t >= now.saturating_sub(ttl)));
        if clients.len() > cap {
            let mut oldest: Vec<_> = clients
                .iter()
                .map(|(id, v)| (id.clone(), updated(v)))
                .collect();
            oldest.sort_by_key(|(_, time)| *time);
            for (id, _) in oldest.into_iter().take(clients.len() - cap) {
                clients.shift_remove(&id);
            }
        }
    }
}

fn random_id(prefix: &str) -> Result<String, Error> {
    let mut bytes = [0; 16];
    getrandom::fill(&mut bytes).map_err(|_| Error::Storage)?;
    Ok(format!("{prefix}_{:032x}", u128::from_be_bytes(bytes)))
}

fn enqueue(data: &mut Value, kind: &str, payload: &Value, now: i64) -> Result<String, Error> {
    let command_id = random_id("cmd")?;
    let commands = data["pending_commands"].as_array_mut().unwrap();
    let command = json!({"command_id":command_id,"type":kind,"payload":payload,"queued_at":now});
    // Leave room for status and heartbeats within the PC's 4 MiB reply limit.
    if commands.len() >= COMMAND_LIMIT
        || commands
            .iter()
            .chain([&command])
            .map(|c| c.to_string().len())
            .sum::<usize>()
            > 3 * 1024 * 1024
    {
        return Err(Error::QueueFull);
    }
    commands.push(command);
    Ok(command_id)
}

fn acknowledgements<'a>(payload: &'a Value, key: &str) -> Result<Option<HashSet<&'a str>>, Error> {
    let Some(value) = payload.get(key) else {
        return Ok(None);
    };
    value
        .as_array()
        .ok_or(Error::Invalid)?
        .iter()
        .map(|id| id.as_str().filter(|s| !s.is_empty()).ok_or(Error::Invalid))
        .collect::<Result<_, _>>()
        .map(Some)
}

fn pending(list: &mut Value, ack: Option<HashSet<&str>>, key: Option<&str>) -> Value {
    let Some(ack) = ack else {
        return std::mem::replace(list, json!([]));
    };
    list.as_array_mut().unwrap().retain(|entry| {
        let id = key.map_or(entry, |key| &entry[key]);
        id.as_str().is_none_or(|id| !ack.contains(id))
    });
    list.clone()
}

impl State {
    pub fn new(mut data: Value, enabled: bool) -> Self {
        for key in [
            "pending_commands",
            "extra_events",
            "fcm_pending_events",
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
        if !data["fcm_baseline_initialized"].is_boolean() {
            data["fcm_baseline_initialized"] =
                json!(!array(&data["fcm_pushed_event_ids"]).is_empty());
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
        let commands = data["pending_commands"].as_array_mut().unwrap();
        commands.retain(Value::is_object);
        tail(commands, COMMAND_LIMIT);
        tail(data["fcm_pushed_event_ids"].as_array_mut().unwrap(), 200);
        tail(
            data["fcm_failed_event_ids"].as_array_mut().unwrap(),
            FAILED_LIMIT,
        );
        data["extra_events"].as_array_mut().unwrap().truncate(50);
        data["fcm_pending_events"]
            .as_array_mut()
            .unwrap()
            .truncate(PENDING_LIMIT);
        let last_push = number(&data["pc_last_push_at"]).unwrap_or(0);
        prune_clients(&mut data, last_push);
        Self {
            data,
            enabled,
            last_delivery_at: None,
            last_error: None,
        }
    }

    pub fn persisted(&self) -> Value {
        self.data.clone()
    }

    fn online(&self, now: i64) -> bool {
        let interval = self.data["sync_interval_secs"].as_u64().unwrap_or(0);
        let ttl = interval.saturating_mul(3).clamp(90, MAX_INTERVAL_SECS * 3);
        number(&self.data["pc_last_push_at"]).is_some_and(|t| t >= now.saturating_sub(ttl as i64))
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

    fn queue_snapshot(&mut self, snap: &Value, now: i64) -> Result<(), Error> {
        let data = &mut self.data;
        let baseline = data["fcm_baseline_initialized"] != true;
        let mut seen: HashSet<_> = array(&data["fcm_pushed_event_ids"])
            .iter()
            .chain(array(&data["fcm_failed_event_ids"]))
            .filter_map(Value::as_str)
            .chain(
                array(&data["fcm_pending_events"])
                    .iter()
                    .chain(array(&data["extra_events"]))
                    .filter_map(|e| e["event_id"].as_str()),
            )
            .collect();
        let mut incoming = Vec::new();
        for event in array(&snap["recent_events"]) {
            let Some(id) = event["event_id"].as_str().filter(|s| !s.is_empty()) else {
                continue;
            };
            if !seen.insert(id) {
                continue;
            }
            if baseline {
                incoming.push(json!(id));
            } else if timestamp(event) >= now.saturating_sub(3600) && should_fcm_push_event(event) {
                incoming.push(event.clone());
            }
        }
        if baseline {
            let ids = data["fcm_pushed_event_ids"].as_array_mut().unwrap();
            ids.extend(incoming);
            tail(ids, 200);
            data["fcm_baseline_initialized"] = json!(true);
        } else {
            if array(&data["fcm_pending_events"]).len() + incoming.len() > PENDING_LIMIT {
                return Err(Error::QueueFull);
            }
            incoming.sort_by_key(timestamp);
            data["fcm_pending_events"]
                .as_array_mut()
                .unwrap()
                .extend(incoming);
        }
        // FCM eligibility only filters the queue. Preserve the full v1 snapshot,
        // including optional Radar fields and lower-priority event history.
        data["snapshot"] = snap.clone();
        Ok(())
    }

    // Commit the batch and its fallback records in one state update, after network I/O.
    pub fn finish_delivery(&mut self, events: &[Value], delivery: &Delivery) -> Result<(), Error> {
        apply_delivery(&mut self.data, delivery)?;
        let done: HashSet<_> = events
            .iter()
            .filter_map(|e| e["event_id"].as_str())
            .collect();
        self.data["fcm_pending_events"]
            .as_array_mut()
            .unwrap()
            .retain(|e| !e["event_id"].as_str().is_some_and(|id| done.contains(id)));
        let ids = self.data["fcm_pushed_event_ids"].as_array_mut().unwrap();
        for event in events {
            if !ids.contains(&event["event_id"]) {
                ids.push(event["event_id"].clone());
            }
        }
        tail(ids, 200);
        Ok(())
    }

    pub fn next_batch(&self) -> Vec<Value> {
        // Leave room for a fallback record per attempted event.
        let slots = FAILED_LIMIT.saturating_sub(array(&self.data["fcm_failed_event_ids"]).len());
        array(&self.data["fcm_pending_events"])
            .iter()
            .take(slots.min(5))
            .cloned()
            .collect()
    }

    fn push(&mut self, payload: &Value, now: i64) -> Result<Reply, Error> {
        let ack_commands = acknowledgements(payload, "ack_command_ids")?;
        let ack_failed = acknowledgements(payload, "ack_failed_event_ids")?;
        let interval = match payload.get("sync_interval_secs") {
            Some(value) => Some(
                value
                    .as_u64()
                    .filter(|n| (3..=MAX_INTERVAL_SECS).contains(n))
                    .ok_or(Error::Invalid)?,
            ),
            None => None,
        };
        if payload["snapshot"].is_object() {
            self.queue_snapshot(&payload["snapshot"], now)?;
        }
        let data = &mut self.data;
        if payload["settings"].is_object() {
            data["settings"] = payload["settings"].clone();
        }
        data["pc_last_push_at"] = json!(now);
        data["sync_interval_secs"] = json!(interval);
        let commands = pending(
            &mut data["pending_commands"],
            ack_commands,
            Some("command_id"),
        );
        let failed = pending(&mut data["fcm_failed_event_ids"], ack_failed, None);
        let data = &self.data;
        Ok(Reply {
            events: self.next_batch(),
            synchronous: false,
            body: json!({
                "ok":true,"server_time":now,"pending_commands":commands,"client_heartbeats":data["client_heartbeats"],
                "fcm_status":{"enabled":self.enabled,"devices":active_tokens(&data["fcm_tokens"]).len(),
                    "failed_event_ids":failed,"last_delivery_at":self.last_delivery_at,"last_error":self.last_error}
            }),
        })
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
        prune_clients(data, now);
        // Backfill pre-ACK state on the first successful write, before exposing any IDs.
        let mut seen = HashSet::new();
        for command in data["pending_commands"].as_array_mut().unwrap() {
            if !command["command_id"]
                .as_str()
                .is_some_and(|id| !id.is_empty() && seen.insert(id.to_owned()))
            {
                command["command_id"] = json!(random_id("cmd")?);
            }
        }
        let value = match path {
            "relay/push" => return self.push(body, now),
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
                prune_clients(data, now);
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
                prune_clients(data, now);
                json!({"ok":true,"server_time":now})
            }
            "settings" => {
                let updated = validate_settings(&data["settings"], body).ok_or(Error::Invalid)?;
                enqueue(data, "settings_patch", body, now)?;
                data["settings"] = updated;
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
                let wants_fcm = matches!(channel, "fcm" | "both");
                let synchronous = self.enabled && wants_fcm;
                if synchronous && array(&data["fcm_failed_event_ids"]).len() >= FAILED_LIMIT {
                    return Err(Error::QueueFull);
                }
                let id = random_id("relay_test")?;
                let command_id = if matches!(channel, "both" | "ntfy") {
                    Some(enqueue(
                        data,
                        "test_push",
                        &json!({"channel":channel,"event_id":id}),
                        now,
                    )?)
                } else {
                    None
                };
                let event = json!({"event_id":id,"provider":"system","kind":"test","priority":4,
                    "title":"Mana Moe 云中继测试","message":format!("云中继测试推送（通道：{channel}）"),
                    "created_at":now,"delivered_ntfy":false});
                let extra = data["extra_events"].as_array_mut().unwrap();
                extra.insert(0, event.clone());
                extra.truncate(50);
                return Ok(Reply {
                    synchronous,
                    events: if synchronous { vec![event] } else { vec![] },
                    body: json!({"ok":true,"event_id":id,"queued":command_id.is_some(),"command_id":command_id,
                        "ntfy_sent":false,"fcm_sent":false,"fcm_devices":active_tokens(&data["fcm_tokens"]).len(),
                        "fcm_error":(wants_fcm && !self.enabled).then_some("fcm_disabled")}),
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
    let (incoming, credits) = normalize_payload(body, now).map_err(|_| Error::Invalid)?;
    let buckets = array(&incoming);
    let has_credits = !credits["remaining_amount"].is_null();
    let queued = !buckets.is_empty() || has_credits;
    let command_id = if queued {
        Some(enqueue(data, "antigravity_ingest", body, now)?)
    } else {
        None
    };
    let snap = &mut data["snapshot"];
    if snap.is_object() && queued {
        if !buckets.is_empty() {
            let mut quotas = serde_json::Map::new();
            for q in array(&snap["quotas"]).iter().chain(buckets) {
                if let Some(id) = q["id"].as_str() {
                    quotas.insert(id.to_owned(), q.clone());
                }
            }
            snap["quotas"] = Value::Array(quotas.into_values().collect());
        }
        if has_credits {
            if !snap["credits"].is_object() {
                snap["credits"] = json!({});
            }
            snap["credits"]["antigravity_ai_credits"] = credits;
        }
        snap["generated_at"] = json!(now);
    }
    Ok(
        json!({"ok":true,"updated_buckets":buckets.len(),"observed_at":now,
        "queued":queued,"command_id":command_id}),
    )
}
