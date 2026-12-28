use crate::{App, now, pairing};
use axum::{
    Json, Router,
    body::to_bytes,
    extract::{ConnectInfo, Query, Request, State},
    http::{Method, StatusCode, Uri, header},
    response::{IntoResponse, Response},
};
use mana_core::config::safe_settings;
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    net::{IpAddr, SocketAddr},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use subtle::ConstantTimeEq;

const BODY_LIMIT: usize = 1024 * 1024;
const PAIRING_BODY_LIMIT: usize = 4096;
const AUTH_WINDOW: Duration = Duration::from_secs(30);
const MAX_FAILURES: usize = 16;

#[derive(Clone)]
struct Api {
    app: App,
    limiter: Arc<Mutex<Limiter>>,
}

#[derive(Default)]
struct Limiter {
    failures: HashMap<IpAddr, (Instant, usize)>,
}

#[derive(Clone)]
pub struct Peer {
    ip: IpAddr,
    port: Option<u16>,
}

impl Peer {
    pub fn new(addr: SocketAddr, stream: &tokio::net::TcpStream) -> Self {
        Self {
            ip: addr.ip(),
            port: stream.local_addr().ok().map(|addr| addr.port()),
        }
    }

    // Keep-alive connections can outlive the listener that accepted them.
    fn stale(&self, config: &Value) -> bool {
        config["server"]["port"]
            .as_u64()
            .is_some_and(|p| self.port.map(u64::from) != Some(p))
            || (config["server"]["host"] == "127.0.0.1" && !self.ip.is_loopback())
    }
}

impl
    axum::extract::connect_info::Connected<axum::serve::IncomingStream<'_, tokio::net::TcpListener>>
    for Peer
{
    fn connect_info(stream: axum::serve::IncomingStream<'_, tokio::net::TcpListener>) -> Self {
        Self::new(*stream.remote_addr(), stream.io())
    }
}

pub fn router(app: App) -> Router {
    // Only pairing accepts a bounded body before authentication.
    Router::new().fallback(handle).with_state(Api {
        app,
        limiter: Arc::default(),
    })
}

impl Limiter {
    fn check(&self, ip: IpAddr) -> Result<(), StatusCode> {
        if let Some((start, attempts)) = self.failures.get(&ip)
            && start.elapsed() < AUTH_WINDOW
            && *attempts >= MAX_FAILURES
        {
            return Err(StatusCode::TOO_MANY_REQUESTS);
        }
        Ok(())
    }

    fn verify<T>(
        &mut self,
        ip: IpAddr,
        authenticate: impl FnOnce() -> Result<T, StatusCode>,
    ) -> Result<T, StatusCode> {
        self.check(ip)?;
        let result = authenticate();
        if result.is_ok() {
            self.failures.remove(&ip);
        } else {
            self.failures
                .retain(|_, (start, _)| start.elapsed() < AUTH_WINDOW);
            if self.failures.len() < 4096 || self.failures.contains_key(&ip) {
                self.failures.entry(ip).or_insert((Instant::now(), 0)).1 += 1;
            }
        }
        result
    }
}

impl Api {
    fn authorize(&self, ip: IpAddr, req: &Request, config: &Value) -> Result<(), StatusCode> {
        let token = config["server"]["token"].as_str().unwrap_or("");
        let mut auth = req.headers().get_all(header::AUTHORIZATION).iter();
        let supplied = auth
            .next()
            .and_then(|v| v.as_bytes().strip_prefix(b"Bearer "));
        self.limiter.lock().unwrap().verify(ip, || {
            (!token.is_empty()
                && auth.next().is_none()
                && supplied.is_some_and(|s| bool::from(s.ct_eq(token.as_bytes()))))
            .then_some(())
            .ok_or(StatusCode::UNAUTHORIZED)
        })
    }

    async fn exchange(&self, peer: &Peer, req: Request) -> Result<Value, StatusCode> {
        self.limiter.lock().unwrap().check(peer.ip)?;
        let body = read_body(req.into_body(), PAIRING_BODY_LIMIT).await;
        // Recheck after the upload, before spending a code, even for concurrent requests.
        let config = self.limiter.lock().unwrap().verify(peer.ip, || {
            let obj = body?;
            let code = obj["code"].as_str().ok_or(StatusCode::BAD_REQUEST)?;
            self.app
                .pairing_config(code)
                .ok_or(StatusCode::UNAUTHORIZED)
        })?;
        if peer.stale(&config) {
            return Err(StatusCode::FORBIDDEN);
        }
        let token = config["server"]["token"]
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or(StatusCode::UNAUTHORIZED)?;
        let mut reply = json!({"ok":true,"name":pairing::pc_name()});
        if let Some(url) = pairing::remote(&config["relay"], token) {
            reply["remote"] = url.as_str().trim_end_matches('/').into();
        }
        if contains_secret(&config, &reply) {
            return Err(StatusCode::INTERNAL_SERVER_ERROR);
        }
        reply["token"] = token.into();
        Ok(reply)
    }
}

pub(crate) fn contains_secret(config: &Value, obj: &Value) -> bool {
    fn visit(value: &Value, field: &str, matches: &impl Fn(&str, &str) -> bool) -> bool {
        match value {
            Value::String(s) => matches(field, s),
            Value::Array(a) => a.iter().any(|v| visit(v, field, matches)),
            // Only Antigravity quota bucket names are data, not schema keys.
            Value::Object(m) => m.iter().any(|(k, v)| {
                (field == "quota" && matches("bucket_id", k)) || visit(v, k, matches)
            }),
            _ => false,
        }
    }
    let tokens = [
        &config["server"]["token"],
        &config["ntfy"]["token"],
        &config["relay"]["token"],
    ]
    .map(|v| v.as_str().map(str::trim).filter(|s| !s.is_empty()));
    // Topics can be ordinary words such as "codex", "quota" or "ok".
    let topic = config["ntfy"]["topic"].as_str().filter(|s| s.len() >= 12);
    visit(obj, "", &|field, s| {
        tokens.iter().flatten().any(|token| s.contains(*token))
            || (!matches!(field, "provider" | "kind" | "status" | "source" | "mode")
                && topic.is_some_and(|t| s.contains(t)))
    })
}

async fn handle(
    State(api): State<Api>,
    ConnectInfo(peer): ConnectInfo<Peer>,
    req: Request,
) -> Response {
    let config = api.app.config();
    let result = if peer.stale(&config) {
        Err(StatusCode::FORBIDDEN)
    } else if req.method() == Method::GET && req.uri().path() == "/api/v1/health" {
        Ok(
            json!({"ok":true,"app":"mana-moe-daemon","version":env!("CARGO_PKG_VERSION"),"server_time":now()}),
        )
    } else if req.method() == Method::POST && req.uri().path() == "/api/v1/pairing/exchange" {
        match api.exchange(&peer, req).await {
            // Only the successfully redeemed token may leave the response filter.
            Ok(reply) => return response(StatusCode::OK, reply),
            Err(code) => Err(code),
        }
    } else if let Err(code) = api.authorize(peer.ip, &req, &config) {
        Err(code)
    } else {
        dispatch(&api.app, &config, req).await
    };
    let (mut code, mut obj) = match result {
        Ok(body) => (StatusCode::OK, body),
        Err(code) => {
            let message = match code {
                StatusCode::NOT_FOUND => "not found",
                StatusCode::BAD_REQUEST => "invalid request",
                StatusCode::UNAUTHORIZED => "unauthorized",
                StatusCode::TOO_MANY_REQUESTS => "too many requests",
                _ => "operation failed",
            };
            (code, json!({"error":message}))
        }
    };
    if contains_secret(&config, &obj) {
        code = StatusCode::INTERNAL_SERVER_ERROR;
        obj = json!({});
    }
    response(code, obj)
}

fn response(code: StatusCode, obj: Value) -> Response {
    (code, [(header::CACHE_CONTROL, "no-store")], Json(obj)).into_response()
}

fn events(app: &App, uri: &Uri) -> Result<Value, StatusCode> {
    let Query(query) =
        Query::<Vec<(String, String)>>::try_from_uri(uri).map_err(|_| StatusCode::BAD_REQUEST)?;
    let number = |name: &str, default: i64| {
        query
            .iter()
            .find(|(k, v)| k == name && !v.is_empty())
            .map_or(Ok(default), |(_, v)| {
                v.trim().parse::<i64>().map_err(|_| StatusCode::BAD_REQUEST)
            })
    };
    let since = number("since", 0)?;
    let limit = number("limit", 50)?;
    if since < 0 || !(1..=200).contains(&limit) {
        return Err(StatusCode::BAD_REQUEST);
    }
    Ok(json!({"events":app.notifier.events(since,limit as usize)}))
}

fn operation_error(err: anyhow::Error) -> StatusCode {
    if err.is::<std::io::Error>() {
        StatusCode::INTERNAL_SERVER_ERROR
    } else {
        StatusCode::BAD_REQUEST
    }
}

async fn read_body(body: axum::body::Body, limit: usize) -> Result<Value, StatusCode> {
    let bytes = tokio::time::timeout(Duration::from_secs(10), to_bytes(body, limit))
        .await
        .map_err(|_| StatusCode::BAD_REQUEST)?
        .map_err(|_| StatusCode::BAD_REQUEST)?;
    serde_json::from_slice(&bytes).map_err(|_| StatusCode::BAD_REQUEST)
}

async fn dispatch(app: &App, config: &Value, req: Request) -> Result<Value, StatusCode> {
    let (parts, body) = req.into_parts();
    let path = parts.uri.path();
    match (parts.method, path) {
        (Method::GET, "/api/v1/snapshot") => return Ok(app.snapshot()),
        (Method::GET, "/api/v1/settings") => return Ok(safe_settings(config)),
        (Method::GET, "/api/v1/events") => return events(app, &parts.uri),
        (Method::PATCH, "/api/v1/settings")
        | (
            Method::POST,
            "/api/v1/client/heartbeat" | "/api/v1/test-push" | "/api/v1/antigravity/ingest",
        ) => (),
        _ => return Err(StatusCode::NOT_FOUND),
    }
    let obj = read_body(body, BODY_LIMIT).await?;
    // Reject a credential supplied verbatim as an extra input field too.
    let secret_key = ["server", "ntfy", "relay"]
        .iter()
        .filter_map(|section| config[*section]["token"].as_str())
        .any(|s| !s.is_empty() && obj.get(s).is_some())
        || config["ntfy"]["topic"]
            .as_str()
            .is_some_and(|t| t.len() >= 12 && obj.get(t).is_some());
    if !obj.is_object() || secret_key || contains_secret(config, &obj) {
        return Err(StatusCode::BAD_REQUEST);
    }
    match path {
        "/api/v1/settings" => app.patch(&obj).map_err(operation_error),
        "/api/v1/antigravity/ingest" => app.ingest(&obj).await.map_err(operation_error),
        "/api/v1/client/heartbeat" => {
            let id = obj["client_id"].as_str().unwrap_or("");
            if !(1..=128).contains(&id.len())
                || !id
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'))
            {
                return Err(StatusCode::BAD_REQUEST);
            }
            let ts = now();
            app.notifier.heartbeat(id, ts);
            Ok(json!({"ok":true,"server_time":ts}))
        }
        "/api/v1/test-push" => {
            let channel = obj["channel"].as_str().unwrap_or("");
            if !matches!(channel, "both" | "ntfy" | "event") {
                return Err(StatusCode::BAD_REQUEST);
            }
            let event =
                json!({"kind":"test","title":"Mana Moe test","message":"Test notification"});
            let item = app
                .notifier
                .record(app, &event, channel, now())
                .await
                .map_err(operation_error)?;
            Ok(json!({"ok":true,"event_id":item["event_id"],"ntfy_sent":item["delivered_ntfy"]}))
        }
        _ => Err(StatusCode::NOT_FOUND),
    }
}

#[cfg(test)]
mod tests;
