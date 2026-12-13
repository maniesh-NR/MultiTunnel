//! mt-companion — MultiTunnel client-side companion endpoint (E75 §13/§15).
//!
//! Binds loopback only, requires its own bearer token (MT_COMPANION_TOKEN),
//! and proxies MCP/REST web-companion requests to the server-side gateway
//! (MT_COMPANION_UPSTREAM, default the ssh -L forward of 127.0.0.1:17450)
//! using the server token (MT_RETRIEVAL_TOKEN).
//!
//! The master toggle from settings.json (web_companion.enabled, default
//! OFF) is a REAL functional control: while OFF, /fetch and /mcp return
//! 503 master_off. Ordinary SOCKS/VLESS/REALITY/mt-bond traffic is never
//! touched. The server MCP gateway stays up independently of this toggle.

use hyper::body::Incoming;
use hyper::service::service_fn;
use hyper::Method;
use hyper_util::rt::TokioIo;
use mt_retrieval::config::{token_matches, token_sha256};
use mt_service::SettingsView;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tokio::net::TcpListener;

struct State {
    token_hash: [u8; 32],
    upstream: String,
    server_token: String,
    settings_path: Option<PathBuf>,
    client: reqwest::Client,
}

fn master_enabled(state: &State) -> bool {
    let Some(p) = &state.settings_path else {
        return true; // no settings file wired: companion process itself was started on purpose
    };
    match std::fs::read_to_string(p) {
        Ok(raw) => serde_json::from_str::<SettingsView>(&raw)
            .map(|s| s.web_companion.enabled)
            .unwrap_or(false), // unreadable/invalid settings -> fail CLOSED
        Err(_) => false,
    }
}

fn json_response(
    status: hyper::StatusCode,
    body: serde_json::Value,
) -> hyper::Response<http_body_util::Full<bytes::Bytes>> {
    hyper::Response::builder()
        .status(status)
        .header("content-type", "application/json")
        .body(http_body_util::Full::new(bytes::Bytes::from(
            serde_json::to_vec(&body).unwrap_or_else(|_| b"{}".to_vec()),
        )))
        .unwrap_or_else(|_| hyper::Response::new(http_body_util::Full::new(bytes::Bytes::new())))
}

async fn handle(
    state: Arc<State>,
    req: hyper::Request<Incoming>,
) -> Result<hyper::Response<http_body_util::Full<bytes::Bytes>>, std::convert::Infallible> {
    let path = req.uri().path().to_string();
    if path == "/healthz" {
        return Ok(json_response(
            hyper::StatusCode::OK,
            serde_json::json!({"status": "ok", "master_enabled": master_enabled(&state)}),
        ));
    }
    let auth = req
        .headers()
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .and_then(|h| h.strip_prefix("Bearer "))
        .map(|t| token_matches(t.trim(), &state.token_hash))
        .unwrap_or(false);
    if !auth {
        return Ok(json_response(
            hyper::StatusCode::UNAUTHORIZED,
            serde_json::json!({"error": {"class": "unauthorized", "message": "bearer token required"}}),
        ));
    }
    match (req.method().clone(), path.as_str()) {
        (Method::GET, "/status") => {
            let settings = state
                .settings_path
                .as_ref()
                .and_then(|p| std::fs::read_to_string(p).ok())
                .and_then(|raw| serde_json::from_str::<SettingsView>(&raw).ok())
                .map(|s| s.web_companion);
            Ok(json_response(
                hyper::StatusCode::OK,
                serde_json::json!({
                    "active": master_enabled(&state),
                    "settings": settings,
                    "upstream": state.upstream,
                }),
            ))
        }
        (Method::POST, "/fetch") | (Method::POST, "/mcp") => {
            if !master_enabled(&state) {
                return Ok(json_response(
                    hyper::StatusCode::SERVICE_UNAVAILABLE,
                    serde_json::json!({"error": {"class": "master_off", "message": "Web Access Companion master toggle is OFF"}}),
                ));
            }
            let body = http_body_util::BodyExt::collect(req.into_body())
                .await
                .map(|b| b.to_bytes())
                .unwrap_or_default();
            let upstream = format!("{}{}", state.upstream, path);
            let resp = state
                .client
                .post(upstream)
                .bearer_auth(&state.server_token)
                .header("content-type", "application/json")
                .body(body)
                .timeout(Duration::from_secs(90))
                .send()
                .await;
            match resp {
                Ok(r) => {
                    let status = hyper::StatusCode::from_u16(r.status().as_u16())
                        .unwrap_or(hyper::StatusCode::BAD_GATEWAY);
                    let bytes = r.bytes().await.unwrap_or_default();
                    Ok(hyper::Response::builder()
                        .status(status)
                        .header("content-type", "application/json")
                        .body(http_body_util::Full::new(bytes))
                        .unwrap_or_else(|_| {
                            hyper::Response::new(http_body_util::Full::new(bytes::Bytes::new()))
                        }))
                }
                Err(e) => Ok(json_response(
                    hyper::StatusCode::BAD_GATEWAY,
                    serde_json::json!({"error": {"class": "upstream_unreachable", "message": format!("{e}")}}),
                )),
            }
        }
        _ => Ok(json_response(
            hyper::StatusCode::NOT_FOUND,
            serde_json::json!({"error": {"class": "not_found", "message": "unknown endpoint"}}),
        )),
    }
}

#[tokio::main]
async fn main() {
    let listen =
        std::env::var("MT_COMPANION_LISTEN").unwrap_or_else(|_| "127.0.0.1:17451".to_string());
    if !listen.starts_with("127.0.0.1:") && !listen.starts_with("[::1]:") {
        eprintln!("mt-companion: refusing non-loopback listen {listen}");
        std::process::exit(1);
    }
    let token = match std::env::var("MT_COMPANION_TOKEN") {
        Ok(t) if !t.is_empty() => t,
        _ => {
            eprintln!("mt-companion: MT_COMPANION_TOKEN is required");
            std::process::exit(1);
        }
    };
    let server_token = std::env::var("MT_RETRIEVAL_TOKEN").unwrap_or_default();
    let upstream = std::env::var("MT_COMPANION_UPSTREAM")
        .unwrap_or_else(|_| "http://127.0.0.1:17450".to_string());
    let settings_path = std::env::var("MT_COMPANION_SETTINGS")
        .ok()
        .map(PathBuf::from);
    let addr: std::net::SocketAddr = match listen.parse() {
        Ok(a) => a,
        Err(e) => {
            eprintln!("mt-companion: bad listen addr: {e}");
            std::process::exit(1);
        }
    };
    let state = Arc::new(State {
        token_hash: token_sha256(&token),
        upstream: upstream.trim_end_matches('/').to_string(),
        server_token,
        settings_path,
        client: reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .unwrap_or_else(|_| reqwest::Client::new()),
    });
    let listener = TcpListener::bind(addr).await.unwrap_or_else(|e| {
        eprintln!("mt-companion: bind {addr}: {e}");
        std::process::exit(1);
    });
    eprintln!("mt-companion listening on {addr} (loopback, bearer auth; master toggle enforced from settings)");
    loop {
        let (stream, _) = listener.accept().await.unwrap_or_else(|_| {
            std::process::exit(1);
        });
        let state = state.clone();
        tokio::spawn(async move {
            let svc = service_fn(move |req| handle(state.clone(), req));
            let _ = hyper::server::conn::http1::Builder::new()
                .serve_connection(TokioIo::new(stream), svc)
                .await;
        });
    }
}
