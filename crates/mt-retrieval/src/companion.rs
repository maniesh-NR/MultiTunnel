//! E116 Web Companion foundation: local loopback-bound client-side endpoint.
//!
//! The companion is a strictly local, authenticated proxy in front of the
//! retrieval gateway reached through the existing SSH loopback forward
//! (default `127.0.0.1:17450`). Foundation rules enforced here:
//! - listen address AND upstream origin must be loopback; non-loopback
//!   values are rejected before a socket is bound;
//! - the master toggle lives in `settings.json` (`web_companion.enabled`,
//!   default OFF). Missing, unreadable or invalid settings fail CLOSED;
//! - every endpoint except `/healthz` requires `Authorization: Bearer`
//!   compared against sha256 (constant-time) and the companion's own token is
//!   never forwarded or logged; only the server token is sent upstream;
//! - request and response bodies are bounded, upstream requests have a
//!   bounded timeout and concurrency, redirects are never followed, and
//!   upstream errors are mapped to safe structured classes without echoing
//!   URLs, tokens or transport internals;
//! - the companion shares no state with the tunnel data plane: it cannot
//!   touch forwarding, the kill switch, adapter recovery, bonding, the
//!   system proxy or compression/QoS settings.

use crate::config::{token_matches, token_sha256};
use bytes::Bytes;
use http::{header, Method, Request, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper::body::Incoming;
use hyper::service::service_fn;
use hyper_util::rt::TokioIo;
use mt_service::{SettingsView, WebCompanionSettings};
use serde_json::json;
use std::fmt;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;
use thiserror::Error;
use tokio::net::TcpListener;
use tokio::sync::Semaphore;

pub const DEFAULT_LISTEN: &str = "127.0.0.1:17451";
pub const DEFAULT_UPSTREAM: &str = "http://127.0.0.1:17450";
pub const DEFAULT_MAX_REQUEST_BYTES: usize = 64 * 1024;
pub const DEFAULT_MAX_RESPONSE_BYTES: usize = 2 * 1024 * 1024;
pub const DEFAULT_UPSTREAM_TIMEOUT_MS: u64 = 90_000;
pub const DEFAULT_MAX_CONCURRENCY: usize = 8;

const MAX_REQUEST_LIMIT: usize = 8 * 1024 * 1024;
const MAX_RESPONSE_LIMIT: usize = 8 * 1024 * 1024;
const MAX_TIMEOUT_MS: u64 = 120_000;
const MAX_CONCURRENCY_LIMIT: usize = 64;

/// Configuration errors never embed token values or full untrusted URLs.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum CompanionError {
    #[error("invalid companion listen address")]
    InvalidListenAddress,
    #[error("companion listen address must be loopback")]
    NonLoopbackListen,
    #[error(
        "companion upstream must be a loopback http(s) origin without credentials, path or query"
    )]
    InvalidUpstream,
    #[error("MT_COMPANION_TOKEN is required")]
    MissingToken,
    #[error("MT_RETRIEVAL_TOKEN is required")]
    MissingServerToken,
    #[error("companion limit out of range: {0}")]
    InvalidLimit(&'static str),
    #[error("failed to construct companion HTTP client")]
    ClientBuild,
    #[error("failed to bind companion listen address")]
    BindFailed,
    #[error("companion listener stopped")]
    ServerStopped,
}

/// Validated companion configuration.
#[derive(Clone)]
pub struct CompanionConfig {
    listen: SocketAddr,
    upstream: String,
    token: String,
    server_token: String,
    settings_path: Option<PathBuf>,
    max_request_bytes: usize,
    max_response_bytes: usize,
    upstream_timeout: Duration,
    max_concurrency: usize,
}

impl fmt::Debug for CompanionConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CompanionConfig")
            .field("listen", &self.listen)
            .field("upstream", &self.upstream)
            .field("token", &"[redacted]")
            .field("server_token", &"[redacted]")
            .field("settings_path", &self.settings_path)
            .field("max_request_bytes", &self.max_request_bytes)
            .field("max_response_bytes", &self.max_response_bytes)
            .field("upstream_timeout", &self.upstream_timeout)
            .field("max_concurrency", &self.max_concurrency)
            .finish()
    }
}

impl CompanionConfig {
    /// Build a validated configuration. Both the listen address and the
    /// upstream origin must be loopback; credentials, query strings and
    /// paths on the upstream are rejected.
    pub fn new(
        listen: &str,
        upstream: &str,
        token: String,
        server_token: String,
        settings_path: Option<PathBuf>,
    ) -> Result<Self, CompanionError> {
        let listen: SocketAddr = listen
            .parse()
            .map_err(|_| CompanionError::InvalidListenAddress)?;
        if !listen.ip().is_loopback() {
            return Err(CompanionError::NonLoopbackListen);
        }
        let upstream = normalize_loopback_upstream(upstream)?;
        if token.trim().is_empty() {
            return Err(CompanionError::MissingToken);
        }
        if server_token.trim().is_empty() {
            return Err(CompanionError::MissingServerToken);
        }
        Ok(CompanionConfig {
            listen,
            upstream,
            token,
            server_token,
            settings_path,
            max_request_bytes: DEFAULT_MAX_REQUEST_BYTES,
            max_response_bytes: DEFAULT_MAX_RESPONSE_BYTES,
            upstream_timeout: Duration::from_millis(DEFAULT_UPSTREAM_TIMEOUT_MS),
            max_concurrency: DEFAULT_MAX_CONCURRENCY,
        })
    }

    /// Override the bounded request/response/timeout/concurrency limits.
    pub fn with_limits(
        mut self,
        max_request_bytes: usize,
        max_response_bytes: usize,
        upstream_timeout: Duration,
        max_concurrency: usize,
    ) -> Result<Self, CompanionError> {
        if !(1..=MAX_REQUEST_LIMIT).contains(&max_request_bytes) {
            return Err(CompanionError::InvalidLimit("max_request_bytes"));
        }
        if !(1..=MAX_RESPONSE_LIMIT).contains(&max_response_bytes) {
            return Err(CompanionError::InvalidLimit("max_response_bytes"));
        }
        let timeout_ms = upstream_timeout.as_millis();
        if timeout_ms == 0 || timeout_ms > u128::from(MAX_TIMEOUT_MS) {
            return Err(CompanionError::InvalidLimit("upstream_timeout"));
        }
        if !(1..=MAX_CONCURRENCY_LIMIT).contains(&max_concurrency) {
            return Err(CompanionError::InvalidLimit("max_concurrency"));
        }
        self.max_request_bytes = max_request_bytes;
        self.max_response_bytes = max_response_bytes;
        self.upstream_timeout = upstream_timeout;
        self.max_concurrency = max_concurrency;
        Ok(self)
    }

    pub fn listen(&self) -> SocketAddr {
        self.listen
    }

    pub fn upstream(&self) -> &str {
        &self.upstream
    }

    pub fn from_env() -> Result<Self, CompanionError> {
        let listen =
            std::env::var("MT_COMPANION_LISTEN").unwrap_or_else(|_| DEFAULT_LISTEN.to_string());
        let upstream =
            std::env::var("MT_COMPANION_UPSTREAM").unwrap_or_else(|_| DEFAULT_UPSTREAM.to_string());
        let token =
            std::env::var("MT_COMPANION_TOKEN").map_err(|_| CompanionError::MissingToken)?;
        let server_token =
            std::env::var("MT_RETRIEVAL_TOKEN").map_err(|_| CompanionError::MissingServerToken)?;
        let settings_path = std::env::var("MT_COMPANION_SETTINGS")
            .ok()
            .filter(|p| !p.trim().is_empty())
            .map(PathBuf::from);
        CompanionConfig::new(&listen, &upstream, token, server_token, settings_path)
    }
}

fn normalize_loopback_upstream(raw: &str) -> Result<String, CompanionError> {
    let url = url::Url::parse(raw).map_err(|_| CompanionError::InvalidUpstream)?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err(CompanionError::InvalidUpstream);
    }
    if !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err(CompanionError::InvalidUpstream);
    }
    if !matches!(url.path(), "" | "/") {
        return Err(CompanionError::InvalidUpstream);
    }
    let host = url.host().ok_or(CompanionError::InvalidUpstream)?;
    let loopback = match host {
        url::Host::Ipv4(ip) => ip.is_loopback(),
        url::Host::Ipv6(ip) => ip.is_loopback(),
        url::Host::Domain(domain) => domain.eq_ignore_ascii_case("localhost"),
    };
    if !loopback {
        return Err(CompanionError::InvalidUpstream);
    }
    Ok(url.origin().ascii_serialization())
}

// The constants above are validated by construction, but keep the defaults
// inside the documented ranges.
const _: () = assert!(DEFAULT_MAX_REQUEST_BYTES <= MAX_REQUEST_LIMIT);
const _: () = assert!(DEFAULT_MAX_RESPONSE_BYTES <= MAX_RESPONSE_LIMIT);
const _: () = assert!(DEFAULT_UPSTREAM_TIMEOUT_MS <= MAX_TIMEOUT_MS);
const _: () = assert!(DEFAULT_MAX_CONCURRENCY <= MAX_CONCURRENCY_LIMIT);

#[derive(Default)]
struct Counters {
    requests_total: AtomicU64,
    unauthorized: AtomicU64,
    master_off: AtomicU64,
    proxied: AtomicU64,
    upstream_failures: AtomicU64,
    rejected_payload: AtomicU64,
    rejected_concurrency: AtomicU64,
}

impl Counters {
    fn snapshot(&self) -> serde_json::Value {
        json!({
            "requests_total": self.requests_total.load(Ordering::Relaxed),
            "unauthorized": self.unauthorized.load(Ordering::Relaxed),
            "master_off": self.master_off.load(Ordering::Relaxed),
            "proxied": self.proxied.load(Ordering::Relaxed),
            "upstream_failures": self.upstream_failures.load(Ordering::Relaxed),
            "rejected_payload": self.rejected_payload.load(Ordering::Relaxed),
            "rejected_concurrency": self.rejected_concurrency.load(Ordering::Relaxed),
        })
    }
}

/// Shared local companion state. Holds only hashes of the companion bearer
/// token; the server token is used exclusively as an upstream Authorization
/// header and is never serialized, returned or logged.
pub struct CompanionState {
    token_hash: [u8; 32],
    upstream: String,
    server_token: String,
    settings_path: Option<PathBuf>,
    client: reqwest::Client,
    max_request_bytes: usize,
    max_response_bytes: usize,
    max_concurrency: usize,
    permits: Arc<Semaphore>,
    counters: Counters,
}

impl fmt::Debug for CompanionState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CompanionState")
            .field("upstream", &self.upstream)
            .field("settings_path", &self.settings_path)
            .field("max_request_bytes", &self.max_request_bytes)
            .field("max_response_bytes", &self.max_response_bytes)
            .field("max_concurrency", &self.max_concurrency)
            .finish_non_exhaustive()
    }
}

impl CompanionState {
    pub fn new(cfg: CompanionConfig) -> Result<Arc<Self>, CompanionError> {
        let client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(cfg.upstream_timeout)
            .build()
            .map_err(|_| CompanionError::ClientBuild)?;
        Ok(Arc::new(CompanionState {
            token_hash: token_sha256(&cfg.token),
            upstream: cfg.upstream,
            server_token: cfg.server_token,
            settings_path: cfg.settings_path,
            client,
            max_request_bytes: cfg.max_request_bytes,
            max_response_bytes: cfg.max_response_bytes,
            max_concurrency: cfg.max_concurrency,
            permits: Arc::new(Semaphore::new(cfg.max_concurrency)),
            counters: Counters::default(),
        }))
    }

    fn inspect_settings(&self) -> SettingsInspection {
        let Some(path) = &self.settings_path else {
            return SettingsInspection {
                enabled: false,
                state: "settings_not_configured",
                settings: None,
            };
        };
        let Ok(raw) = std::fs::read_to_string(path) else {
            return SettingsInspection {
                enabled: false,
                state: "settings_unreadable",
                settings: None,
            };
        };
        let Ok(view) = serde_json::from_str::<SettingsView>(&raw) else {
            return SettingsInspection {
                enabled: false,
                state: "settings_invalid",
                settings: None,
            };
        };
        if view.web_companion.validate().is_err() {
            return SettingsInspection {
                enabled: false,
                state: "settings_invalid",
                settings: None,
            };
        }
        SettingsInspection {
            enabled: view.web_companion.enabled,
            state: if view.web_companion.enabled {
                "on"
            } else {
                "off"
            },
            settings: Some(view.web_companion),
        }
    }
}

struct SettingsInspection {
    enabled: bool,
    state: &'static str,
    settings: Option<WebCompanionSettings>,
}

type CompanionResponse = hyper::Response<Full<Bytes>>;

fn json_response(status: StatusCode, body: serde_json::Value) -> CompanionResponse {
    let bytes = serde_json::to_vec(&body).unwrap_or_else(|_| b"{}".to_vec());
    hyper::Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, "application/json")
        .body(Full::new(Bytes::from(bytes)))
        .unwrap_or_else(|_| hyper::Response::new(Full::new(Bytes::from_static(b"{}"))))
}

fn error_response(
    status: StatusCode,
    class: &'static str,
    message: &'static str,
) -> CompanionResponse {
    json_response(
        status,
        json!({"error": {"class": class, "message": message}}),
    )
}

fn authorized(req: &Request<Incoming>, token_hash: &[u8; 32]) -> bool {
    req.headers()
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|h| h.strip_prefix("Bearer "))
        .map(|t| token_matches(t.trim(), token_hash))
        .unwrap_or(false)
}

enum BodyRead {
    Ok(Vec<u8>),
    TooLarge,
    Malformed,
}

async fn read_bounded_body(req: Request<Incoming>, max: usize) -> BodyRead {
    let mut body = req.into_body();
    let mut buf: Vec<u8> = Vec::new();
    loop {
        match body.frame().await {
            None => return BodyRead::Ok(buf),
            Some(Ok(frame)) => {
                if let Ok(data) = frame.into_data() {
                    if data.len() > max.saturating_sub(buf.len()) {
                        return BodyRead::TooLarge;
                    }
                    buf.extend_from_slice(&data);
                }
            }
            Some(Err(_)) => return BodyRead::Malformed,
        }
    }
}

async fn proxy_request(
    state: Arc<CompanionState>,
    req: Request<Incoming>,
    path: &str,
) -> CompanionResponse {
    let inspection = state.inspect_settings();
    if !inspection.enabled {
        state.counters.master_off.fetch_add(1, Ordering::Relaxed);
        return error_response(
            StatusCode::SERVICE_UNAVAILABLE,
            "master_off",
            "Web Access Companion master toggle is OFF",
        );
    }
    let Ok(_permit) = state.permits.clone().try_acquire_owned() else {
        state
            .counters
            .rejected_concurrency
            .fetch_add(1, Ordering::Relaxed);
        return error_response(
            StatusCode::TOO_MANY_REQUESTS,
            "concurrency_limit",
            "companion request concurrency limit reached",
        );
    };
    let declared_too_large = req
        .headers()
        .get(header::CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.parse::<usize>().ok())
        .is_some_and(|len| len > state.max_request_bytes);
    if declared_too_large {
        state
            .counters
            .rejected_payload
            .fetch_add(1, Ordering::Relaxed);
        return error_response(
            StatusCode::PAYLOAD_TOO_LARGE,
            "payload_too_large",
            "request body exceeded companion limit",
        );
    }
    let body = match read_bounded_body(req, state.max_request_bytes).await {
        BodyRead::Ok(body) => body,
        BodyRead::TooLarge => {
            state
                .counters
                .rejected_payload
                .fetch_add(1, Ordering::Relaxed);
            return error_response(
                StatusCode::PAYLOAD_TOO_LARGE,
                "payload_too_large",
                "request body exceeded companion limit",
            );
        }
        BodyRead::Malformed => {
            return error_response(
                StatusCode::BAD_REQUEST,
                "bad_request",
                "could not read request body",
            );
        }
    };
    let url = format!("{}{}", state.upstream, path);
    let sent = state
        .client
        .post(url)
        .bearer_auth(&state.server_token)
        .header(header::CONTENT_TYPE, "application/json")
        .body(body)
        .send()
        .await;
    let mut response = match sent {
        Ok(resp) => resp,
        Err(e) => {
            state
                .counters
                .upstream_failures
                .fetch_add(1, Ordering::Relaxed);
            tracing::warn!(
                class = if e.is_timeout() {
                    "timeout"
                } else {
                    "unreachable"
                },
                "companion upstream request failed"
            );
            return if e.is_timeout() {
                error_response(
                    StatusCode::GATEWAY_TIMEOUT,
                    "upstream_timeout",
                    "retrieval upstream timed out",
                )
            } else {
                error_response(
                    StatusCode::BAD_GATEWAY,
                    "upstream_unreachable",
                    "retrieval upstream is not reachable",
                )
            };
        }
    };
    let status =
        StatusCode::from_u16(response.status().as_u16()).unwrap_or(StatusCode::BAD_GATEWAY);
    let mut payload: Vec<u8> = Vec::new();
    loop {
        match response.chunk().await {
            Ok(Some(chunk)) => {
                if chunk.len() > state.max_response_bytes.saturating_sub(payload.len()) {
                    state
                        .counters
                        .upstream_failures
                        .fetch_add(1, Ordering::Relaxed);
                    return error_response(
                        StatusCode::BAD_GATEWAY,
                        "upstream_response_too_large",
                        "retrieval upstream response exceeded companion limit",
                    );
                }
                payload.extend_from_slice(&chunk);
            }
            Ok(None) => break,
            Err(e) => {
                state
                    .counters
                    .upstream_failures
                    .fetch_add(1, Ordering::Relaxed);
                return if e.is_timeout() {
                    error_response(
                        StatusCode::GATEWAY_TIMEOUT,
                        "upstream_timeout",
                        "retrieval upstream timed out",
                    )
                } else {
                    error_response(
                        StatusCode::BAD_GATEWAY,
                        "upstream_error",
                        "retrieval upstream failed",
                    )
                };
            }
        }
    }
    state.counters.proxied.fetch_add(1, Ordering::Relaxed);
    hyper::Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, "application/json")
        .body(Full::new(Bytes::from(payload)))
        .unwrap_or_else(|_| {
            error_response(
                StatusCode::BAD_GATEWAY,
                "upstream_error",
                "retrieval upstream failed",
            )
        })
}

/// Production request handler. `/healthz` is unauthenticated and returns
/// only liveness plus the master-toggle state; every other surface requires
/// the companion bearer token.
pub async fn handle(
    state: Arc<CompanionState>,
    req: Request<Incoming>,
) -> Result<CompanionResponse, std::convert::Infallible> {
    let path = req.uri().path().to_string();
    let method = req.method().clone();
    if path == "/healthz" {
        if method != Method::GET {
            return Ok(error_response(
                StatusCode::METHOD_NOT_ALLOWED,
                "method_not_allowed",
                "method not allowed",
            ));
        }
        let inspection = state.inspect_settings();
        return Ok(json_response(
            StatusCode::OK,
            json!({"status": "ok", "master_enabled": inspection.enabled}),
        ));
    }
    state
        .counters
        .requests_total
        .fetch_add(1, Ordering::Relaxed);
    if !authorized(&req, &state.token_hash) {
        state.counters.unauthorized.fetch_add(1, Ordering::Relaxed);
        return Ok(error_response(
            StatusCode::UNAUTHORIZED,
            "unauthorized",
            "bearer token required",
        ));
    }
    let response = match (method, path.as_str()) {
        (Method::GET, "/status") => {
            let inspection = state.inspect_settings();
            json_response(
                StatusCode::OK,
                json!({
                    "service": {
                        "name": "mt-companion",
                        "version": env!("CARGO_PKG_VERSION"),
                    },
                    "active": inspection.enabled,
                    "settings_state": inspection.state,
                    "settings": inspection.settings,
                    "upstream": state.upstream,
                    "limits": {
                        "max_request_bytes": state.max_request_bytes,
                        "max_response_bytes": state.max_response_bytes,
                        "max_concurrency": state.max_concurrency,
                    },
                    "diagnostics": state.counters.snapshot(),
                }),
            )
        }
        (Method::POST, "/fetch") | (Method::POST, "/mcp") => {
            proxy_request(Arc::clone(&state), req, &path).await
        }
        (Method::GET | Method::POST, "/status" | "/fetch" | "/mcp") => error_response(
            StatusCode::METHOD_NOT_ALLOWED,
            "method_not_allowed",
            "method not allowed",
        ),
        _ => error_response(StatusCode::NOT_FOUND, "not_found", "unknown endpoint"),
    };
    Ok(response)
}

/// Serve the companion on an already-bound loopback listener. Kept public
/// so integration tests exercise the exact production handler over real
/// loopback sockets.
pub async fn serve(listener: TcpListener, state: Arc<CompanionState>) -> std::io::Result<()> {
    loop {
        let (stream, _) = listener.accept().await?;
        let state = Arc::clone(&state);
        tokio::spawn(async move {
            let svc = service_fn(move |req| {
                let state = Arc::clone(&state);
                handle(state, req)
            });
            let _ = hyper::server::conn::http1::Builder::new()
                .serve_connection(TokioIo::new(stream), svc)
                .await;
        });
    }
}

/// Binary entry point: validate environment, bind loopback, serve.
pub async fn run_from_env() -> Result<(), CompanionError> {
    let cfg = CompanionConfig::from_env()?;
    let listen = cfg.listen();
    let state = CompanionState::new(cfg)?;
    let listener = TcpListener::bind(listen)
        .await
        .map_err(|_| CompanionError::BindFailed)?;
    let bound = listener.local_addr().unwrap_or(listen);
    eprintln!(
        "mt-companion listening on {bound} (loopback, bearer auth; master toggle enforced from settings)"
    );
    serve(listener, state)
        .await
        .map_err(|_| CompanionError::ServerStopped)
}
