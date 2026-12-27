//! Public Antigravity CLI statusLine whitelist and quota calibration.
use crate::codex::{duration_label, number, round2, timestamp};
use crate::rules::QuotaRules;
use chrono::{DateTime, NaiveDate, NaiveDateTime};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{collections::HashSet, fmt::Write};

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

// Keep the bridge and daemon on the same scale, including values that
// overflow only after conversion from a fraction or an amount/limit pair.
fn reading(bucket: &Value) -> Result<(Option<f64>, Option<f64>), &'static str> {
    let parse = |v: &Value| {
        if v.is_number() || v.is_string() {
            number(v).map(Some).ok_or("Quota percentage out of range")
        } else {
            Ok(None)
        }
    };
    let amount = parse(&bucket["remaining_amount"])?;
    let percent = if let Some(n) = parse(&bucket["remaining_percent"])? {
        Some(n)
    } else if let Some(n) = parse(&bucket["remaining_fraction"])? {
        Some(n * 100.0)
    } else if let Some(n) = amount
        && let Some(limit) = parse(
            bucket
                .get("total_amount")
                .unwrap_or(&bucket["limit_amount"]),
        )?
    {
        if limit <= 0.0 {
            return Err("Quota percentage out of range");
        }
        Some(n / limit * 100.)
    } else {
        None
    };
    if amount.is_some_and(|n| n < 0.)
        || percent.is_some_and(|n| !n.is_finite() || !(0.0..=100.0).contains(&n))
    {
        return Err("Quota percentage out of range");
    }
    Ok((percent, amount))
}

pub fn summarize(payload: &Value) -> String {
    let pieces: Vec<_> = payload["quota"]
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(_, bucket)| bucket["disabled"] != true)
        .filter_map(|(name, bucket)| {
            let (percent, amount) = reading(bucket).ok()?;
            if bucket["remaining_fraction"].is_null() && bucket["remaining_percent"].is_null() {
                amount.map(|n| format!("{name} {}", amount_text(n)))
            } else {
                percent.map(|n| format!("{name} {n:.0}%"))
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
    for b in name.bytes() {
        if b.is_ascii_alphanumeric() || b"_.-".contains(&b) {
            id.push(char::from(b));
        } else {
            // Escape ':' too, so a literal escape cannot alias a separator.
            write!(id, ":{b:02x}").unwrap();
        }
    }
    if "antigravity:".len() + id.len() > 128 {
        // '::' is outside the encoding above. Keep long IDs excludable.
        format!("hash::{:x}", Sha256::digest(name))
    } else {
        id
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

struct Normalized {
    quotas: Value,
    credits: Value,
    disabled: HashSet<String>,
}

pub fn normalize_payload(payload: &Value, now: i64) -> Result<(Value, Value), String> {
    let normalized = normalize(payload, now)?;
    Ok((normalized.quotas, normalized.credits))
}

fn normalize(payload: &Value, now: i64) -> Result<Normalized, String> {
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
    let mut credits_amount = number(&payload["ai_credits_remaining"])
        .or_else(|| number(&payload["remaining_amount"]))
        .filter(|n| *n >= 0.);
    let mut quotas = Vec::new();
    let mut disabled = HashSet::new();
    let mut invalid = None;
    let mut has_credit_bucket = false;
    for (name, bucket) in entries {
        if !valid_name(name, false) || contains_uuid(name) || !bucket.is_object() {
            invalid = Some("Invalid quota bucket");
            continue;
        }
        let id = format!("antigravity:{}", slug(name));
        if bucket["disabled"] == true {
            disabled.insert(id);
            continue;
        }
        let low = name.to_ascii_lowercase();
        let (percent, amount) = match reading(bucket) {
            Ok(reading) => reading,
            Err(e) => {
                invalid = Some(e);
                continue;
            }
        };
        if low.contains("credit") && amount.is_some() {
            has_credit_bucket = true;
            credits_amount = amount;
            if bucket["remaining_fraction"].is_null() && bucket["remaining_percent"].is_null() {
                continue;
            }
        }
        let Some(percent) = percent else {
            continue;
        };
        let minutes = duration(&low, bucket);
        let window = duration_label(minutes);
        let (group, label) = labels(&low, name, bucket, &window);
        let reset = reset_time(bucket, now);
        quotas.push(json!({
            "id":id, "provider":"antigravity",
            "group":group,"label":label,"window_label":window,"duration_minutes":minutes,
            "remaining_percent":round2(percent),"resets_at":reset,
            "reset_status":if reset.is_some() {"scheduled"} else {"unknown"},
            "source":if manual {"manual"} else {"antigravity_statusline"},
            "observed_at":now,"stale":false,"muted":false,"pinned":true
        }));
    }
    if let Some(error) = invalid
        && quotas.is_empty()
        && disabled.is_empty()
        && !has_credit_bucket
    {
        return Err(error.into());
    }
    quotas.retain(|item| !disabled.contains(item["id"].as_str().unwrap()));
    Ok(Normalized {
        quotas: Value::Array(quotas),
        disabled,
        credits: json!({
            "status":if credits_amount.is_some() {"ok"} else {"unknown"},
            "remaining_amount":credits_amount,"plan_tier":safe_text(&payload["plan_tier"],"unknown"),
            "use_g1_credits":payload["use_g1_credits"].as_bool().unwrap_or(false),
            "observed_at":credits_amount.map(|_| now)
        }),
    })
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
    let Normalized {
        quotas: incoming,
        credits,
        disabled,
    } = normalize(payload, now as i64)?;
    let count = incoming.as_array().unwrap().len();
    let mut merged = state["credits"].clone();
    if credits["remaining_amount"].is_number() {
        for key in ["remaining_amount", "status", "observed_at"] {
            merged[key] = credits[key].clone();
        }
    }
    if payload["plan_tier"].is_string() {
        merged["plan_tier"] = credits["plan_tier"].clone();
    }
    if payload["use_g1_credits"].is_boolean() {
        merged["use_g1_credits"] = credits["use_g1_credits"].clone();
    }
    if count == 0 && disabled.is_empty() && merged == state["credits"] {
        return Ok((0, false, vec![]));
    }
    let mut engine = QuotaRules::default();
    if state["rule_state"].is_object() {
        engine.state = state["rule_state"].take();
    }
    for id in &disabled {
        engine.state.as_object_mut().unwrap().remove(id);
    }
    let events = engine.evaluate(&incoming, rules, now);
    let mut records = serde_json::Map::new();
    if let Value::Array(existing) = state["quotas"].take() {
        for item in existing {
            if let Some(key) = item["id"].as_str()
                && !disabled.contains(key)
            {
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
    state["quotas"] = Value::Array(records.into_iter().map(|(_, v)| v).collect());
    state["credits"] = merged;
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
    fn separator_variants_have_distinct_stable_ids_and_baselines() {
        let mut state = default_state();
        let payload = json!({"product":"antigravity","quota":{
            "a/b":{"remaining_fraction":0.7},"a b":{"remaining_fraction":0.5},
            "a-b":{"remaining_fraction":0.1},"gemini-2.5":{"remaining_fraction":0.8}
        }});
        ingest(&mut state, &payload, &json!({}), 1.).unwrap();
        assert_eq!(state["quotas"].as_array().unwrap().len(), 4);
        assert_eq!(state["rule_state"].as_object().unwrap().len(), 4);
        assert_eq!(state["rule_state"]["antigravity:a-b"]["baseline"], 10.);
        assert_eq!(
            state["rule_state"]["antigravity:gemini-2.5"]["baseline"],
            80.
        );
        let partial = json!({"product":"antigravity","quota":{"a/b":{"remaining_fraction":0.6}}});
        let (_, _, events) = ingest(&mut state, &partial, &json!({}), 2.).unwrap();
        assert_eq!(events[0]["message"], "a/b：70% → 60%");
        assert_eq!(state["rule_state"]["antigravity:a-b"]["baseline"], 10.);
    }

    #[test]
    fn partial_and_manual_updates_preserve_credit_fields_and_observation() {
        let mut state = default_state();
        let original = json!({"product":"antigravity","plan_tier":"Pro","use_g1_credits":true,
            "ai_credits_remaining":42,"quota":{}});
        ingest(&mut state, &original, &json!({}), 1.).unwrap();
        let saved = state["credits"].clone();
        let manual =
            json!({"source":"manual","buckets":[{"bucket_id":"x","remaining_percent":50}]});
        ingest(&mut state, &manual, &json!({}), 2.).unwrap();
        assert_eq!(state["credits"], saved);
        let patch = json!({"product":"antigravity","quota":{},"use_g1_credits":false});
        assert!(ingest(&mut state, &patch, &json!({}), 3.).unwrap().1);
        assert_eq!(state["credits"]["use_g1_credits"], false);
        assert_eq!(state["credits"]["plan_tier"], "Pro");
        assert_eq!(state["credits"]["observed_at"], 1);
        let plan = json!({"product":"antigravity","quota":{},"plan_tier":"Ultra"});
        assert!(ingest(&mut state, &plan, &json!({}), 4.).unwrap().1);
        assert_eq!(state["credits"]["observed_at"], 1);
        let balance = json!({"product":"antigravity","quota":{"credits":{"remaining_amount":0}}});
        ingest(&mut state, &balance, &json!({}), 5.).unwrap();
        assert_eq!(
            state["credits"],
            json!({"status":"ok","plan_tier":"Ultra",
            "remaining_amount":0.0,"use_g1_credits":false,"observed_at":5})
        );
    }

    #[test]
    fn disabled_only_update_removes_quota_and_rule_across_reload() {
        let mut state = default_state();
        let initial = json!({"product":"antigravity","quota":{
            "foo":{"remaining_fraction":0.9}, "bar":{"remaining_fraction":0.7}}});
        ingest(&mut state, &initial, &json!({}), 1.).unwrap();
        assert!(state["credits"]["observed_at"].is_null());
        let disabled = json!({"product":"antigravity","quota":{"foo":{"disabled":true}}});
        assert_eq!(
            ingest(&mut state, &disabled, &json!({}), 2.).unwrap(),
            (0, true, vec![])
        );
        state = serde_json::from_str(&state.to_string()).unwrap();
        assert_eq!(state["quotas"].as_array().unwrap().len(), 1);
        assert_eq!(state["quotas"][0]["id"], "antigravity:bar");
        assert!(state["rule_state"].get("antigravity:foo").is_none());
        assert!(state["rule_state"]["antigravity:bar"].is_object());
        let back =
            json!({"source":"manual","buckets":[{"bucket_id":"foo","remaining_percent":10}]});
        assert!(
            ingest(&mut state, &back, &json!({}), 3.)
                .unwrap()
                .2
                .is_empty()
        );
    }

    #[test]
    fn invalid_percentages_are_isolated_in_status_and_normalization() {
        let mut payload = json!({"product":"antigravity","quota":{
            "huge":{"remaining_fraction":1e308}, "negative":{"remaining_fraction":-0.01},
            "over":{"remaining_fraction":1.01}, "bad":{"remaining_percent":"NaN"},
            "ratio":{"remaining_amount":9,"total_amount":8},
            "ok":{"remaining_fraction":0.4}
        }});
        assert_eq!(summarize(&payload), "Mana: ok 40%");
        let (quotas, _) = normalize_payload(&payload, 1).unwrap();
        assert_eq!(quotas.as_array().unwrap().len(), 1);
        assert_eq!(quotas[0]["remaining_percent"], 40.);
        payload["quota"].as_object_mut().unwrap().remove("ok");
        assert!(normalize_payload(&payload, 1).is_err());
        assert_eq!(summarize(&payload), "Mana: quota unavailable");
        payload["quota"]["credits"] = json!({"remaining_amount":42});
        let (quotas, credits) = normalize_payload(&payload, 2).unwrap();
        assert_eq!(quotas, json!([]));
        assert_eq!(credits["remaining_amount"], 42.);
        let mixed = json!({"product":"antigravity","quota":{"broken":1,"valid":{"remaining_fraction":0.6}}});
        assert_eq!(
            normalize_payload(&mixed, 3).unwrap().0[0]["remaining_percent"],
            60.
        );
        let manual = json!({"source":"manual","buckets":[
            {"bucket_id":"broken","remaining_percent":"inf"},
            {"bucket_id":"ok","remaining_percent":0}]});
        assert_eq!(
            normalize_payload(&manual, 1).unwrap().0[0]["remaining_percent"],
            0.
        );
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
                Ok(pair) => {
                    let mut expected = case["normalized"].clone();
                    if expected[1]["remaining_amount"].is_null() {
                        expected[1]["observed_at"] = Value::Null;
                    }
                    for item in expected[0].as_array_mut().unwrap() {
                        if item["id"] == "antigravity:GPT-demo-x" {
                            item["id"] = "antigravity:GPT:20:28demo:29:2fx".into();
                        }
                    }
                    assert_eq!(json!(pair), expected);
                }
                Err(err) => assert_eq!(err, case["error"]),
            }
        }
    }

    #[test]
    fn ingest_reload_recovery_and_rollback() {
        // Keep the short-window thresholds of the original Python traces.
        let rules =
            json!({"short_window_drop_step_percent":3,"short_window_low_drop_step_percent":1});
        for sequence in fixtures()["sequences"].as_array().unwrap() {
            let mut state = default_state();
            let mut previous = default_state();
            for step in sequence.as_array().unwrap() {
                let (_, _, events) = ingest(
                    &mut state,
                    &step["input"],
                    &rules,
                    step["now"].as_f64().unwrap(),
                )
                .unwrap();
                assert_eq!(json!(events), step["events"]);
                state = serde_json::from_slice(&serde_json::to_vec(&state).unwrap()).unwrap();
                let mut expected = step["state"].clone();
                crate::rules::tests::add_reset_observations(
                    &mut expected["rule_state"],
                    &previous["rule_state"],
                );
                // Only these two inputs in the traces supply a new balance.
                if step["input"]["ai_credits_remaining"].is_null()
                    && step["input"]["quota"]["credits"]["remaining_amount"].is_null()
                {
                    expected["credits"]["observed_at"] = previous["credits"]["observed_at"].clone();
                }
                if step["input"]["plan_tier"].is_null() {
                    expected["credits"]["plan_tier"] = previous["credits"]["plan_tier"].clone();
                }
                assert_eq!(state, expected);
                previous = expected;
            }
        }
    }
}
