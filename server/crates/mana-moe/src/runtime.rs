use crate::{App, agy, codex, http, logs, now, relay};
use anyhow::Result;
use mana_core::{radar, rules::QuotaRules};
use std::{
    future::Future,
    path::PathBuf,
    time::{Duration, Instant},
};
use tokio::{net::TcpListener, sync::watch, time::sleep};

/// A tray host can supply its own shutdown signal in place of Ctrl+C.
pub async fn run(
    app: App,
    dir: PathBuf,
    shutdown: impl Future<Output = ()> + Send + 'static,
) -> Result<()> {
    let config = app.config();
    let host = config["server"]["host"].as_str().unwrap_or("0.0.0.0");
    let listener = TcpListener::bind((host, crate::port(&config)?)).await?;
    #[cfg(windows)]
    let listener = crate::desktop::listen(app.clone(), listener)?;
    let service = http::router(app.clone()).into_make_service_with_connect_info::<http::Peer>();
    let (stop, rx) = watch::channel(false);
    let mut tasks = tokio::task::JoinSet::new();
    tasks.spawn(watch_codex(app.clone()));
    tasks.spawn(watch_relay(app.clone()));
    tasks.spawn(watch_radar(app.clone(), dir.join("radar-seen.json")));
    tasks.spawn(watch_agy(app, dir, rx));
    let result = axum::serve(listener, service)
        .with_graceful_shutdown(async move {
            shutdown.await;
            stop.send_replace(true);
        })
        .await;
    tasks.shutdown().await;
    Ok(result?)
}

#[derive(Debug, PartialEq)]
enum Log {
    Silent,
    Info(&'static str),
    Warn(&'static str),
    Error(&'static str),
}

impl Log {
    fn write(self) {
        match self {
            Self::Silent => (),
            Self::Info(message) => logs::info(message),
            Self::Warn(message) => logs::warn(message),
            Self::Error(message) => logs::error(message),
        }
    }
}

#[derive(Default)]
struct SampleTracker {
    consecutive_failures: u32,
    warned: bool,
}

impl SampleTracker {
    fn update(
        &mut self,
        ok: bool,
        urgent: bool,
        unavailable: &'static str,
        recovered: &'static str,
    ) -> Log {
        if ok {
            self.consecutive_failures = 0;
            if std::mem::take(&mut self.warned) {
                return Log::Info(recovered);
            }
        } else {
            self.consecutive_failures = self.consecutive_failures.saturating_add(1);
            if !self.warned && (urgent || self.consecutive_failures >= 3) {
                self.warned = true;
                return Log::Warn(unavailable);
            }
        }
        Log::Silent
    }
}

async fn watch_codex(app: App) {
    let mut rules = QuotaRules::default();
    let mut samples = SampleTracker::default();
    let mut last_version = 0;
    loop {
        let (config, version) = app.codex_config();
        if version != last_version {
            rules = QuotaRules::default();
            samples = SampleTracker::default();
            last_version = version;
        }
        let start = Instant::now();
        let ok = match codex::sample(&config).await {
            Ok(sample) => app
                .update_codex(&sample, &mut rules, start, version)
                .await
                .is_ok(),
            Err(_) => false,
        };
        if app.codex_config().1 != version {
            continue;
        }
        let stale = !ok && app.snapshot()["daemon"]["stale"] == true;
        samples
            .update(
                ok,
                stale,
                "Codex sample unavailable",
                "Codex sample recovered",
            )
            .write();
        tokio::select! { _ = sleep(
            Duration::try_from_secs_f64(rules.poll_interval(&config))
                .unwrap_or(Duration::from_secs(30)),
        ) => (), _ = app.codex_refresh.notified() => () }
    }
}

#[derive(Clone, Copy, Default, PartialEq)]
enum RelayState {
    #[default]
    Inactive,
    Connected,
    Timeout,
    Connect,
    ServerError,
    Rejected(&'static str),
}

fn relay_failure(err: &anyhow::Error) -> (String, RelayState) {
    use RelayState::*;
    if err.is::<relay::Incomplete>() {
        return (err.to_string(), Rejected("Relay work incomplete"));
    }
    if err.is::<std::io::Error>() {
        return (
            "无法读写本地中继状态".into(),
            Rejected("Relay state unavailable"),
        );
    }
    if let Some(e) = err.downcast_ref::<reqwest::Error>() {
        if e.is_timeout() {
            return ("请求超时".into(), Timeout);
        }
        if e.is_connect() {
            return ("连接失败".into(), Connect);
        }
        if let Some(code) = e.status().map(|s| s.as_u16()) {
            let state = match code {
                401 | 403 => Rejected("Relay sync failed (unauthorized)"),
                404 => Rejected("Relay sync failed (not found)"),
                429 => Rejected("Relay sync failed (rate limited)"),
                500..=599 => ServerError,
                _ => Rejected("Relay sync failed"),
            };
            return (format!("HTTP {code}"), state);
        }
    }
    (
        "同步失败，请检查地址和令牌".into(),
        Rejected("Relay sync failed"),
    )
}

#[derive(Default)]
struct RelayTracker {
    logged: RelayState,
    transient_failures: u32,
    transport_logged: bool,
}

impl RelayTracker {
    fn transition(&mut self, next: RelayState) -> Log {
        use RelayState::*;
        if matches!(next, Timeout | Connect | ServerError) {
            self.transient_failures = self.transient_failures.saturating_add(1);
            // Suppressed failures must not turn a later success into a recovery.
            if self.transient_failures < 3 {
                return Log::Silent;
            }
        } else {
            self.transient_failures = 0;
        }
        // A different error can interrupt a transport outage without ending it.
        match next {
            Connected | Inactive => self.transport_logged = false,
            Connect | Timeout if self.transport_logged => return Log::Silent,
            Connect | Timeout => self.transport_logged = true,
            _ => (),
        }
        let previous = std::mem::replace(&mut self.logged, next);
        match (previous, next) {
            (_, Inactive) => Log::Silent,
            _ if previous == next => Log::Silent,
            (Inactive, Connected) => Log::Info("Relay connected"),
            (_, Connected) => Log::Info("Relay sync recovered"),
            (_, Timeout) => Log::Error("Relay sync failed (timeout)"),
            (_, Connect) => Log::Error("Relay sync failed (connect)"),
            (_, ServerError) => Log::Error("Relay sync failed (server error)"),
            (_, Rejected(message)) => Log::Error(message),
        }
    }
}

pub(crate) async fn watch_relay(app: App) {
    #[cfg(windows)]
    if crate::desktop::recover_rotation(&app).await.is_err() {
        logs::warn("Pending relay token rotation could not be confirmed");
    }
    let mut state = RelayTracker::default();
    loop {
        let config = app.config();
        let result = tokio::select! {
            biased;
            _ = app.relay_refresh.notified() => continue,
            result = relay::sync_relay_once(&app) => result,
        };
        let next = match result {
            Ok(false) => RelayState::Inactive,
            Ok(true) => RelayState::Connected,
            Err(err) => {
                let (reason, category) = relay_failure(&err);
                app.update_relay(&config, serde_json::json!({"error":reason}));
                category
            }
        };
        state.transition(next).write();
        let seconds = relay::sync_interval_secs(&config);
        tokio::select! {
            _ = sleep(Duration::from_secs(seconds)) => (),
            _ = app.relay_refresh.notified() => (),
        }
    }
}

async fn watch_radar(app: App, path: PathBuf) {
    loop {
        let (config, generation) = app.radar_config();
        tokio::select! {
            biased;
            _ = app.radar_refresh.notified() => (),
            _ = poll_radar(&app, path.clone(), &config, generation), if config["radar"]["enabled"] == true => (),
        }
    }
}

async fn poll_radar(app: &App, path: PathBuf, config: &serde_json::Value, generation: u64) {
    let mut provider = radar::Provider::new(config, path);
    loop {
        provider.poll().await;
        let result = app.update_radar(generation, provider.snapshot(), |config| {
            let Some(update) = provider.changes(config) else {
                return Ok(Vec::new());
            };
            let items = app
                .notifier
                .persist_radar(update.event.as_slice(), now(), generation)?;
            provider.accept(update);
            Ok(items)
        });
        match result {
            // Drop this provider and all cached sources on a generation change.
            Ok(None) => return,
            Ok(Some(items)) => {
                for item in &items {
                    if app
                        .notifier
                        .deliver_radar(app, item, generation)
                        .await
                        .is_err()
                    {
                        logs::warn("Radar notification delivery state unavailable");
                    }
                }
            }
            Err(_) => logs::warn("Radar event persistence failed"),
        }
        sleep(radar::interval(&app.config())).await;
    }
}

fn agy_sample_urgent(ag: &serde_json::Value, manual: bool, before: i64, age: i64) -> bool {
    let stale_limit = ag["stale_after_seconds"]
        .as_i64()
        .filter(|&s| s > 0)
        .unwrap_or(1800);
    manual || before == 0 || age >= stale_limit
}

async fn watch_agy(app: App, dir: PathBuf, stop: watch::Receiver<bool>) {
    let mut samples = SampleTracker::default();
    let mut manual = tokio::select! { _ = sleep(Duration::from_secs(3)) => false, _ = app.agy_refresh.notified() => true };
    loop {
        let config = app.config();
        let ag = &config["antigravity"];
        let seconds = ag["background_poll_interval_seconds"]
            .as_u64()
            .unwrap_or(120)
            .max(30);
        let before = app.last_agy();
        // The interactive statusLine hook also publishes samples to this App.
        let fresh = before > 0 && now().abs_diff(before) < seconds;
        let sample = if manual || (ag["background_poll_enabled"] != false && !fresh) {
            let exe = ag["executable"].as_str().unwrap_or_default().to_owned();
            let (state, cwd, rx) = (app.clone(), dir.clone(), stop.clone());
            let refreshed = tokio::task::spawn_blocking(move || {
                agy::refresh(
                    &exe,
                    &cwd,
                    18.,
                    || state.last_agy(),
                    || *rx.borrow() || rx.has_changed().is_err(),
                )
            })
            .await;
            Some(matches!(refreshed, Ok(true)) || app.last_agy() > before)
        } else {
            fresh.then_some(true)
        };
        if let Some(ok) = sample {
            let urgent =
                !ok && agy_sample_urgent(ag, manual, before, now().saturating_sub(app.last_agy()));
            samples
                .update(ok, urgent, "agy sample unavailable", "agy sample recovered")
                .write();
        }
        manual = tokio::select! { _ = sleep(Duration::from_secs(seconds)) => false, _ = app.agy_refresh.notified() => true };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Log::*;
    use RelayState::*;

    #[test]
    fn relay_blips_do_not_log_recovery() {
        let mut state = RelayTracker::default();
        assert_eq!(state.transition(Timeout), Silent);
        assert_eq!(state.transition(Connected), Info("Relay connected"));
        assert_eq!(state.transition(Timeout), Silent);
        assert_eq!(state.transition(Timeout), Silent);
        assert_eq!(state.transition(Connected), Silent);
        assert_eq!(state.transition(http_failure(503)), Silent);
        assert_eq!(state.transition(http_failure(500)), Silent);
        assert_eq!(state.transition(Connected), Silent);
    }

    #[test]
    fn relay_transport_outage_logs_once() {
        let mut state = RelayTracker::default();
        assert_eq!(state.transition(Timeout), Silent);
        assert_eq!(state.transition(Connect), Silent);
        assert_eq!(
            state.transition(Timeout),
            Error("Relay sync failed (timeout)")
        );
        assert_eq!(state.transition(Connect), Silent);
        assert_eq!(state.transition(Timeout), Silent);
        assert_eq!(state.transition(Connected), Info("Relay sync recovered"));
        assert_eq!(state.transition(Connected), Silent);
    }

    fn http_failure(status: u16) -> RelayState {
        let response = axum::http::Response::builder()
            .status(status)
            .body("")
            .unwrap();
        let error = reqwest::Response::from(response)
            .error_for_status()
            .unwrap_err();
        let (reason, state) = relay_failure(&error.into());
        assert_eq!(reason, format!("HTTP {status}"));
        state
    }

    #[test]
    fn relay_rejections_are_immediate_and_disable_resets_history() {
        let mut state = RelayTracker::default();
        for (status, expected) in [
            (401, Error("Relay sync failed (unauthorized)")),
            (403, Silent),
        ] {
            assert_eq!(state.transition(http_failure(status)), expected);
        }
        assert_eq!(state.transition(Connected), Info("Relay sync recovered"));
        for (status, message) in [
            (404, "Relay sync failed (not found)"),
            (429, "Relay sync failed (rate limited)"),
            (400, "Relay sync failed"),
        ] {
            let failure = http_failure(status);
            assert_eq!(state.transition(failure), Error(message));
            assert_eq!(state.transition(failure), Silent);
        }
        assert_eq!(state.transition(Connect), Silent);
        assert_eq!(state.transition(Connect), Silent);
        assert_eq!(state.transition(Inactive), Silent);
        assert_eq!(state.transition(Connect), Silent);
        assert_eq!(state.transition(Connected), Info("Relay connected"));
    }

    #[test]
    fn relay_upstream_errors_count_toward_the_same_transient_streak() {
        let mut state = RelayTracker::default();
        assert_eq!(state.transition(http_failure(500)), Silent);
        assert_eq!(state.transition(Timeout), Silent);
        assert_eq!(
            state.transition(Connect),
            Error("Relay sync failed (connect)")
        );
        assert_eq!(
            state.transition(http_failure(503)),
            Error("Relay sync failed (server error)")
        );
        assert_eq!(state.transition(Timeout), Silent);
        assert_eq!(state.transition(http_failure(599)), Silent);
        assert_eq!(
            state.transition(http_failure(401)),
            Error("Relay sync failed (unauthorized)")
        );
        assert_eq!(state.transition(Connected), Info("Relay sync recovered"));
        assert_eq!(state.transition(Timeout), Silent);
        assert_eq!(state.transition(Connect), Silent);
        assert_eq!(
            state.transition(Connect),
            Error("Relay sync failed (connect)")
        );
    }

    #[test]
    fn samples_warn_only_for_urgent_or_repeated_misses_and_recover_once() {
        let mut samples = SampleTracker::default();
        let mut record = |ok, urgent| samples.update(ok, urgent, "unavailable", "recovered");
        for misses in 1..=2 {
            for _ in 0..misses {
                assert_eq!(record(false, false), Silent);
            }
            assert_eq!(record(true, false), Silent);
        }
        let ag = serde_json::json!({"stale_after_seconds":0});
        assert!(!agy_sample_urgent(&ag, false, 1, 1799));
        for urgent in [
            agy_sample_urgent(&ag, true, 1, 120),
            agy_sample_urgent(&ag, false, 0, 0),
            agy_sample_urgent(&ag, false, 1, 1800),
            agy_sample_urgent(&serde_json::json!({"stale_after_seconds":60}), false, 1, 60),
        ] {
            assert_eq!(record(false, urgent), Warn("unavailable"));
            assert_eq!(record(false, urgent), Silent);
            assert_eq!(record(true, false), Info("recovered"));
            assert_eq!(record(true, false), Silent);
        }
        assert_eq!(record(false, false), Silent);
        assert_eq!(record(false, false), Silent);
        assert_eq!(record(false, false), Warn("unavailable"));
        assert_eq!(record(false, false), Silent);
        assert_eq!(record(true, false), Info("recovered"));
    }
}
