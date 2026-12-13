//! The merge daemon (`mt-merge-server`, D17): the server-side half of
//! stream bonding.
//!
//! Listens on a loopback port on the tunnel server. Carriers arrive as
//! plain TCP connections forwarded by the local Xray: each per-adapter
//! engine's VLESS connection targets `127.0.0.1:<port>`, Xray's freedom
//! outbound dials it, and the daemon sees the inner stream. HELLO frames
//! group carriers into bonds; OPEN frames announce sessions; the daemon
//! dials real targets and pumps bytes both ways, splitting reverse
//! traffic back across all carriers of the bond.
//!
//! Security model: loopback-only by default. Authentication happened at
//! the REALITY+UUID edge; anything that can speak to this port is already
//! inside the server. (Documented in D17 §6.)

use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{mpsc, watch};

use mt_net::{Host, ProxyStream, TargetAddr};

use crate::endpoint::{Endpoint, Inbound, Session};
use crate::frame::{self, CloseReason, Kind};

/// A bond with no live carriers for this long is garbage-collected.
pub const BOND_IDLE_GC: Duration = Duration::from_secs(60);
/// How long the daemon waits for a carrier's HELLO.
const HELLO_TIMEOUT: Duration = Duration::from_secs(10);
/// GC sweep cadence.
const GC_INTERVAL: Duration = Duration::from_secs(15);
/// S23: SO_SNDBUF/SO_RCVBUF for the daemon's WAN-facing streams. 1 MiB
/// covers the bandwidth-delay product of a ~150 Mbps carrier at ~50 ms
/// RTT (18.75 MB/s × 50 ms ≈ 0.94 MiB) without double-buffering orders
/// of magnitude beyond it; the OS default (often 128–256 KiB without
/// autotuning) caps a single carrier's throughput on high-BDP paths.
/// Loopback legs (the client side's engine hops) keep OS defaults —
/// buffers there only cost memory.
const TUNED_SOCKET_BUFS: usize = 1024 * 1024;

/// S23: apply the WAN-stream socket tuning: TCP_NODELAY (S21) plus
/// 1 MiB send/receive buffers. Best-effort — every option is advisory
/// (an OS may clamp or ignore it) and a failure never kills the stream.
fn tune_wan_stream(stream: &TcpStream) {
    let _ = stream.set_nodelay(true);
    let sock = socket2::SockRef::from(stream);
    // SAFETY-free: socket2 wraps the raw fd; setsockopt is fallible and
    // its errors are advisory here (documented in TUNED_SOCKET_BUFS).
    let _ = sock.set_send_buffer_size(TUNED_SOCKET_BUFS);
    let _ = sock.set_recv_buffer_size(TUNED_SOCKET_BUFS);
}

/// E58: arm an abortive teardown for a target whose forward stream was
/// truncated (client CLOSE(Error)/write failure). SO_LINGER=0 makes the
/// eventual socket close send RST instead of FIN, so the target cannot
/// mistake a partial request for a cleanly completed one. Best-effort:
/// the read half is dropped (or aborted) by the caller right after this.
fn abort_target(target_write: &tokio::net::tcp::OwnedWriteHalf) {
    let sock = socket2::SockRef::from(target_write.as_ref());
    // E68 R4: a failed setsockopt must be observable (the teardown then
    // degrades to a plain FIN that can mistake a truncated request for a
    // complete one). The terminal error semantics are unchanged - the
    // caller still returns/aborts with Error either way; RST is never
    // guaranteed solely by this call succeeding.
    if let Err(e) = sock.set_linger(Some(std::time::Duration::ZERO)) {
        tracing::warn!(
            target: "mt-bond",
            error = %e,
            "failed to arm SO_LINGER=0 for abortive target teardown"
        );
    }
}

/// Poison-tolerant lock (repo rule).
fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

struct BondEntry {
    endpoint: Arc<Endpoint>,
    /// Last time a carrier attached (GC reference point).
    last_live: Instant,
}

type BondTable = Arc<Mutex<HashMap<u32, BondEntry>>>;

/// Run the merge daemon until `shutdown` fires. Fails if the listener
/// cannot bind. Compression permission OFF (the historical default).
pub async fn serve(listen: SocketAddr, shutdown: watch::Receiver<bool>) -> anyhow::Result<()> {
    serve_with_caps(listen, shutdown, crate::compression::ServerCaps::default()).await
}

/// E72: run the daemon with the operator's compression permission
/// (`--compression`): both operator opt-ins (client request + this
/// permission) are required before any block is compressed (Q7).
pub async fn serve_with_caps(
    listen: SocketAddr,
    mut shutdown: watch::Receiver<bool>,
    caps: crate::compression::ServerCaps,
) -> anyhow::Result<()> {
    let listener = TcpListener::bind(listen).await?;
    eprintln!("[mt-merge-server] listening on {listen}");
    let bonds: BondTable = Arc::new(Mutex::new(HashMap::new()));
    let gc = tokio::spawn(gc_loop(Arc::clone(&bonds)));
    // E73 Track B: opt-in periodic aggregate compression stats on
    // this daemon's own log (operator/SSH-retrievable; no listener).
    let stats_task = compression_stats_interval()
        .map(|iv| tokio::spawn(compression_stats_loop(Arc::clone(&bonds), iv)));
    let result = accept_loop(&listener, &bonds, &mut shutdown, caps).await;
    gc.abort();
    if let Some(task) = stats_task {
        task.abort();
        let snaps: Vec<crate::compression::CompressionSnapshot> = lock(&bonds)
            .values()
            .map(|e| e.endpoint.compression_snapshot())
            .collect();
        eprintln!(
            "[mt-merge-server] compression stats (final) {}",
            format_compression_stats_line(&snaps)
        );
    }
    // Tear every bond down.
    let entries: Vec<Arc<Endpoint>> = lock(&bonds)
        .values()
        .map(|e| Arc::clone(&e.endpoint))
        .collect();
    for ep in entries {
        let _ = ep.shutdown_handle().send(true);
    }
    result
}

/// E73 Track B: daemon-side compression telemetry — the minimum
/// safe surface. Endpoint counters already exist server-side; this
/// periodically prints ONE aggregate line to the daemon's own
/// stderr/service log (operator-retrievable over SSH). There is no
/// listener and no protocol change; the line carries no session
/// identifiers and no payload data. Opt-in via
/// `MT_COMPRESSION_STATS_SECS=<seconds>` (> 0); unset/0/invalid =
/// silent. Counters are endpoint-lifetime monotonic (they reset
/// only when a bond endpoint is recreated — daemon restart or idle
/// GC — which the line's `bonds=` count makes observable restarting
/// near zero is the documented reset semantics). `send`/`recv` are
/// endpoint-local directions: send = daemon-to-client encoded
/// blocks, recv = client blocks decoded here. Logical bytes
/// (`*_original`) exclude framed carrier/replay overhead by
/// construction — replay re-sends stored encoded blocks and is not
/// re-encoded or re-counted (E72 admission accounting).
fn compression_stats_interval() -> Option<Duration> {
    let secs: u64 = std::env::var("MT_COMPRESSION_STATS_SECS")
        .ok()?
        .trim()
        .parse()
        .ok()?;
    (secs > 0).then(|| Duration::from_secs(secs))
}

/// E74 (diagnostic log cleanup): the per-chunk `UP:`/`DOWN:` pump lines
/// are throughput-proportional debug tracing, not operational events —
/// at line rate they flood the daemon stderr (observed: thousands of
/// lines per minute on a live bond). They are gated behind
/// `MT_BOND_PUMP_DEBUG=1` (default OFF). Failure- and session-shaped
/// lines (write failures, EOFs, termination, channel close) stay
/// unconditional so genuine operational errors are never suppressed,
/// and the `MT_COMPRESSION_STATS_SECS` aggregate stats lines are
/// untouched.
fn pump_debug_flag(var: Option<&str>) -> bool {
    matches!(var.map(str::trim), Some("1") | Some("true") | Some("yes"))
}

fn pump_debug() -> bool {
    static FLAG: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *FLAG.get_or_init(|| pump_debug_flag(std::env::var("MT_BOND_PUMP_DEBUG").ok().as_deref()))
}

fn format_compression_stats_line(snaps: &[crate::compression::CompressionSnapshot]) -> String {
    use crate::compression::{BondCompression, DirectionStatsSnapshot};
    let sum = |f: fn(&DirectionStatsSnapshot) -> u64, recv: bool| -> u64 {
        snaps
            .iter()
            .map(|s| f(if recv { &s.recv } else { &s.send }))
            .sum()
    };
    let negotiated = snaps
        .iter()
        .filter(|s| matches!(s.state, BondCompression::Negotiated(_)))
        .count();
    format!(
        "bonds={} negotiated_bonds={} \
         send_blocks={} send_compressed={} send_stored={} \
         send_original={} send_encoded={} send_metadata={} \
         send_bypass_small={} send_bypass_incompressible={} send_bypass_cpu={} send_comp_us={} \
         recv_blocks={} recv_compressed={} recv_stored={} \
         recv_original={} recv_encoded={} recv_metadata={} \
         recv_bypass_small={} recv_bypass_incompressible={} recv_bypass_cpu={} recv_decomp_us={}",
        snaps.len(),
        negotiated,
        sum(|d| d.blocks, false),
        sum(|d| d.compressed_blocks, false),
        sum(|d| d.stored_blocks, false),
        sum(|d| d.original_bytes, false),
        sum(|d| d.encoded_bytes, false),
        sum(|d| d.metadata_bytes, false),
        sum(|d| d.bypass_too_small, false),
        sum(|d| d.bypass_incompressible, false),
        sum(|d| d.bypass_cpu, false),
        sum(|d| d.comp_us, false),
        sum(|d| d.blocks, true),
        sum(|d| d.compressed_blocks, true),
        sum(|d| d.stored_blocks, true),
        sum(|d| d.original_bytes, true),
        sum(|d| d.encoded_bytes, true),
        sum(|d| d.metadata_bytes, true),
        sum(|d| d.bypass_too_small, true),
        sum(|d| d.bypass_incompressible, true),
        sum(|d| d.bypass_cpu, true),
        sum(|d| d.decomp_us, true),
    )
}

async fn compression_stats_loop(bonds: BondTable, interval: Duration) {
    let mut tick = tokio::time::interval(interval);
    tick.tick().await; // skip the immediate first tick (empty startup state)
    loop {
        tick.tick().await;
        let snaps: Vec<crate::compression::CompressionSnapshot> = lock(&bonds)
            .values()
            .map(|e| e.endpoint.compression_snapshot())
            .collect();
        eprintln!(
            "[mt-merge-server] compression stats {}",
            format_compression_stats_line(&snaps)
        );
    }
}

async fn accept_loop(
    listener: &TcpListener,
    bonds: &BondTable,
    shutdown: &mut watch::Receiver<bool>,
    caps: crate::compression::ServerCaps,
) -> anyhow::Result<()> {
    loop {
        let (conn, _peer) = tokio::select! {
            biased;
            changed = shutdown.changed() => {
                if changed.is_err() || *shutdown.borrow() {
                    return Ok(());
                }
                continue;
            }
            accepted = listener.accept() => accepted?,
        };
        let bonds = Arc::clone(bonds);
        tokio::spawn(async move {
            // S21 P1 perf + S23: the carrier leg is bulk+latency mixed;
            // Nagle on the public-internet carrier turns each 16 KiB
            // frame's tail segment into a delayed-ACK stall (~40 ms per
            // frame on Linux peers), and the WAN buffers (see
            // TUNED_SOCKET_BUFS) keep a full-BDP window in flight.
            tune_wan_stream(&conn);
            if let Err(e) = handle_conn(bonds, conn, caps).await {
                tracing::debug!("bond carrier connection ended: {e}");
            }
        });
    }
}

/// One accepted connection: expect HELLO, join/create the bond, attach.
async fn handle_conn(
    bonds: BondTable,
    mut conn: TcpStream,
    caps: crate::compression::ServerCaps,
) -> anyhow::Result<()> {
    let hello = tokio::time::timeout(HELLO_TIMEOUT, frame::read_frame(&mut conn))
        .await
        .map_err(|_| anyhow::anyhow!("carrier HELLO timed out"))??;
    if hello.kind != Kind::Hello {
        anyhow::bail!("first carrier frame was {:?}, expected HELLO", hello.kind);
    }
    let name = String::from_utf8_lossy(&hello.payload).to_string();
    let bond_id = hello.bond_id;
    // Join or create the bond.
    let (endpoint, created) = {
        let mut table = lock(&bonds);
        match table.get_mut(&bond_id) {
            Some(entry) => {
                entry.last_live = Instant::now();
                (Arc::clone(&entry.endpoint), false)
            }
            None => {
                let endpoint = Endpoint::server_with_caps(bond_id, caps);
                let (tx, rx) = mpsc::unbounded_channel();
                endpoint.set_session_notifier(tx);
                tokio::spawn(Arc::clone(&endpoint).sweeper_task());
                tokio::spawn(bond_pumps(Arc::clone(&endpoint), rx));
                table.insert(
                    bond_id,
                    BondEntry {
                        endpoint: Arc::clone(&endpoint),
                        last_live: Instant::now(),
                    },
                );
                (endpoint, true)
            }
        }
    };
    let stream: ProxyStream = Box::new(conn);
    endpoint.attach_carrier(stream, name, None).await?;
    if created {
        tracing::info!(bond = bond_id, "new bond established");
    }
    Ok(())
}

/// Per-bond session pump supervisor: consumes new-session notifications
/// and spawns one pump per session.
async fn bond_pumps(endpoint: Arc<Endpoint>, mut new_sessions: mpsc::UnboundedReceiver<u32>) {
    while let Some(id) = new_sessions.recv().await {
        let Some((session, rx)) = endpoint.take_inbound(id) else {
            continue;
        };
        let ep = Arc::clone(&endpoint);
        tokio::spawn(async move {
            if let Err(e) = session_pump(ep, session, rx).await {
                tracing::debug!(session = id, error = %e, "bond session pump ended");
            }
        });
    }
}

/// One session: wait for OPEN → dial → pump bytes both directions.
async fn session_pump(
    endpoint: Arc<Endpoint>,
    session: Arc<Session>,
    mut rx: mpsc::UnboundedReceiver<Inbound>,
) -> anyhow::Result<()> {
    let id = session.id;
    // 1. The OPEN (always the first in-order delivery).
    let first = rx.recv().await;
    #[cfg(test)]
    let _ = crate::daemon::ordering_probe::FIRST.try_with(|observer| {
        if let Some(observer) = observer.take() {
            let _ = observer.send(match &first {
                Some(Inbound::Opened(_)) => "OPEN",
                Some(Inbound::Data(_)) => "DATA",
                Some(Inbound::Eof(_)) => "EOF",
                None => "CHANNEL_CLOSED",
            });
        }
    });
    let target = match first {
        Some(Inbound::Opened(t)) => t,
        Some(Inbound::Eof(reason)) => {
            // Client gave up before the OPEN arrived.
            endpoint.close_session(&session, reason, false).await;
            return Ok(());
        }
        Some(Inbound::Data(_)) => {
            // DATA arrived before OPEN - protocol violation. The session cannot
            // proceed because we don't have a target to dial. Close the session
            // and notify the peer so it doesn't wait indefinitely in read_to_end.
            tracing::warn!(session = id, "DATA arrived before OPEN - closing session");
            endpoint
                .close_session(&session, CloseReason::Error, true)
                .await;
            return Ok(());
        }
        None => {
            // Channel closed before OPEN arrived - no sender can publish OPEN.
            // Close the session and notify the peer.
            tracing::warn!(session = id, "Channel closed before OPEN arrived");
            endpoint
                .close_session(&session, CloseReason::Error, true)
                .await;
            return Ok(());
        }
    };
    if session.closed()
        || !endpoint
            .get_session(id)
            .is_some_and(|s| Arc::ptr_eq(&s, &session))
    {
        return Ok(());
    }
    // 2. Dial the real target.
    let dialed = tokio::time::timeout(crate::endpoint::DIAL_TIMEOUT, dial_target(&target)).await;
    let stream = match dialed {
        Ok(Ok(s)) => s,
        Ok(Err(e)) => {
            tracing::info!(session = id, target = %target, error = %e, "bond dial failed");
            endpoint
                .close_session(&session, CloseReason::Refused, true)
                .await;
            return Ok(());
        }
        Err(_) => {
            tracing::info!(session = id, target = %target, "bond dial timed out");
            endpoint
                .close_session(&session, CloseReason::Refused, true)
                .await;
            return Ok(());
        }
    };
    let (mut target_read, target_write) = stream.into_split();
    // `forget()` on the abort path suppresses tokio's Drop-time FIN, so an
    // abortive close can actually send RST (see `abort_target`).
    let mut target_write = Some(target_write);
    // 3. Upstream pump: inbound (client→server) → target writes. A clean
    //    client write-close half-closes the target write side so the
    //    target can finish its response; other reasons abort.
    //    Also watches for half_close_notify from the peer's CLOSE(Eof).
    let up_session = Arc::clone(&session);
    let up_session_notify = Arc::clone(&session);
    let mut up = tokio::spawn(async move {
        let mut terminated_rx = up_session.terminated_rx();
        let mut half_close_received = false;
        loop {
            tokio::select! {
                msg = rx.recv() => {
                    match msg {
                        Some(Inbound::Data(bytes)) => {
                            if pump_debug() {
                                eprintln!("UP: received DATA {} bytes", bytes.len());
                            }
                            up_session.account_read(bytes.len());
                            let tw = target_write.as_mut().expect("target write side");
                            // E68 R1: race the write against level-triggered
                            // session termination (abandoning it via the
                            // existing abort path below, which owns the
                            // abortive target teardown).
                            let write_res = if *terminated_rx.borrow() {
                                Err(std::io::Error::new(
                                    std::io::ErrorKind::Interrupted,
                                    "session terminated",
                                ))
                            } else {
                                tokio::select! {
                                    res = tw.write_all(&bytes) => res,
                                    _ = terminated_rx.changed() => Err(std::io::Error::new(
                                        std::io::ErrorKind::Interrupted,
                                        "session terminated",
                                    )),
                                }
                            };
                            if write_res.is_err() {
                                eprintln!("UP: write_all failed");
                                abort_target(tw);
                                if let Some(tw) = target_write.take() {
                                    tw.forget();
                                }
                                return CloseReason::Error;
                            }
                            if pump_debug() {
                                eprintln!("UP: write_all ok");
                            }
                        }
                        Some(Inbound::Opened(_)) => continue,
                        Some(Inbound::Eof(reason)) => {
                            eprintln!("UP: received Inbound::Eof");
                            // E58: only a clean end may produce a FIN. A
                            // truncated/aborted forward stream must look
                            // aborted to the target (RST), never like a
                            // complete request that ended cleanly.
                            if reason == CloseReason::Eof {
                                let tw = target_write.as_mut().expect("target write side");
                                let _ = tw.shutdown().await;
                            } else if let Some(tw) = target_write.take() {
                                abort_target(&tw);
                                tw.forget();
                            }
                            return reason;
                        }
                        None => {
                            eprintln!("UP: channel closed");
                            let tw = target_write.as_mut().expect("target write side");
                            let _ = tw.shutdown().await;
                            return CloseReason::Eof;
                        }
                    }
                }
                _ = up_session_notify.half_close_notify.notified() => {
                    eprintln!("UP: half_close_notify received");
                    // Peer half-closed: no more forward DATA will arrive.
                    // Drain any remaining DATA from the channel before
                    // shutting down target write side so target can send its response.
                    half_close_received = true;
                }
            }
            // After half-close notification, drain remaining DATA from channel
            // before shutting down target_write.
            if half_close_received {
                while let Ok(msg) = rx.try_recv() {
                    match msg {
                        Inbound::Data(bytes) => {
                            if pump_debug() {
                                eprintln!("UP: draining DATA {} bytes", bytes.len());
                            }
                            up_session.account_read(bytes.len());
                            let tw = target_write.as_mut().expect("target write side");
                            let write_res = if *terminated_rx.borrow() {
                                Err(std::io::Error::new(
                                    std::io::ErrorKind::Interrupted,
                                    "session terminated",
                                ))
                            } else {
                                tokio::select! {
                                    res = tw.write_all(&bytes) => res,
                                    _ = terminated_rx.changed() => Err(std::io::Error::new(
                                        std::io::ErrorKind::Interrupted,
                                        "session terminated",
                                    )),
                                }
                            };
                            if write_res.is_err() {
                                eprintln!("UP: draining write_all failed");
                                abort_target(tw);
                                if let Some(tw) = target_write.take() {
                                    tw.forget();
                                }
                                return CloseReason::Error;
                            }
                            if pump_debug() {
                                eprintln!("UP: draining write_all ok");
                            }
                        }
                        Inbound::Opened(_) => continue,
                        Inbound::Eof(reason) => {
                            eprintln!("UP: draining received Inbound::Eof");
                            if reason == CloseReason::Eof {
                                let tw = target_write.as_mut().expect("target write side");
                                let _ = tw.shutdown().await;
                            } else if let Some(tw) = target_write.take() {
                                abort_target(&tw);
                                tw.forget();
                            }
                            return reason;
                        }
                    }
                }
                eprintln!("UP: shutting down target_write");
                if let Some(tw) = target_write.as_mut() {
                    let _ = tw.shutdown().await;
                }
                return CloseReason::Eof;
            }
        }
    });
    // 4. Downstream pump: target reads → DATA frames across the carriers.
    let down_endpoint = Arc::clone(&endpoint);
    let down_session = Arc::clone(&session);
    let mut down = tokio::spawn(async move {
        let mut buf = vec![0u8; frame::MAX_PAYLOAD];
        let mut terminated_rx = down_session.terminated_rx();
        loop {
            // E68 R1: race target reads against level-triggered session
            // termination so a target that never EOFs cannot pin the pump.
            if *terminated_rx.borrow() {
                eprintln!("DOWN: session terminated");
                break CloseReason::Error;
            }
            tokio::select! {
                res = target_read.read(&mut buf) => match res {
                    Ok(0) => {
                        eprintln!("DOWN: target_read returned EOF (0)");
                        break CloseReason::Eof;
                    }
                    Err(e) => {
                        eprintln!("DOWN: target_read error: {:?}", e);
                        break CloseReason::Error;
                    }
                    Ok(n) => {
                        if pump_debug() {
                            eprintln!("DOWN: read {} bytes from target", n);
                        }
                        if down_endpoint
                            .send_data(&down_session, &buf[..n])
                            .await
                            .is_err()
                        {
                            eprintln!("DOWN: send_data failed");
                            break CloseReason::Error;
                        }
                    }
                },
                _ = terminated_rx.changed() => {
                    eprintln!("DOWN: session terminated during read");
                    break CloseReason::Error;
                }
            }
        }
    });
    // 5. Wait for the direction that ends first:
    //    - client write-close (up returns) → keep draining the target
    //      until EOF, then final-close toward the client;
    //    - target EOF first (down returns) → final-close toward the
    //      client right away (removing the session delivers Eof to the
    //      up pump, which half-closes the target and exits).
    // E68 R1: termination of a pump parked in target I/O is handled
    // inside each pump (its read/write races the level-triggered session
    // termination watch), so this orchestration needs no abort race of
    // its own - and must not abort the up pump out from under its
    // abortive target-teardown handling.
    let up_reason = tokio::select! {
        reason = &mut up => reason.unwrap_or(CloseReason::Error),
        reason = &mut down => {
            endpoint.close_session(&session, reason.unwrap_or(CloseReason::Error), true).await;
            let _ = up.await;
            return Ok(());
        }
    };
    if up_reason != CloseReason::Eof {
        down.abort();
        endpoint.close_session(&session, up_reason, false).await;
        return Ok(());
    }
    let down_reason = down.await.unwrap_or(CloseReason::Error);
    // Both directions done — final close (flushes reverse data first).
    endpoint.close_session(&session, down_reason, true).await;
    Ok(())
}

/// Resolve + dial a target (no dependency on a resolver crate: tokio's
/// `ToSocketAddrs` handles domains via getaddrinfo).
async fn dial_target(target: &TargetAddr) -> anyhow::Result<TcpStream> {
    let stream = match &target.host {
        // S21 P1 perf (Nagle stalls the session pump's 16 KiB writes
        // behind the target's delayed ACK) + S23 buffer sizing.
        Host::Domain(d) => TcpStream::connect((d.as_str(), target.port)).await?,
        Host::Ip(ip) => TcpStream::connect(SocketAddr::new(*ip, target.port)).await?,
    };
    tune_wan_stream(&stream);
    Ok(stream)
}

/// Periodic GC: drop bonds whose carriers are all dead for BOND_IDLE_GC.
async fn gc_loop(bonds: BondTable) {
    let mut tick = tokio::time::interval(GC_INTERVAL);
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        tick.tick().await;
        let mut table = lock(&bonds);
        let dead: Vec<u32> = table
            .iter()
            .filter(|(_, e)| e.endpoint.all_carriers_dead() && e.last_live.elapsed() > BOND_IDLE_GC)
            .map(|(id, _)| *id)
            .collect();
        for id in dead {
            if let Some(entry) = table.remove(&id) {
                tracing::info!(bond = id, "bond idle-collected");
                let _ = entry.endpoint.shutdown_handle().send(true);
            }
        }
    }
}

#[cfg(test)]
pub(crate) mod ordering_probe {
    use super::*;
    use crate::frame::Frame;
    use std::cell::Cell;
    use std::time::Duration;
    use tokio::sync::oneshot;

    pub(crate) struct OpenGate {
        pub claimed: oneshot::Sender<()>,
        pub resume: oneshot::Receiver<()>,
        pub enqueued: oneshot::Sender<bool>,
    }

    tokio::task_local! {
        pub(crate) static OPEN_GATE: Cell<Option<OpenGate>>;
        pub(crate) static DATA_ENQUEUE: Cell<Option<oneshot::Sender<bool>>>;
        pub(crate) static FIRST: Cell<Option<oneshot::Sender<&'static str>>>;
        /// Reports whether the reorder lock was HELD when the OPEN was published.
        pub(crate) static PUBLISH_LOCK_HELD: Cell<Option<oneshot::Sender<bool>>>;
    }

    async fn reader(frame: Frame) -> tokio::io::DuplexStream {
        let (mut wire, reader) = tokio::io::duplex(1024);
        wire.write_all(&frame.encode_to_vec()).await.unwrap();
        reader
    }

    /// Attach a real loopback carrier. The production ACK path needs a
    /// schedulable carrier even when the frames under test are fed through
    /// `read_ordering_probe` directly: the coalescer may flush an immediate
    /// cumulative ACK, and that must not fail for lack of a carrier.
    async fn attach_probe_carrier(endpoint: &Arc<Endpoint>) -> TcpStream {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let conn = TcpStream::connect(listener.local_addr().unwrap())
            .await
            .unwrap();
        let (peer, _) = listener.accept().await.unwrap();
        endpoint
            .attach_carrier(Box::new(conn), "probe".into(), None)
            .await
            .unwrap();
        peer
    }

    fn target_addr(address: std::net::SocketAddr, defer_pump: bool) -> TargetAddr {
        TargetAddr {
            host: if defer_pump {
                Host::Ip(address.ip())
            } else {
                Host::Domain("localhost".into())
            },
            port: address.port(),
        }
    }

    async fn send_data(endpoint: &Arc<Endpoint>, bond: u32, session: u32, body: &[u8]) {
        let data = reader(Frame::session(Kind::Data, bond, session, 1, body.to_vec())).await;
        endpoint.read_ordering_probe(1, data).await.unwrap();
    }

    async fn close(endpoint: &Arc<Endpoint>, bond: u32, session: u32) {
        let close = reader(Frame::session(
            Kind::Close,
            bond,
            session,
            0,
            vec![CloseReason::Eof as u8],
        ))
        .await;
        endpoint.read_ordering_probe(0, close).await.unwrap();
    }

    /// Control A / regressions B and C share ONE schedule-explicit body. The
    /// only variable is WHERE the accepted OPEN is paused:
    /// - `gated == false`: the OPEN is processed to completion (control A).
    /// - `gated == true, defer_pump == true`: the OPEN is accepted but not yet
    ///   published; the pump has not started; a later DATA frame arrives and
    ///   must be buffered, not consumed first (regression B).
    /// - `gated == true, defer_pump == false`: same, but the pump is already
    ///   waiting on the inbound channel (regression C).
    ///
    /// The gate lives BEFORE the insert/publication critical section, so it
    /// never holds the per-session reorder lock across an await. Publication
    /// itself is synchronous with insertion, which is exactly the invariant
    /// under test.
    async fn ordering_probe(defer_pump: bool, gated: bool) {
        const BOND: u32 = 4048;
        const SESSION: u32 = 1;
        const BODY: &[u8] = b"ordered";
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let endpoint = Endpoint::server(BOND);
        // Keep the production ACK path schedulable while the probe feeds
        // frames directly (otherwise a coalesced immediate ACK would fail
        // for lack of a carrier and abort the reader under load).
        let _carrier_peer = attach_probe_carrier(&endpoint).await;
        let (notify, mut notified) = mpsc::unbounded_channel();
        endpoint.set_session_notifier(notify);

        let open = reader(Frame::session(
            Kind::Open,
            BOND,
            SESSION,
            0,
            frame::encode_target(&target_addr(address, defer_pump)),
        ))
        .await;

        let (open_task, release, open_result, lock_held) = if gated {
            let (claimed, gate) = oneshot::channel();
            let (release, resume) = oneshot::channel();
            let (enqueued, open_result) = oneshot::channel();
            let (held_tx, held_rx) = oneshot::channel();
            let ep = Arc::clone(&endpoint);
            let handle = tokio::spawn(PUBLISH_LOCK_HELD.scope(
                Cell::new(Some(held_tx)),
                OPEN_GATE.scope(
                    Cell::new(Some(OpenGate {
                        claimed,
                        resume,
                        enqueued,
                    })),
                    async move { ep.read_ordering_probe(0, open).await },
                ),
            ));
            gate.await.unwrap();
            (
                Some(handle),
                Some(release),
                Some(open_result),
                Some(held_rx),
            )
        } else {
            endpoint.read_ordering_probe(0, open).await.unwrap();
            (None, None, None, None)
        };

        assert_eq!(notified.recv().await, Some(SESSION));
        let (session, rx) = endpoint.take_inbound(SESSION).unwrap();

        let (first_tx, first_rx) = oneshot::channel();
        let (finished, pump_done) = oneshot::channel();
        let (waiting, pump_waiting) = oneshot::channel();
        let (start_pump, wait_to_start) = oneshot::channel();
        let mut start_pump = Some(start_pump);
        if !defer_pump {
            start_pump.take().unwrap().send(()).unwrap();
        }
        let ep = Arc::clone(&endpoint);
        tokio::spawn(FIRST.scope(Cell::new(Some(first_tx)), async move {
            wait_to_start.await?;
            let pump = session_pump(ep, session, rx);
            tokio::pin!(pump);
            if gated && !defer_pump {
                // The OPEN reader is paused, no DATA has arrived, and the
                // pump's first suspension is its actual inbound recv().
                std::future::poll_fn(|cx| {
                    use std::future::Future;
                    assert!(pump.as_mut().poll(cx).is_pending());
                    std::task::Poll::Ready(())
                })
                .await;
                waiting.send(()).unwrap();
            }
            let result = pump.await;
            let _ = finished.send(());
            result
        }));

        if let (Some(handle), Some(release), Some(open_result), Some(lock_held)) =
            (open_task, release, open_result, lock_held)
        {
            // DATA is accepted first: it must wait in the reorder buffer until
            // the accepted OPEN is published.
            if !defer_pump {
                pump_waiting.await.unwrap();
            }
            send_data(&endpoint, BOND, SESSION, BODY).await;
            release.send(()).unwrap();
            assert!(
                open_result.await.unwrap(),
                "the accepted OPEN must be enqueued for the pump"
            );
            // Structural guard: the OPEN must be published inside the same
            // reorder-lock scope as its insert. Publishing after the guard is
            // released is precisely the defect that lets a concurrent reader
            // slip a later DATA frame in first.
            assert!(
                lock_held.await.unwrap(),
                "the accepted OPEN must be published while the reorder lock is held"
            );
            if let Some(start_pump) = start_pump.take() {
                start_pump.send(()).unwrap();
            }
            handle.await.unwrap().unwrap();
        } else {
            send_data(&endpoint, BOND, SESSION, BODY).await;
        }

        let first = first_rx.await.unwrap();
        assert_eq!(
            first, "OPEN",
            "an accepted OPEN must reach the pump before any DATA, regardless of carrier scheduling"
        );
        let (mut stream, _) = listener.accept().await.unwrap();
        let mut data = [0; BODY.len()];
        stream.read_exact(&mut data).await.unwrap();
        assert_eq!(data, BODY);
        close(&endpoint, BOND, SESSION).await;
        assert_eq!(
            stream.read(&mut [0]).await.unwrap(),
            0,
            "the target must see EOF after a clean CLOSE"
        );
        drop(stream);
        pump_done.await.unwrap();
        endpoint.shutdown_handle().send_replace(true);
    }

    async fn wait_removed(endpoint: &Arc<Endpoint>, session: u32) {
        tokio::time::timeout(Duration::from_secs(5), async {
            while endpoint.get_session(session).is_some() {
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("session must be reaped after a failed startup");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn normal_open_data_order_control() {
        tokio::time::timeout(Duration::from_secs(5), ordering_probe(false, false))
            .await
            .expect("ordering probe safety guard expired");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn accepted_open_must_be_published_before_later_data() {
        tokio::time::timeout(Duration::from_secs(5), ordering_probe(false, true))
            .await
            .expect("ordering probe safety guard expired");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn queued_open_must_be_first_when_pump_has_not_started() {
        tokio::time::timeout(Duration::from_secs(5), ordering_probe(true, true))
            .await
            .expect("ordering probe safety guard expired");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn data_before_open_is_a_terminal_startup_failure() {
        const BOND: u32 = 4051;
        const SESSION: u32 = 9;
        let endpoint = Endpoint::server(BOND);
        endpoint.create_remote_session_for_test(SESSION);
        let (session, _) = endpoint.take_inbound(SESSION).unwrap();
        let (tx, rx) = mpsc::unbounded_channel();
        tx.send(Inbound::Data(b"premature".to_vec())).unwrap();
        drop(tx);
        let result = session_pump(Arc::clone(&endpoint), session, rx).await;
        assert!(
            result.is_ok(),
            "the failure is reported through cleanup, not an Err"
        );
        wait_removed(&endpoint, SESSION).await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn closed_channel_before_open_is_a_terminal_startup_failure() {
        const BOND: u32 = 4052;
        const SESSION: u32 = 10;
        let endpoint = Endpoint::server(BOND);
        endpoint.create_remote_session_for_test(SESSION);
        let (session, _) = endpoint.take_inbound(SESSION).unwrap();
        let (tx, rx) = mpsc::unbounded_channel();
        drop(tx);
        let result = session_pump(Arc::clone(&endpoint), session, rx).await;
        assert!(
            result.is_ok(),
            "the failure is reported through cleanup, not an Err"
        );
        wait_removed(&endpoint, SESSION).await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_failed_startup_does_not_block_an_independent_session() {
        const BOND: u32 = 4053;
        const BAD: u32 = 1;
        const GOOD: u32 = 2;
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let endpoint = Endpoint::server(BOND);
        let _carrier_peer = attach_probe_carrier(&endpoint).await;

        // Session BAD starts with DATA and must be reaped.
        endpoint.create_remote_session_for_test(BAD);
        let (bad_session, _) = endpoint.take_inbound(BAD).unwrap();
        let (bad_tx, bad_rx) = mpsc::unbounded_channel();
        bad_tx.send(Inbound::Data(b"bad".to_vec())).unwrap();
        drop(bad_tx);
        let ep = Arc::clone(&endpoint);
        let bad = tokio::spawn(async move { session_pump(ep, bad_session, bad_rx).await });

        // Session GOOD runs the normal OPEN → dial → pump path concurrently.
        let open = reader(Frame::session(
            Kind::Open,
            BOND,
            GOOD,
            0,
            frame::encode_target(&TargetAddr {
                host: Host::Ip(address.ip()),
                port: address.port(),
            }),
        ))
        .await;
        endpoint.read_ordering_probe(0, open).await.unwrap();
        let (good_session, good_rx) = endpoint.take_inbound(GOOD).unwrap();
        let ep = Arc::clone(&endpoint);
        let good = tokio::spawn(async move { session_pump(ep, good_session, good_rx).await });

        let (mut stream, _) = listener.accept().await.unwrap();
        send_data(&endpoint, BOND, GOOD, b"good").await;
        let mut data = [0; 4];
        stream.read_exact(&mut data).await.unwrap();
        assert_eq!(&data, b"good");
        close(&endpoint, BOND, GOOD).await;
        assert_eq!(stream.read(&mut [0]).await.unwrap(), 0);
        drop(stream);

        bad.await.unwrap().unwrap();
        wait_removed(&endpoint, BAD).await;
        good.await.unwrap().unwrap();
        endpoint.shutdown_handle().send_replace(true);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn stale_instance_cleanup_preserves_live_replacement() {
        const BOND: u32 = 4055;
        const ID: u32 = 12;
        tokio::time::timeout(Duration::from_secs(5), async {
            let endpoint = Endpoint::server(BOND);
            let old = endpoint.create_remote_session_for_test(ID);
            let (old_owner, old_rx) = endpoint.take_inbound(ID).unwrap();
            // A real carrier keeps the production ACK path schedulable; the
            // terminal-event assertions below do not depend on the network.
            let _carrier_peer = attach_probe_carrier(&endpoint).await;

            // Two terminal paths converge on A before its pump is scheduled.
            let start = Arc::new(tokio::sync::Barrier::new(2));
            let cleanup = |reason| {
                let ep = Arc::clone(&endpoint);
                let session = Arc::clone(&old);
                let start = Arc::clone(&start);
                tokio::spawn(async move {
                    start.wait().await;
                    ep.close_session(&session, reason, false).await;
                })
            };
            let first = cleanup(CloseReason::Error);
            let second = cleanup(CloseReason::Refused);
            first.await.unwrap();
            second.await.unwrap();
            assert!(endpoint.get_session(ID).is_none());
            assert_eq!(old_rx.len(), 1, "A must receive exactly one terminal event");

            // B has the same numeric ID and has already dialed its target.
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let target = target_addr(listener.local_addr().unwrap(), true);
            let open = reader(Frame::session(
                Kind::Open,
                BOND,
                ID,
                0,
                frame::encode_target(&target),
            ))
            .await;
            endpoint.read_ordering_probe(0, open).await.unwrap();
            let replacement = endpoint.get_session(ID).unwrap();
            assert!(!Arc::ptr_eq(&old, &replacement));
            let (owner, rx) = endpoint.take_inbound(ID).unwrap();
            let pump = tokio::spawn(session_pump(Arc::clone(&endpoint), owner, rx));
            let (mut target_stream, _) = listener.accept().await.unwrap();

            // Run the delayed pump with A's actual queued terminal event.
            session_pump(Arc::clone(&endpoint), old_owner, old_rx)
                .await
                .unwrap();
            assert!(
                endpoint
                    .get_session(ID)
                    .is_some_and(|s| Arc::ptr_eq(&s, &replacement)),
                "A's delayed pump removed B"
            );
            assert!(!replacement.closed());
            send_data(&endpoint, BOND, ID, b"live").await;
            let mut data = [0; 4];
            target_stream.read_exact(&mut data).await.unwrap();
            assert_eq!(&data, b"live");
            close(&endpoint, BOND, ID).await;
            assert_eq!(target_stream.read(&mut [0]).await.unwrap(), 0);
            drop(target_stream);
            pump.await.unwrap().unwrap();
            endpoint.shutdown_handle().send_replace(true);
        })
        .await
        .expect("stale-instance test did not finish");
    }

    /// A malformed OPEN payload cannot ever dial. The session must be reaped
    /// (and the peer notified) instead of hanging in the pump forever with
    /// `opened_delivered` already set — the zombie sweep skips those.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn malformed_open_is_a_terminal_startup_failure() {
        const BOND: u32 = 4054;
        const SESSION: u32 = 11;
        let endpoint = Endpoint::server(BOND);
        let open = reader(Frame::session(
            Kind::Open,
            BOND,
            SESSION,
            0,
            vec![0xFF], // unknown ATYP
        ))
        .await;
        endpoint.read_ordering_probe(0, open).await.unwrap();
        wait_removed(&endpoint, SESSION).await;
        endpoint.shutdown_handle().send_replace(true);
    }

    /// Large-frame feeder for the production `handle_frame` path: the
    /// stock `reader` uses a 1 KiB duplex, which cannot hold a 16 KiB
    /// DATA frame (its write would block before the reader runs).
    async fn big_reader(frame: Frame) -> tokio::io::DuplexStream {
        let bytes = frame.encode_to_vec();
        let (mut wire, reader) = tokio::io::duplex(bytes.len() + 64);
        wire.write_all(&bytes).await.unwrap();
        drop(wire);
        reader
    }

    /// S26/E58: the peer's CLOSE(Eof) can be processed BEFORE the session
    /// pump ever registers `half_close_notify.notified()` (the notify
    /// permit is stored). A lost notification would leave the target
    /// write side open - the target would never see EOF and the pump
    /// would hang until the outer deadline.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn half_close_before_the_pump_waits_is_not_lost() {
        tokio::time::timeout(Duration::from_secs(5), async {
            const BOND: u32 = 4061;
            const SESSION: u32 = 21;
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let address = listener.local_addr().unwrap();
            let endpoint = Endpoint::server(BOND);
            let open = reader(Frame::session(
                Kind::Open,
                BOND,
                SESSION,
                0,
                frame::encode_target(&target_addr(address, true)),
            ))
            .await;
            endpoint.read_ordering_probe(0, open).await.unwrap();
            let (session, rx) = endpoint.take_inbound(SESSION).unwrap();

            // Half-close arrives while nobody is waiting on the notify.
            let close = reader(Frame::session(
                Kind::Close,
                BOND,
                SESSION,
                0,
                vec![CloseReason::Eof as u8],
            ))
            .await;
            endpoint.read_ordering_probe(0, close).await.unwrap();
            assert!(session
                .write_closed
                .load(std::sync::atomic::Ordering::Relaxed));
            assert!(!session.closed(), "half-close keeps the read side open");

            // Start the pump only NOW: the stored permit must be honoured.
            let pump = tokio::spawn(session_pump(Arc::clone(&endpoint), session, rx));
            let (mut target, _) = listener.accept().await.unwrap();
            let mut buf = [0u8; 1];
            assert_eq!(
                target.read(&mut buf).await.unwrap(),
                0,
                "the target write side was never shut down - the half-close notification was lost"
            );
            drop(target);
            pump.await.unwrap().unwrap();
            endpoint.shutdown_handle().send_replace(true);
        })
        .await
        .expect("half-close notification was lost before the pump registered a waiter");
    }

    /// S26/E58: the half-close notification must also survive being
    /// delivered while the up pump is BLOCKED in a target write (the
    /// target is not reading, so the kernel send path is full). The
    /// permit is consumed after that write completes; the target then
    /// sees every byte followed by EOF. No sleep is used as the ordering
    /// signal - the timeout is only a negative gate.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn half_close_during_a_pending_target_write_is_not_lost() {
        const FRAMES: u64 = 128;
        const PAYLOAD: usize = 16 * 1024;
        tokio::time::timeout(Duration::from_secs(20), async {
            const BOND: u32 = 4062;
            const SESSION: u32 = 22;
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let address = listener.local_addr().unwrap();
            // Small receive window, inherited by the accepted target
            // socket: the daemon's 1 MiB send buffer fills quickly, so the
            // pump really does park inside write_all.
            socket2::SockRef::from(&listener)
                .set_recv_buffer_size(4096)
                .unwrap();
            let endpoint = Endpoint::server(BOND);
            // A real carrier so the reorder ACKs of the forwarded DATA can
            // be queued (the probe feeds inbound frames directly, but the
            // production ACK path still needs a schedulable carrier).
            let _carrier_peer = attach_probe_carrier(&endpoint).await;
            let open = reader(Frame::session(
                Kind::Open,
                BOND,
                SESSION,
                0,
                frame::encode_target(&target_addr(address, true)),
            ))
            .await;
            endpoint.read_ordering_probe(0, open).await.unwrap();
            let (session, rx) = endpoint.take_inbound(SESSION).unwrap();
            let mut pump = tokio::spawn(session_pump(Arc::clone(&endpoint), session, rx));
            let (mut target, _) = listener.accept().await.unwrap();

            // Two MiB across the (small-window) target: write_all cannot
            // complete while the target does not read.
            for seq in 1..=FRAMES {
                let data = big_reader(Frame::session(
                    Kind::Data,
                    BOND,
                    SESSION,
                    seq,
                    vec![0xA5u8; PAYLOAD],
                ))
                .await;
                endpoint.read_ordering_probe(0, data).await.unwrap();
            }
            // Half-close lands while that write is still pending.
            let close = reader(Frame::session(
                Kind::Close,
                BOND,
                SESSION,
                0,
                vec![CloseReason::Eof as u8],
            ))
            .await;
            endpoint.read_ordering_probe(0, close).await.unwrap();

            // Negative gate: the pump must still be blocked (the target
            // has not read a byte).
            assert!(
                tokio::time::timeout(Duration::from_millis(100), &mut pump)
                    .await
                    .is_err(),
                "the pump finished although the target write should be blocked"
            );

            // Drain the target: every byte arrives, then the write side is
            // shut down - the notification survived the pending write.
            let mut total = 0usize;
            let mut buf = vec![0u8; 64 * 1024];
            loop {
                let n = target.read(&mut buf).await.unwrap();
                if n == 0 {
                    break;
                }
                total += n;
            }
            assert_eq!(
                total,
                (FRAMES as usize) * PAYLOAD,
                "the target received a truncated forward stream"
            );
            drop(target);
            pump.await.unwrap().unwrap();
            endpoint.shutdown_handle().send_replace(true);
        })
        .await
        .expect("half-close notification was lost during a pending target write");
    }

    /// E58 (independent-review finding 2): a TRUNCATED forward stream must
    /// not reach the target as a clean FIN. The client's CLOSE(Error) makes
    /// the pump arm an abortive close (SO_LINGER=0); when the socket tears
    /// down, the target observes an aborted connection after the partial
    /// request - never a clean end-of-request.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn truncated_forward_stream_resets_the_target() {
        tokio::time::timeout(Duration::from_secs(10), async {
            const BOND: u32 = 4063;
            const SESSION: u32 = 23;
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let address = listener.local_addr().unwrap();
            let endpoint = Endpoint::server(BOND);
            let _carrier_peer = attach_probe_carrier(&endpoint).await;
            let open = reader(Frame::session(
                Kind::Open,
                BOND,
                SESSION,
                0,
                frame::encode_target(&target_addr(address, true)),
            ))
            .await;
            endpoint.read_ordering_probe(0, open).await.unwrap();
            let (session, rx) = endpoint.take_inbound(SESSION).unwrap();
            let pump = tokio::spawn(session_pump(Arc::clone(&endpoint), session, rx));
            let (mut target, _) = listener.accept().await.unwrap();

            // A partial request reaches the target.
            let data = reader(Frame::session(
                Kind::Data,
                BOND,
                SESSION,
                1,
                b"partial".to_vec(),
            ))
            .await;
            endpoint.read_ordering_probe(0, data).await.unwrap();
            let mut got = [0u8; 7];
            target.read_exact(&mut got).await.unwrap();
            assert_eq!(&got, b"partial");

            // Truncation: the client reports Error (not a clean half-close).
            let close = reader(Frame::session(
                Kind::Close,
                BOND,
                SESSION,
                0,
                vec![CloseReason::Error as u8],
            ))
            .await;
            endpoint.read_ordering_probe(0, close).await.unwrap();
            pump.await.unwrap().unwrap();

            // The target must observe an ABORT, not EOF(0).
            let mut buf = [0u8; 1];
            match target.read(&mut buf).await {
                Ok(0) => panic!("truncated request ended in a clean FIN at the target"),
                Ok(n) => panic!("target received {n} unexpected extra byte(s)"),
                Err(e) => assert!(
                    matches!(
                        e.kind(),
                        std::io::ErrorKind::ConnectionReset
                            | std::io::ErrorKind::ConnectionAborted
                            | std::io::ErrorKind::BrokenPipe
                    ),
                    "unexpected target error kind: {e:?}"
                ),
            }
            endpoint.shutdown_handle().send_replace(true);
        })
        .await
        .expect("truncated-forward test did not finish");
    }

    /// E68 R1: if the client half-closes (up pump finishes cleanly) while
    /// the target never sends another byte, `session_pump` ends up awaiting
    /// the down pump in target-read with no termination exit. Terminating
    /// the session (peer full close) must end the pump task promptly.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn termination_while_down_pump_blocked_in_target_read_ends_the_pump() {
        tokio::time::timeout(Duration::from_secs(15), async {
            const BOND: u32 = 4064;
            const SESSION: u32 = 24;
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let address = listener.local_addr().unwrap();
            let endpoint = Endpoint::server(BOND);
            let _carrier_peer = attach_probe_carrier(&endpoint).await;
            let open = reader(Frame::session(
                Kind::Open,
                BOND,
                SESSION,
                0,
                frame::encode_target(&target_addr(address, true)),
            ))
            .await;
            endpoint.read_ordering_probe(0, open).await.unwrap();
            let (session, rx) = endpoint.take_inbound(SESSION).unwrap();
            let mut pump = tokio::spawn(session_pump(
                Arc::clone(&endpoint),
                Arc::clone(&session),
                rx,
            ));
            let (mut target, _) = listener.accept().await.unwrap();

            let data = reader(Frame::session(
                Kind::Data,
                BOND,
                SESSION,
                1,
                b"partial".to_vec(),
            ))
            .await;
            endpoint.read_ordering_probe(0, data).await.unwrap();
            let mut got = [0u8; 7];
            target.read_exact(&mut got).await.unwrap();
            assert_eq!(&got, b"partial");

            // Clean half-close: up pump shuts down the target write side
            // and returns Eof; the down pump stays parked in target read
            // because the target socket remains open and silent.
            let close = reader(Frame::session(
                Kind::Close,
                BOND,
                SESSION,
                0,
                vec![CloseReason::Eof as u8],
            ))
            .await;
            endpoint.read_ordering_probe(0, close).await.unwrap();
            // Sync point: FIN observed at the target proves the up pump
            // finished its shutdown; session_pump is now awaiting down.
            let mut one = [0u8; 1];
            assert_eq!(
                target.read(&mut one).await.unwrap(),
                0,
                "expected FIN from half-close"
            );
            assert!(
                tokio::time::timeout(Duration::from_millis(200), &mut pump)
                    .await
                    .is_err(),
                "pump finished although the down pump should be parked in target read"
            );

            // Terminate the session: the pump task must end, not hang.
            endpoint
                .close_session(&session, CloseReason::Error, false)
                .await;
            tokio::time::timeout(Duration::from_secs(5), &mut pump)
                .await
                .expect("session pump did not terminate after session termination")
                .unwrap()
                .unwrap();
            assert!(
                session.closed(),
                "terminated session was not claimed closed"
            );
            drop(target);
            endpoint.shutdown_handle().send_replace(true);
        })
        .await
        .expect("down-blocked termination test did not finish");
    }

    /// E68 R1: if the up pump is blocked inside `write_all` to a
    /// non-reading target when the session is terminated, the pump task
    /// must end (abort both directions), not hang in the orchestration
    /// select forever.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn termination_while_up_pump_blocked_in_target_write_ends_the_pump() {
        const FRAMES: u64 = 128;
        const PAYLOAD: usize = 16 * 1024;
        tokio::time::timeout(Duration::from_secs(20), async {
            const BOND: u32 = 4065;
            const SESSION: u32 = 25;
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let address = listener.local_addr().unwrap();
            socket2::SockRef::from(&listener)
                .set_recv_buffer_size(4096)
                .unwrap();
            let endpoint = Endpoint::server(BOND);
            let _carrier_peer = attach_probe_carrier(&endpoint).await;
            let open = reader(Frame::session(
                Kind::Open,
                BOND,
                SESSION,
                0,
                frame::encode_target(&target_addr(address, true)),
            ))
            .await;
            endpoint.read_ordering_probe(0, open).await.unwrap();
            let (session, rx) = endpoint.take_inbound(SESSION).unwrap();
            let mut pump = tokio::spawn(session_pump(
                Arc::clone(&endpoint),
                Arc::clone(&session),
                rx,
            ));
            let (mut target, _) = listener.accept().await.unwrap();

            for seq in 1..=FRAMES {
                let data = big_reader(Frame::session(
                    Kind::Data,
                    BOND,
                    SESSION,
                    seq,
                    vec![0xA5u8; PAYLOAD],
                ))
                .await;
                endpoint.read_ordering_probe(0, data).await.unwrap();
            }
            // The up pump is parked in write_all (target never reads).
            assert!(
                tokio::time::timeout(Duration::from_millis(200), &mut pump)
                    .await
                    .is_err(),
                "pump finished although the target write should be blocked"
            );

            endpoint
                .close_session(&session, CloseReason::Error, false)
                .await;
            tokio::time::timeout(Duration::from_secs(5), &mut pump)
                .await
                .expect("session pump did not terminate after session termination")
                .unwrap()
                .unwrap();
            assert!(
                session.closed(),
                "terminated session was not claimed closed"
            );

            // E68 re-review: termination mid-write must still tear the
            // target socket down abortively (RST), never as a clean FIN
            // after the partial request. Drain whatever was buffered,
            // then require a reset-class error (not Ok(0)).
            let mut drain = vec![0u8; 64 * 1024];
            loop {
                match tokio::time::timeout(Duration::from_secs(5), target.read(&mut drain)).await {
                    Ok(Ok(0)) => {
                        panic!("truncated request ended in a clean FIN at the target")
                    }
                    Ok(Ok(_)) => continue,
                    Ok(Err(e)) => {
                        assert!(
                            matches!(
                                e.kind(),
                                std::io::ErrorKind::ConnectionReset
                                    | std::io::ErrorKind::ConnectionAborted
                                    | std::io::ErrorKind::BrokenPipe
                            ),
                            "unexpected target error kind: {e:?}"
                        );
                        break;
                    }
                    Err(_) => panic!("target read never observed the abortive teardown"),
                }
            }
            endpoint.shutdown_handle().send_replace(true);
        })
        .await
        .expect("up-blocked termination test did not finish");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// E74 log cleanup: only explicit opt-in values enable the
    /// per-chunk pump debug lines; unset/0/garbage stay silent.
    #[test]
    fn pump_debug_flag_parsing() {
        assert!(!pump_debug_flag(None));
        assert!(!pump_debug_flag(Some("")));
        assert!(!pump_debug_flag(Some("0")));
        assert!(!pump_debug_flag(Some("false")));
        assert!(!pump_debug_flag(Some("random")));
        assert!(pump_debug_flag(Some("1")));
        assert!(pump_debug_flag(Some("true")));
        assert!(pump_debug_flag(Some(" yes ")));
    }

    /// E73 Track B: the aggregate stats line sums endpoint snapshots
    /// across bonds, counts negotiated bonds, and carries no session
    /// identifiers or payload data (aggregate counters only).
    #[test]
    fn compression_stats_line_aggregates_snapshots() {
        use crate::compression::{
            BondCompression, CompressionSnapshot, DirectionStatsSnapshot, Negotiated,
        };
        let snap =
            |negotiated: bool, send: DirectionStatsSnapshot, recv: DirectionStatsSnapshot| {
                CompressionSnapshot {
                    state: if negotiated {
                        BondCompression::Negotiated(Negotiated::legacy())
                    } else {
                        BondCompression::NotOffered
                    },
                    send,
                    recv,
                    offer: None,
                }
            };
        let a = snap(
            true,
            DirectionStatsSnapshot {
                blocks: 10,
                compressed_blocks: 7,
                stored_blocks: 3,
                original_bytes: 100_000,
                encoded_bytes: 40_000,
                metadata_bytes: 70,
                bypass_too_small: 1,
                comp_us: 5000,
                ..Default::default()
            },
            DirectionStatsSnapshot {
                blocks: 4,
                compressed_blocks: 4,
                original_bytes: 40_000,
                encoded_bytes: 16_000,
                decomp_us: 900,
                ..Default::default()
            },
        );
        let b = snap(
            false,
            DirectionStatsSnapshot {
                blocks: 2,
                original_bytes: 500,
                ..Default::default()
            },
            Default::default(),
        );
        let line = format_compression_stats_line(&[a, b]);
        assert!(line.contains("bonds=2"), "{line}");
        assert!(line.contains("negotiated_bonds=1"), "{line}");
        assert!(line.contains("send_blocks=12"), "{line}");
        assert!(line.contains("send_compressed=7"), "{line}");
        assert!(line.contains("send_stored=3"), "{line}");
        assert!(line.contains("send_original=100500"), "{line}");
        assert!(line.contains("send_encoded=40000"), "{line}");
        assert!(line.contains("send_metadata=70"), "{line}");
        assert!(line.contains("send_bypass_small=1"), "{line}");
        assert!(line.contains("send_comp_us=5000"), "{line}");
        assert!(line.contains("recv_blocks=4"), "{line}");
        assert!(line.contains("recv_original=40000"), "{line}");
        assert!(line.contains("recv_decomp_us=900"), "{line}");
        // Empty state is a well-formed zero line, not a panic.
        let empty = format_compression_stats_line(&[]);
        assert!(
            empty.contains("bonds=0") && empty.contains("send_blocks=0"),
            "{empty}"
        );
    }

    #[tokio::test]
    async fn serve_binds_and_shuts_down() {
        let listener_probe = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener_probe.local_addr().unwrap();
        drop(listener_probe);
        let (tx, rx) = watch::channel(false);
        let handle = tokio::spawn(serve(addr, rx));
        // Give the listener a moment to bind.
        tokio::time::sleep(Duration::from_millis(200)).await;
        tx.send(true).unwrap();
        handle
            .await
            .expect("serve task")
            .expect("serve returns Ok on shutdown");
    }

    /// E68 R4: the abortive-teardown helper arms SO_LINGER=0 on a live
    /// socket (the failure branch now logs a warning instead of dropping
    /// the error silently; forcing a setsockopt failure has no portable
    /// seam, so the success path is pinned here and the failure path is
    /// covered by the warn-on-error code inspection).
    #[tokio::test]
    async fn abort_target_arms_zero_linger_on_a_live_socket() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let client = TcpStream::connect(addr).await.unwrap();
        let (_peer, _) = listener.accept().await.unwrap();
        let (_read_half, write_half) = client.into_split();
        abort_target(&write_half);
        let sock = socket2::SockRef::from(write_half.as_ref());
        assert_eq!(
            sock.linger().unwrap(),
            Some(std::time::Duration::ZERO),
            "SO_LINGER must be armed at zero for abortive teardown"
        );
    }

    /// S23: the WAN tuning applies without error to a real connected
    /// stream (loopback pair). The actual buffer sizes are OS policy —
    /// this proves the setsockopt plumbing, not kernel clamps.
    #[tokio::test]
    async fn tune_wan_stream_applies_to_a_live_stream() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            stream
        });
        let client = TcpStream::connect(addr).await.unwrap();
        let accepted = server.await.unwrap();
        // Neither side may fail (failures are swallowed by design — so
        // assert the OBSERVABLE nodelay, which socket2 reads back).
        tune_wan_stream(&client);
        tune_wan_stream(&accepted);
        assert!(
            accepted.nodelay().unwrap_or(false),
            "tuning includes TCP_NODELAY"
        );
        // The requested buffer landed (or was clamped UP — never zero).
        let sock = socket2::SockRef::from(&accepted);
        assert!(sock.recv_buffer_size().unwrap_or(0) >= 128 * 1024);
        assert!(sock.send_buffer_size().unwrap_or(0) >= 128 * 1024);
    }
}
