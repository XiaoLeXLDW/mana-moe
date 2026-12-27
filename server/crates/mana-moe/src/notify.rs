use anyhow::{Result, ensure};
use mana_core::notify::EventLog;
use reqwest::{Client, Request, Url, redirect};
use serde_json::Value;
use std::{path::PathBuf, sync::Mutex, time::Duration};

pub struct Notifier {
    log: Mutex<EventLog>,
    // Serialize sends and fallback decisions without holding the history lock
    // during a network request. Snapshot and heartbeat stay available.
    writer: tokio::sync::Mutex<()>,
}

impl Notifier {
    pub fn new(path: PathBuf) -> Self {
        Self {
            log: Mutex::new(EventLog::new(path)),
            writer: tokio::sync::Mutex::new(()),
        }
    }

    pub fn last_delivery_at(&self) -> Option<i64> {
        self.log.lock().unwrap().last_delivery_at
    }

    pub fn last_error(&self) -> Option<&'static str> {
        self.log.lock().unwrap().last_error
    }

    pub fn events(&self, since: i64, limit: usize) -> Vec<Value> {
        self.log.lock().unwrap().events(since, limit)
    }

    pub fn heartbeat(&self, client: &str, now: i64) {
        self.log.lock().unwrap().heartbeat(client, now)
    }

    pub fn mark_fcm_ready(&self, ready: bool, now: i64) {
        self.log.lock().unwrap().mark_fcm_ready(ready, now)
    }

    /// Persist the full batch before waiting for another writer or the network.
    /// Return the newly appended items only. Explicit event ids are idempotent.
    pub fn persist(&self, events: &[Value], time: i64) -> Result<Vec<Value>> {
        let mut log = self.log.lock().unwrap();
        let mut items = Vec::with_capacity(events.len());
        let mut error = None;
        for event in events {
            if event["event_id"]
                .as_str()
                .and_then(|id| log.find(id))
                .is_some()
            {
                continue;
            }
            match log.append(event, time) {
                Ok(item) => items.push(item),
                Err(e) => error = Some(e),
            }
        }
        if let Some(e) = error {
            return Err(e.into());
        }
        Ok(items)
    }

    pub async fn record(
        &self,
        app: &crate::App,
        event: &Value,
        channel: &str,
        time: i64,
    ) -> Result<Value> {
        let mut batch = self.persist(std::slice::from_ref(event), time)?;
        let Some(mut item) = batch.pop() else {
            return self
                .log
                .lock()
                .unwrap()
                .find(event["event_id"].as_str().unwrap())
                .cloned()
                .ok_or_else(|| anyhow::anyhow!("event expired"));
        };
        if matches!(channel, "both" | "ntfy") {
            let sent = self
                .deliver(app, item["event_id"].as_str().unwrap(), false)
                .await?;
            item["delivered_ntfy"] = sent.into();
        }
        Ok(item)
    }

    pub async fn deliver_batch(&self, app: &crate::App, items: &[Value]) -> Result<()> {
        let mut result = Ok(());
        for item in items {
            if let Err(e) = self
                .deliver(app, item["event_id"].as_str().unwrap(), false)
                .await
            {
                result = Err(e);
            }
        }
        result
    }

    pub async fn deliver_ntfy_fallback(&self, app: &crate::App, event_id: &str) -> Result<bool> {
        self.deliver(app, event_id, true).await
    }

    async fn deliver(&self, app: &crate::App, event_id: &str, fcm_failed: bool) -> Result<bool> {
        let _writer = self.writer.lock().await;
        // A queued send may have waited through a config change or FCM fallback.
        let config = app.config();
        let now = crate::now();
        let item = {
            let log = self.log.lock().unwrap();
            let Some(item) = log.find(event_id) else {
                return Ok(false);
            };
            if !log.should_send(&config, item, now, fcm_failed) {
                return Ok(false);
            }
            item.clone()
        };
        // reqwest errors may contain the topic URL. Never expose them.
        let sent = send_ntfy(&config["ntfy"], &item).await.is_ok();
        self.log
            .lock()
            .unwrap()
            .delivery_result(event_id, now, sent)?;
        // A deliberate skip is complete. A failed fallback should be retried
        // while the relay still has the original failed event.
        ensure!(sent || !fcm_failed, "ntfy fallback failed");
        Ok(sent)
    }
}

fn request(client: &Client, ntfy: &Value, item: &Value) -> Result<Request> {
    let base = ntfy["server_url"].as_str().unwrap_or("https://ntfy.sh");
    let mut url = Url::parse(base.trim_end_matches('/'))?;
    ensure!(
        url.scheme() == "https"
            && url.host().is_some()
            && url.query().is_none()
            && url.fragment().is_none()
            && url.username().is_empty()
            && url.password().is_none()
    );
    let topic = ntfy["topic"].as_str().unwrap_or("");
    ensure!(!matches!(topic, "" | "." | ".."));
    url.path_segments_mut()
        .map_err(|_| anyhow::anyhow!("invalid ntfy URL"))?
        .pop_if_empty()
        .push(topic);
    let mut builder = client
        .post(url)
        .header(
            "Priority",
            item["priority"].as_i64().unwrap_or(3).to_string(),
        )
        .header("Content-Type", "text/plain; charset=utf-8");
    if let Some(token) = ntfy["token"].as_str().filter(|t| !t.is_empty()) {
        builder = builder.bearer_auth(token);
    }
    let message = item["message"].as_str().unwrap_or("");
    let title = item["title"].as_str().unwrap_or("");
    if title.is_empty() {
        builder = builder.body(message.to_owned());
    } else {
        let ascii: String = title.chars().filter(char::is_ascii).collect();
        builder = builder
            .header("Title", if ascii.is_empty() { "Mana Moe" } else { &ascii })
            .body(format!("{title}\n{message}").trim().to_owned());
    }
    Ok(builder.build()?)
}

pub async fn send_ntfy(ntfy: &Value, item: &Value) -> Result<()> {
    let client = Client::builder()
        .https_only(true)
        .redirect(redirect::Policy::none())
        .timeout(Duration::from_secs(5))
        .build()?;
    let response = client.execute(request(&client, ntfy, item)?).await?;
    ensure!(response.status().is_success());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn https_utf8_body_ascii_header_and_one_path_segment() {
        let client = Client::new();
        let item = json!({"priority":5,"title":"额度","message":"告警"});
        let mut conf = json!({"topic":"foo/bar","token":"synthetic","server_url":"https://example.invalid/ntfy/"});
        let req = request(&client, &conf, &item).unwrap();
        assert_eq!(req.url().path(), "/ntfy/foo%2Fbar");
        assert_eq!(req.headers()["priority"], "5");
        assert_eq!(req.headers()["title"], "Mana Moe");
        assert_eq!(req.headers()["authorization"], "Bearer synthetic");
        assert_eq!(
            req.body().unwrap().as_bytes().unwrap(),
            "额度\n告警".as_bytes()
        );
        conf["server_url"] = "http://example.invalid".into();
        assert!(request(&client, &conf, &item).is_err());
    }

    #[tokio::test]
    async fn queued_batch_is_durable_before_first_send_and_observes_disabled_mode() -> Result<()> {
        let dir = std::env::temp_dir().join(format!("mana-batch-{}", getrandom::u64().unwrap()));
        let config =
            json!({"ntfy":{"mode":"always","server_url":"http://example.invalid","topic":"demo"}});
        let app = crate::App::new(config, dir.clone());
        let sample = |remaining| {
            json!({"source":"manual","buckets":[
                {"bucket_id":"first","remaining_percent":remaining},
                {"bucket_id":"second","remaining_percent":remaining}
            ]})
        };
        app.ingest(&sample(90)).await?;
        let guard = app.notifier.writer.lock().await;
        let drop_sample = sample(60);
        let ingest = app.ingest(&drop_sample);
        tokio::pin!(ingest);
        tokio::select! {
            biased;
            _ = &mut ingest => panic!("batch did not wait for the writer"),
            _ = std::future::ready(()) => (),
        }
        let stored = EventLog::new(dir.join("events.json")).events(0, 10);
        assert_eq!(stored.len(), 2);
        let id = stored[0]["event_id"].as_str().unwrap();
        let fallback = app.notifier.deliver_ntfy_fallback(&app, id);
        tokio::pin!(fallback);
        tokio::select! {
            biased;
            _ = &mut fallback => panic!("fallback did not wait for the writer"),
            _ = std::future::ready(()) => (),
        }
        app.patch(&json!({"ntfy":{"mode":"off"}}))?;
        drop(guard);
        let (recorded, sent) = tokio::join!(ingest, fallback);
        recorded?;
        assert!(!sent?);
        assert!(app.notifier.last_error().is_none());
        Ok(())
    }

    #[tokio::test]
    async fn delivery_error_is_generic_and_supplied_ids_are_idempotent() {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../../.local/tests")
            .join(format!("notify-{}", getrandom::u64().unwrap()))
            .join("events.json");
        let config =
            json!({"ntfy":{"mode":"always","server_url":"http://example.invalid","topic":"demo"}});
        let app = crate::App::new(config, path.parent().unwrap().to_owned());
        let notifier = &app.notifier;
        let event = json!({"event_id":"evt_demo"});
        let item = notifier.record(&app, &event, "both", 1000).await.unwrap();
        assert_eq!(item["delivered_ntfy"], false);
        assert_eq!(notifier.last_error(), Some("ntfy delivery failed"));
        assert_eq!(
            notifier.record(&app, &event, "both", 1001).await.unwrap(),
            item
        );
        assert_eq!(notifier.events(0, 200).len(), 1);
        assert!(
            !notifier
                .deliver_ntfy_fallback(&app, "missing")
                .await
                .unwrap()
        );
    }
}
