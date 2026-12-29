//! Per-endpoint freshness is separate from the merged public view.
use super::{
    SOURCES, Value, beijing, classify_radar_importance, epoch, json, official,
    sources::{LEGACY, Source},
    verify::{self, Cache, Post, Verdict},
};
use sha2::{Digest, Sha256};
use std::{
    cmp::Reverse,
    collections::{HashMap, HashSet},
};

pub(super) const BUDGET: usize = 512 * 1024;
const CATEGORIES: [&str; 2] = ["reset_ledger", "news"];

#[derive(Clone)]
pub(super) struct SourceCache {
    pub data: Value,
    meta: Value,
    status: &'static str,
    updated: Option<i64>,
}

impl SourceCache {
    pub fn new(config: &Value) -> Self {
        let status = if config["radar"]["enabled"] == true {
            "unavailable"
        } else {
            "disabled"
        };
        let mut meta = json!({});
        for s in SOURCES {
            meta[s.id] = json!({"name":s.name,"provider":s.provider,"tier":s.tier,"operator_group":s.operator_group,
                "domain":s.domain,"status":status,"last_success_at":null,"last_error":null,"stale":false,"item_count":0});
        }
        Self {
            data: json!({}),
            meta,
            status,
            updated: None,
        }
    }

    pub fn update(&mut self, source: &Source, parsed: Option<Value>, now: i64) {
        let id = source.id;
        let meta = &mut self.meta[id];
        if let Some(mut rows) = parsed {
            if id.starts_with("resetbell_") {
                restore_retractions(&self.data[id], &mut rows);
            }
            let count: usize = [
                "news",
                "reset_ledger",
                "ratings",
                "speed",
                "incidents",
                "tracks",
            ]
            .iter()
            .filter_map(|key| rows[*key].as_array())
            .map(Vec::len)
            .sum();
            let count = rows["item_count"]
                .as_u64()
                .or_else(|| rows["component_count"].as_u64())
                .unwrap_or(count as u64);
            self.data[id] = rows;
            self.updated = Some(now);
            meta["status"] = "ok".into();
            meta["last_success_at"] = now.into();
            meta["last_error"] = Value::Null;
            meta["stale"] = false.into();
            meta["item_count"] = count.into();
        } else {
            meta["status"] = "error".into();
            meta["last_error"] = "public source unavailable or unsupported".into();
            meta["stale"] = (!meta["last_success_at"].is_null()).into();
        }
        self.status = if SOURCES.iter().all(|s| self.meta[s.id]["status"] == "ok") {
            "ok"
        } else {
            "partial_failure"
        };
    }

    pub fn snapshot(&self, cache: &Cache) -> Value {
        let mut sources = json!({});
        for id in LEGACY {
            let meta = &self.meta[id];
            sources[id] = json!({"status":meta["status"],"last_success_at":meta["last_success_at"],"last_error":meta["last_error"]});
        }
        let (service, incidents) = official::status(&self.data, &self.meta);
        let ledger = merge(&self.data, "reset_ledger", cache);
        let tracks = tracks(
            &self.data["home"]["tracks"],
            &ledger,
            self.meta["home"]["stale"] == true,
            cache,
        );
        let mut view = json!({"status":self.status,"updated_at":self.updated,"sources":sources,
            "source_meta":self.meta,"service_status":service,"tracks":tracks,"incidents":incidents});
        view["reset_ledger"] = Value::Array(ledger);
        view["news"] = Value::Array(merge(&self.data, "news", cache));
        for key in ["ratings", "speed"] {
            let mut values = Vec::new();
            for s in SOURCES {
                for mut row in rows(&self.data[s.id], key).iter().cloned() {
                    row["source"] = s.id.into();
                    row["source_name"] = s.name.into();
                    if row["provider"].is_null() {
                        row["provider"] = s.provider.into();
                    }
                    values.push(row);
                }
            }
            view[key] = Value::Array(values);
        }
        view
    }
}

fn rows<'a>(obj: &'a Value, key: &str) -> &'a [Value] {
    obj[key].as_array().map(Vec::as_slice).unwrap_or_default()
}

// Fall back to the previous poll only when this batch supplied no evidence.
fn restore_retractions(previous: &Value, next: &mut Value) {
    let mut removed = Vec::new();
    for key in CATEGORIES {
        if let Some(entries) = next[key].as_array_mut() {
            entries.retain(|entry| {
                if entry["phase"] == "retracted" && rows(entry, "evidence_urls").is_empty() {
                    for old_key in CATEGORIES {
                        if let Some(old) = rows(previous, old_key)
                            .iter()
                            .find(|old| old["id"] == entry["id"])
                        {
                            let mut row = old.clone();
                            row["phase"] = "retracted".into();
                            row["suppressed"] = true.into();
                            removed.push((old_key, row));
                            return false;
                        }
                    }
                }
                true
            });
        }
    }
    for (key, row) in removed {
        next[key].as_array_mut().unwrap().push(row);
    }
}

pub(super) fn negative(content: &str) -> bool {
    let s = content.to_lowercase();
    [
        "missing",
        "no reset",
        "not reset",
        "when will",
        "request a",
        "countdown",
        "display bug",
        "quota_bucket",
        "未收到",
        "没收到",
        "什么时候重置",
        "倒计时",
        "尚未重置",
        "未重置",
    ]
    .iter()
    .any(|phrase| s.contains(phrase))
}

pub(super) fn landed(phase: &str) -> bool {
    matches!(phase, "completed" | "confirmed" | "observed")
}

fn supports(snippet: &str, kind: &str, phase: &str) -> bool {
    let s = snippet.to_lowercase();
    if negative(&s) {
        return false;
    }
    let reset = s.contains("reset") || s.contains("重置");
    let banked = s.contains("banked") || s.contains("reset card") || s.contains("重置卡");
    let matches = match kind {
        "banked_reset" => banked,
        "direct_reset" => reset && !banked,
        "credit_grant" => s.contains("credit"),
        "quota_policy" => s.contains("quota") || s.contains("rate limit"),
        _ => reset || s.contains("quota") || s.contains("outage"),
    };
    matches
        && (!landed(phase)
            || [
                "we've reset",
                "we’ve reset",
                "we reset",
                "have reset",
                "has reset",
                "just reset",
                "reset is live",
                "completed",
                "done",
                "have been reset",
                "has been reset",
                "已重置",
                "已完成",
            ]
            .iter()
            .any(|p| s.contains(p)))
}

struct Report<'a> {
    order: usize,
    source: &'static Source,
    row: &'a Value,
    provider: &'a str,
    kind: &'a str,
    phase: &'a str,
    time: i64,
    post: Option<Post>,
    primary: bool,
    official: bool,
    negative: bool,
}

impl<'a> Report<'a> {
    fn new(order: usize, source: &'static Source, row: &'a Value, cache: &Cache) -> Option<Self> {
        let provider = row["provider"].as_str().unwrap_or(source.provider);
        let kind = row["kind"].as_str().unwrap_or("news");
        let phase = row["phase"].as_str().unwrap_or("announced");
        let time = row["published_at_epoch"].as_i64().unwrap_or_default();
        let post = row["url"].as_str().and_then(Post::parse);
        if post.is_none()
            && let Some(id) = row["ledger_event"]
                .as_str()
                .and_then(|s| s.strip_prefix("x:"))
            && !verify::valid_id(id.split(':').next()?)
        {
            return None;
        }
        let mut primary = false;
        let mut official = source.tier == "official";
        let mut denied = false;
        if let Some(p) = &post {
            if !verify::valid_id(&p.id) {
                return None;
            }
            match cache.get(p) {
                Some(Verdict::Invalid) => return None,
                Some(Verdict::Verified { handle, .. }) if handle != &p.handle => return None,
                Some(Verdict::Verified { snippet, .. }) if p.provider() == Some(provider) => {
                    primary = true;
                    denied = negative(snippet);
                    official = supports(snippet, kind, phase);
                }
                _ => (),
            }
        }
        let negative = denied
            || ["title", "detail", "summary"]
                .into_iter()
                .any(|k| row[k].as_str().is_some_and(negative));
        Some(Self {
            order,
            source,
            row,
            provider,
            kind,
            phase,
            time,
            post,
            primary,
            official,
            negative,
        })
    }

    fn origin(&self) -> String {
        if self.row["observation"] == true {
            format!(
                "obs:{}:{}:{}:{}",
                self.source.operator_group,
                self.provider,
                self.kind,
                self.day()
            )
        } else if let Some(post) = &self.post {
            format!("x:{}", post.id)
        } else if let Some(link) = rows(self.row, "evidence_urls")
            .first()
            .and_then(Value::as_str)
        {
            link.into()
        } else {
            format!("site:{}", self.source.operator_group)
        }
    }

    fn day(&self) -> i64 {
        (self.time + 8 * 3600).div_euclid(86400)
    }

    fn key(&self) -> String {
        let claim = if self.phase == "scheduled" {
            "preview"
        } else {
            "event"
        };
        let origin = if let Some(p) = &self.post {
            format!("x:{}", p.id)
        } else if let Some(id) = self.row["id"]
            .as_str()
            .or_else(|| self.row["ledger_event"].as_str())
            .filter(|s| !s.is_empty())
        {
            format!("{}:{id}", self.source.id)
        } else {
            format!(
                "{}:{}",
                self.time,
                super::seen::fingerprint(self.kind, self.row)
            )
        };
        format!("{}:{}:{claim}:{origin}", self.provider, self.kind)
    }

    fn same_reset(&self, other: &Self) -> bool {
        if self.provider != other.provider
            || self.kind != other.kind
            || !landed(self.phase)
            || !landed(other.phase)
            || self.time == 0
            || other.time == 0
        {
            return false;
        }
        self.day() == other.day()
            || self.time.abs_diff(other.time)
                <= if self.kind == "banked_reset" {
                    12 * 3600
                } else {
                    6 * 3600
                }
    }
}

fn merge(data: &Value, category: &str, cache: &Cache) -> Vec<Value> {
    let mut reports = Vec::new();
    for source in SOURCES {
        for row in rows(&data[source.id], category) {
            if let Some(report) = Report::new(reports.len(), source, row, cache) {
                reports.push(report);
            }
        }
    }
    // Match a day-only receipt to the first round even on newest-first feeds.
    if category == "reset_ledger" {
        reports.sort_by_key(|report| report.time);
    }
    let mut strong = HashMap::new();
    let mut groups: Vec<Vec<Report>> = Vec::new();
    for report in reports {
        let key = report.key();
        let index = strong
            .get(&key)
            .copied()
            .or_else(|| {
                if category != "reset_ledger" || !landed(report.phase) {
                    return None;
                }
                groups.iter().position(|group| {
                    // A receipt without a post cannot join two different posts.
                    group.iter().any(|r| report.same_reset(r))
                        && report.post.as_ref().is_none_or(|post| {
                            group
                                .iter()
                                .filter_map(|r| r.post.as_ref())
                                .all(|p| p.id == post.id)
                        })
                })
            })
            .unwrap_or_else(|| {
                groups.push(Vec::new());
                groups.len() - 1
            });
        strong.insert(key, index);
        groups[index].push(report);
    }
    // Preserve source priority for display, evidence and attribution.
    for group in &mut groups {
        group.sort_by_key(|r| r.order);
    }
    let mut items: Vec<_> = groups
        .iter()
        .map(|group| combine(group, category, cache))
        .collect();
    items.sort_by_key(|v| Reverse(v["published_at_epoch"].as_i64()));
    items
}

fn combine(group: &[Report], category: &str, cache: &Cache) -> Value {
    let first = &group[0];
    let source = first.source;
    let mut item = first.row.clone();
    let mut reported = Vec::new();
    let mut urls = Vec::new();
    let mut origins = HashSet::new();
    let mut operators = HashSet::new();
    let mut phase = first.phase;
    let mut newest = first.time;
    let mut official = false;
    let mut primary = false;
    let mut curated = false;
    let mut conflicted = false;
    let mut eligible = false;
    let mut blocked = false;
    let rank = |phase| match phase {
        "confirmed" => 5,
        "completed" => 4,
        "observed" => 3,
        "in_progress" => 2,
        "announced" => 1,
        _ => 0,
    };
    for r in group {
        if !reported.contains(&r.source.id) {
            reported.push(r.source.id);
        }
        let links = std::iter::once(&r.row["url"]).chain(rows(r.row, "evidence_urls"));
        for url in links.filter_map(Value::as_str).filter(|s| !s.is_empty()) {
            if urls.len() >= 32 {
                break;
            }
            if let Some(p) = Post::parse(url)
                && (!verify::valid_id(&p.id) || matches!(cache.get(&p), Some(Verdict::Invalid)))
            {
                continue;
            }
            if !urls.contains(&url) {
                urls.push(url);
            }
        }
        newest = newest.max(r.time);
        conflicted |= r.phase == "retracted";
        blocked |= r.negative;
        primary |= r.primary;
        if r.negative || r.row["suppressed"] == true {
            continue;
        }
        if !eligible || rank(r.phase) > rank(phase) {
            phase = r.phase;
        }
        eligible = true;
        official |= r.official && (!landed(phase) || landed(r.phase));
        curated |= r.row["curated"] == true;
        origins.insert(r.origin());
        operators.insert(r.source.operator_group);
    }
    let count = origins.len().min(operators.len()).max(1);
    let verification = if conflicted {
        phase = "retracted";
        "conflicted"
    } else if source.tier == "official" {
        "official"
    } else if phase == "scheduled" || !eligible {
        "unverified"
    } else if official && (!landed(phase) || group.iter().any(|r| r.official && landed(r.phase))) {
        "official"
    } else if count >= 2 {
        "corroborated"
    } else if curated {
        "curated"
    } else {
        "community"
    };
    let published = if newest != 0 {
        beijing(newest)
    } else {
        String::new()
    };
    let date: String = published.chars().take(10).collect();
    let provider = first.provider;
    let kind = first.kind;
    // A calendar day is only a fallback identity. Two different primary posts
    // may describe different rounds on the same day.
    let primary_report = group.iter().find(|r| r.post.is_some());
    let id = if category == "reset_ledger"
        && primary_report.is_none()
        && !date.is_empty()
        && landed(phase)
    {
        format!("evt_{provider}_{date}_{kind}")
    } else {
        let prefix = if category == "news" { "news" } else { "evt" };
        let digest = format!(
            "{:x}",
            Sha256::digest(primary_report.unwrap_or(first).key())
        );
        format!("{prefix}_{}", &digest[..24])
    };
    if category == "reset_ledger" {
        item["date"] = date.into();
    }
    for field in ["curated", "observation", "suppressed"] {
        item.as_object_mut().unwrap().remove(field);
    }
    item["id"] = id.into();
    item["published_at"] = published.into();
    item["published_at_epoch"] = newest.into();
    item["provider"] = provider.into();
    if item["product"].is_null() {
        item["product"] = provider.into();
    }
    item["kind"] = kind.into();
    item["phase"] = phase.into();
    item["source"] = source.id.into();
    item["source_name"] = source.name.into();
    item["reported_by"] = json!(reported);
    item["independent_evidence_count"] = count.into();
    item["primary_verified"] = primary.into();
    item["verification"] = verification.into();
    item["url"] = urls.first().copied().unwrap_or_default().into();
    item["evidence_urls"] = json!(urls);
    let important = eligible
        && !blocked
        && !conflicted
        && phase != "scheduled"
        && kind != "release"
        && if category == "reset_ledger" {
            matches!(verification, "official" | "corroborated" | "curated")
        } else {
            group.iter().any(|r| {
                r.row["suppressed"] != true && classify_radar_importance("news", r.row) == "high"
            })
        };
    item["importance"] = if important { "high" } else { "normal" }.into();
    item
}

fn tracks(home: &Value, ledger: &[Value], stale: bool, cache: &Cache) -> Vec<Value> {
    let mut result = Vec::new();
    for provider in ["codex", "antigravity"] {
        for (track, kind) in [
            ("hard_reset", "direct_reset"),
            ("banked_reset", "banked_reset"),
        ] {
            let upstream = home
                .as_array()
                .into_iter()
                .flatten()
                .find(|v| provider == "codex" && v["track"] == track);
            let latest = ledger.iter().find(|v| {
                v["provider"] == provider
                    && v["kind"] == kind
                    && v["phase"] != "retracted"
                    && v["phase"] != "scheduled"
                    && v["verification"] != "unverified"
            });
            let upstream = upstream.filter(|row| {
                if row["url"].as_str().and_then(Post::parse).is_some_and(|p| {
                    !verify::valid_id(&p.id) || matches!(cache.get(&p), Some(Verdict::Invalid))
                }) {
                    return false;
                }
                !stale
                    || latest.is_none_or(|entry| {
                        entry["published_at_epoch"].as_i64()
                            <= row["updated_at"].as_str().and_then(epoch)
                    })
            });
            let detail = if let Some(row) = upstream {
                row
            } else if let Some(row) = latest {
                row
            } else {
                continue;
            };
            let observed = detail["updated_at"].as_str().and_then(epoch);
            let evidence = latest.filter(|v| {
                upstream.is_none()
                    || observed.is_some_and(|t| {
                        v["published_at_epoch"]
                            .as_i64()
                            .is_some_and(|e| e.abs_diff(t) < 86400)
                    })
                    || (detail["url"] != "" && v["url"] == detail["url"])
            });
            let mut row = json!({"id":format!("{provider}:{track}"),"provider":provider,"track":track,
                "state":if upstream.is_some(){&detail["state"]}else{&detail["phase"]},
                "headline":if upstream.is_some(){&detail["headline"]}else{&detail["title"]},
                "detail":detail["detail"],"url":detail["url"],
                "updated_at":if upstream.is_some(){&detail["updated_at"]}else{&detail["published_at"]},
                "verification":"curated","reported_by":["home"],"independent_evidence_count":1});
            if let Some(item) = evidence {
                for field in ["verification", "reported_by", "independent_evidence_count"] {
                    row[field] = item[field].clone();
                }
                if row["url"] == "" {
                    row["url"] = item["url"].clone();
                }
            }
            result.push(row);
        }
    }
    result
}

// Account for the exact escaped UTF-8 and comma cost without serializing the
// entire view on each pop. The complete untrimmed history seeds notification baselines.
pub(super) fn trim(data: &mut Value) {
    let mut size = serde_json::to_vec(data).unwrap().len();
    for (key, keep) in [
        ("news", 0),
        ("speed", 0),
        ("ratings", 0),
        ("incidents", 0),
        ("reset_ledger", 1),
    ] {
        if size <= BUDGET {
            return;
        }
        let Some(list) = data[key].as_array_mut() else {
            continue;
        };
        let mut i = list.len();
        while size > BUDGET && i > keep {
            i -= 1;
            if key == "incidents" && list[i]["active"] == true {
                continue;
            }
            let removed = list.remove(i);
            size -= serde_json::to_vec(&removed).unwrap().len() + usize::from(!list.is_empty());
        }
    }
    if size > BUDGET {
        // Even if the entire incident feed is active, keep the newest rows.
        if let Some(items) = data["incidents"].as_array_mut() {
            for item in items.iter_mut() {
                item["summary"] = "".into();
            }
        }
        size = serde_json::to_vec(data).unwrap().len();
        for key in ["incidents", "reset_ledger", "tracks"] {
            if let Some(items) = data[key].as_array_mut() {
                while size > BUDGET
                    && let Some(row) = items.pop()
                {
                    size -=
                        serde_json::to_vec(&row).unwrap().len() + usize::from(!items.is_empty());
                }
            }
        }
    }
}
