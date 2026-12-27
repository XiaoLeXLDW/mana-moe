mod fcm;
mod state;
#[cfg(test)]
mod tests;

use axum::{
    Json, Router,
    body::to_bytes,
    extract::{Request, State as Context},
    http::{HeaderValue, Method, StatusCode, header},
    response::{IntoResponse, Response},
};
use fcm::{Fcm, active_tokens};
use mana_core::{atomic_json, read_json};
use ring::digest::{SHA256, digest};
use serde_json::{Value, json};
use state::{Error, State};
use std::{
    io,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, RwLock},
};
use subtle::ConstantTimeEq;

struct Auth {
    bearer: String,
    startup_config_token_hash: String,
}

impl Auth {
    fn accepts(&self, supplied: &[u8]) -> bool {
        bool::from(self.bearer.as_bytes().ct_eq(supplied))
    }
}

fn valid_token(token: &str) -> bool {
    (16..=256).contains(&token.len()) && token.bytes().all(|b| b.is_ascii_graphic())
}

fn token_hash(token: &str) -> String {
    use std::fmt::Write;
    let mut hash = String::with_capacity(64);
    for byte in digest(&SHA256, token.as_bytes()).as_ref() {
        write!(hash, "{byte:02x}").unwrap();
    }
    hash
}

fn save_config_token(path: &Path, token: &str) -> io::Result<()> {
    let mut config = read_json(path)?;
    if !config.is_object() {
        return Err(io::ErrorKind::InvalidData.into());
    }
    config["token"] = json!(token);
    atomic_json(path, &config)
}

struct Relay {
    auth: RwLock<Auth>,
    config_path: Option<PathBuf>,
    file: PathBuf,
    state: Mutex<State>,
    batch: Arc<tokio::sync::Mutex<()>>,
    fcm: Fcm,
}

pub fn router(directory: &Path, token: &str, account: &Path) -> io::Result<Router> {
    router_with_config(directory, token, account, None)
}

pub fn router_with_config(
    directory: &Path,
    token: &str,
    account: &Path,
    config_path: Option<&Path>,
) -> io::Result<Router> {
    let mut relay = Relay::open(directory, token, Fcm::load(account))?;
    relay.config_path = config_path.map(Path::to_owned);
    Ok(Router::new().fallback(handle).with_state(Arc::new(relay)))
}

impl Relay {
    fn open(directory: &Path, token: &str, fcm: Fcm) -> io::Result<Self> {
        if token.trim().is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Relay config missing token",
            ));
        }
        let file = directory.join("relay-state.json");
        let mut data = match read_json(&file) {
            Ok(value) if value.is_object() => value,
            Ok(_) => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "Invalid relay state",
                ));
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => json!({}),
            Err(e) => return Err(e),
        };
        let startup_config_token_hash = token_hash(token);
        let saved = &data["auth_override"];
        let bearer = if let Some(active) = saved["token"].as_str()
            && valid_token(active)
            && saved["base_sha256"] == startup_config_token_hash
        {
            format!("Bearer {active}")
        } else {
            // An administrator changed the config token, or the override is invalid.
            let removed = data.as_object_mut().unwrap().remove("auth_override");
            if removed.is_some() && atomic_json(&file, &data).is_err() {
                // The next successful state update will also remove it on disk.
                eprintln!("Failed to remove stale relay auth override");
            }
            format!("Bearer {token}")
        };
        Ok(Self {
            auth: RwLock::new(Auth {
                bearer,
                startup_config_token_hash,
            }),
            config_path: None,
            file,
            state: Mutex::new(State::new(data, fcm.enabled())),
            batch: Arc::default(),
            fcm,
        })
    }

    async fn rotate(
        self: Arc<Self>,
        supplied: HeaderValue,
        token: String,
        now: i64,
    ) -> Result<Value, Error> {
        tokio::task::spawn_blocking(move || {
            let mut state = self.state.lock().map_err(|_| Error::Storage)?;
            // Another rotation may have won while we read the request body or waited for the lock.
            let mut auth = self.auth.write().map_err(|_| Error::Storage)?;
            if !auth.accepts(supplied.as_bytes()) {
                return Err(Error::Unauthorized);
            }
            let persisted = if self
                .config_path
                .as_deref()
                .is_some_and(|path| save_config_token(path, &token).is_ok())
            {
                let hash = token_hash(&token);
                if state.data.get("auth_override").is_some() {
                    let mut saved = state.persisted();
                    saved.as_object_mut().unwrap().remove("auth_override");
                    // A changed base already invalidates the old override on restart. If the
                    // base is unchanged we must durably remove it before acknowledging.
                    if atomic_json(&self.file, &saved).is_err() {
                        if hash == auth.startup_config_token_hash {
                            return Err(Error::Storage);
                        }
                        eprintln!("Failed to remove stale relay auth override");
                    }
                    state.data.as_object_mut().unwrap().remove("auth_override");
                }
                auth.startup_config_token_hash = hash;
                "config"
            } else {
                let mut saved = state.persisted();
                saved["auth_override"] =
                    json!({"token":token, "base_sha256":auth.startup_config_token_hash});
                atomic_json(&self.file, &saved).map_err(|_| Error::Storage)?;
                state.data["auth_override"] = saved["auth_override"].take();
                "state"
            };
            let mut old =
                std::mem::replace(&mut auth.bearer, format!("Bearer {token}")).into_bytes();
            old.fill(0);
            std::hint::black_box(old);
            Ok(json!({"ok":true, "server_time":now, "persisted":persisted}))
        })
        .await
        .map_err(|_| Error::Storage)?
    }

    // Serialize changes and publish atomically. A failed save must not drain the queue.
    async fn update<T: Send + 'static>(
        self: &Arc<Self>,
        change: impl FnOnce(&mut State) -> Result<T, Error> + Send + 'static,
    ) -> Result<T, Error> {
        let relay = self.clone();
        tokio::task::spawn_blocking(move || {
            let mut state = relay.state.lock().map_err(|_| Error::Storage)?;
            let before = state.clone();
            let result = change(&mut state).and_then(|value| {
                atomic_json(&relay.file, &state.data).map_err(|_| Error::Storage)?;
                Ok(value)
            });
            if result.is_err() {
                *state = before;
            }
            result
        })
        .await
        .map_err(|_| Error::Storage)?
    }

    async fn deliver(
        self: &Arc<Self>,
        tokens: Vec<String>,
        events: Vec<Value>,
    ) -> Result<(usize, Option<String>, usize), Error> {
        let delivery = self.fcm.dispatch(&tokens, &events).await;
        self.update(move |state| {
            state.finish_delivery(&events, &delivery)?;
            if delivery.last_delivery_at.is_some() || delivery.last_error.is_some() {
                state.last_error = delivery.last_error;
            }
            if delivery.last_delivery_at.is_some() {
                state.last_delivery_at = delivery.last_delivery_at;
            }
            Ok((
                delivery.sent,
                delivery.error,
                active_tokens(&state.data["fcm_tokens"]).len(),
            ))
        })
        .await
    }

    async fn post(self: Arc<Self>, path: String, body: Value, now: i64) -> Result<Value, Error> {
        // Overlapping pushes can still enqueue and ACK while a single batch is in flight.
        let batch = (path == "relay/push")
            .then(|| self.batch.clone().try_lock_owned().ok())
            .flatten();
        let (mut reply, tokens, full) = self
            .update(move |state| {
                let (reply, full) = match state.post(&path, &body, now) {
                    Ok(reply) => (reply, false),
                    // Reject the new snapshot without draining either ACK queue, but
                    // keep flushing existing work so the next upload can fit.
                    Err(Error::QueueFull) if path == "relay/push" => (
                        state::Reply {
                            events: state.next_batch(),
                            ..Default::default()
                        },
                        true,
                    ),
                    Err(error) => return Err(error),
                };
                Ok((reply, active_tokens(&state.data["fcm_tokens"]), full))
            })
            .await?;
        if !reply.events.is_empty() && (reply.synchronous || batch.is_some()) {
            if reply.synchronous || tokens.is_empty() || !self.fcm.enabled() {
                let (sent, error, count) = self.deliver(tokens, reply.events).await?;
                if reply.synchronous {
                    reply.body["fcm_sent"] = json!(sent > 0);
                    reply.body["fcm_devices"] = json!(count);
                    reply.body["fcm_error"] = json!(error);
                }
            } else {
                tokio::spawn(async move {
                    let _guard = batch;
                    if self.deliver(tokens, reply.events).await.is_err() {
                        eprintln!("Failed to persist FCM result");
                    }
                });
            }
        }
        if full {
            Err(Error::QueueFull)
        } else {
            Ok(reply.body)
        }
    }
}

fn response(status: StatusCode, data: Value) -> Response {
    (status, [(header::CACHE_CONTROL, "no-store")], Json(data)).into_response()
}

async fn handle(Context(relay): Context<Arc<Relay>>, request: Request) -> Response {
    let supplied = request
        .headers()
        .get(header::AUTHORIZATION)
        .map_or(&[][..], |v| v.as_bytes());
    let result = if (request.method() == Method::GET && request.uri().path() == "/api/v1/health")
        || relay.auth.read().is_ok_and(|auth| auth.accepts(supplied))
    {
        dispatch(relay, request).await
    } else {
        Err(Error::Unauthorized)
    };
    match result {
        Ok(body) => response(StatusCode::OK, body),
        Err(Error::Unauthorized) => {
            response(StatusCode::UNAUTHORIZED, json!({"error":"unauthorized"}))
        }
        Err(Error::Invalid) => {
            response(StatusCode::BAD_REQUEST, json!({"error":"invalid request"}))
        }
        Err(Error::Missing) => response(StatusCode::NOT_FOUND, json!({"error":"not found"})),
        Err(Error::QueueFull) => response(
            StatusCode::SERVICE_UNAVAILABLE,
            json!({"error":"queue full"}),
        ),
        Err(Error::Storage) => response(
            StatusCode::INTERNAL_SERVER_ERROR,
            json!({"error":"state unavailable"}),
        ),
    }
}

async fn dispatch(relay: Arc<Relay>, mut request: Request) -> Result<Value, Error> {
    let path = request
        .uri()
        .path()
        .strip_prefix("/api/v1/")
        .ok_or(Error::Missing)?
        .to_owned();
    let now = chrono::Utc::now().timestamp();
    match (request.method(), path.as_str()) {
        (&Method::GET, _) => {
            let (mut since, mut limit) = (0, 50);
            if path == "events" {
                let query =
                    axum::extract::Query::<Vec<(String, String)>>::try_from_uri(request.uri())
                        .map_err(|_| Error::Invalid)?;
                let param = |name: &str, default: i64| {
                    query
                        .iter()
                        .find(|(k, v)| k == name && !v.is_empty())
                        .map_or(Ok(default), |(_, v)| {
                            v.trim().parse::<i64>().map_err(|_| Error::Invalid)
                        })
                };
                since = param("since", 0)?.max(0);
                limit = param("limit", 50)?.clamp(1, 200) as usize;
            }
            relay
                .state
                .lock()
                .map_err(|_| Error::Storage)?
                .get(&path, since, limit, now)
        }
        (&Method::PATCH, "settings")
        | (
            &Method::POST,
            "relay/push" | "relay/token" | "client/heartbeat" | "fcm/register"
            | "antigravity/ingest" | "test-push",
        ) => {
            let supplied = request
                .headers_mut()
                .remove(header::AUTHORIZATION)
                .ok_or(Error::Unauthorized)?;
            let bytes = to_bytes(request.into_body(), 2 * 1024 * 1024)
                .await
                .map_err(|_| Error::Invalid)?;
            let body: Value = serde_json::from_slice(&bytes).map_err(|_| Error::Invalid)?;
            if !body.is_object() {
                return Err(Error::Invalid);
            }
            if path == "relay/token" {
                let token = body["token"]
                    .as_str()
                    .filter(|s| valid_token(s))
                    .ok_or(Error::Invalid)?;
                return relay.rotate(supplied, token.to_owned(), now).await;
            }
            tokio::spawn(relay.post(path, body, now))
                .await
                .map_err(|_| Error::Storage)?
        }
        _ => Err(Error::Missing),
    }
}
