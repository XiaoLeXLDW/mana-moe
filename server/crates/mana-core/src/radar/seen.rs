//! Persist source baselines and canonical event identities as a flat list.
//! Old files contain only Python-compatible home fingerprints.
use super::{Provider, SOURCES, Value, aggregate::landed, classify_radar_importance, json};
use crate::{atomic_json, read_json, with_file_lock};
use sha2::{Digest, Sha256};
use std::{collections::HashSet, io, path::Path};

const LIMIT: usize = 8192;

pub struct Update {
    pub event: Option<Value>,
    pub(super) keys: Vec<String>,
}

pub(super) fn read_seen(path: &Path) -> io::Result<Option<Vec<String>>> {
    let mut keys: Vec<String> = match read_json(path) {
        Ok(raw) => serde_json::from_value(raw)?,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    if keys.iter().any(String::is_empty) {
        return Err(io::ErrorKind::InvalidData.into());
    }
    keys.truncate(LIMIT);
    Ok(Some(keys))
}

fn allowed(category: &str, item: &Value) -> bool {
    if category == "incidents" {
        return item["active"] == true && item["verification"] == "official";
    }
    if item["importance"] != "high"
        || matches!(item["phase"].as_str(), Some("scheduled" | "retracted"))
    {
        return false;
    }
    if category == "reset_ledger" {
        return matches!(
            item["phase"].as_str(),
            Some("announced" | "confirmed" | "in_progress" | "completed" | "observed")
        ) && matches!(
            item["verification"].as_str(),
            Some("curated" | "official" | "corroborated")
        );
    }
    matches!(
        item["source"].as_str(),
        Some(
            "home"
                | "geminiradar_home"
                | "resetbell_codex"
                | "resetbell_gemini"
                | "antigravity_blog"
        )
    ) && item["kind"] != "release"
}

fn title(category: &str, item: &Value) -> String {
    let label = if item["provider"] == "antigravity" {
        "Antigravity"
    } else {
        "Codex"
    };
    let subject = match category {
        "incidents" => return format!("Radar · {label} 官方服务异常"),
        "reset_ledger" if item["kind"] == "banked_reset" => "重置卡",
        "reset_ledger" => "额度重置",
        _ => "重要情报",
    };
    let verified = match item["verification"].as_str() {
        Some("official") if item["primary_verified"] == true => "原帖已验",
        Some("official") => "官方",
        Some("corroborated") => "多源核验",
        Some("curated") => "站方核验",
        _ => "社区",
    };
    format!("Radar · {label} {subject}（{verified}）")
}

fn baseline(id: &str) -> String {
    format!("baseline:{id}")
}

// A station can report an arrival before any post is known. Remember which
// representation we saw, without treating two linked posts on one day as one.
fn arrival_alias(item: &Value) -> Option<(String, String)> {
    if !landed(item["phase"].as_str()?) {
        return None;
    }
    let date = item["date"].as_str().filter(|s| !s.is_empty())?;
    let day = format!(
        "evt_{}_{date}_{}",
        item["provider"].as_str()?,
        item["kind"].as_str()?
    );
    let linked = format!("linked:{day}");
    let unlinked = format!("unlinked:{day}");
    Some(if item["id"] == day {
        (unlinked, linked)
    } else {
        (linked, unlinked)
    })
}

impl Provider {
    pub fn changes(&self, config: &Value) -> Option<Update> {
        let seen = self.seen.as_ref().ok()?;
        let previous = seen.as_deref().unwrap_or_default();
        let known: HashSet<_> = previous.iter().map(String::as_str).collect();
        let legacy = self.data.get("source_meta").is_none();
        let old_file = seen.is_some() && !previous.iter().any(|key| key.starts_with("baseline:"));
        let mut ready = HashSet::new();
        let mut fresh = HashSet::new();
        let mut keys = Vec::new();
        for s in SOURCES {
            if matches!(
                s.id,
                "ratings"
                    | "speed"
                    | "geminiradar_iq"
                    | "tokrate_speed"
                    | "openai_summary"
                    | "antigravity_releases"
            ) {
                continue;
            }
            let marker = baseline(s.id);
            // Nonempty Python ledgers used the last link instead of the
            // completion link and omitted untitled rows. Rebaseline once on
            // migration so those historical rows cannot alert en masse.
            let established = known.contains(marker.as_str())
                || (s.id == "home" && old_file && (legacy || previous.is_empty()));
            let state = if legacy {
                &self.data["sources"][s.id]
            } else {
                &self.data["source_meta"][s.id]
            };
            if state["status"] == "ok" && state["stale"] != true {
                fresh.insert(s.id);
                if established {
                    ready.insert(s.id);
                }
            }
            if !legacy && (established || fresh.contains(s.id)) {
                keys.push(marker);
            }
        }
        if fresh.is_empty() {
            return None;
        }
        // A newly recovered feed can be the only one identifying a historical
        // incident as Codex-related. Baseline it until a matching feed is ready.
        let ready_openai: HashSet<_> = ["openai_incidents", "openai_atom"]
            .into_iter()
            .filter(|source| ready.contains(source))
            .flat_map(|source| {
                self.cache.data[source]["incidents"]
                    .as_array()
                    .into_iter()
                    .flatten()
            })
            .filter(|row| row["matched"] == true)
            .filter_map(|row| row["id"].as_str())
            .collect();
        let notify = config["radar_notifications"]["enabled"] != false
            && config["rules"]["radar_notifications_enabled"] != false;
        let mut high = Vec::new();
        let mut alert_title = None;
        let mut unique: HashSet<_> = keys.iter().cloned().collect();
        for category in ["reset_ledger", "news", "incidents"] {
            let mut items: Vec<_> = self.data[category]
                .as_array()
                .into_iter()
                .flatten()
                .collect();
            // A prior receipt belongs to the earliest linked round, not the
            // first row of the newest-first display. Preserve ties in feed order.
            let match_receipts = !legacy
                && category == "reset_ledger"
                && previous.iter().any(|key| key.starts_with("unlinked:"));
            if match_receipts {
                items.sort_by_key(|item| item["published_at_epoch"].as_i64());
            }
            for item in items {
                let reported = |set: &HashSet<&str>| {
                    if legacy {
                        set.contains("home")
                    } else {
                        item["reported_by"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .filter_map(Value::as_str)
                            .any(|id| set.contains(id))
                    }
                };
                if !reported(&fresh) {
                    continue;
                }
                let fp = fingerprint(category, item);
                let key = if legacy {
                    fp.clone()
                } else {
                    format!("{:x}", Sha256::digest(item["id"].as_str()?.as_bytes()))
                };
                let established = if category == "incidents"
                    && let Some(id) = item["id"].as_str()?.strip_prefix("openai:")
                {
                    ready_openai.contains(id)
                } else {
                    reported(&ready)
                };
                let important = if legacy {
                    classify_radar_importance(category, item) == "high"
                } else {
                    allowed(category, item)
                };
                // A newly observed weak signal may still be verified on a later poll.
                // Always baseline old history, even if it has not yet been verified.
                if established && !legacy && !important && !known.contains(key.as_str()) {
                    continue;
                }
                let already_reported = !legacy
                    && category == "reset_ledger"
                    && arrival_alias(item).is_some_and(|(marker, alternate)| {
                        // Only the first linked post can consume an earlier
                        // day-only receipt. Later posts have their own IDs.
                        if !unique.insert(marker.clone()) {
                            return false;
                        }
                        let duplicate =
                            known.contains(alternate.as_str()) && !known.contains(marker.as_str());
                        keys.push(marker);
                        duplicate
                    });
                if unique.insert(key.clone()) {
                    if notify
                        && established
                        && important
                        && !already_reported
                        && !known.contains(key.as_str())
                        && !known.contains(fp.as_str())
                    {
                        let kind = if category == "incidents" {
                            "news"
                        } else {
                            category
                        };
                        high.push((
                            kind,
                            item["title"].as_str().unwrap_or("重要信息更新"),
                            key.clone(),
                        ));
                        if !legacy {
                            alert_title = Some(title(category, item));
                        }
                    }
                    keys.push(key);
                }
            }
            if match_receipts {
                high.reverse(); // Keep the digest newest first.
            }
        }
        keys.extend(
            previous
                .iter()
                .filter(|key| unique.insert((*key).clone()))
                .cloned(),
        );
        keys.truncate(if legacy { 400 } else { LIMIT });
        let mut event = notification(&high);
        if let (Some(alert), Some(title)) = (&mut event, alert_title) {
            alert["title"] = if high.len() == 1 {
                title
            } else {
                format!("Radar · 重要情报（{} 条）", high.len())
            }
            .into();
        }
        Some(Update { event, keys })
    }

    /// Advance only after any new notification has reached the event log.
    pub fn accept(&mut self, update: Update) {
        let Ok(previous) = &self.seen else { return };
        let mut keys = update.keys;
        let result = with_file_lock(&self.path, || {
            // Preserve fingerprints another process accepted while this
            // notification was in flight. Never publish over unreadable data.
            let current = read_seen(&self.path)?;
            if &current != previous
                && let Some(current) = current
            {
                let mut unique = HashSet::new();
                keys.extend(current);
                keys.retain(|key| unique.insert(key.clone()));
                keys.sort_by_key(|k| !k.starts_with("baseline:"));
                keys.truncate(LIMIT);
            }
            atomic_json(&self.path, &json!(keys))
        });
        if result.is_ok() {
            self.seen = Ok(Some(keys));
        }
    }
}

fn notification(high: &[(&str, &str, String)]) -> Option<Value> {
    let (kind, title, message) = match high {
        [] => return None,
        [(category, headline, _)] => {
            let title = if *category == "reset_ledger" {
                "Codex 站方重置台账"
            } else {
                "Codex 重要情报"
            };
            (
                *category,
                title.to_owned(),
                headline.chars().take(160).collect(),
            )
        }
        items => {
            let count = items.len();
            let mut lines: Vec<_> = items
                .iter()
                .take(3)
                .map(|(_, s, _)| format!("• {:.70}", s))
                .collect();
            if count > 3 {
                lines.push(format!("… 另有 {} 条，详见雷达板块", count - 3));
            }
            (
                "radar_digest",
                format!("Codex 重要雷达 ({count} 条)"),
                lines.join("\n"),
            )
        }
    };
    // Use all new fingerprints, even those omitted from the digest preview.
    let mut keys: Vec<_> = high.iter().map(|(_, _, key)| key.as_str()).collect();
    keys.sort_unstable();
    let event_id = format!("evt_radar_{:x}", Sha256::digest(keys.concat()));
    Some(
        json!({"event_id":event_id,"provider":"radar","kind":kind,"priority":4,"title":title,"message":message}),
    )
}

pub(super) fn fingerprint(category: &str, item: &Value) -> String {
    let field = |key: &str| item[key].as_str().unwrap_or_default();
    let stamp = if field("date").is_empty() {
        field("published_at")
    } else {
        field("date")
    };
    // Python's default json.dumps separates array elements with comma + space.
    let parts = [
        category,
        field("title").trim(),
        field("url").trim(),
        stamp.trim(),
    ]
    .map(|s| serde_json::to_string(s).unwrap());
    format!("{:x}", Sha256::digest(format!("[{}]", parts.join(", "))))
}
