//! Normalize community claims. A tracker citing a post is not a separate observation.
use super::{epoch, safe_url, sources, text, verify::Post};
use serde_json::{Value, json};
use std::collections::BTreeMap;

const MAX_ROWS: usize = 256;
const MAX_EVIDENCE: usize = 32;

fn localized(value: &Value) -> &str {
    [value, &value["zh"], &value["zh-CN"], &value["en"]]
        .into_iter()
        .filter_map(Value::as_str)
        .find(|s| !s.trim().is_empty())
        .unwrap_or_default()
}

fn time(value: &Value) -> Option<i64> {
    epoch(value.as_str()?)
}

fn id(value: &Value) -> Option<&str> {
    value.as_str().filter(|s| {
        (1..=128).contains(&s.len())
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_-:.".contains(&b))
    })
}

fn evidence(value: &Value) -> impl DoubleEndedIterator<Item = &Value> {
    value
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default()
        .iter()
        .take(MAX_EVIDENCE)
}

struct Claim<'a> {
    provider: &'a str,
    kind: &'static str,
    phase: &'static str,
    at: i64,
    id: Option<&'a str>,
    title: &'a str,
    detail: &'a str,
    links: Vec<String>,
    observation: bool,
    suppressed: bool,
}

impl<'a> Claim<'a> {
    fn new(provider: &'a str, kind: &'static str, phase: &'static str, at: i64) -> Self {
        Self {
            provider,
            kind,
            phase,
            at,
            id: None,
            title: "",
            detail: "",
            links: Vec::new(),
            observation: false,
            suppressed: false,
        }
    }

    fn link(&mut self, url: &Value) {
        if self.links.len() < 8
            && let Some(link) = url.as_str().and_then(safe_url)
            && !self.links.contains(&link)
        {
            self.links.push(link);
        }
    }

    // Only synthesize a link when both fields are supplied. ID validity and
    // author allowlisting belong to the shared primary evidence verifier.
    fn post(&mut self, url: &Value, handle: &Value, post: &Value) {
        if !url.is_null() {
            self.link(url);
        } else if let Some(handle) = handle.as_str().map(|s| s.trim_start_matches('@'))
            && (1..=32).contains(&handle.len())
            && handle
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_')
            && let Some(post) = id(post).filter(|s| !matches!(*s, "." | ".."))
        {
            self.link(&Value::String(format!(
                "https://x.com/{handle}/status/{post}"
            )));
        }
    }

    fn finish(self, domain: &str) -> Value {
        let provider = self.provider;
        let label = if provider == "codex" {
            "Codex"
        } else {
            "Antigravity"
        };
        let subject = match self.kind {
            "direct_reset" => "额度重置",
            "banked_reset" => "重置卡",
            "credit_grant" => "赠送额度",
            "quota_policy" => "额度规则调整",
            _ => "动态",
        };
        let status = match self.phase {
            "scheduled" => "预告",
            "in_progress" => "进行中",
            "observed" => " · 监测账户已观察到",
            "completed" => " · 站方报告完成",
            "confirmed" => " · 站方确认",
            "retracted" => " · 已撤回",
            _ => "公告",
        };
        let title = if self.title.is_empty() {
            format!("{label} {subject}{status}")
        } else {
            text(self.title, 160)
        };
        let url = self
            .links
            .first()
            .cloned()
            .unwrap_or_else(|| format!("https://{domain}/"));
        let suppressed = self.suppressed
            || matches!(self.phase, "scheduled" | "retracted")
            || (!self.observation && self.links.is_empty());
        let product = if provider == "antigravity"
            && self.kind == "quota_policy"
            && (url.starts_with("https://aistudio.google.com/")
                || url.starts_with("https://ai.google.dev/"))
        {
            "gemini_api"
        } else {
            provider
        };
        let body = if matches!(self.kind, "direct_reset" | "banked_reset") {
            "detail"
        } else {
            "summary"
        };
        let mut item = json!({
            "provider":provider, "product":product, "kind":self.kind, "phase":self.phase,
            "title":title, (body):text(self.detail, 500), "published_at_epoch":self.at,
            "url":url, "evidence_urls":self.links, "suppressed":suppressed,
            "observation":self.observation, "curated":self.observation,
        });
        if let Some(id) = self.id {
            item["id"] = id.into();
        }
        item
    }
}

fn monitoring_receipt(url: &Value) -> bool {
    url.as_str().and_then(safe_url).is_some_and(|url| {
        url.strip_prefix("https://nextreset.org/codex-reset-")
            .and_then(|s| s.strip_suffix(".txt"))
            .is_some_and(|s| s.len() == 8 && s.bytes().all(|b| b.is_ascii_digit()))
    })
}

fn preview_signal(entry: &Value) -> bool {
    if matches!(
        entry["role"].as_str(),
        Some("announcement" | "preview" | "scheduled")
    ) || entry["preview"] == true
    {
        return true;
    }
    ["summary", "text"].iter().any(|field| {
        let detail = text(localized(&entry[*field]), 500).to_ascii_lowercase();
        ["tomorrow", "next reset", "预告", "明天", "下一轮"]
            .iter()
            .any(|word| detail.contains(word))
    })
}

fn nextreset<'a>(row: &'a Value, previews: &mut Vec<Claim<'a>>) -> Option<Claim<'a>> {
    let kind = match row["resetType"].as_str()? {
        "automatic_global" => "direct_reset",
        "banked" => "banked_reset",
        _ => return None,
    };
    let confirmed = time(&row["confirmedAt"]);
    let (phase, at) = match row["lifecycle"].as_str()? {
        "confirmed" => ("confirmed", confirmed?),
        "scheduled" | "preview" => ("scheduled", time(&row["announcementAt"])?),
        "announced" => ("announced", time(&row["announcementAt"])?),
        "in_progress" | "rollout" => ("in_progress", time(&row["announcementAt"])?),
        "retracted" => ("retracted", time(&row["lastSupportingEvidenceAt"])?),
        // Ignore expired_unconfirmed and the separate possibleSignals collection.
        _ => return None,
    };
    let mut claim = Claim::new("codex", kind, phase, at);
    claim.id = id(&row["eventId"]);
    claim.detail = localized(&row["summary"]);
    claim.link(&row["sourceUrl"]);
    // The site's primary_verified flag is also used for ordinary reposts.
    claim.observation = phase == "confirmed" && monitoring_receipt(&row["sourceUrl"]);
    let start = previews.len();
    for entry in evidence(&row["evidence"]) {
        if phase == "confirmed"
            && let Some(published) = time(&entry["publishedAt"])
            && published > at.saturating_add(15 * 60)
            && preview_signal(entry)
        {
            // A later announcement can occur inside the previous confirmation's evidence.
            let mut preview = Claim::new("codex", kind, "scheduled", published);
            preview.id = id(&entry["evidenceId"]);
            preview.detail = localized(&entry["summary"]);
            preview.link(&entry["sourceUrl"]);
            if !preview.links.is_empty()
                && previews.len() < MAX_ROWS
                && !previews[start..].iter().any(|p| p.links == preview.links)
            {
                previews.push(preview);
            }
        } else {
            claim.observation |= phase == "confirmed"
                && entry["role"] == "confirmation"
                && monitoring_receipt(&entry["sourceUrl"]);
            claim.link(&entry["sourceUrl"]);
        }
    }
    claim
        .links
        .retain(|url| !previews[start..].iter().any(|p| p.links.contains(url)));
    if claim.observation && claim.detail.is_empty() {
        claim.detail = "NextReset 监测账户已观察到额度恢复，个人到账以账号页为准。";
    }
    Some(claim)
}

fn next_gemini(row: &Value) -> Option<Claim<'_>> {
    let (kind, phase) = match row["kind"].as_str()? {
        "reset" => ("direct_reset", "announced"),
        "preview" => ("direct_reset", "scheduled"),
        "policy" => ("quota_policy", "announced"),
        _ => return None,
    };
    let mut claim = Claim::new("antigravity", kind, phase, time(&row["announcedAt"])?);
    claim.id = id(&row["id"]);
    claim.title = localized(&row["title"]);
    claim.detail = localized(&row["summary"]);
    if claim.detail.is_empty() {
        claim.detail = localized(&row["rawText"]);
    }
    if row["sourceKind"] == "x_post" {
        claim.post(&row["sourceUrl"], &row["author"], &row["id"]);
    } else {
        claim.link(&row["sourceUrl"]);
    }
    Some(claim)
}

fn timeline(row: &Value) -> Option<Claim<'_>> {
    if ["preview", "confirmed", "banked_grant"]
        .iter()
        .any(|field| !row[*field].is_null() && !row[*field].is_boolean())
    {
        return None;
    }
    let kind = match row["type"].as_str()? {
        "credits" | "reset" if row["banked_grant"] == true || row["reset_kind"] == "banked" => {
            "banked_reset"
        }
        "reset" => "direct_reset",
        "credits" => "credit_grant",
        _ => return None,
    };
    let observed = (row["source"] == "operator-observed"
        && row["observation_result"] == "reset_observed")
        || (row["source"] == "observed" && kind == "banked_reset" && row["confirmed"] == true);
    let phase = if row["preview"] == true || row["announcement_state"] == "hinted" {
        "scheduled"
    } else if observed {
        "observed"
    } else if row["confirmed"] == true {
        "confirmed"
    } else {
        "announced"
    };
    let at = if phase == "observed" {
        time(&row["observed_at"]).or_else(|| time(&row["announced_at"]))?
    } else {
        time(&row["announced_at"])?
    };
    let mut claim = Claim::new("codex", kind, phase, at);
    claim.observation = phase == "observed";
    claim.id = id(&row["id"]);
    claim.detail = localized(&row["summary"]);
    claim.link(&row["url"]);
    Some(claim)
}

fn tracker(row: &Value) -> Option<Claim<'_>> {
    let provider = match row["provider"].as_str()? {
        p @ ("codex" | "antigravity") => p,
        _ => return None,
    };
    let kind = match row["type"].as_str()? {
        "reset" => "direct_reset",
        "banked" => "banked_reset",
        _ => return None,
    };
    let (phase, at) = match &row["completedAt"] {
        Value::Null => ("announced", time(&row["announcedAt"])?),
        completed => ("completed", time(completed)?),
    };
    let mut claim = Claim::new(provider, kind, phase, at);
    claim.detail = localized(&row["summary"]);
    claim.link(&row["source"]);
    for post in evidence(&row["originalPosts"]) {
        claim.post(&post["url"], &post["author"], &post["postId"]);
    }
    // The tracker may put its own permalink before the post it quotes.
    if let Some(index) = claim
        .links
        .iter()
        .position(|link| Post::parse(link).is_some())
    {
        claim.links[..=index].rotate_right(1);
    }
    Some(claim)
}

fn record<'a>(provider: &'a str, row: &'a Value) -> Option<Claim<'a>> {
    let kind = match row["resetType"].as_str()? {
        "global" => "direct_reset",
        "banked" => "banked_reset",
        _ => return None,
    };
    let effective = time(&row["effectiveAt"]);
    let announced = time(&row["announcedAt"]);
    let (phase, at) = match row["kind"].as_str()? {
        "reset_scheduled" if row["scheduleState"] != "expired" => ("scheduled", announced?),
        "reset_announced" => ("announced", announced?),
        "reset_in_progress" => ("in_progress", announced?),
        // Agy labels a post as completed even while rollout is only announced.
        "reset_completed" if provider == "antigravity" && effective.is_none() => {
            ("announced", announced?)
        }
        "reset_completed" => (
            "completed",
            time(&row["completedAt"]).or(effective).or(announced)?,
        ),
        _ => return None,
    };
    let mut claim = Claim::new(provider, kind, phase, at);
    claim.id = id(&row["id"]);
    let source = &row["source"];
    claim.observation = phase == "completed"
        && (effective.is_some() || time(&row["completedAt"]).is_some())
        && source["origin"] == "operator"
        && (row["fulfillmentOrigin"] == "manual"
            || claim.id.is_some_and(|s| s.starts_with("manual:")));
    claim.detail = localized(&row["translatedText"]);
    if claim.detail.is_empty() {
        claim.detail = localized(&row["text"]);
    }
    if claim.detail.is_empty() && claim.observation {
        claim.detail = "站方已人工确认，具体到账以个人账号额度页为准。";
    }
    claim.post(&source["url"], &source["handle"], &source["postId"]);
    Some(claim)
}

fn withdrawn(row: &Value) -> bool {
    let item = &row["item"];
    matches!(
        row["operation"].as_str(),
        Some("remove" | "retract" | "retracted")
    ) || matches!(item["stage"].as_str(), Some("withdrawn" | "retracted"))
        || item["decision"]["withdrawn"] == true
        || item["decision"]["withdrawnByOfficial"] == true
}

fn bell_version(row: &Value) -> Option<u64> {
    let version = &row["version"];
    version
        .as_u64()
        .or_else(|| version.as_str().filter(|s| s.len() <= 20)?.parse().ok())
}

fn bell_newer(row: &Value, old: &Value) -> bool {
    if let (Some(new), Some(previous)) = (bell_version(row), bell_version(old))
        && new != previous
    {
        return new > previous;
    }
    if let (Some(new), Some(previous)) = (time(&row["changed_at"]), time(&old["changed_at"]))
        && new != previous
    {
        return new > previous;
    }
    withdrawn(row) || !withdrawn(old)
}

fn bell_item<'a>(provider: &'a str, row: &'a Value, checked: Option<i64>) -> Option<Claim<'a>> {
    let item = &row["item"];
    let removed = withdrawn(row);
    let kind = match item["type"].as_str() {
        Some("global_reset") => "direct_reset",
        Some("banked_grant") => "banked_reset",
        Some("credit_grant") => "credit_grant",
        // paid_reset describes changes to purchasing instant resets.
        Some("rule_change" | "quota_notice" | "usage_discount" | "paid_reset") => "quota_policy",
        _ if removed => "news",
        _ => return None,
    };
    let (phase, at) = if removed {
        // A removal can contain only the prior record ID. Retain it for the cache.
        (
            "retracted",
            time(&row["changed_at"]).or(checked).unwrap_or_default(),
        )
    } else {
        let phase = match item["stage"].as_str()? {
            "planned" | "scheduled" => "scheduled",
            "reported" | "announced" => "announced",
            "in_progress" => "in_progress",
            "claimed_complete" | "completed" => "completed",
            _ => return None,
        };
        (phase, time(&item["latestAt"])?)
    };
    let mut claim = Claim::new(provider, kind, phase, at);
    claim.id = id(&row["id"]);
    claim.title = localized(&item["title"]);
    claim.detail = localized(&item["summary"]);
    claim.suppressed =
        item["notificationSuppressed"].as_bool().unwrap_or(true) || item["historical"] == true;
    // Background posts can belong to other events. Display the newest direct
    // evidence first, without treating ResetBell's authority flag as proof.
    for entry in evidence(&item["timeline"]).rev() {
        if entry["kind"] == "background" {
            continue;
        }
        let proof = &entry["evidence"];
        if proof["source"] == "X" {
            claim.post(&proof["url"], &proof["author"], &entry["postId"]);
        } else {
            claim.link(&proof["url"]);
        }
    }
    Some(claim)
}

fn bell<'a>(provider: &'a str, rows: &'a [Value], checked: Option<i64>) -> Vec<Claim<'a>> {
    let expected = if provider == "codex" {
        "codex"
    } else {
        "gemini"
    };
    let mut revisions = BTreeMap::new();
    for row in rows {
        let Some(key) = id(&row["id"]) else { continue };
        let item = &row["item"];
        if !matches!(
            row["operation"].as_str(),
            Some("upsert" | "remove" | "retract" | "retracted")
        ) || (!row["provider"].is_null() && row["provider"] != expected)
            || (!item["provider"].is_null() && item["provider"] != expected)
            || (!item["id"].is_null() && item["id"] != key)
        {
            continue;
        }
        // Changes may arrive newest first. Keep the most recent upsert as
        // well as the winning revision in case the latter only names an ID.
        let (latest, upsert) = revisions.entry(key).or_insert((row, None));
        if bell_newer(row, latest) {
            *latest = row;
        }
        if !withdrawn(row) && upsert.is_none_or(|old| bell_newer(row, old)) {
            *upsert = Some(row);
        }
    }
    revisions
        .into_values()
        .filter_map(|(row, upsert)| {
            let claim = bell_item(provider, row, checked)?;
            if claim.phase == "retracted"
                && claim.links.is_empty()
                && let Some(mut original) = upsert.and_then(|old| bell_item(provider, old, checked))
                && !original.links.is_empty()
            {
                original.phase = "retracted";
                return Some(original);
            }
            Some(claim)
        })
        .collect()
}

fn antigravity(row: &Value) -> Option<Claim<'_>> {
    if row["type"] != "regular" {
        return None;
    }
    let mut claim = Claim::new(
        "antigravity",
        "direct_reset",
        "announced",
        time(&row["timestamp"])?,
    );
    claim.id = id(&row["id"]);
    claim.detail = localized(&row["summary"]);
    if claim.detail.is_empty() {
        claim.detail = localized(&row["textI18n"]);
    }
    claim.post(&row["url"], &row["authorHandle"], &row["tweetId"]);
    Some(claim)
}

pub(super) fn parse(name: &str, data: &Value) -> Option<Value> {
    let source = sources::get(name)?;
    if data["ok"] == false
        || data["stale"] == true
        || data["available"] == false
        || data["meta"]["fresh"] == false
    {
        return None;
    }
    let rows = match name {
        "nextreset_codex" | "reset_tracker" if data["schemaVersion"] == "1.0" => &data["events"],
        "nextreset_gemini" if data["product"] == "google_gemini" => &data["data"],
        "codex_reset" => &data["events"],
        "didcodexreset" | "agyreset" if data["ok"] == true => &data["data"]["items"],
        "resetbell_codex" | "resetbell_gemini" => &data["data"],
        "antigravity_resets" => &data["resets"],
        _ => return None,
    }
    .as_array()?;
    // Never process half a batch of revisions and lose the later retraction.
    if rows.len() > MAX_ROWS {
        return None;
    }
    let claims = if matches!(name, "resetbell_codex" | "resetbell_gemini") {
        bell(source.provider, rows, time(&data["checked_at"]))
    } else {
        let mut previews = Vec::new();
        let mut claims: Vec<_> = rows
            .iter()
            .filter_map(|row| match name {
                "nextreset_codex" => nextreset(row, &mut previews),
                "nextreset_gemini" => next_gemini(row),
                "codex_reset" => timeline(row),
                "reset_tracker" => tracker(row),
                "didcodexreset" | "agyreset" => record(source.provider, row),
                "antigravity_resets" => antigravity(row),
                _ => None,
            })
            .collect();
        claims.extend(previews);
        claims
    };
    if !rows.is_empty() && claims.is_empty() {
        return None;
    }
    let (mut ledger, mut news) = (Vec::new(), Vec::new());
    for claim in claims {
        let target = if matches!(claim.kind, "direct_reset" | "banked_reset") {
            &mut ledger
        } else {
            &mut news
        };
        target.push(claim.finish(source.domain));
    }
    Some(json!({"reset_ledger":ledger, "news":news}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn confirmed_event_keeps_the_boundary_but_excludes_later_previews() {
        let boundary = "https://x.com/openai/status/1111111111111111111";
        let later = "https://x.com/openai/status/2222222222222222222";
        let data = json!({"schemaVersion":"1.0","events":[{
            "resetType":"automatic_global","lifecycle":"confirmed","confirmedAt":"2026-01-01T00:00:00Z",
            "verificationStatus":"primary_verified","sourceUrl":later,
            "evidence":[
                {"role":"announcement","publishedAt":"2026-01-01T00:15:00Z","sourceUrl":boundary},
                {"role":"announcement","publishedAt":"2026-01-01T00:15:01Z","sourceUrl":later},
                {"role":"timing_update","text":"Tomorrow","publishedAt":"2026-01-01T00:16:00Z","sourceUrl":later}
            ]
        }]});
        let parsed = parse("nextreset_codex", &data).unwrap();
        let rows = parsed["reset_ledger"].as_array().unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0]["evidence_urls"], json!([boundary]));
        assert_eq!(rows[0]["observation"], false);
        assert_eq!(rows[1]["phase"], "scheduled");
        assert_eq!(rows[1]["evidence_urls"], json!([later]));
        assert_eq!(rows[1]["suppressed"], true);
    }

    #[test]
    fn revisions_do_not_resurrect_a_removed_claim() {
        let older = json!({"operation":"upsert","id":"claim","version":"9","provider":"gemini",
            "item":{"id":"claim","type":"global_reset","stage":"claimed_complete",
                "latestAt":"2026-01-01T00:00:00Z","notificationSuppressed":false}});
        for op in ["remove", "retract"] {
            let remove = json!({"operation":op,"id":"claim","version":"10",
                "changed_at":"2026-01-01T00:01:00Z"});
            for data in [
                json!({"data":[older,remove]}),
                json!({"data":[remove,older]}),
            ] {
                let parsed = parse("resetbell_gemini", &data).unwrap();
                assert_eq!(parsed["reset_ledger"], json!([]));
                assert_eq!(parsed["news"].as_array().unwrap().len(), 1);
                assert_eq!(parsed["news"][0]["id"], "claim");
                assert_eq!(parsed["news"][0]["phase"], "retracted");
                assert_eq!(parsed["news"][0]["suppressed"], true);
            }
        }
    }

    #[test]
    fn id_only_post_keeps_short_ids_for_the_verifier() {
        let data = json!({"resets":[{"type":"regular","timestamp":"2026-01-01T00:00:00Z",
            "tweetId":"1234","authorHandle":"_mohansolo","source":"verified"}]});
        let parsed = parse("antigravity_resets", &data).unwrap();
        let row = &parsed["reset_ledger"][0];
        assert_eq!(row["url"], "https://x.com/_mohansolo/status/1234");
        assert_eq!(row["observation"], false);
        assert_eq!(row["curated"], false);
    }

    #[test]
    fn incompatible_or_stale_data_is_not_a_successful_empty_snapshot() {
        assert!(parse("reset_tracker", &json!({"schemaVersion":"2.0","events":[]})).is_none());
        assert!(
            parse(
                "nextreset_gemini",
                &json!({"product":"google_gemini","data":[],"meta":{"fresh":false}})
            )
            .is_none()
        );
        assert!(
            parse(
                "codex_reset",
                &json!({"events":[{"type":"reset","announced_at":"invalid"}]})
            )
            .is_none()
        );
        assert!(parse("codex_reset", &json!({"events":[]})).is_some());
        let oversize = vec![json!({"operation":"remove","id":"a"}); MAX_ROWS + 1];
        assert!(parse("resetbell_codex", &json!({"data":oversize})).is_none());
    }
}
