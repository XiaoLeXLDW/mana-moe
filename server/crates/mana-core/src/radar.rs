//! Opt-in public Radar feed. Only fixed HTTPS endpoints receive requests.
mod home;
#[cfg(test)]
mod tests;

use crate::{atomic_json, read_json, with_file_lock};
use reqwest::{Client, Response, header, redirect, retry};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    io,
    path::{Path, PathBuf},
    time::Duration,
};

const MAX_BYTES: usize = 6 * 1024 * 1024;
const HOME: &str = "https://codexradar.com/";
const SOURCES: [(&str, &str); 3] = [
    ("home", HOME),
    (
        "ratings",
        "https://codexradar.com/api/model-ratings?history=14",
    ),
    (
        "speed",
        "https://speed-api.codexradar.com/api/agent-speed/public/models?source=all&window=5m",
    ),
];

pub fn interval(config: &Value) -> Duration {
    let seconds = config["radar"]
        .get("poll_interval_seconds")
        .unwrap_or(&config["radar_notifications"]["poll_interval_seconds"])
        .as_i64()
        .unwrap_or(900);
    Duration::from_secs(seconds.max(300) as u64)
}

pub fn initial_snapshot(config: &Value) -> Value {
    let status = if config["radar"]["enabled"] == true {
        "unavailable"
    } else {
        "disabled"
    };
    let source = json!({"status":status,"last_success_at":null,"last_error":null});
    json!({"status":status,"updated_at":null,"sources":{"home":source,"ratings":source,"speed":source},
        "reset_ledger":[],"news":[],"ratings":[],"speed":[]})
}

async fn body(mut response: Response) -> Option<String> {
    let mime = response
        .headers()
        .get(header::CONTENT_TYPE)?
        .to_str()
        .ok()?
        .split(';')
        .next()?
        .trim()
        .to_ascii_lowercase();
    if !response.status().is_success()
        || !matches!(
            mime.as_str(),
            "text/html" | "application/json" | "application/ld+json"
        )
        || response
            .content_length()
            .is_some_and(|n| n > MAX_BYTES as u64)
    {
        return None;
    }
    let mut data = Vec::new();
    while let Some(chunk) = response.chunk().await.ok()? {
        if chunk.len() > MAX_BYTES - data.len() {
            return None;
        }
        data.extend_from_slice(&chunk);
    }
    Some(String::from_utf8_lossy(&data).into_owned())
}

struct Text {
    value: String,
    remaining: usize,
    space: bool,
}

impl Text {
    fn new(limit: usize) -> Self {
        Self {
            value: String::new(),
            remaining: limit,
            space: false,
        }
    }

    fn push(&mut self, mut chars: impl Iterator<Item = char>) {
        while self.remaining > 0
            && let Some(c) = chars.next()
        {
            if c.is_whitespace() {
                self.space = !self.value.is_empty();
                continue;
            }
            if self.space {
                self.value.push(' ');
                self.space = false;
                self.remaining -= 1;
                if self.remaining == 0 {
                    break;
                }
            }
            self.value.push(c);
            self.remaining -= 1;
        }
    }
}

fn text(s: &str, limit: usize) -> String {
    let mut text = Text::new(limit);
    text.push(s.chars());
    text.value
}

fn parse(name: &str, raw: &str) -> Option<Value> {
    if name == "home" {
        return home::parse(raw);
    }
    let data: Value = serde_json::from_str(raw).ok()?;
    if data["ok"] == false {
        return None;
    }
    let items = match name {
        "ratings" => data["models"].as_array()?,
        "speed" if data["contract"] == "deng-speed-public/1" => data["items"].as_array()?,
        _ => return None,
    };
    let entries: Vec<_> = if name == "ratings" {
        items
            .iter()
            .filter_map(|item| {
                let model = item["id"].as_str().filter(|s| !s.trim().is_empty())?;
                let count = item["count"].as_u64()?;
                item["average"].as_f64()?;
                Some(json!({"model":text(model,100),"score":item["average"],"sample_count":count}))
            })
            .take(100)
            .collect()
    } else {
        let window = data["window"]
            .as_str()
            .filter(|s| !s.trim().is_empty() && s.chars().take(21).count() <= 20)?;
        items.iter().filter_map(|item| {
            let model = item["model"].as_str().filter(|s| !s.trim().is_empty())?;
            item["outputTokS"].as_f64()?;
            Some(json!({"model":text(model,100),"tokens_per_second":item["outputTokS"],"window":window}))
        }).take(100).collect()
    };
    if !items.is_empty() && entries.is_empty() {
        return None;
    }
    Some(json!({(name):entries}))
}

pub struct Provider {
    data: Value,
    path: PathBuf,
    seen: io::Result<Option<Vec<String>>>,
}

pub struct Update {
    pub event: Option<Value>,
    keys: Vec<String>,
}

fn read_seen(path: &Path) -> io::Result<Option<Vec<String>>> {
    let mut keys: Vec<String> = match read_json(path) {
        Ok(raw) => serde_json::from_value(raw)?,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    if keys.iter().any(String::is_empty) {
        return Err(io::ErrorKind::InvalidData.into());
    }
    keys.truncate(400);
    Ok(Some(keys))
}

impl Provider {
    pub fn new(config: &Value, path: PathBuf) -> Self {
        let data = initial_snapshot(config);
        let seen = read_seen(&path);
        Self { data, path, seen }
    }

    pub fn snapshot(&self) -> Value {
        self.data.clone()
    }

    pub async fn poll(&mut self) {
        if self.data["status"] == "disabled" {
            return;
        }
        let client = Client::builder()
            .https_only(true)
            .redirect(redirect::Policy::none())
            .retry(retry::never())
            .user_agent(concat!(
                "ManaMoe/",
                env!("CARGO_PKG_VERSION"),
                " (+https://github.com/XiaoLeXLDW/mana-moe)"
            ))
            .timeout(Duration::from_secs(10))
            .build();
        for (name, url) in SOURCES {
            let raw = if let Ok(client) = &client
                && let Ok(response) = client
                    .get(url)
                    .header(header::ACCEPT, "text/html,application/json")
                    .send()
                    .await
            {
                body(response).await
            } else {
                None
            };
            self.update(name, raw.as_deref(), chrono::Utc::now().timestamp());
        }
    }

    fn update(&mut self, name: &str, raw: Option<&str>, now: i64) {
        if let Some(Value::Object(fields)) = raw.and_then(|s| parse(name, s)) {
            self.data.as_object_mut().unwrap().extend(fields);
            self.data["updated_at"] = now.into();
            self.data["sources"][name] =
                json!({"status":"ok","last_success_at":now,"last_error":null});
        } else {
            let source = &mut self.data["sources"][name];
            source["status"] = "error".into();
            source["last_error"] = "public source unavailable or unsupported".into();
        }
        self.data["status"] = if SOURCES
            .iter()
            .all(|(source, _)| self.data["sources"][source]["status"] == "ok")
        {
            "ok"
        } else {
            "partial_failure"
        }
        .into();
    }

    pub fn changes(&self, config: &Value) -> Option<Update> {
        if self.data["sources"]["home"]["status"] != "ok" {
            return None;
        }
        let seen = self.seen.as_ref().ok()?;
        let notify = seen.is_some()
            && config["radar_notifications"]["enabled"] != false
            && config["rules"]["radar_notifications_enabled"] != false;
        let previous = seen.as_deref().unwrap_or_default();
        let mut keys = Vec::new();
        let mut unique = HashSet::new();
        let mut high = Vec::new();
        for category in ["reset_ledger", "news"] {
            for item in self.data[category].as_array()? {
                let key = fingerprint(category, item);
                if unique.insert(key.clone()) {
                    if notify
                        && !previous.contains(&key)
                        && classify_radar_importance(category, item) == "high"
                    {
                        high.push((
                            category,
                            item["title"].as_str().unwrap_or("重要信息更新"),
                            key.clone(),
                        ));
                    }
                    keys.push(key);
                }
            }
        }
        keys.extend(
            previous
                .iter()
                .filter(|key| unique.insert((*key).clone()))
                .cloned(),
        );
        keys.truncate(400);
        Some(Update {
            event: notification(&high),
            keys,
        })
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
                keys.truncate(400);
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

fn fingerprint(category: &str, item: &Value) -> String {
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

fn classify_radar_importance(category: &str, item: &Value) -> &'static str {
    if category == "reset_ledger" || item["importance"] == "high" {
        return "high";
    }
    if item["importance"] == "normal" {
        return "normal";
    }
    let content = ["title", "summary", "detail"]
        .map(|key| item[key].as_str().unwrap_or_default())
        .join(" ")
        .to_lowercase();
    let keywords = [
        "全量重置",
        "额度重置",
        "重置额度",
        "重置券",
        "重置卡",
        "发卡",
        "补偿",
        "赠送额度",
        "翻倍",
        "额度调整",
        "降额",
        "限流",
        "限额",
        "故障",
        "中断",
        "宕机",
        "不可用",
        "服务异常",
        "错误率",
        "大规模报错",
        "通报",
        "封禁",
        "封号",
        "停服",
        "维护公告",
        "outage",
        "incident",
        "major disruption",
        "service disruption",
        "elevated error",
        "degraded performance",
        "rate limit",
        "quota reset",
        "usage reset",
        "reset credit",
        "bonus credit",
        "double quota",
        "ban wave",
        "downtime",
    ];
    if keywords.iter().any(|s| content.contains(s)) {
        "high"
    } else {
        "normal"
    }
}
