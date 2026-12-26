//! Client side of stream bonding: [`BondOutbound`] wraps N engine links
//! into ONE `mt_net::Outbound` whose streams are split across carriers.
//!
//! Drop-in for the RealService data plane: `ProxyServer` keeps spreading
//! CONNECTIONS across links in `per-connection` mode; in `stream` mode it
//! sees a single `BondOutbound` link and every connection's BYTES are
//! striped across all carriers (D17), merged by the daemon on the server.

use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Duration;

use tokio::sync::mpsc;
use tokio::sync::Mutex as AsyncMutex;

use mt_net::{Outbound, ProxyStream, TargetAddr};

use crate::endpoint::{Endpoint, Inbound, PendingCapacity, Session};
use crate::frame::CloseReason;

/// Budget for the initial carrier establishment (covers engine spawn and,
/// on first run, the engine download — mirrors CONNECT_PROBE_BUDGET).
pub const CARRIER_ESTABLISH_BUDGET: Duration = Duration::from_secs(15);

/// Outcome of one carrier establishment pass (D20): the live count PLUS a
/// human line per link ("live" or the dial failure) so the service can
/// surface dead carriers in the GUI log instead of only `tracing` (the
/// v0.5.0 "both adapters ticked, traffic only on Ethernet" report was
/// undiagnosable from the GUI: the dead carrier was invisible).
#[derive(Debug, Clone)]
pub struct CarrierReport {
    /// Live carriers after this pass.
    pub live: usize,
    /// One human line per link, in link order: `"<name>: live"` or
    /// `"<name>: down (<error>)"`.
    pub lines: Vec<String>,
}

/// The client bond: carriers over the given links, lazily established.
pub struct BondOutbound {
    endpoint: Arc<Endpoint>,
    links: Vec<Arc<dyn Outbound>>,
    merge_target: TargetAddr,
    /// Serializes (re)establishment; see [`Self::ensure_carriers`].
    establish_lock: AsyncMutex<()>,
    established: AtomicBool,
    probing_links: AtomicBool,
}

impl BondOutbound {
    /// New bond over `links` (one per bonded adapter) with the stock
    /// round-robin carrier scheduling. `merge_target` is the daemon
    /// address AS SEEN BY THE SERVER (e.g. 127.0.0.1:7443) — carriers
    /// dial it THROUGH each link's tunnel.
    pub fn new(links: Vec<Arc<dyn Outbound>>, merge_target: TargetAddr) -> Arc<Self> {
        Self::with_policy(links, merge_target, mt_net::MergePolicy::RoundRobin)
    }

    /// S11: new bond with an explicit carrier-scheduling policy — the
    /// user's merge policy mapped onto frame spreading: `Balanced` sends
    /// each frame down the carrier with the least writer backpressure
    /// (capacity-proportional even spreading), `Priority` fills carriers
    /// in the user's adapter order until one backs up (see
    /// [`crate::endpoint::PRIORITY_QUEUE_HIGH_WATER`]).
    pub fn with_policy(
        links: Vec<Arc<dyn Outbound>>,
        merge_target: TargetAddr,
        policy: mt_net::MergePolicy,
    ) -> Arc<Self> {
        Self::with_policy_and_compression(
            links,
            merge_target,
            policy,
            crate::compression::CompressionRequest::OFF,
        )
    }

    /// E72: bond with an explicit compression request (default OFF =
    /// byte-identical legacy; the request rides the endpoint — see
    /// `Endpoint::client_with_policy_compression`).
    pub fn with_policy_and_compression(
        links: Vec<Arc<dyn Outbound>>,
        merge_target: TargetAddr,
        policy: mt_net::MergePolicy,
        compression: crate::compression::CompressionRequest,
    ) -> Arc<Self> {
        // Bond id: time+pid hash — unique across reconnects (the daemon
        // groups carriers by it; a reconnect must form a NEW bond).
        let bond_id = {
            let nanos = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos() as u64)
                .unwrap_or(0);
            let pid = std::process::id() as u64;
            let h = nanos
                .wrapping_mul(0x9E37_79B9_7F4A_7C15)
                .wrapping_add(pid.rotate_left(32));
            (h >> 32) as u32 ^ (h as u32)
        };
        let endpoint = Endpoint::client_with_policy_compression(
            bond_id,
            links.clone(),
            merge_target.clone(),
            policy,
            compression,
        );
        Arc::new(Self {
            endpoint,
            links,
            merge_target,
            establish_lock: AsyncMutex::new(()),
            established: AtomicBool::new(false),
            probing_links: AtomicBool::new(false),
        })
    }

    /// E72: compression status for service/GUI telemetry (bond state +
    /// endpoint-local counters; honest Pending/Unsupported, never faked).
    pub fn compression_snapshot(&self) -> crate::compression::CompressionSnapshot {
        self.endpoint.compression_snapshot()
    }

    /// (Re)establish carriers until at least one is live. Idempotent;
    /// concurrent callers serialize (the second re-checks and returns).
    /// Every link keeps its slot index (carrier idx == link idx) so the
    /// respawn path maps a dead slot back to its own link.
    pub async fn ensure_carriers(&self, budget: Duration) -> anyhow::Result<CarrierReport> {
        anyhow::ensure!(!self.endpoint.is_shutting_down(), "bond is shutting down");
        if self.established.load(Ordering::Acquire) {
            return self.existing_carriers();
        }
        let _guard = self.establish_lock.lock().await;
        // Re-check after acquiring (another caller may have established).
        if self.established.load(Ordering::Acquire) {
            return self.existing_carriers();
        }
        if self.links.is_empty() {
            anyhow::bail!("bond has no links to build carriers from");
        }
        // Dial every link in parallel (engine spawns overlap). Each task
        // reports (link idx, link name, result) — JoinSet joins in
        // COMPLETION order, not spawn order.
        let mut dialer = tokio::task::JoinSet::new();
        for (idx, link) in self.links.iter().enumerate() {
            let link = Arc::clone(link);
            let name = link.name().to_string();
            let target = self.merge_target.clone();
            dialer.spawn(async move {
                let result = async {
                    let token = link
                        .traffic_generation()
                        .ok_or_else(|| anyhow::anyhow!("link pending verification"))?;
                    let stream = link.connect(&target).await?;
                    anyhow::ensure!(
                        link.traffic_generation() == Some(token),
                        "link replaced during dial"
                    );
                    Ok(stream)
                }
                .await;
                (idx, name, result)
            });
        }
        let mut results: Vec<Option<(String, anyhow::Result<ProxyStream>)>> =
            (0..self.links.len()).map(|_| None).collect();
        let deadline = tokio::time::Instant::now() + budget;
        loop {
            match tokio::time::timeout_at(deadline, dialer.join_next()).await {
                Ok(Some(Ok((idx, name, result)))) => results[idx] = Some((name, result)),
                Ok(Some(Err(e))) => tracing::warn!("bond dial task failed: {e}"),
                Ok(None) => break,
                Err(_) => {
                    dialer.abort_all();
                    while let Some(result) = dialer.join_next().await {
                        if let Ok((idx, name, result)) = result {
                            results[idx] = Some((name, result));
                        }
                    }
                    break;
                }
            }
        }
        // S11 honest carriers: a successful DIAL is not enough. Xray's
        // SOCKS inbound replies "connected" BEFORE the upstream tunnel is
        // established, so with the merge daemon absent (or the server's
        // Xray freedom policy blackholing the merge port) every carrier
        // attaches phantom-live and bytes vanish. Demand a verify-pong
        // (PING right after HELLO, answered by the daemon) per carrier.
        let mut attached: Vec<(usize, String)> = Vec::new();
        let mut live = 0usize;
        let mut lines = Vec::with_capacity(results.len());
        for (idx, result) in results.into_iter().enumerate() {
            match result {
                Some((name, Ok(stream))) => {
                    if self
                        .endpoint
                        .attach_carrier_at(stream, name.clone(), idx)
                        .await
                        .is_ok()
                    {
                        attached.push((idx, name));
                    } else {
                        lines.push(format!("{name}: down (carrier handshake failed)"));
                    }
                }
                Some((name, Err(e))) => {
                    // A dead adapter must not kill the bond — log and let
                    // the respawn path keep trying that slot.
                    tracing::warn!(carrier = %name, error = %e, "bond carrier dial failed");
                    lines.push(format!("{name}: down ({e})"));
                }
                None => {
                    tracing::warn!(carrier = idx, "bond carrier dial produced no result");
                    lines.push(format!(
                        "carrier slot {idx}: down (dial produced no result)"
                    ));
                }
            }
        }
        let slots: Vec<usize> = attached.iter().map(|(i, _)| *i).collect();
        let verified = self
            .endpoint
            .await_verified(&slots, crate::endpoint::VERIFY_PONG_TIMEOUT)
            .await;
        for (idx, name) in &attached {
            if verified.contains(idx) {
                live += 1;
                lines.push(format!("{name}: live"));
            } else {
                self.endpoint.abandon_unverified(*idx);
                lines.push(format!(
                    "{name}: down (no pong from the merge daemon — is mt-merge-server \
                     running on the tunnel server, and does its Xray allow the merge \
                     port? re-run server/setup-xray-reality.sh to patch finalRules)"
                ));
            }
        }
        if live == 0 {
            anyhow::bail!(
                "no bond carrier could be established ({} links tried)",
                self.links.len()
            );
        }
        self.endpoint
            .spawn_task(Arc::clone(&self.endpoint).sweeper_task());
        self.endpoint.start_repairs();
        self.established.store(true, Ordering::Release);
        Ok(CarrierReport { live, lines })
    }

    fn existing_carriers(&self) -> anyhow::Result<CarrierReport> {
        let live = self.endpoint.live_carriers();
        anyhow::ensure!(live > 0, "all bond carriers are awaiting repair");
        Ok(CarrierReport {
            live,
            lines: self.link_names_live_lines(),
        })
    }

    /// The proxy has one virtual outbound in stream mode, so its own
    /// periodic probe cannot supervise the individual engines behind it.
    pub fn supervise_links(&self, target: TargetAddr, interval: Duration) {
        if self.probing_links.swap(true, Ordering::AcqRel) {
            return;
        }
        for (idx, link) in self.links.iter().cloned().enumerate() {
            let target = target.clone();
            let ep = self.endpoint.clone();
            let mut shutdown = ep.shutdown_handle().subscribe();
            self.endpoint.spawn_task(async move {
                let mut failures: u32 = 0;
                // E99 (L9): hysteresis must not carry across carrier
                // generations - a replacement carrier starts clean.
                let mut last_gen: Option<u64> = None;
                loop {
                    tokio::select! {
                        biased;
                        _ = shutdown.wait_for(|done| *done) => break,
                        _ = link.wait_for_reprobe() => {}
                        _ = tokio::time::sleep(interval) => {}
                    }
                    let before = link.traffic_generation();
                    if before.is_none() {
                        ep.link_changed(idx);
                    }
                    // E95 (Phase E): independent per-engine forwarding health.
                    // Capture the carrier generation before the probe so a
                    // stale result can never affect a replacement carrier.
                    let gen_before = ep.carrier_generation(idx);
                    if gen_before != last_gen {
                        failures = 0;
                        last_gen = gen_before;
                    }
                    let probe =
                        tokio::time::timeout(Duration::from_secs(5), link.probe(&target)).await;
                    let ok = matches!(probe, Ok(Ok(_)));
                    if let Some(g) = gen_before {
                        if ok {
                            failures = 0;
                            ep.set_carrier_forwarding_ok(idx, g, true);
                        } else {
                            failures = failures.saturating_add(1);
                            if failures >= 2 {
                                ep.set_carrier_forwarding_ok(idx, g, false);
                            }
                        }
                    }
                    if before != link.traffic_generation() {
                        ep.link_changed(idx);
                    }
                }
            });
        }
    }

    /// Per-link live/down lines from the CURRENT carrier table (used when
    /// `ensure_carriers` short-circuits on an established bond).
    fn link_names_live_lines(&self) -> Vec<String> {
        let snap = self.endpoint.carrier_snapshot();
        self.links
            .iter()
            .enumerate()
            .map(|(idx, link)| match snap.iter().find(|c| c.idx == idx) {
                Some(c) if c.alive => format!("{}: live", link.name()),
                Some(_) => format!("{}: down", link.name()),
                None => format!("{}: down (never established)", link.name()),
            })
            .collect()
    }

    /// Per-carrier status rows (Status screen).
    pub fn carrier_snapshot(&self) -> Vec<crate::endpoint::CarrierSnapshot> {
        let mut rows = self.endpoint.carrier_snapshot();
        for (idx, link) in self.links.iter().enumerate().skip(rows.len()) {
            rows.push(crate::endpoint::CarrierSnapshot {
                idx,
                name: link.name().to_string(),
                alive: false,
                rtt_ms: None,
                bytes_up: 0,
                bytes_down: 0,
            });
        }
        rows
    }

    /// E103 (L3): per-carrier recovery hints, idx-aligned with
    /// `carrier_snapshot` (carrier idx == link idx, per the ensure_carriers
    /// contract). Delegates to each link (ManagedEngine) `recovery_hint()`,
    /// which reads the engine's authoritative `state.hint`. Previously the
    /// bonded status path hardcoded `hint: None` (E102 L3).
    pub fn recovery_hints(&self) -> Vec<Option<String>> {
        self.links
            .iter()
            .map(|l| l.recovery_hint().map(str::to_string))
            .collect()
    }

    /// Open sessions right now.
    pub fn session_count(&self) -> usize {
        self.endpoint.session_count()
    }

    /// Tear the bond down (drops carriers; engines die with the links).
    pub fn shutdown(&self) {
        self.endpoint.shutdown_handle().send_replace(true);
    }

    /// Stop and join the tasks owning this client's old carrier sockets.
    pub async fn shutdown_and_join(&self) {
        self.endpoint.stop_tasks().await;
    }

    async fn connect_stream(
        &self,
        target: &TargetAddr,
        budget: Duration,
    ) -> anyhow::Result<BondStream> {
        self.ensure_carriers(budget).await?;
        let (session, rx) = self.endpoint.open_local_session()?;
        self.endpoint.open_remote(&session, target).await?;
        Ok(BondStream {
            endpoint: Arc::clone(&self.endpoint),
            session,
            rx,
            chunk: None,
            eof: None,
            pending_capacity: None,
            wrote_shutdown: false,
        })
    }
}

#[async_trait::async_trait]
impl Outbound for BondOutbound {
    fn name(&self) -> &str {
        "stream-bond"
    }

    fn traffic_generation(&self) -> Option<u64> {
        (!self.endpoint.is_shutting_down()
            && self.endpoint.payload_ok.load(Ordering::Acquire)
            && self.endpoint.live_carriers() > 0)
            .then_some(0)
    }

    fn request_reverify(&self) {
        // E99 (L6): protected recovery's stage-3 re-verify reaches the
        // per-adapter engines behind the bond in stream mode.
        for link in &self.links {
            link.request_reverify();
        }
    }

    async fn wait_for_reprobe(&self) {
        self.endpoint.reprobe.notified().await;
    }

    async fn connect(&self, target: &TargetAddr) -> anyhow::Result<ProxyStream> {
        let stream = self
            .connect_stream(target, CARRIER_ESTABLISH_BUDGET)
            .await?;
        Ok(Box::new(stream))
    }

    /// Verify the data path past the merge daemon. OPEN alone is optimistic.
    async fn probe(&self, target: &TargetAddr) -> anyhow::Result<Duration> {
        let started = std::time::Instant::now();
        let result = async {
            let stream = self
                .connect_stream(target, CARRIER_ESTABLISH_BUDGET)
                .await?;
            mt_net::verify_payload(stream, target).await
        }
        .await;
        self.endpoint
            .payload_ok
            .store(result.is_ok(), Ordering::Release);
        result?;
        Ok(started.elapsed())
    }
}

// ---------------------------------------------------------------------------
// BondStream: the app-facing virtual stream
// ---------------------------------------------------------------------------

/// One bonded session as seen by the app: reads reorder inbound carriers,
/// writes are striped across carriers by the endpoint.
pub struct BondStream {
    endpoint: Arc<Endpoint>,
    session: Arc<Session>,
    rx: mpsc::UnboundedReceiver<Inbound>,
    /// Current undelivered inbound chunk (offset into it).
    chunk: Option<(Vec<u8>, usize)>,
    /// Terminal condition once seen.
    eof: Option<CloseReason>,
    /// E60: payload-independent carrier-capacity reservation being waited
    /// on for the next write (see `Endpoint::poll_accept_frame`). It holds
    /// no caller bytes and no sequence: while it is outstanding,
    /// `poll_write` has accepted nothing, so cancelling the caller's write
    /// future commits nothing, and the next poll evaluates ITS buffer.
    pending_capacity: Option<PendingCapacity>,
    wrote_shutdown: bool,
}

impl BondStream {
    fn eof_error(reason: CloseReason) -> std::io::Error {
        std::io::Error::new(
            std::io::ErrorKind::ConnectionReset,
            format!("bond session: {}", reason.as_str()),
        )
    }

    fn send_error(e: anyhow::Error) -> std::io::Error {
        std::io::Error::new(
            std::io::ErrorKind::ConnectionReset,
            format!("bond send failed: {e}"),
        )
    }

    /// E60: release any outstanding capacity reservation WITHOUT accepting
    /// bytes. A reservation carries no payload and no sequence, so dropping
    /// it (flush, shutdown, stream drop) cannot strand accepted data -
    /// accepted frames were handed to the endpoint synchronously by the
    /// `poll_write` that reported them, and their confirmation remains the
    /// close path's obligation, not this stream's.
    fn discard_pending_capacity(&mut self) {
        self.pending_capacity = None;
    }
}

impl tokio::io::AsyncRead for BondStream {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut tokio::io::ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        loop {
            // 1. Drain the current chunk first.
            if let Some((chunk, off)) = self.chunk.as_mut() {
                let remaining = chunk.len() - *off;
                let n = remaining.min(buf.remaining());
                buf.put_slice(&chunk[*off..*off + n]);
                *off += n;
                if *off >= chunk.len() {
                    self.chunk = None;
                }
                self.session.account_read(n);
                return Poll::Ready(Ok(()));
            }
            // 2. Terminal conditions.
            if let Some(reason) = self.eof {
                if reason == CloseReason::Eof {
                    return Poll::Ready(Ok(())); // clean EOF = 0 bytes
                }
                return Poll::Ready(Err(Self::eof_error(reason)));
            }
            // 3. Pull the next inbound message.
            match self.rx.poll_recv(cx) {
                Poll::Ready(Some(Inbound::Data(bytes))) => {
                    self.chunk = Some((bytes, 0));
                }
                Poll::Ready(Some(Inbound::Opened(_))) => continue, // client never opens
                Poll::Ready(Some(Inbound::Eof(reason))) => {
                    self.eof = Some(reason);
                }
                Poll::Ready(None) => {
                    self.eof = Some(CloseReason::Eof);
                }
                Poll::Pending => return Poll::Pending,
            }
        }
    }
}

impl tokio::io::AsyncWrite for BondStream {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<std::io::Result<usize>> {
        if self.wrote_shutdown {
            return Poll::Ready(Err(std::io::Error::new(
                std::io::ErrorKind::BrokenPipe,
                "bond session already shut down",
            )));
        }
        if buf.is_empty() {
            return Poll::Ready(Ok(0));
        }
        // E60: wait for capacity and accept bytes are separate phases (see
        // `Endpoint::poll_accept_frame`). While only a payload-independent
        // reservation is outstanding this poll has accepted nothing, so a
        // cancelled caller future commits nothing and the next poll
        // evaluates ITS OWN buffer (never a stale count). The poll that
        // returns Ready has admitted exactly this buffer's prefix, exactly
        // once. One frame per write slice keeps chunking symmetric with
        // the daemon side (bigger writes split naturally across calls).
        // E72: negotiated sessions cap logical chunks at MAX_PAYLOAD-1
        // (room for the codec discriminator); legacy at MAX_PAYLOAD.
        let n = buf.len().min(self.session.chunk_cap());
        let endpoint = Arc::clone(&self.endpoint);
        let session = Arc::clone(&self.session);
        match endpoint.poll_accept_frame(&session, &mut self.pending_capacity, cx, &buf[..n]) {
            Poll::Ready(Ok(())) => Poll::Ready(Ok(n)),
            Poll::Ready(Err(e)) => Poll::Ready(Err(Self::send_error(e))),
            Poll::Pending => Poll::Pending,
        }
    }

    fn poll_flush(mut self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        // Accepted bytes were handed to the endpoint synchronously by the
        // poll_write that reported them; an outstanding reservation holds
        // no payload, so flush releases it instead of committing a
        // cancelled pending write. (Remote application consumption is not
        // flush's contract; the clean-CLOSE confirmation remains the
        // close path's obligation.)
        self.as_mut().get_mut().discard_pending_capacity();
        Poll::Ready(Ok(()))
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        // Discard any unaccepted capacity reservation first: shutdown must
        // seal only bytes a completed poll_write actually accepted, never
        // commit a cancelled pending write by draining it here.
        let this = self.as_mut().get_mut();
        this.discard_pending_capacity();
        if !this.wrote_shutdown {
            this.wrote_shutdown = true;
            // HALF-close: the write side ends; reads keep flowing until the
            // daemon's final CLOSE (e.g. an HTTP response tail). The CLOSE
            // frame waits for our forward data to be confirmed first (no
            // overtaking) - that happens inside the spawned task, and an
            // unconfirmable tail ends as a terminal Error, not a clean EOF.
            this.endpoint.half_close_session(&this.session);
        }
        Poll::Ready(Ok(()))
    }
}

impl Drop for BondStream {
    fn drop(&mut self) {
        if !self.wrote_shutdown {
            // Best-effort teardown when the app drops without shutdown().
            // Any outstanding capacity reservation is payload-free and is
            // released with the struct; bytes a completed poll_write
            // accepted are already in the replay map, so half-close seals
            // the boundary over exactly those and the flush turns an
            // unconfirmed tail into a terminal Error - a cancelled pending
            // write can never masquerade as a clean completion.
            self.endpoint.half_close_session(&self.session);
        }
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use std::future::Future as _;
    use tokio::io::{AsyncWrite as _, AsyncWriteExt as _};

    /// A link that always refuses (drives the fallback paths).
    struct DeadLink;

    #[async_trait::async_trait]
    impl Outbound for DeadLink {
        fn name(&self) -> &str {
            "dead"
        }
        async fn connect(&self, _t: &TargetAddr) -> anyhow::Result<ProxyStream> {
            anyhow::bail!("dead link")
        }
        async fn probe(&self, _t: &TargetAddr) -> anyhow::Result<Duration> {
            anyhow::bail!("dead link")
        }
    }

    fn merge_target() -> TargetAddr {
        TargetAddr {
            host: mt_net::Host::Ip("127.0.0.1".parse().unwrap()),
            port: 7443,
        }
    }

    #[tokio::test]
    async fn ensure_carriers_fails_cleanly_with_no_links() {
        let bond = BondOutbound::new(Vec::new(), merge_target());
        let err = bond
            .ensure_carriers(Duration::from_secs(1))
            .await
            .expect_err("no links must fail");
        assert!(err.to_string().contains("no links"));
    }

    #[tokio::test]
    async fn ensure_carriers_reports_all_dead_links() {
        let links: Vec<Arc<dyn Outbound>> = vec![Arc::new(DeadLink), Arc::new(DeadLink)];
        let bond = BondOutbound::new(links, merge_target());
        let err = bond
            .ensure_carriers(Duration::from_secs(2))
            .await
            .expect_err("all dead must fail");
        assert!(err.to_string().contains("no bond carrier"));
    }

    /// E59 diagnostic stream: its write side stays Pending until released,
    /// so the production carrier writer blocks on HELLO and the bounded
    /// writer queue can be filled deterministically. After release, writes
    /// are captured verbatim in `sink`.
    struct GatedStream {
        open: Arc<AtomicBool>,
        read_waker: Arc<std::sync::Mutex<Option<std::task::Waker>>>,
        write_waker: Arc<std::sync::Mutex<Option<std::task::Waker>>>,
        sink: Arc<std::sync::Mutex<Vec<u8>>>,
    }

    impl tokio::io::AsyncRead for GatedStream {
        fn poll_read(
            self: Pin<&mut Self>,
            cx: &mut Context<'_>,
            _buf: &mut tokio::io::ReadBuf<'_>,
        ) -> Poll<std::io::Result<()>> {
            *self.read_waker.lock().unwrap() = Some(cx.waker().clone());
            Poll::Pending
        }
    }

    impl tokio::io::AsyncWrite for GatedStream {
        fn poll_write(
            self: Pin<&mut Self>,
            cx: &mut Context<'_>,
            buf: &[u8],
        ) -> Poll<std::io::Result<usize>> {
            if self.open.load(Ordering::SeqCst) {
                self.sink.lock().unwrap().extend_from_slice(buf);
                Poll::Ready(Ok(buf.len()))
            } else {
                *self.write_waker.lock().unwrap() = Some(cx.waker().clone());
                Poll::Pending
            }
        }

        fn poll_flush(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
            Poll::Ready(Ok(()))
        }

        fn poll_shutdown(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
            Poll::Ready(Ok(()))
        }
    }

    /// E60 permanent cancellation harness: a gated endpoint/bond pair whose
    /// carrier writer blocks on HELLO until released, so the production
    /// bounded writer queue fills deterministically behind it. After
    /// release, carrier writes are captured verbatim in `sink`.
    struct GatedBond {
        endpoint: Arc<Endpoint>,
        session: Arc<Session>,
        bond: BondStream,
        sink: Arc<std::sync::Mutex<Vec<u8>>>,
        open: Arc<AtomicBool>,
        write_waker: Arc<std::sync::Mutex<Option<std::task::Waker>>>,
    }

    async fn gated_bond(bond_id: u32) -> GatedBond {
        let endpoint = Endpoint::server(bond_id);
        let open = Arc::new(AtomicBool::new(false));
        let read_waker = Arc::new(std::sync::Mutex::new(None));
        let write_waker = Arc::new(std::sync::Mutex::new(None));
        let sink = Arc::new(std::sync::Mutex::new(Vec::<u8>::new()));
        let gated = GatedStream {
            open: Arc::clone(&open),
            read_waker,
            write_waker: Arc::clone(&write_waker),
            sink: Arc::clone(&sink),
        };
        endpoint
            .attach_carrier(Box::new(gated), "gated".into(), None)
            .await
            .unwrap();
        let (session, rx) = endpoint.open_local_session().unwrap();
        let bond = BondStream {
            endpoint: Arc::clone(&endpoint),
            session: Arc::clone(&session),
            rx,
            chunk: None,
            eof: None,
            pending_capacity: None,
            wrote_shutdown: false,
        };
        GatedBond {
            endpoint,
            session,
            bond,
            sink,
            open,
            write_waker,
        }
    }

    /// Queue `count` accepted filler frames behind the blocked writer.
    async fn fill_queue(g: &GatedBond, count: usize) {
        for _ in 0..count {
            g.endpoint.send_data(&g.session, b"filler").await.unwrap();
        }
    }

    fn release_gate(
        open: &AtomicBool,
        write_waker: &Arc<std::sync::Mutex<Option<std::task::Waker>>>,
    ) {
        open.store(true, Ordering::SeqCst);
        if let Some(w) = write_waker.lock().unwrap().take() {
            w.wake();
        }
    }

    fn wire_contains(sink: &Arc<std::sync::Mutex<Vec<u8>>>, needle: &[u8]) -> bool {
        sink.lock()
            .unwrap()
            .windows(needle.len())
            .any(|w| w == needle)
    }

    /// Bounded observation gate only: after release the writer drains
    /// deterministically; this waits until the needle is visible or fails.
    async fn wait_for_wire(sink: &Arc<std::sync::Mutex<Vec<u8>>>, needle: &[u8]) -> bool {
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        loop {
            if wire_contains(sink, needle) {
                return true;
            }
            if std::time::Instant::now() >= deadline {
                return false;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    /// Parse every complete frame captured on the wire; return DATA
    /// (seq, payload) pairs in wire order.
    async fn data_payloads(wire: &[u8]) -> Vec<(u64, Vec<u8>)> {
        let mut r = tokio::io::BufReader::new(std::io::Cursor::new(wire.to_vec()));
        let mut out = Vec::new();
        loop {
            match crate::frame::read_frame(&mut r).await {
                Ok(f) if f.kind == crate::frame::Kind::Data => out.push((f.seq, f.payload)),
                Ok(_) => continue,
                Err(_) => break,
            }
        }
        out
    }

    fn payload_count(frames: &[(u64, Vec<u8>)], needle: &[u8]) -> usize {
        frames
            .iter()
            .filter(|(_, p)| p.as_slice() == needle)
            .count()
    }

    /// E60 regression for the E59 Diagnostic A: a cancelled 11-byte pending
    /// write followed by a shorter 5-byte write must return the NEW buffer's
    /// count, transmit only the new bytes (exactly once), and leave an
    /// earlier accepted write intact. No sequence may be consumed by the
    /// cancelled operation (DATA seqs stay contiguous).
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn cancelled_write_then_shorter_buffer_writes_only_the_new_buffer() {
        use std::task::{Context, Poll, Waker};

        let mut g = gated_bond(61).await;
        let open = Arc::clone(&g.open);
        let write_waker = Arc::clone(&g.write_waker);

        // Earlier successful acceptance survives a later cancellation.
        assert_eq!(g.bond.write(b"FIRST").await.unwrap(), 5);
        fill_queue(&g, crate::endpoint::WRITER_QUEUE - 1).await;

        let waker = Waker::noop();
        let mut cx = Context::from_waker(waker);
        {
            let a = g.bond.write(b"CANCELLED-A");
            tokio::pin!(a);
            assert!(
                matches!(a.as_mut().poll(&mut cx), Poll::Pending),
                "write(A) was not Pending behind the full queue"
            );
        } // A future dropped here = cancellation of an unaccepted write.

        let b = g.bond.write(b"NEW-B");
        tokio::pin!(b);
        assert!(
            matches!(b.as_mut().poll(&mut cx), Poll::Pending),
            "write(B) was not Pending behind the full queue"
        );
        release_gate(&open, &write_waker);

        let n = tokio::time::timeout(Duration::from_secs(5), b)
            .await
            .expect("write(B) never completed")
            .unwrap();
        assert_eq!(n, 5, "B must report acceptance of ITS OWN 5-byte buffer");
        g.bond.flush().await.unwrap();
        assert!(
            wait_for_wire(&g.sink, b"NEW-B").await,
            "accepted B never reached the wire"
        );
        g.bond.shutdown().await.unwrap();

        let wire = g.sink.lock().unwrap().clone();
        let frames = data_payloads(&wire).await;
        assert_eq!(
            payload_count(&frames, b"FIRST"),
            1,
            "earlier accepted bytes lost/duplicated"
        );
        assert_eq!(
            payload_count(&frames, b"CANCELLED-A"),
            0,
            "cancelled bytes were transmitted"
        );
        assert_eq!(
            payload_count(&frames, b"NEW-B"),
            1,
            "new bytes not transmitted exactly once"
        );
        let mut seqs: Vec<u64> = frames.iter().map(|(s, _)| *s).collect();
        seqs.sort_unstable();
        assert_eq!(
            seqs,
            (0..seqs.len() as u64).collect::<Vec<_>>(),
            "cancelled write consumed a sequence (gap)"
        );
    }

    /// E60 regression for the E59 Diagnostic B: flushing after cancelling a
    /// pending write must not commit the cancelled bytes, must not create a
    /// sequence obligation for them, and must not disturb previously
    /// accepted frames.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn cancelled_write_then_flush_does_not_commit_it() {
        use std::task::{Context, Poll, Waker};

        let mut g = gated_bond(62).await;
        let open = Arc::clone(&g.open);
        let write_waker = Arc::clone(&g.write_waker);
        fill_queue(&g, crate::endpoint::WRITER_QUEUE).await;

        let waker = Waker::noop();
        let mut cx = Context::from_waker(waker);
        {
            let a = g.bond.write(b"CANCELLED-A");
            tokio::pin!(a);
            assert!(matches!(a.as_mut().poll(&mut cx), Poll::Pending));
        }

        release_gate(&open, &write_waker);
        g.bond.flush().await.unwrap();
        assert!(
            wait_for_wire(&g.sink, b"filler").await,
            "previously accepted frames never drained"
        );
        assert!(
            !wire_contains(&g.sink, b"CANCELLED-A"),
            "flush committed a cancelled, never-accepted write"
        );
        assert_eq!(
            g.session.outstanding_frames(),
            crate::endpoint::WRITER_QUEUE,
            "flush created an obligation for the cancelled write"
        );
        g.bond.shutdown().await.unwrap();
    }

    /// E73 Track A5 harness: the E60 gated bond with a negotiated
    /// zstd snapshot installed on the session, so app writes take the
    /// encode-at-admission path ([discriminator][block], counters,
    /// sender-local adaptation) behind the blocked writer queue.
    async fn gated_bond_compressed(bond_id: u32) -> GatedBond {
        let endpoint = Endpoint::server(bond_id);
        let open = Arc::new(AtomicBool::new(false));
        let read_waker = Arc::new(std::sync::Mutex::new(None));
        let write_waker = Arc::new(std::sync::Mutex::new(None));
        let sink = Arc::new(std::sync::Mutex::new(Vec::<u8>::new()));
        let gated = GatedStream {
            open: Arc::clone(&open),
            read_waker,
            write_waker: Arc::clone(&write_waker),
            sink: Arc::clone(&sink),
        };
        endpoint
            .attach_carrier(Box::new(gated), "gated".into(), None)
            .await
            .unwrap();
        let (session, rx) = endpoint.open_local_session().unwrap();
        let dir = crate::compression::DirCfg::new(
            Some(crate::compression::CodecKind::Zstd),
            3,
            3,
            false,
            1,
        );
        let neg = crate::compression::Negotiated {
            up: dir,
            down: dir,
            adaptive: false,
        };
        session.set_comp_snapshot(neg, true);
        let bond = BondStream {
            endpoint: Arc::clone(&endpoint),
            session: Arc::clone(&session),
            rx,
            chunk: None,
            eof: None,
            pending_capacity: None,
            wrote_shutdown: false,
        };
        GatedBond {
            endpoint,
            session,
            bond,
            sink,
            open,
            write_waker,
        }
    }

    /// Decode every captured DATA payload under the negotiated zstd
    /// snapshot; returns (seq, decoded) pairs in wire order.
    async fn decoded_payloads(wire: &[u8]) -> Vec<(u64, Vec<u8>)> {
        data_payloads(wire)
            .await
            .into_iter()
            .map(|(seq, p)| {
                let d = crate::compression::decode_wire_payload(
                    p,
                    Some(crate::compression::CodecKind::Zstd),
                )
                .expect("negotiated wire payload must decode");
                (seq, d)
            })
            .collect()
    }

    /// E73 Track A5 (E60 Diagnostic A under compression): a cancelled
    /// compressible write behind a full queue transmits NOTHING, the
    /// accepted write behind it returns its OWN post-encode
    /// acceptance, appears on the wire exactly once (encoded, with
    /// discriminator), and no DATA sequence is consumed (contiguous).
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn e73_cancelled_compressed_write_never_transmitted() {
        use std::task::{Context, Poll, Waker};

        let mut g = gated_bond_compressed(73).await;
        let open = Arc::clone(&g.open);
        let write_waker = Arc::clone(&g.write_waker);

        let first = vec![b'a'; 2048];
        let cancelled = vec![b'b'; 2048];
        let new_b = vec![b'c'; 600];

        assert_eq!(g.bond.write(&first).await.unwrap(), first.len());
        fill_queue(&g, crate::endpoint::WRITER_QUEUE - 1).await;

        let waker = Waker::noop();
        let mut cx = Context::from_waker(waker);
        {
            let a = g.bond.write(&cancelled);
            tokio::pin!(a);
            assert!(
                matches!(a.as_mut().poll(&mut cx), Poll::Pending),
                "write(A) was not Pending behind the full queue"
            );
        } // A dropped = cancellation of an unaccepted write.

        let b = g.bond.write(&new_b);
        tokio::pin!(b);
        assert!(matches!(b.as_mut().poll(&mut cx), Poll::Pending));
        release_gate(&open, &write_waker);

        let n = tokio::time::timeout(Duration::from_secs(5), b)
            .await
            .expect("write(B) never completed")
            .unwrap();
        assert_eq!(n, new_b.len(), "B must report acceptance of ITS OWN buffer");
        g.bond.flush().await.unwrap();
        // Bounded drain observation: compressed bytes never appear
        // literally on the wire, so poll until B decodes out of the
        // capture (the writer drains deterministically after release).
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        loop {
            let wire_now = g.sink.lock().unwrap().clone();
            let frames_now = decoded_payloads(&wire_now).await;
            if payload_count(&frames_now, &new_b) == 1 {
                break;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "accepted writes never drained"
            );
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        g.bond.shutdown().await.unwrap();

        let wire = g.sink.lock().unwrap().clone();
        let frames = decoded_payloads(&wire).await;
        assert_eq!(
            payload_count(&frames, &first),
            1,
            "earlier accepted bytes lost/duplicated"
        );
        assert_eq!(
            payload_count(&frames, &cancelled),
            0,
            "cancelled compressed bytes were transmitted"
        );
        assert_eq!(
            payload_count(&frames, &new_b),
            1,
            "new bytes not transmitted exactly once"
        );
        let mut seqs: Vec<u64> = frames.iter().map(|(s, _)| *s).collect();
        seqs.sort_unstable();
        assert_eq!(
            seqs,
            (0..seqs.len() as u64).collect::<Vec<_>>(),
            "cancelled write consumed a sequence (gap)"
        );
    }

    /// E73 Track A5 (E60 Diagnostic B under compression): flushing
    /// after cancelling a pending compressible write must not commit
    /// the cancelled bytes, must not create a sequence obligation
    /// for them, and must not disturb previously accepted frames.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn e73_cancelled_compressed_write_then_flush_does_not_commit_it() {
        use std::task::{Context, Poll, Waker};

        let mut g = gated_bond_compressed(74).await;
        let open = Arc::clone(&g.open);
        let write_waker = Arc::clone(&g.write_waker);
        fill_queue(&g, crate::endpoint::WRITER_QUEUE).await;

        let cancelled = vec![b'd'; 1500];
        let waker = Waker::noop();
        let mut cx = Context::from_waker(waker);
        {
            let a = g.bond.write(&cancelled);
            tokio::pin!(a);
            assert!(matches!(a.as_mut().poll(&mut cx), Poll::Pending));
        }

        release_gate(&open, &write_waker);
        g.bond.flush().await.unwrap();
        // Bounded drain observation (compressed filler never appears
        // literally): poll until an accepted frame decodes out of
        // the capture.
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        loop {
            let wire_now = g.sink.lock().unwrap().clone();
            let frames_now = decoded_payloads(&wire_now).await;
            if frames_now.iter().any(|(_, p)| p.as_slice() == b"filler") {
                break;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "previously accepted frames never drained"
            );
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        g.bond.shutdown().await.unwrap();

        let wire = g.sink.lock().unwrap().clone();
        let frames = decoded_payloads(&wire).await;
        assert_eq!(
            payload_count(&frames, &cancelled),
            0,
            "flush committed a cancelled, never-accepted write"
        );
        assert_eq!(
            g.session.outstanding_frames(),
            crate::endpoint::WRITER_QUEUE,
            "flush created an obligation for the cancelled write"
        );
    }

    /// E60: shutdown after cancellation discards the unused reservation,
    /// seals only accepted DATA, and rejects later writes. The sealed
    /// boundary is exactly the accepted filler count (no gap from A).
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn cancelled_write_then_shutdown_seals_only_accepted_data() {
        use std::task::{Context, Poll, Waker};

        let mut g = gated_bond(63).await;
        let open = Arc::clone(&g.open);
        let write_waker = Arc::clone(&g.write_waker);
        fill_queue(&g, crate::endpoint::WRITER_QUEUE).await;

        let waker = Waker::noop();
        let mut cx = Context::from_waker(waker);
        {
            let a = g.bond.write(b"CANCELLED-A");
            tokio::pin!(a);
            assert!(matches!(a.as_mut().poll(&mut cx), Poll::Pending));
        }

        g.bond.shutdown().await.unwrap();
        assert!(
            g.session.write_closed.load(Ordering::Relaxed),
            "shutdown did not seal the write side"
        );
        assert!(
            matches!(
                Pin::new(&mut g.bond).poll_write(&mut cx, b"late"),
                Poll::Ready(Err(_))
            ),
            "write after shutdown must fail"
        );

        release_gate(&open, &write_waker);
        assert!(wait_for_wire(&g.sink, b"filler").await);
        assert!(
            !wire_contains(&g.sink, b"CANCELLED-A"),
            "shutdown committed a cancelled, never-accepted write"
        );
        assert_eq!(
            g.session.outstanding_frames(),
            crate::endpoint::WRITER_QUEUE,
            "sealed boundary includes the cancelled write"
        );
    }

    /// E60: ordinary repeated polling of one legitimate write accepts it
    /// exactly once with the correct count (no duplicate submission).
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn repeated_polling_accepts_a_write_exactly_once() {
        use std::task::{Context, Poll, Waker};

        let mut g = gated_bond(64).await;
        let open = Arc::clone(&g.open);
        let write_waker = Arc::clone(&g.write_waker);
        fill_queue(&g, crate::endpoint::WRITER_QUEUE).await;

        // Empty writes are accepted as zero without touching capacity.
        assert!(matches!(
            Pin::new(&mut g.bond).poll_write(&mut cx(), b""),
            Poll::Ready(Ok(0))
        ));

        let w = g.bond.write(b"hello-once");
        tokio::pin!(w);
        let waker = Waker::noop();
        let mut cx = Context::from_waker(waker);
        for _ in 0..3 {
            assert!(
                matches!(w.as_mut().poll(&mut cx), Poll::Pending),
                "write completed while the queue was still full"
            );
        }
        release_gate(&open, &write_waker);
        let n = tokio::time::timeout(Duration::from_secs(5), w)
            .await
            .expect("write never completed after release")
            .unwrap();
        assert_eq!(n, b"hello-once".len());
        g.bond.flush().await.unwrap();
        assert!(wait_for_wire(&g.sink, b"hello-once").await);
        g.bond.shutdown().await.unwrap();

        let wire = g.sink.lock().unwrap().clone();
        let frames = data_payloads(&wire).await;
        assert_eq!(
            payload_count(&frames, b"hello-once"),
            1,
            "repeated polling submitted the buffer more than once"
        );
    }

    fn cx() -> std::task::Context<'static> {
        // Leak-free noop context for one-shot manual polls in tests: the
        // waker is noop, so a leaked Context is never used to wake.
        std::task::Context::from_waker(std::task::Waker::noop())
    }

    /// E60: a write larger than one frame accepts a prefix of exactly
    /// MAX_PAYLOAD, reports that count, and the continuation delivers the
    /// exact original byte stream with contiguous sequences.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn partial_acceptance_reports_prefix_then_continues() {
        let mut g = gated_bond(65).await;
        let open = Arc::clone(&g.open);
        let write_waker = Arc::clone(&g.write_waker);

        let mut big = vec![b'P'; crate::frame::MAX_PAYLOAD];
        big.extend_from_slice(&[b'Q'; 100]);
        // Capacity is available (queue empty): acceptance is immediate even
        // though the carrier writer is still gated.
        let n1 = g.bond.write(&big).await.unwrap();
        assert_eq!(n1, crate::frame::MAX_PAYLOAD);
        let n2 = g.bond.write(&big[n1..]).await.unwrap();
        assert_eq!(n2, 100);

        release_gate(&open, &write_waker);
        let mut tail = vec![b'Q'; 100];
        assert!(
            wait_for_wire(&g.sink, &tail).await,
            "second frame never transmitted"
        );
        tail.clear();
        g.bond.shutdown().await.unwrap();

        let wire = g.sink.lock().unwrap().clone();
        let frames = data_payloads(&wire).await;
        assert_eq!(frames.len(), 2, "expected exactly two DATA frames");
        assert_eq!(frames[0].0, 0);
        assert_eq!(frames[1].0, 1);
        let mut joined = frames[0].1.clone();
        joined.extend_from_slice(&frames[1].1);
        assert_eq!(joined, big, "partial acceptance corrupted/duplicated bytes");
    }

    /// E60: terminating the session while a write is pending releases the
    /// reservation; a later poll surfaces an error and accepts nothing, and
    /// neither the cancelled nor the later payload is sent. (E60 review F3:
    /// success-without-admission here would be a silent drop.)
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn session_termination_while_pending_releases_the_reservation() {
        use std::task::{Context, Poll, Waker};

        let mut g = gated_bond(66).await;
        let open = Arc::clone(&g.open);
        let write_waker = Arc::clone(&g.write_waker);
        fill_queue(&g, crate::endpoint::WRITER_QUEUE).await;

        let waker = Waker::noop();
        let mut cx = Context::from_waker(waker);
        {
            let a = g.bond.write(b"CANCELLED-A");
            tokio::pin!(a);
            assert!(matches!(a.as_mut().poll(&mut cx), Poll::Pending));
        }

        g.endpoint
            .close_session(&g.session, CloseReason::Error, false)
            .await;
        assert!(
            matches!(
                Pin::new(&mut g.bond).poll_write(&mut cx, b"NEW-B"),
                Poll::Ready(Err(_))
            ),
            "a write pending across termination must surface an error, never silent success"
        );

        release_gate(&open, &write_waker);
        assert!(wait_for_wire(&g.sink, b"filler").await);
        assert!(!wire_contains(&g.sink, b"CANCELLED-A"));
        assert!(!wire_contains(&g.sink, b"NEW-B"));
        assert_eq!(
            g.session.outstanding_frames(),
            crate::endpoint::WRITER_QUEUE,
            "termination created obligations for unaccepted writes"
        );
    }

    /// E68 R6c: a real executor park must complete via wakeup, not manual
    /// re-polling. Poll once with a noop waker (registers the reservation
    /// under that waker), drop that future, then drive the SAME stream's
    /// next write from a spawned task with a real waker; releasing carrier
    /// capacity must wake and complete it exactly once with its own count.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn real_waker_completion_without_repolling() {
        use std::task::{Context, Poll, Waker};

        let mut g = gated_bond(67).await;
        let open = Arc::clone(&g.open);
        let write_waker = Arc::clone(&g.write_waker);
        let sink = Arc::clone(&g.sink);
        fill_queue(&g, crate::endpoint::WRITER_QUEUE).await;

        // First poll (noop waker): Pending, nothing admitted.
        {
            let waker = Waker::noop();
            let mut cx = Context::from_waker(waker);
            let a = g.bond.write(b"changed-waker");
            tokio::pin!(a);
            assert!(matches!(a.as_mut().poll(&mut cx), Poll::Pending));
        }

        // Second write driven by a real task waker (changed waker).
        let mut bond = g.bond;
        let handle = tokio::spawn(async move {
            let n = bond.write(b"changed-waker").await.unwrap();
            (n, bond)
        });
        // Let the spawned task reach its pending poll (state-based sync:
        // the reservation exists once the task is parked; yield until the
        // carrier queue is still exactly full and no frame was admitted).
        for _ in 0..100 {
            if g.session.outstanding_frames() == crate::endpoint::WRITER_QUEUE {
                tokio::task::yield_now().await;
            } else {
                break;
            }
        }
        assert!(
            !handle.is_finished(),
            "spawned write finished before capacity was released"
        );
        release_gate(&open, &write_waker);

        let (n, _bond) = tokio::time::timeout(Duration::from_secs(5), handle)
            .await
            .expect("real-waker write never completed (lost wakeup?)")
            .unwrap();
        assert_eq!(n, b"changed-waker".len());
        assert!(
            wait_for_wire(&sink, b"changed-waker").await,
            "accepted payload never reached the wire"
        );
        let wire = sink.lock().unwrap().clone();
        let frames = data_payloads(&wire).await;
        assert_eq!(
            payload_count(&frames, b"changed-waker"),
            1,
            "woken write must be accepted exactly once"
        );
    }
}
