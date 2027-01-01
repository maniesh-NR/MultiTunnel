//! E116 companion foundation integration tests: exercise the production
//! handler over real loopback HTTP sockets with a real loopback mock
//! upstream (no test shim replacing the handler, no external network, no
//! real credentials).

use bytes::Bytes;
use http::{header, Request, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper::body::Incoming;
use hyper::service::service_fn;
use hyper_util::rt::TokioIo;
use mt_retrieval::companion::{serve, CompanionConfig, CompanionState};
use mt_service::{SettingsView, WebCompanionSettings};
use serde_json::json;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::task::JoinHandle;

const COMPANION_TOKEN: &str = "e116-companion-token-not-a-real-secret";
const SERVER_TOKEN: &str = "e116-server-token-not-a-real-secret";

fn temp_settings_path(tag: &str) -> PathBuf {
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    std::env::temp_dir().join(format!(
        "mt-e116-{tag}-{}-{nanos}-{seq}.json",
        std::process::id()
    ))
}

fn write_settings(tag: &str, wc: WebCompanionSettings) -> PathBuf {
    let view = SettingsView {
        web_companion: wc,
        ..SettingsView::default()
    };
    let path = temp_settings_path(tag);
    std::fs::write(
        &path,
        serde_json::to_vec(&view).expect("serialize settings"),
    )
    .expect("write settings");
    path
}

fn enabled_settings() -> WebCompanionSettings {
    WebCompanionSettings {
        enabled: true,
        mode: "auto".to_string(),
        backend: "auto".to_string(),
        allow_fallback: true,
    }
}

#[derive(Default)]
struct MockUpstream {
    hits: AtomicUsize,
    last_auth: Mutex<String>,
    last_path: Mutex<String>,
    last_body_len: AtomicUsize,
    delay_ms: AtomicU64,
    response_len: AtomicUsize,
}

impl MockUpstream {
    fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    fn hits(&self) -> usize {
        self.hits.load(Ordering::Relaxed)
    }

    async fn spawn(self: &Arc<Self>) -> (SocketAddr, JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind mock");
        let addr = listener.local_addr().expect("mock addr");
        let mock = Arc::clone(self);
        let handle = tokio::spawn(async move {
            loop {
                let Ok((stream, _)) = listener.accept().await else {
                    break;
                };
                let mock = Arc::clone(&mock);
                tokio::spawn(async move {
                    let svc = service_fn(move |req: Request<Incoming>| {
                        let mock = Arc::clone(&mock);
                        async move { Ok::<_, std::convert::Infallible>(mock.handle(req).await) }
                    });
                    let _ = hyper::server::conn::http1::Builder::new()
                        .serve_connection(TokioIo::new(stream), svc)
                        .await;
                });
            }
        });
        (addr, handle)
    }

    async fn handle(&self, req: Request<Incoming>) -> hyper::Response<Full<Bytes>> {
        self.hits.fetch_add(1, Ordering::Relaxed);
        *self.last_path.lock().expect("path lock") = req.uri().path().to_string();
        let auth = req
            .headers()
            .get(header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_string();
        *self.last_auth.lock().expect("auth lock") = auth;
        let body = req
            .into_body()
            .collect()
            .await
            .map(|c| c.to_bytes())
            .unwrap_or_default();
        self.last_body_len.store(body.len(), Ordering::Relaxed);
        let delay = self.delay_ms.load(Ordering::Relaxed);
        if delay > 0 {
            tokio::time::sleep(Duration::from_millis(delay)).await;
        }
        let response_len = self.response_len.load(Ordering::Relaxed);
        let payload = if response_len > 0 {
            Bytes::from(vec![b'x'; response_len])
        } else {
            Bytes::from_static(br#"{"ok":true,"upstream":"mock"}"#)
        };
        hyper::Response::builder()
            .status(StatusCode::OK)
            .header(header::CONTENT_TYPE, "application/json")
            .body(Full::new(payload))
            .expect("mock response")
    }
}

struct Limits {
    max_request: usize,
    max_response: usize,
    timeout_ms: u64,
    concurrency: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            max_request: 64 * 1024,
            max_response: 2 * 1024 * 1024,
            timeout_ms: 5_000,
            concurrency: 8,
        }
    }
}

async fn spawn_companion(
    settings: Option<PathBuf>,
    upstream: SocketAddr,
    limits: Limits,
) -> (SocketAddr, JoinHandle<()>) {
    let cfg = CompanionConfig::new(
        "127.0.0.1:0",
        &format!("http://{upstream}"),
        COMPANION_TOKEN.to_string(),
        SERVER_TOKEN.to_string(),
        settings,
    )
    .expect("valid companion config")
    .with_limits(
        limits.max_request,
        limits.max_response,
        Duration::from_millis(limits.timeout_ms),
        limits.concurrency,
    )
    .expect("valid limits");
    let state = CompanionState::new(cfg).expect("companion state");
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind companion");
    let addr = listener.local_addr().expect("companion addr");
    let handle = tokio::spawn(async move {
        let _ = serve(listener, state).await;
    });
    (addr, handle)
}

fn http_client() -> reqwest::Client {
    reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(5))
        .build()
        .expect("client")
}

fn assert_no_secrets(text: &str, context: &str) {
    assert!(
        !text.contains(COMPANION_TOKEN),
        "{context} leaked companion token: {text}"
    );
    assert!(
        !text.contains(SERVER_TOKEN),
        "{context} leaked server token: {text}"
    );
}

#[test]
fn loopback_and_upstream_validation_rejects_unsafe_config() {
    let ok = CompanionConfig::new(
        "127.0.0.1:17451",
        "http://127.0.0.1:17450",
        "c".into(),
        "s".into(),
        None,
    );
    assert!(ok.is_ok());
    assert_eq!(ok.expect("valid").upstream(), "http://127.0.0.1:17450");

    let v6 = CompanionConfig::new(
        "[::1]:17451",
        "http://[::1]:17450",
        "c".into(),
        "s".into(),
        None,
    );
    assert!(v6.is_ok());

    let localhost = CompanionConfig::new(
        "127.0.0.1:17451",
        "http://localhost:17450/",
        "c".into(),
        "s".into(),
        None,
    );
    assert!(localhost.is_ok());

    for bad_listen in [
        "0.0.0.0:17451",
        "[::]:17451",
        "192.168.1.5:17451",
        "not-an-address",
    ] {
        assert!(
            CompanionConfig::new(
                bad_listen,
                "http://127.0.0.1:17450",
                "c".into(),
                "s".into(),
                None
            )
            .is_err(),
            "listen {bad_listen} must be rejected"
        );
    }
    for bad_upstream in [
        "http://example.com:17450",
        "http://10.0.0.1:17450",
        "http://169.254.169.254:80",
        "http://user:pass@127.0.0.1:17450",
        "http://127.0.0.1:17450/mcp",
        "http://127.0.0.1:17450?x=1",
        "http://127.0.0.1:17450#frag",
        "ftp://127.0.0.1:17450",
        "not a url",
    ] {
        assert!(
            CompanionConfig::new(
                "127.0.0.1:17451",
                bad_upstream,
                "c".into(),
                "s".into(),
                None
            )
            .is_err(),
            "upstream {bad_upstream} must be rejected"
        );
    }
    assert!(CompanionConfig::new(
        "127.0.0.1:17451",
        "http://127.0.0.1:17450",
        "   ".into(),
        "s".into(),
        None
    )
    .is_err());
    assert!(CompanionConfig::new(
        "127.0.0.1:17451",
        "http://127.0.0.1:17450",
        "c".into(),
        String::new(),
        None
    )
    .is_err());

    let base = CompanionConfig::new(
        "127.0.0.1:17451",
        "http://127.0.0.1:17450",
        "c".into(),
        "s".into(),
        None,
    )
    .expect("base");
    assert!(base
        .clone()
        .with_limits(0, 1024, Duration::from_secs(1), 1)
        .is_err());
    assert!(base
        .clone()
        .with_limits(1024, 0, Duration::from_secs(1), 1)
        .is_err());
    assert!(base
        .clone()
        .with_limits(1024, 1024, Duration::from_millis(0), 1)
        .is_err());
    assert!(base
        .clone()
        .with_limits(1024, 1024, Duration::from_secs(121), 1)
        .is_err());
    assert!(base
        .with_limits(1024, 1024, Duration::from_secs(1), 0)
        .is_err());

    let debug = format!(
        "{:?}",
        CompanionConfig::new(
            "127.0.0.1:17451",
            "http://127.0.0.1:17450",
            COMPANION_TOKEN.into(),
            SERVER_TOKEN.into(),
            None
        )
        .expect("debug config")
    );
    assert_no_secrets(&debug, "CompanionConfig Debug");
}

#[test]
fn settings_defaults_are_safe_and_roundtrip() {
    let defaults = SettingsView::default();
    assert!(!defaults.web_companion.enabled, "companion defaults OFF");
    assert_eq!(defaults.web_companion.mode, "auto");
    assert_eq!(defaults.web_companion.backend, "auto");
    assert!(defaults.web_companion.allow_fallback);
    assert_eq!(defaults.web_companion.validate(), Ok(()));
    assert!(!defaults.qos_fair, "qos_fair default must remain OFF");
    assert!(
        !defaults.compression_enabled,
        "compression default must remain OFF"
    );
    assert_eq!(defaults.compression_mode, "automatic");
    assert_eq!(defaults.compression_algorithm, "automatic");

    let mut view = SettingsView {
        web_companion: enabled_settings(),
        ..SettingsView::default()
    };
    view.web_companion.mode = "manual".into();
    view.web_companion.backend = "solrr".into();
    assert!(view.web_companion.validate().is_err());
    view.web_companion.backend = "solverr".into();
    assert_eq!(view.web_companion.validate(), Ok(()));
    let json = serde_json::to_string(&view).expect("serialize");
    let back: SettingsView = serde_json::from_str(&json).expect("reload");
    assert_eq!(back.web_companion, view.web_companion);
    assert!(!back.qos_fair);
    assert!(!back.compression_enabled);

    let legacy = r#"{
        "theme_seed": 42,
        "dark_mode": false,
        "system_proxy": true,
        "merge_policy": "balanced",
        "autostart": false,
        "log_level": "info"
    }"#;
    let old: SettingsView = serde_json::from_str(legacy).expect("legacy load");
    assert_eq!(old.web_companion, WebCompanionSettings::default());
    assert!(!old.qos_fair);
    assert!(!old.compression_enabled);
}

#[tokio::test]
async fn healthz_is_unauthenticated_and_fails_closed_without_settings() {
    let mock = MockUpstream::new();
    let (mock_addr, mock_handle) = mock.spawn().await;
    let (addr, comp_handle) = spawn_companion(None, mock_addr, Limits::default()).await;
    let client = http_client();

    let health = client
        .get(format!("http://{addr}/healthz"))
        .send()
        .await
        .expect("healthz");
    assert_eq!(health.status(), 200);
    let text = health.text().await.expect("body");
    assert_no_secrets(&text, "/healthz");
    let body: serde_json::Value = serde_json::from_str(&text).expect("json");
    assert_eq!(body["status"], "ok");
    assert_eq!(body["master_enabled"], false);

    let no_auth = client
        .get(format!("http://{addr}/status"))
        .send()
        .await
        .expect("status");
    assert_eq!(no_auth.status(), 401);

    let status = client
        .get(format!("http://{addr}/status"))
        .bearer_auth(COMPANION_TOKEN)
        .send()
        .await
        .expect("status");
    assert_eq!(status.status(), 200);
    let text = status.text().await.expect("status body");
    assert_no_secrets(&text, "/status");
    let body: serde_json::Value = serde_json::from_str(&text).expect("status json");
    assert_eq!(body["active"], false);
    assert_eq!(body["settings_state"], "settings_not_configured");
    assert_eq!(body["upstream"], format!("http://{mock_addr}"));

    for path in ["/fetch", "/mcp"] {
        let resp = client
            .post(format!("http://{addr}{path}"))
            .bearer_auth(COMPANION_TOKEN)
            .json(&json!({"url": "http://example.invalid/"}))
            .send()
            .await
            .expect("blocked");
        assert_eq!(resp.status(), 503);
        let text = resp.text().await.expect("body");
        assert_no_secrets(&text, path);
        let body: serde_json::Value = serde_json::from_str(&text).expect("json");
        assert_eq!(body["error"]["class"], "master_off");
    }
    assert_eq!(mock.hits(), 0, "disabled companion must not reach upstream");

    comp_handle.abort();
    mock_handle.abort();
}

#[tokio::test]
async fn missing_or_invalid_settings_fail_closed() {
    let mock = MockUpstream::new();
    let (mock_addr, mock_handle) = mock.spawn().await;
    let client = http_client();

    let missing = temp_settings_path("missing");
    let bad_json = temp_settings_path("bad-json");
    std::fs::write(&bad_json, b"{ not json").expect("write bad json");
    let bad_mode = write_settings(
        "bad-mode",
        WebCompanionSettings {
            enabled: true,
            mode: "bogus".into(),
            backend: "auto".into(),
            allow_fallback: true,
        },
    );
    let bad_backend = write_settings(
        "bad-backend",
        WebCompanionSettings {
            enabled: true,
            mode: "manual".into(),
            backend: "bogus".into(),
            allow_fallback: true,
        },
    );
    let disabled = write_settings("disabled", WebCompanionSettings::default());

    let cases = vec![
        (missing, "settings_unreadable"),
        (bad_json.clone(), "settings_invalid"),
        (bad_mode.clone(), "settings_invalid"),
        (bad_backend.clone(), "settings_invalid"),
        (disabled.clone(), "off"),
    ];
    for (path, expected_state) in cases {
        let (addr, handle) = spawn_companion(Some(path), mock_addr, Limits::default()).await;
        let status = client
            .get(format!("http://{addr}/status"))
            .bearer_auth(COMPANION_TOKEN)
            .send()
            .await
            .expect("status");
        assert_eq!(status.status(), 200);
        let body: serde_json::Value =
            serde_json::from_str(&status.text().await.expect("status body")).expect("json");
        assert_eq!(body["active"], false, "state {expected_state}");
        assert_eq!(body["settings_state"], expected_state);
        let health: serde_json::Value = serde_json::from_str(
            &client
                .get(format!("http://{addr}/healthz"))
                .send()
                .await
                .expect("health")
                .text()
                .await
                .expect("body"),
        )
        .expect("health json");
        assert_eq!(health["master_enabled"], false);
        let resp = client
            .post(format!("http://{addr}/fetch"))
            .bearer_auth(COMPANION_TOKEN)
            .json(&json!({"url": "http://example.invalid/"}))
            .send()
            .await
            .expect("fetch");
        assert_eq!(resp.status(), 503);
        let text = resp.text().await.expect("body");
        let body: serde_json::Value = serde_json::from_str(&text).expect("json");
        assert_eq!(body["error"]["class"], "master_off");
        handle.abort();
    }
    assert_eq!(
        mock.hits(),
        0,
        "fail-closed companion must not reach upstream"
    );

    for p in [bad_json, bad_mode, bad_backend, disabled] {
        let _ = std::fs::remove_file(p);
    }
    mock_handle.abort();
}

#[tokio::test]
async fn auth_required_and_tokens_never_leaked() {
    let mock = MockUpstream::new();
    let (mock_addr, mock_handle) = mock.spawn().await;
    let path = write_settings("auth", enabled_settings());
    let (addr, handle) = spawn_companion(Some(path.clone()), mock_addr, Limits::default()).await;
    let client = http_client();

    for auth in [
        "Bearer wrong",
        "Bearer ",
        "Basic abc",
        "e116-companion-token-not-a-real-secret",
    ] {
        let resp = client
            .get(format!("http://{addr}/status"))
            .header(header::AUTHORIZATION, auth)
            .send()
            .await
            .expect("unauth");
        assert_eq!(resp.status(), 401, "auth {auth:?}");
        let text = resp.text().await.expect("body");
        assert_no_secrets(&text, "unauthorized response");
    }
    let missing = client
        .post(format!("http://{addr}/fetch"))
        .json(&json!({"url": "http://example.invalid/"}))
        .send()
        .await
        .expect("missing auth");
    assert_eq!(missing.status(), 401);
    assert_eq!(mock.hits(), 0);

    let ok = client
        .get(format!("http://{addr}/status"))
        .bearer_auth(COMPANION_TOKEN)
        .send()
        .await
        .expect("status");
    assert_eq!(ok.status(), 200);
    let text = ok.text().await.expect("status body");
    assert_no_secrets(&text, "/status");
    let body: serde_json::Value = serde_json::from_str(&text).expect("json");
    assert_eq!(body["active"], true);
    assert_eq!(body["settings_state"], "on");
    assert_eq!(body["settings"]["mode"], "auto");
    assert_eq!(body["settings"]["backend"], "auto");
    assert_eq!(body["settings"]["allow_fallback"], true);
    assert_eq!(body["diagnostics"]["unauthorized"], 5);

    let health = client
        .get(format!("http://{addr}/healthz"))
        .send()
        .await
        .expect("health");
    assert_no_secrets(&health.text().await.expect("health body"), "/healthz");

    let wrong_method = client
        .post(format!("http://{addr}/healthz"))
        .send()
        .await
        .expect("post healthz");
    assert_eq!(wrong_method.status(), 405);
    let unknown = client
        .get(format!("http://{addr}/admin"))
        .bearer_auth(COMPANION_TOKEN)
        .send()
        .await
        .expect("unknown");
    assert_eq!(unknown.status(), 404);
    let wrong_method = client
        .get(format!("http://{addr}/fetch"))
        .bearer_auth(COMPANION_TOKEN)
        .send()
        .await
        .expect("get fetch");
    assert_eq!(wrong_method.status(), 405);

    handle.abort();
    let _ = std::fs::remove_file(path);
    mock_handle.abort();
}

#[tokio::test]
async fn enabled_companion_proxies_fetch_and_mcp_with_server_token() {
    let mock = MockUpstream::new();
    let (mock_addr, mock_handle) = mock.spawn().await;
    let path = write_settings(
        "proxy",
        WebCompanionSettings {
            enabled: true,
            mode: "manual".into(),
            backend: "flaresolverr".into(),
            allow_fallback: false,
        },
    );
    let (addr, handle) = spawn_companion(Some(path.clone()), mock_addr, Limits::default()).await;
    let client = http_client();

    for endpoint in ["/fetch", "/mcp"] {
        let payload = json!({"url": "http://example.invalid/", "endpoint": endpoint});
        let resp = client
            .post(format!("http://{addr}{endpoint}"))
            .bearer_auth(COMPANION_TOKEN)
            .json(&payload)
            .send()
            .await
            .expect("proxy");
        assert_eq!(resp.status(), 200);
        let text = resp.text().await.expect("body");
        assert_no_secrets(&text, endpoint);
        let body: serde_json::Value = serde_json::from_str(&text).expect("json");
        assert_eq!(body["ok"], true);
        assert_eq!(*mock.last_path.lock().expect("path"), endpoint);
        let auth = mock.last_auth.lock().expect("auth").clone();
        assert_eq!(auth, format!("Bearer {SERVER_TOKEN}"));
        assert!(!auth.contains(COMPANION_TOKEN));
        let sent_len = payload.to_string().len();
        let _ = sent_len;
    }
    assert_eq!(mock.hits(), 2);
    assert!(mock.last_body_len.load(Ordering::Relaxed) > 0);

    let status = client
        .get(format!("http://{addr}/status"))
        .bearer_auth(COMPANION_TOKEN)
        .send()
        .await
        .expect("status");
    let text = status.text().await.expect("status body");
    assert_no_secrets(&text, "/status");
    let body: serde_json::Value = serde_json::from_str(&text).expect("json");
    assert_eq!(body["active"], true);
    assert_eq!(body["settings"]["mode"], "manual");
    assert_eq!(body["settings"]["backend"], "flaresolverr");
    assert_eq!(body["settings"]["allow_fallback"], false);
    assert_eq!(body["diagnostics"]["proxied"], 2);
    assert_eq!(body["diagnostics"]["upstream_failures"], 0);
    assert_eq!(body["limits"]["max_concurrency"], 8);
    assert!(
        !text.contains("token_not_a_real"),
        "status leaked token fragment"
    );

    handle.abort();
    let _ = std::fs::remove_file(path);
    mock_handle.abort();
}

#[tokio::test]
async fn request_size_limit_returns_413_declared_and_chunked() {
    let mock = MockUpstream::new();
    let (mock_addr, mock_handle) = mock.spawn().await;
    let path = write_settings("req-limit", enabled_settings());
    let limits = Limits {
        max_request: 64,
        ..Limits::default()
    };
    let (addr, handle) = spawn_companion(Some(path.clone()), mock_addr, limits).await;
    let client = http_client();

    let resp = client
        .post(format!("http://{addr}/fetch"))
        .bearer_auth(COMPANION_TOKEN)
        .header(header::CONTENT_TYPE, "application/json")
        .body(vec![b'x'; 512])
        .send()
        .await
        .expect("oversized");
    assert_eq!(resp.status(), 413);
    let body: serde_json::Value =
        serde_json::from_str(&resp.text().await.expect("body")).expect("json");
    assert_eq!(body["error"]["class"], "payload_too_large");

    let big = "x".repeat(256);
    let raw = format!(
        "POST /fetch HTTP/1.1\r\nHost: localhost\r\nAuthorization: Bearer {COMPANION_TOKEN}\r\nContent-Type: application/json\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n{:x}\r\n{big}\r\n0\r\n\r\n",
        big.len()
    );
    let mut stream = TcpStream::connect(addr).await.expect("raw connect");
    stream.write_all(raw.as_bytes()).await.expect("raw write");
    let mut response = String::new();
    stream
        .read_to_string(&mut response)
        .await
        .expect("raw read");
    assert!(
        response.starts_with("HTTP/1.1 413"),
        "chunked oversize response: {response}"
    );
    assert_no_secrets(&response, "413 response");
    assert_eq!(mock.hits(), 0, "oversized requests never reach upstream");

    handle.abort();
    let _ = std::fs::remove_file(path);
    mock_handle.abort();
}

#[tokio::test]
async fn response_size_limit_returns_502_safe_error() {
    let mock = MockUpstream::new();
    mock.response_len.store(256, Ordering::Relaxed);
    let (mock_addr, mock_handle) = mock.spawn().await;
    let path = write_settings("resp-limit", enabled_settings());
    let limits = Limits {
        max_response: 64,
        ..Limits::default()
    };
    let (addr, handle) = spawn_companion(Some(path.clone()), mock_addr, limits).await;
    let client = http_client();

    let resp = client
        .post(format!("http://{addr}/fetch"))
        .bearer_auth(COMPANION_TOKEN)
        .json(&json!({"url": "http://example.invalid/"}))
        .send()
        .await
        .expect("response limit");
    assert_eq!(resp.status(), 502);
    let text = resp.text().await.expect("body");
    assert_no_secrets(&text, "response limit");
    let body: serde_json::Value = serde_json::from_str(&text).expect("json");
    assert_eq!(body["error"]["class"], "upstream_response_too_large");
    assert!(text.len() < 256);

    handle.abort();
    let _ = std::fs::remove_file(path);
    mock_handle.abort();
}

#[tokio::test]
async fn upstream_timeout_returns_504_safe_error() {
    let mock = MockUpstream::new();
    mock.delay_ms.store(500, Ordering::Relaxed);
    let (mock_addr, mock_handle) = mock.spawn().await;
    let path = write_settings("timeout", enabled_settings());
    let limits = Limits {
        timeout_ms: 50,
        ..Limits::default()
    };
    let (addr, handle) = spawn_companion(Some(path.clone()), mock_addr, limits).await;
    let client = http_client();

    let started = std::time::Instant::now();
    let resp = client
        .post(format!("http://{addr}/fetch"))
        .bearer_auth(COMPANION_TOKEN)
        .json(&json!({"url": "http://example.invalid/"}))
        .send()
        .await
        .expect("timeout");
    let elapsed = started.elapsed();
    assert_eq!(resp.status(), 504);
    assert!(elapsed < Duration::from_secs(2), "elapsed {elapsed:?}");
    let text = resp.text().await.expect("body");
    assert_no_secrets(&text, "timeout response");
    assert!(
        !text.contains(&mock_addr.to_string()),
        "timeout response leaked upstream address: {text}"
    );
    let body: serde_json::Value = serde_json::from_str(&text).expect("json");
    assert_eq!(body["error"]["class"], "upstream_timeout");

    handle.abort();
    let _ = std::fs::remove_file(path);
    mock_handle.abort();
}

#[tokio::test]
async fn upstream_unreachable_returns_502_safe_error() {
    let dead = TcpListener::bind("127.0.0.1:0").await.expect("dead bind");
    let dead_addr = dead.local_addr().expect("dead addr");
    drop(dead);
    let path = write_settings("unreachable", enabled_settings());
    let (addr, handle) = spawn_companion(Some(path.clone()), dead_addr, Limits::default()).await;
    let client = http_client();

    let resp = client
        .post(format!("http://{addr}/fetch"))
        .bearer_auth(COMPANION_TOKEN)
        .json(&json!({"url": "http://example.invalid/"}))
        .send()
        .await
        .expect("unreachable");
    assert_eq!(resp.status(), 502);
    let text = resp.text().await.expect("body");
    assert_no_secrets(&text, "unreachable response");
    assert!(
        !text.contains(&dead_addr.to_string()),
        "unreachable response leaked upstream address: {text}"
    );
    assert!(text.len() < 256, "safe error must be small: {text}");
    let body: serde_json::Value = serde_json::from_str(&text).expect("json");
    assert_eq!(body["error"]["class"], "upstream_unreachable");

    handle.abort();
    let _ = std::fs::remove_file(path);
}

#[tokio::test]
async fn concurrency_limit_rejects_excess_requests() {
    let mock = MockUpstream::new();
    mock.delay_ms.store(300, Ordering::Relaxed);
    let (mock_addr, mock_handle) = mock.spawn().await;
    let path = write_settings("concurrency", enabled_settings());
    let limits = Limits {
        concurrency: 1,
        ..Limits::default()
    };
    let (addr, handle) = spawn_companion(Some(path.clone()), mock_addr, limits).await;
    let client = http_client();

    let first_client = client.clone();
    let first_url = format!("http://{addr}/fetch");
    let first = tokio::spawn(async move {
        first_client
            .post(first_url)
            .bearer_auth(COMPANION_TOKEN)
            .json(&json!({"n": 1}))
            .send()
            .await
            .expect("first")
            .status()
    });
    tokio::time::sleep(Duration::from_millis(80)).await;
    let second = client
        .post(format!("http://{addr}/fetch"))
        .bearer_auth(COMPANION_TOKEN)
        .json(&json!({"n": 2}))
        .send()
        .await
        .expect("second");
    assert_eq!(second.status(), 429);
    let text = second.text().await.expect("body");
    let body: serde_json::Value = serde_json::from_str(&text).expect("json");
    assert_eq!(body["error"]["class"], "concurrency_limit");
    assert_eq!(first.await.expect("join"), 200);

    let status = client
        .get(format!("http://{addr}/status"))
        .bearer_auth(COMPANION_TOKEN)
        .send()
        .await
        .expect("status");
    let body: serde_json::Value =
        serde_json::from_str(&status.text().await.expect("body")).expect("json");
    assert_eq!(body["diagnostics"]["rejected_concurrency"], 1);
    assert_eq!(body["diagnostics"]["proxied"], 1);

    handle.abort();
    let _ = std::fs::remove_file(path);
    mock_handle.abort();
}

#[tokio::test]
async fn companion_failure_does_not_affect_independent_loopback_traffic() {
    let echo_listener = TcpListener::bind("127.0.0.1:0").await.expect("echo bind");
    let echo_addr = echo_listener.local_addr().expect("echo addr");
    let echo_task = tokio::spawn(async move {
        loop {
            let Ok((mut stream, _)) = echo_listener.accept().await else {
                break;
            };
            tokio::spawn(async move {
                let (mut reader, mut writer) = stream.split();
                let _ = tokio::io::copy(&mut reader, &mut writer).await;
            });
        }
    });
    let mut existing = TcpStream::connect(echo_addr).await.expect("echo connect");
    existing.write_all(b"before").await.expect("write before");
    let mut buf = [0u8; 6];
    existing.read_exact(&mut buf).await.expect("read before");
    assert_eq!(&buf, b"before");

    let dead = TcpListener::bind("127.0.0.1:0").await.expect("dead bind");
    let dead_addr = dead.local_addr().expect("dead addr");
    drop(dead);
    let path = write_settings("isolation", enabled_settings());
    let (addr, handle) = spawn_companion(Some(path.clone()), dead_addr, Limits::default()).await;
    let client = http_client();
    let resp = client
        .post(format!("http://{addr}/fetch"))
        .bearer_auth(COMPANION_TOKEN)
        .json(&json!({"url": "http://example.invalid/"}))
        .send()
        .await
        .expect("failed companion fetch");
    assert_eq!(resp.status(), 502);

    handle.abort();
    let _ = handle.await;
    assert!(
        TcpStream::connect(addr).await.is_err(),
        "aborted companion listener must be closed"
    );

    existing.write_all(b"after!").await.expect("write after");
    let mut buf = [0u8; 6];
    existing.read_exact(&mut buf).await.expect("read after");
    assert_eq!(&buf, b"after!");
    let mut fresh = TcpStream::connect(echo_addr).await.expect("echo reconnect");
    fresh.write_all(b"fresh").await.expect("write fresh");
    let mut buf = [0u8; 5];
    fresh.read_exact(&mut buf).await.expect("read fresh");
    assert_eq!(&buf, b"fresh");

    let settings_raw = std::fs::read_to_string(&path).expect("settings intact");
    assert_no_secrets(&settings_raw, "settings file");
    let settings: SettingsView = serde_json::from_str(&settings_raw).expect("settings json");
    assert!(settings.web_companion.enabled);
    assert!(!settings.qos_fair);
    assert!(!settings.compression_enabled);

    let _ = std::fs::remove_file(path);
    echo_task.abort();
}
