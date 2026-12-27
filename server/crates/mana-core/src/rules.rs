//! Quota baselines are independent of display values and only move on a
//! confirmed refill or a qualifying drop. State also round-trips Python saves.
use crate::codex::{number, timestamp};
use crate::config::{RULE_DEFAULTS, configured_rule};
use chrono::{Local, TimeZone};
use serde_json::{Value, json};
use std::collections::HashSet;

const FAST_POLL_TIMEOUT: f64 = 60.;

fn recent_recovery(state: &Value, now: f64, timeout: f64) -> bool {
    let recovery = &state["recovery"];
    number(&recovery["last_tick"])
        .or_else(|| number(&recovery["start"]))
        .is_some_and(|tick| (0.0..=timeout).contains(&(now - tick)))
}

#[derive(Clone, Debug)]
pub struct QuotaRules {
    pub state: Value,
    credit_notified: HashSet<(String, i64, i64)>,
}

impl Default for QuotaRules {
    fn default() -> Self {
        Self {
            state: json!({}),
            credit_notified: HashSet::new(),
        }
    }
}

fn setting(rules: &Value, key: &str, default: f64) -> f64 {
    number(&rules[key]).unwrap_or(default)
}

fn genuine_refill(rules: &Value, baseline: f64, remaining: f64, rolled: bool) -> bool {
    let gain = remaining - baseline;
    let minimum = setting(rules, "reset_min_increase_percent", 5.0).max(0.5);
    let near_full = setting(rules, "reset_near_full_percent", 99.0);
    let near_gain = setting(rules, "reset_near_full_min_increase_percent", 2.0).max(0.5);
    gain >= minimum - 1e-9
        || (remaining >= near_full - 1e-9 && gain >= near_gain - 1e-9)
        || (rolled && gain >= 0.5)
}

struct Confirmation {
    samples: i64,
    span: f64,
    gap: f64,
    guard: f64,
}

impl Confirmation {
    fn new(rules: &Value, agy: bool) -> Self {
        let option = |name: &str, normal: f64, antigravity: f64| {
            let (key, default) = if agy {
                (format!("antigravity_{name}"), antigravity)
            } else {
                (name.to_owned(), normal)
            };
            number(&rules[key]).filter(|x| *x != 0.0).unwrap_or(default)
        };
        let span = option("recovery_min_seconds", 5.0, 90.0);
        Self {
            samples: option("recovery_min_samples", 3.0, 2.0) as i64,
            span,
            gap: if agy && span >= 60.0 { 45.0 } else { 0.001 },
            guard: option("rollback_guard_seconds", 60.0, 360.0),
        }
    }

    // One CLI launch can produce multiple near-simultaneous statusLine ticks.
    fn observe(&self, streak: &mut Value, remaining: f64, now: f64) -> bool {
        if !streak.is_object() || (setting(streak, "value", -999.0) - remaining).abs() > 3.0 {
            *streak = json!({"start":now,"last_tick":now,"count":1,"value":remaining});
        } else {
            if now - setting(streak, "last_tick", setting(streak, "start", 0.0)) >= self.gap {
                streak["count"] = json!(streak["count"].as_i64().unwrap_or(1).saturating_add(1));
                streak["last_tick"] = json!(now);
            }
            streak["value"] = json!(remaining);
        }
        streak["count"].as_i64().unwrap_or(0) >= self.samples
            && now - setting(streak, "start", now) >= self.span
    }
}

fn drop_priority(rules: &Value, quota: &Value, baseline: f64, remaining: f64) -> Option<u8> {
    let percent = |key: &str| {
        configured_rule(rules, key)
            .and_then(number)
            .unwrap_or_else(|| RULE_DEFAULTS[key].as_f64().unwrap())
    };
    let threshold = percent("low_quota_threshold_percent");
    let short = number(&quota["duration_minutes"]).is_some_and(|x| x > 0.0 && x <= 1440.0);
    let low = remaining <= threshold;
    let key = match (short, low) {
        (true, true) => "short_window_low_drop_step_percent",
        (true, false) => "short_window_drop_step_percent",
        (false, true) => "low_quota_drop_step_percent",
        (false, false) => "quota_drop_step_percent",
    };
    let step = percent(key).max(0.01);
    if baseline - remaining >= step - 1e-9
        || (low && baseline > threshold)
        || (remaining <= 0.0 && baseline > 0.0)
    {
        Some(if remaining <= 5.0 {
            5
        } else if low {
            4
        } else {
            3
        })
    } else {
        None
    }
}

fn percent_change(label: &str, before: f64, after: f64) -> String {
    let precise = before.round_ties_even() == after.round_ties_even()
        || [before, after].iter().any(|&n| n > 0. && n < 1.);
    let display = |n: f64| {
        if n > 0. && n < 0.05 {
            n.to_string()
        } else if precise && n.fract() != 0. {
            format!("{n:.1}")
        } else {
            format!("{n:.0}")
        }
    };
    let (a, b) = (display(before), display(after));
    if before != after && a.trim_end_matches(".0") == b.trim_end_matches(".0") {
        // Even tenths can hide the final hundredth of a percent.
        format!("{label}：{before}% → {after}%")
    } else {
        format!("{label}：{a}% → {b}%")
    }
}

fn event(
    provider: &str,
    kind: &str,
    title: &str,
    message: String,
    now: i64,
    priority: u8,
) -> Value {
    json!({"provider":provider,"kind":kind,"title":title,"message":message,"created_at":now,"priority":priority})
}

impl QuotaRules {
    pub fn evaluate(&mut self, quotas: &Value, rules: &Value, now: f64) -> Vec<Value> {
        self.evaluate_in(quotas, rules, now, &Local)
    }

    fn evaluate_in<T: TimeZone>(
        &mut self,
        quotas: &Value,
        rules: &Value,
        now: f64,
        zone: &T,
    ) -> Vec<Value>
    where
        T::Offset: std::fmt::Display,
    {
        let mut events = Vec::new();
        let tolerance = setting(rules, "reset_time_change_tolerance_seconds", 120.0).max(60.0);
        if !self.state.is_object() {
            self.state = json!({});
        }
        for (id, state) in self.state.as_object_mut().unwrap() {
            // Antigravity samples normally arrive two minutes apart.
            let timeout = if id.starts_with("antigravity:") {
                360.
            } else {
                FAST_POLL_TIMEOUT
            };
            if state["recovery"].is_object() && !recent_recovery(state, now, timeout) {
                state["recovery"] = Value::Null;
            }
        }
        for quota in quotas.as_array().into_iter().flatten() {
            let Some(key) = quota["id"].as_str().filter(|s| !s.is_empty()) else {
                continue;
            };
            let Some(remaining) = number(&quota["remaining_percent"]) else {
                continue;
            };
            let reset = timestamp(&quota["resets_at"]).filter(|&t| t > 0);
            let old = &mut self.state[key];
            if !old.is_object() {
                *old = json!({"baseline":remaining,"last":remaining,"reset":reset,
                    "reset_observed_at":reset.map(|_| now),"last_at":now,"recovery":null});
                continue;
            }

            let muted = quota["muted"] == true
                || rules["excluded_windows"].as_array().is_some_and(|windows| {
                    windows
                        .iter()
                        .any(|v| v == key || v == key.strip_prefix("codex:").unwrap_or(key))
                });
            let provider = quota["provider"].as_str().unwrap_or("codex");
            let label = quota["label"].as_str().unwrap_or("额度");
            let baseline = number(&old["baseline"]).unwrap_or_else(|| {
                old["baseline"] = json!(remaining);
                remaining
            });
            let last = setting(old, "last", remaining);
            let previous = timestamp(&old["reset"]);
            // Migrate old saves before an unconfirmed spike or rollback
            // advances last_at independently of the trusted deadline.
            if previous.is_some() && !old["reset_observed_at"].is_number() {
                old["reset_observed_at"] = old["last_at"].clone();
            }
            let pair = previous
                .zip(reset)
                .filter(|(before, after)| *before != 0 && *after != 0);
            let rolled = pair.is_some_and(|(before, after)| {
                before as f64 <= now && now < (after as f64) && after - before > 120
            });
            let confirmation = Confirmation::new(rules, provider == "antigravity");
            if old["rollback_guard"].is_object()
                && now - setting(&old["rollback_guard"], "confirmed_at", 0.0) > confirmation.guard
            {
                old["rollback_guard"] = Value::Null;
            }
            let message = || percent_change(label, baseline, remaining);
            let mut confirmed = false;
            if genuine_refill(rules, baseline, remaining, rolled) {
                if confirmation.observe(&mut old["recovery"], remaining, now) {
                    if remaining > baseline + 0.01 {
                        if !muted && rules["reset_notifications_enabled"] != false {
                            events.push(event(
                                provider,
                                "reset",
                                "额度已恢复",
                                message(),
                                now as i64,
                                3,
                            ));
                        }
                        confirmed = true;
                        old["rollback_guard"] = json!({"confirmed_at":now,"previous_baseline":baseline,"previous_reset":previous});
                    }
                    old["baseline"] = json!(remaining);
                    old["recovery"] = Value::Null;
                    old["rollback_pending"] = Value::Null;
                }
            } else {
                old["recovery"] = Value::Null;
                let guard = &old["rollback_guard"];
                if guard.is_object()
                    && remaining < baseline - 1.0
                    && remaining <= setting(guard, "previous_baseline", -1.0) + 3.0
                {
                    let pending = &mut old["rollback_pending"];
                    let new_streak = !pending.is_object()
                        || (setting(pending, "value", -999.0) - remaining).abs() > 3.0;
                    if !confirmation.observe(pending, remaining, now) || new_streak {
                        old["last_at"] = json!(now);
                        continue;
                    }
                    old["rollback_guard"] = Value::Null;
                }
                old["rollback_pending"] = Value::Null;
                if let Some(priority) = drop_priority(rules, quota, baseline, remaining) {
                    if !muted {
                        events.push(event(
                            provider,
                            "drop",
                            "额度下降提醒",
                            message(),
                            now as i64,
                            priority,
                        ));
                    }
                    old["baseline"] = json!(remaining);
                }
            }

            // A pending spike advances the clock only; keep the last trusted
            // deadline for subsequent rollover and reset-time checks.
            let elapsed = (now - setting(old, "reset_observed_at", now)).max(0.0);
            old["last_at"] = json!(now);
            if old["recovery"].is_object() {
                continue;
            }
            old["last"] = json!(remaining);
            if let Some(reset) = reset {
                old["reset"] = json!(reset);
                old["reset_observed_at"] = json!(now);
            }
            let Some((before, after)) = pair else {
                continue;
            };
            if muted
                || rolled
                || confirmed
                || last >= 99.9
                || remaining >= 99.9
                || rules["reset_time_notifications_enabled"] == false
            {
                continue;
            }
            let delta = (after - before) as f64;
            let rolling = delta > 0.0 && (delta - elapsed).abs() <= 10.0_f64.max(elapsed * 0.2);
            if !rolling && delta.abs() >= tolerance {
                let format_time = |ts| {
                    zone.timestamp_opt(ts, 0)
                        .single()
                        .map(|time| time.format("%m-%d %H:%M:%S").to_string())
                        .unwrap_or_else(|| "待更新".into())
                };
                events.push(event(
                    provider,
                    "reset_time",
                    "额度重置时间变化",
                    format!("{label}：{} → {}", format_time(before), format_time(after)),
                    now as i64,
                    3,
                ));
            }
        }
        events
    }

    pub fn evaluate_credits(&mut self, credits: &Value, rules: &Value, now: i64) -> Vec<Value> {
        let mut events = Vec::new();
        if rules["credit_expiry_notifications_enabled"] == false {
            return events;
        }
        for item in credits["items"].as_array().into_iter().flatten() {
            let Some(expiry) = timestamp(&item["expires_at"]).filter(|x| *x > now) else {
                continue;
            };
            let Some(stage) = [1, 6, 24, 72]
                .into_iter()
                .find(|h| expiry.saturating_sub(now) <= h * 3600)
            else {
                continue;
            };
            if self
                .credit_notified
                .insert((item["id"].to_string(), expiry, stage))
            {
                events.push(event(
                    "codex",
                    "credit_expiry",
                    "重置券即将到期",
                    format!("Codex 重置券将在 {stage} 小时内到期"),
                    now,
                    if stage <= 24 { 4 } else { 3 },
                ));
            }
        }
        events
    }

    pub fn poll_interval(&self, codex_config: &Value) -> f64 {
        self.poll_interval_at(
            codex_config,
            chrono::Utc::now().timestamp_micros() as f64 / 1e6,
        )
    }

    fn poll_interval_at(&self, codex_config: &Value, now: f64) -> f64 {
        if self.state.as_object().is_some_and(|state| {
            state
                .values()
                .any(|x| recent_recovery(x, now, FAST_POLL_TIMEOUT))
        }) {
            2.5
        } else {
            setting(codex_config, "poll_interval_seconds", 30.0)
                .trunc()
                .max(5.0)
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    // The Python snapshots predate the separate deadline observation clock.
    pub(crate) fn add_reset_observations(expected: &mut Value, previous: &Value) {
        for (id, rule) in expected.as_object_mut().unwrap() {
            rule["reset_observed_at"] =
                if rule["recovery"].is_object() || rule["rollback_pending"].is_object() {
                    previous[id]["reset_observed_at"].clone()
                } else if rule["reset"].is_number() {
                    rule["last_at"].clone()
                } else {
                    Value::Null
                };
        }
    }

    fn window(percent: f64, reset: i64) -> Value {
        json!([{"id":"codex:x:primary:300","duration_minutes":300,
            "remaining_percent":percent,"resets_at":reset}])
    }

    #[test]
    fn missing_short_window_settings_match_public_defaults() {
        let public = crate::config::safe_settings(&json!({}));
        for rules in [&json!({}), &public["rules"]] {
            let mut engine = QuotaRules::default();
            for (i, (percent, count)) in
                [(90., 0), (85., 0), (80., 1), (20., 1), (19., 0), (15., 1)]
                    .into_iter()
                    .enumerate()
            {
                assert_eq!(
                    engine
                        .evaluate(&window(percent, 1000), rules, i as f64)
                        .len(),
                    count
                );
            }
        }
    }

    #[test]
    fn legacy_global_steps_are_visible_and_apply_until_short_steps_are_configured() {
        let mut config =
            json!({"rules":{"quota_drop_step_percent":1,"low_quota_drop_step_percent":2}});
        let public = crate::config::safe_settings(&config);
        assert_eq!(public["rules"]["short_window_drop_step_percent"], 1);
        assert_eq!(public["rules"]["short_window_low_drop_step_percent"], 2);
        for rules in [&config["rules"], &public["rules"]] {
            let mut engine = QuotaRules::default();
            engine.evaluate(&window(90., 1000), rules, 1.);
            assert_eq!(engine.evaluate(&window(88., 1000), rules, 2.).len(), 1);
        }
        config["rules"]["short_window_drop_step_percent"] = json!(10);
        let public = crate::config::safe_settings(&config);
        assert_eq!(public["rules"]["short_window_drop_step_percent"], 10);
        assert_eq!(public["rules"]["short_window_low_drop_step_percent"], 5);
    }

    #[test]
    fn vanished_recovery_expires_even_without_new_samples() {
        let now = chrono::Utc::now().timestamp() as f64;
        let mut engine = QuotaRules::default();
        engine.evaluate(&window(20., 1000), &json!({}), now - 601.);
        engine.evaluate(&window(90., 1000), &json!({}), now - 600.);
        assert_eq!(engine.poll_interval(&json!({})), 30.);
        engine.evaluate(&json!([]), &json!({}), now);
        assert!(engine.state["codex:x:primary:300"]["recovery"].is_null());
        engine.evaluate(&window(90., 1000), &json!({}), now);
        assert_eq!(engine.poll_interval(&json!({})), 2.5);
        assert_eq!(engine.state["codex:x:primary:300"]["recovery"]["count"], 1);
    }

    #[test]
    fn pending_recovery_does_not_shift_trusted_reset_observation() {
        let mut engine = QuotaRules::default();
        engine.evaluate(&window(60., 10000), &json!({}), 100.);
        // Simulate a saved state written before reset_observed_at existed.
        engine.state["codex:x:primary:300"]
            .as_object_mut()
            .unwrap()
            .remove("reset_observed_at");
        engine.evaluate(&window(90., 15000), &json!({}), 270.);
        assert_eq!(
            engine.state["codex:x:primary:300"]["reset_observed_at"],
            100.
        );
        let mut restored = QuotaRules {
            state: serde_json::from_str(&engine.state.to_string()).unwrap(),
            ..Default::default()
        };
        let events = restored.evaluate(&window(60., 10180), &json!({}), 280.);
        assert!(events.is_empty(), "{events:?}");
        let events = restored.evaluate(&window(60., 10500), &json!({}), 290.);
        assert_eq!(events[0]["kind"], "reset_time");
    }

    #[test]
    fn exhausted_quota_message_keeps_fractional_baseline() {
        let mut engine = QuotaRules::default();
        engine.evaluate(&window(0.4, 1000), &json!({}), 1.);
        let events = engine.evaluate(&window(0., 1000), &json!({}), 2.);
        assert_eq!(events[0]["message"], "额度：0.4% → 0%");
        assert_eq!(events[0]["priority"], 5);
        assert_eq!(percent_change("x", 0.01, 0.), "x：0.01% → 0%");
        assert_eq!(percent_change("x", 6., 0.01), "x：6% → 0.01%");
        assert_eq!(percent_change("x", 64., 64.5), "x：64% → 64.5%");
    }

    #[test]
    fn python_state_transitions() {
        let data: Value =
            serde_json::from_str(include_str!("../../../fixtures/rules.json")).unwrap();
        let zone =
            chrono::FixedOffset::east_opt(data["utc_offset"].as_i64().unwrap() as i32).unwrap();
        for case in data["cases"].as_array().unwrap() {
            let mut engine = QuotaRules::default();
            // Replay the legacy 3/1 policy explicitly. The default 10/5
            // policy is covered by missing_short_window_settings_match_public_defaults.
            let mut rules = case["rules"].clone();
            if rules["short_window_drop_step_percent"].is_null() {
                rules["short_window_drop_step_percent"] = json!(3);
                rules["short_window_low_drop_step_percent"] = json!(1);
            }
            let mut previous = json!({});
            for step in case["steps"].as_array().unwrap() {
                let now = step["now"].as_f64().unwrap();
                let mut events = engine.evaluate_in(&step["quotas"], &rules, now, &zone);
                events.extend(engine.evaluate_credits(&step["credits"], &rules, now as i64));
                let mut expected_events = step["events"].clone();
                for event in expected_events.as_array_mut().unwrap() {
                    let message = match event["message"].as_str() {
                        Some("额度：4% → 0%") => "额度：4.5% → 0.2%",
                        Some("额度：0% → 0%") => "额度：0.2% → 0%",
                        Some("额度：64% → 64%") => "额度：64% → 64.5%",
                        _ => continue,
                    };
                    event["message"] = message.into();
                }
                assert_eq!(json!(events), expected_events, "{} {now}", case["name"]);
                let mut expected = step["state"].clone();
                add_reset_observations(&mut expected, &previous);
                assert_eq!(engine.state, expected, "{} {now}", case["name"]);
                previous = expected;
                assert_eq!(
                    engine.poll_interval_at(&json!({}), now),
                    step["interval"].as_f64().unwrap()
                );
            }
        }
    }

    #[test]
    fn minimum_poll_interval() {
        let engine = QuotaRules::default();
        assert_eq!(
            engine.poll_interval(&json!({"poll_interval_seconds":1})),
            5.0
        );
        assert_eq!(
            engine.poll_interval(&json!({"poll_interval_seconds":90})),
            90.0
        );
    }
}
