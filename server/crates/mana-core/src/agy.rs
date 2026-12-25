//! Public Antigravity CLI statusLine whitelist and quota calibration.
use crate::codex::{duration_label, number, round2, timestamp};
use crate::rules::QuotaRules;
use chrono::{DateTime, NaiveDate, NaiveDateTime};
use serde_json::{Value, json};

fn valid_name(s: &str, tier: bool) -> bool {
    (1..=80).contains(&s.len())
        && s.bytes().all(|b| {
            b.is_ascii_alphanumeric() || b" _.-".contains(&b) || (!tier && b":/()".contains(&b))
        })
}

/// Drop all non-quota fields before formatting or forwarding anything.
pub fn sanitize_payload(payload: &Value) -> Value {
    if !payload["product"]
        .as_str()
        .is_some_and(|s| s.to_lowercase().starts_with("antigravity"))
    {
        return Value::Null;
    }
    let mut result = json!({"product":"antigravity","quota":{}});
    if payload["plan_tier"]
        .as_str()
        .is_some_and(|s| valid_name(s, true))
    {
        result["plan_tier"] = payload["plan_tier"].clone();
    }
    if payload["ai_credits_remaining"].is_number() {
        result["ai_credits_remaining"] = payload["ai_credits_remaining"].clone();
    }
    if payload["use_g1_credits"].is_boolean() {
        result["use_g1_credits"] = payload["use_g1_credits"].clone();
    }
    for (name, bucket) in payload["quota"].as_object().into_iter().flatten() {
        if !valid_name(name, false) || !bucket.is_object() {
            continue;
        }
        let mut clean = json!({});
        for field in [
            "remaining_fraction",
            "remaining_amount",
            "reset_in_seconds",
            "total_amount",
            "limit_amount",
        ] {
            if bucket[field].is_number() {
                clean[field] = bucket[field].clone();
            }
        }
        let reset = &bucket["reset_time"];
        if reset.is_number()
            || reset.as_str().is_some_and(|s| {
                (1..=40).contains(&s.len())
                    && s.bytes()
                        .all(|b| b.is_ascii_digit() || b"TZtz:+.-".contains(&b))
            })
        {
            clean["reset_time"] = reset.clone();
        }
        if bucket["disabled"].is_boolean() {
            clean["disabled"] = bucket["disabled"].clone();
        }
        for field in ["label", "display_name", "group"] {
            if bucket[field].as_str().is_some_and(|s| valid_name(s, false)) {
                clean[field] = bucket[field].clone();
            }
        }
        result["quota"][name] = clean;
    }
    result
}

// Python's {:g} defaults to six significant digits, including at exponent transitions.
fn amount_text(value: f64) -> String {
    let sci = format!("{value:.5e}");
    let (mantissa, exp) = sci.split_once('e').unwrap();
    let exp = exp.parse::<i32>().unwrap();
    if !(-4..6).contains(&exp) {
        let m = mantissa.trim_end_matches('0').trim_end_matches('.');
        format!("{m}e{exp:+03}")
    } else {
        let fixed = format!("{value:.precision$}", precision = (5 - exp) as usize);
        if fixed.contains('.') {
            fixed.trim_end_matches('0').trim_end_matches('.').to_owned()
        } else {
            fixed
        }
    }
}

pub fn summarize(payload: &Value) -> String {
    let pieces: Vec<_> = payload["quota"]
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(_, bucket)| bucket["disabled"] != true)
        .filter_map(|(name, bucket)| {
            if let Some(frac) = bucket["remaining_fraction"].as_f64() {
                Some(format!("{name} {:.0}%", frac * 100.0))
            } else {
                bucket["remaining_amount"]
                    .as_f64()
                    .map(|n| format!("{name} {}", amount_text(n)))
            }
        })
        .take(3)
        .collect();
    if pieces.is_empty() {
        "Mana: quota unavailable".into()
    } else {
        format!("Mana: {}", pieces.join(" | "))
    }
}

fn contains_uuid(s: &str) -> bool {
    s.as_bytes().windows(36).any(|w| {
        w.iter().enumerate().all(|(i, b)| {
            if matches!(i, 8 | 13 | 18 | 23) {
                *b == b'-'
            } else {
                b.is_ascii_hexdigit()
            }
        })
    })
}

fn safe_text(input: &Value, fallback: &str) -> String {
    let Some(s) = input.as_str() else {
        return fallback.into();
    };
    let lower = s.to_lowercase();
    let sensitive = lower
        .split(|c: char| !(c.is_alphanumeric() || c == '_'))
        .any(|word| {
            ["bearer", "token", "secret", "password", "oauth"]
                .iter()
                .any(|suffix| word.ends_with(suffix))
        });
    if s.contains('@')
        || sensitive
        || contains_uuid(s)
        || s.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
            .any(|w| w.len() >= 24)
    {
        return fallback.into();
    }
    let text: String = s.chars().filter(|c| !c.is_ascii_control()).collect();
    if text.trim().is_empty() {
        fallback.into()
    } else {
        text.trim().chars().take(80).collect()
    }
}

fn iso_timestamp(s: &str) -> Option<i64> {
    if let Ok(date) = DateTime::parse_from_rfc3339(s) {
        return Some(date.timestamp());
    }
    for fmt in [
        "%Y-%m-%dT%H:%M:%S%.f",
        "%Y-%m-%d %H:%M:%S%.f",
        "%Y-%m-%dT%H:%M",
        "%Y-%m-%d %H:%M",
    ] {
        if let Ok(date) = NaiveDateTime::parse_from_str(s, fmt) {
            return Some(date.and_utc().timestamp());
        }
        if let Ok(date) = DateTime::parse_from_str(s, &format!("{fmt}%#z")) {
            return Some(date.timestamp());
        }
    }
    Some(
        NaiveDate::parse_from_str(s, "%Y-%m-%d")
            .ok()?
            .and_hms_opt(0, 0, 0)?
            .and_utc()
            .timestamp(),
    )
}

fn reset_time(bucket: &Value, now: i64) -> Option<i64> {
    let value = bucket.get("resets_at").unwrap_or(&bucket["reset_time"]);
    timestamp(value)
        .filter(|t| *t > 946684800)
        .or_else(|| iso_timestamp(value.as_str()?).filter(|t| *t > 946684800))
        .or_else(|| {
            number(&bucket["reset_in_seconds"])
                .filter(|n| *n > 0.0)
                .map(|n| (now as f64 + n) as i64)
        })
}

fn duration(low: &str, bucket: &Value) -> Option<i64> {
    if let Some(n) = number(&bucket["duration_minutes"]).filter(|n| *n > 0.0) {
        return Some(n as i64);
    }
    for part in low.split(['-', '_']) {
        let Some((unit, digits)) = part.as_bytes().split_last() else {
            continue;
        };
        let multiplier = match unit {
            b'h' => 60,
            b'd' => 1440,
            b'm' => 1,
            _ => continue,
        };
        if digits.iter().all(u8::is_ascii_digit)
            && let Ok(n) = part[..digits.len()].parse::<i64>()
        {
            return n.checked_mul(multiplier);
        }
    }
    low.contains("week").then_some(10080)
}

fn slug(name: &str) -> String {
    let mut id = String::new();
    let mut separator = false;
    for c in name.trim().chars() {
        if c.is_ascii_alphanumeric() || "_.-".contains(c) {
            if separator {
                id.push('-');
                separator = false;
            }
            id.push(c);
        } else {
            separator = true;
        }
    }
    let id = id.trim_matches('-');
    if id.is_empty() {
        "bucket".into()
    } else {
        id.into()
    }
}

fn labels(low: &str, name: &str, bucket: &Value, window: &str) -> (String, String) {
    let default_group = if low.starts_with("3p") || low.contains("partner") {
        "第三方模型"
    } else if low.contains("claude") {
        "Claude"
    } else if low.contains("gpt") {
        "GPT"
    } else {
        "Gemini"
    };
    let group = safe_text(&bucket["group"], default_group);
    let default_label = match low {
        "gemini-5h" => "Gemini · 5 小时额度".into(),
        "gemini-weekly" => "Gemini · 每周额度".into(),
        "3p-5h" => "第三方模型 · 5 小时额度".into(),
        "3p-weekly" => "第三方模型 · 每周额度".into(),
        _ if window != "额度" => format!("{group} · {window}"),
        _ => {
            let pretty = name.replace(['_', '-'], " ");
            if pretty.trim().is_empty() {
                group.clone()
            } else {
                pretty.trim().into()
            }
        }
    };
    let label = if bucket["label"].as_str().is_some_and(|s| !s.is_empty()) {
        &bucket["label"]
    } else {
        &bucket["display_name"]
    };
    (group, safe_text(label, &default_label))
}

pub fn normalize_payload(payload: &Value, now: i64) -> Result<(Value, Value), String> {
    if !payload.is_object() {
        return Err("Expected an object".into());
    }
    let manual = payload["source"] == "manual";
    let entries: Vec<_> = if manual {
        payload["buckets"]
            .as_array()
            .ok_or("Manual calibration requires buckets")?
            .iter()
            .filter(|b| b.is_object())
            .map(|b| (b["bucket_id"].as_str().unwrap_or_default(), b))
            .collect()
    } else {
        if payload["product"] != "antigravity" {
            return Err("Expected Antigravity statusLine or manual calibration".into());
        }
        payload["quota"]
            .as_object()
            .ok_or("StatusLine quota must be an object")?
            .iter()
            .map(|(name, b)| (name.as_str(), b))
            .collect()
    };
    let mut credits_amount =
        number(&payload["ai_credits_remaining"]).or_else(|| number(&payload["remaining_amount"]));
    let mut quotas = Vec::new();
    for (name, bucket) in entries {
        if !valid_name(name, false) || contains_uuid(name) || !bucket.is_object() {
            return Err("Invalid quota bucket".into());
        }
        if bucket["disabled"] == true {
            continue;
        }
        let low = name.to_ascii_lowercase();
        let percent = number(&bucket["remaining_percent"])
            .or_else(|| number(&bucket["remaining_fraction"]).map(|n| n * 100.0));
        let amount = number(&bucket["remaining_amount"]);
        if low.contains("credit") && amount.is_some() {
            credits_amount = amount;
            if percent.is_none() {
                continue;
            }
        }
        let Some(percent) = percent.or_else(|| {
            let limit = number(
                bucket
                    .get("total_amount")
                    .unwrap_or(&bucket["limit_amount"]),
            )?;
            if limit <= 0.0 {
                return None;
            }
            Some(amount? / limit * 100.0)
        }) else {
            continue;
        };
        if !(0.0..=100.0).contains(&percent) {
            return Err("Quota percentage out of range".into());
        }
        let minutes = duration(&low, bucket);
        let window = duration_label(minutes);
        let (group, label) = labels(&low, name, bucket, &window);
        let reset = reset_time(bucket, now);
        quotas.push(json!({
            "id":format!("antigravity:{}",slug(name)), "provider":"antigravity",
            "group":group,"label":label,"window_label":window,"duration_minutes":minutes,
            "remaining_percent":round2(percent),"resets_at":reset,
            "reset_status":if reset.is_some() {"scheduled"} else {"unknown"},
            "source":if manual {"manual"} else {"antigravity_statusline"},
            "observed_at":now,"stale":false,"muted":false,"pinned":true
        }));
    }
    Ok((
        Value::Array(quotas),
        json!({
            "status":if credits_amount.is_some() {"ok"} else {"unknown"},
            "remaining_amount":credits_amount,"plan_tier":safe_text(&payload["plan_tier"],"unknown"),
            "use_g1_credits":payload["use_g1_credits"].as_bool().unwrap_or(false),"observed_at":now
        }),
    ))
}

pub fn default_state() -> Value {
    json!({"quotas":[],"credits":{"status":"unknown","remaining_amount":null,"plan_tier":"unknown",
        "use_g1_credits":false,"observed_at":null},"rule_state":{}})
}

fn merge_display(previous: &Value, item: &mut Value, rule: &Value) {
    if rule["recovery"].is_object() || rule["rollback_pending"].is_object() {
        let observed = item["observed_at"].take();
        *item = previous.clone();
        item["observed_at"] = observed;
        item["stale"] = Value::Bool(false);
        return;
    }
    // Only suppress small upward fluctuations when both readings share a cycle.
    let same_cycle = match (
        timestamp(&previous["resets_at"]),
        timestamp(&item["resets_at"]),
    ) {
        (None, None) => true,
        (Some(a), Some(b)) => a.abs_diff(b) <= 120,
        _ => false,
    };
    if same_cycle
        && let (Some(old), Some(new)) = (
            number(&previous["remaining_percent"]),
            number(&item["remaining_percent"]),
        )
        && 0.0 < new - old
        && new - old < 2.0
    {
        item["remaining_percent"] = json!(old);
    }
}

/// Returns incoming bucket count, whether the state changed (including credits-only), and events.
pub fn ingest(
    state: &mut Value,
    payload: &Value,
    rules: &Value,
    now: f64,
) -> Result<(usize, bool, Vec<Value>), String> {
    let (incoming, mut credits) = normalize_payload(payload, now as i64)?;
    let count = incoming.as_array().unwrap().len();
    if count == 0 && credits["remaining_amount"].is_null() {
        return Ok((0, false, vec![]));
    }
    let mut engine = QuotaRules::default();
    if state["rule_state"].is_object() {
        engine.state = state["rule_state"].take();
    }
    let events = engine.evaluate(&incoming, rules, now);
    let mut records = serde_json::Map::new();
    if let Value::Array(existing) = state["quotas"].take() {
        for item in existing {
            if let Some(key) = item["id"].as_str() {
                records.insert(key.to_owned(), item);
            }
        }
    }
    if let Value::Array(quotas) = incoming {
        for mut item in quotas {
            let id = item["id"].as_str().unwrap().to_owned();
            if payload["source"] != "manual"
                && let Some(previous) = records.get(&id)
            {
                merge_display(previous, &mut item, &engine.state[&id]);
            }
            records.insert(id, item);
        }
    }
    if credits["remaining_amount"].is_null() && !state["credits"]["remaining_amount"].is_null() {
        credits["remaining_amount"] = state["credits"]["remaining_amount"].take();
        credits["status"] = state["credits"]["status"].take();
    }
    state["quotas"] = Value::Array(records.into_iter().map(|(_, v)| v).collect());
    state["credits"] = credits;
    state["rule_state"] = engine.state;
    Ok((count, true, events))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixtures() -> Value {
        serde_json::from_str(include_str!("../../../fixtures/agy.json")).unwrap()
    }

    #[test]
    fn bridge_parity() {
        for case in fixtures()["payloads"].as_array().unwrap() {
            let clean = sanitize_payload(&case["input"]);
            assert_eq!(clean, case["clean"]);
            assert_eq!(summarize(&clean), case["summary"]);
        }
    }

    #[test]
    fn normalization_parity() {
        for case in fixtures()["payloads"].as_array().unwrap() {
            match normalize_payload(&case["input"], 1795590000) {
                Ok(pair) => assert_eq!(json!(pair), case["normalized"]),
                Err(err) => assert_eq!(err, case["error"]),
            }
        }
    }

    #[test]
    fn ingest_reload_recovery_and_rollback() {
        for sequence in fixtures()["sequences"].as_array().unwrap() {
            let mut state = default_state();
            for step in sequence.as_array().unwrap() {
                let (_, _, events) = ingest(
                    &mut state,
                    &step["input"],
                    &json!({}),
                    step["now"].as_f64().unwrap(),
                )
                .unwrap();
                assert_eq!(json!(events), step["events"]);
                state = serde_json::from_slice(&serde_json::to_vec(&state).unwrap()).unwrap();
                assert_eq!(state, step["state"]);
            }
        }
    }
}
