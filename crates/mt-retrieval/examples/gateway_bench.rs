//! E117 local gateway benchmark: exercises the production gateway handler over
//! real loopback sockets with a loopback mock FlareSolverr backend.
//! No external network, no real credentials; emits CSV on stdout.

use bytes::Bytes;
use http::{header, Request, StatusCode};
use http_body_util::Full;
use hyper::body::Incoming;
use hyper::service::service_fn;
use hyper_util::rt::TokioIo;
use mt_retrieval::build_gateway;
use mt_retrieval::config::GatewayConfig;
use mt_retrieval::server::run_server;
use mt_retrieval::types::{Operation, RetrievalRequest};
use serde_json::json;
use std::net::SocketAddr;
use std::time::{Duration, Instant};
use tokio::net::TcpListener;

const TOKEN: &str = "e117-bench-gateway-token";
const RESPONSE_HTML: &str = "<html><body>benchmark payload</body></html>";

async fn spawn_mock_backend() -> SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind mock backend");
    let addr = listener.local_addr().expect("mock addr");
    tokio::spawn(async move {
        loop {
            let Ok((stream, _)) = listener.accept().await else {
                break;
            };
            tokio::spawn(async move {
                let svc = service_fn(move |_req: Request<Incoming>| async move {
                    let solution = json!({"solution": {"status": 200, "url": "http://127.0.0.1:18500/", "response": RESPONSE_HTML}});
                    Ok::<_, std::convert::Infallible>(
                        hyper::Response::builder()
                            .status(StatusCode::OK)
                            .header(header::CONTENT_TYPE, "application/json")
                            .body(Full::new(Bytes::from(
                                serde_json::to_vec(&solution).unwrap(),
                            )))
                            .expect("mock response"),
                    )
                });
                let _ = hyper::server::conn::http1::Builder::new()
                    .serve_connection(TokioIo::new(stream), svc)
                    .await;
            });
        }
    });
    addr
}

fn make_config(backend_addr: SocketAddr) -> GatewayConfig {
    use mt_retrieval::config::BackendConfig;
    let mut cfg = GatewayConfig {
        bind: "127.0.0.1".to_string(),
        ..GatewayConfig::default()
    };
    cfg.port = 0; // unused; we bind manually below via run_server? run_server binds cfg.port
    cfg.backends = vec![BackendConfig {
        id: "trawl".to_string(),
        endpoint: format!("http://{backend_addr}"),
        enabled: true,
        secret: None,
        service: Default::default(),
    }];
    cfg.policy.allowed_hosts = vec!["127.0.0.1".to_string(), "localhost".to_string()];
    cfg.policy.allow_private_for_allowed = true;
    cfg.fallback.concurrency = 8;
    cfg
}

#[tokio::main]
async fn main() {
    let backend_addr = spawn_mock_backend().await;
    let cfg = make_config(backend_addr);
    // bind gateway on ephemeral port by overriding port after picking one
    let gw_listener = TcpListener::bind("127.0.0.1:0").await.expect("bind gw");
    let gw_addr = gw_listener.local_addr().expect("gw addr");
    drop(gw_listener);
    let mut cfg = cfg;
    cfg.port = gw_addr.port();
    let token = TOKEN.to_string();
    let gateway = build_gateway(&cfg).expect("gateway");
    // run server in background
    let server_handle = tokio::spawn(async move {
        let _ = run_server(cfg, token.clone(), gateway).await;
    });
    // wait for bind
    tokio::time::sleep(Duration::from_millis(300)).await;

    let client = reqwest::Client::builder()
        .pool_max_idle_per_host(16)
        .timeout(Duration::from_secs(10))
        .build()
        .expect("client");
    let base = format!("http://{gw_addr}");

    println!("scenario,payload_bytes,concurrency,requests,errors,elapsed_ms,rps,mean_us,p50_us,p95_us,p99_us,max_us");

    // healthz
    {
        let mut samples = Vec::new();
        let mut errors = 0;
        let started = Instant::now();
        for _ in 0..2000 {
            let t = Instant::now();
            match client.get(format!("{base}/healthz")).send().await {
                Ok(r) if r.status().is_success() => {
                    let _ = r.bytes().await;
                    samples.push(t.elapsed().as_micros() as u64);
                }
                _ => errors += 1,
            }
        }
        print_stats(
            "healthz_sequential",
            0,
            1,
            2000,
            errors,
            started.elapsed(),
            &mut samples,
        );
    }
    // admin/backends
    {
        let mut samples = Vec::new();
        let mut errors = 0;
        let started = Instant::now();
        for _ in 0..2000 {
            let t = Instant::now();
            match client
                .get(format!("{base}/admin/backends"))
                .bearer_auth(TOKEN)
                .send()
                .await
            {
                Ok(r) if r.status().is_success() => {
                    let _ = r.bytes().await;
                    samples.push(t.elapsed().as_micros() as u64);
                }
                _ => errors += 1,
            }
        }
        print_stats(
            "admin_backends_sequential",
            0,
            1,
            2000,
            errors,
            started.elapsed(),
            &mut samples,
        );
    }
    // fetch sequential
    {
        let mut samples = Vec::new();
        let mut errors = 0;
        let started = Instant::now();
        for _ in 0..500 {
            let t = Instant::now();
            let req = RetrievalRequest {
                url: "http://127.0.0.1:18500/page".into(),
                operation: Operation::Markdown,
                max_bytes: 2097152,
                backend: "auto".into(),
                allow_fallback: true,
            };
            match client
                .post(format!("{base}/fetch"))
                .bearer_auth(TOKEN)
                .json(&req)
                .send()
                .await
            {
                Ok(r) if r.status().is_success() => {
                    let _ = r.bytes().await;
                    samples.push(t.elapsed().as_micros() as u64);
                }
                _ => errors += 1,
            }
        }
        print_stats(
            "fetch_sequential",
            60,
            1,
            500,
            errors,
            started.elapsed(),
            &mut samples,
        );
    }
    // oversized request rejection
    {
        let mut samples = Vec::new();
        let mut errors = 0;
        let started = Instant::now();
        let big = vec![b'x'; 2 * 1024 * 1024];
        for _ in 0..50 {
            let t = Instant::now();
            match client
                .post(format!("{base}/fetch"))
                .bearer_auth(TOKEN)
                .body(big.clone())
                .send()
                .await
            {
                Ok(r) if r.status() == StatusCode::PAYLOAD_TOO_LARGE => {
                    let _ = r.bytes().await;
                    samples.push(t.elapsed().as_micros() as u64);
                }
                _ => errors += 1,
            }
        }
        print_stats(
            "over_limit_413",
            2097152,
            1,
            50,
            errors,
            started.elapsed(),
            &mut samples,
        );
    }

    server_handle.abort();
    let _ = server_handle.await;
    eprintln!("gateway benchmark complete");
}

fn print_stats(
    scenario: &str,
    payload: usize,
    conc: usize,
    requests: usize,
    errors: usize,
    elapsed: Duration,
    samples: &mut [u64],
) {
    samples.sort_unstable();
    let pct = |p: f64| -> u64 {
        if samples.is_empty() {
            return 0;
        }
        let idx = ((samples.len() as f64 - 1.0) * p).round() as usize;
        samples[idx]
    };
    let mean = if samples.is_empty() {
        0.0
    } else {
        samples.iter().map(|v| *v as f64).sum::<f64>() / samples.len() as f64
    };
    let rps = if elapsed.as_secs_f64() > 0.0 {
        requests as f64 / elapsed.as_secs_f64()
    } else {
        0.0
    };
    println!(
        "{},{},{},{},{},{:.3},{:.1},{:.1},{},{},{},{}",
        scenario,
        payload,
        conc,
        requests,
        errors,
        elapsed.as_millis(),
        rps,
        mean,
        pct(0.5),
        pct(0.95),
        pct(0.99),
        samples.last().copied().unwrap_or(0)
    );
}
