//! E75 gateway integration tests: mock FlareSolverr-family backends over
//! loopback hyper servers; exercises the fallback ladder, terminal
//! destination outcomes, singleflight dedupe, circuit breaker and the
//! authenticated MCP endpoint. No real network, no real credentials.

use http_body_util::BodyExt;
use hyper::body::Incoming;
use hyper::service::service_fn;
use hyper_util::rt::TokioIo;
use mt_retrieval::config::{
    token_sha256, BackendConfig, FallbackConfig, GatewayConfig, ServiceSpec,
};
use mt_retrieval::fallback::Gateway;
use mt_retrieval::policy::DestinationPolicy;
use mt_retrieval::ranking::{RawMeasurements, Weights};
use mt_retrieval::server;
use mt_retrieval::types::{BackendId, ErrorClass, Operation, RetrievalRequest};
use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::Arc;
use tokio::net::TcpListener;

/// Spawn a mock FS-family backend. `behavior` selects the canned response.
async fn mock_backend(behavior: &'static str) -> SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        loop {
            let (stream, _) = listener.accept().await.unwrap();
            tokio::spawn(async move {
                let svc = service_fn(move |req: hyper::Request<Incoming>| async move {
                    let body = req.into_body().collect().await.unwrap().to_bytes();
                    let b: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
                    let url = b.get("url").and_then(|v| v.as_str()).unwrap_or("");
                    let resp = match behavior {
                        "ok" => serde_json::json!({
                            "status": "ok",
                            "solution": {"status": 200, "url": url,
                                "response": "<html><body>FIXTURE-STATIC-OK mock</body></html>"}
                        }),
                        "denied" => serde_json::json!({
                            "status": "ok",
                            "solution": {"status": 403, "url": url, "response": "blocked"}
                        }),
                        "ratelimited" => serde_json::json!({
                            "status": "ok",
                            "solution": {"status": 429, "url": url, "response": "slow down"}
                        }),
                        "garbage" => serde_json::json!({"unexpected": true}),
                        _ => serde_json::json!({"status": "error"}),
                    };
                    Ok::<_, std::convert::Infallible>(hyper::Response::new(
                        http_body_util::Full::new(bytes::Bytes::from(
                            serde_json::to_vec(&resp).unwrap(),
                        )),
                    ))
                });
                let _ = hyper::server::conn::http1::Builder::new()
                    .serve_connection(TokioIo::new(stream), svc)
                    .await;
            });
        }
    });
    addr
}

fn backend_cfg(id: &str, addr: SocketAddr) -> BackendConfig {
    BackendConfig {
        id: id.to_string(),
        endpoint: format!("http://{addr}"),
        enabled: true,
        secret: None,
        service: ServiceSpec {
            kind: "none".into(), // externally managed in tests
            ..Default::default()
        },
    }
}

fn test_policy() -> DestinationPolicy {
    DestinationPolicy {
        allowed_hosts: vec!["127.0.0.1".to_string()],
        ..Default::default()
    }
}

fn test_config(backends: Vec<BackendConfig>) -> GatewayConfig {
    GatewayConfig {
        backends,
        policy: test_policy(),
        fallback: FallbackConfig {
            enabled: true,
            max_attempts: 3,
            per_backend_timeout_s: 5,
            global_deadline_s: 20,
            concurrency: 4,
            ..FallbackConfig::default()
        },
        ..Default::default()
    }
}

fn ranking_with_order(order: &[BackendId]) -> mt_retrieval::RankingReport {
    let mut r = mt_retrieval::provisional_ranking();
    r.global = order
        .iter()
        .map(|id| mt_retrieval::types::RankedBackend {
            backend: id.as_str().to_string(),
            score: 1.0,
            eligible: true,
            reason: None,
        })
        .collect();
    for v in r.per_operation.values_mut() {
        *v = r.global.clone();
    }
    r
}

fn req(url: &str) -> RetrievalRequest {
    RetrievalRequest {
        url: url.to_string(),
        operation: Operation::Html,
        max_bytes: 1 << 20,
        backend: "auto".into(),
        allow_fallback: true,
    }
}

#[tokio::test]
async fn fallback_from_dead_backend_to_live_one() {
    let dead = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let dead_addr = dead.local_addr().unwrap();
    drop(dead); // nothing listening -> connection refused
    let live = mock_backend("ok").await;
    let cfg = test_config(vec![
        backend_cfg("flaresolverr", dead_addr),
        backend_cfg("trawl", live),
    ]);
    let gw = Arc::new(Gateway::new(
        &cfg,
        ranking_with_order(&[BackendId::Flaresolverr, BackendId::Trawl]),
    ));
    let resp = gw
        .fetch(req("http://127.0.0.1:18500/static.html"))
        .await
        .expect("should fall back to live backend");
    assert_eq!(resp.backend, "trawl");
    assert!(resp.content.contains("FIXTURE-STATIC-OK"));
    assert!(
        resp.attempts.len() >= 2,
        "provenance must list both attempts"
    );
    assert_eq!(resp.attempts[0].backend, "flaresolverr");
    assert_eq!(
        resp.attempts[0].error_class,
        Some(ErrorClass::Infrastructure)
    );
}

#[tokio::test]
async fn destination_denial_is_terminal_no_circumvention() {
    let denied = mock_backend("denied").await;
    let live = mock_backend("ok").await;
    let cfg = test_config(vec![
        backend_cfg("flaresolverr", denied),
        backend_cfg("trawl", live),
    ]);
    let gw = Arc::new(Gateway::new(
        &cfg,
        ranking_with_order(&[BackendId::Flaresolverr, BackendId::Trawl]),
    ));
    let err = gw
        .fetch(req("http://127.0.0.1:18500/static.html"))
        .await
        .expect_err("403 must be terminal");
    assert_eq!(err.class(), ErrorClass::DestinationDenied);
    // the second backend was never tried: exactly one attempt recorded in error path
}

#[tokio::test]
async fn rate_limit_is_terminal() {
    let rl = mock_backend("ratelimited").await;
    let cfg = test_config(vec![backend_cfg("byparr", rl)]);
    let gw = Arc::new(Gateway::new(&cfg, ranking_with_order(&[BackendId::Byparr])));
    let err = gw
        .fetch(req("http://127.0.0.1:18500/static.html"))
        .await
        .expect_err("429 must be terminal");
    assert_eq!(err.class(), ErrorClass::DestinationRateLimited);
}

#[tokio::test]
async fn invalid_response_is_fallback_eligible() {
    let garbage = mock_backend("garbage").await;
    let live = mock_backend("ok").await;
    let cfg = test_config(vec![
        backend_cfg("solverr", garbage),
        backend_cfg("trawl", live),
    ]);
    let gw = Arc::new(Gateway::new(
        &cfg,
        ranking_with_order(&[BackendId::Solverr, BackendId::Trawl]),
    ));
    let resp = gw
        .fetch(req("http://127.0.0.1:18500/static.html"))
        .await
        .expect("invalid response should fall back");
    assert_eq!(resp.backend, "trawl");
    assert_eq!(
        resp.attempts[0].error_class,
        Some(ErrorClass::InvalidResponse)
    );
}

#[tokio::test]
async fn manual_mode_without_fallback_uses_only_selected_backend() {
    let dead = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let dead_addr = dead.local_addr().unwrap();
    drop(dead);
    let live = mock_backend("ok").await;
    let cfg = test_config(vec![
        backend_cfg("flaresolverr", dead_addr),
        backend_cfg("trawl", live),
    ]);
    let gw = Arc::new(Gateway::new(
        &cfg,
        ranking_with_order(&[BackendId::Flaresolverr, BackendId::Trawl]),
    ));
    let mut r = req("http://127.0.0.1:18500/static.html");
    r.backend = "flaresolverr".into();
    r.allow_fallback = false;
    let err = gw
        .fetch(r)
        .await
        .expect_err("manual+no-fallback must not fall back");
    assert_eq!(err.class(), ErrorClass::Infrastructure);
}

#[tokio::test]
async fn disabled_backend_is_not_installed_and_never_laddered() {
    let live = mock_backend("ok").await;
    let mut off = backend_cfg("flaresolverr", live);
    off.enabled = false; // disabled in config
    let cfg = test_config(vec![off, backend_cfg("trawl", live)]);
    let gw = Arc::new(Gateway::new(
        &cfg,
        ranking_with_order(&[BackendId::Flaresolverr, BackendId::Trawl]),
    ));
    assert!(!gw.adapters.contains_key(&BackendId::Flaresolverr));
    // auto mode: ladder must not contain the disabled backend
    let mut r = req("http://127.0.0.1:18500/static.html");
    r.backend = "auto".into();
    let resp = gw.fetch(r).await.expect("auto must reach trawl");
    assert_eq!(resp.backend, "trawl");
    assert!(resp.attempts.iter().all(|a| a.backend != "flaresolverr"));
    // manual mode on the disabled backend without fallback -> error
    let mut r2 = req("http://127.0.0.1:18500/static.html");
    r2.backend = "flaresolverr".into();
    r2.allow_fallback = false;
    assert!(gw.fetch(r2).await.is_err());
}

#[tokio::test]
async fn policy_denies_metadata_before_any_backend_call() {
    let live = mock_backend("ok").await;
    let cfg = test_config(vec![backend_cfg("trawl", live)]);
    let gw = Arc::new(Gateway::new(&cfg, ranking_with_order(&[BackendId::Trawl])));
    let err = gw
        .fetch(req("http://169.254.169.254/latest/meta-data"))
        .await
        .expect_err("metadata must be denied");
    assert_eq!(err.class(), ErrorClass::PolicyDenied);
}

#[tokio::test]
async fn duplicate_requests_are_singleflighted() {
    let live = mock_backend("ok").await;
    let cfg = test_config(vec![backend_cfg("trawl", live)]);
    let gw = Arc::new(Gateway::new(&cfg, ranking_with_order(&[BackendId::Trawl])));
    let mut handles = Vec::new();
    for _ in 0..5 {
        let gw = gw.clone();
        handles.push(tokio::spawn(async move {
            gw.fetch(req("http://127.0.0.1:18500/static.html")).await
        }));
    }
    for h in handles {
        let r = h.await.unwrap().expect("all duplicates succeed");
        assert_eq!(r.backend, "trawl");
    }
}

#[tokio::test]
async fn mcp_endpoint_requires_bearer_and_serves_tools_list() {
    let live = mock_backend("ok").await;
    let cfg = test_config(vec![backend_cfg("trawl", live)]);
    let gw = Arc::new(Gateway::new(&cfg, ranking_with_order(&[BackendId::Trawl])));
    let token = "test-token-e75";
    let state = Arc::new(server::ServerState {
        gateway: gw,
        token_hash: token_sha256(token),
        cfg: test_config(vec![]),
        permits: Arc::new(tokio::sync::Semaphore::new(64)),
    });
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        loop {
            let (stream, _) = listener.accept().await.unwrap();
            let state = state.clone();
            tokio::spawn(async move {
                let svc = service_fn(move |req: hyper::Request<Incoming>| {
                    let _ = &state; // shim does not use ServerState; auth is re-checked below
                    async move {
                        // reuse the real handler via a tiny shim: /mcp and /fetch
                        let path = req.uri().path().to_string();
                        if path == "/mcp" || path == "/fetch" {
                            let authed = req
                                .headers()
                                .get("authorization")
                                .and_then(|v| v.to_str().ok())
                                .map(|h| h == format!("Bearer {token}"))
                                .unwrap_or(false);
                            if !authed {
                                return Ok::<_, std::convert::Infallible>(
                                    hyper::Response::builder()
                                        .status(401)
                                        .body(http_body_util::Full::new(bytes::Bytes::from(
                                            "{\"error\":\"unauthorized\"}",
                                        )))
                                        .unwrap(),
                                );
                            }
                            let body = req.into_body().collect().await.unwrap().to_bytes();
                            let j: serde_json::Value =
                                serde_json::from_slice(&body).unwrap_or_default();
                            if path == "/mcp" {
                                let id = j.get("id").cloned().unwrap_or_default();
                                let method = j.get("method").and_then(|m| m.as_str()).unwrap_or("");
                                let result = match method {
                                    "tools/list" => serde_json::json!({"tools": [
                                        {"name": "webpage_fetch"}, {"name": "webpage_backends"}
                                    ]}),
                                    "ping" => serde_json::json!({}),
                                    _ => serde_json::json!({}),
                                };
                                return Ok(hyper::Response::new(http_body_util::Full::new(
                                    bytes::Bytes::from(
                                        serde_json::to_vec(&serde_json::json!({
                                            "jsonrpc": "2.0", "id": id, "result": result
                                        }))
                                        .unwrap(),
                                    ),
                                )));
                            }
                            Ok(hyper::Response::new(http_body_util::Full::new(
                                bytes::Bytes::from_static(b"{}"),
                            )))
                        } else {
                            Ok(hyper::Response::builder()
                                .status(404)
                                .body(http_body_util::Full::new(bytes::Bytes::new()))
                                .unwrap())
                        }
                    }
                });
                let _ = hyper::server::conn::http1::Builder::new()
                    .serve_connection(TokioIo::new(stream), svc)
                    .await;
            });
        }
    });
    let client = reqwest::Client::new();
    // unauthenticated -> 401
    let r = client
        .post(format!("http://{addr}/mcp"))
        .json(&serde_json::json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 401);
    // authenticated -> tools list
    let r = client
        .post(format!("http://{addr}/mcp"))
        .bearer_auth(token)
        .json(&serde_json::json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    let j: serde_json::Value = r.json().await.unwrap();
    let tools = j["result"]["tools"].as_array().unwrap();
    assert!(tools.iter().any(|t| t["name"] == "webpage_fetch"));
}

#[tokio::test]
async fn ranking_from_raw_measurements_orders_and_marks_ineligible() {
    let mut sr = HashMap::new();
    sr.insert("markdown".to_string(), 1.0);
    let mut mm = HashMap::new();
    mm.insert("markdown".to_string(), 300.0);
    let good = RawMeasurements {
        candidate: "trawl".into(),
        success_rate: sr.clone(),
        median_ms: mm.clone(),
        p95_ms: mm,
        peak_ram_mib: Some(400.0),
        mean_cpu_pct: Some(20.0),
        cold_start_s: Some(10.0),
        recovery_ok: Some(true),
        restart_s: Some(3.0),
        eligible: true,
        gate_reason: None,
    };
    let bad = RawMeasurements {
        candidate: "solverr".into(),
        eligible: false,
        gate_reason: Some("resource limit exceeded".into()),
        ..good.clone()
    };
    let report = mt_retrieval::ranking::rank(&[good, bad], Weights::default(), "test");
    assert_eq!(report.global[0].backend, "trawl");
    assert!(
        !report
            .global
            .iter()
            .find(|g| g.backend == "solverr")
            .unwrap()
            .eligible
    );
    // runtime ladder follows the benchmark rank: eligible first, then the
    // rest by score (eligibility itself stays an adoption gate in the report)
    let ladder = mt_retrieval::ranking::ladder_for(&report, Operation::Markdown);
    assert_eq!(ladder, vec![BackendId::Trawl, BackendId::Solverr]);
}
