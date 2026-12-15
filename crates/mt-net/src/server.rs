//! `ProxyServer` — the in-process net-merge replacement.
//!
//! CONTRACT (harness/CONTRACTS-S6.md "Expert B"):
//! - Owns the SOCKS5 + HTTP listeners, the link table
//!   (`Vec<Arc<dyn Outbound>>` via the [`Aggregator`]), the [`Router`] and
//!   the [`MergePolicy`].
//! - `run(shutdown: tokio::sync::watch::Receiver<bool>)` serves until the
//!   watch flips true. Per connection: parse target → route → pick link
//!   (or direct/reject) → connect with ONE transparent retry on a DIFFERENT
//!   link if the first connect fails before any byte flows → bidirectional
//!   copy with byte counters.
//! - Emits [`ProxyEvent`]s on a `tokio::sync::broadcast::Sender`:
//!   `Started`, `Stopped`, `ConnOpened`, `ConnClosed`, `LinkHealth`,
//!   `Tick` (1 s).
//! - Fail-open at the data plane: if ALL links fail, connections error but
//!   the listeners keep serving; an accept loop never unwraps/panics.
//!
//! IMPLEMENTATION NOTES (S6-B decisions, "pick one and document it"):
//! - `run` takes `self: Arc<Self>` (instead of `self`): callers must be
//!   able to `subscribe()` to events and poll `socks_local_addr()` /
//!   `http_local_addr()` (ephemeral `127.0.0.1:0` binds!) while the server
//!   future is running. The contract's parameter list is otherwise
//!   unchanged; this is a reported signature refinement.
//! - RETRY SEMANTICS: `Outbound::connect()` returning `Err` is the only
//!   failure mode that can occur "before any byte flows" — nothing is ever
//!   relayed to the inbound client until `connect()` hands back an
//!   established tunnel — so ANY connect error qualifies for the single
//!   transparent retry. The retry re-picks with the failed link EXCLUDED
//!   (guaranteeing a different link while one exists), records a health
//!   failure for the dead link and a success for the working one. After
//!   the tunnel is established there are NO retries (bytes may have
//!   flowed). Data-plane connect outcomes also feed aggregator health;
//!   probing remains the primary source (tradeoff: a healthy proxy whose
//!   CLIENTS repeatedly pick dead destinations accrues failures too; a
//!   probe success heals it).
//! - Copy engine: two spawned half-pumps (client→upstream counts `up`,
//!   upstream→client counts `down`) over `tokio::io::split` halves with
//!   16 KiB buffers, updating per-connection AND global byte counters per
//!   chunk — so 1 s Ticks show LIVE throughput mid-transfer
//!   (`tokio::io::copy_bidirectional` would only report at connection end).
//!   If one pump ERRORS the other is aborted; if one pump ends with a clean
//!   EOF it shuts its write half down (TCP FIN) and we keep relaying the
//!   other direction — `copy_bidirectional` semantics.
//! - Graceful shutdown: the watch flipping true (or its sender being
//!   dropped) aborts the accept loops (listeners drop → ports close
//!   immediately), aborts probers + ticker, then waits up to
//!   [`DRAIN_GRACE`] (3 s) for in-flight connections before emitting
//!   `Stopped` and returning Ok. Connections still alive after the grace
//!   are left to finish on their own (fail-open; no user-data abort).
//! - Established tunnels have NO idle timeout (the contract does not ask
//!   for one); stuck handshakes are bounded by the 10 s inbound budgets.
//! - Accept errors are logged and retried after 50 ms — an accept loop
//!   never unwraps/panics (fail-open listener rule).
//! - `Tick` counts bytes per second over the preceding 1 s window
//!   (saturating subtraction; idle ticks report 0/0).

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use anyhow::Context;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{broadcast, watch, Notify, Semaphore};
use tokio::task::JoinHandle;
use tokio::time::timeout;

use crate::merge::{prober_loop, Aggregator};
use crate::outbound::DirectOutbound;
use crate::qos::QosScheduler;
use crate::router::Router;
use crate::shutdown::wait_for_shutdown;
use crate::socks5::{self, rep};
use crate::{http, Action, Host, MergePolicy, Outbound, ProxyEvent, ProxyStream, TargetAddr};

/// Drain grace for in-flight connections at shutdown (see module docs).
pub const DRAIN_GRACE: Duration = Duration::from_secs(3);
/// Contract-mandated 1 s tick interval.
pub const TICK_INTERVAL: Duration = Duration::from_secs(1);
/// Default background probe interval (configurable via
/// [`ProxyServer::with_probe_interval`]).
pub const DEFAULT_PROBE_INTERVAL: Duration = Duration::from_secs(10);
/// Default probe target: a well-known anycast endpoint; only reachability
/// through the link matters. Configurable via `with_probe_target`.
const DEFAULT_PROBE_TARGET: TargetAddr = TargetAddr {
    host: Host::Ip(IpAddr::V4(Ipv4Addr::new(1, 1, 1, 1))),
    port: 443,
};

const EVENT_BUFFER: usize = 1024;
const PUMP_BUF: usize = 16 * 1024;
const ACCEPT_RETRY: Duration = Duration::from_millis(50);
/// How long `run` retries a listener bind before giving up (S21 P0 fix).
/// A mid-traffic reconnect can race the kernel tearing down the aborted
/// in-flight connections' sockets; a brief retry absorbs that window.
/// Genuine conflicts (a foreign process owns the port) still fail, just
/// ~5 s later instead of instantly.
pub const BIND_RETRY_BUDGET: Duration = Duration::from_secs(5);
/// Delay between bind retries.
const BIND_RETRY_INTERVAL: Duration = Duration::from_millis(250);
/// Prune dead abort handles from the tracking list when it grows past
/// this many entries (each completed connection leaves a harmless no-op
/// handle behind — abort on a finished task does nothing).
const CONN_TRACK_PRUNE: usize = 4096;
/// How long [`graceful_close`] drains the peer's in-flight bytes before
/// the final close (Windows RST prevention — see its docs).
const ERROR_CLOSE_DRAIN: Duration = Duration::from_millis(250);

/// Windows-safe close after an error response (CI incident 2026-11-17).
///
/// Dropping a socket that still holds UNREAD bytes in its receive buffer
/// (e.g. the 431 path answering mid-upload, or the SOCKS reject paths that
/// stop reading after the request head) makes Windows send an RST instead
/// of a FIN — and the RST can DISCARD the error response the peer had not
/// read yet (`WSAECONNRESET` races the pending read). The robust sequence:
/// (1) `shutdown(Write)` flushes the queued response as a FIN, (2) a
/// bounded drain consumes what the peer still had in flight, (3) the drop
/// is then graceful on every platform. Best-effort by design — a peer that
/// keeps streaming forever only loses the extra [`ERROR_CLOSE_DRAIN`].
async fn graceful_close(stream: &mut TcpStream) {
    use tokio::io::AsyncWriteExt as _;
    let _ = stream.shutdown().await;
    let mut buf = [0u8; PUMP_BUF];
    let deadline = tokio::time::Instant::now() + ERROR_CLOSE_DRAIN;
    loop {
        match tokio::time::timeout_at(deadline, stream.read(&mut buf)).await {
            // EOF or error: nothing left to drain.
            Ok(Ok(0)) | Ok(Err(_)) => break,
            // Deadline reached: give up (the FIN already delivered the
            // response; only our close semantics were at stake).
            Err(_) => break,
            Ok(Ok(_)) => continue,
        }
    }
}

/// Byte counters + bound addresses + liveness shared across tasks.
struct Shared {
    up_total: Arc<AtomicU64>,
    down_total: Arc<AtomicU64>,
    active: AtomicUsize,
    idle: Notify,
    socks_local: OnceLock<SocketAddr>,
    http_local: OnceLock<SocketAddr>,
    /// S21 P0 fix: abort handles for every in-flight connection task.
    /// Historically these tasks were untracked, so a shutdown drained for
    /// [`DRAIN_GRACE`] and then RETURNED WITH LIVE CONNECTIONS — each one
    /// still holding a local endpoint of the listener ports (e.g.
    /// 127.0.0.1:10808). The next `run` could then no longer re-bind those
    /// ports (no SO_REUSEADDR anywhere): every reconnect after adding a
    /// second profile landed `Failed` and the tunnel was dead until the
    /// whole app restarted. Tracked handles let the shutdown path FORCE-
    /// close whatever the grace period could not drain.
    conns: std::sync::Mutex<Vec<tokio::task::AbortHandle>>,
}

impl Default for Shared {
    fn default() -> Self {
        Self {
            up_total: Arc::new(AtomicU64::new(0)),
            down_total: Arc::new(AtomicU64::new(0)),
            active: AtomicUsize::new(0),
            idle: Notify::new(),
            socks_local: OnceLock::new(),
            http_local: OnceLock::new(),
            conns: std::sync::Mutex::new(Vec::new()),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum InboundKind {
    Socks,
    Http,
}

/// The all-in-one proxy server: SOCKS5 + HTTP inbounds, rule routing and
/// net-merge-style link spreading. Build with [`ProxyServer::new`], tune
/// with the `with_*` builders, observe via `subscribe()` /
/// `health_snapshot()`, run with [`ProxyServer::run`] on the caller's
/// runtime (this library never creates a runtime).
pub struct ProxyServer {
    socks_addr: SocketAddr,
    http_addr: SocketAddr,
    aggregator: Arc<Aggregator>,
    router: Arc<Router>,
    policy: MergePolicy,
    probe_target: TargetAddr,
    probe_interval: Duration,
    direct: Arc<dyn Outbound>,
    events: broadcast::Sender<ProxyEvent>,
    shared: Arc<Shared>,
    /// S21 (feature o): optional fair-share scheduler. `None` = disabled
    /// (all stock builders/tests); production attaches one when the
    /// Settings toggle is on, and can live-flip the flag mid-session.
    qos: Option<Arc<QosScheduler>>,
    /// E69: max concurrent connections PER listener (0 = unlimited,
    /// the historical behavior). Enforced with an owned-permit semaphore
    /// per accept loop; excess accepted sockets are closed immediately.
    max_conns: u32,
}

/// Is this bind error an address-in-use (port conflict)? Covers the Rust
/// kind, the Windows raw errno (WSAEADDRINUSE = 10048), and common text.
fn is_addr_in_use(e: &std::io::Error) -> bool {
    if e.kind() == std::io::ErrorKind::AddrInUse {
        return true;
    }
    #[cfg(windows)]
    if e.raw_os_error() == Some(10048) {
        return true;
    }
    let m = e.to_string().to_lowercase();
    m.contains("address already in use") || m.contains("only one usage of each socket address")
}

/// E77/Workstream-E: parse a netstat local-address column (`addr:port`,
/// IPv6 in brackets) into an IpAddr + port. None if unparseable.
#[cfg(windows)]
fn parse_netstat_local(addrport: &str) -> Option<(IpAddr, u16)> {
    let s = addrport.trim();
    if let Some(rest) = s.strip_prefix('[') {
        // [v6addr]:port
        let close = rest.find(']')?;
        let addr = rest[..close].parse::<IpAddr>().ok()?;
        let port = rest[close + 1..].strip_prefix(':')?.parse::<u16>().ok()?;
        Some((addr, port))
    } else {
        let (addr, port) = s.rsplit_once(':')?;
        Some((addr.parse::<IpAddr>().ok()?, port.parse::<u16>().ok()?))
    }
}

/// Does a LISTENING row on `row_addr:row_port` conflict with binding
/// `target`? Exact address:port (same family) conflicts; a covering wildcard
/// (0.0.0.0 for IPv4, [::] for IPv6) conflicts for a same-family target; a
/// specific row conflicts with a same-family wildcard target. Different
/// families (e.g. 127.0.0.1 vs [::1]) do NOT conflict, and neither does a
/// same-port/different-address row — there is deliberately no port-only
/// fallback (that previously misattributed the owner PID).
#[cfg(windows)]
fn row_conflicts_with(target: SocketAddr, row_addr: IpAddr, row_port: u16) -> bool {
    if row_port != target.port() {
        return false;
    }
    let t = target.ip();
    if row_addr == t {
        return true; // exact
    }
    match (row_addr, t) {
        // row wildcard covers a same-family target (specific or wildcard)
        (IpAddr::V4(r), IpAddr::V4(_)) if r == Ipv4Addr::UNSPECIFIED => true,
        (IpAddr::V6(r), IpAddr::V6(_)) if r == std::net::Ipv6Addr::UNSPECIFIED => true,
        // target wildcard; a specific same-family row conflicts with it
        (IpAddr::V4(_), IpAddr::V4(x)) if x == Ipv4Addr::UNSPECIFIED => true,
        (IpAddr::V6(_), IpAddr::V6(x)) if x == std::net::Ipv6Addr::UNSPECIFIED => true,
        // different families, or same-family unrelated specifics -> no conflict
        _ => false,
    }
}

/// E77/Workstream-E: best-effort owner PID for `target` from `netstat -ano`
/// output: the PID of a LISTENING row that actually CONFLICTS with `target`,
/// preferring an exact address match over a covering wildcard. Returns None
/// when no row conflicts (never a same-port/different-address row).
#[cfg(windows)]
fn netstat_owner_pid(output: &str, target: SocketAddr) -> Option<u16> {
    let mut other_pid: Option<u16> = None;
    for line in output.lines() {
        if !line.to_uppercase().contains("LISTENING") {
            continue;
        }
        let cols: Vec<&str> = line.split_whitespace().collect();
        if cols.len() < 5 {
            continue;
        }
        // windows netstat -ano: Proto, Local, Foreign, State, PID
        let Some((row_addr, row_port)) = parse_netstat_local(cols[1]) else {
            continue;
        };
        if row_port != target.port() {
            continue;
        }
        let Ok(pid) = cols[4].parse::<u16>() else {
            continue;
        };
        if row_conflicts_with(target, row_addr, row_port) {
            if row_addr == target.ip() {
                return Some(pid); // exact match wins
            }
            if other_pid.is_none() {
                other_pid = Some(pid);
            }
        }
    }
    other_pid
}

/// Best-effort, READ-ONLY owner hint for an in-use port (Incident C).
/// Windows only — runs bounded `netstat -ano` (2s budget via tokio async;
/// timeout, spawn failure, or non-zero exit => None) and reports the PID of
/// a row that actually conflicts with the target (address-aware; see
/// netstat_owner_pid). Never terminates or signals the holder; the caller
/// still surfaces the plain error when None.
#[cfg(windows)]
async fn in_use_owner_hint(addr: SocketAddr) -> Option<String> {
    let out = match timeout(
        Duration::from_secs(2),
        tokio::process::Command::new("netstat")
            .args(["-ano"])
            .output(),
    )
    .await
    {
        Ok(Ok(out)) if out.status.success() => out,
        _ => return None, // bounded timeout, spawn failure, or non-zero exit
    };
    let text = String::from_utf8_lossy(&out.stdout);
    netstat_owner_pid(&text, addr).map(|pid| {
        format!(
            "port {} is held by PID {pid} (another process — NOT terminated automatically)",
            addr.port()
        )
    })
}

impl ProxyServer {
    /// Create a server bound (at run time) to `socks_addr` + `http_addr`,
    /// spreading connections across `links` per `policy` under `router`.
    /// `links` may be empty — connections then fail open (see module docs).
    pub fn new(
        socks_addr: SocketAddr,
        http_addr: SocketAddr,
        links: Vec<Arc<dyn Outbound>>,
        router: Router,
        policy: MergePolicy,
    ) -> Self {
        let (events, _) = broadcast::channel(EVENT_BUFFER);
        Self {
            socks_addr,
            http_addr,
            aggregator: Arc::new(Aggregator::new(links)),
            router: Arc::new(router),
            policy,
            probe_target: DEFAULT_PROBE_TARGET,
            probe_interval: DEFAULT_PROBE_INTERVAL,
            direct: Arc::new(DirectOutbound::new()),
            events,
            shared: Arc::new(Shared::default()),
            qos: None,
            max_conns: 0,
        }
    }

    /// S21 (feature o): attach the fair-share scheduler (per-target group
    /// shaping; see [`QosScheduler`]).
    pub fn with_qos(mut self, qos: Arc<QosScheduler>) -> Self {
        self.qos = Some(qos);
        self
    }

    /// The attached fair-share scheduler, if any (the service live-flips
    /// its enabled flag on the Settings toggle).
    pub fn qos(&self) -> Option<Arc<QosScheduler>> {
        self.qos.clone()
    }

    /// E69: cap concurrent connections per listener (SOCKS and HTTP
    /// each). 0 = unlimited (default, back-compatible). Values above
    /// 100_000 are clamped. Excess connections are accepted at TCP level
    /// then closed immediately by the application (never queued in an
    /// unbounded app-level wait); the OS backlog still applies before
    /// accept.
    pub fn with_max_conns(mut self, max_conns: u32) -> Self {
        self.max_conns = max_conns.min(100_000);
        self
    }

    /// E69: the configured per-listener connection cap (0 = unlimited).
    pub fn max_conns(&self) -> u32 {
        self.max_conns
    }

    /// Override the background probe interval.
    pub fn with_probe_interval(mut self, interval: Duration) -> Self {
        self.probe_interval = interval;
        self
    }

    /// Override the background probe target.
    pub fn with_probe_target(mut self, target: TargetAddr) -> Self {
        self.probe_target = target;
        self
    }

    /// Subscribe to [`ProxyEvent`]s (call before/while running; events sent
    /// while no receiver exists are dropped, never block).
    pub fn subscribe(&self) -> broadcast::Receiver<ProxyEvent> {
        self.events.subscribe()
    }

    /// The SOCKS5 listener's bound address once `run` has bound it.
    pub fn socks_local_addr(&self) -> Option<SocketAddr> {
        self.shared.socks_local.get().copied()
    }

    /// The HTTP listener's bound address once `run` has bound it.
    pub fn http_local_addr(&self) -> Option<SocketAddr> {
        self.shared.http_local.get().copied()
    }

    /// `(name, health)` snapshot of every link (for status surfaces).
    pub async fn health_snapshot(&self) -> Vec<(String, crate::LinkHealth)> {
        self.aggregator.snapshot().await
    }

    fn emit(&self, ev: ProxyEvent) {
        // Zero subscribers is normal; sending must never fail the server.
        let _ = self.events.send(ev);
    }

    /// Bind both listeners, spawn probers + ticker, serve until `shutdown`
    /// flips true (or its sender is dropped), then close the listeners
    /// immediately and drain in-flight connections briefly. Bind failures
    /// are the only `Err` path (e.g. port already in use).
    pub async fn run(self: Arc<Self>, shutdown: watch::Receiver<bool>) -> anyhow::Result<()> {
        let socks_listener = Self::bind_with_retry(self.socks_addr)
            .await
            .with_context(|| format!("bind socks listener {}", self.socks_addr))?;
        let http_listener = Self::bind_with_retry(self.http_addr)
            .await
            .with_context(|| format!("bind http listener {}", self.http_addr))?;
        let socks_local = socks_listener.local_addr()?;
        let http_local = http_listener.local_addr()?;
        let _ = self.shared.socks_local.set(socks_local);
        let _ = self.shared.http_local.set(http_local);
        tracing::info!(
            socks = %socks_local,
            http = %http_local,
            links = self.aggregator.len(),
            "mt-net proxy server started"
        );
        self.emit(ProxyEvent::Started);

        let mut background: Vec<JoinHandle<()>> = Vec::new();
        for idx in 0..self.aggregator.len() {
            background.push(tokio::spawn(prober_loop(
                Arc::clone(&self.aggregator),
                idx,
                self.probe_target.clone(),
                self.probe_interval,
                shutdown.clone(),
                self.events.clone(),
            )));
        }
        background.push(tokio::spawn(tick_loop(
            Arc::clone(&self.shared),
            Arc::clone(&self.aggregator),
            self.qos.clone(),
            self.events.clone(),
            shutdown.clone(),
        )));

        let socks_task = tokio::spawn(accept_loop(
            Arc::clone(&self),
            socks_listener,
            InboundKind::Socks,
        ));
        let http_task = tokio::spawn(accept_loop(
            Arc::clone(&self),
            http_listener,
            InboundKind::Http,
        ));

        let mut shutdown = shutdown;
        wait_for_shutdown(&mut shutdown).await;

        // Abort accept loops first: their listeners drop, so the ports
        // close immediately (the "prompt listener shutdown" guarantee).
        socks_task.abort();
        http_task.abort();
        for t in &background {
            t.abort();
        }
        tracing::debug!(
            active = self.shared.active.load(Ordering::SeqCst),
            "shutdown: listeners closed; draining connections"
        );
        let drained = timeout(DRAIN_GRACE, self.wait_idle()).await.is_ok();
        if !drained {
            // S21 P0 fix: force-close whatever the grace period could not
            // drain. Every lingering task pins its accepted socket — whose
            // LOCAL endpoint sits on a listener port — and would keep the
            // next `run` from re-binding ("tunnel dies until restart").
            // Aborting drops the sockets (RST/FIN at the kernel); the bind
            // retry below covers the microscopic teardown race.
            let forced = self.abort_lingering_conns();
            tracing::info!(
                forced,
                "shutdown: drain grace expired — force-closed lingering connections"
            );
        }
        tracing::info!("mt-net proxy server stopped");
        self.emit(ProxyEvent::Stopped);
        Ok(())
    }

    /// Abort every tracked in-flight connection task; returns how many
    /// were still running (aborting a finished task is a documented
    /// no-op). Completed connections leave dead handles behind; the
    /// push-side pruning keeps the list bounded.
    fn abort_lingering_conns(&self) -> usize {
        let mut conns = self.shared.conns.lock().unwrap_or_else(|p| p.into_inner());
        let mut forced = 0;
        conns.retain(|h| {
            if h.is_finished() {
                false
            } else {
                h.abort();
                forced += 1;
                false
            }
        });
        forced
    }

    /// Register a freshly spawned connection task for shutdown tracking.
    fn track_conn(&self, handle: &tokio::task::JoinHandle<()>) {
        let mut conns = self.shared.conns.lock().unwrap_or_else(|p| p.into_inner());
        if conns.len() >= CONN_TRACK_PRUNE {
            conns.retain(|h| !h.is_finished());
        }
        conns.push(handle.abort_handle());
    }

    /// Bind a listener, retrying briefly on failure (S21 P0 fix — see
    /// [`BIND_RETRY_BUDGET`]).
    async fn bind_with_retry(addr: SocketAddr) -> std::io::Result<TcpListener> {
        let deadline = tokio::time::Instant::now() + BIND_RETRY_BUDGET;
        let mut attempt = 0u32;
        loop {
            match TcpListener::bind(addr).await {
                Ok(l) => {
                    if attempt > 0 {
                        tracing::info!(%addr, attempts = attempt + 1,
                            "listener bound after retries (lingering sockets drained)");
                    }
                    return Ok(l);
                }
                Err(e) if tokio::time::Instant::now() < deadline => {
                    attempt += 1;
                    tracing::debug!(%addr, attempt, "bind retrying after {e}");
                    tokio::time::sleep(BIND_RETRY_INTERVAL).await;
                }
                Err(e) => {
                    if is_addr_in_use(&e) {
                        // Incident C: surface the port owner (best-effort,
                        // read-only) so a 10048 is diagnosable without
                        // guessing. Never terminates the holder.
                        #[cfg(windows)]
                        let hint = in_use_owner_hint(addr).await;
                        #[cfg(not(windows))]
                        let hint: Option<String> = None;
                        let msg = match hint {
                            Some(h) => format!("{e} — {h}"),
                            None => format!(
                                "{e} (port {} already in use by another process — \
                                 not terminated automatically)",
                                addr.port()
                            ),
                        };
                        return Err(std::io::Error::new(e.kind(), msg));
                    }
                    return Err(e);
                }
            }
        }
    }

    async fn wait_idle(&self) {
        loop {
            if self.shared.active.load(Ordering::SeqCst) == 0 {
                return;
            }
            // Register interest BEFORE re-checking to close the race with a
            // concurrent decrement (tokio Notify registers on first poll).
            let notified = self.shared.idle.notified();
            tokio::pin!(notified);
            let _ = notified.as_mut().enable();
            if self.shared.active.load(Ordering::SeqCst) == 0 {
                return;
            }
            notified.await;
        }
    }

    /// Pick a link (or go direct) and connect. `Err` carries the SOCKS5 REP
    /// code to report (the HTTP side maps any failure to 502). Reject is
    /// handled by the callers before this point. On the Proxy path the
    /// third tuple element is the link's aggregator index (S11 load
    /// accounting: the tunnel bumps that link's byte counter and closes
    /// its connection slot at the end).
    async fn establish(
        &self,
        action: Action,
        target: &TargetAddr,
    ) -> Result<(ProxyStream, String, Option<usize>), u8> {
        match action {
            Action::Reject => Err(rep::GENERAL_FAILURE), // defensive; callers reject earlier
            Action::Direct => match self.direct.connect(target).await {
                Ok(s) => Ok((s, self.direct.name().to_string(), None)),
                Err(e) => {
                    tracing::warn!(target = %target, "direct connect failed: {e:#}");
                    Err(socks5::rep_for_error(&e))
                }
            },
            Action::Proxy => {
                let Some((idx, link)) = self.aggregator.pick_link(self.policy, None).await else {
                    tracing::warn!(
                        target = %target,
                        "no candidate link available — failing this connection (listeners keep serving)"
                    );
                    return Err(rep::GENERAL_FAILURE);
                };
                match link.connect(target).await {
                    Ok(s) => {
                        self.aggregator.record_result(idx, true, None).await;
                        self.aggregator.record_conn_open(idx).await;
                        Ok((s, link.name().to_string(), Some(idx)))
                    }
                    Err(first) => {
                        // ONE transparent retry on a DIFFERENT link (see
                        // module docs for the "before any byte flows"
                        // reasoning).
                        tracing::warn!(
                            link = link.name(),
                            target = %target,
                            "connect failed ({first:#}) — one transparent retry on a different link"
                        );
                        self.aggregator.record_result(idx, false, None).await;
                        match self.aggregator.pick_link(self.policy, Some(idx)).await {
                            Some((idx2, link2)) => match link2.connect(target).await {
                                Ok(s) => {
                                    tracing::info!(
                                        link = link2.name(),
                                        target = %target,
                                        "retry after first-link failure succeeded"
                                    );
                                    self.aggregator.record_result(idx2, true, None).await;
                                    self.aggregator.record_conn_open(idx2).await;
                                    Ok((s, link2.name().to_string(), Some(idx2)))
                                }
                                Err(second) => {
                                    self.aggregator.record_result(idx2, false, None).await;
                                    tracing::warn!(
                                        link = link2.name(),
                                        target = %target,
                                        "retry also failed: {second:#}"
                                    );
                                    Err(socks5::rep_for_error(&second))
                                }
                            },
                            None => Err(rep::GENERAL_FAILURE),
                        }
                    }
                }
            }
        }
    }

    async fn handle_socks(&self, mut stream: TcpStream, peer: SocketAddr) {
        let target =
            match socks5::server_handshake(&mut stream, socks5::SERVER_HANDSHAKE_TIMEOUT).await {
                Ok(t) => t,
                Err(e) => {
                    tracing::trace!(%peer, "socks5 handshake failed: {e}");
                    // The handshake already answered on the wire (or the
                    // peer vanished); close without the RST risk (Windows).
                    graceful_close(&mut stream).await;
                    return;
                }
            };
        let action = self.router.route(&target);
        if action == Action::Reject {
            tracing::debug!(%peer, target = %target, "reject rule hit (socks5)");
            let _ = socks5::send_error_reply(&mut stream, rep::NOT_ALLOWED).await;
            graceful_close(&mut stream).await;
            return;
        }
        match self.establish(action, &target).await {
            Ok((upstream, link, link_idx)) => {
                if socks5::send_success_reply(&mut stream).await.is_err() {
                    if let Some(idx) = link_idx {
                        self.aggregator.record_conn_close(idx).await;
                    }
                    return;
                }
                self.emit(ProxyEvent::ConnOpened {
                    target: target.to_string(),
                    link: link.clone(),
                });
                self.tunnel(stream, upstream, &target, &link, link_idx, Vec::new())
                    .await;
            }
            Err(rep_code) => {
                let _ = socks5::send_error_reply(&mut stream, rep_code).await;
                graceful_close(&mut stream).await;
            }
        }
    }

    async fn handle_http(&self, mut stream: TcpStream, peer: SocketAddr) {
        let parsed = match http::read_request(&mut stream).await {
            Ok(p) => p,
            Err(e) => {
                tracing::trace!(%peer, "http request failed: {e}");
                // 431/400 (or a vanished peer): the response was already
                // written by read_request; deliver it without the RST risk.
                graceful_close(&mut stream).await;
                return;
            }
        };
        let action = self.router.route(&parsed.target);
        if action == Action::Reject {
            tracing::debug!(%peer, target = %parsed.target, "reject rule hit (http)");
            let _ = http::write_simple(&mut stream, http::RESP_403).await;
            graceful_close(&mut stream).await;
            return;
        }
        match self.establish(action, &parsed.target).await {
            Ok((mut upstream, link, link_idx)) => {
                if parsed.is_connect {
                    if http::write_simple(&mut stream, http::RESP_OK_CONNECT)
                        .await
                        .is_err()
                    {
                        if let Some(idx) = link_idx {
                            self.aggregator.record_conn_close(idx).await;
                        }
                        return;
                    }
                } else {
                    let Some(forward) = parsed.forward else {
                        if let Some(idx) = link_idx {
                            self.aggregator.record_conn_close(idx).await;
                        }
                        return;
                    };
                    if upstream.write_all(&forward).await.is_err() {
                        tracing::trace!(%peer, "upstream closed while forwarding request head");
                        if let Some(idx) = link_idx {
                            self.aggregator.record_conn_close(idx).await;
                        }
                        return;
                    }
                }
                self.emit(ProxyEvent::ConnOpened {
                    target: parsed.target.to_string(),
                    link: link.clone(),
                });
                self.tunnel(
                    stream,
                    upstream,
                    &parsed.target,
                    &link,
                    link_idx,
                    parsed.tunnel_prefix,
                )
                .await;
            }
            Err(_) => {
                let _ = http::write_simple(&mut stream, http::RESP_502).await;
                graceful_close(&mut stream).await;
            }
        }
    }

    /// Bidirectional copy with byte counters + `ConnClosed` event (see
    /// module docs for the pump semantics). `link_idx` (Proxy path only)
    /// routes every pumped byte into that link's aggregator counter and
    /// closes the link's connection slot when the tunnel ends (S11).
    async fn tunnel(
        &self,
        client: TcpStream,
        upstream: ProxyStream,
        target: &TargetAddr,
        link: &str,
        link_idx: Option<usize>,
        prefix_up: Vec<u8>,
    ) {
        let started = Instant::now();
        let up_count = Arc::new(AtomicU64::new(0));
        let down_count = Arc::new(AtomicU64::new(0));
        // S11: the per-link counter (up+down combined) the pumps bump.
        let link_counter = link_idx.and_then(|i| self.aggregator.link_bytes(i));
        // S21 (feature o): flows group by TARGET for fair sharing — one
        // application = one group regardless of how many connections it
        // opens. Registered/unregistered around the pump lifetime so the
        // ticker's contention math counts live groups only.
        let group = target.to_string();
        let qos = self.qos.as_ref().map(|q| {
            q.register(&group);
            (Arc::clone(q), group.clone())
        });
        let (client_rd, client_wr) = tokio::io::split(client);
        let (up_rd, up_wr) = tokio::io::split(upstream);
        let pump_up = tokio::spawn(pump(
            client_rd,
            up_wr,
            prefix_up,
            Arc::clone(&up_count),
            Arc::clone(&self.shared.up_total),
            link_counter.clone(),
            qos.clone(),
        ));
        let pump_down = tokio::spawn(pump(
            up_rd,
            client_wr,
            Vec::new(),
            Arc::clone(&down_count),
            Arc::clone(&self.shared.down_total),
            link_counter,
            qos,
        ));
        // S21 P0 fix: the pumps are DETACHED children of this task — if a
        // shutdown force-close aborts THIS task, dropping their JoinHandles
        // would leave them running and keep the socket halves (and the
        // listener-port local endpoint) open forever. Abort them when this
        // future dies, whichever way it dies (drop of the guard runs on the
        // normal path too — aborting a finished task is a no-op).
        let pumps_guard = AbortPumpsOnDrop(vec![pump_up.abort_handle(), pump_down.abort_handle()]);
        let (ra, rb) = join_pumps(pump_up, pump_down).await;
        drop(pumps_guard);
        for r in [&ra, &rb] {
            if let Err(e) = r {
                tracing::trace!(target = %target, link, "tunnel half ended: {e}");
            }
        }
        let up = up_count.load(Ordering::Relaxed);
        let down = down_count.load(Ordering::Relaxed);
        if let Some(q) = &self.qos {
            q.unregister(&group);
        }
        let dur_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
        tracing::debug!(target = %target, link, up, down, dur_ms, "connection closed");
        if let Some(idx) = link_idx {
            self.aggregator.record_conn_close(idx).await;
        }
        self.emit(ProxyEvent::ConnClosed {
            link: link.to_string(),
            up,
            down,
            dur_ms,
        });
    }
}

/// One direction of the tunnel: read → write loop with live counters.
/// A clean EOF (0 bytes) shuts down the write half (TCP FIN) and returns
/// Ok; the other direction keeps running until ITS EOF (or abort, on
/// error).
async fn pump<R, W>(
    mut rd: R,
    mut wr: W,
    prefix: Vec<u8>,
    conn: Arc<AtomicU64>,
    global: Arc<AtomicU64>,
    per_link: Option<Arc<AtomicU64>>,
    qos: Option<(Arc<QosScheduler>, String)>,
) -> std::io::Result<()>
where
    R: tokio::io::AsyncRead + Unpin + Send + 'static,
    W: tokio::io::AsyncWrite + Unpin + Send + 'static,
{
    if !prefix.is_empty() {
        wr.write_all(&prefix).await?;
        bump(&conn, &global, per_link.as_deref(), prefix.len() as u64);
    }
    let mut buf = vec![0u8; PUMP_BUF];
    loop {
        // S21 (feature o): the fair-share gate — blocks this pump until
        // the flow's target group has budget for one read. Cheap when
        // shaping is off or uncontended (one atomic load + map lookup).
        if let Some((sched, group)) = &qos {
            sched.acquire(group, PUMP_BUF as u64).await;
        }
        let n = rd.read(&mut buf).await?;
        if n == 0 {
            let _ = wr.shutdown().await;
            return Ok(());
        }
        wr.write_all(&buf[..n]).await?;
        bump(&conn, &global, per_link.as_deref(), n as u64);
    }
}

fn bump(conn: &AtomicU64, global: &AtomicU64, per_link: Option<&AtomicU64>, n: u64) {
    conn.fetch_add(n, Ordering::Relaxed);
    global.fetch_add(n, Ordering::Relaxed);
    if let Some(link) = per_link {
        link.fetch_add(n, Ordering::Relaxed);
    }
}

/// S21 P0 fix: abort the tunnel's pump tasks when the owning connection
/// task dies (see the `pumps_guard` in [`ProxyServer::tunnel`]).
struct AbortPumpsOnDrop(Vec<tokio::task::AbortHandle>);

impl Drop for AbortPumpsOnDrop {
    fn drop(&mut self) {
        for h in &self.0 {
            h.abort();
        }
    }
}

/// Await both pumps: when the first one finishes with an ERROR, abort the
/// other; a clean first finish keeps the other relaying until its own EOF.
async fn join_pumps(
    a: JoinHandle<std::io::Result<()>>,
    b: JoinHandle<std::io::Result<()>>,
) -> (std::io::Result<()>, std::io::Result<()>) {
    use futures::future::Either;
    let (first, other) = match futures::future::select(a, b).await {
        Either::Left((ra, rest)) => (ra, rest),
        Either::Right((rb, rest)) => (rb, rest),
    };
    let first_failed = matches!(first, Err(_) | Ok(Err(_)));
    if first_failed {
        other.abort();
    }
    let first =
        first.unwrap_or_else(|e| Err(std::io::Error::other(format!("pump task panicked: {e}"))));
    let second = match other.await {
        Ok(r) => r,
        Err(e) => Err(std::io::Error::other(format!("pump task aborted: {e}"))),
    };
    (first, second)
}

async fn accept_loop(server: Arc<ProxyServer>, listener: TcpListener, kind: InboundKind) {
    // E69: per-listener connection limit (0 = unlimited). Acquired
    // before spawning the connection task so excess connections are
    // closed immediately at TCP level, not queued in an unbounded
    // application buffer.
    let sem = if server.max_conns > 0 {
        Some(Arc::new(Semaphore::new(server.max_conns as usize)))
    } else {
        None
    };
    loop {
        match listener.accept().await {
            Ok((stream, peer)) => {
                // E69: acquire the per-listener connection permit before
                // spawning the task (None = unlimited). Excess connections
                // are closed immediately (stream dropped at scope end via
                // `continue`) rather than queued in an unbounded wait.
                let permit = match &sem {
                    Some(sem) => match sem.clone().try_acquire_owned() {
                        Ok(p) => Some(p),
                        Err(_) => {
                            tracing::debug!("max_conns reached; closing excess connection");
                            continue;
                        }
                    },
                    None => None,
                };
                let _ = stream.set_nodelay(true); // interactive proxy traffic
                server.shared.active.fetch_add(1, Ordering::SeqCst);
                let s2 = Arc::clone(&server);
                let handle = tokio::spawn(async move {
                    // E69: hold the permit for the connection's lifetime;
                    // it returns to the semaphore on drop.
                    let _permit = permit;
                    match kind {
                        InboundKind::Socks => s2.handle_socks(stream, peer).await,
                        InboundKind::Http => s2.handle_http(stream, peer).await,
                    }
                    if s2.shared.active.fetch_sub(1, Ordering::SeqCst) == 1 {
                        s2.shared.idle.notify_waiters();
                    }
                });
                // S21 P0 fix: track the task so a later shutdown can force-
                // close it (its socket holds a listener-port local endpoint).
                server.track_conn(&handle);
            }
            Err(e) => {
                // Never unwrap-panic a listener (fail-open): log, breathe,
                // keep accepting.
                tracing::warn!("accept failed ({e}); retrying in {ACCEPT_RETRY:?}");
                tokio::time::sleep(ACCEPT_RETRY).await;
            }
        }
    }
}

/// 1 s throughput ticker: bytes/s over the preceding window (see docs).
/// Also advances the per-link LOAD estimates (S11) on the same cadence —
/// the `Balanced` / `Priority` pickers read them one tick later.
async fn tick_loop(
    shared: Arc<Shared>,
    aggregator: Arc<Aggregator>,
    qos: Option<Arc<QosScheduler>>,
    events: broadcast::Sender<ProxyEvent>,
    mut shutdown: watch::Receiver<bool>,
) {
    let mut ticker = tokio::time::interval(TICK_INTERVAL);
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    ticker.tick().await; // consume the immediate first tick
    let (mut last_up, mut last_down) = (0u64, 0u64);
    let mut last_tick = Instant::now();
    loop {
        tokio::select! {
            _ = ticker.tick() => {}
            _ = wait_for_shutdown(&mut shutdown) => break,
        }
        let now = Instant::now();
        let dt = now - last_tick;
        last_tick = now;
        let up = shared.up_total.load(Ordering::Relaxed);
        let down = shared.down_total.load(Ordering::Relaxed);
        let up_bps = up.saturating_sub(last_up);
        let down_bps = down.saturating_sub(last_down);
        let ev = ProxyEvent::Tick { up_bps, down_bps };
        last_up = up;
        last_down = down;
        aggregator.tick_loads(dt).await;
        // S21 (feature o): the fair-share refill runs on the same 1 s
        // cadence, off the measured aggregate (no extra sampling).
        if let Some(q) = &qos {
            q.tick(up_bps, down_bps);
        }
        let _ = events.send(ev);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{wait_for_addr, FakeOutbound};
    use crate::{Action, Host, Rule, RuleMatcher};
    use std::time::Duration;

    // ---------- helpers ----------

    struct TestServer {
        server: Arc<ProxyServer>,
        shutdown_tx: watch::Sender<bool>,
        events: broadcast::Receiver<ProxyEvent>,
        run: tokio::task::JoinHandle<anyhow::Result<()>>,
    }

    async fn start(links: Vec<Arc<dyn Outbound>>, router: Router) -> TestServer {
        start_with_probe_interval(links, router, DEFAULT_PROBE_INTERVAL).await
    }

    /// [`start`] with a custom background probe interval (tests that need
    /// repeated `LinkHealth` events inside a short observation window).
    async fn start_with_probe_interval(
        links: Vec<Arc<dyn Outbound>>,
        router: Router,
        probe_interval: Duration,
    ) -> TestServer {
        let server = Arc::new(
            ProxyServer::new(
                "127.0.0.1:0".parse().unwrap(),
                "127.0.0.1:0".parse().unwrap(),
                links,
                router,
                MergePolicy::Failover,
            )
            .with_probe_interval(probe_interval),
        );
        let events = server.subscribe();
        let (shutdown_tx, shutdown_rx) = watch::channel(false);
        let run = tokio::spawn(Arc::clone(&server).run(shutdown_rx));
        wait_for_addr(|| server.socks_local_addr()).await;
        wait_for_addr(|| server.http_local_addr()).await;
        TestServer {
            server,
            shutdown_tx,
            events,
            run,
        }
    }

    /// E69: [`start`] with a per-listener connection cap.
    async fn start_with_max_conns(
        links: Vec<Arc<dyn Outbound>>,
        router: Router,
        max_conns: u32,
    ) -> TestServer {
        let server = Arc::new(
            ProxyServer::new(
                "127.0.0.1:0".parse().unwrap(),
                "127.0.0.1:0".parse().unwrap(),
                links,
                router,
                MergePolicy::Failover,
            )
            .with_max_conns(max_conns),
        );
        let events = server.subscribe();
        let (shutdown_tx, shutdown_rx) = watch::channel(false);
        let run = tokio::spawn(Arc::clone(&server).run(shutdown_rx));
        wait_for_addr(|| server.socks_local_addr()).await;
        wait_for_addr(|| server.http_local_addr()).await;
        TestServer {
            server,
            shutdown_tx,
            events,
            run,
        }
    }

    async fn wait_event(
        rx: &mut broadcast::Receiver<ProxyEvent>,
        dur: Duration,
        pred: impl Fn(&ProxyEvent) -> bool,
    ) -> ProxyEvent {
        let deadline = Instant::now() + dur;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            assert!(!left.is_zero(), "expected event not observed in time");
            match tokio::time::timeout(left, rx.recv()).await {
                Ok(Ok(ev)) if pred(&ev) => return ev,
                Ok(Ok(_)) => continue,
                Ok(Err(broadcast::error::RecvError::Lagged(_))) => continue,
                Ok(Err(e)) => panic!("event channel closed: {e}"),
                Err(_) => panic!("timed out waiting for expected event"),
            }
        }
    }

    async fn read_response_head(stream: &mut TcpStream) -> (String, Vec<u8>) {
        let mut buf = Vec::new();
        let mut chunk = [0u8; 512];
        loop {
            let n = stream.read(&mut chunk).await.expect("read response");
            assert!(n > 0, "peer closed before a response head arrived");
            buf.extend_from_slice(&chunk[..n]);
            if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                // Bytes past the head are already consumed into `buf`; a
                // peer that pipelines head+body in one segment would lose
                // them if discarded, so hand them back to the caller.
                let head = String::from_utf8_lossy(&buf[..pos + 4]).into_owned();
                let extra = buf[pos + 4..].to_vec();
                return (head, extra);
            }
        }
    }

    // ---------- SOCKS5 inbound E2E (client↔server↔echo, contract) ----------

    #[tokio::test]
    async fn socks_link_e2e_emits_lifecycle_events() {
        let echo = crate::test_support::spawn_echo().await;
        let links: Vec<Arc<dyn Outbound>> = vec![Arc::new(FakeOutbound::echo("link-a", echo))];
        // Short probe interval: the prober's FIRST (immediate) tick emits a
        // LinkHealth event that the ConnOpened/ConnClosed waits below will
        // consume along the way; waiting for a FRESH LinkHealth therefore
        // needs a follow-up probe inside the observation window.
        let mut ts =
            start_with_probe_interval(links, Router::new(Vec::new()), Duration::from_millis(250))
                .await;
        let socks_addr = ts.server.socks_local_addr().unwrap();
        let target = TargetAddr {
            host: Host::Ip(echo.ip()),
            port: echo.port(),
        };
        let cli = socks5::Socks5Outbound::new(socks_addr);
        let mut s = tokio::time::timeout(Duration::from_secs(3), cli.connect(&target))
            .await
            .expect("connect in time")
            .expect("socks tunnel established");
        use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
        s.write_all(b"ping").await.unwrap();
        let mut buf = [0u8; 4];
        s.read_exact(&mut buf).await.unwrap();
        assert_eq!(&buf, b"ping");
        drop(s);

        let opened = wait_event(
            &mut ts.events,
            Duration::from_secs(2),
            |e| matches!(e, ProxyEvent::ConnOpened { link, .. } if link == "link-a"),
        )
        .await;
        match opened {
            ProxyEvent::ConnOpened { target: t, link } => {
                assert_eq!(t, target.to_string());
                assert_eq!(link, "link-a");
            }
            other => panic!("unexpected: {other:?}"),
        }
        let closed = wait_event(
            &mut ts.events,
            Duration::from_secs(2),
            |e| matches!(e, ProxyEvent::ConnClosed { link, .. } if link == "link-a"),
        )
        .await;
        match closed {
            ProxyEvent::ConnClosed {
                up, down, dur_ms, ..
            } => {
                assert_eq!(up, 4, "4 'ping' bytes upstream");
                assert_eq!(down, 4, "4 echoed bytes downstream");
                assert!(dur_ms <= 10_000);
            }
            other => panic!("unexpected: {other:?}"),
        }
        // The prober reports health for the link on every tick (the first
        // one may already have been consumed by the waits above, so this
        // matches the NEXT tick — the 250 ms interval guarantees one).
        wait_event(&mut ts.events, Duration::from_secs(2), |e| {
            matches!(e, ProxyEvent::LinkHealth { link, health } if link == "link-a" && health.ok)
        })
        .await;

        // Graceful shutdown: Stopped is emitted and run() returns Ok.
        ts.shutdown_tx.send(true).unwrap();
        wait_event(&mut ts.events, Duration::from_secs(2), |e| {
            matches!(e, ProxyEvent::Stopped)
        })
        .await;
        tokio::time::timeout(Duration::from_secs(2), ts.run)
            .await
            .expect("run() returns promptly after shutdown")
            .expect("join")
            .expect("run ok");
    }

    /// S21 P0 regression (mt-net level): a connection held open across
    /// shutdown (browser keep-alive) is FORCE-closed at the end of the
    /// drain grace — the client sees EOF, and the listener address is
    /// immediately re-bindable (the Windows reconnect failure mode:
    /// `WSAEADDRINUSE` over a lingering established socket).
    #[tokio::test]
    async fn shutdown_force_closes_lingering_connections_and_frees_the_port() {
        use tokio::io::AsyncReadExt as _;
        let echo = crate::test_support::spawn_echo().await;
        let links: Vec<Arc<dyn Outbound>> = vec![Arc::new(FakeOutbound::echo("link-a", echo))];
        let ts = start(links, Router::new(Vec::new())).await;
        let socks_addr = ts.server.socks_local_addr().unwrap();
        let target = TargetAddr {
            host: Host::Ip(echo.ip()),
            port: echo.port(),
        };
        let cli = socks5::Socks5Outbound::new(socks_addr);
        let mut held = tokio::time::timeout(Duration::from_secs(3), cli.connect(&target))
            .await
            .expect("connect in time")
            .expect("socks tunnel established");
        // No traffic, no close: the idle keep-alive the drain cannot reap.
        // Flip shutdown WITHOUT holding the TestServer (its run handle is
        // owned by this scope; the server Arc lives in the pumps).
        ts.shutdown_tx.send(true).unwrap();
        let started = Instant::now();
        tokio::time::timeout(Duration::from_secs(DRAIN_GRACE.as_secs() + 2), ts.run)
            .await
            .expect("run() returns after grace + force-close")
            .expect("join")
            .expect("run ok");

        // The lingering connection was force-closed: EOF within 2 s.
        let mut buf = [0u8; 8];
        let eof = tokio::time::timeout(Duration::from_secs(2), held.read(&mut buf)).await;
        assert!(
            matches!(eof, Ok(Ok(0)) | Ok(Err(_))),
            "held connection must be force-closed at shutdown"
        );
        // The port is free again immediately (bind retry absorbs the
        // teardown race; on Windows this is the reconnect fix).
        let rebound = tokio::time::timeout(Duration::from_secs(3), async move {
            let deadline = Instant::now() + Duration::from_secs(2);
            loop {
                match TcpListener::bind(socks_addr).await {
                    Ok(l) => break Ok(l),
                    Err(_e) if Instant::now() < deadline => {
                        tokio::time::sleep(Duration::from_millis(100)).await;
                    }
                    Err(e) => break Err(e),
                }
            }
        })
        .await
        .expect("rebind attempt in time")
        .expect("listener address is re-bindable after force-close");
        drop(rebound);
        let _ = started;
    }

    /// Incident C: a genuine port conflict surfaces the port + a
    /// best-effort owner hint (Windows) and does NOT terminate the holder.
    #[tokio::test]
    async fn bind_conflict_names_port_and_owner_without_terminating() {
        let held = std::net::TcpListener::bind("127.0.0.1:0").expect("bind held socks");
        let socks_addr = held.local_addr().expect("held socks addr");
        let http_free = std::net::TcpListener::bind("127.0.0.1:0").expect("bind free http");
        let http_addr = http_free.local_addr().expect("free http addr");
        drop(http_free); // release; the server binds socks first (held) and fails before http
        let echo = crate::test_support::spawn_echo().await;
        let links: Vec<Arc<dyn Outbound>> = vec![Arc::new(FakeOutbound::echo("link-a", echo))];
        let server = Arc::new(ProxyServer::new(
            socks_addr,
            http_addr,
            links,
            Router::new(Vec::new()),
            MergePolicy::Failover,
        ));
        let (_tx, rx) = watch::channel(false);
        let err = tokio::time::timeout(Duration::from_secs(20), Arc::clone(&server).run(rx))
            .await
            .expect("run returns within the bind budget")
            .expect_err("expected the held SOCKS port to fail the bind");
        let msg = format!("{err:#}");
        assert!(
            msg.contains(&socks_addr.port().to_string()),
            "error should name the conflicting port: {msg}"
        );
        #[cfg(windows)]
        assert!(
            msg.contains("PID"),
            "windows error should include the best-effort owner hint: {msg}"
        );
        // The holder is untouched (never terminated) and still listening.
        assert!(
            std::net::TcpStream::connect(socks_addr).is_ok(),
            "the holder process must still be alive/listening"
        );
        drop(held);
    }

    /// E77/Workstream-E: the owner hint must name a row that actually
    /// CONFLICTS with the target, not the first same-port row. Regression
    /// for the reproduced misattribution (IPv4 loopback row returned for a
    /// LAN-IP target). Pure parsing — no real sockets needed.
    #[cfg(windows)]
    #[test]
    fn netstat_owner_pid_picks_conflicting_row_not_first_same_port() {
        // target 172.30.0.1:10697 (holder PID 3956); an IPv4 loopback row
        // for the same port (PID 34676) appears FIRST and does NOT conflict.
        let out = "  TCP    127.0.0.1:10697    0.0.0.0:0    LISTENING    34676\n  TCP    172.30.0.1:10697    0.0.0.0:0    LISTENING    3956\n";
        let t: SocketAddr = "172.30.0.1:10697".parse().unwrap();
        assert_eq!(
            netstat_owner_pid(out, t),
            Some(3956),
            "must pick the conflicting 172.30.0.1 row, not the first same-port row"
        );
    }

    /// E77/Workstream-E: family-aware — an IPv6 target must not be matched
    /// to an IPv4 wildcard row on the same port (audit case 2).
    #[cfg(windows)]
    #[test]
    fn netstat_owner_pid_is_family_aware_no_cross_family() {
        // target [::1]:10702 (holder PID 30416); rows are IPv4 wildcard 0.0.0.0
        // (PID 5124, first) then IPv6 [::1] (PID 30416). Must return 30416.
        let out = "  TCP    0.0.0.0:10702    0.0.0.0:0    LISTENING    5124\n  TCP    [::1]:10702    [::]:0    LISTENING    30416\n";
        let t: SocketAddr = "[::1]:10702".parse().unwrap();
        assert_eq!(
            netstat_owner_pid(out, t),
            Some(30416),
            "must pick the IPv6 [::1] row, not the IPv4 wildcard"
        );
    }

    /// E77/Workstream-E: no port-only fallback — a non-conflicting same-port
    /// row yields None rather than a wrong PID.
    #[cfg(windows)]
    #[test]
    fn netstat_owner_pid_no_conflict_returns_none() {
        let out = "  TCP    127.0.0.1:10800    0.0.0.0:0    LISTENING    111\n";
        let t: SocketAddr = "[::1]:10800".parse().unwrap();
        assert_eq!(
            netstat_owner_pid(out, t),
            None,
            "IPv4 row must not satisfy an IPv6 target"
        );
    }

    /// E77/Workstream-E: wildcard target and wildcard cover both resolve.
    #[cfg(windows)]
    #[test]
    fn netstat_owner_pid_wildcard_target_and_cover() {
        // wildcard target 0.0.0.0:P conflicts with a specific IPv4 row
        let out = "  TCP    127.0.0.1:10900    0.0.0.0:0    LISTENING    222\n";
        let t: SocketAddr = "0.0.0.0:10900".parse().unwrap();
        assert_eq!(netstat_owner_pid(out, t), Some(222));
        // specific target covered by a 0.0.0.0 wildcard row
        let out2 = "  TCP    0.0.0.0:10901    0.0.0.0:0    LISTENING    333\n";
        let t2: SocketAddr = "127.0.0.1:10901".parse().unwrap();
        assert_eq!(netstat_owner_pid(out2, t2), Some(333));
    }

    /// E77/Workstream-E: non-LISTENING and malformed rows are skipped.
    #[cfg(windows)]
    #[test]
    fn netstat_owner_pid_skips_non_listening_and_malformed() {
        let out = "  TCP    127.0.0.1:11000    0.0.0.0:0    TIME_WAIT    444\n  garbage line without enough columns\n  TCP    127.0.0.1:11001    0.0.0.0:0    LISTENING    555\n";
        let t: SocketAddr = "127.0.0.1:11001".parse().unwrap();
        assert_eq!(netstat_owner_pid(out, t), Some(555));
    }

    /// Incident C: partial init — when the SECOND listener (http) conflicts,
    /// the first (socks) listener is released when the run fails (rollback),
    /// and the error names the http port + owner.
    #[tokio::test]
    async fn partial_init_releases_first_listener_on_second_bind_failure() {
        let http_held = std::net::TcpListener::bind("127.0.0.1:0").expect("bind held http");
        let http_addr = http_held.local_addr().expect("held http addr");
        let socks_free = std::net::TcpListener::bind("127.0.0.1:0").expect("bind free socks");
        let socks_addr = socks_free.local_addr().expect("free socks addr");
        drop(socks_free); // release; the server binds socks (free) first, then http (held)
        let echo = crate::test_support::spawn_echo().await;
        let links: Vec<Arc<dyn Outbound>> = vec![Arc::new(FakeOutbound::echo("link-a", echo))];
        let server = Arc::new(ProxyServer::new(
            socks_addr,
            http_addr,
            links,
            Router::new(Vec::new()),
            MergePolicy::Failover,
        ));
        let (_tx, rx) = watch::channel(false);
        let err = tokio::time::timeout(Duration::from_secs(20), Arc::clone(&server).run(rx))
            .await
            .expect("run returns within the bind budget")
            .expect_err("expected the held HTTP port to fail after socks bound");
        let msg = format!("{err:#}");
        assert!(
            msg.contains(&http_addr.port().to_string()),
            "error should name the conflicting http port: {msg}"
        );
        // Rollback: the socks listener (bound first) is released → rebindable.
        let rebound = tokio::time::timeout(Duration::from_secs(5), async {
            let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
            loop {
                match TcpListener::bind(socks_addr).await {
                    Ok(l) => break Ok(l),
                    Err(_) if tokio::time::Instant::now() < deadline => {
                        tokio::time::sleep(Duration::from_millis(100)).await;
                    }
                    Err(e) => break Err(e),
                }
            }
        })
        .await
        .expect("rebind attempt in time")
        .expect("socks listener released after the failed run (partial-init rollback)");
        drop(rebound);
        drop(http_held);
    }

    // ---------- S11: load-aware scheduling E2E ----------

    /// Balanced avoids the link that is already carrying bytes, and
    /// Priority keeps filling the first link while it is not saturated —
    /// end-to-end through the real pumps + ticker (per-link counters →
    /// tick_loads → picker).
    #[tokio::test]
    async fn balanced_and_priority_route_by_live_load_e2e() {
        use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
        let echo = crate::test_support::spawn_echo().await;
        let target = TargetAddr {
            host: Host::Ip(echo.ip()),
            port: echo.port(),
        };

        let start_policy = |policy| async move {
            let links: Vec<Arc<dyn Outbound>> = vec![
                Arc::new(FakeOutbound::echo("link-a", echo)),
                Arc::new(FakeOutbound::echo("link-b", echo)),
            ];
            let server = Arc::new(ProxyServer::new(
                "127.0.0.1:0".parse().unwrap(),
                "127.0.0.1:0".parse().unwrap(),
                links,
                Router::new(Vec::new()),
                policy,
            ));
            let events = server.subscribe();
            let (shutdown_tx, shutdown_rx) = watch::channel(false);
            let run = tokio::spawn(Arc::clone(&server).run(shutdown_rx));
            wait_for_addr(|| server.socks_local_addr()).await;
            TestServer {
                server,
                shutdown_tx,
                events,
                run,
            }
        };

        // --- Balanced: conn 1 lands on link-a (idle tie → cursor); after a
        // fat flow + one ticker tick, conn 2 must land on link-b. ---
        let mut ts = start_policy(MergePolicy::Balanced).await;
        let cli = socks5::Socks5Outbound::new(ts.server.socks_local_addr().unwrap());
        let mut s1 = tokio::time::timeout(Duration::from_secs(3), cli.connect(&target))
            .await
            .expect("conn1 in time")
            .expect("conn1 established");
        // ~512 KiB through the tunnel (up + echo down) — comfortably above
        // the capacity floor once the ticker samples it.
        let chunk = vec![0x5au8; 64 * 1024];
        for _ in 0..4 {
            s1.write_all(&chunk).await.unwrap();
            let mut back = vec![0u8; chunk.len()];
            s1.read_exact(&mut back).await.unwrap();
        }
        // One real ticker tick (1 s cadence) feeds the counters into the
        // health table.
        tokio::time::sleep(Duration::from_millis(1300)).await;
        let mut s2 = tokio::time::timeout(Duration::from_secs(3), cli.connect(&target))
            .await
            .expect("conn2 in time")
            .expect("conn2 established");
        s2.write_all(b"hi").await.unwrap();
        let mut buf = [0u8; 2];
        s2.read_exact(&mut buf).await.unwrap();
        // Drain the two ConnOpened events and check their links.
        let l1 = match wait_event(&mut ts.events, Duration::from_secs(2), |e| {
            matches!(e, ProxyEvent::ConnOpened { .. })
        })
        .await
        {
            ProxyEvent::ConnOpened { link, .. } => link,
            other => panic!("unexpected: {other:?}"),
        };
        let l2 = match wait_event(&mut ts.events, Duration::from_secs(2), |e| {
            matches!(e, ProxyEvent::ConnOpened { .. })
        })
        .await
        {
            ProxyEvent::ConnOpened { link, .. } => link,
            other => panic!("unexpected: {other:?}"),
        };
        assert_eq!(l1, "link-a", "idle tie rotates from the cursor start");
        assert_eq!(
            l2, "link-b",
            "after a fat flow on link-a, Balanced must avoid it"
        );
        drop(s1);
        drop(s2);
        ts.shutdown_tx.send(true).unwrap();
        let _ = tokio::time::timeout(Duration::from_secs(2), ts.run).await;

        // --- Priority: while link-a is loaded but NOT saturated (its
        // capacity is still rising — no plateau), new connections keep
        // filling link-a. ---
        let mut ts = start_policy(MergePolicy::Priority).await;
        let cli = socks5::Socks5Outbound::new(ts.server.socks_local_addr().unwrap());
        let mut s1 = tokio::time::timeout(Duration::from_secs(3), cli.connect(&target))
            .await
            .expect("conn1 in time")
            .expect("conn1 established");
        s1.write_all(&chunk).await.unwrap();
        let mut back = vec![0u8; chunk.len()];
        s1.read_exact(&mut back).await.unwrap();
        tokio::time::sleep(Duration::from_millis(1300)).await;
        let mut s2 = tokio::time::timeout(Duration::from_secs(3), cli.connect(&target))
            .await
            .expect("conn2 in time")
            .expect("conn2 established");
        s2.write_all(b"hi").await.unwrap();
        s2.read_exact(&mut buf).await.unwrap();
        let l1 = match wait_event(&mut ts.events, Duration::from_secs(2), |e| {
            matches!(e, ProxyEvent::ConnOpened { .. })
        })
        .await
        {
            ProxyEvent::ConnOpened { link, .. } => link,
            other => panic!("unexpected: {other:?}"),
        };
        let l2 = match wait_event(&mut ts.events, Duration::from_secs(2), |e| {
            matches!(e, ProxyEvent::ConnOpened { .. })
        })
        .await
        {
            ProxyEvent::ConnOpened { link, .. } => link,
            other => panic!("unexpected: {other:?}"),
        };
        assert_eq!(l1, "link-a");
        assert_eq!(
            l2, "link-a",
            "a loaded-but-ramping link is not saturated — Priority keeps filling it"
        );
        drop(s1);
        drop(s2);
        ts.shutdown_tx.send(true).unwrap();
        let _ = tokio::time::timeout(Duration::from_secs(2), ts.run).await;
    }

    // ---------- HTTP inbound E2E (contract) ----------

    #[tokio::test]
    async fn http_connect_tunnel_e2e_echo() {
        let echo = crate::test_support::spawn_echo().await;
        let links: Vec<Arc<dyn Outbound>> = vec![Arc::new(FakeOutbound::echo("link-a", echo))];
        let ts = start(links, Router::new(Vec::new())).await;
        let http_addr = ts.server.http_local_addr().unwrap();
        let mut s = TcpStream::connect(http_addr).await.unwrap();
        s.write_all(
            format!(
                "CONNECT 127.0.0.1:{} HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n",
                echo.port()
            )
            .as_bytes(),
        )
        .await
        .unwrap();
        let (resp, _extra) = read_response_head(&mut s).await;
        assert!(resp.starts_with("HTTP/1.1 200"), "got: {resp}");
        s.write_all(b"hello").await.unwrap();
        let mut buf = [0u8; 5];
        s.read_exact(&mut buf).await.unwrap();
        assert_eq!(&buf, b"hello");
    }

    #[tokio::test]
    async fn http_absolute_form_reaches_origin_and_rewrites_head() {
        // Origin server: captures the forwarded request line, replies canned.
        let origin = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let origin_addr = origin.local_addr().unwrap();
        let (line_tx, line_rx) = tokio::sync::oneshot::channel::<String>();
        tokio::spawn(async move {
            let (mut s, _) = origin.accept().await.unwrap();
            let mut buf = Vec::new();
            let mut chunk = [0u8; 512];
            loop {
                let n = s.read(&mut chunk).await.unwrap();
                buf.extend_from_slice(&chunk[..n]);
                if buf.windows(4).any(|w| w == b"\r\n\r\n") {
                    break;
                }
            }
            let head = String::from_utf8_lossy(&buf).into_owned();
            let _ = line_tx.send(head);
            s.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok")
                .await
                .unwrap();
        });

        let links: Vec<Arc<dyn Outbound>> =
            vec![Arc::new(FakeOutbound::dial("origin-link", origin_addr))];
        let ts = start(links, Router::new(Vec::new())).await;
        let http_addr = ts.server.http_local_addr().unwrap();
        let mut s = TcpStream::connect(http_addr).await.unwrap();
        s.write_all(
            b"GET http://example.org/p?q=1 HTTP/1.1\r\nHost: example.org\r\nProxy-Authorization: Basic c3ludGhldGljOnZlY3Rvcg==\r\n\r\n",
        )
        .await
        .unwrap();
        let (resp, mut body) = read_response_head(&mut s).await;
        assert!(resp.starts_with("HTTP/1.1 200 OK"), "got: {resp}");
        // The origin writes head+body in ONE segment and closes right after
        // the reply, so the body may already sit in `body` from the head
        // read above — consume it before reading more from the socket.
        let mut chunk = [0u8; 64];
        while body.len() < 2 {
            let n = s.read(&mut chunk).await.unwrap();
            assert!(n > 0, "origin closed before the body arrived");
            body.extend_from_slice(&chunk[..n]);
        }
        assert_eq!(body.as_slice(), b"ok");

        let forwarded = line_rx.await.unwrap();
        let first_line = forwarded.lines().next().unwrap().to_string();
        assert_eq!(
            first_line, "GET /p?q=1 HTTP/1.1",
            "rewritten to origin-form"
        );
        assert!(
            !forwarded.contains("Proxy-Authorization"),
            "hop-by-hop headers must not leak upstream"
        );
    }

    #[tokio::test]
    async fn http_upstream_failure_returns_502() {
        let links: Vec<Arc<dyn Outbound>> = vec![Arc::new(FakeOutbound::connect_fail("dead"))];
        let ts = start(links, Router::new(Vec::new())).await;
        let http_addr = ts.server.http_local_addr().unwrap();
        let mut s = TcpStream::connect(http_addr).await.unwrap();
        s.write_all(b"CONNECT 93.184.216.34:443 HTTP/1.1\r\n\r\n")
            .await
            .unwrap();
        let (resp, _extra) = read_response_head(&mut s).await;
        assert!(resp.starts_with("HTTP/1.1 502"), "got: {resp}");
    }

    #[tokio::test]
    async fn http_oversized_head_gets_431() {
        let links: Vec<Arc<dyn Outbound>> = vec![Arc::new(FakeOutbound::echo(
            "link-a",
            "127.0.0.1:9".parse().unwrap(),
        ))];
        let ts = start(links, Router::new(Vec::new())).await;
        let http_addr = ts.server.http_local_addr().unwrap();
        let mut s = TcpStream::connect(http_addr).await.unwrap();
        let garbage = vec![b'x'; 40 * 1024];
        s.write_all(&garbage).await.unwrap();
        let (resp, _extra) = read_response_head(&mut s).await;
        assert!(resp.starts_with("HTTP/1.1 431"), "got: {resp}");
    }

    #[tokio::test]
    async fn http_malformed_request_gets_400() {
        let links: Vec<Arc<dyn Outbound>> = vec![];
        let ts = start(links, Router::new(Vec::new())).await;
        let http_addr = ts.server.http_local_addr().unwrap();
        let mut s = TcpStream::connect(http_addr).await.unwrap();
        s.write_all(b"NONSENSE\r\n\r\n").await.unwrap();
        let (resp, _extra) = read_response_head(&mut s).await;
        assert!(resp.starts_with("HTTP/1.1 400"), "got: {resp}");
    }

    // ---------- routing behaviors over the wire ----------

    #[tokio::test]
    async fn reject_rule_answers_socks_02_and_http_403() {
        let router = Router::new(vec![Rule {
            matcher: RuleMatcher::Any,
            action: Action::Reject,
        }]);
        let ts = start(Vec::new(), router).await;
        let socks_addr = ts.server.socks_local_addr().unwrap();

        let cli = socks5::Socks5Outbound::new(socks_addr);
        let err = cli
            .connect(&TargetAddr {
                host: Host::Domain("blocked.example".into()),
                port: 80,
            })
            .await
            .err()
            .expect("reject must fail the connect");
        let ne = err.downcast_ref::<crate::NetError>().unwrap();
        assert!(
            matches!(ne, crate::NetError::SocksStatus(0x02)),
            "expected REP 02, got: {ne}"
        );

        let http_addr = ts.server.http_local_addr().unwrap();
        let mut s = TcpStream::connect(http_addr).await.unwrap();
        s.write_all(b"CONNECT 93.184.216.34:443 HTTP/1.1\r\n\r\n")
            .await
            .unwrap();
        let (resp, _extra) = read_response_head(&mut s).await;
        assert!(resp.starts_with("HTTP/1.1 403"), "got: {resp}");
    }

    #[tokio::test]
    async fn direct_action_works_even_with_only_dead_links() {
        let echo = crate::test_support::spawn_echo().await;
        let router = Router::new(vec![Rule {
            matcher: RuleMatcher::IpCidr {
                cidr: "127.0.0.0/8".into(),
            },
            action: Action::Direct,
        }]);
        let links: Vec<Arc<dyn Outbound>> = vec![Arc::new(FakeOutbound::always_fail("dead"))];
        let mut ts = start(links, router).await;
        let socks_addr = ts.server.socks_local_addr().unwrap();
        let cli = socks5::Socks5Outbound::new(socks_addr);
        let mut s = tokio::time::timeout(
            Duration::from_secs(3),
            cli.connect(&TargetAddr {
                host: Host::Ip(echo.ip()),
                port: echo.port(),
            }),
        )
        .await
        .expect("connect in time")
        .expect("direct route must bypass dead links");
        use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
        s.write_all(b"direct").await.unwrap();
        let mut buf = [0u8; 6];
        s.read_exact(&mut buf).await.unwrap();
        assert_eq!(&buf, b"direct");
        let opened = wait_event(
            &mut ts.events,
            Duration::from_secs(2),
            |e| matches!(e, ProxyEvent::ConnOpened { link, .. } if link == "direct"),
        )
        .await;
        assert!(matches!(opened, ProxyEvent::ConnOpened { .. }));
    }

    // ---------- aggregator behaviors over the wire ----------

    #[tokio::test]
    async fn retry_on_fresh_connect_lands_on_a_different_link() {
        let echo = crate::test_support::spawn_echo().await;
        let links: Vec<Arc<dyn Outbound>> = vec![
            Arc::new(FakeOutbound::connect_fail("link-a")),
            Arc::new(FakeOutbound::echo("link-b", echo)),
        ];
        let mut ts = start(links, Router::new(Vec::new())).await;
        let socks_addr = ts.server.socks_local_addr().unwrap();
        let cli = socks5::Socks5Outbound::new(socks_addr);
        let target = TargetAddr {
            host: Host::Ip(echo.ip()),
            port: echo.port(),
        };
        let mut s = tokio::time::timeout(Duration::from_secs(3), cli.connect(&target))
            .await
            .expect("connect in time")
            .expect("retry must rescue the connection");
        use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
        s.write_all(b"rr").await.unwrap();
        let mut buf = [0u8; 2];
        s.read_exact(&mut buf).await.unwrap();
        assert_eq!(&buf, b"rr");
        // ConnOpened must name the SECOND link — proof of the retry.
        wait_event(
            &mut ts.events,
            Duration::from_secs(2),
            |e| matches!(e, ProxyEvent::ConnOpened { link, .. } if link == "link-b"),
        )
        .await;
    }

    #[tokio::test]
    async fn all_links_down_connections_error_but_listeners_keep_serving() {
        let links: Vec<Arc<dyn Outbound>> = vec![
            Arc::new(FakeOutbound::connect_fail("dead-a")),
            Arc::new(FakeOutbound::connect_fail("dead-b")),
        ];
        let ts = start(links, Router::new(Vec::new())).await;
        let socks_addr = ts.server.socks_local_addr().unwrap();
        let target = TargetAddr {
            host: Host::Domain("synthetic.test".into()),
            port: 80,
        };
        let cli = socks5::Socks5Outbound::new(socks_addr);
        let e1 = tokio::time::timeout(Duration::from_secs(3), cli.connect(&target))
            .await
            .expect("attempt 1 in time")
            .err()
            .expect("all links down → error");
        let ne1 = e1.downcast_ref::<crate::NetError>().unwrap();
        assert!(
            matches!(ne1, crate::NetError::SocksStatus(_)),
            "server must ANSWER with an error reply, not just hang up: {ne1}"
        );
        // Second attempt: still a proper error reply → listener is alive.
        let e2 = tokio::time::timeout(Duration::from_secs(3), cli.connect(&target))
            .await
            .expect("attempt 2 in time")
            .err()
            .expect("still all down");
        assert!(matches!(
            e2.downcast_ref::<crate::NetError>().unwrap(),
            crate::NetError::SocksStatus(_)
        ));
    }

    // ---------- events, tick, shutdown ----------

    #[tokio::test]
    async fn tick_reports_live_throughput() {
        let echo = crate::test_support::spawn_echo().await;
        let links: Vec<Arc<dyn Outbound>> = vec![Arc::new(FakeOutbound::echo("link-a", echo))];
        let mut ts = start(links, Router::new(Vec::new())).await;
        let socks_addr = ts.server.socks_local_addr().unwrap();
        let cli = socks5::Socks5Outbound::new(socks_addr);
        let mut s = cli
            .connect(&TargetAddr {
                host: Host::Ip(echo.ip()),
                port: echo.port(),
            })
            .await
            .unwrap();
        use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
        let payload = vec![7u8; 2048];
        let mut echoed = 0usize;
        s.write_all(&payload).await.unwrap();
        let mut buf = vec![0u8; 2048];
        while echoed < payload.len() {
            let n = s.read(&mut buf).await.unwrap();
            assert!(n > 0);
            echoed += n;
        }
        // Within the next ~3 ticks a Tick with nonzero up_bps must appear.
        let deadline = Duration::from_secs(4);
        let mut saw_nonzero = false;
        let start_at = Instant::now();
        while start_at.elapsed() < deadline {
            let left = deadline.saturating_sub(start_at.elapsed());
            if let Ok(Ok(ev)) = tokio::time::timeout(left, ts.events.recv()).await {
                if let ProxyEvent::Tick { up_bps, down_bps } = ev {
                    if up_bps > 0 && down_bps > 0 {
                        saw_nonzero = true;
                        break;
                    }
                }
            } else {
                break;
            }
        }
        assert!(saw_nonzero, "no Tick carried the transferred bytes");
    }

    #[tokio::test]
    async fn graceful_shutdown_closes_listeners_promptly() {
        let links: Vec<Arc<dyn Outbound>> = vec![];
        let ts = start(links, Router::new(Vec::new())).await;
        let socks_addr = ts.server.socks_local_addr().unwrap();
        let http_addr = ts.server.http_local_addr().unwrap();
        // Both listeners are alive pre-shutdown.
        assert!(TcpStream::connect(socks_addr).await.is_ok());
        assert!(TcpStream::connect(http_addr).await.is_ok());

        ts.shutdown_tx.send(true).unwrap();
        // run() must return promptly (no active conns → no drain wait).
        tokio::time::timeout(Duration::from_secs(2), ts.run)
            .await
            .expect("run() must return promptly after shutdown")
            .expect("join")
            .expect("run ok");
        // Listeners are closed: fresh connects to both ports are refused.
        assert!(
            TcpStream::connect(socks_addr).await.is_err(),
            "socks listener must be closed after shutdown"
        );
        assert!(
            TcpStream::connect(http_addr).await.is_err(),
            "http listener must be closed after shutdown"
        );
    }

    // ---------- E69: listener max_conns ----------

    /// Poll until exactly one connection handler is admitted (the
    /// `active` counter increments only AFTER the permit is acquired),
    /// instead of sleeping a fixed interval that lags `accept()` by an
    /// unbounded, load-dependent amount (E69 review P2-6).
    async fn wait_one_active(server: &Arc<ProxyServer>) {
        for _ in 0..200 {
            if server.shared.active.load(Ordering::SeqCst) == 1 {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("expected exactly one active connection handler");
    }

    #[test]
    fn max_conns_defaults_to_unlimited_and_clamps() {
        let server = ProxyServer::new(
            "127.0.0.1:0".parse().unwrap(),
            "127.0.0.1:0".parse().unwrap(),
            Vec::new(),
            Router::new(Vec::new()),
            MergePolicy::Failover,
        );
        assert_eq!(server.max_conns(), 0, "0 = unlimited (back-compatible)");
        assert_eq!(server.with_max_conns(200_000).max_conns(), 100_000);
        let server = ProxyServer::new(
            "127.0.0.1:0".parse().unwrap(),
            "127.0.0.1:0".parse().unwrap(),
            Vec::new(),
            Router::new(Vec::new()),
            MergePolicy::Failover,
        );
        assert_eq!(server.with_max_conns(7).max_conns(), 7);
    }

    #[tokio::test]
    async fn max_conns_excess_socks_closed_then_recovers() {
        let echo = crate::test_support::spawn_echo().await;
        let links: Vec<Arc<dyn Outbound>> = vec![Arc::new(FakeOutbound::echo("link-a", echo))];
        let ts = start_with_max_conns(links, Router::new(Vec::new()), 1).await;
        let socks_addr = ts.server.socks_local_addr().unwrap();
        let target = TargetAddr {
            host: Host::Ip(echo.ip()),
            port: echo.port(),
        };
        // Connection 1 occupies the only permit and stays open.
        let outbound = socks5::Socks5Outbound::new(socks_addr);
        let mut first = tokio::time::timeout(Duration::from_secs(3), outbound.connect(&target))
            .await
            .expect("connect in time")
            .expect("first connection admitted");
        use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
        first.write_all(b"ping").await.unwrap();
        let mut buf = [0u8; 4];
        first.read_exact(&mut buf).await.unwrap();
        assert_eq!(&buf, b"ping");

        // Connection 2 exceeds the cap: accepted at TCP level, then
        // closed immediately by the application (clean EOF, no greeting).
        let mut second = TcpStream::connect(socks_addr).await.unwrap();
        let mut sink = [0u8; 16];
        let n = tokio::time::timeout(Duration::from_secs(2), second.read(&mut sink))
            .await
            .expect("excess connection closed promptly")
            .expect("read excess connection");
        assert_eq!(n, 0, "excess connection must be closed (EOF)");

        // Dropping connection 1 returns the permit: a fresh tunnel
        // succeeds without restarting the listener.
        drop(first);
        let mut admitted = false;
        for _ in 0..50 {
            let attempt =
                tokio::time::timeout(Duration::from_millis(300), outbound.connect(&target)).await;
            if let Ok(Ok(_stream)) = attempt {
                admitted = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(40)).await;
        }
        assert!(admitted, "permit must be reusable after the holder exits");
    }

    #[tokio::test]
    async fn max_conns_excess_http_closed() {
        let ts = start_with_max_conns(Vec::new(), Router::new(Vec::new()), 1).await;
        let http_addr = ts.server.http_local_addr().unwrap();
        // Occupy the HTTP permit with a partial request head (the handler
        // blocks reading the rest).
        let mut held = TcpStream::connect(http_addr).await.unwrap();
        held.write_all(b"GET http://example.org/ HTTP/1.1\r\nHost: example.org")
            .await
            .unwrap();
        wait_one_active(&ts.server).await;
        let mut second = TcpStream::connect(http_addr).await.unwrap();
        let mut sink = [0u8; 16];
        let n = tokio::time::timeout(Duration::from_secs(2), second.read(&mut sink))
            .await
            .expect("excess HTTP connection closed promptly")
            .expect("read excess HTTP connection");
        assert_eq!(n, 0, "excess HTTP connection must be closed (EOF)");
    }

    #[tokio::test]
    async fn max_conns_limit_is_per_listener() {
        // Origin for a real HTTP request (canned 200).
        let origin = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let origin_addr = origin.local_addr().unwrap();
        tokio::spawn(async move {
            if let Ok((mut s, _)) = origin.accept().await {
                let mut buf = Vec::new();
                let mut chunk = [0u8; 512];
                loop {
                    match s.read(&mut chunk).await {
                        Ok(0) | Err(_) => break,
                        Ok(n) => {
                            buf.extend_from_slice(&chunk[..n]);
                            if buf.windows(4).any(|w| w == b"\r\n\r\n") {
                                break;
                            }
                        }
                    }
                }
                let _ = s
                    .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok")
                    .await;
            }
        });
        let links: Vec<Arc<dyn Outbound>> =
            vec![Arc::new(FakeOutbound::dial("origin-link", origin_addr))];
        let ts = start_with_max_conns(links, Router::new(Vec::new()), 1).await;
        let socks_addr = ts.server.socks_local_addr().unwrap();
        let http_addr = ts.server.http_local_addr().unwrap();
        // Exhaust the SOCKS listener's single permit (raw connect held
        // open; the handler blocks on the greeting).
        let _held_socks = TcpStream::connect(socks_addr).await.unwrap();
        wait_one_active(&ts.server).await;
        // The HTTP listener has its OWN permit budget: a full request
        // still succeeds end to end.
        let mut s = TcpStream::connect(http_addr).await.unwrap();
        s.write_all(b"GET http://example.org/ HTTP/1.1\r\nHost: example.org\r\n\r\n")
            .await
            .unwrap();
        let (resp, _body) = read_response_head(&mut s).await;
        assert!(
            resp.starts_with("HTTP/1.1 200 OK"),
            "HTTP listener must be unaffected by a full SOCKS listener: {resp}"
        );
    }

    #[tokio::test]
    async fn max_conns_shutdown_with_held_permit_returns() {
        let ts = start_with_max_conns(Vec::new(), Router::new(Vec::new()), 1).await;
        let socks_addr = ts.server.socks_local_addr().unwrap();
        // Hold the only permit with a raw connection at shutdown time.
        let _held = TcpStream::connect(socks_addr).await.unwrap();
        wait_one_active(&ts.server).await;
        ts.shutdown_tx.send(true).unwrap();
        tokio::time::timeout(Duration::from_secs(5), ts.run)
            .await
            .expect("run() must return after shutdown despite the held permit")
            .expect("join")
            .expect("run ok");
    }
}
