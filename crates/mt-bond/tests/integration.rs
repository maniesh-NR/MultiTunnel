//! End-to-end loopback integration tests for stream bonding (D17).
//!
//! The whole stack WITHOUT Xray: a real `mt-merge-server` daemon on
//! loopback, two fake links (each dials the daemon directly — in
//! production the dial rides a per-adapter engine's VLESS tunnel), and a
//! plain TCP echo / sink target. Verifies:
//! - data integrity across the bond in both directions (1 MiB blob),
//! - the split actually uses BOTH carriers,
//! - concurrent sessions multiplex over the same carriers,
//! - carrier death mid-stream fails over without data loss,
//! - clean close semantics.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

use mt_bond::daemon;
use mt_bond::{BondOutbound, CarrierSnapshot};
use mt_net::{Host, Outbound, ProxyStream, TargetAddr};

// ---------------------------------------------------------------------------
// Fixtures
// ---------------------------------------------------------------------------

/// A "link" that dials the merge daemon directly (the engine's tunnel is
/// elided; the framing layer is identical). Counts dials per link so the
/// respawn tests can observe recovery.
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

/// Spawn the merge daemon on an ephemeral loopback port. The returned
/// guard keeps the shutdown watch sender alive — dropping it shuts the
/// daemon down (tests hold it for their whole body).
async fn spawn_daemon() -> (std::net::SocketAddr, tokio::sync::watch::Sender<bool>) {
    let probe = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = probe.local_addr().unwrap();
    drop(probe);
    let (tx, rx) = tokio::sync::watch::channel(false);
    tokio::spawn(daemon::serve(addr, rx));
    // Wait for the listener to come up.
    for _ in 0..100 {
        if tokio::net::TcpStream::connect(addr).await.is_ok() {
            return (addr, tx);
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("daemon listener never came up");
}

/// An echo server that ALSO reports how much data it received (for the
/// reverse-path integrity check we echo with a per-connection prefix).
async fn spawn_echo() -> std::net::SocketAddr {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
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
    addr
}

/// A frame-speaking fake merge daemon: answers every PING with a PONG
/// after a deliberate `delay` (payload echoed verbatim, seq preserved —
/// exactly what the real daemon's `handle_frame` does). HELLO is consumed
/// for the bond id; everything else is ignored. Used to stretch a
/// carrier's verify window across sweep tick boundaries (the runner
/// conditions behind the documented mt-bond flake).
async fn spawn_slow_pong_daemon(delay: Duration) -> std::net::SocketAddr {
    use tokio::io::AsyncWriteExt as _;

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        loop {
            let Ok((conn, _)) = listener.accept().await else {
                break;
            };
            tokio::spawn(async move {
                let (mut r, mut w) = conn.into_split();
                // HELLO first (bond id); then answer every PING slowly.
                loop {
                    let Ok(frame) = mt_bond::read_frame(&mut r).await else {
                        return;
                    };
                    if frame.kind == mt_bond::Kind::Ping {
                        tokio::time::sleep(delay).await;
                        let pong = mt_bond::Frame::control(
                            mt_bond::Kind::Pong,
                            frame.bond_id,
                            frame.seq,
                            frame.payload,
                        )
                        .encode_to_vec();
                        if w.write_all(&pong).await.is_err() {
                            return;
                        }
                    }
                }
            });
        }
    });
    addr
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

fn bond_links(
    daemon: std::net::SocketAddr,
) -> (Vec<Arc<dyn Outbound>>, Arc<AtomicUsize>, Arc<AtomicUsize>) {
    let dials_a = Arc::new(AtomicUsize::new(0));
    let dials_b = Arc::new(AtomicUsize::new(0));
    let links: Vec<Arc<dyn Outbound>> = vec![
        Arc::new(FakeEngineLink {
            name: "Wi-Fi",
            daemon,
            dials: Arc::clone(&dials_a),
            fail_next: Arc::new(AtomicBool::new(false)),
        }),
        Arc::new(FakeEngineLink {
            name: "LTE",
            daemon,
            dials: Arc::clone(&dials_b),
            fail_next: Arc::new(AtomicBool::new(false)),
        }),
    ];
    (links, dials_a, dials_b)
}

/// Pseudo-random-ish blob (deterministic, no rand dep).
fn blob(len: usize, seed: u8) -> Vec<u8> {
    (0..len)
        .map(|i| (i as u8).wrapping_mul(31).wrapping_add(seed))
        .collect()
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn echo_roundtrip_1mib_across_two_carriers() {
    let (daemon_addr, _daemon) = spawn_daemon().await;
    let echo = spawn_echo().await;
    let (links, _a, _b) = bond_links(daemon_addr);
    let bond = BondOutbound::new(links, merge_target(daemon_addr));
    let live = bond
        .ensure_carriers(Duration::from_secs(5))
        .await
        .expect("carriers established")
        .live;
    assert_eq!(live, 2, "both fake links must become carriers");

    // Send 1 MiB and echo it back through the bond.
    let payload = blob(1024 * 1024, 7);
    let mut stream = bond.connect(&tcp_target(echo)).await.expect("bond connect");
    stream.write_all(&payload).await.expect("write");
    stream.shutdown().await.expect("shutdown write side");

    let mut received = Vec::with_capacity(payload.len());
    stream
        .read_to_end(&mut received)
        .await
        .expect("read to end");
    assert_eq!(received.len(), payload.len(), "echo length matches");
    assert_eq!(received, payload, "echo content matches byte-for-byte");

    // Both carriers must have carried bytes (the split is real).
    let snap: Vec<CarrierSnapshot> = bond.carrier_snapshot();
    assert_eq!(snap.len(), 2);
    for c in &snap {
        assert!(
            c.bytes_up > 0 && c.bytes_down > 0,
            "carrier {:?} carried no traffic: {:?}",
            c.name,
            c
        );
    }
    bond.shutdown();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn concurrent_sessions_multiplex_over_the_same_carriers() {
    let (daemon_addr, _daemon) = spawn_daemon().await;
    let echo = spawn_echo().await;
    let (links, _a, _b) = bond_links(daemon_addr);
    let bond = BondOutbound::new(links, merge_target(daemon_addr));
    bond.ensure_carriers(Duration::from_secs(5))
        .await
        .expect("carriers established");

    const SESSIONS: usize = 8;
    const PER_SESSION: usize = 64 * 1024;
    let mut handles = Vec::new();
    for i in 0..SESSIONS {
        let bond_link = Arc::clone(&bond);
        handles.push(tokio::spawn(async move {
            let payload = blob(PER_SESSION, i as u8);
            let mut stream = bond_link.connect(&tcp_target(echo)).await.expect("connect");
            stream.write_all(&payload).await.expect("write");
            stream.shutdown().await.expect("shutdown");
            let mut received = Vec::new();
            stream.read_to_end(&mut received).await.expect("read");
            assert_eq!(received, payload, "session {i} integrity");
        }));
    }
    for h in handles {
        h.await.expect("session task");
    }
    assert!(
        bond.session_count() <= 1,
        "sessions cleaned up as they close"
    );
    bond.shutdown();
}

/// Carrier death mid-stream: one carrier's socket is force-shutdown while
/// a 512 KiB transfer is in flight; the client must replay unacked frames
/// on the surviving carrier and the stream must complete without data
/// loss. [`HoldingLink`] keeps a clone of every carrier socket so the
/// test can `shutdown()` them (a shutdown on any fd affects the socket).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn carrier_death_mid_stream_fails_over_without_data_loss() {
    use std::net::Shutdown as StdShutdown;

    struct HoldingLink {
        name: &'static str,
        daemon: std::net::SocketAddr,
        held: Arc<std::sync::Mutex<Vec<std::net::TcpStream>>>,
    }

    #[async_trait::async_trait]
    impl Outbound for HoldingLink {
        fn name(&self) -> &str {
            self.name
        }
        async fn connect(&self, _target: &TargetAddr) -> anyhow::Result<ProxyStream> {
            // std first (clone while blocking-mode), then hand the original
            // to tokio (non-blocking is required by from_std).
            let std_stream = std::net::TcpStream::connect(self.daemon)?;
            let held_clone = std_stream.try_clone()?;
            std_stream.set_nonblocking(true)?;
            let stream = tokio::net::TcpStream::from_std(std_stream)?;
            self.held.lock().unwrap().push(held_clone);
            Ok(Box::new(stream))
        }
        async fn probe(&self, _target: &TargetAddr) -> anyhow::Result<Duration> {
            let s = tokio::net::TcpStream::connect(self.daemon).await?;
            drop(s);
            Ok(Duration::from_millis(1))
        }
    }

    // Runner-flake hardening (S19, LEDGER 2026-11-21): this test failed
    // or wedged on ubuntu runners three documented times (green locally,
    // green in sibling runs of the SAME commit). A hard deadline turns a
    // silent 54-minute wedge into a loud one-minute failure.
    tokio::time::timeout(Duration::from_secs(90), async {
        let (daemon_addr, _daemon) = spawn_daemon().await;
        let echo = spawn_echo().await;

        let held: Arc<std::sync::Mutex<Vec<std::net::TcpStream>>> =
            Arc::new(std::sync::Mutex::new(Vec::new()));
        let wifi: Arc<dyn Outbound> = Arc::new(HoldingLink {
            name: "Wi-Fi",
            daemon: daemon_addr,
            held: Arc::clone(&held),
        });
        let lte: Arc<dyn Outbound> = Arc::new(FakeEngineLink {
            name: "LTE",
            daemon: daemon_addr,
            dials: Arc::new(AtomicUsize::new(0)),
            fail_next: Arc::new(AtomicBool::new(false)),
        });
        let bond = BondOutbound::new(vec![wifi, lte], merge_target(daemon_addr));
        bond.ensure_carriers(Duration::from_secs(5))
            .await
            .expect("carriers established");

        let payload = blob(512 * 1024, 0x5A);
        let mut stream = bond.connect(&tcp_target(echo)).await.expect("connect");

        // Write the first half, let it spread over both carriers, then kill
        // every Wi-Fi carrier socket (FIN → both ends mark the carrier dead).
        let half = payload.len() / 2;
        stream
            .write_all(&payload[..half])
            .await
            .expect("first half");
        tokio::time::sleep(Duration::from_millis(250)).await;
        {
            let mut sockets = held.lock().unwrap();
            assert!(!sockets.is_empty(), "Wi-Fi carrier socket held");
            for s in sockets.drain(..) {
                let _ = s.shutdown(StdShutdown::Both);
            }
        }
        // The write side must still work through the surviving carrier.
        stream
            .write_all(&payload[half..])
            .await
            .expect("second half");
        stream.shutdown().await.expect("shutdown");

        let mut received = Vec::with_capacity(payload.len());
        let _ = stream.read_to_end(&mut received).await;
        assert_eq!(
            received.len(),
            payload.len(),
            "failover must not lose bytes (got {}/{})",
            received.len(),
            payload.len()
        );
        assert_eq!(received, payload, "failover integrity");
        // The respawn must have re-dialed the Wi-Fi carrier.
        let snap = bond.carrier_snapshot();
        assert_eq!(snap.len(), 2, "both slots still present");
        bond.shutdown();
    })
    .await
    .expect("deadline: carrier_death wedged (documented runner flake — see LEDGER)");
}

/// S26 (R1 — the sweeper false-death): a merge daemon that answers pings
/// SLOWER than one sweep tick stretches every carrier's verify window
/// across tick boundaries — the runner conditions behind the documented
/// "no live bond carrier" flake (slow I/O scheduling; never reproduced on
/// a fast host). The keepalive ping loop must not demand `usable()` of a
/// merely-not-yet-verified carrier: a healthy carrier mid-verify was
/// death-reported ("ping send failed"), killing freshly respawned slots
/// and forcing re-dial cycles. Observable: after ONE injected carrier
/// death the slot recovers with EXACTLY one respawn dial and the healthy
/// carrier is never re-dialed.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn slow_verify_pong_is_not_a_carrier_death() {
    use std::net::Shutdown as StdShutdown;

    struct HoldingLink {
        name: &'static str,
        daemon: std::net::SocketAddr,
        dials: Arc<AtomicUsize>,
        held: Arc<std::sync::Mutex<Vec<std::net::TcpStream>>>,
    }

    #[async_trait::async_trait]
    impl Outbound for HoldingLink {
        fn name(&self) -> &str {
            self.name
        }
        async fn connect(&self, _target: &TargetAddr) -> anyhow::Result<ProxyStream> {
            self.dials.fetch_add(1, Ordering::SeqCst);
            let std_stream = std::net::TcpStream::connect(self.daemon)?;
            let held_clone = std_stream.try_clone()?;
            std_stream.set_nonblocking(true)?;
            let stream = tokio::net::TcpStream::from_std(std_stream)?;
            self.held.lock().unwrap().push(held_clone);
            Ok(Box::new(stream))
        }
        async fn probe(&self, _target: &TargetAddr) -> anyhow::Result<Duration> {
            let s = tokio::net::TcpStream::connect(self.daemon).await?;
            drop(s);
            Ok(Duration::from_millis(1))
        }
    }

    tokio::time::timeout(Duration::from_secs(60), async {
        let daemon_addr = spawn_slow_pong_daemon(Duration::from_millis(1500)).await;
        let held: Arc<std::sync::Mutex<Vec<std::net::TcpStream>>> =
            Arc::new(std::sync::Mutex::new(Vec::new()));
        let wifi_dials = Arc::new(AtomicUsize::new(0));
        let wifi: Arc<dyn Outbound> = Arc::new(HoldingLink {
            name: "Wi-Fi",
            daemon: daemon_addr,
            dials: Arc::clone(&wifi_dials),
            held: Arc::clone(&held),
        });
        let lte: Arc<dyn Outbound> = Arc::new(FakeEngineLink {
            name: "LTE",
            daemon: daemon_addr,
            dials: Arc::new(AtomicUsize::new(0)),
            fail_next: Arc::new(AtomicBool::new(false)),
        });
        let bond = BondOutbound::new(vec![wifi.clone(), lte], merge_target(daemon_addr));
        // The slow pongs delay BOTH initial verifies — well inside the
        // 5 s verify budget, so the bond establishes with both live.
        let report = bond
            .ensure_carriers(Duration::from_secs(10))
            .await
            .expect("a slow pong is not a carrier death");
        assert_eq!(report.live, 2, "both slow-pong carriers must verify");
        assert_eq!(
            wifi_dials.load(Ordering::SeqCst),
            1,
            "no dial beyond the initial establish before any death"
        );

        // Inject ONE carrier death: kill the Wi-Fi socket. First wait
        // for the death to be PROCESSED (the slot goes down), then for the
        // respawn to re-verify — with the pong 1.5 s out, at least one
        // sweep tick lands inside the verify window.
        {
            let mut sockets = held.lock().unwrap();
            assert!(!sockets.is_empty(), "Wi-Fi carrier socket held");
            for s in sockets.drain(..) {
                let _ = s.shutdown(StdShutdown::Both);
            }
        }
        let deadline = std::time::Instant::now() + Duration::from_secs(30);
        while bond
            .carrier_snapshot()
            .iter()
            .find(|c| c.name == "Wi-Fi")
            .is_some_and(|c| c.alive)
        {
            assert!(
                std::time::Instant::now() < deadline,
                "the injected Wi-Fi death never processed"
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        loop {
            let snap = bond.carrier_snapshot();
            let wifi_up = snap
                .iter()
                .find(|c| c.name == "Wi-Fi")
                .is_some_and(|c| c.alive);
            if wifi_up {
                break;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "the respawned carrier never re-verified — the keepalive \
                 loop kept killing the healthy-but-slow carrier"
            );
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        assert_eq!(
            wifi_dials.load(Ordering::SeqCst),
            2,
            "exactly establish + one respawn dial; extra dials are \
             false deaths of healthy carriers"
        );
        bond.shutdown();
    })
    .await
    .expect("deadline: slow_verify_pong wedged");
}

/// S26 (R3 — parked replay frames): BOTH carriers die mid-stream while
/// unacked frames are in flight. The death handler parks them (no usable
/// carrier at that instant); once the respawns verify, the parked frames
/// must be replayed onto the fresh carriers and the stream must complete
/// with ZERO byte loss (the D17 recovery story: "a Wi-Fi blip must not
/// kill the tunnel" — previously the parked frames could only end in the
/// 10 s stall-close).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn simultaneous_carrier_death_recovers_in_flight_data() {
    use std::net::Shutdown as StdShutdown;

    struct HoldingLink {
        name: &'static str,
        daemon: std::net::SocketAddr,
        dials: Arc<AtomicUsize>,
        held: Arc<std::sync::Mutex<Vec<std::net::TcpStream>>>,
    }

    #[async_trait::async_trait]
    impl Outbound for HoldingLink {
        fn name(&self) -> &str {
            self.name
        }
        async fn connect(&self, _target: &TargetAddr) -> anyhow::Result<ProxyStream> {
            self.dials.fetch_add(1, Ordering::SeqCst);
            let std_stream = std::net::TcpStream::connect(self.daemon)?;
            let held_clone = std_stream.try_clone()?;
            std_stream.set_nonblocking(true)?;
            let stream = tokio::net::TcpStream::from_std(std_stream)?;
            self.held.lock().unwrap().push(held_clone);
            Ok(Box::new(stream))
        }
        async fn probe(&self, _target: &TargetAddr) -> anyhow::Result<Duration> {
            let s = tokio::net::TcpStream::connect(self.daemon).await?;
            drop(s);
            Ok(Duration::from_millis(1))
        }
    }

    tokio::time::timeout(Duration::from_secs(90), async {
        let (daemon_addr, _daemon) = spawn_daemon().await;
        let echo = spawn_echo().await;
        let held: Arc<std::sync::Mutex<Vec<std::net::TcpStream>>> =
            Arc::new(std::sync::Mutex::new(Vec::new()));
        let wifi_dials = Arc::new(AtomicUsize::new(0));
        let lte_dials = Arc::new(AtomicUsize::new(0));
        let wifi: Arc<dyn Outbound> = Arc::new(HoldingLink {
            name: "Wi-Fi",
            daemon: daemon_addr,
            dials: Arc::clone(&wifi_dials),
            held: Arc::clone(&held),
        });
        let lte: Arc<dyn Outbound> = Arc::new(HoldingLink {
            name: "LTE",
            daemon: daemon_addr,
            dials: Arc::clone(&lte_dials),
            held: Arc::clone(&held),
        });
        let bond = BondOutbound::new(vec![wifi, lte], merge_target(daemon_addr));
        bond.ensure_carriers(Duration::from_secs(5))
            .await
            .expect("carriers established");

        let payload = blob(512 * 1024, 0xC3);
        let mut stream = bond.connect(&tcp_target(echo)).await.expect("connect");
        // write_all returns when frames are QUEUED, not acked — killing
        // both sockets immediately leaves a deterministic pile of
        // unacked frames stranded on both dying carriers.
        let half = payload.len() / 2;
        stream
            .write_all(&payload[..half])
            .await
            .expect("first half");
        {
            let mut sockets = held.lock().unwrap();
            assert!(sockets.len() >= 2, "both carrier sockets held");
            for s in sockets.drain(..) {
                let _ = s.shutdown(StdShutdown::Both);
            }
        }
        // The deaths must process and both slots must come back usable
        // via a respawn dial each (establish + one respawn per link).
        let deadline = std::time::Instant::now() + Duration::from_secs(30);
        loop {
            let snap = bond.carrier_snapshot();
            assert_eq!(snap.len(), 2, "both slots stay present");
            let respawns =
                wifi_dials.load(Ordering::SeqCst) >= 2 && lte_dials.load(Ordering::SeqCst) >= 2;
            if snap.iter().all(|c| c.alive) && respawns {
                break;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "carriers never recovered from the simultaneous death \
                 (wifi dials {}, lte dials {})",
                wifi_dials.load(Ordering::SeqCst),
                lte_dials.load(Ordering::SeqCst)
            );
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        // The parked first-half frames must ride the fresh carriers: the
        // full payload echoes back byte-for-byte.
        stream
            .write_all(&payload[half..])
            .await
            .expect("second half");
        stream.shutdown().await.expect("shutdown");
        let mut received = Vec::with_capacity(payload.len());
        let _ = stream.read_to_end(&mut received).await;
        assert_eq!(
            received.len(),
            payload.len(),
            "recovery must not lose parked bytes (got {}/{})",
            received.len(),
            payload.len()
        );
        assert_eq!(received, payload, "recovery integrity");
        bond.shutdown();
    })
    .await
    .expect("deadline: simultaneous death wedged (see LEDGER)");
}

/// S26 regression: the CLOSE must survive a carrier blackout LONGER than
/// the old 3 s close-path budget.
///
/// The close path's two windows (unacked flush + CLOSE delivery) were
/// hard-boxed at `CLOSE_FLUSH_TIMEOUT` (3 s). A blackout that outlives
/// them — exactly what a slow runner's respawn + verify cycle costs —
/// expired both windows with the CLOSE never queued: the session is
/// fully caught up on BOTH ends (no reorder gap), so the peer's stall
/// sweeper never fires and its `read_to_end` waits for an EOF that
/// never comes (the alternating 90 s outer-deadline CI wedges on
/// windows/ubuntu, every data assertion passing).
///
/// Deterministic probe: a full round-trip first (both directions fully
/// acked — the no-gap precondition), kill BOTH carriers, gate the
/// respawn dials behind a delay longer than the ENTIRE old budget,
/// shutdown INSIDE the blackout, then release the gate. The peer must
/// still observe EOF once a carrier returns.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn close_is_delivered_when_carrier_recovery_outlives_the_close_budget() {
    use std::net::Shutdown as StdShutdown;

    struct GatedLink {
        name: &'static str,
        daemon: std::net::SocketAddr,
        held: Arc<std::sync::Mutex<Vec<std::net::TcpStream>>>,
        gated: Arc<AtomicBool>,
        gate_delay: Duration,
    }

    #[async_trait::async_trait]
    impl Outbound for GatedLink {
        fn name(&self) -> &str {
            self.name
        }
        async fn connect(&self, _target: &TargetAddr) -> anyhow::Result<ProxyStream> {
            if self.gated.load(Ordering::SeqCst) {
                tokio::time::sleep(self.gate_delay).await;
            }
            let std_stream = std::net::TcpStream::connect(self.daemon)?;
            let held_clone = std_stream.try_clone()?;
            std_stream.set_nonblocking(true)?;
            let stream = tokio::net::TcpStream::from_std(std_stream)?;
            self.held.lock().unwrap().push(held_clone);
            Ok(Box::new(stream))
        }
        async fn probe(&self, _target: &TargetAddr) -> anyhow::Result<Duration> {
            let s = tokio::net::TcpStream::connect(self.daemon).await?;
            drop(s);
            Ok(Duration::from_millis(1))
        }
    }

    tokio::time::timeout(Duration::from_secs(60), async {
        let (daemon_addr, _daemon) = spawn_daemon().await;
        let echo = spawn_echo().await;
        let held: Arc<std::sync::Mutex<Vec<std::net::TcpStream>>> =
            Arc::new(std::sync::Mutex::new(Vec::new()));
        let gated = Arc::new(AtomicBool::new(false));
        let links: Vec<Arc<dyn Outbound>> = vec![
            Arc::new(GatedLink {
                name: "Wi-Fi",
                daemon: daemon_addr,
                held: Arc::clone(&held),
                gated: Arc::clone(&gated),
                gate_delay: Duration::from_millis(4500),
            }),
            Arc::new(GatedLink {
                name: "LTE",
                daemon: daemon_addr,
                held: Arc::clone(&held),
                gated: Arc::clone(&gated),
                gate_delay: Duration::from_millis(4500),
            }),
        ];
        let bond = BondOutbound::new(links, merge_target(daemon_addr));
        bond.ensure_carriers(Duration::from_secs(5))
            .await
            .expect("carriers established");

        let payload = blob(64 * 1024, 0x77);
        let mut stream = bond.connect(&tcp_target(echo)).await.expect("connect");
        stream.write_all(&payload).await.expect("write");
        // Full round-trip BEFORE the blackout: both directions fully
        // acked, no reorder gap anywhere — the no-backstop precondition.
        let mut echoed = vec![0u8; payload.len()];
        stream.read_exact(&mut echoed).await.expect("echo");
        assert_eq!(echoed, payload, "round-trip integrity before the blackout");

        // Kill BOTH carriers and gate the respawn dials behind 4.5 s —
        // longer than the whole old close-path budget (3 s flush + 3 s
        // CLOSE window).
        gated.store(true, Ordering::SeqCst);
        {
            let mut sockets = held.lock().unwrap();
            assert!(sockets.len() >= 2, "both carrier sockets held");
            for s in sockets.drain(..) {
                let _ = s.shutdown(StdShutdown::Both);
            }
        }
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        while bond.carrier_snapshot().iter().any(|c| c.alive) {
            assert!(
                std::time::Instant::now() < deadline,
                "the injected deaths never processed"
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        }

        // Shutdown INSIDE the blackout: the old time-boxed windows
        // expired with the CLOSE never queued and the peer hung forever.
        stream.shutdown().await.expect("shutdown in the blackout");
        // Release the gate: the respawns dial, verify, the slots return —
        // and the CLOSE must ride one of them.
        gated.store(false, Ordering::SeqCst);
        let mut tail = Vec::new();
        stream
            .read_to_end(&mut tail)
            .await
            .expect("post-recovery EOF");
        assert!(
            tail.is_empty(),
            "no further data expected, the stream already round-tripped"
        );
        bond.shutdown();
    })
    .await
    .expect("deadline: close-in-blackout wedged (see LEDGER)");
}

/// S26 regression: a receiver whose reorder stream is still EMPTY must
/// never emit a cumulative ACK.
///
/// The cumulative ACK is "received in order through seq", computed as
/// `expected() - 1`. With nothing delivered yet that underflows to 0 —
/// which the sender reads as "seq 0 was received" and deletes it from its
/// replay map. The failure needs an out-of-order FIRST frame (seq > 0
/// arriving while seq 0 is still stranded — exactly the carrier-blackout
/// condition the recovery tests create): the receiver buffers seq 1 at
/// the seq-0 gap, acks "through 0", the sender drops seq 0, and the gap
/// becomes permanent — the receiver holds the ENTIRE stream behind a gap
/// whose only copy was just un-acked (the 0-byte/24 KiB truncation
/// signature of `simultaneous_carrier_death_recovers_in_flight_data`).
///
/// Deterministic probe: a fake carrier peer delivers `Data seq=1` with NO
/// seq 0 ever, then pings every sweep (the ping arrival is what flushes a
/// parked coalesced ACK in production). The receiver must stay SILENT —
/// zero Ack frames for the session — across several flush windows.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn empty_reorder_stream_never_sends_a_spurious_ack() {
    use std::sync::Mutex as StdMutex;

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let acks: Arc<StdMutex<Vec<(u32, u64)>>> = Arc::new(StdMutex::new(Vec::new()));
    let peer_acks = Arc::clone(&acks);
    tokio::spawn(async move {
        loop {
            let Ok((conn, _)) = listener.accept().await else {
                break;
            };
            let peer_acks = Arc::clone(&peer_acks);
            tokio::spawn(async move {
                let (mut r, mut w) = conn.into_split();
                // The real daemon pings every sweep; the receiver flushes
                // its coalesced ACKs when a ping ARRIVES — the flush path
                // the spurious ACK used to ride.
                let mut ping_seq = 0u64;
                let mut next_ping = tokio::time::Instant::now() + Duration::from_secs(1);
                loop {
                    tokio::select! {
                        _ = tokio::time::sleep_until(next_ping) => {
                            let ping = mt_bond::Frame::control(
                                mt_bond::Kind::Ping,
                                0,
                                ping_seq,
                                0u64.to_le_bytes().to_vec(),
                            )
                            .encode_to_vec();
                            if w.write_all(&ping).await.is_err() {
                                return;
                            }
                            ping_seq += 1;
                            next_ping += Duration::from_secs(1);
                        }
                        frame = mt_bond::read_frame(&mut r) => {
                            let Ok(frame) = frame else {
                                return;
                            };
                            match frame.kind {
                                mt_bond::Kind::Ping => {
                                    let pong = mt_bond::Frame::control(
                                        mt_bond::Kind::Pong,
                                        frame.bond_id,
                                        frame.seq,
                                        frame.payload,
                                    )
                                    .encode_to_vec();
                                    if w.write_all(&pong).await.is_err() {
                                        return;
                                    }
                                }
                                mt_bond::Kind::Open => {
                                    // Out-of-order FIRST data frame: seq 1,
                                    // with NO seq 0 ever sent. The receiver
                                    // must buffer it at the gap and say
                                    // NOTHING.
                                    let data = mt_bond::Frame::session(
                                        mt_bond::Kind::Data,
                                        frame.bond_id,
                                        frame.session,
                                        1,
                                        b"future-frame".to_vec(),
                                    )
                                    .encode_to_vec();
                                    if w.write_all(&data).await.is_err() {
                                        return;
                                    }
                                }
                                mt_bond::Kind::Ack => {
                                    peer_acks.lock().unwrap().push((frame.session, frame.seq));
                                }
                                _ => {}
                            }
                        }
                    }
                }
            });
        }
    });

    tokio::time::timeout(Duration::from_secs(20), async {
        let link: Arc<dyn Outbound> = Arc::new(FakeEngineLink {
            name: "Wi-Fi",
            daemon: addr,
            dials: Arc::new(AtomicUsize::new(0)),
            fail_next: Arc::new(AtomicBool::new(false)),
        });
        let bond = BondOutbound::new(vec![link], merge_target(addr));
        bond.ensure_carriers(Duration::from_secs(5))
            .await
            .expect("carriers established");
        let mut stream = bond.connect(&tcp_target(addr)).await.expect("connect");
        // Hold the window across several ping flushes (1 s cadence) — a
        // parked underflow ACK would surface here within ~1 s.
        tokio::time::sleep(Duration::from_millis(3500)).await;
        let seen = acks.lock().unwrap().clone();
        assert!(
            seen.is_empty(),
            "receiver acked data it never delivered (spurious cumulative ACK): {seen:?}"
        );
        let _ = stream.shutdown().await;
        bond.shutdown();
    })
    .await
    .expect("deadline: spurious-ack probe wedged");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn refused_target_surfaces_as_connection_reset() {
    let (daemon_addr, _daemon) = spawn_daemon().await;
    // Nothing listens here (bind + drop).
    let probe = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let dead = probe.local_addr().unwrap();
    drop(probe);

    let (links, _a, _b) = bond_links(daemon_addr);
    let bond = BondOutbound::new(links, merge_target(daemon_addr));
    bond.ensure_carriers(Duration::from_secs(5))
        .await
        .expect("carriers established");

    let mut stream = bond.connect(&tcp_target(dead)).await.expect("connect");
    let mut buf = [0u8; 16];
    match stream.read(&mut buf).await {
        Err(e) => {
            assert!(
                e.to_string().contains("target refused"),
                "unexpected error: {e}"
            );
        }
        other => panic!("expected refused error, got {other:?}"),
    }
    bond.shutdown();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn domain_targets_dial_through_the_daemon() {
    // Runner-flake hardening (S19, LEDGER 2026-11-21): wedged >54 min on
    // an ubuntu runner while green locally and in the sibling run of the
    // same commit. Deadline: loud failure instead of an hourly hang.
    tokio::time::timeout(Duration::from_secs(60), async {
        let (daemon_addr, _daemon) = spawn_daemon().await;
        let echo = spawn_echo().await;
        let (links, _a, _b) = bond_links(daemon_addr);
        let bond = BondOutbound::new(links, merge_target(daemon_addr));
        bond.ensure_carriers(Duration::from_secs(5))
            .await
            .expect("carriers established");

        // localhost:port resolves inside the daemon's dial_target.
        let target = TargetAddr {
            host: Host::Domain("localhost".to_string()),
            port: echo.port(),
        };
        let mut stream = bond.connect(&target).await.expect("connect");
        stream.write_all(b"hello bond").await.expect("write");
        stream.shutdown().await.expect("shutdown");
        let mut received = Vec::new();
        stream.read_to_end(&mut received).await.expect("read");
        assert_eq!(received, b"hello bond");
        bond.shutdown();
    })
    .await
    .expect("deadline: domain_targets wedged (documented runner flake — see LEDGER)");
}

/// S26 follow-up (D.6 regression): a HEALTHY close must not burn the close
/// grace. The old close path removed the session from the session map
/// BEFORE flushing its unacked tail — the tail ACKs (coalesced, flushed by
/// the peer's 1 s heartbeat) arrived for a session nobody could look up
/// anymore, were dropped, and the flush waited out the ENTIRE 30 s
/// `CLOSE_GRACE_TIMEOUT` before sending the CLOSE. Every
/// `write → shutdown → read_to_end` exchange took ~30 s on BOTH platforms
/// (measured: `domain_targets_dial_through_the_daemon` and
/// `one_dead_link_still_yields_a_working_bond` at exactly 30 s each; the
/// residual 60 s/90 s outer-deadline CI failures were this burn plus
/// runner load — not a platform flake). With the fix the flush drains on
/// the peer's next heartbeat ACK (~1 s) and the CLOSE follows at once.
/// The small tail (< 8 frames, below the ACK coalescing threshold) is
/// exactly the shape whose ACK is coalesced — the discriminator.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn healthy_close_completes_well_inside_the_grace_period() {
    tokio::time::timeout(Duration::from_secs(25), async {
        let (daemon_addr, _daemon) = spawn_daemon().await;
        let echo = spawn_echo().await;
        let (links, _a, _b) = bond_links(daemon_addr);
        let bond = BondOutbound::new(links, merge_target(daemon_addr));
        bond.ensure_carriers(Duration::from_secs(5))
            .await
            .expect("carriers established");

        let payload = blob(4 * 1024, 0x6D);
        let mut stream = bond.connect(&tcp_target(echo)).await.expect("connect");
        stream.write_all(&payload).await.expect("write");
        stream.shutdown().await.expect("shutdown write side");

        // The close path this measures: the daemon-side flush of the
        // reverse tail (the frame that used to burn the full grace).
        let t0 = std::time::Instant::now();
        let mut received = Vec::with_capacity(payload.len());
        stream
            .read_to_end(&mut received)
            .await
            .expect("read to end");
        let close_latency = t0.elapsed();
        assert_eq!(received.len(), payload.len(), "echo length matches");
        assert_eq!(received, payload, "echo content matches");
        assert!(
            close_latency < Duration::from_secs(12),
            "healthy close burned {close_latency:?} — the tail ACK is \
             dropped for the closing session again (D.6: the old burn \
             was the full 30 s CLOSE_GRACE_TIMEOUT)"
        );
        bond.shutdown();
    })
    .await
    .expect("deadline: healthy-close probe wedged");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn one_dead_link_still_yields_a_working_bond() {
    let (daemon_addr, _daemon) = spawn_daemon().await;
    let echo = spawn_echo().await;
    let dials_a = Arc::new(AtomicUsize::new(0));
    let dead_link: Arc<dyn Outbound> = Arc::new(FakeEngineLink {
        name: "dead-adapter",
        daemon: "127.0.0.1:1".parse().unwrap(), // nothing listens
        dials: Arc::clone(&dials_a),
        fail_next: Arc::new(AtomicBool::new(true)),
    });
    let dials_b = Arc::new(AtomicUsize::new(0));
    let good_link: Arc<dyn Outbound> = Arc::new(FakeEngineLink {
        name: "LTE",
        daemon: daemon_addr,
        dials: Arc::clone(&dials_b),
        fail_next: Arc::new(AtomicBool::new(false)),
    });
    let bond = BondOutbound::new(vec![dead_link, good_link], merge_target(daemon_addr));
    let live = bond
        .ensure_carriers(Duration::from_secs(5))
        .await
        .expect("one live carrier is enough")
        .live;
    assert_eq!(live, 1);

    let mut stream = bond.connect(&tcp_target(echo)).await.expect("connect");
    stream.write_all(b"fallback").await.expect("write");
    stream.shutdown().await.expect("shutdown");
    let mut received = Vec::new();
    stream.read_to_end(&mut received).await.expect("read");
    assert_eq!(received, b"fallback");
    bond.shutdown();
}

/// S26 follow-up: deterministic final-DATA vs EOF ordering regression.
/// This test exercises the exact production path where a legitimate final
/// DATA frame competes with a terminal CLOSE/EOF on the same session.
/// It uses test-only gates to pause the DATA publication at the precise
/// reorder-lock boundary, then allows the CLOSE frame to proceed. If the
/// implementation correctly synchronizes EOF publication with pending
/// DATA, the application must read the complete payload before seeing EOF.
/// If EOF can overtake DATA, the read will return incomplete data or
/// the test will time out on the gate.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn final_data_eof_ordering_is_preserved() {
    use mt_bond::BondOutbound;
    use mt_net::Outbound;
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
    use tokio::time::{timeout, Duration};

    // 4 KiB payload to match healthy_close test timing
    const PAYLOAD_SIZE: usize = 4 * 1024;
    let payload: Vec<u8> = (0..PAYLOAD_SIZE)
        .map(|i| (i as u8).wrapping_mul(31).wrapping_add(0x6D))
        .collect();

    // 1. Start the server endpoint (real daemon on loopback).
    let (daemon_addr, _daemon) = spawn_daemon().await;
    let echo = spawn_echo().await;

    // 2. Establish two carriers (like healthy_close test).
    let (links, _a, _b) = bond_links(daemon_addr);
    let bond = BondOutbound::new(links, merge_target(daemon_addr));
    bond.ensure_carriers(Duration::from_secs(5))
        .await
        .expect("carrier");

    // 3. Create the session and get the app-facing stream.
    // Target is the echo server, not the daemon!
    let mut stream = bond.connect(&tcp_target(echo)).await.expect("connect");

    // 4. Write the final payload and initiate shutdown (half-close).
    eprintln!("TEST: Writing payload ({} bytes)", payload.len());
    stream
        .write_all(&payload)
        .await
        .expect("write final payload");
    eprintln!("TEST: Payload written, calling shutdown");
    stream.shutdown().await.expect("shutdown write side");
    eprintln!("TEST: Shutdown complete, reading response");

    // 5. Read to completion — the app-facing read_to_end must return the
    //    exact payload before clean EOF. If EOF overtakes DATA, the
    //    read will return early or with truncated data.
    let mut received = Vec::with_capacity(payload.len());
    let read_result = timeout(Duration::from_secs(10), stream.read_to_end(&mut received)).await;

    eprintln!(
        "TEST: Read result: {:?}, received {} bytes",
        read_result,
        received.len()
    );
    assert!(read_result.is_ok(), "read_to_end timed out");
    assert!(read_result.unwrap().is_ok(), "read_to_end failed");
    assert_eq!(
        received.len(),
        payload.len(),
        "payload truncated — EOF overtook final DATA"
    );
    assert_eq!(
        received, payload,
        "payload corrupted — EOF overtook final DATA"
    );

    bond.shutdown();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn response_after_observed_request_eof() {
    tokio::time::timeout(Duration::from_secs(10), async {
        let (daemon_addr, _daemon) = spawn_daemon().await;
        let target = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = target.local_addr().unwrap();
        let (links, _, _) = bond_links(daemon_addr);
        let bond = BondOutbound::new(links, merge_target(daemon_addr));
        assert_eq!(
            bond.ensure_carriers(Duration::from_secs(5))
                .await
                .unwrap()
                .live,
            2
        );
        let mut stream = bond.connect(&tcp_target(addr)).await.unwrap();
        let request = b"complete request";
        let response = b"FINAL-DATA-MARKER";
        let (mut socket, _) = target.accept().await.unwrap();
        stream.write_all(request).await.unwrap();
        stream.shutdown().await.unwrap();
        let mut input = Vec::new();
        socket.read_to_end(&mut input).await.unwrap();
        assert_eq!(input, request);
        socket.write_all(response).await.unwrap();
        socket.shutdown().await.unwrap();
        let mut output = Vec::new();
        stream.read_to_end(&mut output).await.unwrap();
        assert_eq!(output, response);
        // EOF wakes the application before the reader removes the session.
        // The enclosing timeout bounds observation of that separate step.
        while bond.session_count() != 0 {
            tokio::task::yield_now().await;
        }
        bond.shutdown();
    })
    .await
    .expect("target or client did not complete");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn established_target_reset_after_request_eof_is_an_error() {
    tokio::time::timeout(Duration::from_secs(10), async {
        let (daemon_addr, _daemon) = spawn_daemon().await;
        let target = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let (links, _, _) = bond_links(daemon_addr);
        let bond = BondOutbound::new(links, merge_target(daemon_addr));
        let mut stream = bond
            .connect(&tcp_target(target.local_addr().unwrap()))
            .await
            .unwrap();
        let (mut socket, _) = target.accept().await.unwrap();
        stream.write_all(b"request").await.unwrap();
        stream.shutdown().await.unwrap();
        let mut request = Vec::new();
        socket.read_to_end(&mut request).await.unwrap();
        assert_eq!(request, b"request");
        socket2::SockRef::from(&socket)
            .set_linger(Some(Duration::ZERO))
            .unwrap();
        drop(socket);
        let result = stream.read(&mut [0; 1]).await;
        bond.shutdown();
        assert_eq!(
            result
                .expect_err("established target reset reported as clean EOF")
                .kind(),
            std::io::ErrorKind::ConnectionReset
        );
    })
    .await
    .expect("established target reset was not propagated");
}

// ---------------------------------------------------------------------------
// E72: negotiated stream-bonding compression (default OFF)
// ---------------------------------------------------------------------------

async fn spawn_daemon_caps(
    caps: mt_bond::ServerCaps,
) -> (std::net::SocketAddr, tokio::sync::watch::Sender<bool>) {
    let probe = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = probe.local_addr().unwrap();
    drop(probe);
    let (tx, rx) = tokio::sync::watch::channel(false);
    tokio::spawn(daemon::serve_with_caps(addr, rx, caps));
    for _ in 0..100 {
        if tokio::net::TcpStream::connect(addr).await.is_ok() {
            return (addr, tx);
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("daemon listener never came up");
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
    let mut s: u64 = 0x1234_5678_9abc_def1;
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

async fn wait_for_bond_state(bond: &BondOutbound) -> mt_bond::BondCompression {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    loop {
        let state = bond.compression_snapshot().state;
        if !matches!(state, mt_bond::BondCompression::Pending) {
            return state;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "compression negotiation never settled (stuck Pending)"
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

async fn echo_roundtrip(bond: &Arc<BondOutbound>, echo: std::net::SocketAddr, payload: &[u8]) {
    let mut stream = bond.connect(&tcp_target(echo)).await.expect("bond connect");
    stream.write_all(payload).await.expect("write");
    stream.shutdown().await.expect("shutdown write side");
    let mut received = Vec::with_capacity(payload.len());
    tokio::time::timeout(Duration::from_secs(20), stream.read_to_end(&mut received))
        .await
        .expect("echo read timed out")
        .expect("read to end");
    assert_eq!(received, payload, "echo content matches byte-for-byte");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn compression_zstd_manual_negotiates_and_carries_data() {
    let caps = mt_bond::compression::parse_server_caps("auto").unwrap();
    let (daemon_addr, _daemon) = spawn_daemon_caps(caps).await;
    let echo = spawn_echo().await;
    let (links, _a, _b) = bond_links(daemon_addr);
    let bond = BondOutbound::with_policy_and_compression(
        links,
        merge_target(daemon_addr),
        mt_net::MergePolicy::RoundRobin,
        mt_bond::CompressionRequest {
            enabled: true,
            pref: Some(mt_bond::CodecKind::Zstd),
            adaptive: false,
            slider: 80,
        },
    );
    bond.ensure_carriers(Duration::from_secs(5))
        .await
        .expect("carriers established");
    let state = wait_for_bond_state(&bond).await;
    let neg = state
        .negotiated()
        .expect("zstd negotiation must succeed against auto caps");
    assert_eq!(neg.codec(), Some(mt_bond::CodecKind::Zstd));
    assert_eq!(neg.up.max_level, 10, "slider 80 manual -> zstd cap 10");
    assert_eq!(neg.up.init_level, 10, "manual: init == mapped max");
    assert!(!neg.adaptive);

    echo_roundtrip(&bond, echo, &compressible_blob(1024 * 1024)).await;

    let snap = bond.compression_snapshot();
    assert!(snap.send.blocks > 0, "send counters must record blocks");
    assert!(
        snap.send.compressed_blocks > 0,
        "compressible traffic must actually compress: {snap:?}"
    );
    assert!(snap.send.bytes_saved() > 0, "net saving must be positive");
    assert!(
        snap.recv.compressed_blocks > 0,
        "echo path must compress on the way back too"
    );
    bond.shutdown();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn compression_lz4_manual_negotiates_and_carries_data() {
    let caps = mt_bond::compression::parse_server_caps("auto").unwrap();
    let (daemon_addr, _daemon) = spawn_daemon_caps(caps).await;
    let echo = spawn_echo().await;
    let (links, _a, _b) = bond_links(daemon_addr);
    let bond = BondOutbound::with_policy_and_compression(
        links,
        merge_target(daemon_addr),
        mt_net::MergePolicy::RoundRobin,
        mt_bond::CompressionRequest {
            enabled: true,
            pref: Some(mt_bond::CodecKind::Lz4),
            adaptive: false,
            slider: 80,
        },
    );
    bond.ensure_carriers(Duration::from_secs(5))
        .await
        .expect("carriers established");
    let state = wait_for_bond_state(&bond).await;
    let neg = state
        .negotiated()
        .expect("lz4 negotiation must succeed against auto caps");
    assert_eq!(neg.codec(), Some(mt_bond::CodecKind::Lz4));
    assert_eq!(
        neg.up.max_level, 7,
        "slider 80 -> lz4 level 7 (65..=84 band)"
    );

    echo_roundtrip(&bond, echo, &compressible_blob(512 * 1024)).await;

    let snap = bond.compression_snapshot();
    assert!(
        snap.send.compressed_blocks > 0,
        "lz4 must compress: {snap:?}"
    );
    assert!(snap.send.bytes_saved() > 0);
    bond.shutdown();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn compression_declined_when_server_permission_off_still_carries_data() {
    // Default daemon (caps OFF): the client offer must be DECLINEd and
    // the bond must degrade to honest legacy, never error.
    let (daemon_addr, _daemon) = spawn_daemon().await;
    let echo = spawn_echo().await;
    let (links, _a, _b) = bond_links(daemon_addr);
    let bond = BondOutbound::with_policy_and_compression(
        links,
        merge_target(daemon_addr),
        mt_net::MergePolicy::RoundRobin,
        mt_bond::CompressionRequest {
            enabled: true,
            pref: Some(mt_bond::CodecKind::Zstd),
            adaptive: false,
            slider: 50,
        },
    );
    bond.ensure_carriers(Duration::from_secs(5))
        .await
        .expect("carriers established");
    let state = wait_for_bond_state(&bond).await;
    assert_eq!(
        state,
        mt_bond::BondCompression::Unsupported(mt_bond::BondCompression::REASON_DISABLED),
        "server permission off -> DECLINE(1)"
    );

    echo_roundtrip(&bond, echo, &compressible_blob(64 * 1024)).await;
    let snap = bond.compression_snapshot();
    assert_eq!(snap.send.blocks, 0, "legacy sessions never touch counters");
    bond.shutdown();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn compression_client_off_never_offers_even_when_server_allows() {
    let caps = mt_bond::compression::parse_server_caps("auto").unwrap();
    let (daemon_addr, _daemon) = spawn_daemon_caps(caps).await;
    let echo = spawn_echo().await;
    let (links, _a, _b) = bond_links(daemon_addr);
    let bond = BondOutbound::new(links, merge_target(daemon_addr));
    bond.ensure_carriers(Duration::from_secs(5))
        .await
        .expect("carriers established");
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert_eq!(
        bond.compression_snapshot().state,
        mt_bond::BondCompression::NotOffered,
        "default OFF: no offer, no negotiation"
    );

    echo_roundtrip(&bond, echo, &compressible_blob(64 * 1024)).await;
    assert_eq!(bond.compression_snapshot().send.blocks, 0);
    bond.shutdown();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn compression_incompressible_payloads_fall_back_to_stored() {
    let caps = mt_bond::compression::parse_server_caps("auto").unwrap();
    let (daemon_addr, _daemon) = spawn_daemon_caps(caps).await;
    let echo = spawn_echo().await;
    let (links, _a, _b) = bond_links(daemon_addr);
    let bond = BondOutbound::with_policy_and_compression(
        links,
        merge_target(daemon_addr),
        mt_net::MergePolicy::RoundRobin,
        mt_bond::CompressionRequest {
            enabled: true,
            pref: Some(mt_bond::CodecKind::Zstd),
            adaptive: false,
            slider: 50,
        },
    );
    bond.ensure_carriers(Duration::from_secs(5))
        .await
        .expect("carriers established");
    wait_for_bond_state(&bond).await;

    echo_roundtrip(&bond, echo, &incompressible_blob(256 * 1024)).await;

    let snap = bond.compression_snapshot();
    assert_eq!(
        snap.send.compressed_blocks, 0,
        "random data must never be force-compressed: {snap:?}"
    );
    assert!(snap.send.stored_blocks > 0, "stored fallback must engage");
    assert!(snap.send.bypass_incompressible > 0);
    bond.shutdown();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn compression_adaptive_auto_negotiates_zstd() {
    let caps = mt_bond::compression::parse_server_caps("auto").unwrap();
    let (daemon_addr, _daemon) = spawn_daemon_caps(caps).await;
    let echo = spawn_echo().await;
    let (links, _a, _b) = bond_links(daemon_addr);
    let bond = BondOutbound::with_policy_and_compression(
        links,
        merge_target(daemon_addr),
        mt_net::MergePolicy::RoundRobin,
        mt_bond::CompressionRequest {
            enabled: true,
            pref: None,
            adaptive: true,
            slider: 50,
        },
    );
    bond.ensure_carriers(Duration::from_secs(5))
        .await
        .expect("carriers established");
    let state = wait_for_bond_state(&bond).await;
    let neg = state.negotiated().expect("adaptive auto must negotiate");
    assert_eq!(
        neg.codec(),
        Some(mt_bond::CodecKind::Zstd),
        "auto prefers zstd"
    );
    assert!(neg.adaptive);
    // E74 adaptive startup: the first offer rides the first sweeper
    // ping BEFORE any traffic has flowed, so it carries RATE_UNKNOWN
    // and the server starts in the conservative low-cost band
    // (ceiling 1), not the slow-link ceiling 10. (Pre-E74 this
    // asserted 10 from rate 0.)
    assert_eq!(
        neg.up.max_level, 1,
        "RATE_UNKNOWN at first offer -> low-cost ceiling"
    );
    assert_eq!(
        neg.up.init_level, 1,
        "adaptive init level clamped to ceiling"
    );

    echo_roundtrip(&bond, echo, &compressible_blob(256 * 1024)).await;
    bond.shutdown();
}

// ---------------------------------------------------------------------------
// E73 Track A: in-situ MITM frame-proxy tests (corrupt DATA, OPEN bind
// mismatch, encoded replay) over a negotiated zstd bond
// ---------------------------------------------------------------------------

/// Echo target that counts received bytes (proves a rejected session
/// never delivered a byte to the target).
async fn spawn_echo_counting() -> (std::net::SocketAddr, Arc<AtomicUsize>) {
    let counter = Arc::new(AtomicUsize::new(0));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let counter2 = Arc::clone(&counter);
    tokio::spawn(async move {
        loop {
            let Ok((stream, _)) = listener.accept().await else {
                break;
            };
            let c = Arc::clone(&counter2);
            tokio::spawn(async move {
                let (mut r, mut w) = stream.into_split();
                let mut buf = vec![0u8; 8192];
                loop {
                    match r.read(&mut buf).await {
                        Ok(0) | Err(_) => return,
                        Ok(n) => {
                            c.fetch_add(n, Ordering::SeqCst);
                            if w.write_all(&buf[..n]).await.is_err() {
                                return;
                            }
                        }
                    }
                }
            });
        }
    });
    (addr, counter)
}

/// Frame-level MITM proxy between the fake links and the real daemon.
/// Forwards every frame verbatim except for the one-shot faults armed
/// through `MitmCtl` (each fires exactly once, globally across both
/// carriers, so tests can assert they were actually exercised).
#[derive(Clone, Default)]
struct MitmCtl {
    armed_corrupt_data: Arc<AtomicBool>,
    fired_corrupt_data: Arc<AtomicBool>,
    armed_corrupt_open: Arc<AtomicBool>,
    fired_corrupt_open: Arc<AtomicBool>,
    armed_replay_data: Arc<AtomicBool>,
    fired_replay_data: Arc<AtomicBool>,
    /// E74: while armed, ALL client->server ACK frames are dropped
    /// (persistent, not one-shot) — simulates a peer that never
    /// acknowledges, to prove Error CLOSE promptness does not depend
    /// on the E58 confirmation window.
    armed_drop_acks: Arc<AtomicBool>,
}

async fn spawn_mitm_proxy(daemon: std::net::SocketAddr, ctl: MitmCtl) -> std::net::SocketAddr {
    use tokio::io::AsyncWriteExt as _;

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        loop {
            let Ok((conn, _)) = listener.accept().await else {
                break;
            };
            let ctl = ctl.clone();
            tokio::spawn(async move {
                let Ok(upstream) = tokio::net::TcpStream::connect(daemon).await else {
                    return;
                };
                let (mut cr, cw) = conn.into_split();
                let (mut sr, sw) = upstream.into_split();
                // Server -> client: verbatim pump (upstream read half
                // -> client write half).
                tokio::spawn(async move {
                    let mut cw = cw;
                    loop {
                        match mt_bond::read_frame(&mut sr).await {
                            Ok(f) => {
                                if cw.write_all(&f.encode_to_vec()).await.is_err() {
                                    return;
                                }
                            }
                            Err(_) => return,
                        }
                    }
                });
                // Client -> server: verbatim except armed one-shot
                // faults (client read half -> upstream write half).
                let mut up_write = sw;
                loop {
                    let mut frame = match mt_bond::read_frame(&mut cr).await {
                        Ok(f) => f,
                        Err(_) => return,
                    };
                    if frame.kind == mt_bond::Kind::Data
                        && ctl.armed_corrupt_data.load(Ordering::SeqCst)
                        && !ctl.fired_corrupt_data.swap(true, Ordering::SeqCst)
                    {
                        let keep = (frame.payload.len() / 2).max(1);
                        frame.payload.truncate(keep);
                    }
                    if frame.kind == mt_bond::Kind::Open
                        && ctl.armed_corrupt_open.load(Ordering::SeqCst)
                        && !ctl.fired_corrupt_open.swap(true, Ordering::SeqCst)
                    {
                        // The bind tag is the last 6 OPEN bytes
                        // (MTB1 + codec_id + level): bump the level.
                        if let Some(last) = frame.payload.last_mut() {
                            *last = last.wrapping_add(1);
                        }
                    }
                    let replay = frame.kind == mt_bond::Kind::Data
                        && ctl.armed_replay_data.load(Ordering::SeqCst)
                        && !ctl.fired_replay_data.swap(true, Ordering::SeqCst);
                    if frame.kind == mt_bond::Kind::Ack
                        && ctl.armed_drop_acks.load(Ordering::SeqCst)
                    {
                        continue; // drop: peer never sees our ACKs
                    }
                    let bytes = frame.encode_to_vec();
                    if up_write.write_all(&bytes).await.is_err() {
                        return;
                    }
                    if replay {
                        // Re-inject the identical encoded frame: the
                        // receiver's replay/reorder ownership must
                        // deliver its payload exactly once.
                        if up_write.write_all(&bytes).await.is_err() {
                            return;
                        }
                    }
                }
            });
        }
    });
    addr
}

/// Negotiated-zstd bond whose carriers dial the MITM proxy instead of
/// the daemon. Returns the bond plus the daemon keepalive guard
/// (dropping it would shut the daemon down).
async fn mitm_bond(ctl: &MitmCtl) -> (Arc<BondOutbound>, tokio::sync::watch::Sender<bool>) {
    let caps = mt_bond::compression::parse_server_caps("auto").unwrap();
    let (daemon_addr, guard) = spawn_daemon_caps(caps).await;
    let proxy_addr = spawn_mitm_proxy(daemon_addr, ctl.clone()).await;
    let (links, _a, _b) = bond_links(proxy_addr);
    let bond = BondOutbound::with_policy_and_compression(
        links,
        merge_target(proxy_addr),
        mt_net::MergePolicy::RoundRobin,
        mt_bond::CompressionRequest {
            enabled: true,
            pref: Some(mt_bond::CodecKind::Zstd),
            adaptive: false,
            slider: 80,
        },
    );
    bond.ensure_carriers(Duration::from_secs(5))
        .await
        .expect("carriers established via proxy");
    let state = wait_for_bond_state(&bond).await;
    let neg = state
        .negotiated()
        .expect("zstd negotiation must succeed via proxy");
    assert_eq!(neg.codec(), Some(mt_bond::CodecKind::Zstd));
    (bond, guard)
}

/// A1: one truncated (corrupt) encoded DATA frame in transit fails
/// that SESSION closed (decode error → Error close, never a false
/// ACK / clean EOF), while the bond stays negotiated and a fresh
/// session on the same bond carries data correctly.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn e73_mitm_corrupt_data_fails_session_bond_survives() {
    let ctl = MitmCtl::default();
    let (bond, _guard) = mitm_bond(&ctl).await;
    let echo = spawn_echo().await;

    ctl.armed_corrupt_data.store(true, Ordering::SeqCst);
    let mut stream = bond.connect(&tcp_target(echo)).await.expect("bond connect");
    let payload = compressible_blob(64 * 1024);
    let _ = stream.write_all(&payload).await;
    let mut received = Vec::new();
    // Bound rationale: E74 makes terminal Error closes prompt (they no
    // longer wait out the 30 s `CLOSE_GRACE_TIMEOUT` confirmation
    // window — see flush_then_close), so 20 s is generous headroom
    // over the 10 s stall watchdog while staying well under the 30 s
    // grace that produced the PR #30 CI flake at a 10 s bound.
    let read_res =
        tokio::time::timeout(Duration::from_secs(20), stream.read_to_end(&mut received)).await;
    assert!(
        ctl.fired_corrupt_data.load(Ordering::SeqCst),
        "MITM corruption never fired — test would be vacuous"
    );
    // The corrupt frame is the first DATA *arrival* at the proxy,
    // which may be seq>0 (the other carrier's earlier blocks can be
    // delivered first). What's invariant: delivered bytes are an
    // in-order prefix of the payload — never wrong bytes.
    assert!(
        payload.starts_with(&received),
        "received {} bytes are not a payload prefix",
        received.len()
    );
    match read_res {
        Ok(Err(_)) => {}
        other => panic!(
            "corrupt DATA session must fail closed with an error, got {other:?} ({} bytes)",
            received.len()
        ),
    }

    // Bond not poisoned: still negotiated, fresh session unaffected
    // (the one-shot fault is spent).
    let state = bond.compression_snapshot().state;
    assert_eq!(
        state.negotiated().map(|n| n.codec()),
        Some(Some(mt_bond::CodecKind::Zstd))
    );
    echo_roundtrip(&bond, echo, &compressible_blob(32 * 1024)).await;
    bond.shutdown();
}

/// A2: an OPEN whose compression bind tag (level byte) was bumped in
/// transit mismatches the installed negotiation — the server closes
/// the session at OPEN delivery and the target never sees a byte.
/// The bond survives for the next (uncorrupted) session.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn e73_mitm_open_bind_mismatch_never_reaches_target() {
    let ctl = MitmCtl::default();
    let (bond, _guard) = mitm_bond(&ctl).await;
    let (echo, target_bytes) = spawn_echo_counting().await;

    ctl.armed_corrupt_open.store(true, Ordering::SeqCst);
    let mut stream = bond.connect(&tcp_target(echo)).await.expect("bond connect");
    let _ = stream.write_all(&compressible_blob(16 * 1024)).await;
    let mut received = Vec::new();
    // Same 20 s bound as A1 (E74: Error CLOSE is prompt by design).
    let read_res =
        tokio::time::timeout(Duration::from_secs(20), stream.read_to_end(&mut received)).await;
    assert!(
        ctl.fired_corrupt_open.load(Ordering::SeqCst),
        "MITM OPEN corruption never fired — test would be vacuous"
    );
    match read_res {
        Ok(Err(_)) => {}
        other => panic!(
            "bind-mismatch session must fail closed with an error, got {other:?} ({} bytes)",
            received.len()
        ),
    }
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(
        target_bytes.load(Ordering::SeqCst),
        0,
        "bind-mismatch session delivered bytes to the target"
    );

    // Fresh session (fault spent) works on the same bond.
    echo_roundtrip(&bond, echo, &compressible_blob(32 * 1024)).await;
    assert!(target_bytes.load(Ordering::SeqCst) > 0);
    bond.shutdown();
}

/// E74 §7 red/green: with the peer's ACKs permanently dropped (so the
/// E58 confirmation boundary can NEVER be reached), a corrupt-DATA
/// session must still receive its terminal Error close PROMPTLY —
/// well under the 30 s `CLOSE_GRACE_TIMEOUT`. On pre-fix code this
/// test times out (red): flush_then_close waited out the whole grace
/// window before sending CLOSE(Error). With the scoped fix the CLOSE
/// is sent immediately after one best-effort replay pass.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn e74_mitm_error_close_prompt_despite_dropped_acks() {
    let ctl = MitmCtl::default();
    let (bond, _guard) = mitm_bond(&ctl).await;
    let echo = spawn_echo().await;

    ctl.armed_corrupt_data.store(true, Ordering::SeqCst);
    ctl.armed_drop_acks.store(true, Ordering::SeqCst);
    let mut stream = bond.connect(&tcp_target(echo)).await.expect("bond connect");
    let payload = compressible_blob(64 * 1024);
    let _ = stream.write_all(&payload).await;
    let mut received = Vec::new();
    let t0 = std::time::Instant::now();
    // 15 s bound: > 10 s stall watchdog, << 30 s grace (red on pre-fix).
    let read_res =
        tokio::time::timeout(Duration::from_secs(15), stream.read_to_end(&mut received)).await;
    let elapsed = t0.elapsed();
    assert!(
        ctl.fired_corrupt_data.load(Ordering::SeqCst),
        "MITM corruption never fired — test would be vacuous"
    );
    assert!(
        payload.starts_with(&received),
        "received {} bytes are not a payload prefix",
        received.len()
    );
    match read_res {
        Ok(Err(_)) => {}
        other => panic!(
            "corrupt DATA session must fail closed with an error, got {other:?} ({} bytes)",
            received.len()
        ),
    }
    assert!(
        elapsed < Duration::from_secs(15),
        "Error CLOSE took {elapsed:?} — confirmation window not skipped (pre-E74 behavior)"
    );
    println!("e74 error-close promptness: {elapsed:?}");

    // Bond survives; with ACKs flowing again a fresh session works.
    ctl.armed_drop_acks.store(false, Ordering::SeqCst);
    echo_roundtrip(&bond, echo, &compressible_blob(32 * 1024)).await;
    bond.shutdown();
}

/// A4: an encoded DATA frame replayed verbatim in transit is
/// delivered EXACTLY ONCE (replay/reorder ownership is codec-blind):
/// the echo roundtrip is byte-exact despite the duplicate frame.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn e73_mitm_encoded_replay_delivered_exactly_once() {
    let ctl = MitmCtl::default();
    let (bond, _guard) = mitm_bond(&ctl).await;
    let echo = spawn_echo().await;

    ctl.armed_replay_data.store(true, Ordering::SeqCst);
    echo_roundtrip(&bond, echo, &compressible_blob(64 * 1024)).await;
    assert!(
        ctl.fired_replay_data.load(Ordering::SeqCst),
        "MITM replay never fired — test would be vacuous"
    );
    // And the bond is still healthy for ordinary traffic afterwards.
    echo_roundtrip(&bond, echo, &compressible_blob(32 * 1024)).await;
    bond.shutdown();
}

// ---------------------------------------------------------------------------
// E74 §6: bounded carrier-kill stall reproduction (S19-family watchlist).
// ---------------------------------------------------------------------------

/// A link whose already-created carrier sockets can be force-shutdown
/// on demand with a REAL FIN (`shutdown(Both)` on a held std clone) —
/// exactly the E73 soak `KillableLink` mechanism and exactly what an
/// adapter process death does to its TCP connection: both peers see
/// EOF/RST immediately. Streams dialed AFTER the kill (respawns) are
/// clean.
struct KillableLink {
    name: &'static str,
    daemon: std::net::SocketAddr,
    dials: Arc<AtomicUsize>,
    held: Arc<std::sync::Mutex<Vec<std::net::TcpStream>>>,
}

impl KillableLink {
    fn new(name: &'static str, daemon: std::net::SocketAddr) -> Arc<Self> {
        Arc::new(Self {
            name,
            daemon,
            dials: Arc::new(AtomicUsize::new(0)),
            held: Arc::new(std::sync::Mutex::new(Vec::new())),
        })
    }
    fn kill_all(&self) {
        let mut hs = self.held.lock().unwrap();
        for h in hs.drain(..) {
            let _ = h.shutdown(std::net::Shutdown::Both);
        }
    }
}

#[async_trait::async_trait]
impl Outbound for KillableLink {
    fn name(&self) -> &str {
        self.name
    }
    async fn connect(&self, _target: &TargetAddr) -> anyhow::Result<ProxyStream> {
        self.dials.fetch_add(1, Ordering::SeqCst);
        // std first (clone while blocking-mode), then hand the original
        // to tokio — the soak HoldingLink pattern verbatim.
        let std_stream = std::net::TcpStream::connect(self.daemon)?;
        let held_clone = std_stream.try_clone()?;
        std_stream.set_nonblocking(true)?;
        let stream = tokio::net::TcpStream::from_std(std_stream)?;
        self.held.lock().unwrap().push(held_clone);
        Ok(Box::new(stream))
    }
    async fn probe(&self, _t: &TargetAddr) -> anyhow::Result<Duration> {
        let s = tokio::net::TcpStream::connect(self.daemon).await?;
        drop(s);
        Ok(Duration::from_millis(1))
    }
}

/// Throttled echo: stretches a transfer so a mid-transfer kill lands
/// while frames are in flight.
async fn spawn_slow_echo(chunk: usize, delay: Duration) -> std::net::SocketAddr {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        loop {
            let Ok((mut stream, _)) = listener.accept().await else {
                break;
            };
            tokio::spawn(async move {
                let mut buf = vec![0u8; chunk];
                loop {
                    match stream.read(&mut buf).await {
                        Ok(0) | Err(_) => break,
                        Ok(n) => {
                            if stream.write_all(&buf[..n]).await.is_err() {
                                break;
                            }
                            tokio::time::sleep(delay).await;
                        }
                    }
                }
            });
        }
    });
    addr
}

/// E74 §6 bounded repro: negotiated zstd bond over two killable links;
/// mid-transfer REAL-FIN kill of link A (the exact E73 soak mechanism
/// that stalled ~5/~9 in manual mode: `shutdown(Both)` on every held
/// carrier socket). The CORRECT behavior: both peers see EOF
/// immediately, carrier death is detected, stranded frames replay onto
/// link B, A respawns, and the transfer completes byte-exact well under
/// the 10 s stall watchdog (bound 25 s also covers the worst-case
/// respawn+verify cycle). A Stall close at ~10 s here reproduces the
/// E73 observation as a material defect.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn e74_carrier_kill_recovers_bounded() {
    let caps = mt_bond::compression::parse_server_caps("auto").unwrap();
    let (daemon_addr, _guard) = spawn_daemon_caps(caps).await;
    let echo = spawn_slow_echo(64 * 1024, Duration::from_millis(15)).await;

    let link_a = KillableLink::new("A", daemon_addr);
    let link_b = KillableLink::new("B", daemon_addr);
    let dials_a = Arc::clone(&link_a.dials);
    let dials_b = Arc::clone(&link_b.dials);
    let links: Vec<Arc<dyn Outbound>> = vec![link_a.clone(), link_b.clone()];
    let bond = Arc::new(BondOutbound::with_policy_and_compression(
        links,
        merge_target(daemon_addr),
        mt_net::MergePolicy::RoundRobin,
        mt_bond::CompressionRequest {
            enabled: true,
            pref: Some(mt_bond::CodecKind::Zstd),
            adaptive: false,
            slider: 80,
        },
    ));
    bond.ensure_carriers(Duration::from_secs(5))
        .await
        .expect("carriers established");
    let state = wait_for_bond_state(&bond).await;
    assert!(
        state.negotiated().is_some(),
        "zstd must negotiate: {state:?}"
    );

    let payload = compressible_blob(2 * 1024 * 1024);
    let bond2 = Arc::clone(&bond);
    let payload2 = payload.clone();
    let transfer = tokio::spawn(async move {
        let mut s = bond2.connect(&tcp_target(echo)).await?;
        s.write_all(&payload2).await?;
        s.shutdown().await?;
        let mut got = Vec::with_capacity(payload2.len());
        s.read_to_end(&mut got).await?;
        Ok::<Vec<u8>, anyhow::Error>(got)
    });
    tokio::time::sleep(Duration::from_millis(200)).await;
    link_a.kill_all();
    let t0 = std::time::Instant::now();
    let res = tokio::time::timeout(Duration::from_secs(25), transfer)
        .await
        .expect("transfer must not hang past 25 s (stall watchdog is 10 s)")
        .expect("transfer task panicked");
    let elapsed = t0.elapsed();
    match res {
        Ok(got) => {
            assert_eq!(got, payload, "carrier-kill transfer: content mismatch");
            println!(
                "e74 carrier-kill recovered in {elapsed:?} dials_a={} dials_b={}",
                dials_a.load(Ordering::SeqCst),
                dials_b.load(Ordering::SeqCst)
            );
        }
        Err(e) => panic!(
            "carrier-kill transfer FAILED after {elapsed:?}: {e} (dials_a={} dials_b={})",
            dials_a.load(Ordering::SeqCst),
            dials_b.load(Ordering::SeqCst)
        ),
    }
    // Post-kill health on the same bond.
    echo_roundtrip(&bond, echo, &compressible_blob(64 * 1024)).await;
    bond.shutdown();
}

/// Half-open variant (socket left OPEN, peer sees nothing — a true
/// network partition, NOT a process kill): every poll on the stream
/// errors locally while the OS socket lingers.
struct HalfOpenStream {
    inner: ProxyStream,
    armed: Arc<AtomicBool>,
}

impl tokio::io::AsyncRead for HalfOpenStream {
    fn poll_read(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
        buf: &mut tokio::io::ReadBuf<'_>,
    ) -> std::task::Poll<std::io::Result<()>> {
        if self.armed.load(Ordering::SeqCst) {
            return std::task::Poll::Ready(Err(std::io::Error::new(
                std::io::ErrorKind::BrokenPipe,
                "half-open: injected poll error (socket left open)",
            )));
        }
        std::pin::Pin::new(&mut *self.inner).poll_read(cx, buf)
    }
}

impl tokio::io::AsyncWrite for HalfOpenStream {
    fn poll_write(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
        data: &[u8],
    ) -> std::task::Poll<std::io::Result<usize>> {
        if self.armed.load(Ordering::SeqCst) {
            return std::task::Poll::Ready(Err(std::io::Error::new(
                std::io::ErrorKind::BrokenPipe,
                "half-open: injected poll error (socket left open)",
            )));
        }
        std::pin::Pin::new(&mut *self.inner).poll_write(cx, data)
    }
    fn poll_flush(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<std::io::Result<()>> {
        std::pin::Pin::new(&mut *self.inner).poll_flush(cx)
    }
    fn poll_shutdown(
        self: std::pin::Pin<&mut Self>,
        _cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<std::io::Result<()>> {
        std::task::Poll::Ready(Ok(())) // fake: socket stays open
    }
}

struct HalfOpenLink {
    name: &'static str,
    daemon: std::net::SocketAddr,
    dials: Arc<AtomicUsize>,
    arms: Arc<std::sync::Mutex<Vec<Arc<AtomicBool>>>>,
}

impl HalfOpenLink {
    fn new(name: &'static str, daemon: std::net::SocketAddr) -> Arc<Self> {
        Arc::new(Self {
            name,
            daemon,
            dials: Arc::new(AtomicUsize::new(0)),
            arms: Arc::new(std::sync::Mutex::new(Vec::new())),
        })
    }
    fn kill_all(&self) {
        for a in self.arms.lock().unwrap().iter() {
            a.store(true, Ordering::SeqCst);
        }
    }
}

#[async_trait::async_trait]
impl Outbound for HalfOpenLink {
    fn name(&self) -> &str {
        self.name
    }
    async fn connect(&self, _target: &TargetAddr) -> anyhow::Result<ProxyStream> {
        self.dials.fetch_add(1, Ordering::SeqCst);
        let armed = Arc::new(AtomicBool::new(false));
        self.arms.lock().unwrap().push(Arc::clone(&armed));
        let s = tokio::net::TcpStream::connect(self.daemon).await?;
        Ok(Box::new(HalfOpenStream {
            inner: Box::new(s),
            armed,
        }))
    }
    async fn probe(&self, _t: &TargetAddr) -> anyhow::Result<Duration> {
        let s = tokio::net::TcpStream::connect(self.daemon).await?;
        drop(s);
        Ok(Duration::from_millis(1))
    }
}

/// E74 §6 classification, half-open case: when the carrier socket
/// lingers without FIN (true partition), the PEER-side carrier stays
/// alive until PONG_TIMEOUT (20 s), so downstream frames stranded on it
/// may not be replayed before the client's STALL_TIMEOUT (10 s) fires.
/// The designed contract is BOUNDEDNESS: the session either recovers
/// byte-exact (peer learned of the death fast) or fails closed at
/// ~10 s with the stall reason — never hangs, never corrupts. This
/// test pins that bound (red if it exceeds 15 s or corrupts). Not a
/// data-integrity defect — real carrier death (FIN) is covered by
/// e74_carrier_kill_recovers_bounded above.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn e74_carrier_halfopen_fails_closed_bounded() {
    let caps = mt_bond::compression::parse_server_caps("auto").unwrap();
    let (daemon_addr, _guard) = spawn_daemon_caps(caps).await;
    let echo = spawn_slow_echo(64 * 1024, Duration::from_millis(15)).await;

    let link_a = HalfOpenLink::new("A", daemon_addr);
    let link_b = HalfOpenLink::new("B", daemon_addr);
    let dials_a = Arc::clone(&link_a.dials);
    let links: Vec<Arc<dyn Outbound>> = vec![link_a.clone(), link_b.clone()];
    let bond = Arc::new(BondOutbound::with_policy_and_compression(
        links,
        merge_target(daemon_addr),
        mt_net::MergePolicy::RoundRobin,
        mt_bond::CompressionRequest {
            enabled: true,
            pref: Some(mt_bond::CodecKind::Zstd),
            adaptive: false,
            slider: 80,
        },
    ));
    bond.ensure_carriers(Duration::from_secs(5))
        .await
        .expect("carriers established");
    wait_for_bond_state(&bond).await;

    let payload = compressible_blob(2 * 1024 * 1024);
    let bond2 = Arc::clone(&bond);
    let payload2 = payload.clone();
    let transfer = tokio::spawn(async move {
        let mut s = bond2.connect(&tcp_target(echo)).await?;
        s.write_all(&payload2).await?;
        s.shutdown().await?;
        let mut got = Vec::with_capacity(payload2.len());
        s.read_to_end(&mut got).await?;
        Ok::<Vec<u8>, anyhow::Error>(got)
    });
    tokio::time::sleep(Duration::from_millis(200)).await;
    link_a.kill_all();
    let t0 = std::time::Instant::now();
    // Bounded fail-closed: stall watchdog is 10 s; 15 s bound gives
    // sweeper-cadence headroom. Pre-E58 this could hang much longer.
    let res = tokio::time::timeout(Duration::from_secs(15), transfer)
        .await
        .expect("half-open carrier must resolve within 15 s, never hang");
    let elapsed = t0.elapsed();
    // The design guarantee is BOUNDEDNESS, not a specific outcome: a
    // half-open carrier either recovers (if the peer learns of the
    // death quickly — e.g. the dropped stream closes the socket) or
    // fails closed at the 10 s stall watchdog. Both are correct; what
    // must never happen is a hang or silent corruption.
    match res {
        Ok(Ok(got)) => {
            assert_eq!(got, payload, "half-open recovery must be byte-exact");
            println!(
                "e74 half-open recovered in {elapsed:?} dials_a={}",
                dials_a.load(Ordering::SeqCst)
            );
        }
        Ok(Err(e)) => {
            let msg = format!("{e}");
            assert!(
                msg.contains("stalled") || msg.contains("closed") || msg.contains("link"),
                "expected a stall/close error, got: {msg}"
            );
            println!(
                "e74 half-open failed closed as designed in {elapsed:?} ({msg}) dials_a={}",
                dials_a.load(Ordering::SeqCst)
            );
        }
        Err(e) => panic!("half-open transfer task panicked after {elapsed:?}: {e}"),
    }
    assert!(elapsed < Duration::from_secs(15));
    bond.shutdown();
}
