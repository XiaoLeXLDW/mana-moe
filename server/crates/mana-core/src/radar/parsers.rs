//! Validate the envelope before replacing any source's last good records.
use super::{MAX_BYTES, community, epoch, home, official, safe_url, sources, text};
use serde_json::{Value, json};
use std::cmp::Reverse;

pub(super) fn parse(id: &str, raw: &str) -> Option<Value> {
    if raw.len() > MAX_BYTES {
        return None;
    }
    let source = sources::get(id)?;
    if source.tier == "official" {
        return official::parse(id, raw);
    }
    match id {
        "home" => return home::parse(raw),
        "geminiradar_home" => return gemini_news(&home::news_data(raw)?),
        _ => (),
    }
    let data: Value = serde_json::from_str(raw).ok()?;
    if data["ok"] == false {
        return None;
    }
    match id {
        "ratings" | "geminiradar_iq" => ratings(id, &data),
        "speed" | "tokrate_speed" => speed(id, &data),
        "geminiradar_ledger" => ledger(&data),
        _ => community::parse(id, &data),
    }
}

fn required(s: &Value, limit: usize) -> Option<String> {
    Some(text(s.as_str().filter(|s| !s.trim().is_empty())?, limit))
}

fn records(key: &str, input: &[Value], mut rows: Vec<Value>) -> Option<Value> {
    if rows.is_empty() && !input.is_empty() {
        return None;
    }
    if matches!(key, "reset_ledger" | "news") {
        rows.sort_by_key(|r| Reverse(r["published_at_epoch"].as_i64()));
    }
    let count = rows.len();
    rows.truncate(100);
    Some(json!({(key):rows,"item_count":count}))
}

fn ledger(data: &Value) -> Option<Value> {
    if data["schema"] != "gemini-reset-ledger-view/1" {
        return None;
    }
    let events = data["events"].as_array()?;
    let rows = events.iter().take(256).filter_map(gemini_reset).collect();
    records("reset_ledger", events, rows)
}

fn gemini_reset(event: &Value) -> Option<Value> {
    let phase = match event["phase"].as_str()? {
        "stationmaster_confirmed" | "team_confirmed" | "confirmed" => "confirmed",
        "preview" | "scheduled" => "scheduled",
        p @ ("announced" | "in_progress" | "completed" | "observed" | "retracted") => p,
        _ => return None,
    };
    // The latest signal can be a preview of a different round. Prefer a
    // dated signal for the ledger phase, never infer an actual reset time.
    let signals = event["signals"].as_array()?;
    let (_, time, signal) = signals
        .iter()
        .take(32)
        .filter_map(|s| {
            let time = epoch(s["at"].as_str().or_else(|| s["day"].as_str())?)?;
            Some((s["kind"] == event["phase"], time, s))
        })
        .max_by_key(|(matching, t, _)| (*matching, *t))?;
    let cards = event["cards"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    let card = cards
        .iter()
        .take(32)
        .find(|c| c["id"] == signal["newsId"])
        .or_else(|| cards.first())
        .unwrap_or(&Value::Null);
    let title = required(&card["title"], 240)
        .or_else(|| required(&event["title"], 240))
        .unwrap_or_else(|| {
            let scope = required(&event["scope"]["zh"], 80).unwrap_or_else(|| "额度".into());
            format!("Antigravity {scope}重置")
        });
    let urls: Vec<_> = std::iter::once(signal)
        .chain(signals)
        .chain(cards)
        .take(32)
        .filter_map(|row| safe_url(row["url"].as_str()?))
        .collect();
    Some(json!({
        "id": required(&event["id"], 128)?,
        "title": title, "detail": required(&card["impact"], 600).unwrap_or_default(),
        "kind": "direct_reset", "phase": phase, "published_at_epoch": time,
        "observation": event["phase"] == "stationmaster_confirmed", "curated": true,
        "url": urls.first().cloned().unwrap_or_default(), "evidence_urls": urls
    }))
}

fn gemini_news(data: &Value) -> Option<Value> {
    let cards = data["cards"].as_array()?;
    let rows = cards
        .iter()
        .take(1024)
        .filter_map(|c| {
            let time = ["publishedAt", "publishedOn"]
                .into_iter()
                .find_map(|k| epoch(c[k].as_str()?))?;
            let urls: Vec<_> = std::iter::once(&c["source"])
                .chain(c["relatedSources"].as_array().into_iter().flatten())
                .take(12)
                .filter_map(|s| safe_url(s["url"].as_str()?))
                .collect();
            let summary = required(&c["impact"], 600).or_else(|| required(&c["detail"], 600));
            Some(json!({
                "title": required(&c["title"], 240)?, "summary": summary.unwrap_or_default(),
                "published_at_epoch": time, "url": urls.first().cloned().unwrap_or_default(),
                "evidence_urls": urls
            }))
        })
        .collect();
    records("news", cards, rows)
}

fn ratings(id: &str, data: &Value) -> Option<Value> {
    let models = data["models"].as_array()?;
    let benchmark = id == "geminiradar_iq";
    let (scale, metric, graded) = if benchmark {
        let scale = data["round"]["score_max"].as_f64()?;
        if data["schema"] != 1 || scale <= 0.0 {
            return None;
        }
        let graded = data["round"]["graded"]
            .as_u64()
            .or_else(|| data["items"].as_array().map(|a| a.len() as u64))
            .unwrap_or_default();
        (scale, "benchmark_iq", graded)
    } else {
        (10.0, "community_rating", 0)
    };
    let rows = models
        .iter()
        .take(512)
        .flat_map(|m| {
            if benchmark {
                m["variants"]
                    .as_array()
                    .map(Vec::as_slice)
                    .unwrap_or_default()
            } else {
                std::slice::from_ref(m)
            }
        })
        .take(512)
        .filter_map(|m| {
            let score = &m[if benchmark { "score" } else { "average" }];
            if !(0.0..=scale).contains(&score.as_f64()?) {
                return None;
            }
            let count = if benchmark {
                graded
            } else {
                m["count"].as_u64()?
            };
            Some(json!({
                "model": required(&m["id"], 100)?, "score": score, "sample_count": count,
                "scale": scale, "metric": metric
            }))
        })
        .collect();
    records("ratings", models, rows)
}

fn speed(id: &str, data: &Value) -> Option<Value> {
    let (key, window, rate, samples, devices) = match id {
        "speed" if data["contract"] == "deng-speed-public/1" && data["demo"] != true => {
            ("items", "5m", "outputTokS", "requests", "devices")
        }
        "tokrate_speed" if data["schemaVersion"] == 1 => (
            "models",
            "24h",
            "medianResponseSpeed",
            "responseTurns",
            "responseContributors",
        ),
        _ => return None,
    };
    if data["window"] != window {
        return None;
    }
    let items = data[key].as_array()?;
    let rows = items.iter().take(1024).filter_map(|m| {
        let model = required(&m["model"], 100)?;
        let name = model.to_ascii_lowercase();
        let provider = if name.starts_with("gpt-") || name.contains("codex") || m["provider"] == "openai" {
            "codex"
        } else if name.contains("gemini") || name.contains("antigravity") {
            "antigravity"
        } else {
            "general"
        };
        if m[rate].as_f64()? < 0.0 {
            return None;
        }
        let contributors = m[devices].as_u64();
        let low_sample = m["lowSample"].as_bool().unwrap_or_else(|| contributors.is_none_or(|n| n < 3));
        Some(json!({
            "model": model, "provider": provider, "tokens_per_second": m[rate], "window": window,
            "samples": m[samples].as_u64(), "devices": contributors, "low_sample": low_sample
        }))
    }).collect();
    records("speed", items, rows)
}
