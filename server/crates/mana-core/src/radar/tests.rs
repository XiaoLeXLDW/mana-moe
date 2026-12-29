use super::*;
use super::{parsers::parse, seen::fingerprint, sources::LEGACY};
use crate::{atomic_json, read_json};
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;

// Reuse the production parsers and source health logic, projecting only the
// original three-source Python contract for byte-for-byte fixture comparisons.
impl Provider {
    fn new_legacy(config: &Value, path: PathBuf) -> Self {
        let mut p = Self::new(config, path);
        p.project_legacy();
        p
    }

    fn project_legacy(&mut self) {
        let obj = self.data.as_object_mut().unwrap();
        for key in ["tracks", "service_status", "source_meta", "incidents"] {
            obj.remove(key);
        }
        if LEGACY
            .iter()
            .all(|s| self.data["sources"][s]["status"] == "ok")
        {
            self.data["status"] = "ok".into();
        }
        for (source, field, keys) in [
            (
                "home",
                "news",
                &["title", "summary", "url", "published_at", "importance"][..],
            ),
            (
                "home",
                "reset_ledger",
                &["title", "detail", "url", "date", "importance"][..],
            ),
            (
                "ratings",
                "ratings",
                &["model", "score", "sample_count"][..],
            ),
            (
                "speed",
                "speed",
                &["model", "tokens_per_second", "window"][..],
            ),
        ] {
            let mut list = self.cache.data[source][field]
                .as_array()
                .cloned()
                .unwrap_or_default();
            for item in &mut list {
                item.as_object_mut()
                    .unwrap()
                    .retain(|k, _| keys.contains(&k.as_str()));
            }
            self.data[field] = Value::Array(list);
        }
    }

    fn update(&mut self, id: &str, raw: Option<&str>, time: i64) {
        let legacy = self.data.get("source_meta").is_none();
        Arc::make_mut(&mut self.cache).update(
            sources::get(id).unwrap(),
            raw.and_then(|s| parse(id, s)),
            time,
        );
        self.data = self.cache.snapshot(&verify::Cache::new());
        if legacy {
            self.project_legacy();
        }
    }
}

fn fixtures() -> Value {
    serde_json::from_str(include_str!("../../../../fixtures/radar.json")).unwrap()
}

fn path() -> PathBuf {
    std::env::temp_dir().join(format!("mana-radar-{}.json", getrandom::u64().unwrap()))
}

#[test]
fn inline_titles_implicit_list_ends_and_block_boundaries() {
    let parsed = parse(
        "home",
        "<ul><li data-news-entry><b class=news-title>额度<strong>重置</strong></b>\
        <li data-news-entry><h3 class=news-title>quota<br>reset</h3>\
        <div class=news-summary><p>one</p><p>two</p></div></ul>",
    )
    .unwrap();
    let news = &parsed["news"];
    assert_eq!(news.as_array().unwrap().len(), 2);
    assert_eq!(news[0]["title"], "额度重置");
    assert_eq!(news[0]["importance"], "high");
    assert_eq!(
        fingerprint("news", &news[0]),
        fingerprint("news", &json!({"title":"额度重置"}))
    );
    assert_eq!(news[1]["title"], "quota reset");
    assert_eq!(news[1]["summary"], "one two");
}

#[test]
fn malformed_sources_preserve_snapshot_and_cannot_seed_empty_baseline() {
    let mut p = Provider::new(&json!({"radar":{"enabled":true}}), path());
    for html in [
        "<li data-news-entry><b class=renamed>broken</b></li>",
        "<section id=reset-ledger><article>changed</article></section>",
        "<li data-ledger-event><span class=qr-ledger-title>cut off",
        "<li data-news-entry><b class=news-title>A</b></li><li data-news-entry><b class=news-title>B",
    ] {
        p.update("home", Some(html), 1);
        assert!(p.changes(&json!({})).is_none());
    }
    let sources = [
        (
            "home",
            "<li data-news-entry><b class=news-title>限流</b></li>",
            "<section id=codex-reviewed-news><li>changed</li></section>",
        ),
        (
            "ratings",
            r#"{"models":[{"id":"x","count":1,"average":7}]}"#,
            r#"{"models":[{"renamed":"x"}]}"#,
        ),
        (
            "speed",
            r#"{"contract":"deng-speed-public/1","window":"5m","items":[{"model":"x","outputTokS":5}]}"#,
            r#"{"contract":"deng-speed-public/1","window":"5m","items":[null]}"#,
        ),
    ];
    for (source, good, bad) in sources {
        p.update(source, Some(good), 2);
        let key = if source == "home" { "news" } else { source };
        let saved = p.data[key].clone();
        assert_eq!(saved.as_array().unwrap().len(), 1);
        p.update(source, Some(bad), 3);
        assert_eq!(p.data[key], saved);
        assert_eq!(p.data["sources"][source]["status"], "error");
        assert_eq!(p.data["sources"][source]["last_success_at"], 2);
    }
}

#[test]
fn radar_event_id_tracks_the_sorted_set_of_new_fingerprints() {
    let mut p = Provider::new_legacy(&json!({"radar":{"enabled":true}}), path());
    p.seen = Ok(Some(vec![]));
    let id = |p: &mut Provider, news: Value| {
        p.data["sources"]["home"]["status"] = "ok".into();
        p.data["news"] = news;
        p.changes(&json!({})).unwrap().event.unwrap()["event_id"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    let a = json!({"title":"限流","url":"https://example.org/a"});
    let b = json!({"title":"限流","url":"https://example.org/b"});
    let single = id(&mut p, json!([a]));
    assert_eq!(single, id(&mut p, json!([a, a])));
    assert_ne!(single, id(&mut p, json!([b])));
    let digest = id(&mut p, json!([a, b]));
    assert_ne!(single, digest);
    assert_eq!(digest, id(&mut p, json!([b, a])));
    assert_ne!(digest, id(&mut p, json!([a,b,{"title":"重置券"}])));
}

#[test]
fn text_limits_normalized_unicode_without_trimming_cutoff_spaces() {
    assert_eq!(text(" \t中 \n 文   more", 3), "中 文");
    assert_eq!(text("abcd ef", 5), "abcd ");
    assert_eq!(text("large", 0), "");
    let mut capture = Text::new(2);
    capture.push(
        "中文"
            .chars()
            .chain(std::iter::from_fn(|| panic!("read past limit"))),
    );
    assert_eq!(capture.value, "中文");
}

#[test]
fn corrupt_seen_file_survives_and_retry_keeps_one_history_event() {
    let baseline = path();
    let config = json!({"radar":{"enabled":true}});
    let html = "<li data-news-entry><b class=news-title>额度重置</b></li>";
    let mut log = crate::notify::EventLog::new(path());
    atomic_json(&baseline, &json!([])).unwrap();
    let mut p = Provider::new(&config, baseline.clone());
    p.update("home", Some(html), 1);
    let update = p.changes(&config).unwrap();
    let first = log.append(update.event.as_ref().unwrap(), 1).unwrap();
    std::fs::write(&baseline, "[").unwrap();
    p.accept(update);
    assert_eq!(std::fs::read_to_string(&baseline).unwrap(), "[");
    let mut broken = Provider::new(&config, baseline.clone());
    broken.update("home", Some(html), 2);
    assert!(broken.changes(&config).is_none());
    atomic_json(&baseline, &json!([])).unwrap();
    let retry = p.changes(&config).unwrap();
    assert_eq!(log.append(retry.event.as_ref().unwrap(), 3).unwrap(), first);
    assert_eq!(log.events(0, 100).len(), 1);
    p.accept(retry);
    assert!(p.changes(&config).unwrap().event.is_none());
}

#[test]
fn concurrent_providers_preserve_each_others_fingerprints() {
    let baseline = path();
    let config = json!({"radar":{"enabled":true}});
    let mut a = Provider::new_legacy(&config, baseline.clone());
    let mut b = Provider::new_legacy(&config, baseline.clone());
    a.update(
        "home",
        Some("<li data-news-entry><b class=news-title>限流</b></li>"),
        1,
    );
    b.update(
        "home",
        Some("<li data-news-entry><b class=news-title>故障</b></li>"),
        1,
    );
    a.accept(a.changes(&config).unwrap());
    b.accept(b.changes(&config).unwrap());
    let saved = read_json(&baseline).unwrap();
    assert_eq!(saved.as_array().unwrap().len(), 2);
    for provider in [a, b] {
        let key = fingerprint("news", &provider.data["news"][0]);
        assert!(saved.as_array().unwrap().contains(&Value::String(key)));
    }
}

#[tokio::test]
async fn default_off_and_minimum_poll_interval() {
    let mut p = Provider::new(&crate::config::default_config(), path());
    p.poll().await;
    let snapshot = p.snapshot();
    assert_eq!(snapshot["status"], "disabled");
    assert_eq!(snapshot, initial_snapshot(&json!({})));
    for source in LEGACY {
        assert_eq!(snapshot["sources"][source]["status"], "disabled");
    }
    for key in ["news", "reset_ledger", "ratings", "speed"] {
        assert_eq!(snapshot[key], json!([]));
    }
    assert!(p.changes(&json!({})).is_none());
    assert!(!p.path.exists());
    assert_eq!(interval(&json!({})).as_secs(), 900);
    assert_eq!(
        interval(&json!({"radar_notifications":{"poll_interval_seconds":10}})).as_secs(),
        300
    );
    assert_eq!(
        interval(&json!({"radar":{"poll_interval_seconds":500}})).as_secs(),
        500
    );
}

#[test]
fn python_snapshot_and_importance_parity() {
    let fixtures = fixtures();
    let mut p = Provider::new_legacy(&json!({"radar":{"enabled":true}}), path());
    assert_eq!(p.snapshot(), fixtures["initial"]);
    for (i, case) in fixtures["polls"].as_array().unwrap().iter().enumerate() {
        for (j, name) in LEGACY.iter().enumerate() {
            p.update(name, case["sources"][j].as_str(), 100 + i as i64);
        }
        assert_eq!(p.snapshot(), case["expected"]);
    }
    for case in fixtures["importance"].as_array().unwrap() {
        assert_eq!(
            classify_radar_importance(case["category"].as_str().unwrap(), &case["item"]),
            case["expected"]
        );
    }
}

#[test]
fn python_notifications_fingerprints_and_restart() {
    let path = path();
    for case in fixtures()["changes"].as_array().unwrap() {
        let mut p = Provider::new_legacy(&json!({"radar":{"enabled":true}}), path.clone());
        p.data = case["snapshot"].clone();
        if let Some(update) = p.changes(&case["config"]) {
            let mut event = json!(update.event);
            if let Some(fields) = event.as_object_mut() {
                let id = fields.remove("event_id").unwrap();
                assert!(id.as_str().unwrap().starts_with("evt_radar_"));
            }
            assert_eq!(event, case["event"]);
            p.accept(update);
            let mut keys = p.seen.unwrap().unwrap();
            keys.sort();
            assert_eq!(json!(keys), case["seen"]);
        } else {
            assert!(case["seen"].is_null() && !path.exists());
        }
    }
    std::fs::remove_file(&path).unwrap();
}

#[test]
fn source_item_count_includes_valid_rows_before_truncation() {
    let mut p = enabled();
    let mut models = vec![json!({"id":"sample","average":8,"count":2}); 101];
    models.push(json!({"id":"invalid","average":11,"count":2}));
    p.update("ratings", Some(&json!({"models":models}).to_string()), 1);
    assert_eq!(p.data["ratings"].as_array().unwrap().len(), 100);
    assert_eq!(p.data["source_meta"]["ratings"]["item_count"], 101);

    let html = "<li data-news-entry><b class=news-title>Quota</b></li>".repeat(101);
    p.update("home", Some(&html), 2);
    assert_eq!(p.data["source_meta"]["home"]["item_count"], 101);
}

#[test]
fn limits_and_deduplication() {
    let mut p = Provider::new_legacy(&json!({"radar":{"enabled":true}}), path());
    p.seen = Ok(Some((0..400).map(|i| i.to_string()).collect()));
    let item = "<li data-news-entry><b class='news-title'>限流</b><a class='news-source' href='javascript:alert(1)'>link</a></li>";
    p.update("home", Some(&item.repeat(101)), 10);
    assert_eq!(p.data["news"].as_array().unwrap().len(), 100);
    assert_eq!(p.data["news"][0]["url"], "");
    let update = p.changes(&json!({})).unwrap();
    assert_eq!(update.keys.len(), 400);
    assert_eq!(update.event.unwrap()["kind"], "news");
    assert_eq!(update.keys[1], "0");
    p.update("home", None, 20);
    assert_eq!(p.data["sources"]["home"]["last_success_at"], 10);
    assert!(p.changes(&json!({})).is_none());
}

async fn simulated_body(size: usize, mime: &'static str) -> Option<String> {
    // Close-delimited body forces the same streaming check as a server without Content-Length.
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let server = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        // Drain all headers so Windows closes gracefully rather than resetting the connection.
        for line in BufReader::new(&stream).lines() {
            if line.unwrap().is_empty() {
                break;
            }
        }
        write!(
            stream,
            "HTTP/1.1 200 OK\r\nContent-Type: {mime}\r\nConnection: close\r\n\r\n"
        )
        .unwrap();
        let _ = stream.write_all(&vec![b'a'; size]);
    });
    let response = Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(10))
        .build()
        .unwrap()
        .get(format!("http://{addr}/"))
        .send()
        .await
        .unwrap();
    let kind = if mime.starts_with("text/html") {
        Mime::Html
    } else {
        Mime::Json
    };
    let data = body(response, kind, MAX_BYTES).await;
    server.join().unwrap();
    data
}

#[tokio::test]
async fn bounded_public_response() {
    assert_eq!(
        simulated_body(MAX_BYTES, "text/html; charset=UTF-8")
            .await
            .unwrap()
            .len(),
        MAX_BYTES
    );
    assert!(
        simulated_body(MAX_BYTES + 1, "application/json")
            .await
            .is_none()
    );
    assert!(
        simulated_body(3, "application/octet-stream")
            .await
            .is_none()
    );
}

fn multi_fixture() -> Value {
    serde_json::from_str(include_str!("../../../../fixtures/radar-multisource.json")).unwrap()
}

fn enabled() -> Provider {
    Provider::new(&json!({"radar":{"enabled":true}}), path())
}

fn as_input(data: &Value) -> String {
    data.as_str()
        .map(str::to_owned)
        .unwrap_or_else(|| data.to_string())
}

fn sample(p: &mut Provider, fixture: &Value, id: &str) {
    p.update(id, Some(&as_input(&fixture[id])), 42);
    assert_eq!(p.data["source_meta"][id]["status"], "ok", "{id}");
}

#[test]
fn every_endpoint_is_fixed_and_only_three_legacy_sources_are_exposed() {
    let f = multi_fixture();
    let mut p = enabled();
    let mut groups = std::collections::HashSet::new();
    let meta = &p.data["source_meta"];
    assert_eq!(meta.as_object().unwrap().len(), 23);
    assert_eq!(p.data["sources"].as_object().unwrap().len(), 3);
    assert!(p.data["incidents"].as_array().unwrap().is_empty());
    assert_eq!(p.data["tracks"], json!([]));
    assert_eq!(p.data["service_status"]["codex"]["status"], "unknown");
    for s in SOURCES {
        let url = Url::parse(s.url).unwrap();
        assert_eq!(url.scheme(), "https");
        assert_eq!(url.host_str(), Some(s.domain));
        assert_eq!(meta[s.id]["operator_group"], s.operator_group);
        assert_eq!(meta[s.id]["status"], "unavailable");
        groups.insert(s.operator_group);
        assert!(parse(s.id, "<html>Unsupported</html>").is_none());
    }
    assert_eq!(groups.len(), 11);
    for s in SOURCES {
        sample(&mut p, &f, s.id);
    }
    assert_eq!(p.snapshot(), p.data);
    assert_eq!(p.data["status"], "ok");
    for key in ["reset_ledger", "news", "incidents"] {
        let stamp = if key == "incidents" {
            "started_at_epoch"
        } else {
            "published_at_epoch"
        };
        assert!(
            p.data[key]
                .as_array()
                .unwrap()
                .windows(2)
                .all(|w| w[0][stamp].as_i64() >= w[1][stamp].as_i64())
        );
    }
    for key in ["ratings", "speed"] {
        assert_eq!(p.data[key].as_array().unwrap().len(), 2);
        for entry in p.data[key].as_array().unwrap() {
            assert!(entry["source_name"].is_string());
        }
    }
    let ratings = &p.data["ratings"];
    assert_eq!(ratings[0]["metric"], "community_rating");
    assert_eq!(ratings[0]["scale"], 10.0);
    assert_eq!(ratings[1]["model"], "gemini-sample-high");
    assert_eq!(ratings[1]["metric"], "benchmark_iq");
    assert_eq!(ratings[1]["sample_count"], 60);
    assert_eq!(ratings[1]["scale"], 150.0);
    let speeds = &p.data["speed"];
    assert_eq!(speeds[0]["samples"], 2480);
    assert_eq!(speeds[0]["window"], "5m");
    assert_eq!(speeds[1]["window"], "24h");
    assert_eq!(speeds[1]["tokens_per_second"], 40.4);
    assert_eq!(speeds[1]["devices"], 14);
    assert_eq!(speeds[1]["provider"], "antigravity");
    assert!(p.changes(&json!({})).unwrap().event.is_none());
    p.update("speed", Some("{}"), 43);
    p.update("ratings", None, 44);
    assert_eq!(p.data["status"], "partial_failure");
    assert_eq!(p.data["source_meta"]["speed"]["stale"], true);
    assert_eq!(p.data["source_meta"]["tokrate_speed"]["stale"], false);
    assert_eq!(p.data["speed"].as_array().unwrap().len(), 2);
}

#[test]
fn ledger_metadata_completion_link_first_and_tracks_are_preserved() {
    let f = multi_fixture();
    let mut p = enabled();
    sample(&mut p, &f, "home");
    let ledger = &p.data["reset_ledger"];
    assert_eq!(
        ledger[0]["ledger_event"],
        "stationmaster:2026-12-29-direct-reset"
    );
    assert_eq!(ledger[0]["date_basis"], "ledger");
    assert_eq!(ledger[0]["confirmation"], "owner");
    assert_eq!(ledger[0]["ledger_kind"], "direct");
    assert_eq!(ledger[0]["url"], f["codex_reset"]["events"][0]["url"]);
    assert_eq!(ledger[0]["evidence_urls"].as_array().unwrap().len(), 2);
    assert_eq!(ledger[0]["evidence_urls"][0], ledger[0]["url"]);
    assert_eq!(ledger[1]["confirmation"], "official");
    assert_eq!(ledger[1]["verification"], "curated");
    assert_eq!(ledger[1]["kind"], "banked_reset");
    let tracks = &p.data["tracks"];
    assert_eq!(tracks[0]["id"], "codex:hard_reset");
    assert_eq!(tracks[0]["updated_at"], "2026-12-29 08:12");
    assert_eq!(tracks[0]["state"], "completed");
    assert_eq!(tracks[1]["state"], "in_progress");
    assert_eq!(tracks[1]["track"], "banked_reset");
    sample(&mut p, &f, "geminiradar_home");
    assert_eq!(p.data["news"][0]["title"], "模拟额度调整");
    assert_eq!(p.data["news"][0]["url"], "https://example.org/latest");
    assert!(
        parse(
            "geminiradar_home",
            "<!-- <script id='news-data'>{\"cards\":[]}</script> -->"
        )
        .is_none()
    );
}

#[test]
fn mirrors_of_one_post_are_one_origin_even_across_five_operators() {
    let f = multi_fixture();
    let mut p = enabled();
    for id in [
        "agyreset",
        "antigravity_resets",
        "nextreset_gemini",
        "reset_tracker",
        "geminiradar_ledger",
    ] {
        sample(&mut p, &f, id);
    }
    assert_eq!(p.data["reset_ledger"].as_array().unwrap().len(), 1);
    let row = &p.data["reset_ledger"][0];
    assert_eq!(row["reported_by"].as_array().unwrap().len(), 5);
    assert_eq!(row["independent_evidence_count"], 1);
    assert_eq!(row["phase"], "announced");
    assert_eq!(row["verification"], "curated");
    assert_eq!(row["primary_verified"], false);
    assert_eq!(row["evidence_urls"].as_array().unwrap().len(), 1);
}

#[test]
fn tracker_permalink_does_not_turn_a_repost_into_independent_evidence() {
    let mut f = multi_fixture();
    let mut p = enabled();
    f["reset_tracker"]["events"][0]["source"] = "https://reset-tracker.com/events/example".into();
    sample(&mut p, &f, "geminiradar_ledger");
    sample(&mut p, &f, "reset_tracker");
    let rows = p.data["reset_ledger"].as_array().unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["independent_evidence_count"], 1);
    assert_eq!(rows[0]["evidence_urls"].as_array().unwrap().len(), 2);
}

#[test]
fn observed_arrivals_merge_but_next_round_preview_remains_separate() {
    let f = multi_fixture();
    let mut p = enabled();
    for id in ["codex_reset", "home", "nextreset_codex"] {
        sample(&mut p, &f, id);
    }
    let ledger = p.data["reset_ledger"].as_array().unwrap();
    assert_eq!(ledger.len(), 3); // preview, arrival, previous card
    assert_eq!(ledger[0]["phase"], "scheduled");
    assert_eq!(ledger[0]["importance"], "normal");
    assert_eq!(ledger[1]["verification"], "corroborated");
    assert_eq!(ledger[1]["independent_evidence_count"], 3);
    assert_eq!(
        ledger[1]["reported_by"],
        json!(["home", "nextreset_codex", "codex_reset"])
    );
    assert_eq!(p.data["tracks"][0]["verification"], "corroborated");
    sample(&mut p, &f, "didcodexreset");
    assert_eq!(p.data["reset_ledger"][1]["independent_evidence_count"], 4);
}

#[test]
fn resetbell_removal_retracts_the_same_claim_and_prevents_mirror_alerts() {
    let f = multi_fixture();
    let mut p = enabled();
    sample(&mut p, &f, "resetbell_codex");
    sample(&mut p, &f, "resetbell_gemini");
    assert_eq!(p.data["reset_ledger"].as_array().unwrap().len(), 2);
    sample(&mut p, &f, "geminiradar_ledger");
    p.update(
        "resetbell_gemini",
        Some(r#"{"data":[{"id":"b","operation":"remove","version":2}]}"#),
        43,
    );
    let row = p.data["reset_ledger"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["provider"] == "antigravity")
        .unwrap();
    assert_eq!(row["phase"], "retracted");
    assert_eq!(row["verification"], "conflicted");
    assert_eq!(row["importance"], "normal");
    assert_eq!(row["reported_by"].as_array().unwrap().len(), 2);
}

#[test]
fn same_batch_resetbell_retraction_blocks_an_otherwise_alertable_mirror() {
    let f = multi_fixture();
    let add = &f["resetbell_gemini"]["data"][0];
    for op in ["remove", "retract"] {
        let remove = json!({"id":"b","operation":op,"version":2});
        for data in [json!([add, remove]), json!([remove, add])] {
            let mut p = enabled();
            p.update(
                "geminiradar_ledger",
                Some(r#"{"schema":"gemini-reset-ledger-view/1","events":[]}"#),
                1,
            );
            p.accept(p.changes(&json!({})).unwrap());
            sample(&mut p, &f, "geminiradar_ledger");
            assert!(p.changes(&json!({})).unwrap().event.is_some());
            p.update(
                "resetbell_gemini",
                Some(&json!({"data":data}).to_string()),
                43,
            );
            let ledger = p.data["reset_ledger"].as_array().unwrap();
            assert_eq!(ledger.len(), 1);
            assert_eq!(ledger[0]["phase"], "retracted");
            assert_eq!(ledger[0]["verification"], "conflicted");
            assert_eq!(ledger[0]["importance"], "normal");
            assert_eq!(
                ledger[0]["reported_by"],
                json!(["geminiradar_ledger", "resetbell_gemini"])
            );
            assert!(p.changes(&json!({})).unwrap().event.is_none());
        }
    }
}

#[test]
fn official_status_uses_joined_components_and_exact_product_ids() {
    let f = multi_fixture();
    let mut p = enabled();
    sample(&mut p, &f, "openai_summary");
    assert_eq!(p.data["service_status"]["codex"]["status"], "operational");
    sample(&mut p, &f, "openai_incidents");
    assert_eq!(p.data["incidents"].as_array().unwrap().len(), 1);
    sample(&mut p, &f, "openai_atom");
    assert_eq!(p.data["incidents"].as_array().unwrap().len(), 2);
    let joined = &p.data["incidents"][1];
    assert_eq!(
        joined["url"],
        "https://status.openai.com/incidents/sample-a"
    );
    assert_eq!(
        joined["reported_by"],
        json!(["openai_incidents", "openai_atom"])
    );
    assert_eq!(joined["impact"], "major");
    assert_eq!(p.data["service_status"]["codex"]["active_incidents"], 2);
    for id in [
        "google_cloud_incidents",
        "google_workspace_incidents",
        "antigravity_blog",
        "antigravity_releases",
    ] {
        sample(&mut p, &f, id);
    }
    let incidents = p.data["incidents"].as_array().unwrap();
    assert_eq!(incidents.len(), 4);
    assert!(
        incidents
            .iter()
            .any(|r| r["product"] == "antigravity_enterprise" && r["active"] == true)
    );
    assert!(
        incidents
            .iter()
            .any(|r| r["product"] == "gemini_app" && r["active"] == false)
    );
    assert_eq!(
        p.data["service_status"]["antigravity"]["active_incidents"],
        1
    );
    let news = p.data["news"].as_array().unwrap();
    assert_eq!(news.len(), 3);
    assert!(
        news.iter()
            .all(|v| v["verification"] == "official" && v["title"] != "Example Examples")
    );
    assert!(
        news.iter()
            .any(|v| v["kind"] == "release" && v["importance"] == "normal")
    );
}

#[test]
fn first_atom_sync_does_not_alert_on_preexisting_component_history() {
    let mut f = multi_fixture();
    let mut p = enabled();
    sample(&mut p, &f, "openai_incidents");
    p.update("openai_atom", None, 42);
    p.accept(p.changes(&json!({})).unwrap());
    sample(&mut p, &f, "openai_atom");
    assert_eq!(p.data["incidents"].as_array().unwrap().len(), 2);
    let baseline = p.changes(&json!({})).unwrap();
    assert!(baseline.event.is_none());
    p.accept(baseline);
    f["openai_atom"] = f["openai_atom"]
        .as_str()
        .unwrap()
        .replace("sample-a", "sample-new")
        .into();
    sample(&mut p, &f, "openai_atom");
    assert_eq!(
        p.changes(&json!({})).unwrap().event.unwrap()["kind"],
        "news"
    );
}

#[test]
fn oembed_checks_author_exact_id_text_and_rejects_fakes() {
    use verify::{Post, Verdict};
    let f = multi_fixture();
    let url = f["nextreset_gemini"]["data"][0]["sourceUrl"]
        .as_str()
        .unwrap();
    let post = Post::parse(url).unwrap();
    let mut raw = json!({"author_name":"Sample","author_url":"https://twitter.com/_MOHANSOLO",
        "url":url,"html":"<blockquote><p>We are resetting all Gemini quotas.</p></blockquote>"});
    let mut p = enabled();
    p.update(
        "nextreset_gemini",
        Some(r#"{"product":"google_gemini","data":[]}"#),
        1,
    );
    p.accept(p.changes(&json!({})).unwrap());
    sample(&mut p, &f, "nextreset_gemini");
    let mut cache = verify::Cache::new();
    for status in [429, 500, 503] {
        assert_eq!(post.validate(status, ""), Verdict::Unavailable);
    }
    assert_eq!(post.validate(200, &" ".repeat(65537)), Verdict::Unavailable);
    assert!(p.changes(&json!({})).unwrap().event.is_none());
    cache.insert(post.clone(), post.validate(200, &raw.to_string()));
    p.data = p.cache.snapshot(&cache);
    assert_eq!(p.data["reset_ledger"][0]["primary_verified"], true);
    assert_eq!(p.data["reset_ledger"][0]["verification"], "official");
    let event = p.changes(&json!({})).unwrap().event.unwrap();
    assert_eq!(event["priority"], 4);
    assert!(event["title"].as_str().unwrap().contains("原帖已验"));
    raw["html"] = "<p>Welcome to a new version.</p>".into();
    cache.insert(post.clone(), post.validate(200, &raw.to_string()));
    p.data = p.cache.snapshot(&cache);
    assert_eq!(p.data["reset_ledger"][0]["verification"], "community");
    assert!(p.changes(&json!({})).unwrap().event.is_none());
    raw["author_url"] = "https://x.com/fake".into();
    assert_eq!(post.validate(200, &raw.to_string()), Verdict::Invalid);
    raw["author_url"] = "https://x.com/_mohansolo".into();
    raw["url"] = format!("{url}9").into();
    assert_eq!(post.validate(200, &raw.to_string()), Verdict::Invalid);
    cache.insert(post.clone(), post.validate(404, ""));
    sample(&mut p, &f, "geminiradar_ledger");
    p.data = p.cache.snapshot(&cache);
    assert_eq!(p.data["reset_ledger"], json!([]));
    assert!(p.changes(&json!({})).unwrap().event.is_none());
    for u in [
        "https://x.com/unlisted/status/1000000000000000001",
        "https://x.com/openai/status/20261228234100",
        "https://x.com/openai/status/12345678901234567890123",
        "https://x.com/openai/status/123456789012345z",
    ] {
        assert!(Post::parse(u).unwrap().provider().is_none());
    }
    assert!(Post::parse("https://x.com.example.org/openai/status/1000000000000000001").is_none());
}

#[test]
fn newest_six_uncached_ids_only_and_no_unsafe_external_links() {
    let news: Vec<_> = (0..12)
        .map(|i| {
            json!({"title":"quota reset","published_at_epoch":i,
        "url":format!("https://x.com/openai/status/{}",1000000000000000_i64+i)})
        })
        .collect();
    let data = json!({"home":{"news":news}});
    let mut cache = verify::Cache::new();
    let newest = verify::candidates(&data, &cache);
    assert_eq!(newest.len(), 6);
    assert_eq!(newest[0].id, "1000000000000011");
    for post in newest {
        cache.insert(post, verify::Verdict::Invalid);
    }
    assert_eq!(verify::candidates(&data, &cache)[0].id, "1000000000000005");
    for bad in [
        "http://example.org",
        "https://account@example.org",
        "file:///sample",
        "//example.org",
        "javascript:example",
    ] {
        assert!(safe_url(bad).is_none());
    }
    assert!(safe_url(&format!("https://example.org/{}", "x".repeat(2030))).is_none());
    assert!(safe_url("abc中文链接测试").is_none());
    assert_eq!(
        safe_url("https://example.org/重置?ref=1#尾").unwrap(),
        "https://example.org/%E9%87%8D%E7%BD%AE"
    );
    assert!(
        parse(
            "ratings",
            r#"{"models":[{"id":"x","average":1e999,"count":1}]}"#
        )
        .is_none()
    );
    assert!(parse("speed", "[]").is_none());
    assert!(!Mime::Json.accepts("text/html"));
    assert!(!Mime::Html.accepts("application/json"));
    assert!(!Mime::Atom.accepts("application/rss+xml"));
}

#[test]
fn independent_baselines_and_stable_alerts_survive_home_failure_and_restart() {
    let f = multi_fixture();
    let config = json!({"radar":{"enabled":true}});
    for (id, empty, expected) in [
        (
            "geminiradar_ledger",
            r#"{"schema":"gemini-reset-ledger-view/1","events":[]}"#,
            "reset_ledger",
        ),
        (
            "nextreset_codex",
            r#"{"schemaVersion":"1.0","events":[]}"#,
            "reset_ledger",
        ),
        ("openai_incidents", r#"{"incidents":[]}"#, "news"),
        ("google_cloud_incidents", "[]", "news"),
    ] {
        let mut p = enabled();
        p.update("home", None, 1);
        p.update(id, Some(empty), 2);
        let first = p.changes(&config).unwrap();
        assert!(first.event.is_none());
        p.accept(first);
        sample(&mut p, &f, id);
        let update = p.changes(&config).unwrap();
        let event = update.event.as_ref().unwrap();
        assert_eq!(event["kind"], expected, "{id}");
        assert_eq!(event["provider"], "radar");
        assert_eq!(event["priority"], 4);
        assert!(event["title"].as_str().unwrap().contains("Radar"));
        if id == "geminiradar_ledger" {
            let wire: Value =
                serde_json::from_str(include_str!("../../../../fixtures/radar-notification.json"))
                    .unwrap();
            assert_eq!(event, &wire["event"]);
        }
        assert_eq!(p.data["sources"]["home"]["status"], "error");
        assert_eq!(p.data["updated_at"], 42);
        assert_eq!(
            p.changes(&config).unwrap().event.unwrap()["event_id"],
            event["event_id"]
        );
        p.accept(update);
        let mut after = Provider::new(&config, p.path.clone());
        sample(&mut after, &f, id);
        assert!(after.changes(&config).unwrap().event.is_none());
        sample(&mut after, &f, "home");
        assert!(after.changes(&config).unwrap().event.is_none());
    }
}

#[test]
fn upgrade_does_not_flood_and_recovers_a_failed_source_without_losing_another() {
    let f = multi_fixture();
    let file = path();
    atomic_json(&file, &json!(["old-home-fingerprint"])).unwrap();
    let mut p = Provider::new(&json!({"radar":{"enabled":true}}), file);
    for id in ["geminiradar_ledger", "nextreset_codex", "openai_incidents"] {
        sample(&mut p, &f, id);
    }
    let first = p.changes(&json!({})).unwrap();
    assert!(first.event.is_none());
    p.accept(first);
    let original = p.data["reset_ledger"].clone();
    p.update("geminiradar_ledger", Some("{}"), 43);
    assert_eq!(p.data["reset_ledger"], original);
    assert_eq!(
        p.data["source_meta"]["geminiradar_ledger"]["last_success_at"],
        42
    );
    p.update(
        "nextreset_codex",
        Some(r#"{"schemaVersion":"1.0","events":[]}"#),
        44,
    );
    assert_eq!(p.data["reset_ledger"].as_array().unwrap().len(), 1);
    assert_eq!(p.data["reset_ledger"][0]["provider"], "antigravity");
    sample(&mut p, &f, "geminiradar_ledger");
    assert!(p.changes(&json!({})).unwrap().event.is_none());
}

#[test]
fn negative_language_releases_and_example_blog_posts_do_not_alert() {
    let mut p = enabled();
    let f = multi_fixture();
    p.update("home", Some("<section id=reset-ledger></section>"), 1);
    p.accept(p.changes(&json!({})).unwrap());
    let mut html = String::new();
    for title in [
        "Missing holiday reset",
        "When will Codex reset?",
        "Fixed quota display bug",
        "quota_bucket",
        "No reset credit",
        "Request a quota reset",
        "额度重置倒计时",
        "未收到重置卡",
        "没收到发卡",
        "什么时候重置额度",
    ] {
        html.push_str(&format!(
            "<li data-ledger-event><b class=qr-ledger-title>{title}</b></li>"
        ));
        assert_eq!(
            classify_radar_importance("news", &json!({"title":title,"importance":"high"})),
            "normal"
        );
    }
    p.update("home", Some(&html), 2);
    sample(&mut p, &f, "antigravity_releases");
    assert!(
        p.data["reset_ledger"]
            .as_array()
            .unwrap()
            .iter()
            .all(|row| row["importance"] == "normal")
    );
    assert_eq!(p.data["news"][0]["importance"], "normal");
    assert!(p.changes(&json!({})).unwrap().event.is_none());
    for categories in [
        "<category>Product</category><category>Examples</category>",
        "<category>Examples</category><category>Model</category>",
    ] {
        let xml = format!("<rss><channel><item>{categories}</item></channel></rss>");
        assert_eq!(parse("antigravity_blog", &xml).unwrap()["news"], json!([]));
    }
}

#[test]
fn final_budget_preserves_active_incidents_tracks_and_newest_resets() {
    let mut p = enabled();
    let f = multi_fixture();
    for id in [
        "home",
        "google_cloud_incidents",
        "google_workspace_incidents",
        "speed",
        "ratings",
    ] {
        sample(&mut p, &f, id);
    }
    let active = p.data["incidents"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["active"] == true)
        .unwrap()
        .clone();
    let large = json!({"title":"中\"文".repeat(800),"summary":"\n".repeat(640)});
    p.data["news"] = json!(vec![large.clone(); 120]);
    let view = p.snapshot();
    assert!(serde_json::to_vec(&view).unwrap().len() <= aggregate::BUDGET);
    assert!(view["news"].as_array().unwrap().len() < 120);
    assert_eq!(view["ratings"], p.data["ratings"]);
    assert_eq!(view["speed"], p.data["speed"]);
    p.data["reset_ledger"]
        .as_array_mut()
        .unwrap()
        .extend(vec![large; 100]);
    let view = p.snapshot();
    assert!(serde_json::to_vec(&view).unwrap().len() <= aggregate::BUDGET);
    assert_eq!(view["news"], json!([]));
    assert_eq!(view["speed"], json!([]));
    assert_eq!(view["ratings"], json!([]));
    assert_eq!(view["incidents"], json!([active]));
    assert_eq!(view["tracks"], p.data["tracks"]);
    assert_eq!(view["reset_ledger"][0], p.data["reset_ledger"][0]);
    // A feed of only active incidents requires the last-resort pass.
    let incident = json!({"active":true, "summary":"摘要".repeat(300), "title":"大".repeat(200)});
    p.data["incidents"] = json!(vec![incident; 1024]);
    let view = p.snapshot();
    assert!(serde_json::to_vec(&view).unwrap().len() <= aggregate::BUDGET);
    assert_eq!(view["incidents"][0]["summary"], "");
    assert_eq!(view["tracks"], p.data["tracks"]);
    assert_eq!(view["reset_ledger"][0], p.data["reset_ledger"][0]);
}

#[test]
fn late_aggregation_retains_history_but_cannot_claim_live_health() {
    let mut p = enabled();
    let f = multi_fixture();
    for id in ["openai_summary", "google_cloud_incidents"] {
        sample(&mut p, &f, id);
    }
    assert_eq!(p.data["service_status"]["codex"]["status"], "operational");
    let history = p.data["incidents"].clone();
    p.aggregation_failed();
    assert_eq!(p.data["incidents"], history);
    assert_eq!(p.data["source_meta"]["openai_summary"]["stale"], true);
    assert_eq!(p.data["service_status"]["codex"]["status"], "unknown");
    let google = &p.data["service_status"]["antigravity"];
    assert_eq!(google["status"], "unknown");
    assert_eq!(google["active_incidents"], 1);
    assert_eq!(google["observed_at"], 42);
    assert!(p.changes(&json!({})).is_none());
}

#[tokio::test]
async fn concurrency_and_deadline_bound_the_entire_batch() {
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering::SeqCst},
    };
    let current = Arc::new(AtomicUsize::new(0));
    let max = Arc::new(AtomicUsize::new(0));
    let jobs = (0..23).map(|i| {
        let (current, max) = (current.clone(), max.clone());
        async move {
            max.fetch_max(current.fetch_add(1, SeqCst) + 1, SeqCst);
            tokio::task::yield_now().await;
            current.fetch_sub(1, SeqCst);
            i
        }
    });
    assert_eq!(
        bounded(jobs, Instant::now() + Duration::from_secs(2))
            .await
            .len(),
        23
    );
    assert_eq!(max.load(SeqCst), 4);
    let pending = (0..10).map(|_| std::future::pending::<()>());
    assert!(
        bounded(pending, Instant::now() + Duration::from_millis(10))
            .await
            .is_empty()
    );
}

#[test]
fn notified_receipt_matches_the_original_when_two_posts_arrive_together() {
    let mut f = multi_fixture();
    f["nextreset_codex"]["events"][0]["evidence"] = json!([]);
    let original = &f["codex_reset"]["events"][0];
    let mut newer = original.clone();
    newer["id"] = "new-round".into();
    newer["url"] = "https://x.com/thsottiaux/status/1000000000000000009".into();
    newer["observed_at"] = "2026-12-29T03:00:00Z".into();
    let config = json!({"radar":{"enabled":true}});
    let baseline = || {
        let mut p = enabled();
        p.update("codex_reset", Some(r#"{"events":[]}"#), 1);
        p.update(
            "nextreset_codex",
            Some(r#"{"schemaVersion":"1.0","events":[]}"#),
            1,
        );
        p.accept(p.changes(&config).unwrap());
        p
    };
    let mut control = baseline();
    control.update(
        "codex_reset",
        Some(&json!({"events":[newer]}).to_string()),
        43,
    );
    let expected = control.changes(&config).unwrap().event.unwrap();
    for events in [json!([original, newer]), json!([newer, original])] {
        let mut p = baseline();
        sample(&mut p, &f, "nextreset_codex");
        let receipt = p.changes(&config).unwrap();
        assert!(receipt.event.is_some());
        p.accept(receipt);
        p.update(
            "codex_reset",
            Some(&json!({"events":events}).to_string()),
            43,
        );
        let update = p.changes(&config).unwrap();
        assert_eq!(update.event.as_ref(), Some(&expected));
        assert_eq!(p.data["reset_ledger"][0]["url"], newer["url"]);
        assert_eq!(
            p.data["reset_ledger"][1]["reported_by"],
            json!(["nextreset_codex", "codex_reset"])
        );
        p.accept(update);
        assert!(p.changes(&config).unwrap().event.is_none());
    }
}

#[test]
fn unlinked_receipt_and_later_primary_share_a_notification_but_distinct_posts_do_not() {
    let f = multi_fixture();
    let config = json!({"radar":{"enabled":true}});
    let baseline = r#"{"events":[]}"#;
    let mut p = enabled();
    p.update("codex_reset", Some(baseline), 1);
    p.update(
        "nextreset_codex",
        Some(r#"{"schemaVersion":"1.0","events":[]}"#),
        1,
    );
    p.accept(p.changes(&config).unwrap());
    sample(&mut p, &f, "nextreset_codex");
    let receipt = p.changes(&config).unwrap();
    assert_eq!(receipt.event.as_ref().unwrap()["kind"], "reset_ledger");
    p.accept(receipt);
    sample(&mut p, &f, "codex_reset");
    let linked = p.changes(&config).unwrap();
    assert!(linked.event.is_none());
    p.accept(linked);
    let mut restarted = Provider::new(&config, p.path.clone());
    sample(&mut restarted, &f, "nextreset_codex");
    assert!(restarted.changes(&config).unwrap().event.is_none());

    let mut p = enabled();
    p.update("codex_reset", Some(baseline), 1);
    p.accept(p.changes(&config).unwrap());
    sample(&mut p, &f, "codex_reset");
    let first = p.changes(&config).unwrap();
    let id = first.event.as_ref().unwrap()["event_id"].clone();
    p.accept(first);
    let mut two = f["codex_reset"].clone();
    let mut second = two["events"][0].clone();
    second["url"] = "https://x.com/thsottiaux/status/1000000000000000009".into();
    two["events"].as_array_mut().unwrap().push(second);
    p.update("codex_reset", Some(&two.to_string()), 45);
    let rows = p.data["reset_ledger"].as_array().unwrap();
    assert_eq!(rows.len(), 2);
    assert_ne!(rows[0]["id"], rows[1]["id"]);
    let later = p.changes(&config).unwrap().event.unwrap();
    assert_ne!(id, later["event_id"]);
    assert_eq!(later["kind"], "reset_ledger");

    // A receipt without a post must not bridge two distinct posts, even
    // when that receipt was the first notification before a restart.
    restarted.update("codex_reset", Some(&two.to_string()), 46);
    let arrivals = restarted.data["reset_ledger"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|row| row["phase"] != "scheduled")
        .count();
    assert_eq!(arrivals, 2);
    let update = restarted.changes(&config).unwrap();
    assert_eq!(update.event, Some(later));
    restarted.accept(update);
    assert!(restarted.changes(&config).unwrap().event.is_none());
}

#[test]
fn short_or_reassigned_post_ids_cannot_lend_authority_to_another_handle() {
    let f = multi_fixture();
    let mut p = enabled();
    sample(&mut p, &f, "geminiradar_ledger");
    let original = p.data["reset_ledger"][0]["url"].as_str().unwrap();
    let post = verify::Post::parse(original).unwrap();
    let mut cache = verify::Cache::new();
    cache.insert(
        post.clone(),
        verify::Verdict::Verified {
            handle: "other".into(),
            author: "Sample".into(),
            snippet: "Reset complete".into(),
        },
    );
    assert_eq!(p.cache.snapshot(&cache)["reset_ledger"], json!([]));
    assert!(verify::candidates(&p.cache.data, &cache).is_empty());
    let fake = as_input(&f["geminiradar_ledger"]).replace(&post.id, "20261228234100");
    p.update("geminiradar_ledger", Some(&fake), 43);
    assert_eq!(p.data["reset_ledger"], json!([]));
    assert!(verify::candidates(&p.cache.data, &verify::Cache::new()).is_empty());
}

#[test]
fn upgrade_seeds_previously_omitted_home_records_and_only_alerts_new_ones() {
    let file = path();
    atomic_json(&file, &json!(["previous-fingerprint"])).unwrap();
    let mut p = Provider::new(&json!({"radar":{"enabled":true}}), file);
    let html = "<li data-ledger-event='old' data-ledger-kind='card'><time datetime='2026-10-01'></time>\
        <b class=qr-confirm-official>站方登记</b><div class=qr-ledger-body><p>补偿重置卡</p></div></li>";
    p.update("home", Some(html), 1);
    assert_eq!(p.data["reset_ledger"].as_array().unwrap().len(), 1);
    let migration = p.changes(&json!({})).unwrap();
    assert!(migration.event.is_none());
    p.accept(migration);
    p.update(
        "home",
        Some(&format!(
            "{html}<li data-news-entry><b class=news-title>服务异常</b></li>"
        )),
        2,
    );
    assert_eq!(
        p.changes(&json!({})).unwrap().event.unwrap()["kind"],
        "news"
    );
}

#[test]
fn beijing_midnight_windows_and_single_operator_repeats_do_not_inflate_evidence() {
    for (banked, hours) in [(false, 6), (true, 12)] {
        let t = epoch("2026-12-28T15:30:00Z").unwrap();
        for seconds in [hours * 3600, hours * 3600 + 1] {
            let mut p = enabled();
            let mut f = multi_fixture();
            let row = &mut f["codex_reset"]["events"][0];
            row["observed_at"] = "2026-12-28T15:30:00Z".into();
            row["banked_grant"] = banked.into();
            let duplicate = row.clone();
            f["codex_reset"]["events"]
                .as_array_mut()
                .unwrap()
                .push(duplicate);
            let later = chrono::DateTime::from_timestamp(t + seconds, 0)
                .unwrap()
                .to_rfc3339();
            let manual = &mut f["didcodexreset"]["data"]["items"][0];
            manual["resetType"] = if banked { "banked" } else { "global" }.into();
            manual["effectiveAt"] = later.clone().into();
            manual["completedAt"] = later.into();
            sample(&mut p, &f, "codex_reset");
            assert_eq!(p.data["reset_ledger"][0]["independent_evidence_count"], 1);
            sample(&mut p, &f, "didcodexreset");
            let within = seconds == hours * 3600;
            assert_eq!(
                p.data["reset_ledger"].as_array().unwrap().len(),
                if within { 1 } else { 2 }
            );
            assert_eq!(
                p.data["reset_ledger"][0]["independent_evidence_count"],
                if within { 2 } else { 1 }
            );
        }
    }
}

#[test]
fn stale_home_track_yields_to_newer_observation() {
    let mut f = multi_fixture();
    let mut p = enabled();
    sample(&mut p, &f, "home");
    p.update("home", None, 43);
    let newer = "2026-12-30T03:00:00Z";
    let reset = &mut f["codex_reset"]["events"][0];
    reset["observed_at"] = newer.into();
    reset["url"] = "https://example.org/new-observation".into();
    p.update("codex_reset", Some(&f["codex_reset"].to_string()), 44);
    assert_eq!(p.data["tracks"][0]["updated_at"], "2026-12-30 11:00");
    assert_eq!(p.data["tracks"][0]["reported_by"], json!(["codex_reset"]));
}
