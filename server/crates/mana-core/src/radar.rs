//! Opt-in public Radar feed. Only fixed HTTPS endpoints receive requests.
mod aggregate;
mod community;
mod home;
mod official;
mod parsers;
mod seen;
mod sources;
#[cfg(test)]
mod tests;
mod verify;

use aggregate::SourceCache;
use chrono::{DateTime, FixedOffset, NaiveDate, NaiveDateTime, TimeZone};
use reqwest::{Client, Response, Url, header, redirect, retry};
pub use seen::Update;
use serde_json::{Value, json};
use sources::{Mime, SOURCES};
use std::{io, path::PathBuf, sync::Arc, time::Duration};
use tokio::{
    task::JoinSet,
    time::{Instant, timeout_at},
};

const MAX_BYTES: usize = 6 * 1024 * 1024;
const PARALLELISM: usize = 4;

pub fn interval(config: &Value) -> Duration {
    let seconds = config["radar"]
        .get("poll_interval_seconds")
        .unwrap_or(&config["radar_notifications"]["poll_interval_seconds"])
        .as_i64()
        .unwrap_or(900);
    Duration::from_secs(seconds.max(300) as u64)
}

pub fn initial_snapshot(config: &Value) -> Value {
    SourceCache::new(config).snapshot(&verify::Cache::new())
}

async fn body(mut response: Response, kind: Mime, limit: usize) -> Option<String> {
    let mime = response
        .headers()
        .get(header::CONTENT_TYPE)?
        .to_str()
        .ok()?
        .split(';')
        .next()?
        .trim()
        .to_ascii_lowercase();
    if response.status() != reqwest::StatusCode::OK
        || !kind.accepts(&mime)
        || response.content_length().is_some_and(|n| n > limit as u64)
    {
        return None;
    }
    let mut data = Vec::new();
    while let Some(chunk) = response.chunk().await.ok()? {
        if chunk.len() > limit - data.len() {
            return None;
        }
        data.extend_from_slice(&chunk);
    }
    String::from_utf8(data).ok()
}

// Only the known endpoint URLs are fetched. Strip private query parameters even
// on display links, and never reinterpret a relative URL against a vendor host.
fn safe_url(s: &str) -> Option<String> {
    if s.len() > 2048
        || !s.trim().get(..8)?.eq_ignore_ascii_case("https://")
        || s.chars().any(char::is_control)
    {
        return None;
    }
    let mut url = Url::parse(s.trim()).ok()?;
    if url.scheme() != "https"
        || url.host().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return None;
    }
    url.set_query(None);
    url.set_fragment(None);
    (url.as_str().len() <= 2048).then(|| url.into())
}

fn beijing_offset() -> FixedOffset {
    FixedOffset::east_opt(8 * 3600).unwrap()
}

fn epoch(s: &str) -> Option<i64> {
    if s.len() > 96 {
        return None;
    }
    if let Ok(dt) = DateTime::parse_from_rfc3339(s).or_else(|_| DateTime::parse_from_rfc2822(s)) {
        return Some(dt.timestamp());
    }
    let dt = s
        .replace(' ', "T")
        .parse::<NaiveDateTime>()
        .ok()
        .or_else(|| NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M").ok())
        .or_else(|| s.parse::<NaiveDate>().ok()?.and_hms_opt(0, 0, 0))?;
    Some(
        beijing_offset()
            .from_local_datetime(&dt)
            .single()?
            .timestamp(),
    )
}

fn beijing(time: i64) -> String {
    beijing_offset()
        .timestamp_opt(time, 0)
        .single()
        .map(|dt| dt.format("%Y-%m-%d %H:%M").to_string())
        .unwrap_or_default()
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

pub struct Provider {
    data: Value,
    cache: Arc<SourceCache>,
    path: PathBuf,
    seen: io::Result<Option<Vec<String>>>,
}

// Start only four requests, including when called for the oEmbed phase. Dropping
// the set aborts outstanding requests and leaves completed results intact.
async fn bounded<T: Send + 'static>(
    jobs: impl Iterator<Item = impl Future<Output = T> + Send + 'static>,
    deadline: Instant,
) -> Vec<T> {
    let mut jobs = jobs.fuse();
    let mut tasks = JoinSet::new();
    let mut results = Vec::new();
    while Instant::now() < deadline {
        while tasks.len() < PARALLELISM {
            let Some(job) = jobs.next() else { break };
            tasks.spawn(job);
        }
        match timeout_at(deadline, tasks.join_next()).await {
            Ok(Some(Ok(value))) => results.push(value),
            Ok(Some(Err(_))) => continue,
            _ => break,
        }
    }
    results
}

impl Provider {
    pub fn new(config: &Value, path: PathBuf) -> Self {
        let cache = Arc::new(SourceCache::new(config));
        let data = cache.snapshot(&verify::Cache::new());
        let seen = seen::read_seen(&path);
        Self {
            data,
            cache,
            path,
            seen,
        }
    }

    pub fn snapshot(&self) -> Value {
        let mut snapshot = self.data.clone();
        aggregate::trim(&mut snapshot);
        snapshot
    }

    pub async fn poll(&mut self) {
        if self.data["status"] == "disabled" {
            return;
        }
        let deadline = Instant::now() + Duration::from_secs(35);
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
            .build()
            .ok();
        let jobs = SOURCES.iter().map(|s| {
            let client = client.clone();
            async move {
                let response = client?
                    .get(s.url)
                    .header(header::ACCEPT, s.mime_kind.accept())
                    .send()
                    .await
                    .ok()?;
                let raw = body(response, s.mime_kind, MAX_BYTES).await?;
                let parsed = tokio::task::spawn_blocking(move || parsers::parse(s.id, &raw))
                    .await
                    .ok()??;
                Some((s.id, parsed))
            }
        });
        // Reserve time for merging and serializing even when many hosts time out.
        let requests_until = deadline - Duration::from_secs(1);
        let mut results: std::collections::HashMap<_, _> = bounded(jobs, requests_until)
            .await
            .into_iter()
            .flatten()
            .collect();
        let now = chrono::Utc::now().timestamp();
        let cache = Arc::make_mut(&mut self.cache);
        for s in SOURCES {
            cache.update(s, results.remove(s.id), now);
        }
        if let Some(client) = client {
            verify::check(&client, &self.cache.data, requests_until).await;
        }
        // Joining large feeds must not block the runtime or commit a late
        // result. The in-flight task has only a read-only cache reference.
        let cache = self.cache.clone();
        let merge = tokio::task::spawn_blocking(move || cache.snapshot(&verify::cache()));
        if let Ok(Ok(view)) = timeout_at(deadline, merge).await {
            self.data = view;
        } else {
            self.aggregation_failed();
        }
    }

    fn aggregation_failed(&mut self) {
        self.data["status"] = "partial_failure".into();
        for key in ["sources", "source_meta"] {
            for state in self.data[key].as_object_mut().unwrap().values_mut() {
                state["status"] = "error".into();
                state["last_error"] = "radar aggregation unavailable".into();
                if key == "source_meta" {
                    state["stale"] = (!state["last_success_at"].is_null()).into();
                }
            }
        }
        self.data["service_status"] = official::services(
            &Value::Null,
            &self.data["source_meta"],
            self.data["incidents"].as_array().unwrap(),
        );
    }
}

fn classify_radar_importance(category: &str, item: &Value) -> &'static str {
    if item["kind"] == "release"
        || ["title", "summary", "detail"]
            .iter()
            .any(|k| item[*k].as_str().is_some_and(aggregate::negative))
    {
        return "normal";
    }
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
