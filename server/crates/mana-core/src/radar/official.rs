//! Official status feeds and Antigravity announcements.
#[path = "xml.rs"]
mod xml;

use super::{beijing, classify_radar_importance, epoch, home::decoded, safe_url, text};
use serde_json::{Value, json};
use std::collections::BTreeMap;

const CLOUD: &str = "google_cloud_incidents";
const WORKSPACE: &str = "google_workspace_incidents";

fn field<'a>(row: &'a Value, key: &str) -> &'a str {
    row[key].as_str().unwrap_or_default().trim()
}

fn identifier(id: &str) -> Option<&str> {
    (!id.is_empty()
        && id.len() <= 96
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-')))
    .then_some(id)
}

fn component(s: &str) -> bool {
    [
        ("01JVCV8YSWZFRSM1G5CVP253SK", "Codex on Web"),
        ("01KMP3KP5MGE23B80K1EK4S8PV", "Codex API"),
        ("01KMKFAMWKNQ84Z1766MV08ZDE", "CLI"),
        ("01KMP3KP5M8X0EBTVW6KN327EE", "VS Code extension"),
        ("01KMKFAMWKQ81YWSE1Z18R6VHR", "Codex in ChatGPT Desktop"),
        ("01JP8CD9JR3HR6Y7G4Q75N4DVW", "Responses"),
    ]
    .iter()
    .any(|&(id, name)| s == id || s.eq_ignore_ascii_case(name))
}

fn codex_component(row: &Value) -> bool {
    row.as_str().is_some_and(component)
        || ["id", "name", "component_id", "code"]
            .iter()
            .any(|key| component(field(row, key)))
}

fn mentions_codex(s: &str) -> bool {
    s.split(|c: char| c != '_' && !c.is_alphanumeric())
        .any(|word| word.eq_ignore_ascii_case("codex"))
}

fn relevant(row: &Value) -> bool {
    mentions_codex(field(row, "body"))
        || ["components", "affected_components", "component_ids"]
            .iter()
            .any(|key| {
                row[*key]
                    .as_array()
                    .is_some_and(|items| items.iter().any(codex_component))
            })
}

fn summary(data: &Value) -> Option<Value> {
    let components = data["components"].as_array()?;
    if components.len() > 512 {
        return None;
    }
    // The page-wide indicator includes unrelated services such as ChatGPT login.
    let codex = components.iter().filter(|c| codex_component(c));
    let count = codex.clone().count();
    let severity = codex
        .map(|c| match field(c, "status") {
            "operational" => 0,
            "degraded_performance" | "partial_outage" | "under_maintenance" => 2,
            "major_outage" | "outage" => 3,
            _ => 1,
        })
        .max()?;
    let status = ["operational", "unknown", "degraded", "outage"][severity];
    Some(json!({"status":status,"component_count":count}))
}

fn optional_time(row: &Value, key: &str) -> Option<Option<i64>> {
    if row[key].is_null() {
        Some(None)
    } else {
        epoch(field(row, key)).map(Some)
    }
}

fn openai(row: &Value) -> Option<Value> {
    let id = identifier(field(row, "id"))?;
    let title = field(row, "name");
    let status = field(row, "status");
    let started = epoch(field(row, "created_at"))?;
    let resolved = optional_time(row, "resolved_at")?;
    let updated = optional_time(row, "updated_at")?
        .max(resolved)
        .unwrap_or(started);
    let updates = match &row["incident_updates"] {
        Value::Null => &[][..],
        Value::Array(rows) if rows.len() <= 512 => rows.as_slice(),
        _ => return None,
    };
    if title.is_empty() || status.is_empty() {
        return None;
    }
    let body = updates
        .iter()
        .map(|u| field(u, "body"))
        .find(|s| !s.is_empty())
        .unwrap_or_else(|| field(row, "body"));
    let matched = mentions_codex(title) || relevant(row) || updates.iter().any(relevant);
    Some(
        json!({"id":id,"title":text(title,200),"summary":text(body,500),"matched":matched,
        "started":started,"updated":updated,"resolved":resolved,
        "status":text(status,40).to_ascii_lowercase(),"impact":text(field(row,"impact"),40)}),
    )
}

// Atom puts affected components in an HTML list inside summary and/or content.
// Only list items count as components. "Responses" in ordinary prose is common.
fn html(s: &str) -> (String, bool) {
    let mut parts = s.split('<');
    let mut out: String = decoded(parts.next().unwrap_or_default()).collect();
    let mut start = None;
    let mut matched = false;
    for part in parts {
        let Some((tag, tail)) = part.split_once('>') else {
            out.push('<');
            out.extend(decoded(part));
            continue;
        };
        let name = tag.split_ascii_whitespace().next().unwrap_or_default();
        if name.eq_ignore_ascii_case("li") {
            start = Some(out.len());
        } else if name.eq_ignore_ascii_case("/li")
            && let Some(i) = start.take()
        {
            let label = out[i..].split('(').next().unwrap_or_default().trim();
            matched |= component(label);
        }
        out.push(' ');
        out.extend(decoded(tail));
    }
    (out, matched)
}

fn atom_id(s: &str) -> Option<&str> {
    let tail = s.strip_prefix("https://status.openai.com/")?;
    identifier(tail.trim_start_matches('/').strip_prefix("incidents/")?)
}

fn atom(row: &Value) -> Option<Value> {
    let raw = field(row, "id");
    let link = field(row, "link");
    let id = if raw.is_empty() {
        atom_id(link)?
    } else {
        identifier(raw).or_else(|| atom_id(raw))?
    };
    if !link.is_empty() && atom_id(link)? != id {
        return None;
    }
    let updated = epoch(field(row, "updated"))?;
    let started = optional_time(row, "published")?.unwrap_or(updated);
    let (title, _) = html(field(row, "title"));
    if title.trim().is_empty() {
        return None;
    }
    let (summary, a) = html(field(row, "summary"));
    let (content, b) = html(field(row, "content"));
    let matched =
        a || b || mentions_codex(&title) || mentions_codex(&summary) || mentions_codex(&content);
    let body = if summary.trim().is_empty() {
        &content
    } else {
        &summary
    };
    let lower = body.trim_start().to_ascii_lowercase();
    let state = lower.strip_prefix("status:").unwrap_or(&lower).trim_start();
    let status = match state.split(|c: char| !c.is_ascii_alphabetic()).next()? {
        s @ ("resolved" | "investigating" | "identified" | "monitoring" | "mitigating") => s,
        _ => "unknown",
    };
    Some(
        json!({"id":id,"title":text(&title,200),"summary":text(body,500),"matched":matched,
        "started":started,"updated":updated,"status":status}),
    )
}

fn incident_times(mut item: Value, started: i64, updated: i64, resolved: Option<i64>) -> Value {
    item["kind"] = "incident".into();
    item["verification"] = "official".into();
    item["started_at"] = beijing(started).into();
    item["started_at_epoch"] = started.into();
    item["updated_at"] = beijing(updated).into();
    item["updated_at_epoch"] = updated.into();
    item["resolved_at"] = resolved.map(beijing).into();
    item
}

fn joined(json: &Value, atom: &Value) -> Option<Value> {
    if json["matched"] != true && atom["matched"] != true {
        return None;
    }
    // JSON has the initial timestamp and impact. The Atom feed has a longer
    // history and may already carry a newer state when one endpoint is stale.
    let newer = atom["updated"].as_i64() > json["updated"].as_i64();
    let same_second = atom["updated"] == json["updated"];
    let row = if json.is_null()
        || (atom["status"] != "unknown" && newer)
        || (same_second
            && atom["status"] == "resolved"
            && json["status"] != "resolved"
            && json["resolved"].is_null())
    {
        atom
    } else {
        json
    };
    let id = field(row, "id");
    let started = json["started"]
        .as_i64()
        .or_else(|| atom["started"].as_i64())?;
    let updated = row["updated"].as_i64()?;
    let resolved = row["resolved"]
        .as_i64()
        .or_else(|| matches!(field(row, "status"), "resolved" | "postmortem").then_some(updated));
    let status = if resolved.is_some() {
        "resolved"
    } else {
        field(row, "status")
    };
    let active = matches!(
        status,
        "investigating" | "identified" | "monitoring" | "mitigating" | "in_progress" | "active"
    );
    let reported: Vec<_> = [("openai_incidents", json), ("openai_atom", atom)]
        .into_iter()
        .filter_map(|(name, item)| (!item.is_null()).then_some(name))
        .collect();
    let body = if field(row, "summary").is_empty() {
        field(atom, "summary")
    } else {
        field(row, "summary")
    };
    let item = json!({"id":format!("openai:{id}"),"provider":"codex","product":"codex",
        "title":row["title"],"summary":body,"status":status,"impact":field(json,"impact"),
        "source":"openai_status","source_name":"OpenAI 官方状态","active":active,"reported_by":reported,
        "url":format!("https://status.openai.com/incidents/{id}")});
    Some(incident_times(item, started, updated, resolved))
}

fn google(source: &str, row: &Value) -> Option<Value> {
    let products = row["affected_products"].as_array()?;
    if products.len() > 512 || products.iter().any(|p| field(p, "id").is_empty()) {
        return None;
    }
    let affected = |key| products.iter().any(|p| p["id"] == key);
    let product = match source {
        CLOUD if affected("hZpxrZf6wIdajCN6y30V") => "antigravity_enterprise",
        CLOUD if affected("Z0FZJAMvEB4j3NbCJs6B") => "gemini_api",
        CLOUD if affected("deUeOEPYanfJ9w8cpyBJ") || affected("cxUh24jPxEXgyRlaVhuk") => "general",
        WORKSPACE if affected("npdyhgECDJ6tB66MxXyo") => "gemini_app",
        _ => return Some(Value::Null),
    };
    let (base, name) = if source == CLOUD {
        ("https://status.cloud.google.com", "Google Cloud 状态")
    } else {
        (
            "https://www.google.com/appsstatus/dashboard",
            "Google Workspace Gemini 状态",
        )
    };
    let id = identifier(field(row, "id"))?;
    let started = epoch(field(row, "begin"))?;
    let latest = &row["most_recent_update"];
    let updated = optional_time(row, "modified")?.or_else(|| epoch(field(latest, "when")));
    let end = optional_time(row, "end")?;
    let updated = updated.max(end).unwrap_or(started);
    let resolved = end.or_else(|| (latest["status"] == "AVAILABLE").then_some(updated));
    let title = [
        field(row, "external_desc"),
        field(row, "service_name"),
        name,
    ]
    .into_iter()
    .find(|s| !s.is_empty())?;
    let body = field(latest, "text");
    let impact = [
        field(row, "status_impact"),
        field(row, "severity"),
        field(latest, "status"),
    ]
    .into_iter()
    .find(|s| !s.is_empty())
    .unwrap_or_default();
    let item = json!({"id":format!("{source}:{id}"),"provider":"antigravity","product":product,
        "title":text(title.trim_start_matches(['#','*',' ']),200),
        "summary":text(if body.is_empty() { title } else { body },500),
        "status":if resolved.is_some() { "resolved" } else { "active" },
        "impact":text(impact,40),"source":source,"source_name":name,"active":resolved.is_none(),
        "reported_by":[source],"url":format!("{base}/incidents/{id}")});
    Some(incident_times(item, started, updated, resolved))
}

fn release(row: &Value) -> Option<Value> {
    let product = identifier(field(row, "product"))?;
    let version = field(row, "version");
    if version.is_empty()
        || version.len() > 60
        || !version
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b".-_+".contains(&b))
    {
        return None;
    }
    let published = epoch(field(row, "date"))?;
    let body = [field(row, "description"), field(row, "summary")]
        .into_iter()
        .find(|s| !s.is_empty())?;
    Some(json!({"id":format!("antigravity:{product}:{version}"),
        "title":format!("Antigravity {} {version}",product.to_ascii_uppercase()),
        "summary":text(body,500),"url":"https://antigravity.google/docs/changelog/",
        "kind":"release","importance":"normal","published_at_epoch":published}))
}

fn blog(row: &Value) -> Option<Value> {
    match field(row, "category") {
        "Product" | "Model" => {}
        "" => return None,
        _ => return Some(Value::Null),
    }
    let url = safe_url(field(row, "link"))?;
    if !url.starts_with("https://antigravity.google/blog/") {
        return None;
    }
    let title = text(&html(field(row, "title")).0, 200);
    if title.is_empty() {
        return None;
    }
    let published = epoch(field(row, "pubDate"))?;
    let mut item = json!({"title":title,"summary":text(&html(field(row,"description")).0,500),
        "url":url,"kind":"news","published_at_epoch":published});
    item["importance"] = classify_radar_importance("news", &item).into();
    Some(item)
}

pub(super) fn parse(id: &str, raw: &str) -> Option<Value> {
    let data: Value = match id {
        "openai_atom" | "antigravity_blog" => Value::Array(xml::feed(raw, id == "openai_atom")?),
        _ => serde_json::from_str(raw).ok()?,
    };
    if data["ok"] == false {
        return None;
    }
    let rows = match id {
        "openai_summary" => return summary(&data),
        "openai_incidents" => &data["incidents"],
        "antigravity_releases" if data["schemaVersion"] == 1 => &data["releases"],
        "openai_atom" | "antigravity_blog" | CLOUD | WORKSPACE => &data,
        _ => return None,
    }
    .as_array()?;
    if rows.len() > 256 {
        return None;
    }
    let mut entries: Vec<_> = rows
        .iter()
        .filter_map(|row| match id {
            "openai_incidents" => openai(row),
            "openai_atom" => atom(row),
            CLOUD | WORKSPACE => google(id, row),
            "antigravity_releases" => release(row),
            _ => blog(row),
        })
        .collect();
    if !rows.is_empty() && entries.is_empty() {
        return None;
    }
    entries.retain(|v| !v.is_null());
    let key = if matches!(id, "antigravity_releases" | "antigravity_blog") {
        "news"
    } else {
        "incidents"
    };
    let mut result = json!({});
    result[key] = Value::Array(entries);
    Some(result)
}

fn service(provider: &str, data: &Value, meta: &Value, incidents: &[Value]) -> Value {
    let codex = provider == "codex";
    let (source, scope, label, ids): (_, _, _, &[&str]) = if codex {
        (
            "openai_status",
            "Codex Web/API/CLI/IDE/Desktop",
            "OpenAI Codex 官方状态",
            &["openai_summary", "openai_incidents", "openai_atom"],
        )
    } else {
        (
            "google_status",
            "Antigravity Enterprise / Gemini Code Assist / Vertex / Workspace",
            "Google 官方状态",
            &[CLOUD, WORKSPACE],
        )
    };
    let fresh = |id: &str| meta[id]["status"] == "ok" && meta[id]["stale"] != true;
    let observed = ids
        .iter()
        .filter_map(|id| meta[*id]["last_success_at"].as_i64())
        .max();
    let summary = if codex && fresh("openai_summary") {
        field(&data["openai_summary"], "status")
    } else if !codex && ids.iter().all(|id| fresh(id)) {
        "operational"
    } else {
        "unknown"
    };
    let mut active = 0;
    let mut degraded = summary == "degraded";
    let mut outage = summary == "outage";
    for item in incidents
        .iter()
        .filter(|item| item["provider"] == provider && item["active"] == true)
    {
        active += 1;
        if item["reported_by"]
            .as_array()
            .is_some_and(|sources| sources.iter().any(|id| id.as_str().is_some_and(fresh)))
        {
            degraded = true;
            outage |= matches!(
                field(item, "impact"),
                "major" | "critical" | "SERVICE_OUTAGE" | "high"
            );
        }
    }
    // Retain last-known active incidents, but don't infer current health from
    // a stale source or from only one of the two Google product scopes.
    let (status, detail) = if outage {
        ("outage", "中断")
    } else if degraded {
        ("degraded", "异常")
    } else if active == 0 && summary == "operational" {
        ("operational", "正常")
    } else {
        ("unknown", "未知")
    };
    let qualifier = if codex {
        ""
    } else {
        "（企业版/Gemini 范围）"
    };
    json!({"status":status,"label":format!("{label}{detail}{qualifier}"),"source":source,
        "scope":scope,"active_incidents":active,"observed_at":observed})
}

pub(super) fn services(data: &Value, meta: &Value, incidents: &[Value]) -> Value {
    json!({"codex":service("codex",data,meta,incidents),
        "antigravity":service("antigravity",data,meta,incidents)})
}

pub(super) fn status(data: &Value, meta: &Value) -> (Value, Vec<Value>) {
    let mut openai = BTreeMap::new();
    for (index, source) in ["openai_incidents", "openai_atom"].into_iter().enumerate() {
        if let Some(rows) = data[source]["incidents"].as_array() {
            for row in rows {
                openai.entry(field(row, "id")).or_insert([&Value::Null; 2])[index] = row;
            }
        }
    }
    let mut incidents: Vec<_> = openai
        .into_values()
        .filter_map(|[json, atom]| joined(json, atom))
        .collect();
    for source in [CLOUD, WORKSPACE] {
        if let Some(rows) = data[source]["incidents"].as_array() {
            incidents.extend_from_slice(rows);
        }
    }
    incidents.sort_by(|a, b| {
        b["started_at_epoch"]
            .as_i64()
            .cmp(&a["started_at_epoch"].as_i64())
            .then_with(|| field(a, "id").cmp(field(b, "id")))
    });
    (services(data, meta, &incidents), incidents)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unavailable_status_is_not_operational_and_uses_only_target_components() {
        let mut meta = json!({});
        for id in [
            "openai_summary",
            "openai_incidents",
            "openai_atom",
            CLOUD,
            WORKSPACE,
        ] {
            meta[id] = json!({"status":"disabled","last_success_at":null});
        }
        let (services, incidents) = status(&json!({}), &meta);
        assert!(incidents.is_empty());
        for provider in ["codex", "antigravity"] {
            assert_eq!(services[provider]["status"], "unknown");
            assert!(services[provider]["observed_at"].is_null());
            assert_eq!(services[provider]["active_incidents"], 0);
        }
        let mut data = json!({});
        data["openai_summary"] = parse(
            "openai_summary",
            r#"{"components":[
            {"name":"Login","status":"major_outage"},{"name":"CLI","status":"operational"},
            {"id":"01JP8CD9JR3HR6Y7G4Q75N4DVW","status":"degraded_performance"}
        ]}"#,
        )
        .unwrap();
        assert_eq!(data["openai_summary"]["component_count"], 2);
        meta["openai_summary"] = json!({"status":"ok","last_success_at":43});
        meta[CLOUD] = json!({"status":"ok","last_success_at":43});
        let (services, _) = status(&data, &meta);
        assert_eq!(services["codex"]["status"], "degraded");
        assert_eq!(services["antigravity"]["status"], "unknown");
        meta[WORKSPACE] = json!({"status":"ok","last_success_at":43});
        let (services, _) = status(&data, &meta);
        assert_eq!(services["antigravity"]["status"], "operational");
    }

    #[test]
    fn codex_word_and_component_matching_exclude_unrelated_prose() {
        let mut row = json!({"id":"issue-1","name":"CodexAPI and my_codex",
            "created_at":"2026-05-03T03:01:00Z","status":"monitoring",
            "incident_updates":[{"body":"Responses are slow"},{}]});
        assert_eq!(openai(&row).unwrap()["matched"], false);
        row["incident_updates"][1] = json!({"body":"Affects CODEX."});
        assert_eq!(openai(&row).unwrap()["matched"], true);
        row["incident_updates"][1] =
            json!({"affected_components":[{"code":"01JP8CD9JR3HR6Y7G4Q75N4DVW"}]});
        assert_eq!(openai(&row).unwrap()["matched"], true);
        assert!(!html("Responses are slow <li>File uploads (Operational)</li>").1);
        assert!(html("<li>Responses (Operational)</li>").1);
        assert!(atom_id("https://status.openai.com//incidents/../issue-1").is_none());
        assert!(atom_id("https://example.org/incidents/issue-1").is_none());
    }

    #[test]
    fn latest_resolution_and_cached_active_are_distinct() {
        let row = openai(
            &json!({"id":"case","name":"Codex error","status":"investigating",
            "created_at":"2026-05-03T03:01:00Z","updated_at":"2026-05-03T03:02:00Z"}),
        )
        .unwrap();
        let mut data = json!({"openai_incidents":{"incidents":[row]}});
        let meta = json!({"openai_incidents":{"status":"error","stale":true,"last_success_at":42}});
        let (services, incidents) = status(&data, &meta);
        assert_eq!(services["codex"]["status"], "unknown");
        assert_eq!(services["codex"]["observed_at"], 42);
        assert_eq!(incidents[0]["active"], true);
        let atom = atom(&json!({"id":"case","title":"Service recovered",
            "updated":"2026-05-03T03:04:00Z","content":"<b>Status: Resolved</b>"}))
        .unwrap();
        data["openai_atom"] = json!({"incidents":[atom]});
        let (_, incidents) = status(&data, &meta);
        assert_eq!(incidents.len(), 1);
        assert_eq!(incidents[0]["started_at"], "2026-05-03 11:01");
        assert_eq!(incidents[0]["resolved_at"], "2026-05-03 11:04");
        assert_eq!(incidents[0]["active"], false);
    }

    #[test]
    fn google_scopes_do_not_cross_and_malformed_end_is_not_active() {
        let mut row = json!({"id":"g1","begin":"2026-05-03T03:01:00Z","service_name":"Gemini",
            "affected_products":[{"id":"npdyhgECDJ6tB66MxXyo"}]});
        assert!(google(CLOUD, &row).unwrap().is_null());
        assert_eq!(google(WORKSPACE, &row).unwrap()["product"], "gemini_app");
        row["end"] = json!("not a date");
        assert!(google(WORKSPACE, &row).is_none());
        row["end"] = Value::Null;
        row["affected_products"][0]["id"] = json!("Z0FZJAMvEB4j3NbCJs6B");
        assert!(google(WORKSPACE, &row).unwrap().is_null());
        assert_eq!(google(CLOUD, &row).unwrap()["product"], "gemini_api");
        row["most_recent_update"] = json!({"status":"AVAILABLE"});
        assert_eq!(google(CLOUD, &row).unwrap()["active"], false);
        row["affected_products"][0]["id"] = json!("npdyhgECDJ6tB66MxXyo-other");
        assert!(google(WORKSPACE, &row).unwrap().is_null());
    }
}
