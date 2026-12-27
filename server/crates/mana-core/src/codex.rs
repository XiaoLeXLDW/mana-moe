//! Allowlist Codex quota and credit metadata before crossing the API boundary.
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::HashMap;

pub fn number(value: &Value) -> Option<f64> {
    let x = match value {
        Value::String(s) => {
            let s = s.trim();
            if s.contains('_') {
                for (i, b) in s.bytes().enumerate() {
                    if b == b'_'
                        && (i == 0
                            || !s.as_bytes()[i - 1].is_ascii_digit()
                            || !s.as_bytes().get(i + 1).is_some_and(u8::is_ascii_digit))
                    {
                        return None;
                    }
                }
                s.replace('_', "").parse().ok()?
            } else {
                s.parse().ok()?
            }
        }
        _ => value.as_f64()?,
    };
    x.is_finite().then_some(x)
}

pub fn timestamp(value: &Value) -> Option<i64> {
    number(value).filter(|x| *x > 0.0).map(|x| x as i64)
}

// Round the original binary value to decimal places, avoiding a second rounding at x*100.
pub fn round2(x: f64) -> f64 {
    format!("{x:.2}").parse().unwrap_or(x)
}

fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::String(s) => !s.is_empty(),
        Value::Number(n) => n.as_f64() != Some(0.0),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}

fn identifier(value: &str) -> Option<&str> {
    if !(1..=80).contains(&value.len())
        || !value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b))
        || value.split(['.', '-']).any(|word| word.len() >= 24)
    {
        return None;
    }
    let uuid = value.len() == 36
        && value.bytes().enumerate().all(|(i, b)| {
            if matches!(i, 8 | 13 | 18 | 23) {
                b == b'-'
            } else {
                b.is_ascii_hexdigit()
            }
        });
    (!uuid).then_some(value)
}

pub fn duration_label(minutes: Option<i64>) -> String {
    match minutes.unwrap_or(0) {
        0 => "额度".into(),
        300 => "5 小时额度".into(),
        10080 => "每周额度".into(),
        n if n % 1440 == 0 => format!("{} 天额度", n / 1440),
        n if n % 60 == 0 => format!("{} 小时额度", n / 60),
        n => format!("{n} 分钟额度"),
    }
}

fn field<'a>(v: &'a Value, first: &str, second: &str) -> &'a Value {
    v.get(first).filter(|v| !v.is_null()).unwrap_or(&v[second])
}

fn groups(result: &Value) -> impl Iterator<Item = (&String, &Value)> {
    let by_id = &result["rateLimitsByLimitId"];
    let by_id = if truthy(by_id) {
        by_id
    } else {
        &result["rate_limits_by_limit_id"]
    };
    by_id.as_object().into_iter().flatten()
}

fn scalar_text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Bool(true) => "True".into(),
        Value::Bool(false) => "False".into(),
        Value::Null => "None".into(),
        _ => v.to_string(),
    }
}

pub fn normalize_rate_limits(payload: &Value, now: i64) -> Value {
    let result = payload.get("result").unwrap_or(payload);
    let mut limits: Vec<_> = groups(result).map(|(id, x)| (id.as_str(), x)).collect();
    if limits.is_empty() {
        let one = result
            .get("rateLimits")
            .filter(|v| v.is_object())
            .or_else(|| result.get("rate_limits"))
            .unwrap_or(result);
        limits.push(("codex", one));
    }
    let mut quotas: Vec<Value> = Vec::new();
    let mut first = HashMap::<String, (usize, &str)>::new();
    for (raw_id, group) in limits {
        let explicit = group.get("limitId").filter(|v| truthy(v)).map(scalar_text);
        let id = explicit
            .as_deref()
            .and_then(identifier)
            .or_else(|| identifier(raw_id))
            .unwrap_or("codex");
        for key in ["primary", "secondary"] {
            let window = &group[key];
            let Some(used) = number(field(window, "usedPercent", "used_percent")) else {
                continue;
            };
            let duration = timestamp(field(window, "windowDurationMins", "window_duration_mins"));
            let reset = timestamp(field(window, "resetsAt", "resets_at"));
            let label = duration_label(duration);
            let mut window_id = format!("codex:{id}:{key}:{}", duration.unwrap_or(0));
            if let Some(&(index, other)) = first.get(&window_id) {
                // Disambiguate both sides, independent of map order. Raw keys
                // can contain private values and must never leak into the ID.
                let distinct = |raw: &str| {
                    format!(
                        "codex:group:{:x}:{key}:{}",
                        Sha256::digest(raw),
                        duration.unwrap_or(0)
                    )
                };
                quotas[index]["id"] = distinct(other).into();
                window_id = distinct(raw_id);
            } else {
                first.insert(window_id.clone(), (quotas.len(), raw_id));
            }
            quotas.push(json!({
                "id":window_id,
                "provider":"codex","group":"Codex","label":format!("Codex · {label}"),"window_label":label,
                "duration_minutes":duration,"remaining_percent":round2((100.0-used).clamp(0.0,100.0)),
                "resets_at":reset,"reset_status":if reset.unwrap_or(0)!=0 {"scheduled"}else{"unknown"},
                "source":"codex_rpc","observed_at":now,"stale":false,"muted":false,"pinned":true
            }));
        }
    }
    Value::Array(quotas)
}

pub fn normalize_credit_balance(payload: &Value, now: i64) -> Value {
    let result = payload.get("result").unwrap_or(payload);
    let primary = field(result, "rateLimits", "rate_limits");
    for group in std::iter::once(primary).chain(groups(result).map(|(_, x)| x)) {
        let credits = &group["credits"];
        if !credits.is_object() {
            continue;
        }
        return json!({
            "status":"ok","has_credits":truthy(field(credits,"hasCredits","has_credits")),
            "unlimited":truthy(&credits["unlimited"]),"balance":number(&credits["balance"]).map(round2),
            "plan_type":field(group,"planType","plan_type").as_str().and_then(identifier),"observed_at":now
        });
    }
    json!({"status":"unavailable","has_credits":false,"unlimited":false,"balance":null,"plan_type":null,"observed_at":null})
}

pub fn reset_credits(payload: &Value) -> Option<Value> {
    ["rateLimitResetCredits", "resetCredits", "reset_credits"]
        .iter()
        .find_map(|key| payload.get(*key).filter(|v| v.is_array() || v.is_object()))
        .map(normalize_credits)
}

pub fn normalize_credits(payload: &Value) -> Value {
    let result = payload.get("result").unwrap_or(payload);
    let credits = result
        .get("rateLimitResetCredits")
        .filter(|v| v.is_object())
        .unwrap_or(result);
    let count = field(credits, "availableCount", "available_count").as_u64();
    let raw = if credits.is_object() {
        field(credits, "items", "credits")
    } else {
        credits
    };
    let mut items = Vec::new();
    let mut unknown = 0;
    for (index, item) in raw.as_array().into_iter().flatten().enumerate() {
        if !item.is_object() || !(item["status"].is_null() || item["status"] == "available") {
            continue;
        }
        let expiry = timestamp(field(item, "expires_at", "expiresAt"));
        if expiry.is_none() {
            unknown += 1;
        }
        let raw_id = item
            .get("id")
            .map(scalar_text)
            .unwrap_or_else(|| format!("{index}:{}", scalar_text(&json!(expiry))));
        let digest = Sha256::digest(raw_id.as_bytes());
        let id = format!(
            "cred_{:016x}",
            u64::from_be_bytes(digest[..8].try_into().unwrap())
        );
        items.push(json!({"id":id,"expires_at":expiry,"label":"Codex 重置券"}));
    }
    json!({"status":"ok","available_count":count.unwrap_or(items.len() as u64),"unknown_expiry_count":unknown,"items":items})
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn null_limit_ids_preserve_mapping_keys_and_duplicates_are_unique() {
        let group = json!({"limitId":null,"primary":{"usedPercent":10,"windowDurationMins":300}});
        let mut duplicate = group.clone();
        duplicate["limitId"] = "shared".into();
        let input = json!({"rateLimitsByLimitId":{
            "one":group,"two.2":group,"a":duplicate,"b":duplicate,
            "bad@private":group,"also@private":group
        }});
        let quotas = normalize_rate_limits(&input, 1);
        assert_eq!(quotas[0]["id"], "codex:one:primary:300");
        assert_eq!(quotas[1]["id"], "codex:two.2:primary:300");
        let ids: std::collections::HashSet<_> = quotas
            .as_array()
            .unwrap()
            .iter()
            .map(|q| q["id"].as_str().unwrap())
            .collect();
        assert_eq!(ids.len(), 6);
        assert!(!quotas.to_string().contains("private"));
    }

    #[test]
    fn invalid_credit_alias_does_not_mask_later_valid_container() {
        let cases = [
            json!({"rateLimitResetCredits":null,"resetCredits":[{"expiresAt":123}]}),
            json!({"rateLimitResetCredits":false,"resetCredits":42,"reset_credits":{"availableCount":1}}),
        ];
        for input in cases {
            assert_eq!(reset_credits(&input).unwrap()["available_count"], 1);
        }
        let input = json!({"rateLimits":null,"rate_limits":{"primary":{"usedPercent":null,"used_percent":0}}});
        assert_eq!(
            normalize_rate_limits(&input, 1)[0]["remaining_percent"],
            100.
        );
    }

    #[test]
    fn python_normalization_parity() {
        let data: Value =
            serde_json::from_str(include_str!("../../../fixtures/codex.json")).unwrap();
        let now = data["now"].as_i64().unwrap();
        for case in data["cases"].as_array().unwrap() {
            let input = &case["input"];
            assert_eq!(normalize_rate_limits(input, now), case["quotas"], "{input}");
            assert_eq!(
                normalize_credit_balance(input, now),
                case["balance"],
                "{input}"
            );
            assert_eq!(normalize_credits(input), case["credits"], "{input}");
        }
    }

    #[test]
    fn official_sample_aliases_redact_credit_ids() {
        for name in ["resetCredits", "rateLimitResetCredits", "reset_credits"] {
            let input = json!({name:[{"id":"private-test-value","expires_at":3601}]});
            let credits = reset_credits(&input).unwrap();
            assert!(!credits.to_string().contains("private-test-value"));
            assert_eq!(credits["available_count"], 1);
            let mut rules = crate::rules::QuotaRules::default();
            assert_eq!(
                rules.evaluate_credits(&credits, &json!({}), 1)[0]["kind"],
                "credit_expiry"
            );
        }
    }
}
