use crate::notify::Notifier;
use anyhow::{Result, anyhow, ensure};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use mana_core::{
    agy, atomic_json, codex,
    config::{safe_settings, validate_settings},
    radar, read_json,
    rules::QuotaRules,
};
use serde_json::{Value, json};
use std::{
    collections::VecDeque,
    path::PathBuf,
    sync::{Arc, Mutex},
    time::Instant,
};
use subtle::ConstantTimeEq;

pub fn now() -> i64 {
    chrono::Utc::now().timestamp()
}

#[cfg(any(windows, test))]
pub const PAIRING_TTL_SECONDS: i64 = 300;

pub fn generate_random_token() -> Result<String> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|_| anyhow!("生成令牌失败"))?;
    Ok(URL_SAFE_NO_PAD.encode(bytes))
}

#[derive(Default)]
struct PairingCodeStore {
    active: VecDeque<(String, i64)>,
}

impl PairingCodeStore {
    fn prune(&mut self, time: i64) {
        self.active.retain(|(_, exp)| *exp > time);
    }
}

#[derive(Clone)]
pub struct App {
    pub dir: PathBuf,
    state: Arc<Mutex<State>>,
    pairing_codes: Arc<Mutex<PairingCodeStore>>,
    #[cfg(windows)]
    pub rebind: Arc<std::sync::OnceLock<tokio::sync::mpsc::Sender<crate::desktop::Change>>>,
    #[cfg(windows)]
    pub rotation: Arc<tokio::sync::Mutex<()>>,
    pub relay_refresh: Arc<tokio::sync::Notify>,
    pub radar_refresh: Arc<tokio::sync::Notify>,
    pub codex_refresh: Arc<tokio::sync::Notify>,
    pub agy_refresh: Arc<tokio::sync::Notify>,
    pub notifier: Arc<Notifier>,
}

struct State {
    config: Value,
    codex_version: u64,
    relay: Value,
    radar: Value,
    radar_generation: u64,
    agy: Value,
    last_agy: Option<i64>,
    quotas: Value,
    balance: Value,
    credits: Value,
    last_codex: Option<i64>,
    latency: Option<f64>,
}

impl App {
    pub fn new(config: Value, dir: PathBuf) -> Self {
        let agy = read_json(&dir.join("antigravity-state.json"))
            .ok()
            .filter(|s| {
                s["quotas"]
                    .as_array()
                    .is_some_and(|q| q.iter().all(Value::is_object))
                    && s["credits"].is_object()
            })
            .unwrap_or_else(agy::default_state);
        let last_agy = agy["quotas"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|q| q["observed_at"].as_i64())
            .max();
        let state = State {
            codex_version: 0,
            relay: Value::Null,
            radar: radar::initial_snapshot(&config),
            radar_generation: 0,
            config,
            agy,
            last_agy,
            quotas: json!([]),
            balance: codex::normalize_credit_balance(&Value::Null, 0),
            credits: json!({"status":"unavailable","available_count":0,"unknown_expiry_count":0,"items":[]}),
            last_codex: None,
            latency: None,
        };
        Self {
            #[cfg(windows)]
            rebind: Arc::default(),
            #[cfg(windows)]
            rotation: Arc::default(),
            relay_refresh: Arc::default(),
            radar_refresh: Arc::default(),
            codex_refresh: Arc::default(),
            agy_refresh: Arc::default(),
            notifier: Arc::new(Notifier::new(dir.join("events.json"))),
            dir,
            state: Arc::new(Mutex::new(state)),
            pairing_codes: Arc::default(),
        }
    }
    pub fn config(&self) -> Value {
        self.state.lock().unwrap().config.clone()
    }
    #[cfg(any(windows, test))]
    pub fn issue_pairing_code(&self, time: i64) -> Result<(String, i64)> {
        let code = generate_random_token()?;
        let exp = time + PAIRING_TTL_SECONDS;
        let mut codes = self.pairing_codes.lock().unwrap();
        codes.prune(time);
        if codes.active.len() >= 16 {
            codes.active.pop_front();
        }
        codes.active.push_back((code.clone(), exp));
        Ok((code, exp))
    }
    pub fn exchange_pairing_code(&self, code: &str, time: i64) -> bool {
        let mut codes = self.pairing_codes.lock().unwrap();
        codes.prune(time);
        let count = codes.active.len();
        codes
            .active
            .retain(|(expected, _)| !bool::from(expected.as_bytes().ct_eq(code.as_bytes())));
        codes.active.len() != count
    }
    // As in commit, lock state before codes. A rotation must never give an old
    // code access to the replacement token, even during a slow HTTP upload.
    pub fn pairing_config(&self, code: &str) -> Option<Value> {
        let state = self.state.lock().unwrap();
        self.exchange_pairing_code(code, now())
            .then(|| state.config.clone())
    }
    #[cfg(any(windows, test))]
    pub fn invalidate_pairing_codes(&self) {
        self.pairing_codes.lock().unwrap().active.clear();
    }
    pub fn codex_config(&self) -> (Value, u64) {
        let state = self.state.lock().unwrap();
        (state.config["codex"].clone(), state.codex_version)
    }
    #[cfg(windows)]
    pub fn refresh(&self) {
        self.codex_refresh.notify_one();
        self.agy_refresh.notify_one();
    }
    pub fn radar_config(&self) -> (Value, u64) {
        let state = self.state.lock().unwrap();
        (state.config.clone(), state.radar_generation)
    }
    // Commit the snapshot, event log and seen cursor under the same lock as
    // the toggle. A disabled-then-reenabled provider must discard all three.
    pub fn update_radar(
        &self,
        generation: u64,
        snapshot: Value,
        record: impl FnOnce(&Value) -> Result<Vec<Value>>,
    ) -> Result<Option<Vec<Value>>> {
        let mut state = self.state.lock().unwrap();
        if state.radar_generation != generation || state.config["radar"]["enabled"] != true {
            return Ok(None);
        }
        state.radar = snapshot;
        record(&state.config).map(Some)
    }
    pub fn update_relay(&self, config: &Value, status: Value) {
        let mut state = self.state.lock().unwrap();
        if state.config["relay"] == config["relay"]
            && state.config["server"]["token"] == config["server"]["token"]
        {
            state.relay = status;
        }
    }
    #[cfg(windows)]
    pub fn relay_status(&self) -> Value {
        let state = self.state.lock().unwrap();
        json!({"enabled":state.config["relay"]["enabled"] == true,
            "last_sync_at": state.relay["last_sync_at"], "error": state.relay["error"],
            "fcm_devices":state.relay["fcm_devices"]})
    }
    #[cfg(any(windows, test))]
    pub fn commit(&self, previous: &Value, next: Value) -> Result<()> {
        let mut state = self.state.lock().unwrap();
        // A phone PATCH can race the bind. Never overwrite a newer configuration.
        ensure!(state.config == *previous, "设置已更改，请重新加载后再试");
        atomic_json(&self.dir.join("config.json"), &next)
            .map_err(|_| anyhow!("无法写入配置文件，请检查目录权限和磁盘空间"))?;
        let token_changed = previous["server"]["token"] != next["server"]["token"];
        if token_changed {
            self.invalidate_pairing_codes();
        }
        if previous["relay"] != next["relay"] || token_changed {
            state.relay = Value::Null;
            self.notifier.mark_fcm_ready(false, now());
            self.relay_refresh.notify_one();
        }
        if previous["radar"]["enabled"] != next["radar"]["enabled"] {
            state.radar_generation += 1;
            state.radar = radar::initial_snapshot(&next);
            self.radar_refresh.notify_one();
        }
        if previous["codex"] != next["codex"] {
            state.codex_version += 1;
            self.codex_refresh.notify_one();
        }
        if previous["antigravity"]["executable"] != next["antigravity"]["executable"] {
            self.agy_refresh.notify_one();
        }
        state.config = next;
        Ok(())
    }
    pub fn last_agy(&self) -> i64 {
        self.state.lock().unwrap().last_agy.unwrap_or(0)
    }
    pub fn patch(&self, patch: &Value) -> Result<Value> {
        let mut state = self.state.lock().unwrap();
        let next =
            validate_settings(&state.config, patch).ok_or_else(|| anyhow!("invalid settings"))?;
        atomic_json(&self.dir.join("config.json"), &next)?;
        state.config = next;
        Ok(safe_settings(&state.config))
    }
    pub async fn ingest(&self, payload: &Value) -> Result<Value> {
        let (response, items) = self.ingest_from(payload, false)?;
        self.notifier.deliver_batch(self, &items).await?;
        Ok(response)
    }
    pub fn ingest_from(&self, payload: &Value, relay: bool) -> Result<(Value, Vec<Value>)> {
        let mut state = self.state.lock().unwrap();
        // Quota timestamps use whole seconds, but the recovery guard needs subsecond ticks.
        let tick = chrono::Utc::now().timestamp_micros() as f64 / 1_000_000.;
        let time = tick as i64;
        let mut next = state.agy.clone();
        let (count, changed, events) =
            agy::ingest(&mut next, payload, &state.config["rules"], tick)
                .map_err(|_| anyhow!("invalid ingest"))?;
        let items = self.notifier.persist(&events, time)?;
        if changed {
            atomic_json(&self.dir.join("antigravity-state.json"), &next)?;
            state.agy = next;
        }
        if count > 0 || relay {
            state.last_agy = Some(time);
        }
        Ok((
            json!({"ok":true,"updated_buckets":count,"observed_at":state.last_agy}),
            items,
        ))
    }
    pub async fn update_codex(
        &self,
        sample: &Value,
        rules: &mut QuotaRules,
        start: Instant,
        version: u64,
    ) -> Result<()> {
        let time = now();
        let quotas = codex::normalize_rate_limits(sample, time);
        ensure!(
            quotas.as_array().is_some_and(|q| !q.is_empty()),
            "empty sample"
        );
        let balance = codex::normalize_credit_balance(sample, time);
        let items = {
            let mut state = self.state.lock().unwrap();
            ensure!(state.codex_version == version, "obsolete Codex sample");
            let mut next = rules.clone();
            let mut events = next.evaluate(&quotas, &state.config["rules"], time as f64);
            let credits = codex::reset_credits(sample);
            if let Some(credits) = &credits {
                events.extend(next.evaluate_credits(credits, &state.config["rules"], time));
            }
            let items = self.notifier.persist(&events, time)?;
            *rules = next;
            if let Some(credits) = credits {
                state.credits = credits;
            }
            state.quotas = quotas;
            if balance["status"] == "ok" {
                state.balance = balance;
            }
            state.last_codex = Some(time);
            state.latency = Some((start.elapsed().as_secs_f64() * 1000.).round() / 1000.);
            items
        };
        self.notifier.deliver_batch(self, &items).await
    }
    pub fn snapshot(&self) -> Value {
        self.snapshot_at(now())
    }
    fn snapshot_at(&self, time: i64) -> Value {
        let state = self.state.lock().unwrap();
        let config = &state.config;
        let codex_limit = (3.
            * config["codex"]["poll_interval_seconds"]
                .as_f64()
                .unwrap_or(30.))
        .max(180.);
        let agy_limit = config["antigravity"]["stale_after_seconds"]
            .as_f64()
            .filter(|s| *s > 0.)
            .unwrap_or(1800.);
        let mut quotas = Vec::new();
        for (items, limit) in [
            (&state.quotas, codex_limit),
            (&state.agy["quotas"], agy_limit),
        ] {
            for mut q in items.as_array().into_iter().flatten().cloned() {
                q["stale"] = json!(
                    q["observed_at"]
                        .as_f64()
                        .is_none_or(|t| time as f64 - t > limit)
                );
                quotas.push(q);
            }
        }
        let ntfy = &config["ntfy"];
        let mode = ntfy["mode"].as_str().unwrap_or("off");
        json!({"schema_version":1,"generated_at":time,
            "daemon":{"status":"running","stale":state.last_codex.is_none_or(|t|time as f64-t as f64>codex_limit),
                "poll_latency_seconds":state.latency,"last_codex_sample_at":state.last_codex,"last_antigravity_sample_at":state.last_agy,
                "ntfy_mode":mode,"ntfy_enabled":mode!="off" && ntfy["topic"].as_str().is_some_and(|s|!s.is_empty()),
                "ntfy_last_delivery_at":self.notifier.last_delivery_at(),"ntfy_last_error":self.notifier.last_error()},
            "quotas":quotas,
            "credits":{"codex_credits":state.balance,"codex_reset_credits":state.credits,"antigravity_ai_credits":state.agy["credits"]},
            "radar":state.radar,
            "recent_events":self.notifier.events(0,50)})
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pairing_codes_are_ephemeral_bounded_and_expire_at_the_deadline() -> Result<()> {
        let dir = std::env::temp_dir().join(format!("mana-pair-{}", getrandom::u64().unwrap()));
        let app = App::new(json!({}), dir.clone());
        let mut issued = Vec::new();
        for _ in 0..17 {
            let (code, exp) = app.issue_pairing_code(1000)?;
            assert_eq!(exp, 1300);
            assert_eq!(code.len(), 43);
            assert_eq!(URL_SAFE_NO_PAD.decode(&code)?.len(), 32);
            assert!(!issued.contains(&code));
            issued.push(code);
        }
        assert!(!dir.exists());
        assert!(!App::new(app.config(), dir).exchange_pairing_code(&issued[1], 1000));
        assert!(!app.exchange_pairing_code(&issued[0], 1000));
        assert!(app.clone().exchange_pairing_code(&issued[1], 1299));
        assert!(!app.exchange_pairing_code(&issued[1], 1299));
        assert!(!app.exchange_pairing_code(&issued[2], 1300));
        assert!(app.pairing_codes.lock().unwrap().active.is_empty());
        let (code, _) = app.issue_pairing_code(1300)?;
        app.invalidate_pairing_codes();
        assert!(!app.exchange_pairing_code(&code, 1300));
        Ok(())
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn codex_path_round_trip_rejects_in_flight_sample_before_advancing_rules() -> Result<()> {
        let dir = std::env::temp_dir().join(format!("mana-version-{}", getrandom::u64().unwrap()));
        let first = json!({"codex":{"executable":"codex"}});
        let second = json!({"codex":{"executable":"another.exe"}});
        let app = App::new(first.clone(), dir);
        let (_, version) = app.codex_config();
        let sample = json!({"rateLimits":{"primary":{"usedPercent":10,"windowDurationMins":300}},
            "resetCredits":[{"id":"old-credit","expires_at":now()+3600}]});
        let mut rules = QuotaRules::default();
        app.commit(&first, second.clone())?;
        app.commit(&second, first)?;
        assert!(
            app.update_codex(&sample, &mut rules, Instant::now(), version)
                .await
                .is_err()
        );
        let snap = app.snapshot();
        assert!(snap["daemon"]["last_codex_sample_at"].is_null());
        assert_eq!(snap["recent_events"], json!([]));
        assert_eq!(snap["quotas"], json!([]));
        assert_eq!(rules.state, json!({}));
        app.update_codex(&sample, &mut rules, Instant::now(), app.codex_config().1)
            .await?;
        assert_eq!(app.snapshot()["recent_events"][0]["kind"], "credit_expiry");
        Ok(())
    }

    #[test]
    fn radar_toggle_round_trip_discards_in_flight_snapshot_events_and_cursor() -> Result<()> {
        let dir = std::env::temp_dir().join(format!("mana-radar-{}", getrandom::u64().unwrap()));
        let enabled = json!({"radar":{"enabled":true}});
        let disabled = json!({"radar":{"enabled":false}});
        let app = App::new(enabled.clone(), dir.clone());
        let (_, generation) = app.radar_config();
        let stale = |epoch| {
            app.update_radar(epoch, json!({"status":"ok","updated_at":1}), |_| {
                panic!("stale poll reached event persistence and cursor acceptance")
            })
        };

        app.commit(&enabled, disabled.clone())?;
        let (_, off) = app.radar_config();
        assert_eq!(off, generation + 1);
        assert!(stale(off)?.is_none());
        assert_eq!(app.snapshot()["radar"]["status"], "disabled");

        app.commit(&disabled, enabled.clone())?;
        let (_, current) = app.radar_config();
        assert_eq!(current, generation + 2);
        assert!(stale(generation)?.is_none());
        assert_eq!(app.snapshot()["radar"], radar::initial_snapshot(&enabled));
        app.patch(&json!({"rules":{"radar_notifications_enabled":false}}))?;
        let fresh = json!({"status":"ok","updated_at":2});
        let result = app.update_radar(current, fresh.clone(), |config| {
            assert_eq!(config["rules"]["radar_notifications_enabled"], false);
            Ok(Vec::new())
        })?;
        assert!(result.is_some());
        assert!(stale(generation)?.is_none());
        assert_eq!(app.snapshot()["radar"], fresh);
        assert_eq!(app.snapshot()["recent_events"], json!([]));
        assert!(!dir.join("radar-seen.json").exists());
        Ok(())
    }

    #[tokio::test]
    async fn sampling_recovers_redacts_and_preserves_last_success() {
        let dir = std::env::temp_dir().join(format!("mana-app-{}", getrandom::u64().unwrap()));
        let app = App::new(
            json!({"antigravity":{"stale_after_seconds":10}}),
            dir.clone(),
        );
        let mut rules = QuotaRules::default();
        assert!(
            app.update_codex(&Value::Null, &mut rules, Instant::now(), 0)
                .await
                .is_err()
        );
        assert_eq!(app.snapshot()["daemon"]["stale"], true);
        let sample = json!({"rateLimits":{"primary":{"usedPercent":10,"windowDurationMins":300}},
                         "resetCredits":[{"id":"sensitive-credit-id","expires_at":now()+3600}]});
        app.update_codex(&sample, &mut rules, Instant::now(), 0)
            .await
            .unwrap();
        app.ingest(
            &json!({"source":"manual","buckets":[{"bucket_id":"test","remaining_percent":60}]}),
        )
        .await
        .unwrap();
        let snap = app.snapshot();
        assert_eq!(snap["credits"]["codex_reset_credits"]["available_count"], 1);
        assert!(!snap.to_string().contains("sensitive-credit-id"));
        assert_eq!(snap["recent_events"][0]["kind"], "credit_expiry");
        let t = snap["daemon"]["last_codex_sample_at"].as_i64().unwrap();
        assert_eq!(app.snapshot_at(t + 180)["daemon"]["stale"], false);
        assert_eq!(app.snapshot_at(t + 181)["quotas"][0]["stale"], true);
        assert_eq!(app.snapshot_at(t + 181)["daemon"]["stale"], true);
        let a = app.last_agy();
        assert_eq!(app.snapshot_at(a + 10)["quotas"][1]["stale"], false);
        assert_eq!(app.snapshot_at(a + 11)["quotas"][1]["stale"], true);
        assert!(
            app.update_codex(&json!({}), &mut rules, Instant::now(), 0)
                .await
                .is_err()
        );
        assert_eq!(app.snapshot()["daemon"]["last_codex_sample_at"], t);
        let restored = App::new(app.config(), dir.clone());
        assert_eq!(restored.last_agy(), a);
        assert_eq!(restored.snapshot()["quotas"][0], snap["quotas"][1]);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
