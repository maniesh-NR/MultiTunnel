//! E73 GCP isolated-candidate client test (checkpoint evidence only).
//!
//! The candidate `mt-merge-server` runs on the VM bound to loopback
//! (port 17443, `--compression auto`); an SSH `-L` forward maps a
//! local port to it. This client dials carriers through that forward
//! and opens sessions to an echo target listening on the VM's
//! loopback (dialed by the daemon there). Transport between here
//! and the VM is therefore SSH-forwarded TCP — explicitly NOT
//! REALITY/Xray. Byte-exactness, negotiation state, and compression
//! counters are the observables; timings are SSH-forward indications,
//! not WAN/REALITY claims.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

use mt_bond::{BondOutbound, CodecKind, CompressionRequest};
use mt_net::{Host, Outbound, ProxyStream, TargetAddr};

struct FwdLink {
    name: &'static str,
    fwd: std::net::SocketAddr,
    dials: Arc<AtomicUsize>,
    held: Arc<std::sync::Mutex<Vec<std::net::TcpStream>>>,
}

#[async_trait::async_trait]
impl Outbound for FwdLink {
    fn name(&self) -> &str {
        self.name
    }
    async fn connect(&self, _target: &TargetAddr) -> anyhow::Result<ProxyStream> {
        self.dials.fetch_add(1, Ordering::SeqCst);
        let std_stream = std::net::TcpStream::connect(self.fwd)?;
        let held_clone = std_stream.try_clone()?;
        std_stream.set_nonblocking(true)?;
        let stream = tokio::net::TcpStream::from_std(std_stream)?;
        self.held.lock().unwrap().push(held_clone);
        Ok(Box::new(stream))
    }
    async fn probe(&self, _t: &TargetAddr) -> anyhow::Result<Duration> {
        let _ = tokio::net::TcpStream::connect(self.fwd).await?;
        Ok(Duration::from_millis(1))
    }
}

impl FwdLink {
    fn kill_all(&self) {
        let mut hs = self.held.lock().unwrap();
        for h in hs.drain(..) {
            let _ = h.shutdown(std::net::Shutdown::Both);
        }
    }
}

fn target(addr: std::net::SocketAddr) -> TargetAddr {
    TargetAddr {
        host: Host::Ip(addr.ip()),
        port: addr.port(),
    }
}

fn compressible_blob(len: usize) -> Vec<u8> {
    let words: &[&[u8]] = &[
        b"the", b"quick", b"brown", b"fox", b"tunnel", b"packet", b"stream",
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

fn incompressible_blob(len: usize) -> Vec<u8> {
    let mut s: u64 = 0x9e37_79b9_7f4a_7c15;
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

async fn wait_settled(bond: &BondOutbound) -> mt_bond::BondCompression {
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        let state = bond.compression_snapshot().state;
        if !matches!(state, mt_bond::BondCompression::Pending) {
            return state;
        }
        assert!(Instant::now() < deadline, "negotiation stuck Pending");
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

async fn echo_roundtrip(
    bond: &Arc<BondOutbound>,
    echo: std::net::SocketAddr,
    payload: &[u8],
    label: &str,
) {
    let mut stream = bond
        .connect(&target(echo))
        .await
        .unwrap_or_else(|e| panic!("{label}: bond connect: {e}"));
    stream
        .write_all(payload)
        .await
        .unwrap_or_else(|e| panic!("{label}: write: {e}"));
    stream
        .shutdown()
        .await
        .unwrap_or_else(|e| panic!("{label}: shutdown: {e}"));
    let mut received = Vec::with_capacity(payload.len());
    tokio::time::timeout(Duration::from_secs(60), stream.read_to_end(&mut received))
        .await
        .unwrap_or_else(|_| panic!("{label}: echo read timed out"))
        .unwrap_or_else(|e| panic!("{label}: echo read: {e}"));
    assert_eq!(received, payload, "{label}: content mismatch");
}

struct Mode {
    name: &'static str,
    request: CompressionRequest,
    expect: &'static str,
}

async fn run_mode(mode: Mode, fwd: std::net::SocketAddr, echo: std::net::SocketAddr) {
    println!("GCPCLIENT mode={} begin expect={}", mode.name, mode.expect);
    let link_a = Arc::new(FwdLink {
        name: "Wi-Fi",
        fwd,
        dials: Arc::new(AtomicUsize::new(0)),
        held: Arc::new(std::sync::Mutex::new(Vec::new())),
    });
    let link_b = Arc::new(FwdLink {
        name: "LTE",
        fwd,
        dials: Arc::new(AtomicUsize::new(0)),
        held: Arc::new(std::sync::Mutex::new(Vec::new())),
    });
    let links: Vec<Arc<dyn Outbound>> = vec![link_a.clone(), link_b.clone()];
    let bond = Arc::new(BondOutbound::with_policy_and_compression(
        links,
        target(fwd),
        mt_net::MergePolicy::RoundRobin,
        mode.request,
    ));
    bond.ensure_carriers(Duration::from_secs(10))
        .await
        .expect("carriers established through SSH forward");
    let state = wait_settled(&bond).await;
    println!("GCPCLIENT mode={} settled state={state:?}", mode.name);

    let sessions: Vec<(&str, Vec<u8>)> = vec![
        ("comp256k", compressible_blob(256 * 1024)),
        ("rand256k", incompressible_blob(256 * 1024)),
        ("comp1m", compressible_blob(1024 * 1024)),
    ];
    for (label, payload) in &sessions {
        let t0 = Instant::now();
        echo_roundtrip(&bond, echo, payload, label).await;
        let ms = t0.elapsed().as_millis();
        let mib_s = payload.len() as f64 / 1048576.0 / (ms as f64 / 1000.0).max(0.001);
        println!(
            "GCPCLIENT mode={} session={} bytes={} elapsed_ms={ms} mib_s={mib_s:.1} ok=true",
            mode.name,
            label,
            payload.len()
        );
    }

    // Mid-transfer carrier kill (local socket shutdown closes the
    // SSH-forwarded channel; the bond must respawn and deliver).
    let payload = compressible_blob(4 * 1024 * 1024);
    let bond2 = Arc::clone(&bond);
    let payload2 = payload.clone();
    let transfer = tokio::spawn(async move {
        let payload = payload2;
        let mut s = bond2.connect(&target(echo)).await?;
        s.write_all(&payload).await?;
        s.shutdown().await?;
        let mut got = Vec::with_capacity(payload.len());
        s.read_to_end(&mut got).await?;
        Ok::<Vec<u8>, anyhow::Error>(got)
    });
    tokio::time::sleep(Duration::from_millis(300)).await;
    link_a.kill_all();
    match transfer.await.expect("transfer task panicked") {
        Ok(got) => assert_eq!(got, payload, "kill test: content mismatch"),
        Err(e) => panic!("transfer failed after carrier kill: {e}"),
    }
    println!(
        "GCPCLIENT mode={} kill_test ok=true dials_a={} dials_b={}",
        mode.name,
        link_a.dials.load(Ordering::SeqCst),
        link_b.dials.load(Ordering::SeqCst)
    );

    echo_roundtrip(&bond, echo, &compressible_blob(64 * 1024), "post-kill").await;
    println!("GCPCLIENT mode={} post_kill ok=true", mode.name);

    let snap = bond.compression_snapshot();
    println!(
        "GCPCLIENT mode={} snapshot state={:?} send[blocks={} comp={} stored={} orig={} enc={} meta={} saved={}] recv[blocks={} comp={} orig={} enc={}]",
        mode.name,
        snap.state,
        snap.send.blocks,
        snap.send.compressed_blocks,
        snap.send.stored_blocks,
        snap.send.original_bytes,
        snap.send.encoded_bytes,
        snap.send.metadata_bytes,
        snap.send.bytes_saved(),
        snap.recv.blocks,
        snap.recv.compressed_blocks,
        snap.recv.original_bytes,
        snap.recv.encoded_bytes,
    );
    bond.shutdown();
    println!("GCPCLIENT mode={} done", mode.name);
}

#[tokio::main(flavor = "multi_thread", worker_threads = 4)]
async fn main() {
    let fwd_port: u16 = std::env::var("GCP_FWD_PORT")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(17343);
    let echo_port: u16 = std::env::var("GCP_ECHO_PORT")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(18099);
    let fwd: std::net::SocketAddr = ([127, 0, 0, 1], fwd_port).into();
    let echo: std::net::SocketAddr = ([127, 0, 0, 1], echo_port).into();
    println!("GCPCLIENT begin fwd_port={fwd_port} echo_port={echo_port} (SSH-forwarded; NOT REALITY)");

    let modes = vec![
        Mode {
            name: "zstd-manual",
            request: CompressionRequest {
                enabled: true,
                pref: Some(CodecKind::Zstd),
                adaptive: false,
                slider: 80,
            },
            expect: "Negotiated zstd",
        },
        Mode {
            name: "lz4-manual",
            request: CompressionRequest {
                enabled: true,
                pref: Some(CodecKind::Lz4),
                adaptive: false,
                slider: 80,
            },
            expect: "Negotiated lz4",
        },
        Mode {
            name: "adaptive-auto",
            request: CompressionRequest {
                enabled: true,
                pref: None,
                adaptive: true,
                slider: 50,
            },
            expect: "Negotiated (adaptive)",
        },
        Mode {
            name: "off",
            request: CompressionRequest {
                enabled: false,
                pref: None,
                adaptive: true,
                slider: 50,
            },
            expect: "NotOffered (legacy interop vs compression-capable server)",
        },
    ];
    let filter = std::env::var("GCP_MODE_FILTER").ok();
    for mode in modes {
        if filter
            .as_deref()
            .is_some_and(|f| !mode.name.contains(f))
        {
            continue;
        }
        run_mode(mode, fwd, echo).await;
    }
    println!("GCPCLIENT COMPLETE failures=0");
}
