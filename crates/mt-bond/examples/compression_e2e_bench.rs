//! E114 end-to-end negotiated compression benchmark.
//!
//! Exercises the real loopback mt-bond daemon, framing, carrier scheduling,
//! negotiation and compression path with synthetic fixtures. CSV output on
//! stdout. This harness is local-only evidence: it does not touch the
//! installed client, production servers, or any public network.
//!
//! Suggested release run:
//!   cargo run --release -p mt-bond --example compression_e2e_bench -- --trials 3
//! Optional filters: --modes off,auto,zstd,lz4 --workloads interactive,... \
//!   --fixtures single,multi,asymmetric,replacement,lossy

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use std::io::Write as _;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::task::JoinHandle;

use mt_bond::daemon;
use mt_bond::{BondCompression, BondOutbound, CarrierSnapshot, CodecKind, CompressionRequest};
use mt_net::{Host, Outbound, ProxyStream, TargetAddr};

#[derive(Clone)]
struct FakeEngineLink {
    name: &'static str,
    daemon: std::net::SocketAddr,
    dials: Arc<AtomicUsize>,
    fail_next: Arc<AtomicBool>,
}

#[async_trait::async_trait]
impl Outbound for FakeEngineLink {
    fn name(&self) -> &str {
        self.name
    }
    async fn connect(&self, _target: &TargetAddr) -> anyhow::Result<ProxyStream> {
        if self.fail_next.swap(false, Ordering::SeqCst) {
            anyhow::bail!("link failure injected");
        }
        self.dials.fetch_add(1, Ordering::SeqCst);
        let s = tokio::net::TcpStream::connect(self.daemon).await?;
        Ok(Box::new(s))
    }
    async fn probe(&self, _target: &TargetAddr) -> anyhow::Result<Duration> {
        let s = tokio::net::TcpStream::connect(self.daemon).await?;
        drop(s);
        Ok(Duration::from_millis(1))
    }
}

fn make_link(name: &'static str, daemon: std::net::SocketAddr) -> Arc<dyn Outbound> {
    Arc::new(FakeEngineLink {
        name,
        daemon,
        dials: Arc::new(AtomicUsize::new(0)),
        fail_next: Arc::new(AtomicBool::new(false)),
    })
}

async fn spawn_daemon_caps(
    caps: mt_bond::ServerCaps,
) -> (
    std::net::SocketAddr,
    tokio::sync::watch::Sender<bool>,
    JoinHandle<()>,
) {
    let probe = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = probe.local_addr().unwrap();
    drop(probe);
    let (tx, rx) = tokio::sync::watch::channel(false);
    let handle = tokio::spawn(async move {
        let _ = daemon::serve_with_caps(addr, rx, caps).await;
    });
    for _ in 0..200 {
        if tokio::net::TcpStream::connect(addr).await.is_ok() {
            return (addr, tx, handle);
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("daemon listener never came up");
}

async fn spawn_echo() -> (std::net::SocketAddr, JoinHandle<()>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let handle = tokio::spawn(async move {
        loop {
            let Ok((stream, _)) = listener.accept().await else {
                break;
            };
            tokio::spawn(async move {
                let (mut r, mut w) = stream.into_split();
                let _ = tokio::io::copy(&mut r, &mut w).await;
            });
        }
    });
    (addr, handle)
}

fn merge_target(daemon: std::net::SocketAddr) -> TargetAddr {
    TargetAddr {
        host: Host::Ip(daemon.ip()),
        port: daemon.port(),
    }
}

fn tcp_target(addr: std::net::SocketAddr) -> TargetAddr {
    TargetAddr {
        host: Host::Ip(addr.ip()),
        port: addr.port(),
    }
}

async fn wait_for_bond_state(bond: &BondOutbound) -> BondCompression {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    loop {
        let state = bond.compression_snapshot().state;
        if !matches!(state, BondCompression::Pending) {
            return state;
        }
        if tokio::time::Instant::now() >= deadline {
            return state;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// One-way shaped relay. Sleeps proportionally to bytes forwarded so the
/// synthetic link has a predictable goodput ceiling. Used only for the
/// `asymmetric` fixture.
async fn relay_shaped<R, W>(mut r: R, mut w: W, rate_bps: u64)
where
    R: tokio::io::AsyncRead + Unpin,
    W: tokio::io::AsyncWrite + Unpin,
{
    let mut buf = [0u8; 8192];
    while let Ok(n) = r.read(&mut buf).await {
        if n == 0 {
            break;
        }
        if w.write_all(&buf[..n]).await.is_err() {
            break;
        }
        if rate_bps > 0 {
            let delay = Duration::from_secs_f64(n as f64 / rate_bps as f64);
            tokio::time::sleep(delay).await;
        }
    }
    let _ = w.shutdown().await;
}

async fn spawn_shape_proxy(
    target: std::net::SocketAddr,
    rate_bps: u64,
) -> (std::net::SocketAddr, JoinHandle<()>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let handle = tokio::spawn(async move {
        loop {
            let Ok((client, _)) = listener.accept().await else {
                break;
            };
            tokio::spawn(async move {
                let Ok(upstream) = tokio::net::TcpStream::connect(target).await else {
                    return;
                };
                let (cr, cw) = client.into_split();
                let (ur, uw) = upstream.into_split();
                tokio::join!(
                    relay_shaped(cr, uw, rate_bps),
                    relay_shaped(ur, cw, rate_bps)
                );
            });
        }
    });
    (addr, handle)
}

async fn relay_kill_after<R, W>(
    mut r: R,
    mut w: W,
    counter: Arc<AtomicUsize>,
    kill_at: usize,
) -> bool
where
    R: tokio::io::AsyncRead + Unpin,
    W: tokio::io::AsyncWrite + Unpin,
{
    let mut buf = [0u8; 8192];
    while let Ok(n) = r.read(&mut buf).await {
        if n == 0 {
            break;
        }
        let total = counter.fetch_add(n, Ordering::SeqCst) + n;
        if total > kill_at {
            // Drop the halves without flushing: the carrier socket closes,
            // and the bond is expected to respawn/replace it.
            return true;
        }
        if w.write_all(&buf[..n]).await.is_err() {
            break;
        }
    }
    let _ = w.shutdown().await;
    false
}

/// Loopback proxy that kills its first connection after `kill_at` bytes
/// cross in either direction; later reconnects (the respawn) pass normally.
async fn spawn_kill_once_proxy(
    target: std::net::SocketAddr,
    kill_at: usize,
    triggered: Arc<AtomicBool>,
) -> (std::net::SocketAddr, JoinHandle<()>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let handle = tokio::spawn(async move {
        let counter = Arc::new(AtomicUsize::new(0));
        loop {
            let Ok((client, _)) = listener.accept().await else {
                break;
            };
            let counter = Arc::clone(&counter);
            let triggered = Arc::clone(&triggered);
            tokio::spawn(async move {
                let Ok(upstream) = tokio::net::TcpStream::connect(target).await else {
                    return;
                };
                if counter.load(Ordering::SeqCst) > kill_at {
                    let (cr, cw) = client.into_split();
                    let (ur, uw) = upstream.into_split();
                    tokio::join!(relay_unshaped(cr, uw), relay_unshaped(ur, cw));
                    return;
                }
                let (cr, cw) = client.into_split();
                let (ur, uw) = upstream.into_split();
                let c1 = Arc::clone(&counter);
                let t1 = triggered.clone();
                let up = async move {
                    let did_kill = relay_kill_after(cr, uw, c1, kill_at).await;
                    if did_kill {
                        t1.store(true, Ordering::SeqCst);
                    }
                };
                let c3 = Arc::clone(&counter);
                let t2 = triggered.clone();
                let down = async move {
                    let did_kill = relay_kill_after(ur, cw, c3, kill_at).await;
                    if did_kill {
                        t2.store(true, Ordering::SeqCst);
                    }
                };
                // First direction to finish (including the injected kill)
                // tears down the connection.
                tokio::select! {
                    _ = up => {},
                    _ = down => {},
                }
            });
        }
    });
    (addr, handle)
}

async fn relay_unshaped<R, W>(mut r: R, mut w: W)
where
    R: tokio::io::AsyncRead + Unpin,
    W: tokio::io::AsyncWrite + Unpin,
{
    let _ = tokio::io::copy(&mut r, &mut w).await;
    let _ = w.shutdown().await;
}

fn text_blob(len: usize) -> Vec<u8> {
    let words: &[&[u8]] = &[
        b"the", b"quick", b"brown", b"fox", b"tunnel", b"packet", b"stream", b"bonding",
    ];
    let mut out = Vec::with_capacity(len);
    let mut i = 0usize;
    while out.len() < len {
        out.extend_from_slice(words[i % words.len()]);
        out.push(b' ');
        i += 1;
    }
    out.truncate(len);
    out
}

fn random_blob(len: usize, seed: u64) -> Vec<u8> {
    let mut s = seed | 1;
    let mut out = Vec::with_capacity(len);
    while out.len() < len {
        s ^= s << 13;
        s ^= s >> 7;
        s ^= s << 17;
        out.extend_from_slice(&s.to_le_bytes());
    }
    out.truncate(len);
    out
}

fn payload_for(workload: &str, len: usize) -> Vec<u8> {
    match workload {
        "compressible" => text_blob(len),
        "mixed" => {
            let mut out = Vec::with_capacity(len);
            let mut seed = 0x9E37_79B9_7F4A_7C15u64;
            while out.len() < len {
                let text = text_blob(16 * 1024);
                out.extend_from_slice(&text);
                seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
                let rnd = random_blob(16 * 1024, seed);
                out.extend_from_slice(&rnd);
            }
            out.truncate(len);
            out
        }
        "already_compressed" => {
            // Deterministic high-entropy archive-like bytes (gzip magic
            // header + incompressible body).
            let mut out = vec![0x1f, 0x8b, 0x08, 0x00];
            out.extend_from_slice(&random_blob(len.saturating_sub(4), 0xC0FF_EE12));
            out.truncate(len);
            out
        }
        _ => random_blob(len, 42),
    }
}

fn percentile(samples: &[f64], p: f64) -> f64 {
    if samples.is_empty() {
        return 0.0;
    }
    let mut s = samples.to_vec();
    s.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let rank = ((s.len() - 1) as f64 * p).round() as usize;
    s[rank.min(s.len() - 1)]
}

#[cfg(windows)]
mod proc_stats {
    use std::ffi::c_void;
    use std::mem::{size_of, zeroed};

    #[repr(C)]
    #[derive(Default)]
    struct FileTime {
        low: u32,
        high: u32,
    }
    impl FileTime {
        fn as_u64(&self) -> u64 {
            (self.high as u64) << 32 | self.low as u64
        }
    }
    #[repr(C)]
    struct ProcessMemoryCounters {
        cb: u32,
        page_fault_count: u32,
        peak_working_set_size: usize,
        working_set_size: usize,
        quota_peak_paged_pool_usage: usize,
        quota_paged_pool_usage: usize,
        quota_peak_non_paged_pool_usage: usize,
        quota_non_paged_pool_usage: usize,
        pagefile_usage: usize,
        peak_pagefile_usage: usize,
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn GetCurrentProcess() -> *mut c_void;
        fn GetProcessTimes(
            h: *mut c_void,
            creation: *mut FileTime,
            exit: *mut FileTime,
            kernel: *mut FileTime,
            user: *mut FileTime,
        ) -> i32;
    }
    #[link(name = "psapi")]
    extern "system" {
        fn GetProcessMemoryInfo(
            h: *mut c_void,
            counters: *mut ProcessMemoryCounters,
            cb: u32,
        ) -> i32;
    }
    pub fn cpu_ms() -> f64 {
        unsafe {
            let mut c = FileTime::default();
            let mut e = FileTime::default();
            let mut k = FileTime::default();
            let mut u = FileTime::default();
            let ok = GetProcessTimes(GetCurrentProcess(), &mut c, &mut e, &mut k, &mut u);
            if ok == 0 {
                return 0.0;
            }
            (k.as_u64() + u.as_u64()) as f64 / 10_000.0
        }
    }
    pub fn peak_mem_mib() -> f64 {
        unsafe {
            let mut c: ProcessMemoryCounters = zeroed();
            c.cb = size_of::<ProcessMemoryCounters>() as u32;
            let ok = GetProcessMemoryInfo(GetCurrentProcess(), &mut c, c.cb);
            if ok == 0 {
                return 0.0;
            }
            c.peak_working_set_size as f64 / 1_048_576.0
        }
    }
}

#[cfg(not(windows))]
mod proc_stats {
    fn read_status_kb(key: &str) -> f64 {
        std::fs::read_to_string("/proc/self/status")
            .ok()
            .and_then(|s| {
                s.lines()
                    .find(|l| l.starts_with(key))
                    .and_then(|l| l.split_whitespace().nth(1))
                    .and_then(|v| v.parse::<f64>().ok())
            })
            .unwrap_or(0.0)
    }
    pub fn cpu_ms() -> f64 {
        // Use clock_gettime(CLOCK_PROCESS_CPUTIME_ID) via libc is not a
        // direct dependency of this example's package; /proc/self/stat
        // fields 14/15 are close enough for local Linux runs.
        std::fs::read_to_string("/proc/self/stat")
            .ok()
            .and_then(|s| {
                let fields: Vec<&str> = s.rsplit_once(')')?.1.split_whitespace().collect();
                let utime: f64 = fields.get(11)?.parse().ok()?;
                let stime: f64 = fields.get(12)?.parse().ok()?;
                Some((utime + stime) * 10.0)
            })
            .unwrap_or(0.0)
    }
    pub fn peak_mem_mib() -> f64 {
        read_status_kb("VmHWM:") / 1024.0
    }
}

struct TrialResult {
    bytes: usize,
    elapsed_ms: f64,
    samples_ms: Vec<f64>,
    send_orig: u64,
    send_encoded: u64,
    send_blocks: u64,
    send_compressed: u64,
    send_stored: u64,
    send_bypass_inc: u64,
    recv_orig: u64,
    recv_encoded: u64,
    recv_blocks: u64,
    recv_compressed: u64,
    wire_up: u64,
    wire_down: u64,
    cpu_ms: f64,
    peak_mem_mib: f64,
    negotiated: String,
    fault_injected: bool,
    recovered: bool,
    connect_ms: f64,
    close_ms: f64,
}

async fn run_trial(mode: &str, workload: &str, fixture: &str) -> TrialResult {
    let caps = mt_bond::compression::parse_server_caps("auto").unwrap();
    let (daemon_addr, daemon_tx, daemon_handle) = spawn_daemon_caps(caps).await;
    let mut cleanup: Vec<JoinHandle<()>> = vec![daemon_handle];
    let (echo, echo_handle) = spawn_echo().await;
    cleanup.push(echo_handle);

    let killed = Arc::new(AtomicBool::new(false));
    let links: Vec<Arc<dyn Outbound>> = match fixture {
        "single" => vec![make_link("Wi-Fi", daemon_addr)],
        "lossy" => {
            let (target, h) =
                spawn_kill_once_proxy(daemon_addr, 64 * 1024, Arc::clone(&killed)).await;
            cleanup.push(h);
            vec![make_link("Wi-Fi", target)]
        }
        "multi" => vec![
            make_link("Wi-Fi", daemon_addr),
            make_link("LTE", daemon_addr),
        ],
        "asymmetric" => {
            let (slow, h) = spawn_shape_proxy(daemon_addr, 1024 * 1024).await;
            cleanup.push(h);
            vec![make_link("Wi-Fi", slow), make_link("LTE", daemon_addr)]
        }
        "replacement" => {
            let (target, h) =
                spawn_kill_once_proxy(daemon_addr, 64 * 1024, Arc::clone(&killed)).await;
            cleanup.push(h);
            vec![make_link("Wi-Fi", target), make_link("LTE", daemon_addr)]
        }
        other => panic!("unknown fixture {other}"),
    };

    let request = match mode {
        "off" => CompressionRequest {
            enabled: false,
            pref: None,
            adaptive: false,
            slider: 0,
        },
        "auto" => CompressionRequest {
            enabled: true,
            pref: None,
            adaptive: true,
            slider: 50,
        },
        "zstd" => CompressionRequest {
            enabled: true,
            pref: Some(CodecKind::Zstd),
            adaptive: false,
            slider: 80,
        },
        "lz4" => CompressionRequest {
            enabled: true,
            pref: Some(CodecKind::Lz4),
            adaptive: false,
            slider: 80,
        },
        other => panic!("unknown mode {other}"),
    };

    let bond = Arc::new(BondOutbound::with_policy_and_compression(
        links,
        merge_target(daemon_addr),
        mt_net::MergePolicy::RoundRobin,
        request,
    ));
    bond.ensure_carriers(Duration::from_secs(8))
        .await
        .expect("carriers established");
    let state = wait_for_bond_state(&bond).await;
    let negotiated = match state.negotiated() {
        Some(n) => format!(
            "{}:up{}:{}:{}",
            n.codec().map(|c| c.name()).unwrap_or("none"),
            n.up.max_level,
            n.up.init_level,
            if n.adaptive { "adaptive" } else { "manual" }
        ),
        None => format!("{state:?}"),
    };
    // Let carrier verification settle before measuring.
    tokio::time::sleep(Duration::from_millis(150)).await;

    let send_before = bond.compression_snapshot();
    let carriers_before: Vec<CarrierSnapshot> = bond.carrier_snapshot();

    let (bytes, samples_ms, connect_ms, transfer_ms, close_ms, cpu_ms) =
        if workload == "interactive" {
            let payload = text_blob(1024);
            let messages = 128usize;
            let connect_start = Instant::now();
            let mut stream = bond.connect(&tcp_target(echo)).await.expect("bond connect");
            let connect_ms = connect_start.elapsed().as_secs_f64() * 1000.0;
            let cpu_before = proc_stats::cpu_ms();
            let transfer_start = Instant::now();
            let mut samples = Vec::with_capacity(messages);
            let mut buf = vec![0u8; payload.len()];
            for _ in 0..messages {
                let t0 = Instant::now();
                stream.write_all(&payload).await.expect("write message");
                stream.read_exact(&mut buf).await.expect("read message");
                samples.push(t0.elapsed().as_secs_f64() * 1000.0);
                assert_eq!(buf, payload, "interactive byte-exact echo");
            }
            let transfer_ms = transfer_start.elapsed().as_secs_f64() * 1000.0;
            // Teardown is measured separately so goodput reflects payload
            // delivery rather than bond CLOSE-handshake latency.
            let close_start = Instant::now();
            stream.shutdown().await.ok();
            let close_ms = close_start.elapsed().as_secs_f64() * 1000.0;
            let cpu_ms = (proc_stats::cpu_ms() - cpu_before).max(0.0);
            (
                payload.len() * messages,
                samples,
                connect_ms,
                transfer_ms,
                close_ms,
                cpu_ms,
            )
        } else {
            let len = 512 * 1024;
            let payload = payload_for(workload, len);
            let connect_start = Instant::now();
            let mut stream = bond.connect(&tcp_target(echo)).await.expect("bond connect");
            let connect_ms = connect_start.elapsed().as_secs_f64() * 1000.0;
            let cpu_before = proc_stats::cpu_ms();
            let transfer_start = Instant::now();
            let mut samples = Vec::new();
            for chunk in payload.chunks(16 * 1024) {
                let t0 = Instant::now();
                stream.write_all(chunk).await.expect("write chunk");
                samples.push(t0.elapsed().as_secs_f64() * 1000.0);
            }
            stream.shutdown().await.expect("shutdown write");
            let mut received = vec![0u8; payload.len()];
            tokio::time::timeout(Duration::from_secs(30), stream.read_exact(&mut received))
                .await
                .expect("echo read timed out")
                .expect("read exact echo");
            assert_eq!(received, payload, "bulk byte-exact echo");
            let transfer_ms = transfer_start.elapsed().as_secs_f64() * 1000.0;
            let close_start = Instant::now();
            stream.shutdown().await.ok();
            let close_ms = close_start.elapsed().as_secs_f64() * 1000.0;
            let cpu_ms = (proc_stats::cpu_ms() - cpu_before).max(0.0);
            (
                payload.len(),
                samples,
                connect_ms,
                transfer_ms,
                close_ms,
                cpu_ms,
            )
        };
    // Reaching this point means the byte-exact echo completed after any
    // injected carrier kill; `recovered` is therefore true. The separate
    // `fault_injected` flag records whether the kill threshold was actually
    // crossed (highly compressible streams may never reach the byte threshold).
    let fault_injected = killed.load(Ordering::SeqCst);
    let recovered = bytes > 0;

    let elapsed_ms = transfer_ms;
    let peak_mem_mib = proc_stats::peak_mem_mib();
    let send_after = bond.compression_snapshot();
    let carriers_after: Vec<CarrierSnapshot> = bond.carrier_snapshot();
    let before_up: u64 = carriers_before.iter().map(|c| c.bytes_up).sum();
    let before_down: u64 = carriers_before.iter().map(|c| c.bytes_down).sum();
    let after_up: u64 = carriers_after.iter().map(|c| c.bytes_up).sum();
    let after_down: u64 = carriers_after.iter().map(|c| c.bytes_down).sum();
    let wire_up = after_up.saturating_sub(before_up);
    let wire_down = after_down.saturating_sub(before_down);
    let s = &send_after.send;
    let r = &send_after.recv;
    let sb = &send_before.send;
    let rb = &send_before.recv;
    let result = TrialResult {
        bytes,
        elapsed_ms,
        samples_ms,
        send_orig: s.original_bytes.saturating_sub(sb.original_bytes),
        send_encoded: s.encoded_bytes.saturating_sub(sb.encoded_bytes),
        send_blocks: s.blocks.saturating_sub(sb.blocks),
        send_compressed: s.compressed_blocks.saturating_sub(sb.compressed_blocks),
        send_stored: s.stored_blocks.saturating_sub(sb.stored_blocks),
        send_bypass_inc: s
            .bypass_incompressible
            .saturating_sub(sb.bypass_incompressible),
        recv_orig: r.original_bytes.saturating_sub(rb.original_bytes),
        recv_encoded: r.encoded_bytes.saturating_sub(rb.encoded_bytes),
        recv_blocks: r.blocks.saturating_sub(rb.blocks),
        recv_compressed: r.compressed_blocks.saturating_sub(rb.compressed_blocks),
        wire_up,
        wire_down,
        cpu_ms,
        peak_mem_mib,
        negotiated,
        fault_injected,
        recovered,
        connect_ms,
        close_ms,
    };
    bond.shutdown();
    let _ = tokio::time::timeout(Duration::from_secs(2), bond.shutdown_and_join()).await;
    let _ = daemon_tx.send(true);
    tokio::time::sleep(Duration::from_millis(10)).await;
    for h in cleanup {
        h.abort();
    }
    result
}

fn parse_list(arg: &str, default: &[&str]) -> Vec<String> {
    if arg.is_empty() {
        default.iter().map(|s| s.to_string()).collect()
    } else {
        arg.split(',')
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect()
    }
}

fn arg_value(args: &[String], name: &str) -> String {
    args.windows(2)
        .find(|w| w[0] == name)
        .map(|w| w[1].clone())
        .unwrap_or_default()
}

#[tokio::main(flavor = "multi_thread", worker_threads = 4)]
async fn main() {
    let args: Vec<String> = std::env::args().collect();
    let trials: usize = arg_value(&args, "--trials").parse().unwrap_or(1).max(1);
    let modes = parse_list(
        &arg_value(&args, "--modes"),
        &["off", "auto", "zstd", "lz4"],
    );
    let workloads = parse_list(
        &arg_value(&args, "--workloads"),
        &[
            "interactive",
            "compressible",
            "mixed",
            "already_compressed",
            "random",
        ],
    );
    let fixtures = parse_list(
        &arg_value(&args, "--fixtures"),
        &["single", "multi", "asymmetric", "replacement", "lossy"],
    );

    let out_path = arg_value(&args, "--out");
    let mut out: Box<dyn std::io::Write> = if out_path.is_empty() {
        Box::new(std::io::stdout())
    } else {
        Box::new(std::io::BufWriter::new(
            std::fs::File::create(&out_path).expect("create --out file"),
        ))
    };

    writeln!(
        out,
        "mode,workload,fixture,trial,bytes,elapsed_ms,goodput_mib_s,connect_ms,close_ms,wire_up,wire_down,send_orig,send_encoded,send_ratio_pct,send_blocks,send_compressed,send_stored,send_bypass_incompressible,recv_orig,recv_encoded,recv_blocks,recv_compressed,cpu_ms,cpu_ms_per_gib,peak_mem_mib,p50_ms,p95_ms,p99_ms,negotiated,fault_injected,recovered"
    )
    .expect("write header");

    for fixture in &fixtures {
        for mode in &modes {
            for workload in &workloads {
                for trial in 0..trials {
                    let r = run_trial(mode, workload, fixture).await;
                    let goodput =
                        (r.bytes as f64 / 1_048_576.0) / (r.elapsed_ms / 1000.0).max(1e-9);
                    let ratio = if r.send_orig > 0 {
                        100.0 * r.send_encoded as f64 / r.send_orig as f64
                    } else {
                        0.0
                    };
                    let cpu_per_gib = if r.bytes > 0 {
                        r.cpu_ms / (r.bytes as f64 / 1_073_741_824.0)
                    } else {
                        0.0
                    };
                    writeln!(
                        out,
                        "{},{},{},{},{},{:.3},{:.2},{:.3},{:.3},{},{},{},{},{:.2},{},{},{},{},{},{},{},{},{:.3},{:.2},{:.2},{:.3},{:.3},{:.3},{},{},{}",
                        mode,
                        workload,
                        fixture,
                        trial + 1,
                        r.bytes,
                        r.elapsed_ms,
                        goodput,
                        r.connect_ms,
                        r.close_ms,
                        r.wire_up,
                        r.wire_down,
                        r.send_orig,
                        r.send_encoded,
                        ratio,
                        r.send_blocks,
                        r.send_compressed,
                        r.send_stored,
                        r.send_bypass_inc,
                        r.recv_orig,
                        r.recv_encoded,
                        r.recv_blocks,
                        r.recv_compressed,
                        r.cpu_ms,
                        cpu_per_gib,
                        r.peak_mem_mib,
                        percentile(&r.samples_ms, 0.50),
                        percentile(&r.samples_ms, 0.95),
                        percentile(&r.samples_ms, 0.99),
                        r.negotiated,
                        u8::from(r.fault_injected),
                        u8::from(r.recovered),
                    )
                    .expect("write row");
                    out.flush().expect("flush row");
                }
            }
        }
    }
}
