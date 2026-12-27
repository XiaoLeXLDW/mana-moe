use super::*;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;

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
    let mut p = Provider::new(&json!({"radar":{"enabled":true}}), path());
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
    let mut a = Provider::new(&config, baseline.clone());
    let mut b = Provider::new(&config, baseline.clone());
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
    for (source, _) in SOURCES {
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
    let mut p = Provider::new(&json!({"radar":{"enabled":true}}), path());
    assert_eq!(p.snapshot(), fixtures["initial"]);
    for (i, case) in fixtures["polls"].as_array().unwrap().iter().enumerate() {
        for (j, (name, _)) in SOURCES.iter().enumerate() {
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
        let mut p = Provider::new(&json!({"radar":{"enabled":true}}), path.clone());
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
fn limits_and_deduplication() {
    let mut p = Provider::new(&json!({"radar":{"enabled":true}}), path());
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
    let data = body(response).await;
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
