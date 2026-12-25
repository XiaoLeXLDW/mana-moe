use super::*;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;

fn fixtures() -> Value {
    serde_json::from_str(include_str!("../../../../fixtures/radar.json")).unwrap()
}

fn path() -> PathBuf {
    std::env::temp_dir().join(format!("mana-radar-{}.json", getrandom::u64().unwrap()))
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
            assert_eq!(json!(update.event), case["event"]);
            p.accept(update);
            let mut keys = p.seen.unwrap();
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
    p.seen = Some((0..400).map(|i| i.to_string()).collect());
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
