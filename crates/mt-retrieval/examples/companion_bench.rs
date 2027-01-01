//! E116 local companion benchmark: exercises the production companion
//! handler over real loopback sockets with a loopback mock upstream.
//! No external network, no real credentials; emits CSV on stdout.

use bytes::Bytes;
use http::{header, Request, StatusCode};
use http_body_util::Full;
use hyper::body::Incoming;
use hyper::service::service_fn;
use hyper_util::rt::TokioIo;
use mt_retrieval::companion::{serve, CompanionConfig, CompanionState};
use mt_service::{SettingsView, WebCompanionSettings};
use serde_json::json;
use std::net::SocketAddr;
use std::time::{Duration, Instant};
use tokio::net::TcpListener;

const TOKEN: &str = "e116-bench-companion-token";
const SERVER_TOKEN: &str = "e116-bench-server-token";
const RESPONSE_BYTES: usize = 1024;

async fn spawn_mock() -> SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind mock");
    let addr = listener.local_addr().expect("mock addr");
    tokio::spawn(async move {
        loop {
            let Ok((stream, _)) = listener.accept().await else {
                break;
            };
            tokio::spawn(async move {
                let svc = service_fn(move |_req: Request<Incoming>| async move {
                    let payload = vec![b'a'; RESPONSE_BYTES];
                    Ok::<_, std::convert::Infallible>(
                        hyper::Response::builder()
                            .status(StatusCode::OK)
                            .header(header::CONTENT_TYPE, "application/json")
                            .body(Full::new(Bytes::from(payload)))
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

fn write_enabled_settings(tag: &str) -> std::path::PathBuf {
    let view = SettingsView {
        web_companion: WebCompanionSettings {
            enabled: true,
            mode: "auto".to_string(),
            backend: "auto".to_string(),
            allow_fallback: true,
        },
        ..SettingsView::default()
    };
    let path =
        std::env::temp_dir().join(format!("mt-e116-bench-{tag}-{}.json", std::process::id()));
    std::fs::write(&path, serde_json::to_vec(&view).expect("settings json"))
        .expect("write settings");
    path
}

async fn spawn_companion(settings: std::path::PathBuf, upstream: SocketAddr) -> SocketAddr {
    let cfg = CompanionConfig::new(
        "127.0.0.1:0",
        &format!("http://{upstream}"),
        TOKEN.to_string(),
        SERVER_TOKEN.to_string(),
        Some(settings),
    )
    .expect("config");
    let state = CompanionState::new(cfg).expect("state");
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");
    tokio::spawn(async move {
        let _ = serve(listener, state).await;
    });
    addr
}

fn stats(
    mut samples: Vec<u64>,
    elapsed: Duration,
    errors: usize,
    scenario: &str,
    concurrency: usize,
    requests: usize,
    payload_bytes: usize,
) {
    samples.sort_unstable();
    let pct = |p: f64| -> u64 {
        if samples.is_empty() {
            return 0;
        }
        let idx = ((samples.len() as f64 - 1.0) * p).round() as usize;
        samples[idx]
    };
    let sum: u128 = samples.iter().map(|v| u128::from(*v)).sum();
    let mean = if samples.is_empty() {
        0.0
    } else {
        sum as f64 / samples.len() as f64
    };
    let elapsed_s = elapsed.as_secs_f64();
    let rps = if elapsed_s > 0.0 {
        requests as f64 / elapsed_s
    } else {
        0.0
    };
    println!(
        "{scenario},{payload_bytes},{concurrency},{requests},{errors},{:.3},{:.1},{:.1},{},{},{},{}",
        elapsed_s * 1000.0,
        rps,
        mean,
        pct(0.50),
        pct(0.95),
        pct(0.99),
        samples.last().copied().unwrap_or(0)
    );
}

async fn sequential_scenario(
    client: &reqwest::Client,
    scenario: &str,
    url: &str,
    requests: usize,
    payload_bytes: usize,
    authorized: bool,
    body: Option<serde_json::Value>,
) {
    let mut samples = Vec::with_capacity(requests);
    let mut errors = 0usize;
    let started = Instant::now();
    for _ in 0..requests {
        let mut req = if let Some(body) = &body {
            client.post(url).json(body)
        } else {
            client.get(url)
        };
        if authorized {
            req = req.bearer_auth(TOKEN);
        }
        let t = Instant::now();
        match req.send().await {
            Ok(resp) => {
                let status = resp.status();
                let bytes = resp.bytes().await;
                if status.is_success() && bytes.is_ok() {
                    samples.push(t.elapsed().as_micros() as u64);
                } else {
                    errors += 1;
                }
            }
            Err(_) => errors += 1,
        }
    }
    stats(
        samples,
        started.elapsed(),
        errors,
        scenario,
        1,
        requests,
        payload_bytes,
    );
}

async fn concurrent_scenario(
    client: &reqwest::Client,
    scenario: &str,
    url: &str,
    concurrency: usize,
    per_worker: usize,
    payload_bytes: usize,
) {
    let started = Instant::now();
    let mut handles = Vec::new();
    for worker in 0..concurrency {
        let client = client.clone();
        let url = url.to_string();
        handles.push(tokio::spawn(async move {
            let mut samples = Vec::with_capacity(per_worker);
            let mut errors = 0usize;
            let body = json!({"url": "http://example.invalid/", "worker": worker});
            for _ in 0..per_worker {
                let t = Instant::now();
                match client
                    .post(&url)
                    .bearer_auth(TOKEN)
                    .json(&body)
                    .send()
                    .await
                {
                    Ok(resp) if resp.status().is_success() => {
                        if resp.bytes().await.is_ok() {
                            samples.push(t.elapsed().as_micros() as u64);
                        } else {
                            errors += 1;
                        }
                    }
                    _ => errors += 1,
                }
            }
            (samples, errors)
        }));
    }
    let mut samples = Vec::new();
    let mut errors = 0usize;
    for handle in handles {
        if let Ok((mut worker_samples, worker_errors)) = handle.await {
            samples.append(&mut worker_samples);
            errors += worker_errors;
        } else {
            errors += per_worker;
        }
    }
    stats(
        samples,
        started.elapsed(),
        errors,
        scenario,
        concurrency,
        concurrency * per_worker,
        payload_bytes,
    );
}

#[tokio::main]
async fn main() {
    let mock_addr = spawn_mock().await;
    let settings = write_enabled_settings("main");
    let companion_addr = spawn_companion(settings.clone(), mock_addr).await;
    let base = format!("http://{companion_addr}");
    let client = reqwest::Client::builder()
        .pool_max_idle_per_host(16)
        .timeout(Duration::from_secs(10))
        .build()
        .expect("client");

    println!("scenario,payload_bytes,concurrency,requests,errors,elapsed_ms,rps,mean_us,p50_us,p95_us,p99_us,max_us");
    sequential_scenario(
        &client,
        "healthz_sequential",
        &format!("{base}/healthz"),
        2000,
        0,
        false,
        None,
    )
    .await;
    sequential_scenario(
        &client,
        "status_sequential",
        &format!("{base}/status"),
        2000,
        0,
        true,
        None,
    )
    .await;
    let fetch_body = json!({"url": "http://example.invalid/page", "operation": "markdown"});
    let fetch_payload = fetch_body.to_string().len();
    sequential_scenario(
        &client,
        "fetch_small_sequential",
        &format!("{base}/fetch"),
        1000,
        fetch_payload,
        true,
        Some(fetch_body),
    )
    .await;
    concurrent_scenario(
        &client,
        "fetch_small_concurrent8",
        &format!("{base}/fetch"),
        8,
        250,
        fetch_payload,
    )
    .await;

    // Bounded rejection path: request body above the 64 KiB limit must
    // return 413 quickly without touching the upstream.
    let oversized = vec![b'x'; 128 * 1024];
    let mut reject_errors = 0usize;
    let mut reject_samples = Vec::new();
    let started = Instant::now();
    for _ in 0..200 {
        let t = Instant::now();
        match client
            .post(format!("{base}/fetch"))
            .bearer_auth(TOKEN)
            .header(header::CONTENT_TYPE, "application/json")
            .body(oversized.clone())
            .send()
            .await
        {
            Ok(resp) if resp.status() == StatusCode::PAYLOAD_TOO_LARGE => {
                let _ = resp.bytes().await;
                reject_samples.push(t.elapsed().as_micros() as u64);
            }
            _ => reject_errors += 1,
        }
    }
    stats(
        reject_samples,
        started.elapsed(),
        reject_errors,
        "over_limit_413_sequential",
        1,
        200,
        oversized.len(),
    );

    let _ = std::fs::remove_file(settings);
    eprintln!("companion benchmark complete");
}
