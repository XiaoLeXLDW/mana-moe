use super::*;
use axum::routing::post;
use tokio::net::TcpListener;

fn directory() -> PathBuf {
    std::env::temp_dir().join(format!("mana-relay-{}", getrandom::u64().unwrap()))
}

#[test]
fn empty_baseline_survives_restart_and_dispatches_first_reminder() {
    let mut state = State::new(json!({}), true);
    let empty = json!({"snapshot":{"recent_events":[]}});
    assert!(
        state
            .post("relay/push", &empty, 1)
            .unwrap()
            .events
            .is_empty()
    );
    let mut state = State::new(state.persisted(), true);
    let first = json!({"event_id":"first","created_at":2,"title":"额度"});
    let push = json!({"snapshot":{"recent_events":[first]}});
    assert_eq!(state.post("relay/push", &push, 2).unwrap().events, [first]);
}

#[test]
fn multi_source_radar_survives_restart_and_only_high_priority_events_reach_fcm() {
    let mut state = State::new(json!({}), true);
    let event = |id, priority, time| {
        json!({"event_id":id,"provider":"radar","kind":"news","title":"Radar · 服务状态",
            "priority":priority,"created_at":time})
    };
    let history = event("history", 4, 1);
    let baseline = json!({"snapshot":{"recent_events":[history]}});
    assert!(
        state
            .post("relay/push", &baseline, 1)
            .unwrap()
            .events
            .is_empty()
    );

    let radar = json!({
        "status":"partial_failure","updated_at":5,
        "sources":{"home":{"status":"error"},"ratings":{"status":"ok"},"speed":{"status":"ok"}},
        "source_meta":{
            "home":{"provider":"codex","operator_group":"radar_network","status":"error","stale":true},
            "geminiradar_ledger":{"provider":"antigravity","tier":"community","item_count":1},
            "openai_incidents":{"provider":"codex","tier":"official","status":"ok"}
        },
        "service_status":{"codex":{"status":"degraded","active_incidents":1},
            "antigravity":{"status":"operational","active_incidents":0}},
        "tracks":[{"id":"codex:hard_reset","reported_by":["home","codex_reset"]}],
        "incidents":[{"id":"openai:test","verification":"official","active":true}],
        "reset_ledger":[{"id":"reset","provider":"antigravity","verification":"corroborated",
            "reported_by":["geminiradar_ledger","agyreset"],"independent_evidence_count":2,
            "primary_verified":false,"evidence_urls":["https://example.invalid/reset"]}],
        "news":[{"id":"news","kind":"release","source":"antigravity_releases","published_at_epoch":4}],
        "ratings":[{"model":"example","metric":"benchmark_iq","scale":150}],
        "speed":[{"model":"example","source":"tokrate_speed","samples":123,"devices":7,"low_sample":false}]
    });
    let low = event("low", 3, 2);
    let high = event("high", 4, 3);
    let urgent = event("urgent", 5, 4);
    let missing = json!({"event_id":"missing","provider":"radar","title":"Radar","created_at":5});
    let push = json!({"snapshot":{"schema_version":1,"daemon":{"status":"running"},"radar":radar,
        "recent_events":[missing,urgent,high,low,history]}});
    let batch = state.post("relay/push", &push, 5).unwrap().events;
    assert_eq!(batch, [high, urgent]);
    let mut restored = State::new(state.persisted(), true);
    assert_eq!(restored.next_batch(), batch);
    assert_eq!(restored.get("snapshot", 0, 0, 6).unwrap(), push["snapshot"]);
    let offline = restored.get("snapshot", 0, 0, 100).unwrap();
    assert_eq!(offline["daemon"]["status"], "pc_offline");
    assert_eq!(offline["radar"], radar);
    assert_eq!(offline["recent_events"], push["snapshot"]["recent_events"]);
    restored
        .finish_delivery(&batch, &fcm::Delivery::default())
        .unwrap();
    assert!(
        restored
            .post("relay/push", &push, 101)
            .unwrap()
            .events
            .is_empty()
    );
}

#[tokio::test]
async fn nine_events_survive_batch_limit_restart_and_missing_snapshot() {
    let dir = directory();
    let file = dir.join("relay-state.json");
    let open = || Arc::new(Relay::open(&dir, "fixture", Fcm::load(&dir.join("absent"))).unwrap());
    atomic_json(&file, &json!({"fcm_pushed_event_ids":["legacy"]})).unwrap();
    let mut events: Vec<_> = (0..9)
        .rev()
        .map(|i| json!({"event_id":i.to_string(),"created_at":i,"title":"提醒"}))
        .collect();
    events.push(events[0].clone());
    let body = json!({"snapshot":{"recent_events":events}});
    open()
        .post("relay/push".into(), body.clone(), 10)
        .await
        .unwrap();
    let saved = read_json(&file).unwrap();
    assert_eq!(
        saved["fcm_pending_events"].as_array().map(Vec::len),
        Some(4)
    );
    assert_eq!(
        saved["fcm_pushed_event_ids"],
        json!(["legacy", "0", "1", "2", "3", "4"])
    );
    let reply = open()
        .post("relay/push".into(), json!({}), 11)
        .await
        .unwrap();
    assert_eq!(
        reply["fcm_status"]["failed_event_ids"],
        json!(["0", "1", "2", "3", "4"])
    );
    let reply = open().post("relay/push".into(), body, 12).await.unwrap();
    assert_eq!(
        reply["fcm_status"]["failed_event_ids"],
        json!(["5", "6", "7", "8"])
    );
    let saved = read_json(&file).unwrap();
    assert_eq!(saved["fcm_pending_events"], json!([]));
    assert_eq!(saved["fcm_failed_event_ids"], json!([]));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn independent_acks_replay_commands_and_failures_until_confirmed() {
    let mut state = State::new(
        json!({
            "pending_commands":[{"type":"settings_patch","payload":{},"queued_at":1}],
            "fcm_failed_event_ids":["a","b"]
        }),
        false,
    );
    for _ in 0..2 {
        state
            .post("settings", &json!({"ntfy":{"mode":"off"}}), 1)
            .unwrap();
    }
    let poll = json!({"ack_command_ids":[],"ack_failed_event_ids":[]});
    let first = state.post("relay/push", &poll, 2).unwrap().body;
    let commands = first["pending_commands"].as_array().unwrap();
    assert_eq!(commands.len(), 3);
    let ids: std::collections::HashSet<_> = commands
        .iter()
        .filter_map(|c| c["command_id"].as_str())
        .filter(|id| !id.is_empty())
        .collect();
    assert_eq!(ids.len(), 3);
    let mut state = State::new(state.persisted(), false);
    assert_eq!(state.post("relay/push", &poll, 2).unwrap().body, first);
    for invalid in [
        json!({"ack_command_ids":null}),
        json!({"ack_failed_event_ids":[1]}),
    ] {
        assert!(matches!(
            state.post("relay/push", &invalid, 3),
            Err(Error::Invalid)
        ));
    }
    let ack = json!({"ack_command_ids":[commands[1]["command_id"],"unknown"],
        "ack_failed_event_ids":["a","a"]});
    for _ in 0..2 {
        let next = state.post("relay/push", &ack, 3).unwrap().body;
        assert_eq!(next["pending_commands"], json!([commands[0], commands[2]]));
        assert_eq!(next["fcm_status"]["failed_event_ids"], json!(["b"]));
    }
    let mixed = state
        .post("relay/push", &json!({"ack_failed_event_ids":[]}), 4)
        .unwrap()
        .body;
    assert_eq!(mixed["pending_commands"].as_array().unwrap().len(), 2);
    let legacy = state.post("relay/push", &json!({}), 5).unwrap().body;
    assert_eq!(legacy["pending_commands"], json!([]));
    assert_eq!(legacy["fcm_status"]["failed_event_ids"], json!(["b"]));
    assert_eq!(
        state.post("relay/push", &poll, 6).unwrap().body["fcm_status"]["failed_event_ids"],
        json!([])
    );
}

#[test]
fn pc_online_ttl_follows_validated_interval_and_resets_for_legacy_pushes() {
    let mut state = State::new(json!({}), false);
    let push = json!({"snapshot":{},"sync_interval_secs":120});
    state.post("relay/push", &push, 10).unwrap();
    let mut state = State::new(state.persisted(), false);
    assert_eq!(state.get("health", 0, 0, 370).unwrap()["pc_online"], true);
    assert_eq!(
        state.get("snapshot", 0, 0, 371).unwrap()["daemon"]["status"],
        "pc_offline"
    );
    for invalid in [
        json!(2),
        json!(0),
        json!(-1),
        json!(4.5),
        json!(86401),
        json!(u64::MAX),
        json!("5"),
    ] {
        let request = json!({"sync_interval_secs":invalid});
        assert!(matches!(
            state.post("relay/push", &request, 372),
            Err(Error::Invalid)
        ));
    }
    state
        .post("relay/push", &json!({"sync_interval_secs":86400}), 400)
        .unwrap();
    assert_eq!(
        state.get("health", 0, 0, 259600).unwrap()["pc_online"],
        true
    );
    assert_eq!(
        state.get("health", 0, 0, 259601).unwrap()["pc_online"],
        false
    );
    state.post("relay/push", &json!({}), 500).unwrap();
    assert_eq!(state.get("health", 0, 0, 590).unwrap()["pc_online"], true);
    assert_eq!(state.get("health", 0, 0, 591).unwrap()["pc_online"], false);
}

#[test]
fn live_state_bounds_preserve_unacked_commands_and_evict_inactive_clients() {
    let mut state = State::new(json!({}), true);
    for i in 0..150 {
        let body =
            json!({"client_id":format!("client-{i}"), "fcm_token":format!("fixture_token_{i:08}")});
        state.post("client/heartbeat", &body, i).unwrap();
        state.post("fcm/register", &body, i).unwrap();
    }
    assert_eq!(
        state.data["client_heartbeats"].as_object().unwrap().len(),
        128
    );
    assert_eq!(state.data["fcm_tokens"].as_object().unwrap().len(), 64);
    assert!(state.data["fcm_tokens"].get("client-0").is_none());
    assert_eq!(state.data["client_heartbeats"]["client-149"], 149);
    let poll = json!({"ack_command_ids":[]});
    let r = state.post("relay/push", &poll, 86_600).unwrap().body;
    assert_eq!(r["client_heartbeats"], json!({}));
    assert_eq!(r["fcm_status"]["devices"], 64);
    let r = state.post("relay/push", &poll, 91 * 86_400).unwrap().body;
    assert_eq!(r["fcm_status"]["devices"], 0);
    for i in 0..50 {
        state.post("settings", &json!({}), i).unwrap();
    }
    let before = state.persisted();
    assert!(
        state
            .post("settings", &json!({"ntfy":{"mode":"off"}}), 51)
            .is_err()
    );
    assert_eq!(state.data, before);
    let r = state.post("relay/push", &poll, 52).unwrap().body;
    assert_eq!(r["pending_commands"].as_array().unwrap().len(), 50);
    assert_eq!(r["pending_commands"][0]["queued_at"], 0);
}

#[test]
fn full_fallback_queue_never_discards_unconfirmed_failures() {
    let failed: Vec<_> = (0..50).map(|i| i.to_string()).collect();
    let mut state = State::new(
        json!({"fcm_failed_event_ids":failed,"fcm_baseline_initialized":true}),
        true,
    );
    let snapshot = json!({"recent_events":[{"event_id":"new","title":"new","created_at":2}]});
    let poll = json!({"ack_failed_event_ids":[],"snapshot":snapshot});
    assert!(
        state
            .post("relay/push", &poll, 2)
            .unwrap()
            .events
            .is_empty()
    );
    assert!(matches!(
        state.post("test-push", &json!({"channel":"fcm"}), 2),
        Err(Error::QueueFull)
    ));
    assert_eq!(state.data["fcm_failed_event_ids"], json!(failed));
    let reply = state
        .post("relay/push", &json!({"ack_failed_event_ids":["1"]}), 3)
        .unwrap();
    assert_eq!(
        reply.events,
        snapshot["recent_events"].as_array().unwrap().clone()
    );
}

#[tokio::test]
async fn saturated_pending_queue_makes_progress_without_accepting_or_draining_new_data() {
    let dir = directory();
    let file = dir.join("relay-state.json");
    let events: Vec<_> = (0..200)
        .map(|i| json!({"event_id":i.to_string(),"title":"event","created_at":i}))
        .collect();
    atomic_json(
        &file,
        &json!({"fcm_baseline_initialized":true,"fcm_pending_events":events,
        "pending_commands":[{"type":"settings_patch","command_id":"existing","payload":{}}]}),
    )
    .unwrap();
    let relay = Arc::new(Relay::open(&dir, "fixture", Fcm::load(&dir.join("absent"))).unwrap());
    let request =
        json!({"snapshot":{"recent_events":[{"event_id":"new","title":"new","created_at":200}]}});
    assert!(matches!(
        relay
            .clone()
            .post("relay/push".into(), request.clone(), 201)
            .await,
        Err(Error::QueueFull)
    ));
    let saved = read_json(&file).unwrap();
    assert_eq!(saved["fcm_pending_events"].as_array().unwrap().len(), 195);
    assert_eq!(saved["pending_commands"][0]["command_id"], "existing");
    let retry = relay.post("relay/push".into(), request, 202).await.unwrap();
    assert_eq!(
        retry["fcm_status"]["failed_event_ids"],
        json!(["0", "1", "2", "3", "4"])
    );
    assert_eq!(retry["pending_commands"][0]["command_id"], "existing");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn test_channels_use_unique_ids_and_queue_only_the_pc_leg() {
    let mut state = State::new(json!({}), true);
    state
        .post("relay/push", &json!({"snapshot":{}}), 1)
        .unwrap();
    let mut ids = std::collections::HashSet::new();
    for channel in ["event", "ntfy", "fcm", "both", "both"] {
        let r = state
            .post("test-push", &json!({"channel":channel}), 2)
            .unwrap();
        let id = r.body["event_id"].as_str().unwrap();
        assert!(ids.insert(id.to_owned()));
        let fcm = matches!(channel, "both" | "fcm");
        let queued = matches!(channel, "both" | "ntfy");
        assert_eq!(r.events.len(), usize::from(fcm));
        assert_eq!(r.body["queued"], queued);
        assert_eq!(r.body["ntfy_sent"], false);
        let echo =
            json!({"snapshot":{"recent_events":[{"event_id":id,"created_at":2,"title":"PC"}]}});
        let reply = state.post("relay/push", &echo, 3).unwrap();
        assert!(reply.events.is_empty());
        assert_eq!(
            reply.body["pending_commands"].as_array().unwrap().len(),
            usize::from(queued)
        );
        if queued {
            let cmd = &reply.body["pending_commands"][0];
            assert_eq!(cmd["payload"], json!({"channel":channel,"event_id":id}));
            assert_eq!(cmd["command_id"], r.body["command_id"]);
        }
    }
    let mut disabled = State::new(json!({}), false);
    let r = disabled
        .post("test-push", &json!({"channel":"both"}), 2)
        .unwrap();
    assert!(r.events.is_empty());
    assert_eq!(r.body["fcm_sent"], false);
    assert_eq!(r.body["fcm_error"], "fcm_disabled");
    assert_eq!(r.body["queued"], true);
}

#[test]
fn calibration_counts_normalized_buckets_and_queues_only_valid_inputs() {
    let mut state = State::new(json!({"snapshot":{"quotas":[{"id":"pc"}]}}), false);
    for body in [
        json!({}),
        json!({"product":"antigravity","quota":[]}),
        json!({"source":"manual","buckets":[{}]}),
        json!({"source":"manual","buckets":[{"bucket_id":"a","remaining_percent":101}]}),
    ] {
        assert!(matches!(
            state.post("antigravity/ingest", &body, 1),
            Err(Error::Invalid)
        ));
    }
    let input = json!({"product":"antigravity","quota":{
        "gemini-5h":{"remaining_fraction":0.125,"reset_in_seconds":3600},
        "disabled":{"disabled":true},"unknown":{}
    }});
    let result = state.post("antigravity/ingest", &input, 2).unwrap().body;
    assert_eq!(result["updated_buckets"], 1);
    assert_eq!(result["queued"], true);
    let credits = json!({"product":"antigravity","quota":{},"ai_credits_remaining":15});
    let r = state.post("antigravity/ingest", &credits, 3).unwrap().body;
    assert_eq!(r["updated_buckets"], 0);
    assert_eq!(r["queued"], true);
    let empty = json!({"source":"manual","buckets":[{"bucket_id":"a"}]});
    assert_eq!(
        state.post("antigravity/ingest", &empty, 4).unwrap().body["queued"],
        false
    );
    let snapshot = state.get("snapshot", 0, 0, 5).unwrap();
    assert_eq!(snapshot["quotas"][0]["id"], "pc");
    assert_eq!(snapshot["quotas"][1]["remaining_percent"], 12.5);
    assert_eq!(snapshot["quotas"][1]["source"], "antigravity_statusline");
    assert_eq!(
        snapshot["credits"]["antigravity_ai_credits"]["remaining_amount"],
        15.0
    );
    let reply = state.post("relay/push", &json!({}), 5).unwrap().body;
    assert_eq!(reply["pending_commands"].as_array().unwrap().len(), 2);
    assert_eq!(
        reply["pending_commands"][0]["command_id"],
        result["command_id"]
    );
    assert_eq!(reply["pending_commands"][0]["payload"], input);
}

#[test]
fn settings_patch_preserves_other_quiet_hours_fields() {
    let mut state = State::new(json!({}), false);
    state
        .post(
            "settings",
            &json!({"rules":{"quiet_hours":{"start":"23:45","end":"07:30"}}}),
            1,
        )
        .unwrap();
    let patch = json!({"rules":{"quiet_hours":{"enabled":true}}});
    let r = state.post("settings", &patch, 2).unwrap().body;
    assert_eq!(
        r["rules"]["quiet_hours"],
        json!({"enabled":true,"start":"23:45","end":"07:30"})
    );
    let commands = state.post("relay/push", &json!({}), 3).unwrap().body;
    assert_eq!(commands["pending_commands"][1]["payload"], patch);
}

// Bind generated IDs once, then require the same value throughout the trace.
fn bind_ids(
    expected: &mut Value,
    actual: &Value,
    ids: &mut std::collections::HashMap<String, Value>,
) {
    match expected {
        Value::Object(map) => {
            for (k, v) in map {
                bind_ids(v, &actual[k], ids);
            }
        }
        Value::Array(items) => {
            for (index, v) in items.iter_mut().enumerate() {
                bind_ids(v, &actual[index], ids);
            }
        }
        Value::String(name) if name.starts_with('$') => {
            assert!(actual.as_str().is_some_and(|id| !id.is_empty()));
            *expected = ids
                .entry(name.clone())
                .or_insert_with(|| actual.clone())
                .clone();
        }
        _ => {}
    }
}

#[test]
fn relay_protocol_and_saved_state() {
    let mut trace: Value =
        serde_json::from_str(include_str!("../../../fixtures/relay.json")).unwrap();
    let mut generated = std::collections::HashMap::new();
    let mut state = State::new(json!({}), true);
    for step in trace["steps"].as_array_mut().unwrap() {
        let path = step["path"].as_str().unwrap().to_owned();
        let now = step["now"].as_i64().unwrap();
        let body = if step["body"].is_null() {
            state.get(&path, 1749999999, 2, now).unwrap()
        } else {
            let reply = state.post(&path, &step["body"], now).unwrap();
            let ids: Vec<_> = reply.events.iter().map(|e| &e["event_id"]).collect();
            assert_eq!(json!(ids), step["dispatch"]);
            state
                .finish_delivery(&reply.events, &fcm::Delivery::default())
                .unwrap();
            reply.body
        };
        bind_ids(&mut step["reply"], &body, &mut generated);
        assert_eq!(body, step["reply"], "{path}");
    }
    bind_ids(&mut trace["saved"], &state.data, &mut generated);
    assert_eq!(state.persisted(), trace["saved"]);
    let dir = directory();
    let file = dir.join("relay-state.json");
    atomic_json(&file, &trace["saved"]).unwrap();
    let relay = Relay::open(&dir, "fixture", Fcm::load(&dir.join("absent"))).unwrap();
    let saved = relay.state.lock().unwrap().persisted();
    assert_eq!(saved, trace["saved"]);
    assert_eq!(
        active_tokens(&saved["fcm_tokens"]),
        ["fixture_token_1234567890"]
    );
    std::fs::remove_dir_all(dir).unwrap();
}

pub(super) async fn serve(app: Router) -> (String, tokio::task::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let task = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (url, task)
}

async fn api(
    client: &reqwest::Client,
    url: &str,
    path: &str,
    token: &str,
    body: Option<Value>,
    status: u16,
) -> Value {
    let endpoint = format!("{url}/api/v1/{path}");
    let mut request = match body {
        Some(payload) => client.post(endpoint).json(&payload),
        None => client.get(endpoint),
    };
    if !token.is_empty() {
        request = request.bearer_auth(token);
    }
    let response = request.send().await.unwrap();
    assert_eq!(response.status(), status, "{path}");
    assert_eq!(response.headers()["cache-control"], "no-store");
    response.json().await.unwrap()
}

#[tokio::test]
async fn invalid_settings_patches_leave_settings_and_queue_unchanged() {
    let dir = directory();
    let (url, task) = serve(router(&dir, "fixture", &dir.join("absent")).unwrap()).await;
    let http = reqwest::Client::builder().no_proxy().build().unwrap();
    let before = api(&http, &url, "settings", "fixture", None, 200).await;
    for patch in [
        json!({"ntfy":{"mode":"invalid"}}),
        json!({"ntfy":{"token":"secret"}}),
        json!({"rules":{"quota_drop_step_percent":999}}),
        json!({"unknown":{}}),
    ] {
        let response = http
            .patch(format!("{url}/api/v1/settings"))
            .bearer_auth("fixture")
            .json(&patch)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 400, "{patch}");
        assert_eq!(
            api(&http, &url, "settings", "fixture", None, 200).await,
            before
        );
    }
    let push = api(&http, &url, "relay/push", "fixture", Some(json!({})), 200).await;
    assert_eq!(push["pending_commands"], json!([]));
    task.abort();
    std::fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn rotation_requires_current_bearer_and_strict_token() {
    let dir = directory();
    let (url, task) = serve(router(&dir, "fixture", &dir.join("absent")).unwrap()).await;
    let http = reqwest::Client::builder().no_proxy().build().unwrap();
    let new = "!".repeat(16);
    for old in ["", "invalid"] {
        let body = Some(json!({"token": new}));
        let reply = api(&http, &url, "relay/token", old, body, 401).await;
        assert_eq!(reply, json!({"error":"unauthorized"}));
    }
    for invalid in [
        json!([]),
        json!({}),
        json!({"token":null}),
        json!({"token":42}),
        json!({"token":"x".repeat(15)}),
        json!({"token":"x".repeat(257)}),
        json!({"token":format!(" {new}")}),
        json!({"token":format!("{new} ")}),
        json!({"token":format!("{new}\n")}),
        json!({"token":format!("{new}中")}),
    ] {
        let reply = api(&http, &url, "relay/token", "fixture", Some(invalid), 400).await;
        assert_eq!(reply, json!({"error":"invalid request"}));
    }
    api(&http, &url, "snapshot", "fixture", None, 200).await;
    assert!(!dir.join("relay-state.json").exists());
    let max = "~".repeat(256);
    for (old, token) in [("fixture", &new), (&new, &max), (&max, &max)] {
        let reply = api(
            &http,
            &url,
            "relay/token",
            old,
            Some(json!({"token":token})),
            200,
        )
        .await;
        assert_eq!(reply["ok"], true);
        assert!(reply["server_time"].is_i64());
        assert_eq!(reply["persisted"], "state");
        assert_eq!(reply.as_object().unwrap().len(), 3);
    }
    task.abort();
    std::fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn rotation_migrates_override_to_config_and_survives_restart() {
    let dir = directory();
    let path = dir.join("config.json");
    let file = dir.join("relay-state.json");
    let start =
        |token: &str| router_with_config(&dir, token, &dir.join("absent"), Some(&path)).unwrap();
    let http = reqwest::Client::builder().no_proxy().build().unwrap();
    let (url, task) = serve(start("fixture")).await;
    // Missing config forces state fallback. Once writable, migrate to config.
    let old = "a".repeat(32);
    let new = "b".repeat(32);
    let body = Some(json!({"token":old}));
    let reply = api(&http, &url, "relay/token", "fixture", body, 200).await;
    assert_eq!(reply["persisted"], "state");
    assert_eq!(read_json(&file).unwrap()["auth_override"]["token"], old);
    atomic_json(&path, &json!({"token":"fixture","host":"localhost"})).unwrap();
    let body = Some(json!({"token":new}));
    let reply = api(&http, &url, "relay/token", &old, body, 200).await;
    assert_eq!(reply["persisted"], "config");
    let config = read_json(&path).unwrap();
    assert_eq!(config, json!({"token":new,"host":"localhost"}));
    assert!(read_json(&file).unwrap().get("auth_override").is_none());
    api(&http, &url, "settings", &old, None, 401).await;
    api(&http, &url, "settings", &new, None, 200).await;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        for p in [&file, &path] {
            assert_eq!(p.metadata().unwrap().permissions().mode() & 0o077, 0);
        }
    }
    task.abort();
    let (url, task) = serve(start(config["token"].as_str().unwrap())).await;
    api(&http, &url, "settings", &old, None, 401).await;
    api(&http, &url, "settings", &new, None, 200).await;
    task.abort();
    std::fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn fallback_uses_latest_config_hash_and_ignores_invalid_override() {
    let dir = directory();
    let path = dir.join("config.json");
    let file = dir.join("relay-state.json");
    atomic_json(&path, &json!({"token":"fixture"})).unwrap();
    let app = router_with_config(&dir, "fixture", &dir.join("absent"), Some(&path)).unwrap();
    let http = reqwest::Client::builder().no_proxy().build().unwrap();
    let (url, task) = serve(app).await;
    let base = "b".repeat(24);
    let active = "c".repeat(24);
    let body = Some(json!({"token":base}));
    let reply = api(&http, &url, "relay/token", "fixture", body, 200).await;
    assert_eq!(reply["persisted"], "config");
    assert!(!file.exists());
    std::fs::rename(&path, dir.join("saved.json")).unwrap();
    let body = Some(json!({"token":active}));
    let reply = api(&http, &url, "relay/token", &base, body, 200).await;
    assert_eq!(reply["persisted"], "state");
    let mut state = read_json(&file).unwrap();
    assert_eq!(state["auth_override"]["base_sha256"], token_hash(&base));
    task.abort();

    state["auth_override"]["token"] = json!(format!("{active} "));
    atomic_json(&file, &state).unwrap();
    let (url, task) = serve(router(&dir, &base, &dir.join("absent")).unwrap()).await;
    api(&http, &url, "settings", &base, None, 200).await;
    assert!(read_json(&file).unwrap().get("auth_override").is_none());
    task.abort();
    std::fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn state_override_is_private_and_yields_to_admin_reset() {
    let dir = directory();
    let file = dir.join("relay-state.json");
    let start = |token: &str| router(&dir, token, &dir.join("absent")).unwrap();
    let http = reqwest::Client::builder().no_proxy().build().unwrap();
    let (url, task) = serve(start("fixture")).await;
    let new = "a".repeat(24);
    let body = Some(json!({"token":new}));
    let reply = api(&http, &url, "relay/token", "fixture", body, 200).await;
    assert_eq!(reply["persisted"], "state");
    let hash = token_hash("fixture");
    assert_eq!(
        read_json(&file).unwrap()["auth_override"],
        json!({"token": new,"base_sha256":hash})
    );
    task.abort();
    let (url, task) = serve(start("fixture")).await;
    api(&http, &url, "settings", "fixture", None, 401).await;
    for path in ["relay/push", "health", "snapshot", "settings", "events"] {
        let body = (path == "relay/push").then(|| json!({}));
        let text = api(&http, &url, path, &new, body, 200).await.to_string();
        for secret in ["auth_override", "base_sha256", &hash, &new] {
            assert!(!text.contains(secret), "{path}");
        }
    }
    assert_eq!(read_json(&file).unwrap()["auth_override"]["token"], new);
    task.abort();
    let (url, task) = serve(start("admin-reset")).await;
    api(&http, &url, "settings", &new, None, 401).await;
    api(&http, &url, "settings", "admin-reset", None, 200).await;
    assert!(read_json(&file).unwrap().get("auth_override").is_none());
    task.abort();
    std::fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn failed_state_save_does_not_change_auth() {
    let dir = directory();
    let (url, task) = serve(router(&dir, "fixture", &dir.join("absent")).unwrap()).await;
    let http = reqwest::Client::builder().no_proxy().build().unwrap();
    std::fs::create_dir_all(dir.join("relay-state.json")).unwrap();
    let new = "b".repeat(32);
    let body = Some(json!({"token":new}));
    let reply = api(&http, &url, "relay/token", "fixture", body, 500).await;
    assert_eq!(reply, json!({"error":"state unavailable"}));
    api(&http, &url, "settings", "fixture", None, 200).await;
    api(&http, &url, "settings", &new, None, 401).await;
    std::fs::remove_dir(dir.join("relay-state.json")).unwrap();
    api(&http, &url, "relay/push", "fixture", Some(json!({})), 200).await;
    assert!(
        read_json(&dir.join("relay-state.json"))
            .unwrap()
            .get("auth_override")
            .is_none()
    );
    task.abort();
    std::fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn competing_rotations_recheck_the_bearer_under_lock() {
    let dir = directory();
    let relay = Arc::new(Relay::open(&dir, "fixture", Fcm::load(&dir.join("absent"))).unwrap());
    let old = HeaderValue::from_static("Bearer fixture");
    let (a, b) = tokio::join!(
        relay.clone().rotate(old.clone(), "a".repeat(32), 1),
        relay.clone().rotate(old, "b".repeat(32), 1)
    );
    assert!(matches!(
        (a, b),
        (Ok(_), Err(Error::Unauthorized)) | (Err(Error::Unauthorized), Ok(_))
    ));
    let saved = read_json(&dir.join("relay-state.json")).unwrap();
    let winner = saved["auth_override"]["token"].as_str().unwrap();
    assert!(
        relay
            .auth
            .read()
            .unwrap()
            .accepts(format!("Bearer {winner}").as_bytes())
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn concurrent_push_keeps_inflight_events_durable_and_delivers_nine_once() {
    use std::time::Duration;
    use tokio::{sync::Notify, time::timeout};
    let gate = Arc::new(Notify::new());
    let first = gate.clone();
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let receive = move |Json(body): Json<Value>| async move {
        let id = body["message"]["data"]["event_id"].as_str().unwrap();
        tx.send(id.to_owned()).unwrap();
        if id == "0" {
            first.notified().await;
        }
        StatusCode::OK
    };
    let fake = Router::new()
        .route(
            "/token",
            post(|| async { Json(json!({"access_token":"test"})) }),
        )
        .route("/v1/projects/test/messages:send", post(receive));
    let (url, task) = serve(fake).await;
    let dir = directory();
    let file = dir.join("relay-state.json");
    let open = || Arc::new(Relay::open(&dir, "fixture", Fcm::for_test(&url)).unwrap());
    let relay = open();
    relay
        .clone()
        .post(
            "fcm/register".into(),
            json!({"client_id":"a","fcm_token":"fixture_token_1234567890"}),
            1,
        )
        .await
        .unwrap();
    relay
        .clone()
        .post(
            "relay/push".into(),
            json!({"snapshot":{"recent_events":[]}}),
            2,
        )
        .await
        .unwrap();
    let events: Vec<_> = (0..9)
        .map(|i| json!({"event_id":i.to_string(),"title":"test","created_at":i}))
        .collect();
    let push = json!({"snapshot":{"recent_events":events}});
    relay
        .clone()
        .post("relay/push".into(), push.clone(), 10)
        .await
        .unwrap();
    let limit = Duration::from_secs(10);
    assert_eq!(timeout(limit, rx.recv()).await.unwrap().unwrap(), "0");
    relay
        .clone()
        .post("relay/push".into(), push.clone(), 11)
        .await
        .unwrap();
    let saved = read_json(&file).unwrap();
    assert_eq!(saved["fcm_pending_events"], json!(events));
    assert_eq!(saved["fcm_pushed_event_ids"], json!([]));
    gate.notify_one();
    drop(timeout(limit, relay.batch.lock()).await.unwrap());
    let saved = read_json(&file).unwrap();
    assert_eq!(saved["fcm_pending_events"], json!(&events[5..]));
    let restarted = open();
    restarted
        .clone()
        .post("relay/push".into(), push, 12)
        .await
        .unwrap();
    drop(timeout(limit, restarted.batch.lock()).await.unwrap());
    for i in 1..9 {
        assert_eq!(rx.try_recv().unwrap(), i.to_string());
    }
    assert!(rx.try_recv().is_err());
    assert_eq!(read_json(&file).unwrap()["fcm_pending_events"], json!([]));
    let result = restarted
        .clone()
        .post("test-push".into(), json!({"channel":"both"}), 13)
        .await
        .unwrap();
    assert_eq!(result["fcm_sent"], true);
    assert_eq!(result["queued"], true);
    assert_eq!(result["fcm_error"], Value::Null);
    assert_eq!(rx.try_recv().unwrap(), result["event_id"]);
    let echo = json!({"snapshot":{"recent_events":[{"event_id":result["event_id"],"created_at":13,"title":"PC"}]}});
    let reply = restarted
        .clone()
        .post("relay/push".into(), echo, 14)
        .await
        .unwrap();
    assert_eq!(
        reply["pending_commands"][0]["payload"]["event_id"],
        result["event_id"]
    );
    drop(timeout(limit, restarted.batch.lock()).await.unwrap());
    assert!(rx.try_recv().is_err());
    task.abort();
    std::fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn ack_write_failure_preserves_commands_and_fallbacks_on_disk_and_in_memory() {
    let dir = directory();
    let file = dir.join("relay-state.json");
    atomic_json(
        &file,
        &json!({"pending_commands":[{"type":"settings_patch","payload":{}}],
        "fcm_failed_event_ids":["event"]}),
    )
    .unwrap();
    let open = || Relay::open(&dir, "fixture", Fcm::load(&dir.join("absent"))).unwrap();
    let poll = json!({"ack_command_ids":[],"ack_failed_event_ids":[]});
    let first = Arc::new(open())
        .post("relay/push".into(), poll.clone(), 1)
        .await
        .unwrap();
    let id = first["pending_commands"][0]["command_id"].as_str().unwrap();
    let ack = json!({"ack_command_ids":[id],"ack_failed_event_ids":["event"]});
    let mut relay = open();
    relay.file = dir.clone();
    let relay = Arc::new(relay);
    assert!(matches!(
        relay
            .clone()
            .post("relay/push".into(), ack.clone(), 2)
            .await,
        Err(Error::Storage)
    ));
    let saved = read_json(&file).unwrap();
    assert_eq!(relay.state.lock().unwrap().persisted(), saved);
    assert_eq!(
        Arc::new(open())
            .post("relay/push".into(), poll, 1)
            .await
            .unwrap(),
        first
    );
    let reply = Arc::new(open())
        .post("relay/push".into(), ack, 2)
        .await
        .unwrap();
    assert_eq!(reply["pending_commands"], json!([]));
    assert_eq!(reply["fcm_status"]["failed_event_ids"], json!([]));
    std::fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn fcm_failure_survives_restart_and_drains_once() {
    let fake = Router::new()
        .route(
            "/token",
            post(|| async { Json(json!({"access_token":"test"})) }),
        )
        .route(
            "/v1/projects/test/messages:send",
            post(|| async { StatusCode::INTERNAL_SERVER_ERROR }),
        );
    let (url, task) = serve(fake).await;
    let dir = directory();
    let open = || Arc::new(Relay::open(&dir, "fixture", Fcm::for_test(&url)).unwrap());
    let relay = open();
    relay
        .clone()
        .post(
            "fcm/register".into(),
            json!({"fcm_token":"fixture_token_123456789"}),
            1,
        )
        .await
        .unwrap();
    let result = relay
        .post("test-push".into(), json!({"channel":"fcm"}), 2)
        .await
        .unwrap();
    assert_eq!(result["fcm_sent"], false);
    assert_eq!(result["fcm_error"], "fcm_http_500");
    for expected in [json!([result["event_id"]]), json!([])] {
        let reply = open()
            .post("relay/push".into(), json!({}), 3)
            .await
            .unwrap();
        assert_eq!(reply["fcm_status"]["failed_event_ids"], expected);
    }
    task.abort();
    std::fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn http_contract() {
    let dir = directory();
    let (url, task) = serve(router(&dir, "fixture", &dir.join("absent")).unwrap()).await;
    let http = reqwest::Client::builder().no_proxy().build().unwrap();
    let base = format!("{url}/api/v1");
    let health = http.get(format!("{base}/health")).send().await.unwrap();
    assert_eq!(health.headers()["cache-control"], "no-store");
    assert_eq!(health.json::<Value>().await.unwrap()["pc_online"], false);
    assert_eq!(
        http.get(format!("{base}/snapshot"))
            .send()
            .await
            .unwrap()
            .status(),
        401
    );
    for (method, path, body, status) in [
        ("GET", "unknown", json!({}), 404),
        ("GET", "events?limit=no", json!({}), 400),
        ("POST", "client/heartbeat", json!([]), 400),
        ("POST", "fcm/register", json!({"fcm_token":"short"}), 400),
        ("POST", "test-push", json!({"channel":"unknown"}), 400),
        ("POST", "test-push", json!({}), 200),
        ("GET", "settings", json!({}), 200),
        ("GET", "events?limit=0&since=-10", json!({}), 200),
        (
            "POST",
            "relay/push",
            json!({"payload":"x".repeat(2*1024*1024)}),
            400,
        ),
    ] {
        let res = http
            .request(method.parse().unwrap(), format!("{base}/{path}"))
            .bearer_auth("fixture")
            .json(&body)
            .send()
            .await
            .unwrap();
        assert_eq!(res.status(), status, "{path}");
        if path.starts_with("events?limit=0") {
            assert_eq!(
                res.json::<Value>().await.unwrap()["events"][0]["kind"],
                "test"
            );
        }
    }
    task.abort();
    std::fs::remove_dir_all(dir).unwrap();
}
