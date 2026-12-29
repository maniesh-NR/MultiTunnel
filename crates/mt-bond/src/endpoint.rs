//! The bond endpoint: carriers, sessions, scheduling, reliability.
//!
//! ONE implementation serves both ends (D17): the client wraps it in
//! [`crate::outbound::BondOutbound`] (sessions opened by the app), the
//! daemon wraps it in [`crate::daemon`] (sessions opened by OPEN frames
//! and dialed toward real targets). Everything symmetric — DATA, ACK,
//! CLOSE, PING/PONG — is handled here; only OPEN processing differs
//! (`is_server`).
//!
//! Sequencing rules (see `frame.rs` docs):
//! - A session's frames are numbered per DIRECTION starting at seq 0.
//!   Client→server: seq 0 is OPEN (target address payload), DATA follows
//!   from seq 1. Server→client: DATA from seq 0.
//! - CLOSE is fire-and-forget (not sequenced): the stall timeout is the
//!   backstop when a CLOSE is lost with a dying carrier.
//! - ACK is cumulative per session: "received in order through seq".
//!
//! Reliability model:
//! - The sender keeps sent-but-unacked frames (encoded bytes + the carrier
//!   they were queued on). A carrier death replays exactly the frames
//!   tagged to the dead carrier on live carriers; the receiver's
//!   [`ReorderBuffer`] drops the duplicates.
//! - Flow control is TCP-native: writer channels are bounded, so a
//!   congested carrier applies backpressure to `send_data` awaits, which
//!   propagates to the app socket. Inbound delivery uses an UNBOUNDED
//!   channel with a byte cap ([`APP_BACKLOG_CAP`]) — a session whose app
//!   stops draining is closed (`CloseReason::Error`) rather than
//!   head-of-line blocking the carrier readers of other sessions.
//!
//! Lock discipline: `std` locks only, NEVER held across an await
//! (poison-tolerant unwraps per the repo rule).

use std::collections::BTreeMap;
use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::task::{Context, Poll};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use tokio::io::AsyncWriteExt as _;
use tokio::sync::{mpsc, watch, Notify};

use mt_net::{Outbound, ProxyStream};

use crate::compression::{
    self, AdaptiveState, BondCompression, BypassReason, CompressionRequest, CompressionSnapshot,
    DirectionCounters, Negotiated, ServerCaps,
};
use crate::frame::{self, CloseReason, Frame, Kind};
use crate::reorder::{ReorderBuffer, ReorderError};

/// Per-session reorder byte cap (S14: 4 → 16 MiB). Capacity-aware
/// scheduling can briefly outrun a slow carrier during saturation
/// shifts; the new overflow path (see [`Endpoint::session_inbound`])
/// turns a would-be overflow into carrier backpressure instead of a
/// hard session error, so a larger cap just buys more shift tolerance.
pub const REORDER_CAP: usize = 16 * 1024 * 1024;
/// Undrained inbound backlog tolerated before a session is failed.
pub const APP_BACKLOG_CAP: usize = 16 * 1024 * 1024;
/// No in-order delivery progress for this long (with a gap open) → stall.
pub const STALL_TIMEOUT: Duration = Duration::from_secs(10);
/// Carrier keepalive probe cadence.
pub const PING_INTERVAL: Duration = Duration::from_secs(5);
/// No frame received from a carrier for this long → dead (half-open).
pub const PONG_TIMEOUT: Duration = Duration::from_secs(20);
/// Frames queued per carrier writer (16 KiB payloads → ~4 MiB in flight).
pub const WRITER_QUEUE: usize = 256;
/// Sweeper cadence (pings, liveness, stall + backlog checks). Since S14
/// this is ALSO the per-carrier delivery-rate report cadence: every
/// sweep, each endpoint pings each carrier carrying its measured inbound
/// rate, so both schedulers converge on capacity-proportional spreading
/// within ~2–3 s.
pub const SWEEP_INTERVAL: Duration = Duration::from_secs(1);
/// Daemon: dial budget for one target.
pub const DIAL_TIMEOUT: Duration = Duration::from_secs(10);
/// Server: maximum concurrent sessions per bond (resource bound).
pub const MAX_SESSIONS_PER_BOND: usize = 4096;
/// Server: a session whose OPEN never completes in order within this long
/// is a zombie (e.g. late DATA for an already-closed id) — closed.
pub const PENDING_OPEN_TIMEOUT: Duration = Duration::from_secs(10);
/// S26: total grace the close path (the flush window AND the CLOSE
/// delivery window) may spend waiting through a carrier blackout. Sized
/// to cover several full respawn + verify cycles (dial budget +
/// `VERIFY_PONG_TIMEOUT` + the sweep): both windows used to be hard-
/// boxed at 3 s (`CLOSE_FLUSH_TIMEOUT`, retired by this constant), and a
/// blackout that outlived them —
/// exactly what a slow runner's respawn costs — left the CLOSE unqueued
/// while a fully-caught-up peer (no reorder gap, so its stall sweeper
/// never fires) waited for an EOF that never came.
pub const CLOSE_GRACE_TIMEOUT: Duration = Duration::from_secs(30);
/// Client: carrier respawn attempts after a carrier dies.
pub const CARRIER_RESPAWN_ATTEMPTS: u32 = 3;
/// Client: backoff between respawn attempts.
pub const CARRIER_RESPAWN_BACKOFF: Duration = Duration::from_secs(2);
/// Client: how long a fresh carrier has to prove itself with a PING/PONG
/// round trip before it is considered dead (S11). Xray's SOCKS inbound
/// replies "connected" BEFORE the upstream tunnel is established, so a
/// just-dialed carrier is PHANTOM-LIVE when the merge daemon is absent or
/// the server's Xray freedom policy blackholes the merge port — bytes
/// queued into it vanish. The pong is the honest "carrier works" signal.
pub const VERIFY_PONG_TIMEOUT: Duration = Duration::from_secs(5);
/// S21 P1: ACK coalescing — send a cumulative ACK immediately once this
/// many frames advanced since the last ACK (otherwise ≤20 ms / heartbeat).
pub const ACK_COALESCE_FRAMES: usize = 8;
/// S21 P1: max age of an unflushed cumulative ACK.
pub const ACK_COALESCE_WINDOW: Duration = Duration::from_millis(20);
/// S21 P1: max frames the carrier writer batches into ONE vectored write.
pub const WRITE_BATCH_MAX: usize = 16;
/// S26: how many times [`Endpoint::pick_carrier`] re-snapshots when the
/// carrier it picked dies between the usable-set snapshot and the
/// handoff (a torn pick). After the budget, `None` is returned — a
/// death storm that beats the budget is indistinguishable from
/// "all carriers dead" and the callers' own retry loops + the
/// stranded-frame replay (sweeper step 0) resolve it.
const PICK_REPICK_BUDGET: usize = 4;
/// S26: `unacked` tag of a PARKED frame — one whose carrier died before
/// a live carrier could take it over. Never a real carrier table index,
/// so every sweep reads it as stranded and replays it onto the first
/// usable carrier (see [`Endpoint::replay_stranded`]).
const PARKED_CARRIER: usize = usize::MAX;
/// S26: generation paired with [`PARKED_CARRIER`] (never matches a live
/// carrier's generation).
const PARKED_GENERATION: u64 = u64::MAX;
/// S26 follow-up (D.7): per-session cap on PARKED frames — frames parked
/// in a total blackout bypass the bounded writer-channel backpressure
/// (`WRITER_QUEUE` only throttles frames actually queued onto a carrier),
/// so an app that keeps writing into a dead bond parked without bound.
/// A healthy bond NEVER parks (a park needs `pick_carrier() == None`,
/// i.e. no usable carrier at that instant), so this cap cannot trip on a
/// legitimate large transfer. At [`frame::MAX_PAYLOAD`] per frame the cap
/// bounds the parked backlog at ≈ 16 MiB per session — the same budget as
/// [`REORDER_CAP`] and [`APP_BACKLOG_CAP`] on the receiving side. When the
/// cap trips the session is FAILED with `CloseReason::Error` and the
/// write surfaces an error to the app — a clearly defined failure, never
/// a silent discard (the parked frames that made it in are still flushed
/// when a carrier returns).
const PARKED_FRAME_CAP: usize = 1024;

/// S26: a carrier-death report — the dying carrier's slot index plus
/// GENERATION (a respawn REPLACES the slot, so the index alone cannot say
/// which carrier died) and the reason.
type DeathReport = (usize, u64, &'static str);
/// S26: one unacked frame — the carrying carrier's slot index plus
/// GENERATION, and the encoded bytes (see [`Session::unacked`]).
type UnackedFrame = (usize, u64, Vec<u8>);

/// Inbound message delivered to a session consumer (app side or daemon pump).
#[derive(Debug)]
pub enum Inbound {
    /// The session's OPEN frame (server side, always the first in-order
    /// delivery, seq 0).
    Opened(mt_net::TargetAddr),
    /// In-order payload bytes.
    Data(Vec<u8>),
    /// The session ended (peer CLOSE, stall, backlog or teardown).
    Eof(CloseReason),
}

/// Live stats of one carrier (client status rows + diagnostics).
#[derive(Debug, Clone)]
pub struct CarrierSnapshot {
    pub idx: usize,
    pub name: String,
    pub alive: bool,
    /// Last PING round trip (wire bytes incl. framing).
    pub rtt_ms: Option<u32>,
    pub bytes_up: u64,
    pub bytes_down: u64,
}

/// Poison-tolerant std Mutex lock (repo rule).
fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// S26/E58: insert a frame into the replay map UNLESS a cumulative ACK
/// already confirmed it. The frontier check and the insert happen under
/// the SAME map lock, so an ACK racing this insert either is observed by
/// the check or retires the entry in its own locked section. A confirmed
/// sequence can therefore never be resurrected into the obligation map
/// (which would keep re-sending data the peer already has).
fn track_unconfirmed(session: &Session, seq: u64, carrier: usize, generation: u64, bytes: Vec<u8>) {
    let mut unacked = lock(&session.unacked);
    if seq >= session.confirmed_through() {
        unacked.insert(seq, (carrier, generation, bytes));
    }
}

/// E60: one in-flight carrier-capacity reservation for
/// [`Endpoint::poll_accept_frame`]. Payload-independent by construction: the
/// future owns only a cloned queue sender and yields a reserved slot; it
/// holds no caller bytes and no sequence. Dropping it releases the
/// reservation (or abandons the acquire) without accepting anything, which
/// is what makes a cancelled pending write commit nothing.
pub(crate) struct PendingCapacity {
    fut: Pin<Box<dyn Future<Output = anyhow::Result<ReservedSlot>> + Send>>,
}

/// E60: capacity on one carrier, reserved before any payload is accepted.
/// `permit.send(..)` (synchronous, infallible) hands the encoded frame to
/// that carrier's bounded writer queue at acceptance time.
pub(crate) struct ReservedSlot {
    idx: usize,
    generation: u64,
    permit: tokio::sync::mpsc::OwnedPermit<Vec<u8>>,
    /// E60 review F2: the carrier object the slot was reserved on, retained
    /// so acceptance can charge `queued`/`assigned` exactly like
    /// `send_bytes` does (the writer task decrements `queued` per batch;
    /// skipping the charge would wrap the counter).
    carrier: Arc<Carrier>,
}

/// Wall-clock milliseconds (ping timestamps; sender-side comparison only).
fn now_millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

// ---------------------------------------------------------------------------
// Carrier
// ---------------------------------------------------------------------------

/// Shared stats + writer handle of one carrier connection.
struct Carrier {
    idx: usize,
    /// S26: identity of THIS carrier object within its slot. Death
    /// reports and unacked-frame tags carry it: a respawn REPLACES the
    /// slot's carrier, and without an identity check a stale report from
    /// the replaced carrier's tasks (or a frame still tagged to it)
    /// would act on the fresh occupant — killing healthy replacements
    /// (the respawn storm behind the documented runner flake) or hiding
    /// stranded frames as in-flight.
    generation: u64,
    name: String,
    tx: mpsc::Sender<Vec<u8>>,
    /// The engine through which this stream was opened, if supervised.
    origin: Option<(Arc<dyn Outbound>, u64)>,
    /// Cancel both halves, including a stalled HELLO or write.
    retired: watch::Sender<bool>,
    alive: AtomicBool,
    /// S11: true once this carrier PROVED itself with a PING/PONG round
    /// trip (client side). The server marks carriers verified at attach
    /// (it has no dial-phantom problem: freedom hands it the stream).
    verified: AtomicBool,
    rtt_ms: AtomicU32,
    /// Wire bytes written (header + payload) — status accounting.
    bytes_up: AtomicU64,
    bytes_down: AtomicU64,
    /// Millis of the last frame received on this carrier (liveness).
    last_rx_ms: AtomicU64,
    /// S11: bytes handed to the writer channel but not yet flushed to the
    /// socket — the carrier's live BACKPRESSURE. `send_bytes` increments,
    /// the writer task decrements after each socket write. A carrier whose
    /// socket keeps up hovers near zero; a bottlenecked one grows.
    queued: AtomicU64,
    /// S14: total bytes handed to the writer (every frame kind). The
    /// sweeper differences this counter into an EWMA ASSIGNMENT rate —
    /// the scheduler's offer side.
    assigned: AtomicU64,
    /// S14: peer-reported inbound rate on this carrier (bytes/s) — the
    /// rate at which the far end actually RECEIVES on this path, i.e. the
    /// carrier's measured delivery capacity. Updated from the report
    /// piggybacked on received PINGs; 0 until the first report (an old
    /// peer never reports — the scheduler then falls back to the S12
    /// writer-queue scoring).
    deliver_bps: AtomicU64,
    /// E95 (Phase E): independent forwarding health from the per-engine
    /// payload probe. A process can be alive while its forwarding path is
    /// unusable; this gate removes the carrier from scheduling without
    /// respawning the engine, and re-admits it after verified recovery.
    forwarding_ok: AtomicBool,
}

impl Carrier {
    fn new(generation: u64, idx: usize, name: String, tx: mpsc::Sender<Vec<u8>>) -> Arc<Self> {
        Arc::new(Self {
            idx,
            generation,
            name,
            tx,
            origin: None,
            retired: watch::channel(false).0,
            alive: AtomicBool::new(true),
            verified: AtomicBool::new(false),
            rtt_ms: AtomicU32::new(0),
            bytes_up: AtomicU64::new(0),
            bytes_down: AtomicU64::new(0),
            last_rx_ms: AtomicU64::new(now_millis()),
            queued: AtomicU64::new(0),
            assigned: AtomicU64::new(0),
            deliver_bps: AtomicU64::new(0),
            forwarding_ok: AtomicBool::new(true),
        })
    }

    fn alive(&self) -> bool {
        self.alive.load(Ordering::Relaxed)
    }

    /// Schedulable: the transport is up AND the carrier proved its tunnel
    /// (client verify-pong). Frames are never queued into a carrier that
    /// has not proven the merge daemon actually receives them.
    fn usable(&self) -> bool {
        self.alive()
            && self.verified.load(Ordering::Relaxed)
            && self.forwarding_ok.load(Ordering::Relaxed)
            && self.current()
    }

    fn current(&self) -> bool {
        self.origin
            .as_ref()
            .is_none_or(|(link, generation)| link.traffic_generation() == Some(*generation))
    }

    fn retire(&self) -> bool {
        let was_alive = self.alive.swap(false, Ordering::Relaxed);
        self.retired.send_replace(true);
        was_alive
    }
}

// ---------------------------------------------------------------------------
// S11 carrier scheduling (pure)
// ---------------------------------------------------------------------------

/// Scheduler snapshot of one LIVE carrier (the pure picker's input).
#[derive(Debug, Clone, Copy)]
struct CarrierSlot {
    /// Carrier slot index == link index == the user's adapter priority
    /// order (links are built one per bonded adapter, in settings order).
    idx: usize,
    /// Bytes queued for the socket writer (the live backpressure).
    queued: u64,
    /// Last PING round trip in ms (0 = no sample yet).
    rtt_ms: u32,
    /// S14: EWMA of this carrier's ASSIGNMENT rate (bytes/s) — what the
    /// scheduler has been handing it.
    assign_bps: f64,
    /// S14: peer-reported DELIVERY rate (bytes/s) — what the far end
    /// actually receives on this carrier (0 = no report yet).
    deliver_bps: f64,
}

/// S14 relative-load score: assignment rate over delivered rate. ≈1.0
/// means the carrier is keeping up with what it is handed; >1.0 means
/// its path cannot drain the offered rate (over-committed). Carriers
/// without a report are probed up to [`PROBE_BPS`] before they look
/// busy. The equilibrium of min-score scheduling is every carrier
/// carrying ≈ its own capacity — the aggregate throughput is the SUM of
/// the paths instead of the pace of the slowest one.
fn carrier_score(slot: &CarrierSlot) -> f64 {
    slot.assign_bps / slot.deliver_bps.max(PROBE_BPS)
}

/// S18 (ECF, Lim et al. 2017): the EARLIEST-COMPLETION estimate for one
/// frame on this carrier, in milliseconds — the sampled RTT plus the time
/// the already-queued backlog needs to drain at the peer-reported delivery
/// rate. Scheduling by this (instead of raw RTT) stops the pile-up the
/// classic minRTT scheduler suffers when every frame lands on the
/// low-RTT path regardless of its backlog: a low-RTT carrier with a deep
/// queue LOSES to a slightly-slower one that is empty.
fn ecf_completion_ms(slot: &CarrierSlot) -> f64 {
    let drain_ms = 1000.0 * slot.queued as f64 / slot.deliver_bps.max(PROBE_BPS);
    f64::from(slot.rtt_ms) + drain_ms
}

/// S18 (BLEST, Ferlin et al. 2016): a carrier whose writer queue needs
/// longer than this to drain is BLOCKED for the `Balanced` picker — the
/// frame that would ride it stalls the peer's reorder buffer
/// (head-of-line blocking) while the same frame on a faster carrier
/// completes sooner. BLEST's send-window guard, expressed in drain time.
pub const BALANCED_DRAIN_CAP_MS: f64 = 250.0;

/// A carrier whose writer queue exceeds this many BYTES counts as
/// SATURATED for the `Priority` policy — its socket provably cannot keep
/// up with the offered rate. 512 KiB ≈ 8 max-size frames: a healthy
/// carrier hovers near zero, a bottlenecked one grows without bound, so
/// the spill decision lands within a fraction of a second at any real
/// rate difference.
pub const PRIORITY_QUEUE_HIGH_WATER: u64 = 512 * 1024;
/// S14 scheduler score floor (bytes/s): while a carrier has no
/// peer-reported delivery rate (fresh carrier, or an old peer that does
/// not send reports), it is PROBED up to this rate before its score
/// makes it look busy.
pub const PROBE_BPS: f64 = 32.0 * 1024.0;
/// S14 `Priority` spill ratio: a carrier counts as saturated once its
/// EWMA assignment rate exceeds its peer-reported delivery rate by
/// ≥ 15 % (a little margin avoids flapping on report jitter).
pub const PRIORITY_SPILL_RATIO: f64 = 1.15;
/// S14 EWMA smoothing per 1 s sweep for the assignment/inbound rates.
pub const RATE_EWMA_ALPHA: f64 = 0.5;
/// S14: pause granularity when an inbound frame would overflow the
/// reorder buffer (the reader holds the frame; the carrier's TCP
/// backpressure throttles the sender while the gap drains).
pub const REORDER_PAUSE: Duration = Duration::from_millis(100);
/// S14: per-frame reorder-overflow pause budget. When it expires the
/// frame is inserted anyway (soft cap — the overshoot is at most one
/// frame per budget window; the stall sweeper closes a truly stuck
/// session long before this accumulates).
pub const REORDER_PAUSE_MAX: Duration = Duration::from_secs(5);

/// Pure carrier pick (the D17 round-robin, made policy-aware in S11,
/// capacity-aware in S14). Returns the SLOT INDEX to send the next
/// frame on:
/// - `Failover`       — first live carrier (idx order).
/// - `RoundRobin`     — rotate over live carriers (cursor).
/// - `LowestLatency`  — best sampled RTT (known beats unknown, ties keep
///   the earlier carrier).
/// - `Balanced`       — least relative load (assignment rate ÷ the
///   peer-reported delivery rate); ties rotate via the cursor. A fast
///   adapter reports a high delivery rate and absorbs frames in
///   proportion to its capacity; an adapter whose reported rate lags its
///   assignment (a saturated uplink/downlink) is bypassed until it
///   catches up. With NO reports at all (old peer) this degrades to the
///   S12 least-queued-writer behavior.
/// - `Priority`       — first carrier in USER ORDER that is neither
///   over-reported (score < [`PRIORITY_SPILL_RATIO`]) nor writer-backed-up
///   ([`PRIORITY_QUEUE_HIGH_WATER`]); when every carrier is saturated,
///   the least-loaded one takes the excess.
fn pick_carrier_index(
    policy: mt_net::MergePolicy,
    slots: &[CarrierSlot],
    cursor: &mut u64,
) -> Option<usize> {
    if slots.is_empty() {
        return None;
    }
    match policy {
        mt_net::MergePolicy::Failover => Some(slots[0].idx),
        mt_net::MergePolicy::RoundRobin => {
            let s = slots[(*cursor % slots.len() as u64) as usize];
            *cursor = cursor.wrapping_add(1);
            Some(s.idx)
        }
        mt_net::MergePolicy::LowestLatency => {
            // S18 (ECF): with delivery-rate reports, "lowest latency" is
            // EARLIEST COMPLETION — RTT + queue drain time — so a deep
            // backlog on the fastest path correctly loses to an empty
            // slower one. Without reports this stays the S11 sampled-RTT
            // behavior (known beats unknown, ties keep the earlier slot).
            if slots.iter().any(|s| s.deliver_bps > 0.0) {
                let mut best = 0;
                for i in 1..slots.len() {
                    if ecf_completion_ms(&slots[i]) < ecf_completion_ms(&slots[best]) {
                        best = i;
                    }
                }
                return Some(slots[best].idx);
            }
            let mut best = 0;
            for i in 1..slots.len() {
                let (b, c) = (slots[best], slots[i]);
                let b_known = b.rtt_ms > 0;
                let c_known = c.rtt_ms > 0;
                if (c_known && !b_known) || (c_known == b_known && c.rtt_ms < b.rtt_ms) {
                    best = i;
                }
            }
            Some(slots[best].idx)
        }
        mt_net::MergePolicy::Balanced => {
            if slots.iter().all(|s| s.deliver_bps <= 0.0) {
                // No reports (old peer): the S12 behavior — least writer
                // backpressure, ties rotating like round-robin.
                let min = slots.iter().map(|s| s.queued).min().expect("non-empty");
                let tied: Vec<usize> = (0..slots.len())
                    .filter(|&i| slots[i].queued == min)
                    .collect();
                let pick = tied[(*cursor % tied.len() as u64) as usize];
                *cursor = cursor.wrapping_add(1);
                return Some(slots[pick].idx);
            }
            // Capacity-aware: least relative load; ties rotate. S18 (BLEST,
            // Ferlin et al. 2016): among the carriers TIED at the minimum
            // score, one whose writer queue needs > BALANCED_DRAIN_CAP_MS
            // to drain is skipped — scheduling onto it delays the frame
            // behind the backlog and stalls the peer's reorder buffer
            // (head-of-line blocking) while a same-score carrier is empty.
            // The refinement only narrows the tied set: when every tied
            // carrier is backed up (or a single leader holds the minimum),
            // the S14 semantics stand untouched — a deep queue alone never
            // disqualifies the score leader, because queue depth is not a
            // saturation signal (the S14 lesson).
            let min = slots
                .iter()
                .map(carrier_score)
                .fold(f64::INFINITY, f64::min);
            let mut tied: Vec<usize> = (0..slots.len())
                .filter(|&i| (carrier_score(&slots[i]) - min).abs() < f64::EPSILON)
                .collect();
            let eligible: Vec<usize> = tied
                .iter()
                .copied()
                .filter(|&i| {
                    1000.0 * slots[i].queued as f64 / slots[i].deliver_bps.max(PROBE_BPS)
                        <= BALANCED_DRAIN_CAP_MS
                })
                .collect();
            if !eligible.is_empty() {
                tied = eligible;
            }
            let pick = tied[(*cursor % tied.len() as u64) as usize];
            *cursor = cursor.wrapping_add(1);
            Some(slots[pick].idx)
        }
        mt_net::MergePolicy::Priority => {
            if slots.iter().all(|s| s.deliver_bps <= 0.0) {
                // No reports (old peer): the S12 behavior.
                for s in slots {
                    if s.queued < PRIORITY_QUEUE_HIGH_WATER {
                        return Some(s.idx);
                    }
                }
                return slots.iter().min_by_key(|s| s.queued).map(|s| s.idx);
            }
            for s in slots {
                if carrier_score(s) < PRIORITY_SPILL_RATIO && s.queued < PRIORITY_QUEUE_HIGH_WATER {
                    return Some(s.idx);
                }
            }
            slots
                .iter()
                .min_by(|a, b| {
                    carrier_score(a)
                        .partial_cmp(&carrier_score(b))
                        .unwrap_or(std::cmp::Ordering::Equal)
                })
                .map(|s| s.idx) // every carrier saturated → least relative load
        }
    }
}

// ---------------------------------------------------------------------------
// Session (one end's half of a multiplexed stream)
// ---------------------------------------------------------------------------

/// One session as seen by this endpoint.
pub(crate) struct Session {
    pub id: u32,
    /// Outbound direction (my DATA): next seq to assign.
    next_seq: AtomicU64,
    /// S26/E58: cumulative acknowledgment frontier - every seq BELOW this
    /// value was confirmed by a valid cumulative ACK. Monotonic and
    /// independent of the replay map's contents: a frame temporarily
    /// removed for retransmission is still outstanding here.
    acked_seq: AtomicU64,
    /// S26/E58: write-admission linearization. `None` = the write side is
    /// open; `Some(boundary)` = sealed, where `boundary` is the exclusive
    /// final sequence boundary. Sequence assignment and sealing share this
    /// lock, so no frame can be admitted after the boundary is captured.
    admission: Mutex<Option<u64>>,
    /// Sent-but-unacked frames: seq → (carrier idx, carrier generation,
    /// encoded bytes). The generation identifies WHICH carrier object
    /// the frame was queued into (S26): a slot's carrier is REPLACED on
    /// respawn, so the slot index alone cannot tell an in-flight frame
    /// (its carrier still occupies the slot) from a stranded one (its
    /// carrier is gone — replaced or dead).
    unacked: Mutex<BTreeMap<u64, UnackedFrame>>,
    /// Inbound direction (their DATA): reorder + delivery.
    reorder: Mutex<ReorderBuffer>,
    /// Last in-order delivery (stall detection).
    last_progress: Mutex<Instant>,
    /// S21 P1: cumulative-ACK coalescing state (see `session_inbound`).
    ack_coalesce: Mutex<AckCoalescer>,
    /// Delivery channel (unbounded; backlog-capped by the sweeper). The
    /// RECEIVER lives in the session until its consumer takes it: the
    /// client's `BondStream` gets it at `open_local_session`, the daemon
    /// pump takes it when the new-session notifier fires.
    inbound_tx: mpsc::UnboundedSender<Inbound>,
    inbound_rx: Mutex<Option<mpsc::UnboundedReceiver<Inbound>>>,
    #[cfg(test)]
    close_rx_after_next_data: AtomicBool,
    /// Bytes queued for the app that the app has not read yet.
    backlog: AtomicUsize,
    /// Server-side: session creation time (pending-open zombie sweep).
    created: Mutex<Option<Instant>>,
    /// True once the inbound OPEN (server) has been delivered.
    opened_delivered: AtomicBool,
    /// The local app half-closed its write side (client: no more DATA
    /// will be sent; the read side keeps flowing until the peer's CLOSE).
    pub write_closed: AtomicBool,
    closed: AtomicBool,
    /// Notifies the session pump that the peer half-closed (no more
    /// forward DATA will arrive). The pump shuts down its target write
    /// side and returns Eof so the session pump waits for the reverse
    /// pump to finish, then performs a clean full close.
    pub(crate) half_close_notify: Notify,
    /// E72: per-session compression snapshot (immutable after creation on
    /// the client; on the server decided once at OPEN delivery from the
    /// bind tag). The ONLY encode/decode branch source for this session.
    comp: Mutex<Negotiated>,
    /// E72: sender-local adaptive state for this session's send direction.
    send_adaptive: Mutex<AdaptiveState>,
    /// E68 R1: level-triggered termination flag, set by `finish_close`
    /// when this session instance is terminally claimed. Daemon pumps
    /// race their target I/O against `changed()` on a subscription (and
    /// check the level first), so a pump parked in target read/write
    /// still ends when the session terminates - with no lost wakeup
    /// regardless of whether termination precedes subscription.
    pub(crate) terminated_tx: watch::Sender<bool>,
}

/// S21 P1: coalesces cumulative ACKs (one 24-byte ACK per DATA frame
/// doubled the frame count, re-ran the carrier scheduler per frame and let
/// control frames contend with bulk DATA in the bounded writer queue).
/// The ACK latency stays bounded: CLOSE handling and the 1 s PING heartbeat
/// flush whatever is pending.
#[derive(Default)]
struct AckCoalescer {
    /// Latest cumulative ack seq NOT yet sent (None = nothing pending).
    pending: Option<u64>,
    /// When the first pending ack arrived (reset on every flush).
    since: Option<Instant>,
    /// Last cumulative ack seq actually SENT.
    last_sent: u64,
}

#[derive(Default)]
struct SessionRegistry {
    active: HashMap<u32, Arc<Session>>,
    // Only final CLOSE tasks inside their bounded delivery window. Reusing
    // an ID revokes the previous task's permission to enqueue, permanently.
    pending_close: HashMap<u32, Arc<Session>>,
}

fn owns(map: &HashMap<u32, Arc<Session>>, session: &Arc<Session>) -> bool {
    map.get(&session.id)
        .is_some_and(|owner| Arc::ptr_eq(owner, session))
}

impl SessionRegistry {
    fn insert(&mut self, session: &Arc<Session>) {
        self.pending_close.remove(&session.id);
        self.active.insert(session.id, Arc::clone(session));
    }

    fn remove_active(&mut self, session: &Arc<Session>) -> bool {
        if !owns(&self.active, session) {
            return false;
        }
        self.active.remove(&session.id);
        true
    }
}

impl Session {
    fn new(id: u32) -> Arc<Self> {
        Self::with_compression(id, Negotiated::legacy())
    }

    /// E72: a session carrying a compression snapshot. The send-direction
    /// adaptive state is seeded from the snapshot's send DirCfg — but the
    /// sender does not know `is_server` here (the client sends `up`, the
    /// server sends `down`); both directions carry the same codec/levels
    /// in v1, so seeding from `up` is exact, and `set_comp_snapshot`
    /// re-seeds on the server once the direction is known.
    fn with_compression(id: u32, negotiated: Negotiated) -> Arc<Self> {
        let send_adaptive = AdaptiveState::new(&negotiated.up, negotiated.adaptive);
        Self::with_compression_inner(id, negotiated, send_adaptive)
    }

    fn with_compression_inner(
        id: u32,
        negotiated: Negotiated,
        send_adaptive: AdaptiveState,
    ) -> Arc<Self> {
        let (tx, rx) = mpsc::unbounded_channel();
        Arc::new(Self {
            id,
            comp: Mutex::new(negotiated),
            send_adaptive: Mutex::new(send_adaptive),
            next_seq: AtomicU64::new(0),
            acked_seq: AtomicU64::new(0),
            admission: Mutex::new(None),
            unacked: Mutex::new(BTreeMap::new()),
            reorder: Mutex::new(ReorderBuffer::new(REORDER_CAP)),
            last_progress: Mutex::new(Instant::now()),
            inbound_tx: tx,
            inbound_rx: Mutex::new(Some(rx)),
            #[cfg(test)]
            close_rx_after_next_data: AtomicBool::new(false),
            backlog: AtomicUsize::new(0),
            created: Mutex::new(None),
            ack_coalesce: Mutex::new(AckCoalescer::default()),
            opened_delivered: AtomicBool::new(false),
            write_closed: AtomicBool::new(false),
            closed: AtomicBool::new(false),
            half_close_notify: Notify::new(),
            terminated_tx: watch::channel(false).0,
        })
    }

    pub fn closed(&self) -> bool {
        self.closed.load(Ordering::Relaxed)
    }

    /// E68 R1: a fresh termination subscription for a pump task. The
    /// current level is readable via `borrow()` (level-triggered: a
    /// termination that already fired is visible immediately), and
    /// `changed()` wakes on the flip.
    pub(crate) fn terminated_rx(&self) -> watch::Receiver<bool> {
        self.terminated_tx.subscribe()
    }

    /// S26/E58: record a cumulative ACK "received in order through `seq`".
    /// Monotonic (a lower or duplicate ACK can never regress progress) and
    /// validated against the ADMITTED frontier: an ACK for a sequence this
    /// session never assigned is ignored, so a corrupt/hostile high ACK
    /// cannot confirm (or wipe) undelivered data. The replay map is
    /// deliberately not consulted: retransmission ownership cannot change
    /// what has been confirmed.
    fn acknowledge(&self, seq: u64) {
        let admitted = self.next_seq.load(Ordering::Acquire);
        if seq >= admitted {
            return;
        }
        self.acked_seq.fetch_max(seq + 1, Ordering::AcqRel);
    }

    /// Every seq strictly below this value is confirmed.
    fn confirmed_through(&self) -> u64 {
        self.acked_seq.load(Ordering::Acquire)
    }

    /// The app drained `n` backlog bytes (backlog-cap accounting).
    pub fn account_read(&self, n: usize) {
        self.backlog.fetch_sub(n, Ordering::Relaxed);
    }

    /// E72: this session's compression snapshot.
    pub(crate) fn comp_snapshot(&self) -> Negotiated {
        *lock(&self.comp)
    }

    /// E72: install the negotiated snapshot (server: once, at OPEN
    /// delivery, before any DATA of this session is delivered; also
    /// re-seeds the send adaptive state for the server's send direction).
    pub(crate) fn set_comp_snapshot(&self, negotiated: Negotiated, is_server: bool) {
        let dir = negotiated.send_dir(is_server);
        *lock(&self.send_adaptive) = AdaptiveState::new(&dir, negotiated.adaptive);
        *lock(&self.comp) = negotiated;
    }

    /// E72: logical chunk cap for this session — MAX_PAYLOAD-1 when a
    /// codec is negotiated (leaves room for the 1-byte discriminator),
    /// else the legacy MAX_PAYLOAD (byte-identical legacy framing).
    pub(crate) fn chunk_cap(&self) -> usize {
        if self.comp_snapshot().codec().is_some() {
            frame::MAX_PAYLOAD - 1
        } else {
            frame::MAX_PAYLOAD
        }
    }

    /// Test-only: frames still owned by the replay map (0 = nothing
    /// outstanding). Used by the outbound state-machine tests to prove a
    /// resumed write is not submitted twice.
    #[cfg(test)]
    pub(crate) fn outstanding_frames(&self) -> usize {
        lock(&self.unacked).len()
    }
}

// ---------------------------------------------------------------------------
// Endpoint
// ---------------------------------------------------------------------------

/// S21 P1: vectored write-all — pushes a batch of encoded frames through
/// ONE `write_vectored` call (looping over partial writes; kernels rarely
/// partial-write a batch that fits the socket buffer). Falls back to a
/// plain `write_all` for the common single-frame case.
async fn write_all_vectored(
    w: &mut tokio::io::WriteHalf<ProxyStream>,
    batch: Vec<Vec<u8>>,
) -> std::io::Result<()> {
    use std::collections::VecDeque;
    use std::io::{ErrorKind, IoSlice};
    let mut parts: VecDeque<Vec<u8>> = batch.into();
    parts.retain(|b| !b.is_empty());
    while !parts.is_empty() {
        if parts.len() == 1 {
            w.write_all(parts.front().expect("non-empty")).await?;
            return Ok(());
        }
        let slices: Vec<IoSlice> = parts.iter().map(|b| IoSlice::new(b)).collect();
        let n = w.write_vectored(&slices).await?;
        if n == 0 {
            return Err(std::io::Error::new(
                ErrorKind::WriteZero,
                "vectored write made no progress",
            ));
        }
        let mut left = n;
        while left > 0 {
            let front_len = parts.front().expect("non-empty").len();
            if left >= front_len {
                left -= front_len;
                parts.pop_front();
            } else {
                let front = parts.front_mut().expect("non-empty");
                *front = front[left..].to_vec();
                left = 0;
            }
        }
    }
    Ok(())
}

/// S14 per-endpoint scheduler statistics, updated once per sweep from
/// the carriers' monotonic counters (the hot send path only touches the
/// atomics). Index == carrier idx; rebuilt when the carrier table
/// changes (a respawn replaces the Carrier, resetting its counters —
/// a counter that moves backwards is read as "reset", delta = current).
#[derive(Default)]
struct RateState {
    /// Previous `assigned` snapshot per carrier idx.
    prev_assigned: Vec<u64>,
    /// Previous `bytes_down` snapshot per carrier idx.
    prev_down: Vec<u64>,
    /// EWMA assignment rate (bytes/s) per carrier idx — the scheduler's
    /// offer side (read by [`Endpoint::pick_carrier`]).
    assign_ewma: Vec<f64>,
    /// EWMA inbound rate (bytes/s) per carrier idx — the value reported
    /// to the peer in the 1 s PINGs ("this is what I receive on you").
    inbound_ewma: Vec<f64>,
}

/// The bond endpoint shared by client and daemon.
pub(crate) struct Endpoint {
    pub bond_id: u32,
    pub is_server: bool,
    carriers: RwLock<Vec<Arc<Carrier>>>,
    rr: AtomicU64,
    /// S11: how `pick_carrier` spreads frames across live carriers (the
    /// user's merge policy, mapped onto carrier scheduling; the daemon
    /// side uses `Balanced` — capacity-proportional in BOTH directions,
    /// the user's priority order being a client concern).
    carrier_policy: mt_net::MergePolicy,
    /// S14: assignment/inbound rate EWMA state (sweeper-written,
    /// pick_carrier-read).
    rates: Mutex<RateState>,
    sessions: Mutex<SessionRegistry>,
    /// Monotonic LOCAL session id (client side; starts at 1).
    next_session_id: AtomicU32,
    /// Server mode: notifies the daemon pump of newly announced sessions.
    new_session_tx: Mutex<Option<mpsc::UnboundedSender<u32>>>,
    shutdown: watch::Sender<bool>,
    tasks: Mutex<Vec<tokio::task::JoinHandle<()>>>,
    /// Carrier-death reports (writer/reader tasks never await
    /// `carrier_died` directly — that would be an opaque-type cycle;
    /// the sweeper consumes these). Each report carries the GENERATION
    /// of the carrier whose task failed (S26): a respawn replaces the
    /// slot, and a stale report must not act on the fresh occupant.
    death_tx: mpsc::UnboundedSender<DeathReport>,
    death_rx: Mutex<Option<mpsc::UnboundedReceiver<DeathReport>>>,
    /// Client only: links carriers are dialed through + merge target.
    links: Vec<Arc<dyn Outbound>>,
    merge_target: Option<mt_net::TargetAddr>,
    next_ping_seq: AtomicU64,
    /// S26: monotonic carrier identity — every attached carrier (and
    /// every death report / unacked-frame tag) carries the generation of
    /// the carrier object it refers to (see [`Carrier::generation`]).
    next_generation: AtomicU64,
    /// A delayed PONG must never verify the replacement in the same slot.
    pending_verify: Mutex<HashMap<u64, (usize, u64)>>,
    repair: Vec<Notify>,
    pub(crate) payload_ok: AtomicBool,
    pub(crate) reprobe: Notify,
    /// E72: client compression request (OFF unless constructed with one).
    comp_request: CompressionRequest,
    /// E72: server operator permission (daemon `--compression`).
    comp_caps: ServerCaps,
    /// E72: bond-level negotiation state (first-wins install).
    bond_comp: Mutex<BondCompression>,
    /// E72: client's last sent offer + when (ACCEPT validation + the
    /// legacy-echo timeout).
    last_offer: Mutex<Option<(compression::Offer, Instant)>>,
    /// E74: last non-zero aggregate inbound goodput seen by the sweeper
    /// (0 = nothing measured yet); drives the unknown-vs-measured rate
    /// distinction in offer construction (`next_offer_rate`).
    comp_last_rate: AtomicU64,
    /// E72: endpoint-local compression telemetry counters (send =
    /// upload from the client's perspective; the daemon maintains the
    /// same counters but has no query surface in v1).
    comp_send_counters: Arc<DirectionCounters>,
    comp_recv_counters: Arc<DirectionCounters>,
    /// S26/E58 test-only: pauses ONE `replay_stranded` pass after it has
    /// TAKEN the last outstanding frame out of the replay map and before
    /// it re-inserts/re-sends it. This makes the remove→reinsert window
    /// (the window in which a concurrent flush can observe an empty map
    /// although a frame is still outstanding) reachable deterministically,
    /// without manufacturing any map state: the frame leaves the map
    /// through the production replay path.
    #[cfg(test)]
    replay_gate: Mutex<Option<ReplayGate>>,
}

/// S26/E58 test-only replay pause point (see [`Endpoint::replay_gate`]).
#[cfg(test)]
struct ReplayGate {
    /// Reports the seq taken out of the replay map.
    removed: tokio::sync::oneshot::Sender<u64>,
    /// Completing this releases the replay pass (reinsert + resend).
    resume: tokio::sync::oneshot::Receiver<()>,
}

impl Endpoint {
    /// Client-side endpoint with the carrier-scheduling policy (S11: the
    /// GUI's merge policy rides the bond — `Balanced` spreads frames by
    /// live writer backpressure, `Priority` fills carriers in user order
    /// until one backs up; `RoundRobin` is the stock behavior).
    /// E72: client endpoint with a compression request. `enabled=false`
    /// is byte-identical legacy (no offer is ever sent).
    pub fn client_with_policy_compression(
        bond_id: u32,
        links: Vec<Arc<dyn Outbound>>,
        merge_target: mt_net::TargetAddr,
        carrier_policy: mt_net::MergePolicy,
        comp_request: CompressionRequest,
    ) -> Arc<Self> {
        let (shutdown, _) = watch::channel(false);
        let (death_tx, death_rx) = mpsc::unbounded_channel();
        Arc::new(Self {
            bond_id,
            is_server: false,
            carriers: RwLock::new(Vec::new()),
            rr: AtomicU64::new(0),
            carrier_policy,
            rates: Mutex::new(RateState::default()),
            sessions: Mutex::new(SessionRegistry::default()),
            next_session_id: AtomicU32::new(1),
            new_session_tx: Mutex::new(None),
            shutdown,
            tasks: Mutex::new(Vec::new()),
            death_tx,
            death_rx: Mutex::new(Some(death_rx)),
            repair: links.iter().map(|_| Notify::new()).collect(),
            payload_ok: AtomicBool::new(false),
            reprobe: Notify::new(),
            links,
            merge_target: Some(merge_target),
            next_ping_seq: AtomicU64::new(0),
            next_generation: AtomicU64::new(1),
            pending_verify: Mutex::new(HashMap::new()),
            bond_comp: Mutex::new(if comp_request.enabled {
                BondCompression::Pending
            } else {
                BondCompression::NotOffered
            }),
            last_offer: Mutex::new(None),
            comp_last_rate: AtomicU64::new(0),
            comp_request,
            comp_caps: ServerCaps::default(),
            comp_send_counters: Arc::new(DirectionCounters::default()),
            comp_recv_counters: Arc::new(DirectionCounters::default()),
            #[cfg(test)]
            replay_gate: Mutex::new(None),
        })
    }

    /// Server-side endpoint (carriers are accepted connections). Since
    /// S14 the daemon schedules its carriers with `Balanced` — the
    /// DOWNLOAD direction is the fat one for most users, and a plain
    /// round-robin paces the whole stream at the slowest adapter; the
    /// peer-reported delivery rates make the spreading
    /// capacity-proportional. (The user's priority order is a client
    /// concern — the daemon cannot know it.)
    // Kept as the OFF-permission default (daemon tests + serve()).
    #[allow(dead_code)]
    pub fn server(bond_id: u32) -> Arc<Self> {
        Self::server_with_caps(bond_id, ServerCaps::default())
    }

    /// E72: server endpoint with the operator's compression permission
    /// (`--compression`). Both caps false = compression can never
    /// negotiate on this bond (DECLINE(1) to any offer).
    pub fn server_with_caps(bond_id: u32, comp_caps: ServerCaps) -> Arc<Self> {
        let (shutdown, _) = watch::channel(false);
        let (death_tx, death_rx) = mpsc::unbounded_channel();
        Arc::new(Self {
            bond_id,
            is_server: true,
            carriers: RwLock::new(Vec::new()),
            rr: AtomicU64::new(0),
            carrier_policy: mt_net::MergePolicy::Balanced,
            rates: Mutex::new(RateState::default()),
            sessions: Mutex::new(SessionRegistry::default()),
            next_session_id: AtomicU32::new(1),
            new_session_tx: Mutex::new(None),
            shutdown,
            tasks: Mutex::new(Vec::new()),
            death_tx,
            death_rx: Mutex::new(Some(death_rx)),
            links: Vec::new(),
            merge_target: None,
            next_ping_seq: AtomicU64::new(0),
            next_generation: AtomicU64::new(1),
            pending_verify: Mutex::new(HashMap::new()),
            bond_comp: Mutex::new(BondCompression::NotOffered),
            repair: Vec::new(),
            payload_ok: AtomicBool::new(false),
            reprobe: Notify::new(),
            last_offer: Mutex::new(None),
            comp_last_rate: AtomicU64::new(0),
            comp_request: CompressionRequest::OFF,
            comp_caps,
            comp_send_counters: Arc::new(DirectionCounters::default()),
            comp_recv_counters: Arc::new(DirectionCounters::default()),
            #[cfg(test)]
            replay_gate: Mutex::new(None),
        })
    }

    /// Server mode: install the new-session notifier (daemon pump).
    pub fn set_session_notifier(&self, tx: mpsc::UnboundedSender<u32>) {
        *lock(&self.new_session_tx) = Some(tx);
    }

    pub fn shutdown_handle(&self) -> watch::Sender<bool> {
        self.shutdown.clone()
    }

    pub fn is_shutting_down(&self) -> bool {
        *self.shutdown.borrow()
    }

    pub(crate) fn spawn_task(
        &self,
        future: impl std::future::Future<Output = ()> + Send + 'static,
    ) {
        let mut tasks = lock(&self.tasks);
        if !self.is_shutting_down() {
            tasks.retain(|task| !task.is_finished());
            tasks.push(tokio::spawn(future));
        }
    }

    pub(crate) async fn stop_tasks(&self) {
        let tasks = {
            let mut tasks = lock(&self.tasks);
            self.shutdown.send_replace(true);
            std::mem::take(&mut *tasks)
        };
        // A carrier write (including HELLO) may be stalled. Aborting each
        // task closes its socket half even if it hasn't started polling.
        for task in &tasks {
            task.abort();
        }
        for task in tasks {
            let _ = task.await;
        }
    }

    // -- E72 compression -------------------------------------------------

    /// Current bond-level compression state.
    pub(crate) fn comp_state(&self) -> BondCompression {
        *lock(&self.bond_comp)
    }

    /// First-wins install of a negotiated snapshot (NotOffered/Pending
    /// only). Returns the effective state after the attempt.
    fn install_comp_negotiated(&self, neg: Negotiated) -> BondCompression {
        let mut state = lock(&self.bond_comp);
        if matches!(
            *state,
            BondCompression::NotOffered | BondCompression::Pending
        ) {
            *state = BondCompression::Negotiated(neg);
        }
        *state
    }

    /// First-wins terminal install (decline / legacy echo).
    fn install_comp_unsupported(&self, reason: u8) {
        let mut state = lock(&self.bond_comp);
        if matches!(
            *state,
            BondCompression::NotOffered | BondCompression::Pending
        ) {
            *state = BondCompression::Unsupported(reason);
        }
    }

    /// Client: build + remember the current offer (rate = the measured
    /// inbound bps the ping already reports). None when not Pending.
    /// The FIRST-offer timestamp is preserved across re-offers (Track E
    /// P1): re-stamping on every sweep ping would make the legacy-echo
    /// timeout unreachable while carriers are usable.
    fn current_offer(&self, rate_bps: u64) -> Option<compression::Offer> {
        if !self.comp_request.enabled || !self.comp_state().is_pending() {
            return None;
        }
        let offer = compression::build_offer(&self.comp_request, rate_bps);
        let mut slot = lock(&self.last_offer);
        let first_seen = slot.as_ref().map_or_else(Instant::now, |(_, t)| *t);
        *slot = Some((offer, first_seen));
        Some(offer)
    }

    /// E72 (client): an offer echoed back WITHOUT ACCEPT/DECLINE for a
    /// sustained window (15s from the FIRST offer) means a legacy peer —
    /// terminalize honestly instead of reporting "pending" forever.
    /// Sessions already created keep their legacy snapshots either way.
    fn check_comp_offer_expiry(&self) {
        if self.is_server || !self.comp_state().is_pending() {
            return;
        }
        let expired = lock(&self.last_offer)
            .as_ref()
            .is_some_and(|(_, t)| t.elapsed() > Duration::from_secs(15));
        if expired {
            self.install_comp_unsupported(BondCompression::REASON_LEGACY_ECHO);
        }
    }

    /// Status surface (mt-service polls this): bond state + counters +
    /// the client's last offer. From the CLIENT endpoint's perspective:
    /// send = upload, recv = download.
    pub fn compression_snapshot(&self) -> CompressionSnapshot {
        CompressionSnapshot {
            state: self.comp_state(),
            send: self.comp_send_counters.snapshot(),
            recv: self.comp_recv_counters.snapshot(),
            offer: lock(&self.last_offer).as_ref().map(|(o, _)| *o),
        }
    }

    /// Encode exactly once at admission (E72): negotiated sessions get
    /// [discriminator][block]; legacy sessions pass through byte-identical.
    /// Never fails the write: a codec error falls back to a stored block.
    /// Counters + sender-local adaptation are folded here, once.
    fn encode_session_payload(&self, session: &Arc<Session>, payload: &[u8]) -> Vec<u8> {
        let neg = session.comp_snapshot();
        let dir = neg.send_dir(self.is_server);
        let Some(_codec) = dir.codec else {
            return payload.to_vec();
        };
        let (level, stored_only) = {
            let ad = lock(&session.send_adaptive);
            (ad.level(), ad.stored_only())
        };
        let eff_dir = compression::DirCfg {
            stored_only: dir.stored_only || stored_only,
            ..dir
        };
        let started = Instant::now();
        let wire = match compression::encode_wire_payload(payload, &eff_dir, level) {
            Ok(w) => w,
            Err(e) => {
                // Cannot happen under the chunk caps (payload <= 16383);
                // stay safe: stored fallback, discriminator included.
                tracing::warn!(session = session.id, error = %e, "bond compression encode failed — stored fallback");
                let mut w = Vec::with_capacity(payload.len() + 1);
                w.push(compression::ID_STORED);
                w.extend_from_slice(payload);
                w
            }
        };
        let us = started.elapsed().as_micros() as u64;
        let compressed = wire.first().copied() != Some(compression::ID_STORED);
        {
            let mut ad = lock(&session.send_adaptive);
            ad.observe(us, compressed);
        }
        let bypass = if compressed {
            BypassReason::None
        } else if payload.len() < compression::MIN_COMPRESS_BLOCK {
            BypassReason::TooSmall
        } else if eff_dir.stored_only {
            BypassReason::CpuOrError
        } else {
            BypassReason::Incompressible
        };
        self.comp_send_counters.record_send(
            payload.len(),
            wire.len().saturating_sub(1),
            1,
            compressed,
            bypass,
            us,
        );
        wire
    }

    /// Register an established carrier connection: spawns writer + reader
    /// tasks; the writer sends the HELLO frame first. `replace_idx` =
    /// Some(i) reuses slot i (client respawn — name/idx continuity);
    /// None appends (daemon accept).
    pub(crate) async fn attach_carrier(
        self: &Arc<Self>,
        stream: ProxyStream,
        name: String,
        replace_idx: Option<usize>,
    ) -> anyhow::Result<usize> {
        anyhow::ensure!(!self.is_shutting_down(), "bond is shutting down");
        let (tx, rx) = mpsc::channel::<Vec<u8>>(WRITER_QUEUE);
        // S26: fresh identity for the attached carrier (death reports and
        // unacked-frame tags refer to it by generation).
        let generation = self.next_generation.fetch_add(1, Ordering::Relaxed);
        let carrier;
        let idx;
        {
            let mut cs = self.carriers.write().expect("carrier lock");
            match replace_idx {
                Some(i) => {
                    if i >= cs.len() {
                        anyhow::bail!("carrier replace index {i} out of range (len {})", cs.len());
                    }
                    idx = i;
                    let mut fresh = Carrier::new(generation, i, name, tx);
                    if let Some(link) = self.links.get(i) {
                        let token = link
                            .traffic_generation()
                            .ok_or_else(|| anyhow::anyhow!("link retired during carrier dial"))?;
                        Arc::get_mut(&mut fresh)
                            .expect("unpublished carrier")
                            .origin = Some((link.clone(), token));
                    }
                    carrier = fresh;
                    cs[i].retire();
                    cs[i] = carrier.clone();
                }
                None => {
                    idx = cs.len();
                    carrier = Carrier::new(generation, idx, name, tx);
                    cs.push(carrier.clone());
                }
            }
        }
        let hello = Frame::session(
            Kind::Hello,
            self.bond_id,
            frame::CONTROL_SESSION,
            0,
            carrier.name.clone().into_bytes(),
        )
        .encode_to_vec();
        let (rh, wh) = tokio::io::split(stream);
        let this = Arc::clone(self);
        let writer_carrier = Arc::clone(&carrier);
        let mut retired = carrier.retired.subscribe();
        self.spawn_task(async move {
            tokio::select! {
                biased;
                _ = retired.wait_for(|done| *done) => {}
                _ = async move {
                    // HELLO must precede everything else on this carrier.
                    let mut wh = wh;
                    if let Err(e) = wh.write_all(&hello).await {
                        tracing::debug!(carrier = idx, error = %e, "bond carrier hello failed");
                        let _ = this.death_tx.send((idx, generation, "hello write failed"));
                        return;
                    }
                    this.writer_task(idx, generation, writer_carrier, wh, rx).await;
                } => {}
            }
        });
        let this = Arc::clone(self);
        let mut retired = carrier.retired.subscribe();
        self.spawn_task(async move {
            tokio::select! {
                biased;
                _ = retired.wait_for(|done| *done) => {}
                _ = this.reader_task(idx, generation, rh) => {}
            }
        });
        if self.is_server {
            // The server has no dial-phantom problem: freedom handed it the
            // stream, so the tunnel demonstrably exists. Verified at attach.
            carrier.verified.store(true, Ordering::Relaxed);
        } else {
            // S11 honest carriers: queue a verify PING right behind the
            // HELLO (same writer, so in-order on this carrier). The carrier
            // becomes schedulable only when ITS pong returns — matched by
            // seq, wherever the daemon schedules the reply. Until then the
            // carrier is phantom-live: Xray's SOCKS inbound answered the
            // dial, but nothing proves the merge daemon receives frames.
            let seq = self.next_ping_seq.fetch_add(1, Ordering::Relaxed);
            lock(&self.pending_verify).insert(seq, (idx, generation));
            // E73 Track C: the verify ping stays PLAIN (no compression
            // offer). E72 rode the offer here with rate 0 (unmeasured at
            // verify time), which froze the server's adaptive envelope
            // at the slow-link ceiling before any measurement existed.
            // The first offer now rides the first sweeper ping, whose
            // ext carries the AGGREGATE measured inbound goodput across
            // carriers (see the sweeper). Negotiation settles within
            // ~1 sweep; sessions opened meanwhile keep legacy snapshots
            // by design (and the GUI honestly shows Pending).
            let ping_payload = now_millis().to_le_bytes().to_vec();
            let ping = Frame::control(Kind::Ping, self.bond_id, seq, ping_payload).encode_to_vec();
            if carrier.tx.send(ping).await.is_err() {
                let _ = self.death_tx.send((idx, generation, "verify ping failed"));
            }
        }
        Ok(idx)
    }

    /// Client: attach a carrier at an EXPLICIT slot index (carrier idx ==
    /// link idx). Gaps are filled with dead placeholders so a failed link
    /// keeps its slot for the respawn path.
    pub(crate) async fn attach_carrier_at(
        self: &Arc<Self>,
        stream: ProxyStream,
        name: String,
        idx: usize,
    ) -> anyhow::Result<usize> {
        {
            let mut cs = self.carriers.write().expect("carrier lock");
            while cs.len() <= idx {
                let i = cs.len();
                let (tx, rx) = mpsc::channel::<Vec<u8>>(1);
                drop(rx); // dead channel: sends fail
                let name = self
                    .links
                    .get(i)
                    .map(|link| link.name().to_owned())
                    .unwrap_or_else(|| format!("slot-{i}"));
                let placeholder = Carrier::new(0, i, name, tx);
                placeholder.alive.store(false, Ordering::Relaxed);
                cs.push(placeholder);
            }
        }
        self.attach_carrier(stream, name, Some(idx)).await
    }

    /// Client: wait until every slot in `slots` has proven itself with a
    /// verify-pong (or the budget expires). Returns the VERIFIED subset in
    /// slot order. Callers treat the unverified remainder as dead — bytes
    /// queued into them would vanish into a tunnel that never came up.
    pub(crate) async fn await_verified(
        self: &Arc<Self>,
        slots: &[usize],
        budget: Duration,
    ) -> Vec<usize> {
        let deadline = Instant::now() + budget;
        loop {
            let verified: Vec<usize> = slots
                .iter()
                .copied()
                .filter(|i| self.carrier_of(*i).is_some_and(|c| c.usable()))
                .collect();
            if verified.len() == slots.len() || Instant::now() >= deadline {
                return verified;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    /// Client: abandon a dialed-but-unproven carrier slot — drop its verify
    /// registration, mark it dead. Unlike `carrier_died` this does NOT
    /// replay frames (nothing was ever scheduled onto an unverified
    /// carrier) and does NOT spawn another respawn task (the caller —
    /// ensure_carriers or respawn_carrier — owns the retry loop).
    pub(crate) fn abandon_unverified(&self, idx: usize) {
        {
            let mut pv = lock(&self.pending_verify);
            pv.retain(|_, v| v.0 != idx);
        }
        if let Some(c) = self.carrier_of(idx) {
            c.retire();
        }
    }

    /// Carrier writer: drains queued encoded frames to the socket.
    /// S21 P1: co-queued frames are batched into ONE vectored write
    /// (previously one syscall per 16 KiB frame — a measurable Windows
    /// overhead at bond throughput; batching cuts syscalls up to 16×).
    async fn writer_task(
        self: Arc<Self>,
        idx: usize,
        generation: u64,
        carrier: Arc<Carrier>,
        mut w: tokio::io::WriteHalf<ProxyStream>,
        mut rx: mpsc::Receiver<Vec<u8>>,
    ) {
        let mut shutdown = self.shutdown.subscribe();
        while !*shutdown.borrow() {
            let batch = tokio::select! {
                biased;
                changed = shutdown.changed() => {
                    if changed.is_err() || *shutdown.borrow() {
                        break;
                    }
                    continue;
                }
                item = rx.recv() => {
                    let Some(bytes) = item else { break };
                    let mut batch = vec![bytes];
                    while batch.len() < WRITE_BATCH_MAX {
                        match rx.try_recv() {
                            Ok(more) => batch.push(more),
                            Err(_) => break,
                        }
                    }
                    batch
                }
            };
            let total = batch.iter().map(|b| b.len()).sum::<usize>();
            let flushed = write_all_vectored(&mut w, batch).await;
            // S11: the bytes left the writer queue either way (a failed
            // write kills the carrier — a fresh Carrier with a zeroed
            // counter replaces it on respawn). S26: account on the EXACT
            // carrier object whose writer owns this queue — by the time
            // this batch completes, `carrier_of(idx)` can already be the
            // slot's REPLACEMENT (death → respawn → attach all fit inside
            // one slow socket write), and a fetch_sub against the fresh
            // occupant's zeroed counter underflows it while a successful
            // write credits the old bytes to the new carrier — both
            // corrupting the scheduler's backlog scoring exactly when a
            // bond recovers.
            carrier.queued.fetch_sub(total as u64, Ordering::Relaxed);
            if flushed.is_ok() {
                carrier.bytes_up.fetch_add(total as u64, Ordering::Relaxed);
            }
            if let Err(e) = flushed {
                tracing::debug!(carrier = idx, error = %e, "bond carrier write failed");
                let _ = self.death_tx.send((idx, generation, "write failed"));
                break;
            }
        }
        let _ = w.shutdown().await;
    }

    /// Carrier reader: decodes frames and routes them.
    async fn reader_task(
        self: Arc<Self>,
        idx: usize,
        generation: u64,
        mut r: tokio::io::ReadHalf<ProxyStream>,
    ) {
        let mut shutdown = self.shutdown.subscribe();
        while !*shutdown.borrow() {
            let frame = tokio::select! {
                biased;
                changed = shutdown.changed() => {
                    if changed.is_err() || *shutdown.borrow() {
                        break;
                    }
                    continue;
                }
                f = frame::read_frame(&mut r) => match f {
                    Ok(f) => f,
                    Err(e) => {
                        // An EOF is DIAGNOSTIC GOLD (S11 field failure): it
                        // means the peer (or the tunnel under us) closed our
                        // write direction — never swallow it silently.
                        tracing::debug!(carrier = idx, error = %e, "bond carrier read ended");
                        let _ = self.death_tx.send((idx, generation, "read failed"));
                        break;
                    }
                },
            };
            let Some(c) = self
                .carrier_of(idx)
                .filter(|c| c.generation == generation && c.alive())
            else {
                break;
            };
            c.last_rx_ms.store(now_millis(), Ordering::Relaxed);
            c.bytes_down
                .fetch_add(frame.wire_len() as u64, Ordering::Relaxed);
            if let Err(e) = self.handle_frame(idx, frame).await {
                tracing::debug!(carrier = idx, error = %e, "bond frame handling failed");
            }
        }
    }

    fn carrier_of(&self, idx: usize) -> Option<Arc<Carrier>> {
        self.carriers
            .read()
            .expect("carrier lock")
            .get(idx)
            .cloned()
    }

    /// E95 (Phase E): current carrier generation for `idx` (stale-result guard).
    pub(crate) fn carrier_generation(&self, idx: usize) -> Option<u64> {
        self.carrier_of(idx).map(|c| c.generation)
    }

    /// E95 (Phase E): apply a per-engine forwarding-health observation only
    /// to the carrier generation it was measured against. Returns whether it
    /// was applied (a replaced carrier ignores stale observations).
    pub(crate) fn set_carrier_forwarding_ok(&self, idx: usize, generation: u64, ok: bool) -> bool {
        let Some(c) = self.carrier_of(idx) else {
            return false;
        };
        if c.generation != generation {
            return false;
        }
        c.forwarding_ok.store(ok, Ordering::Relaxed);
        true
    }

    /// Test-only: drive one frame read from a duplex carrier straight through
    /// the real routing path, so a probe can control carrier-reader scheduling.
    #[cfg(test)]
    pub(crate) async fn read_ordering_probe(
        self: &Arc<Self>,
        carrier: usize,
        mut reader: tokio::io::DuplexStream,
    ) -> anyhow::Result<()> {
        let frame = frame::read_frame(&mut reader).await?;
        self.handle_frame(carrier, frame).await
    }

    /// Frame routing (see module docs for the sequencing rules).
    async fn handle_frame(
        self: &Arc<Self>,
        _carrier_idx: usize,
        frame: Frame,
    ) -> anyhow::Result<()> {
        match frame.kind {
            Kind::Hello => { /* consumed by the daemon accept loop; ignore */ }
            Kind::Ping => {
                // S14: a 16-byte ping payload carries [ts_ms, inbound_bps]
                // — the PEER's measured delivery rate on THIS carrier.
                // This is the capacity signal the scheduler scores on
                // (both ends send these every sweep). Short/old payloads
                // carry no report and are ignored.
                if frame.payload.len() >= 16 {
                    let rate =
                        u64::from_le_bytes(frame.payload[8..16].try_into().expect("8 bytes"));
                    if let Some(c) = self.carrier_of(_carrier_idx) {
                        c.deliver_bps.store(rate, Ordering::Relaxed);
                    }
                }
                // Echo on the SAME carrier (cheap, path-symmetric).
                // S21 P1 FIX: route the pong back on the carrier it
                // ARRIVED on — `schedule_bytes` re-picked a carrier, so in
                // multi-adapter setups carrier A's ping could be answered
                // via carrier B and BOTH rtt_ms samples got
                // cross-contaminated (feeding the ECF/Balanced schedulers
                // wrong data). A dead carrier just drops the pong — the
                // 1 s heartbeat re-probes. The heartbeat ALSO flushes the
                // sessions' coalesced ACKs (≤1 s ACK latency guarantee).
                self.flush_all_pending_acks().await;
                // E72 (server): a client compression OFFER rides trailing
                // ping bytes; answer ACCEPT/DECLINE appended to the first
                // 16 payload bytes (ts + rate stay valid S14 fields).
                // Malformed/unknown ext degrades to the plain legacy echo.
                let mut pong_payload = frame.payload.clone();
                if self.is_server {
                    let ext = match compression::parse_ping_ext(&frame.payload) {
                        Some(compression::PingExt::Offer(offer)) => {
                            match compression::server_negotiate(&offer, &self.comp_caps) {
                                Ok(neg) => match self.install_comp_negotiated(neg) {
                                    BondCompression::Negotiated(n) => {
                                        Some(compression::accept_ext_bytes(&n))
                                    }
                                    BondCompression::Unsupported(r) => {
                                        Some(compression::decline_ext_bytes(r))
                                    }
                                    _ => Some(compression::decline_ext_bytes(
                                        BondCompression::REASON_DISABLED,
                                    )),
                                },
                                Err(reason) => Some(compression::decline_ext_bytes(reason)),
                            }
                        }
                        Some(compression::PingExt::UnsupportedVersion) => Some(
                            compression::decline_ext_bytes(BondCompression::REASON_BAD_VERSION),
                        ),
                        _ => None,
                    };
                    if let Some(ext) = ext {
                        pong_payload.truncate(16);
                        pong_payload.extend_from_slice(&ext);
                    }
                }
                let pong = Frame::control(Kind::Pong, self.bond_id, frame.seq, pong_payload)
                    .encode_to_vec();
                if self.send_bytes(_carrier_idx, pong).await.is_err() {
                    tracing::debug!(carrier = _carrier_idx, "pong dropped (carrier gone)");
                }
            }
            Kind::Pong => {
                // E72 (client): ACCEPT/DECLINE rides trailing pong bytes.
                // Install BEFORE the verify mark below so a carrier never
                // becomes usable under a stale compression state.
                if !self.is_server {
                    match compression::parse_ping_ext(&frame.payload) {
                        Some(compression::PingExt::Accept(body)) => {
                            if self.comp_state().is_pending() {
                                let offer = lock(&self.last_offer).as_ref().map(|(o, _)| *o);
                                if let Some(offer) = offer {
                                    if let Some(neg) = compression::validate_accept(
                                        &offer,
                                        &body,
                                        self.comp_request.adaptive,
                                    ) {
                                        self.install_comp_negotiated(neg);
                                    }
                                }
                            }
                        }
                        Some(
                            ext @ (compression::PingExt::Decline(_)
                            | compression::PingExt::UnsupportedVersion),
                        ) if self.comp_state().is_pending() => {
                            let reason = match ext {
                                compression::PingExt::Decline(r) => r,
                                _ => BondCompression::REASON_BAD_VERSION,
                            };
                            self.install_comp_unsupported(reason);
                        }
                        _ => {}
                    }
                }
                // S14: payloads are >= 8 bytes (16 since the S14 rate
                // report; older peers echoed exactly 8).
                if frame.payload.len() >= 8 {
                    let sent = u64::from_le_bytes(frame.payload[..8].try_into().expect("8 bytes"));
                    let rtt = now_millis().saturating_sub(sent).min(u32::MAX as u64) as u32;
                    if let Some(c) = self.carrier_of(_carrier_idx) {
                        c.rtt_ms.store(rtt, Ordering::Relaxed);
                    }
                }
                // S11: a pong carrying a VERIFY ping's seq proves that
                // carrier's tunnel end-to-end (the daemon exists, receives
                // frames, and answers) — wherever the reply rode back.
                let verified_idx = lock(&self.pending_verify).remove(&frame.seq);
                if let Some((v_idx, generation)) = verified_idx {
                    if let Some(c) = self
                        .carrier_of(v_idx)
                        .filter(|c| c.generation == generation && c.alive() && c.current())
                    {
                        c.verified.store(true, Ordering::Relaxed);
                        if !self.payload_ok.load(Ordering::Acquire) {
                            self.reprobe.notify_one();
                        }
                        tracing::debug!(carrier = v_idx, "bond carrier verified (pong)");
                    }
                }
            }
            Kind::Open | Kind::Data => {
                self.session_inbound(frame).await?;
            }
            Kind::Ack => {
                let Some(s) = self.session_of(frame.session) else {
                    return Ok(());
                };
                // E58: validate/clamp FIRST (monotonic, never beyond the
                // admitted frontier), then retire only what that confirmed
                // frontier covers. A bogus high ACK can no longer wipe the
                // replay map or authorize a clean close.
                s.acknowledge(frame.seq);
                let confirmed = s.confirmed_through();
                let mut un = lock(&s.unacked);
                let before = un.len();
                un.retain(|&seq, _| seq >= confirmed);
                if before != un.len() {
                    tracing::trace!(session = frame.session, freed = before - un.len(), "ack");
                }
            }
            Kind::Close => {
                let reason = CloseReason::from_u8(frame.payload.first().copied().unwrap_or(0));
                let Some(s) = self.session_of(frame.session) else {
                    return Ok(());
                };
                // S21 P1: the peer is closing — flush OUR pending inbound
                // ACK first so the peer's flush_then_close (which waits for
                // its unacked to drain) never stalls on a coalesced ACK.
                self.flush_session_ack(&s).await;
                if self.is_server && reason == CloseReason::Eof && !s.closed() {
                    // Client write-close (half-close): the forward stream
                    // ends, the reverse stream keeps flowing until OUR
                    // final CLOSE. The session stays open.
                    s.write_closed.store(true, Ordering::Relaxed);
                    // Notify the session pump to shut down its target write
                    // side so the target can send its response. Do NOT send
                    // local EOF here - that would reach the client prematurely.
                    // `Notify::notify_one` stores a permit, so a CLOSE that
                    // arrives BEFORE the pump registers `notified()` (or while
                    // the pump is blocked in a target write) is not lost:
                    // the pump consumes it on its next select iteration.
                    s.half_close_notify.notify_one();
                } else {
                    // Full close (peer-initiated — never notify back).
                    self.close_session(&s, reason, false).await;
                }
            }
        }
        Ok(())
    }

    /// OPEN/DATA inbound: reorder, deliver, ack.
    async fn session_inbound(self: &Arc<Self>, frame: Frame) -> anyhow::Result<()> {
        // Unknown session: the server creates a PENDING one (the OPEN may
        // still be in flight on another carrier); the client never sees
        // server-initiated sessions, so it ignores.
        let session = match self.session_of(frame.session) {
            Some(s) => s,
            None if self.is_server => self.create_remote_session(frame.session),
            None => return Ok(()),
        };
        if session.closed() {
            return Ok(());
        }
        // Insert under the lock, handle the result AFTER the scope — a
        // std MutexGuard must never live across an await (Send rule).
        //
        // S14: when the frame would overflow the reorder buffer (the
        // fast carriers have run far ahead of a slow one), HOLD the
        // frame instead of failing the session: this reader stops
        // draining its carrier, TCP backpressure throttles the sender,
        // and the gap drains via the other carriers (frames on one
        // carrier arrive in seq order, so the missing frames can never
        // be stuck behind THIS one on the same carrier — no deadlock).
        // Bounded by REORDER_PAUSE_MAX (soft insert, at most one frame
        // of overshoot per budget) and by the stall sweeper.
        let payload = frame.payload;
        // Test-only: a probe may pause an accepted OPEN before it is inserted so
        // that a later DATA frame can be read first. The pause is deliberately
        // OUTSIDE the reorder lock: holding a std Mutex across an await would
        // make the reader future non-Send (and deadlock the probe).
        #[cfg(test)]
        let mut open_gate_enqueued: Option<tokio::sync::oneshot::Sender<bool>> = None;
        #[cfg(test)]
        if let Some(gate) = crate::daemon::ordering_probe::OPEN_GATE
            .try_with(|gate| gate.take())
            .ok()
            .flatten()
        {
            let _ = gate.claimed.send(());
            gate.resume.await?;
            open_gate_enqueued = Some(gate.enqueued);
        }
        let mut waited = Duration::ZERO;
        let mut ack_bytes_opt = None;
        let mut overflowed = false;
        let mut handoff_failed = false;
        loop {
            // One reorder-lock scope for the capacity probe, the insert and the
            // synchronous publication of every payload it delivers. No await
            // happens inside this scope, so a concurrent carrier reader of the
            // same session cannot publish a later DATA frame before an
            // already-accepted OPEN.
            //
            // Lock hierarchy (do not invert): reorder → last_progress →
            // ack_coalesce. The channel send is safe under the guard only
            // because the pump channel is unbounded (send never awaits).
            {
                let mut reorder = lock(&session.reorder);
                if session.closed() {
                    return Ok(());
                }
                let fits = !reorder.would_overflow(payload.len());
                if fits || waited >= REORDER_PAUSE_MAX || self.is_shutting_down() {
                    if !fits && waited >= REORDER_PAUSE_MAX {
                        tracing::warn!(
                            session = session.id,
                            waited_ms = waited.as_millis() as u64,
                            "bond reorder overflow — pause budget exhausted"
                        );
                    }
                    // `would_overflow` and `insert` share this guard, so the
                    // Overflow arm below is unreachable for a fitting frame — no
                    // benign probe/insert race can tear the session down.
                    let delivered = match reorder.insert(frame.seq, payload) {
                        Ok(delivered) => delivered,
                        Err(ReorderError::Overflow) => {
                            overflowed = true;
                            break;
                        }
                    };
                    let made_progress = !delivered.is_empty();
                    for payload in delivered.0 {
                        // The first in-order payload of a server session is the OPEN
                        // target; everything after is DATA.
                        if self.is_server && !session.opened_delivered.load(Ordering::Relaxed) {
                            let target = match frame::decode_target(&payload) {
                                Ok(target) => target,
                                Err(error) => {
                                    // A malformed OPEN is a failed startup: without a
                                    // target the pump can never dial, and marking the
                                    // session opened would hide it from the zombie
                                    // sweep too. Reap it and notify the peer.
                                    tracing::warn!(
                                        session = session.id,
                                        error = %error,
                                        "bond OPEN target decode failed — closing session"
                                    );
                                    handoff_failed = true;
                                    break;
                                }
                            };
                            // E72: decide this session's compression snapshot
                            // from the OPEN bind tag (legacy peers send none).
                            // A tag is valid only against an installed
                            // negotiation with the same codec AND level —
                            // anything else is a startup error via the
                            // handoff_failed path (Track E P2: the level
                            // byte is checked, not ignored).
                            {
                                let target_len = frame::encode_target(&target).len();
                                if let Some((codec_id, level)) =
                                    compression::parse_open_bind(&payload, target_len)
                                {
                                    match self.comp_state() {
                                        BondCompression::Negotiated(neg)
                                            if neg.up.codec.map_or(0, |k| k.wire_id())
                                                == codec_id
                                                && neg.up.max_level == level =>
                                        {
                                            session.set_comp_snapshot(neg, self.is_server);
                                        }
                                        other => {
                                            tracing::warn!(
                                                session = session.id,
                                                codec_id,
                                                state = ?other,
                                                "bond OPEN compression bind mismatch — closing session"
                                            );
                                            handoff_failed = true;
                                            break;
                                        }
                                    }
                                }
                            }
                            #[cfg(test)]
                            let lock_held = crate::daemon::ordering_probe::PUBLISH_LOCK_HELD
                                .try_with(|result| result.take())
                                .ok()
                                .flatten();
                            #[cfg(test)]
                            if let Some(result) = lock_held {
                                // We are inside the reorder guard: a same-thread
                                // try_lock must fail while the lock is held.
                                let held = session.reorder.try_lock().is_err();
                                let _ = result.send(held);
                            }
                            let sent = session.inbound_tx.send(Inbound::Opened(target));
                            #[cfg(test)]
                            if let Some(enqueued) = open_gate_enqueued.take() {
                                let _ = enqueued.send(sent.is_ok());
                            }
                            if sent.is_err() {
                                handoff_failed = true;
                                break;
                            }
                            session.opened_delivered.store(true, Ordering::Relaxed);
                        } else {
                            // E72: decode post-insert / pre-ACK under the
                            // reorder guard. Failure takes the existing
                            // handoff_failed path (closed claimed under this
                            // guard, finish_close Error, no false ACK, no
                            // false clean half-close). Backlog charges the
                            // DECODED length below.
                            let neg = session.comp_snapshot();
                            let expected = neg.recv_dir(self.is_server).codec;
                            let wire_len = payload.len();
                            let was_compressed = expected.is_some()
                                && payload.first().copied() != Some(compression::ID_STORED);
                            let started = Instant::now();
                            let decoded = match compression::decode_wire_payload(payload, expected)
                            {
                                Ok(d) => d,
                                Err(error) => {
                                    tracing::warn!(
                                        session = session.id,
                                        error = %error,
                                        "bond DATA decode failed — closing session"
                                    );
                                    handoff_failed = true;
                                    break;
                                }
                            };
                            let decomp_us = started.elapsed().as_micros() as u64;
                            if expected.is_some() {
                                self.comp_recv_counters.record_recv(
                                    decoded.len(),
                                    wire_len.saturating_sub(1),
                                    1,
                                    was_compressed,
                                    decomp_us,
                                );
                            }
                            let len = decoded.len();
                            session.backlog.fetch_add(len, Ordering::Relaxed);
                            let sent = session.inbound_tx.send(Inbound::Data(decoded));
                            #[cfg(test)]
                            let _ =
                                crate::daemon::ordering_probe::DATA_ENQUEUE.try_with(|result| {
                                    if let Some(result) = result.take() {
                                        let _ = result.send(sent.is_ok());
                                    }
                                });
                            if sent.is_err() {
                                session.backlog.fetch_sub(len, Ordering::Relaxed);
                                if expected.is_some() {
                                    // Track E P2: telemetry must not count
                                    // bytes that were never delivered.
                                    self.comp_recv_counters.rollback_recv(
                                        len,
                                        wire_len.saturating_sub(1),
                                        1,
                                        was_compressed,
                                        decomp_us,
                                    );
                                }
                                handoff_failed = true;
                                break;
                            }
                            #[cfg(test)]
                            if session
                                .close_rx_after_next_data
                                .swap(false, Ordering::Relaxed)
                            {
                                // Close between synchronous sends in the same reorder drain.
                                // Already enqueued messages remain available for inspection.
                                lock(&session.inbound_rx).as_mut().unwrap().close();
                            }
                        }
                    }
                    if handoff_failed {
                        // insert advanced expected for the entire batch. Claim the
                        // error close before another reader can ACK that frontier.
                        session.closed.store(true, Ordering::Relaxed);
                        break;
                    }
                    if made_progress {
                        *lock(&session.last_progress) = Instant::now();
                    }
                    // ACK logic uses reorder.expected(), so it is computed under the
                    // same lock. The guard is released before the async ACK send.
                    let expected = reorder.expected();
                    ack_bytes_opt = if expected == 0 {
                        None
                    } else {
                        let ack_seq = expected - 1;
                        let flush_now = {
                            let mut ac = lock(&session.ack_coalesce);
                            let first_pending = ac.pending.is_none();
                            let due_by_count =
                                ack_seq.wrapping_sub(ac.last_sent) >= ACK_COALESCE_FRAMES as u64;
                            let due_by_time = !first_pending
                                && ac.since.is_some_and(|t| t.elapsed() >= ACK_COALESCE_WINDOW);
                            if due_by_count || due_by_time {
                                ac.last_sent = ack_seq;
                                ac.pending = None;
                                ac.since = None;
                                true
                            } else {
                                if first_pending {
                                    ac.since = Some(Instant::now());
                                }
                                ac.pending = Some(ack_seq);
                                false
                            }
                        };
                        if flush_now {
                            Some(
                                Frame::session(
                                    Kind::Ack,
                                    self.bond_id,
                                    session.id,
                                    ack_seq,
                                    Vec::new(),
                                )
                                .encode_to_vec(),
                            )
                        } else {
                            None
                        }
                    };
                    break;
                }
            }
            // S14 backpressure: the frame did not fit and the pause budget is
            // not spent. The guard ended with the block above, so this sleep is
            // await-safe; this reader stops draining its carrier while the gap
            // drains via the others.
            tokio::time::sleep(REORDER_PAUSE).await;
            waited += REORDER_PAUSE;
        }
        if handoff_failed {
            self.finish_close(&session, CloseReason::Error, true);
            return Ok(());
        }
        if overflowed {
            self.close_session(&session, CloseReason::Error, true).await;
            return Ok(());
        }
        if let Some(ack) = ack_bytes_opt {
            self.schedule_bytes(ack).await?;
        }
        Ok(())
    }

    /// S21 P1: send a session's pending coalesced ACK, if any. Best-effort
    /// (a dead carrier must not turn an ACK flush into an error path).
    async fn flush_session_ack(self: &Arc<Self>, session: &Arc<Session>) {
        let seq = {
            let mut ac = lock(&session.ack_coalesce);
            match ac.pending.take() {
                None => return,
                Some(seq) => {
                    ac.since = None;
                    ac.last_sent = seq;
                    seq
                }
            }
        };
        let ack =
            Frame::session(Kind::Ack, self.bond_id, session.id, seq, Vec::new()).encode_to_vec();
        if let Err(e) = self.schedule_bytes(ack).await {
            tracing::debug!(session = session.id, error = %e, "coalesced ack flush failed");
        }
    }

    /// S21 P1: flush every session's pending ACK (PING heartbeat — bounds
    /// the coalesced ACK latency to the 1 s sweep even for idle sessions).
    async fn flush_all_pending_acks(self: &Arc<Self>) {
        let sessions: Vec<Arc<Session>> = lock(&self.sessions).active.values().cloned().collect();
        for s in sessions {
            self.flush_session_ack(&s).await;
        }
    }

    fn session_of(&self, id: u32) -> Option<Arc<Session>> {
        lock(&self.sessions).active.get(&id).cloned()
    }

    /// Crate-facing accessor (daemon pump).
    pub(crate) fn get_session(&self, id: u32) -> Option<Arc<Session>> {
        self.session_of(id)
    }

    /// Server-side: register a session the client announced; fires the
    /// new-session notifier so the daemon pump can take the inbound rx.
    /// Caps the session count per bond (resource bound).
    fn create_remote_session(&self, id: u32) -> Arc<Session> {
        let mut map = lock(&self.sessions);
        if let Some(existing) = map.active.get(&id) {
            return Arc::clone(existing);
        }
        if map.active.len() >= MAX_SESSIONS_PER_BOND {
            tracing::warn!(session = id, "bond session cap reached — dropping");
            // Return a detached, already-closed session: the frame is
            // dropped, the client's session will stall-close.
            let s = Session::new(id);
            s.closed.store(true, Ordering::Relaxed);
            return s;
        }
        let s = Session::new(id);
        *lock(&s.created) = Some(Instant::now());
        map.insert(&s);
        drop(map);
        if let Some(tx) = lock(&self.new_session_tx).as_ref() {
            let _ = tx.send(id);
        }
        s
    }

    /// Test-only: register an announced server session so a probe can drive
    /// `session_pump` directly through an injected inbound channel.
    #[cfg(test)]
    pub(crate) fn create_remote_session_for_test(&self, id: u32) -> Arc<Session> {
        self.create_remote_session(id)
    }

    /// Client-side: open a NEW local session and return (session, receiver).
    pub(crate) fn open_local_session(
        self: &Arc<Self>,
    ) -> anyhow::Result<(Arc<Session>, mpsc::UnboundedReceiver<Inbound>)> {
        // CLOSE has no generation on the wire. Never reuse an ID, even
        // after its session is reaped. Zero denotes a permanently spent bond.
        let id = self
            .next_session_id
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |id| {
                (id != 0).then(|| id.checked_add(1).unwrap_or(0))
            })
            .map_err(|_| anyhow::anyhow!("session IDs exhausted; a fresh bond is required"))?;
        let negotiated = match self.comp_state() {
            BondCompression::Negotiated(n) => n,
            // NotOffered/Pending/Unsupported: legacy snapshot for this
            // session's lifetime (the server mirrors via the OPEN tag).
            _ => Negotiated::legacy(),
        };
        let session = Session::with_compression(id, negotiated);
        let rx = lock(&session.inbound_rx)
            .take()
            .expect("fresh session carries its receiver");
        lock(&self.sessions).insert(&session);
        Ok((session, rx))
    }

    /// Send one session frame: track it as unacked (keyed by seq, tagged
    /// with the carrier) then queue the encoded bytes. DATA + OPEN only —
    /// CLOSE/ACK/PING are fire-and-forget.
    ///
    /// RETRY: a carrier can die between the pick and the queue (the death
    /// raced our snapshot of the alive set); re-pick and re-tag instead of
    /// erroring the session (the receiver drops duplicates).
    ///
    /// S26: when NO carrier is usable (total blackout) — or every retry
    /// lost its pick to a death storm — the frame is PARKED under the
    /// [`PARKED_CARRIER`] tag and `Ok` is returned: the frame stays owned
    /// by the replay map and the sweeper's stranded-frame pass sends it
    /// the moment a carrier verifies again. Erroring here used to kill
    /// the SESSION instead: the daemon pump treats a send error as target
    /// EOF and `close_session(Eof, notify_peer)` tears the tunnel down —
    /// orphaning every unacked frame on both ends (the peer destroys its
    /// unacked map on the CLOSE) — which is exactly the silent data loss
    /// `simultaneous_carrier_death_recovers_in_flight_data` caught: the
    /// blackout is TRANSIENT (carriers respawn), the session must outlive
    /// it. A bond that never recovers is still bounded by the receiver's
    /// stall timeout and the bond idle-GC.
    ///
    /// S26 follow-up (D.7): the one exception is the parked backlog cap
    /// (see [`PARKED_FRAME_CAP`]) — a write that would park the session's
    /// [`PARKED_FRAME_CAP`]+1st frame fails the session instead of
    /// buffering it without bound (an unbounded park silently bypasses
    /// the writer-channel backpressure); that is a defined failure, not
    /// a silent discard.
    pub(crate) async fn send_tracked(
        self: &Arc<Self>,
        session: &Arc<Session>,
        kind: Kind,
        seq: u64,
        payload: Vec<u8>,
    ) -> anyhow::Result<()> {
        self.send_tracked_slice(session, kind, seq, &payload).await
    }

    /// S21 P1: slice-based tracked send — the frame is encoded ONCE from
    /// the borrowed payload (single payload copy; previously send_data
    /// copied the chunk, then encode copied it again), then the encoded
    /// bytes are cloned once for the replay map (`unacked` needs its own
    /// copy for carrier-death replay; the queue consumes the original).
    pub(crate) async fn send_tracked_slice(
        self: &Arc<Self>,
        session: &Arc<Session>,
        kind: Kind,
        seq: u64,
        payload: &[u8],
    ) -> anyhow::Result<()> {
        let bytes = Frame::encode_session_borrowed(kind, self.bond_id, session.id, seq, payload);
        for _ in 0..4 {
            let Some((idx, c)) = self.pick_carrier() else {
                break;
            };
            track_unconfirmed(session, seq, idx, c.generation, bytes.clone());
            match self.send_bytes(idx, bytes.clone()).await {
                Ok(sent_generation) => {
                    // In the (rare) replacement race the bytes were queued
                    // into the CURRENT occupant - tag the frame with the
                    // carrier that actually owns it (S26).
                    if sent_generation != c.generation {
                        track_unconfirmed(session, seq, idx, sent_generation, bytes);
                    }
                    return Ok(());
                }
                Err(_) => {
                    // The pick went stale — the entry stays in `unacked`
                    // tagged to the dying carrier; the stranded-frame
                    // replay (sweeper step 0) replays it onto a live one.
                }
            }
        }
        // No usable carrier (or every pick went stale): PARK the frame —
        // still owned by the replay map, replayed by the sweeper's next
        // pass once any carrier verifies. Report failure only when the
        // parked cap below trips: otherwise the session must outlive the
        // blackout (see the doc comment).
        //
        // D.7: a blackout must not turn into unbounded parking — the
        // writer-channel backpressure is bypassed here, so an app that
        // keeps writing into a dead bond would buffer without bound.
        // Cap the parked backlog per session (PARKED frames only —
        // in-flight frames are already bounded by the writer queues):
        // the LAST frame over the cap fails the session with a defined
        // Error (surfaced to the app's write AND read side, and to the
        // peer when a carrier returns) instead of growing `unacked`
        // forever. The check lives in the park path only — a healthy
        // bond never parks, so a legitimate large transfer cannot trip
        // it, and frames already parked below the cap keep their
        // recover-on-respawn semantics.
        self.park_frame(session, seq, bytes)
    }

    /// E60: park an already-admitted frame in the replay backlog (the
    /// no-usable-carrier acceptance path). Synchronous: the parked-cap
    /// terminal claim is the same exclusive claim `close_session` makes,
    /// factored into [`claim_close`](Self::claim_close) so both the async
    /// tracked-send path and the synchronous poll-acceptance path share it.
    fn park_frame(
        self: &Arc<Self>,
        session: &Arc<Session>,
        seq: u64,
        bytes: Vec<u8>,
    ) -> anyhow::Result<()> {
        let over_cap = {
            let un = lock(&session.unacked);
            un.values().filter(|(c, _, _)| *c == PARKED_CARRIER).count() >= PARKED_FRAME_CAP
        };
        if over_cap {
            if self.claim_close(session) {
                self.finish_close(session, CloseReason::Error, true);
            }
            anyhow::bail!(
                "bond parked-frame cap exceeded ({} frames ≈ {} MiB) — \
                 no usable carrier for the whole write window",
                PARKED_FRAME_CAP,
                PARKED_FRAME_CAP * frame::MAX_PAYLOAD / (1024 * 1024)
            );
        }
        // E58: never park (or resurrect) a frame the peer already
        // confirmed - it is no longer part of the completion obligation.
        if seq < session.confirmed_through() {
            return Ok(());
        }
        lock(&session.unacked).insert(seq, (PARKED_CARRIER, PARKED_GENERATION, bytes));
        Ok(())
    }

    /// The exclusive close claim (E58): the first caller wins, seals the
    /// write side under the reorder guard, and owns the subsequent
    /// `finish_close`. Sequence assignment shares the admission lock, so a
    /// writer that already passed `closed()` either got its sequence in
    /// BEFORE this boundary (and is therefore part of the flush
    /// obligation) or fails admission here instead of vanishing.
    fn claim_close(&self, session: &Arc<Session>) -> bool {
        let _reorder = lock(&session.reorder);
        if session.closed.swap(true, Ordering::Relaxed) {
            return false;
        }
        let _ = self.seal_boundary(session);
        true
    }

    /// E58: assign a sequence under the write-admission lock. Sealing the
    /// boundary and assigning a new sequence are mutually exclusive, so a
    /// write can never be admitted after the final boundary was captured
    /// (it fails instead of silently disappearing from the obligation).
    fn admit_seq(&self, session: &Arc<Session>) -> anyhow::Result<u64> {
        let admission = lock(&session.admission);
        if admission.is_some() {
            anyhow::bail!("bond session write side is closed");
        }
        Ok(session.next_seq.fetch_add(1, Ordering::Relaxed))
    }

    /// Capture (once) the exclusive final sequence boundary for this
    /// direction. Idempotent; returns the boundary captured earlier if the
    /// direction was already sealed.
    fn seal_boundary(&self, session: &Arc<Session>) -> u64 {
        let mut admission = lock(&session.admission);
        if let Some(boundary) = *admission {
            return boundary;
        }
        let boundary = session.next_seq.load(Ordering::SeqCst);
        *admission = Some(boundary);
        boundary
    }

    /// Client session open: OPEN is seq 0 of the client→server direction.
    pub(crate) async fn open_remote(
        self: &Arc<Self>,
        session: &Arc<Session>,
        target: &mt_net::TargetAddr,
    ) -> anyhow::Result<()> {
        let seq = self.admit_seq(session)?;
        debug_assert_eq!(seq, 0, "OPEN must be the first sequenced frame");
        // E72: negotiated sessions append the bind tag (trailing bytes a
        // legacy decode_target harmlessly ignores). OPEN itself is never
        // encoded — only DATA payloads carry the discriminator.
        let mut payload = frame::encode_target(target);
        let up = session.comp_snapshot().up;
        if up.codec.is_some() {
            payload.extend_from_slice(&compression::build_open_bind(&up));
        }
        self.send_tracked(session, Kind::Open, seq, payload).await
    }

    /// Split `bytes` into ≤MAX_PAYLOAD DATA frames and send them.
    pub(crate) async fn send_data(
        self: &Arc<Self>,
        session: &Arc<Session>,
        bytes: &[u8],
    ) -> anyhow::Result<()> {
        if bytes.is_empty() || session.closed() {
            return Ok(());
        }
        let mut offset = 0usize;
        let cap = session.chunk_cap();
        while offset < bytes.len() {
            let end = (offset + cap).min(bytes.len());
            let seq = self.admit_seq(session)?;
            // E72: encode exactly once at admission (legacy sessions pass
            // through byte-identical). The encoded bytes are what the
            // replay map stores — replay never re-encodes or recounts.
            let wire = self.encode_session_payload(session, &bytes[offset..end]);
            // S21 P1: send the SLICE directly — no intermediate chunk copy
            // (the frame encoder copies the payload exactly once).
            self.send_tracked_slice(session, Kind::Data, seq, &wire)
                .await?;
            offset = end;
        }
        Ok(())
    }

    /// E60: drive one `BondStream` write frame to acceptance without ever
    /// admitting the caller's bytes before the poll that reports them.
    ///
    /// Waiting and acceptance are separate phases:
    /// * WAITING (`Poll::Pending`): only a payload-independent capacity
    ///   reservation on a picked carrier's bounded writer queue is
    ///   outstanding. No sequence has been allocated, no payload copied,
    ///   no obligation created - dropping/replacing the caller's write
    ///   future in this state commits nothing, and a later poll re-evaluates
    ///   whatever buffer IT is given.
    /// * ACCEPTANCE (the single poll returning `Ready`): the sequence is
    ///   admitted under the admission lock, the frame is tracked in the
    ///   replay map, and the reserved queue slot (or the synchronous park
    ///   path when no carrier is usable) takes ownership - exactly once,
    ///   for exactly the current buffer's prefix.
    ///
    /// `pending` is the caller's reservation state; dropping it (flush,
    /// shutdown, stream drop, session termination) releases the reserved
    /// capacity without accepting anything.
    pub(crate) fn poll_accept_frame(
        self: &Arc<Self>,
        session: &Arc<Session>,
        pending: &mut Option<PendingCapacity>,
        cx: &mut Context<'_>,
        payload: &[u8],
    ) -> Poll<anyhow::Result<()>> {
        if payload.is_empty() {
            *pending = None;
            return Poll::Ready(Ok(()));
        }
        // E60 review F3: never report success for bytes that will not be
        // admitted. A session terminated while a write was pending must
        // surface an error here, not a silent drop dressed as acceptance.
        if session.closed() {
            *pending = None;
            return Poll::Ready(Err(anyhow::anyhow!("bond session closed")));
        }
        // Bounded carrier-death retry INSIDE this poll: a reservation whose
        // carrier died is dropped and re-picked; if every pick dies in this
        // one poll we accept into the parked backlog instead of returning
        // Pending without a registered wakeup.
        for _ in 0..4 {
            if pending.is_none() {
                let Some((idx, carrier)) = self.pick_carrier() else {
                    return Poll::Ready(self.accept_parked(session, payload));
                };
                let generation = carrier.generation;
                let tx = carrier.tx.clone();
                let fut = async move {
                    let permit = tx
                        .reserve_owned()
                        .await
                        .map_err(|_| anyhow::anyhow!("carrier {idx} writer gone"))?;
                    anyhow::Ok(ReservedSlot {
                        idx,
                        generation,
                        permit,
                        carrier,
                    })
                };
                *pending = Some(PendingCapacity { fut: Box::pin(fut) });
            }
            let slot = {
                let p = pending.as_mut().expect("reservation just created");
                match p.fut.as_mut().poll(cx) {
                    Poll::Ready(Ok(slot)) => slot,
                    Poll::Ready(Err(_)) => {
                        *pending = None;
                        continue;
                    }
                    Poll::Pending => return Poll::Pending,
                }
            };
            *pending = None;
            return Poll::Ready(self.accept_with_slot(session, slot, payload));
        }
        Poll::Ready(self.accept_parked(session, payload))
    }

    /// E60 acceptance with a reserved carrier slot: admit, track, enqueue
    /// synchronously. The permit send itself is infallible; if the carrier
    /// died after reserving, the frame stays tracked to its generation and
    /// the stranded-frame replay re-homes it (same obligation as the
    /// tracked-send path).
    fn accept_with_slot(
        &self,
        session: &Arc<Session>,
        slot: ReservedSlot,
        payload: &[u8],
    ) -> anyhow::Result<()> {
        // E72: encode exactly once at admission, BEFORE admit_seq (no
        // locks held; a codec failure can never strand a sequence gap —
        // the helper falls back to stored instead of erroring).
        let wire = self.encode_session_payload(session, payload);
        let seq = self.admit_seq(session)?;
        let bytes =
            Frame::encode_session_borrowed(Kind::Data, self.bond_id, session.id, seq, &wire);
        track_unconfirmed(session, seq, slot.idx, slot.generation, bytes.clone());
        // E60 review F2: charge the carrier exactly like `send_bytes` does
        // (S12 queued backpressure + S14 assigned rate) BEFORE the send;
        // the writer task decrements `queued` per batch it writes.
        slot.carrier
            .queued
            .fetch_add(bytes.len() as u64, Ordering::Relaxed);
        slot.carrier
            .assigned
            .fetch_add(bytes.len() as u64, Ordering::Relaxed);
        let _tx = slot.permit.send(bytes);
        Ok(())
    }

    /// E60 synchronous acceptance into the parked backlog (no usable
    /// carrier, or every pick died during the reserving poll).
    fn accept_parked(
        self: &Arc<Self>,
        session: &Arc<Session>,
        payload: &[u8],
    ) -> anyhow::Result<()> {
        if session.closed() {
            anyhow::bail!("bond session closed");
        }
        // E72: encode exactly once at admission, before admit_seq (see
        // accept_with_slot).
        let wire = self.encode_session_payload(session, payload);
        let seq = self.admit_seq(session)?;
        let bytes =
            Frame::encode_session_borrowed(Kind::Data, self.bond_id, session.id, seq, &wire);
        self.park_frame(session, seq, bytes)
    }

    /// Close a session: idempotent; delivers EOF locally, and (when
    /// `notify_peer`) sends CLOSE AFTER flushing unacked frames — a CLOSE
    /// must never overtake in-flight DATA on another carrier, so we wait
    /// for the cumulative ACKs of everything we sent (liveness-aware
    /// through carrier blackouts, hard-bounded by
    /// [`CLOSE_GRACE_TIMEOUT`]).
    ///
    /// S26 follow-up (D.6): the session stays IN the session map while the
    /// flush runs and is reaped by [`Endpoint::flush_then_close`] at the
    /// end of its flush window. The old code removed it HERE — and the ACK
    /// handler looks sessions up through that map, so the tail ACKs of a
    /// healthy close arrived AFTER the removal and were dropped: the
    /// flush then waited on an impossible drain and burned the WHOLE
    /// 30 s grace on every small-tail close (measured: every
    /// `write → shutdown → read_to_end` integration test took ~30 s on
    /// BOTH platforms — the residual 60 s/90 s outer-deadline CI failures
    /// were this burn plus runner load, not a platform flake). A closing
    /// session is still `closed()` — inbound DATA is dropped for it and
    /// the sweeper's stall/backlog passes no-op on the swap guard — only
    /// ACK processing (and the stranded-frame replay, which the flush
    /// loop also runs itself) stays reachable.
    pub(crate) async fn close_session(
        self: &Arc<Self>,
        session: &Arc<Session>,
        reason: CloseReason,
        notify_peer: bool,
    ) {
        if !self.claim_close(session) {
            return;
        }
        self.finish_close(session, reason, notify_peer);
    }

    // Called only by the owner of the close claim, after releasing reorder.
    fn finish_close(
        self: &Arc<Self>,
        session: &Arc<Session>,
        reason: CloseReason,
        notify_peer: bool,
    ) {
        eprintln!(
            "FINISH_CLOSE: reason={:?}, notify_peer={}",
            reason, notify_peer
        );
        let _ = session.inbound_tx.send(Inbound::Eof(reason));
        // E68 R1: level-triggered termination for pumps parked in target
        // I/O (daemon pumps race their reads/writes against this).
        session.terminated_tx.send_replace(true);
        if notify_peer {
            let session = Arc::clone(session);
            let this = Arc::clone(self);
            // Detached: the flush may legitimately take a moment. The
            // session is reaped at the END of the flush window (see the
            // D.6 note above); the half-close variant never reaps (the
            // session keeps reading).
            if let Ok(handle) = tokio::runtime::Handle::try_current() {
                handle.spawn(async move {
                    this.flush_then_close(session, reason, true).await;
                });
            } else {
                // No runtime to run the flush in: nothing will reap it —
                // degrade to the old immediate removal.
                lock(&self.sessions).remove_active(&session);
            }
        } else {
            // No flush toward the peer (peer-initiated close / pre-dial
            // failures): nobody else will remove it.
            lock(&self.sessions).remove_active(session);
        }
    }

    /// Client write-close: no more DATA will be sent on this session, but
    /// the read side keeps flowing until the daemon's final CLOSE. The
    /// CLOSE frame is sent only after our forward data is fully acked
    /// (overtaking protection — CLOSE is not sequenced). The session
    /// STAYS in the session map (it is still reading; the daemon's final
    /// CLOSE reaps it), so ACKs for its forward tail remain processed —
    /// the flush drains on the peer's next heartbeat ACK.
    pub(crate) fn half_close_session(self: &Arc<Self>, session: &Arc<Session>) {
        if session.closed.load(Ordering::Relaxed)
            || session.write_closed.swap(true, Ordering::Relaxed)
        {
            return;
        }
        // E58: capture the final sequence boundary before spawning the
        // flush. A writer racing this half-close either is admitted before
        // the seal (and therefore must be confirmed) or fails admission -
        // it can never slip in after the boundary was captured.
        let _ = self.seal_boundary(session);
        let session = Arc::clone(session);
        let this = Arc::clone(self);
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            handle.spawn(async move {
                this.flush_then_close(session, CloseReason::Eof, false)
                    .await;
            });
        }
    }

    /// Wait until `session`'s unacked frames are acked (bounded), then send
    /// the CLOSE frame.
    ///
    /// S26 follow-up (D.6): `reap` moves the session's removal out of
    /// `close_session` to the END of the flush window. The old code removed
    /// the session before spawning the flush, which made the tail ACKs of a
    /// HEALTHY close unreachable (the ACK handler routes through the
    /// session map) — the flush then drained nothing and burned the whole
    /// 30 s grace on every small-tail close. With `reap`, the session stays
    /// ACK-reachable through the flush (a healthy close drains on the
    /// peer's next heartbeat ACK, ~1 s) and is removed the moment the
    /// window ends. The half-close variant passes `reap = false`: its
    /// session is still reading — the daemon's final CLOSE reaps it.
    async fn flush_then_close(
        self: &Arc<Self>,
        session: Arc<Session>,
        reason: CloseReason,
        reap: bool,
    ) {
        // E58: the completion obligation is the SEALED sequence boundary,
        // not the replay map's contents. `replay_stranded` removes a frame
        // from the map for the duration of its retransmission; a concurrent
        // flush (the sweeper may replay too) must not read that transient
        // emptiness as "everything was delivered". `confirmed_through`
        // only advances on a validated cumulative ACK and never regresses,
        // so it is the single authoritative answer to "is the peer known
        // to have this prefix?".
        let boundary = self.seal_boundary(&session);
        // The flush window is liveness-aware, not hard-boxed: while the
        // final boundary is unconfirmed AND every carrier is blacked out,
        // CLOSE must not fire (it would overtake recoverable data - silent
        // truncation). [`CLOSE_GRACE_TIMEOUT`] bounds the wait through
        // several full respawn + verify cycles; a healthy close drains on
        // the first pass and proceeds immediately.
        //
        // tokio::time::Instant keeps production semantics identical but
        // lets the grace expiry be exercised under a paused test clock.
        let deadline = tokio::time::Instant::now() + CLOSE_GRACE_TIMEOUT;
        let mut confirmed = false;
        // E74 scoped fix (error-CLOSE promptness): a terminal Error close
        // must NOT wait out the E58 confirmation window. The session is
        // already failed locally (`finish_close` delivered
        // `Inbound::Eof(Error)` and set the termination flag before this
        // task was spawned), and CLOSE(Error) is not a clean EOF — the
        // peer reaps it as an error, so sending it promptly can never
        // present a misleading FIN or a false clean delivery claim. The
        // E58 invariant "confirmed transmission before CLEAN close"
        // applies to CloseReason::Eof, which keeps the full wait below.
        // One best-effort replay pass still runs so already-admitted
        // outbound data is retransmitted, not silently abandoned.
        if reason == CloseReason::Error {
            self.replay_stranded(&session).await;
            confirmed = true;
        }
        while !confirmed && tokio::time::Instant::now() < deadline {
            if self.is_shutting_down() {
                return;
            }
            // S26: the flush window is an ACTIVE retransmission window -
            // the loop replays stranded frames every 25 ms poll itself (a
            // parked frame retransmits onto the first carrier that
            // verifies after a respawn), so the unacked map actually drains
            // instead of waiting on frames nobody will retransmit. Since
            // the D.6 fix the sweeper's and `carrier_died`'s replay passes
            // can ALSO see a closing session (it stays in the session map
            // through this window) - a concurrent replay is harmless: the
            // receiver drops duplicates by design (D17). `replay_stranded`
            // drains everything on one pass when a carrier is usable and
            // parks (then returns) when none is, so polling it costs
            // nothing once the map is clean.
            self.replay_stranded(&session).await;
            if session.confirmed_through() >= boundary {
                confirmed = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        // E58: an expired grace window with an UNCONFIRMED final boundary
        // is a truncated transfer, never a clean end-of-stream. Report it
        // as a terminal Error to the peer (the CLOSE is still attempted
        // below - a protocol-compatible notification is better than a
        // silent vanish) instead of forwarding the original Eof/reason.
        let reason = if confirmed {
            reason
        } else {
            CloseReason::Error
        };
        if !reap && !confirmed {
            // E58 (review finding): a half-close has no peer CLOSE to
            // wait for when its transfer is truncated - the peer treats
            // CLOSE(Error) as a full close and reaps silently. Without a
            // local terminal event the application's read side would wait
            // forever for an EOF that can never arrive. Deliver the error
            // locally and reap this instance; the CLOSE below still
            // notifies the peer. The claim keeps a concurrent peer close
            // from delivering a second terminal event.
            if !session.closed.swap(true, Ordering::Relaxed) {
                self.finish_close(&session, CloseReason::Error, false);
            }
        }
        if reap {
            // End of the flush window — drained, or the grace expired
            // (nothing more will be retransmitted for this session:
            // free the replay bytes, then take the session out of the
            // map so nothing can look it up anymore). Late ACKs from
            // here on are moot: the unacked map is empty or abandoned.
            if !lock(&session.unacked).is_empty() {
                lock(&session.unacked).clear();
            }
            let mut sessions = lock(&self.sessions);
            if !sessions.remove_active(&session) {
                return;
            }
            sessions
                .pending_close
                .insert(session.id, Arc::clone(&session));
        }
        let close = Frame::session(Kind::Close, self.bond_id, session.id, 0, vec![reason as u8])
            .encode_to_vec();
        // S26: the CLOSE is the peer's ONLY EOF signal on this session,
        // and the flush task is its ONLY sender — the sweeper's replay and
        // `carrier_died`'s passes only retransmit DATA, never this CLOSE. A
        // CLOSE that was never queued (no usable carrier at this instant)
        // or was queued onto a carrier that died BEFORE its writer flushed
        // used to hang a fully-caught-up peer FOREVER: its reorder has no
        // gap, so the stall sweeper never fires and its read waits for an
        // EOF that never comes (the 90 s outer-deadline wedges the CI
        // runners hit). The in-flight rule applies: the CLOSE is delivered
        // when it sits on a carrier that still occupies its slot usable;
        // the moment that stops being true it is re-sent (the receiver's
        // close is idempotent — duplicates are harmless). The delivery
        // window spans [`CLOSE_GRACE_TIMEOUT`] — long enough to outwait
        // full respawn + verify cycles on a slow runner; a truly dead
        // bond still ends by the peer's stall timeout (gapped streams)
        // or its application giving up.
        let deadline = tokio::time::Instant::now() + CLOSE_GRACE_TIMEOUT;
        let mut in_flight: Option<(usize, u64)> = None;
        while tokio::time::Instant::now() < deadline {
            if self.is_shutting_down() {
                break;
            }
            let delivered = in_flight.is_some_and(|(idx, gen)| {
                self.carrier_of(idx)
                    .is_some_and(|c| c.generation == gen && c.usable())
            });
            if delivered {
                // The CLOSE sits on a carrier that stayed usable across
                // the grace beat — the writer flushed it.
                break;
            }
            if let Some((idx, carrier)) = self.pick_carrier() {
                // Reserve capacity before taking the registry lock. Recheck
                // ownership and commit to the queue in one critical section.
                let permit = tokio::time::timeout_at(deadline, carrier.tx.reserve()).await;
                if let Ok(Ok(permit)) = permit {
                    let sessions = lock(&self.sessions);
                    let owners = if reap {
                        &sessions.pending_close
                    } else {
                        &sessions.active
                    };
                    if !owns(owners, &session) || (!reap && session.closed()) {
                        break;
                    }
                    if carrier.usable() {
                        carrier
                            .queued
                            .fetch_add(close.len() as u64, Ordering::Relaxed);
                        carrier
                            .assigned
                            .fetch_add(close.len() as u64, Ordering::Relaxed);
                        permit.send(close.clone());
                        in_flight = Some((idx, carrier.generation));
                    }
                }
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
        if reap {
            let mut sessions = lock(&self.sessions);
            if owns(&sessions.pending_close, &session) {
                sessions.pending_close.remove(&session.id);
            }
        }
    }

    /// Pick a live VERIFIED carrier under the endpoint's scheduling
    /// policy (the D17 round-robin became policy-aware in S12 and
    /// capacity-aware in S14 — see [`pick_carrier_index`]). Unverified
    /// (phantom-live) carriers are never schedulable: bytes queued into
    /// them are lost when the tunnel never actually came up.
    ///
    /// S26: a carrier death may land BETWEEN the usable-set snapshot and
    /// the handoff below. The old code returned `None` for that torn
    /// pick — surfacing "no live bond carrier" to a session write while
    /// OTHER carriers were healthy (the runner flake documented since
    /// S11; `carrier_death_mid_stream`'s second-half write failing with
    /// the healthy carrier never picked). The pick now RE-SNAPSHOTS: a
    /// dead pick re-enters with a fresh usable set, and `None` is
    /// returned only when a fresh snapshot is genuinely empty.
    fn pick_carrier(&self) -> Option<(usize, Arc<Carrier>)> {
        for _ in 0..PICK_REPICK_BUDGET {
            let cs = self.carriers.read().expect("carrier lock");
            // Best-effort fairness cursor: concurrent senders may lose a
            // tie-rotation increment (both pick the same carrier —
            // harmless, one extra frame there); correctness never
            // depends on it.
            let slots: Vec<CarrierSlot> = {
                // Snapshot the assignment EWMA under the (short-held)
                // stats lock; a missing entry (fresh carrier) reads as 0.
                let rates = lock(&self.rates);
                cs.iter()
                    .enumerate()
                    .filter(|(_, c)| c.usable())
                    .map(|(_, c)| CarrierSlot {
                        idx: c.idx,
                        queued: c.queued.load(Ordering::Relaxed),
                        rtt_ms: c.rtt_ms.load(Ordering::Relaxed),
                        assign_bps: rates.assign_ewma.get(c.idx).copied().unwrap_or(0.0),
                        deliver_bps: c.deliver_bps.load(Ordering::Relaxed) as f64,
                    })
                    .collect()
            };
            if slots.is_empty() {
                return None; // genuinely no usable carrier right now
            }
            let mut cursor = self.rr.load(Ordering::Relaxed);
            let idx = pick_carrier_index(self.carrier_policy, &slots, &mut cursor)?;
            self.rr.store(cursor, Ordering::Relaxed);
            // Handoff under the SAME guard that produced the snapshot: a
            // usable() flip mid-pick fails the filter and RETRIES with a
            // fresh snapshot (which excludes the dead carrier) instead of
            // reporting "no live carrier" while healthy ones exist.
            if let Some(carrier) = cs.get(idx).cloned().filter(|c| c.usable()) {
                return Some((idx, carrier));
            }
        }
        None // every pick in the budget lost its carrier to a death storm
    }

    /// Queue encoded bytes on a specific carrier. Returns the GENERATION
    /// of the carrier the bytes were queued into (S26): the caller tags
    /// tracked frames with it, so an in-flight frame stays distinguishable
    /// from a stranded one across a slot replacement.
    async fn send_bytes(&self, carrier_idx: usize, bytes: Vec<u8>) -> anyhow::Result<u64> {
        let carrier = self
            .carriers
            .read()
            .expect("carrier lock")
            .get(carrier_idx)
            .cloned()
            .filter(|c| c.usable())
            .ok_or_else(|| anyhow::anyhow!("carrier {carrier_idx} not usable"))?;
        // S12: count the bytes as queued BEFORE the send (backpressure
        // accounting for the Balanced / Priority picks); S14: also count
        // them as ASSIGNED (the rate the scheduler offers this carrier —
        // differenced into an EWMA by the sweeper).
        carrier
            .queued
            .fetch_add(bytes.len() as u64, Ordering::Relaxed);
        carrier
            .assigned
            .fetch_add(bytes.len() as u64, Ordering::Relaxed);
        if carrier
            .tx
            .send(bytes)
            .await
            .map_err(|_| anyhow::anyhow!("carrier {carrier_idx} writer gone"))
            .is_err()
        {
            // The writer is gone: the queue will never drain. Reset so a
            // respawned carrier (or this dead one, briefly) does not read
            // as eternally backlogged.
            carrier.queued.store(0, Ordering::Relaxed);
            return Err(anyhow::anyhow!("carrier {carrier_idx} writer gone"));
        }
        Ok(carrier.generation)
    }

    /// Queue encoded bytes on the scheduler's carrier pick (retrying past
    /// the pick-vs-death race; fire-and-forget frames only).
    async fn schedule_bytes(&self, bytes: Vec<u8>) -> anyhow::Result<()> {
        let mut last_err = None;
        for _ in 0..4 {
            let Some((idx, _c)) = self.pick_carrier() else {
                break;
            };
            match self.send_bytes(idx, bytes.clone()).await {
                Ok(_) => return Ok(()),
                Err(e) => last_err = Some(e),
            }
        }
        Err(last_err.unwrap_or_else(|| anyhow::anyhow!("no live bond carrier")))
    }

    /// Carrier death: mark dead, replay its unacked frames elsewhere,
    /// (client) schedule a respawn attempt — even when ALL carriers died
    /// (the recovery story of D17: a Wi-Fi blip must not kill the tunnel).
    ///
    /// S26: `generation` identifies WHICH carrier object died — a respawn
    /// REPLACES the slot, and a report from the replaced carrier's tasks
    /// (or an equivalent stale report arriving late) must be ignored: it
    /// used to flip the FRESH occupant's alive flag, killing healthy
    /// replacement carriers and cascading into a respawn storm (the
    /// instrumentation trail behind the documented runner flake).
    pub(crate) async fn carrier_died(
        self: &Arc<Self>,
        idx: usize,
        generation: u64,
        why: &'static str,
    ) {
        let Some(carrier) = self.carrier_of(idx) else {
            return;
        };
        if carrier.generation != generation {
            tracing::debug!(
                carrier = idx,
                generation,
                current = carrier.generation,
                why,
                "stale bond carrier death report ignored (carrier replaced)"
            );
            return; // the report predates the current occupant
        }
        if !carrier.retire() {
            return; // already handled
        }
        lock(&self.pending_verify).retain(|_, v| *v != (idx, generation));
        if !self.is_server && self.live_carriers() == 0 {
            self.payload_ok.store(false, Ordering::Release);
        }
        if let Some(repair) = self.repair.get(idx) {
            repair.notify_one();
        }
        tracing::info!(carrier = idx, why, "bond carrier down");
        // Replay the dead carrier's unacked frames (S26: the generalized
        // stranded-frame replay — the dead carrier is now !usable, so
        // exactly its frames are stranded; frames tagged to healthy
        // carriers are never touched).
        let sessions: Vec<Arc<Session>> = lock(&self.sessions).active.values().cloned().collect();
        for s in &sessions {
            self.replay_stranded(s).await;
        }
    }

    /// S26: replay one session's STRANDED unacked frames — frames whose
    /// tagged carrier is no longer usable (a death parked them when no
    /// carrier was live, or their carrier died while they sat queued).
    /// Frames tagged to a USABLE carrier are never touched (they are in
    /// flight, not stranded). Each stranded frame is re-tagged onto a
    /// usable carrier and sent; with no usable carrier it is PARKED under
    /// the [`PARKED_CARRIER`] tag and the next sweep pass retries it (the
    /// stall timeout backstops a bond that never recovers).
    ///
    /// Callers: `carrier_died` (the death handler) and the sweeper's
    /// per-tick recovery pass — so a parked frame rides the FIRST usable
    /// carrier after a respawn verifies, instead of ending in the 10 s
    /// stall-close (the D17 recovery story previously lost exactly these
    /// bytes).
    async fn replay_stranded(self: &Arc<Self>, session: &Arc<Session>) {
        loop {
            // Take ONE stranded frame under scoped locks (never across an
            // await); a concurrent ACK of the same seq simply loses its
            // race with us — the receiver drops duplicates by design
            // (D17), so a double send is always safe.
            let taken = {
                let cs = self.carriers.read().expect("carrier lock");
                let mut un = lock(&session.unacked);
                let mut stranded = None;
                for (seq, (c, gen, _)) in un.iter() {
                    // In flight only while the SAME carrier object still
                    // occupies the slot AND is usable (S26: a replaced
                    // carrier can never deliver a frame tagged to it).
                    if !cs
                        .get(*c)
                        .is_some_and(|k| k.generation == *gen && k.usable())
                    {
                        stranded = Some(*seq);
                        break;
                    }
                }
                match stranded {
                    Some(seq) => {
                        let (_, _, bytes) = un.remove(&seq).expect("just found");
                        Some((seq, bytes))
                    }
                    None => None,
                }
            };
            let Some((seq, bytes)) = taken else {
                return; // nothing stranded on this session
            };
            // E58 test-only: expose the remove→reinsert window of the
            // PRODUCTION replay path so a concurrent flush can be observed
            // checking completion while this frame is out of the map.
            #[cfg(test)]
            let gate = lock(&self.replay_gate).take();
            #[cfg(test)]
            if let Some(gate) = gate {
                let _ = gate.removed.send(seq);
                let _ = gate.resume.await;
            }
            // E58: an ACK may arrive while the frame is out of the map. A
            // confirmed frame must never be resurrected (it would keep the
            // map non-empty forever and re-send data the peer already has).
            if seq < session.confirmed_through() {
                continue;
            }
            match self.pick_carrier() {
                Some((new_idx, new_c)) => {
                    track_unconfirmed(session, seq, new_idx, new_c.generation, bytes.clone());
                    if self.send_bytes(new_idx, bytes).await.is_err() {
                        // The pick went stale mid-replay: the frame is
                        // already re-tagged to the dying carrier — the next
                        // sweep pass (or that carrier's death handling)
                        // replays it again.
                    }
                }
                None => {
                    // No usable carrier: park the frame for the next pass.
                    track_unconfirmed(session, seq, PARKED_CARRIER, PARKED_GENERATION, bytes);
                    return;
                }
            }
        }
    }

    /// One owner per configured slot, including slots absent on first dial.
    /// A failed burst cools down; a later engine verification wakes it early.
    pub(crate) fn start_repairs(self: &Arc<Self>) {
        for idx in 0..self.links.len() {
            let ep = Arc::clone(self);
            let mut shutdown = self.shutdown.subscribe();
            self.spawn_task(async move {
                tokio::select! {
                    biased;
                    _ = shutdown.wait_for(|done| *done) => {}
                    _ = ep.repair_loop(idx) => {}
                }
            });
        }
    }

    pub(crate) fn link_changed(&self, idx: usize) {
        self.repair[idx].notify_one();
    }

    async fn repair_loop(self: &Arc<Self>, idx: usize) {
        let link = &self.links[idx];
        let target = self.merge_target.as_ref().expect("client target");
        let mut failures = 0;
        let changed = &self.repair[idx];
        loop {
            if let Some(carrier) = self.carrier_of(idx).filter(|c| c.alive()) {
                if carrier.current() {
                    changed.notified().await;
                    continue;
                }
                self.carrier_died(idx, carrier.generation, "engine retired")
                    .await;
            }
            let Some(token) = link.traffic_generation() else {
                changed.notified().await;
                continue;
            };
            if self.is_shutting_down() {
                return;
            }
            if let Ok(Ok(stream)) = tokio::time::timeout(DIAL_TIMEOUT, link.connect(target)).await {
                if Some(token) == link.traffic_generation()
                    && self
                        .attach_carrier_at(stream, link.name().to_owned(), idx)
                        .await
                        .is_ok()
                {
                    if !self
                        .await_verified(&[idx], VERIFY_PONG_TIMEOUT)
                        .await
                        .is_empty()
                    {
                        tracing::info!(carrier = idx, "bond carrier verified after repair");
                        failures = 0;
                        continue;
                    }
                    self.abandon_unverified(idx);
                }
            }
            failures += 1;
            if failures >= CARRIER_RESPAWN_ATTEMPTS {
                failures = 0;
                tracing::warn!(carrier = idx, "bond carrier repair cooling down");
                tokio::select! {
                    _ = changed.notified() => {}
                    _ = tokio::time::sleep(Duration::from_secs(10)) => {}
                }
            } else {
                tokio::time::sleep(CARRIER_RESPAWN_BACKOFF).await;
            }
        }
    }

    /// Periodic maintenance: carrier-death reports, pings, liveness,
    /// stall + backlog sweeps.
    pub(crate) async fn sweeper_task(self: Arc<Self>) {
        let mut tick = tokio::time::interval(SWEEP_INTERVAL);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        let mut shutdown = self.shutdown.subscribe();
        let mut deaths = lock(&self.death_rx)
            .take()
            .expect("sweeper spawns exactly once");
        loop {
            let woke = tokio::select! {
                biased;
                changed = shutdown.changed() => {
                    if changed.is_err() || *shutdown.borrow() {
                        break;
                    }
                    continue;
                }
                death = deaths.recv() => match death {
                    Some((idx, generation, why)) => {
                        self.carrier_died(idx, generation, why).await;
                        continue;
                    }
                    None => break,
                },
                _ = tick.tick() => "tick",
            };
            let _ = woke;
            // 0) S26 stranded-frame recovery: unacked frames whose tagged
            //    carrier is no longer usable (parked by a death that found
            //    no live carrier, or stranded when their carrier died
            //    after the pick) are replayed onto a usable carrier. One
            //    pass per tick, both ends — a parked frame rides the first
            //    carrier that verifies after a respawn instead of ending
            //    in the stall sweeper.
            {
                let sessions: Vec<Arc<Session>> =
                    lock(&self.sessions).active.values().cloned().collect();
                for s in &sessions {
                    self.replay_stranded(s).await;
                }
            }
            // 1) S14 rate sweep: difference every carrier's assigned /
            //    received counters into EWMA rates (the scheduler's input
            //    on this end) and snapshot the per-carrier inbound EWMA
            //    (the report the pings below carry to the peer).
            let carriers: Vec<Arc<Carrier>> = self
                .carriers
                .read()
                .expect("carrier lock")
                .iter()
                .cloned()
                .collect();
            let reports: Vec<(usize, u64)> = {
                let mut rates = lock(&self.rates);
                let n = carriers.len();
                if rates.prev_assigned.len() != n {
                    // Table changed (first sweep / respawn / new carrier):
                    // re-seed from the current counters — deltas start
                    // next sweep.
                    rates.prev_assigned = carriers
                        .iter()
                        .map(|c| c.assigned.load(Ordering::Relaxed))
                        .collect();
                    rates.prev_down = carriers
                        .iter()
                        .map(|c| c.bytes_down.load(Ordering::Relaxed))
                        .collect();
                    rates.assign_ewma.resize(n, 0.0);
                    rates.inbound_ewma.resize(n, 0.0);
                }
                let dt = SWEEP_INTERVAL.as_secs_f64().max(0.001);
                carriers
                    .iter()
                    .enumerate()
                    .map(|(i, c)| {
                        let cur_a = c.assigned.load(Ordering::Relaxed);
                        let cur_d = c.bytes_down.load(Ordering::Relaxed);
                        // saturating_sub: a respawned carrier's counters
                        // restart at 0 — read as "reset", delta = current.
                        let d_assigned = cur_a.saturating_sub(rates.prev_assigned[i]) as f64 / dt;
                        let d_down = cur_d.saturating_sub(rates.prev_down[i]) as f64 / dt;
                        rates.prev_assigned[i] = cur_a;
                        rates.prev_down[i] = cur_d;
                        rates.assign_ewma[i] = RATE_EWMA_ALPHA * d_assigned
                            + (1.0 - RATE_EWMA_ALPHA) * rates.assign_ewma[i];
                        rates.inbound_ewma[i] = RATE_EWMA_ALPHA * d_down
                            + (1.0 - RATE_EWMA_ALPHA) * rates.inbound_ewma[i];
                        (c.idx, rates.inbound_ewma[i].max(0.0) as u64)
                    })
                    .collect()
            };
            // E72 (client): legacy-echo terminalization (see
            // `check_comp_offer_expiry`; measured from the FIRST offer).
            self.check_comp_offer_expiry();
            // 1b) Ping every live carrier (RTT + keepalive); since S14 the
            //     payload carries [ts_ms, inbound_bps] — this end's
            //     measured receive rate on THAT carrier, which the peer's
            //     scheduler scores as the carrier's delivery capacity.
            // E73 Track C: the compression OFFER ext instead carries the
            // AGGREGATE inbound goodput summed across carriers (a
            // measured-goodput proxy for the envelope, never a claimed
            // capacity estimate). E74: while nothing has been measured,
            // the offer carries RATE_UNKNOWN instead of 0, so the server
            // starts in the conservative low-cost band rather than
            // assuming a slow link; once measured, a later idle (0)
            // reading keeps the last measured rate (stale, documented)
            // instead of flapping to the slow band.
            let aggregate_inbound_bps: u64 = reports.iter().map(|(_, bps)| *bps).sum();
            let (offer_rate, last_measured) = compression::next_offer_rate(
                aggregate_inbound_bps,
                self.comp_last_rate.load(Ordering::Relaxed),
            );
            self.comp_last_rate.store(last_measured, Ordering::Relaxed);
            for (idx, inbound_bps) in reports {
                let Some(c) = self.carrier_of(idx) else {
                    continue;
                };
                // S26: keepalive pings ride only USABLE carriers. An
                // unverified client carrier is mid-verify — its own
                // verify ping is in flight (the S11 probe) and the pong
                // timeout guards the rest. The old `alive()`-only gate
                // made `send_bytes` (which demands `usable()`) fail for
                // every carrier whose pong was merely slow, and the
                // resulting "ping send failed" death report killed
                // healthy freshly respawned slots — the respawn thrash
                // behind the runner flake (LEDGER: "no live bond carrier",
                // S11–S25).
                if !c.usable() {
                    continue;
                }
                let seq = self.next_ping_seq.fetch_add(1, Ordering::Relaxed);
                let mut payload = now_millis().to_le_bytes().to_vec();
                payload.extend_from_slice(&inbound_bps.to_le_bytes());
                // E72 (client): while negotiation is Pending, re-offer on
                // every sweep ping (a respawned carrier or a late daemon
                // start still converges); the ACCEPT installs first-wins.
                // E73/E74: the ext rate is the aggregate-derived offer
                // rate (above), not this carrier's own inbound_bps
                // (which stays in the report field for the peer
                // scheduler, unchanged); `offer_ext_bytes` appends it
                // to the ext body.
                if let Some(offer) = self.current_offer(offer_rate) {
                    payload.extend_from_slice(&compression::offer_ext_bytes(&offer));
                }
                let ping = Frame::control(Kind::Ping, self.bond_id, seq, payload).encode_to_vec();
                let pinged_generation = c.generation;
                if self.send_bytes(c.idx, ping).await.is_err() {
                    let _ = self
                        .death_tx
                        .send((c.idx, pinged_generation, "ping send failed"));
                }
            }
            // 2) Carrier liveness: nothing received for PONG_TIMEOUT.
            let now = now_millis();
            let liveness: Vec<Arc<Carrier>> = self
                .carriers
                .read()
                .expect("carrier lock")
                .iter()
                .cloned()
                .collect();
            for c in liveness {
                if c.alive()
                    && now.saturating_sub(c.last_rx_ms.load(Ordering::Relaxed))
                        > PONG_TIMEOUT.as_millis() as u64
                {
                    let _ = self.death_tx.send((c.idx, c.generation, "pong timeout"));
                }
            }
            // 3) Session stall + backlog + pending-open sweeps.
            let sessions: Vec<Arc<Session>> =
                lock(&self.sessions).active.values().cloned().collect();
            for s in sessions {
                let (stalled, backlog) = {
                    let reorder = lock(&s.reorder);
                    let stalled =
                        reorder.has_gap() && lock(&s.last_progress).elapsed() > STALL_TIMEOUT;
                    (stalled, s.backlog.load(Ordering::Relaxed))
                };
                let zombie_open = self.is_server
                    && !s.opened_delivered.load(Ordering::Relaxed)
                    && lock(&s.created)
                        .map(|c| c.elapsed() > PENDING_OPEN_TIMEOUT)
                        .unwrap_or(false);
                if stalled || zombie_open {
                    tracing::warn!(session = s.id, stalled, zombie_open, "bond session closing");
                    self.close_session(&s, CloseReason::Stall, true).await;
                } else if backlog > APP_BACKLOG_CAP {
                    tracing::warn!(session = s.id, backlog, "bond session backlog cap exceeded");
                    self.close_session(&s, CloseReason::Error, true).await;
                }
            }
        }
    }

    /// Client status surface: one row per carrier.
    pub fn carrier_snapshot(&self) -> Vec<CarrierSnapshot> {
        self.carriers
            .read()
            .expect("carrier lock")
            .iter()
            .map(|c| CarrierSnapshot {
                idx: c.idx,
                name: c.name.clone(),
                // Honest status (S11): a dialed-but-unproven carrier is NOT
                // alive — the GUI must not show a phantom carrier as up.
                alive: c.usable(),
                rtt_ms: (c.rtt_ms.load(Ordering::Relaxed) > 0)
                    .then(|| c.rtt_ms.load(Ordering::Relaxed)),
                bytes_up: c.bytes_up.load(Ordering::Relaxed),
                bytes_down: c.bytes_down.load(Ordering::Relaxed),
            })
            .collect()
    }

    /// Number of usable (alive AND verified) carriers.
    pub fn live_carriers(&self) -> usize {
        self.carriers
            .read()
            .expect("carrier lock")
            .iter()
            .filter(|c| c.usable())
            .count()
    }

    /// Number of open sessions.
    pub fn session_count(&self) -> usize {
        lock(&self.sessions).active.len()
    }

    /// True when no carrier is usable (alive AND verified).
    pub fn all_carriers_dead(&self) -> bool {
        !self
            .carriers
            .read()
            .expect("carrier lock")
            .iter()
            .any(|c| c.usable())
    }

    /// Daemon-side: take the inbound receiver of a remote session (exactly
    /// once; the pump consumes it).
    pub(crate) fn take_inbound(
        &self,
        id: u32,
    ) -> Option<(Arc<Session>, mpsc::UnboundedReceiver<Inbound>)> {
        let session = self.session_of(id)?;
        let rx = lock(&session.inbound_rx).take()?;
        Some((session, rx))
    }
}

#[cfg(test)]
mod scheduling_tests {
    use super::*;

    fn slot(idx: usize, queued: u64, rtt_ms: u32) -> CarrierSlot {
        CarrierSlot {
            idx,
            queued,
            rtt_ms,
            // No peer report: exercises the S12 fallback paths (least
            // writer backpressure) until a delivery rate arrives.
            assign_bps: 0.0,
            deliver_bps: 0.0,
        }
    }

    /// Capacity-aware slot with explicit S14 rate state.
    fn cap_slot(idx: usize, queued: u64, rtt_ms: u32, assign: f64, deliver: f64) -> CarrierSlot {
        CarrierSlot {
            idx,
            queued,
            rtt_ms,
            assign_bps: assign,
            deliver_bps: deliver,
        }
    }

    fn pick1(policy: mt_net::MergePolicy, slots: &[CarrierSlot]) -> Option<usize> {
        let mut cursor = 0u64;
        pick_carrier_index(policy, slots, &mut cursor)
    }

    /// Track E P1 regression: the legacy-echo timeout is measured from
    /// the FIRST offer — per-sweep re-offers must not re-stamp it, or a
    /// pre-E72 server leaves the bond Pending forever.
    #[test]
    fn comp_offer_expiry_terminalizes_legacy_peer() {
        let req = CompressionRequest {
            enabled: true,
            pref: None,
            adaptive: true,
            slider: 50,
        };
        let ep = Endpoint::client_with_policy_compression(
            99,
            Vec::new(),
            mt_net::TargetAddr {
                host: mt_net::Host::Domain("example.com".into()),
                port: 443,
            },
            mt_net::MergePolicy::RoundRobin,
            req,
        );
        assert!(ep.comp_state().is_pending());
        assert!(ep.current_offer(0).is_some());
        ep.check_comp_offer_expiry();
        assert!(ep.comp_state().is_pending(), "fresh offer must not expire");

        // Simulate 16s of unanswered (echoed) offers: backdate the
        // first-offer stamp, then re-offer as the sweeper would.
        {
            let mut slot = lock(&ep.last_offer);
            let (offer, _) = *slot.as_ref().unwrap();
            *slot = Some((offer, Instant::now() - Duration::from_secs(16)));
        }
        assert!(
            ep.current_offer(0).is_some(),
            "still pending before expiry check"
        );
        ep.check_comp_offer_expiry();
        assert_eq!(
            ep.comp_state(),
            BondCompression::Unsupported(BondCompression::REASON_LEGACY_ECHO),
            "echoed offer older than 15s must terminalize as legacy"
        );
    }

    /// E73 Track A3: a session's compression snapshot is immutable
    /// after creation. Bond-level state transitions (negotiated
    /// install, terminal unsupported install) never retroactively
    /// change an existing session's snapshot, chunk cap, or encoding
    /// — a session created pre-negotiation stays byte-identical
    /// legacy; a negotiated session stays negotiated (first-wins
    /// bond state can never downgrade it either).
    #[test]
    fn e73_session_snapshot_immutable_after_creation() {
        let req = CompressionRequest {
            enabled: true,
            pref: Some(compression::CodecKind::Zstd),
            adaptive: false,
            slider: 80,
        };
        let ep = Endpoint::client_with_policy_compression(
            77,
            Vec::new(),
            mt_net::TargetAddr {
                host: mt_net::Host::Domain("example.com".into()),
                port: 443,
            },
            mt_net::MergePolicy::RoundRobin,
            req,
        );
        assert!(ep.comp_state().is_pending());

        // Session created BEFORE negotiation settles: legacy snapshot.
        let legacy = Session::new(1);
        assert_eq!(legacy.comp_snapshot(), Negotiated::legacy());
        assert_eq!(legacy.chunk_cap(), frame::MAX_PAYLOAD);

        let zdir = compression::DirCfg::new(Some(compression::CodecKind::Zstd), 10, 10, false, 1);
        let neg = Negotiated {
            up: zdir,
            down: zdir,
            adaptive: false,
        };
        ep.install_comp_negotiated(neg);
        assert_eq!(ep.comp_state(), BondCompression::Negotiated(neg));

        // The pre-negotiation session is untouched: same snapshot,
        // same chunk cap, still encodes legacy-verbatim (no discr.).
        assert_eq!(legacy.comp_snapshot(), Negotiated::legacy());
        assert_eq!(legacy.chunk_cap(), frame::MAX_PAYLOAD);
        let payload = vec![b'a'; 4096];
        assert_eq!(ep.encode_session_payload(&legacy, &payload), payload);

        // A negotiated session keeps its snapshot even if a terminal
        // unsupported install is attempted afterwards (first-wins).
        let modern = Session::with_compression(2, neg);
        ep.install_comp_unsupported(BondCompression::REASON_LEGACY_ECHO);
        assert_eq!(ep.comp_state(), BondCompression::Negotiated(neg));
        assert_eq!(modern.comp_snapshot(), neg);
        assert_eq!(modern.chunk_cap(), frame::MAX_PAYLOAD - 1);
        let wire = ep.encode_session_payload(&modern, &payload);
        assert_eq!(wire.first().copied(), Some(compression::ID_ZSTD));
        assert_eq!(
            compression::decode_wire_payload(wire, Some(compression::CodecKind::Zstd)).unwrap(),
            payload
        );
        // And the legacy session STILL encodes verbatim afterwards.
        assert_eq!(ep.encode_session_payload(&legacy, &payload), payload);
    }

    /// E73 Track A6: a legacy (pre-E72) peer echoes the offer-bearing
    /// PING payload back verbatim as PONG. The real PONG handler must
    /// NOT mistake that echo for an ACCEPT or a DECLINE — the bond
    /// stays Pending until the documented 15 s first-offer expiry
    /// terminalizes it as REASON_LEGACY_ECHO.
    #[tokio::test]
    async fn e73_legacy_echo_pong_never_installs_negotiation() {
        let req = CompressionRequest {
            enabled: true,
            pref: None,
            adaptive: true,
            slider: 50,
        };
        let ep = Endpoint::client_with_policy_compression(
            98,
            Vec::new(),
            mt_net::TargetAddr {
                host: mt_net::Host::Domain("example.com".into()),
                port: 443,
            },
            mt_net::MergePolicy::RoundRobin,
            req,
        );
        assert!(
            ep.comp_state().is_pending(),
            "enabled request starts Pending"
        );
        let offer = ep.current_offer(0).expect("offer while pending");
        // Shape of the legacy echo: 16-byte ping base + offer ext,
        // returned byte-for-byte inside a PONG.
        let mut echo = vec![0u8; 16];
        echo.extend_from_slice(&compression::offer_ext_bytes(&offer));
        assert!(matches!(
            compression::parse_ping_ext(&echo),
            Some(compression::PingExt::Offer(_))
        ));
        let pong = Frame::control(Kind::Pong, 98, 7, echo);
        ep.handle_frame(0, pong).await.unwrap();
        assert!(
            ep.comp_state().is_pending(),
            "plain legacy echo must neither negotiate nor decline"
        );
        // Expiry (first-offer stamp aged past 15 s) terminalizes it.
        {
            let mut slot = lock(&ep.last_offer);
            let (offer, _) = *slot.as_ref().unwrap();
            *slot = Some((offer, Instant::now() - Duration::from_secs(16)));
        }
        ep.check_comp_offer_expiry();
        assert_eq!(
            ep.comp_state(),
            BondCompression::Unsupported(BondCompression::REASON_LEGACY_ECHO)
        );
    }

    #[test]
    fn failover_takes_the_first_live_carrier() {
        let slots = [slot(0, 900_000, 0), slot(1, 0, 0), slot(2, 0, 0)];
        assert_eq!(pick1(mt_net::MergePolicy::Failover, &slots), Some(0));
        assert_eq!(pick1(mt_net::MergePolicy::Failover, &[]), None);
    }

    #[test]
    fn round_robin_cycles_the_cursor() {
        let slots = [slot(0, 0, 0), slot(1, 0, 0), slot(2, 0, 0)];
        let mut cursor = 0u64;
        let seq: Vec<usize> = (0..4)
            .map(|_| {
                pick_carrier_index(mt_net::MergePolicy::RoundRobin, &slots, &mut cursor).unwrap()
            })
            .collect();
        assert_eq!(seq, vec![0, 1, 2, 0]);
        assert_eq!(cursor, 4);
    }

    #[test]
    fn lowest_latency_prefers_sampled_rtt_then_known_over_unknown() {
        // Fastest sampled carrier wins.
        let slots = [slot(0, 0, 120), slot(1, 0, 0), slot(2, 0, 45)];
        assert_eq!(
            pick1(mt_net::MergePolicy::LowestLatency, &slots),
            Some(2),
            "known 45 ms beats unknown and known 120 ms"
        );
        // A sample beats no sample (0 = not yet measured).
        let unknowns = [slot(0, 0, 0), slot(1, 0, 300)];
        assert_eq!(
            pick1(mt_net::MergePolicy::LowestLatency, &unknowns),
            Some(1)
        );
        // All unknown → first.
        let all_unknown = [slot(0, 0, 0), slot(1, 0, 0)];
        assert_eq!(
            pick1(mt_net::MergePolicy::LowestLatency, &all_unknown),
            Some(0)
        );
    }

    #[test]
    fn balanced_picks_the_least_backlogged_carrier() {
        // The user's exact complaint shape: one adapter carries the fat
        // flow (deep queue), the others are nearly drained.
        let slots = [
            slot(0, 800_000, 30),
            slot(1, 120_000, 40),
            slot(2, 5_000, 55),
        ];
        assert_eq!(pick1(mt_net::MergePolicy::Balanced, &slots), Some(2));
    }

    #[test]
    fn balanced_ties_rotate() {
        let slots = [slot(0, 0, 0), slot(1, 0, 0), slot(2, 0, 0)];
        let mut cursor = 0u64;
        let seq: Vec<usize> = (0..3)
            .map(|_| {
                pick_carrier_index(mt_net::MergePolicy::Balanced, &slots, &mut cursor).unwrap()
            })
            .collect();
        assert_eq!(seq, vec![0, 1, 2], "equal queues rotate like round-robin");
    }

    #[test]
    fn priority_fills_in_order_until_the_queue_backs_up() {
        // Everything below the high-water mark rides carrier 0.
        let healthy = [slot(0, 100_000, 30), slot(1, 0, 40), slot(2, 0, 55)];
        assert_eq!(pick1(mt_net::MergePolicy::Priority, &healthy), Some(0));
        // Carrier 0 backed up (≥ high water) → spill to carrier 1.
        let c0_saturated = [
            slot(0, PRIORITY_QUEUE_HIGH_WATER, 30),
            slot(1, 200_000, 40),
            slot(2, 0, 55),
        ];
        assert_eq!(pick1(mt_net::MergePolicy::Priority, &c0_saturated), Some(1));
        // Everything backed up → the least-queued carrier takes the excess.
        let all_saturated = [
            slot(0, 2_000_000, 30),
            slot(1, 700_000, 40),
            slot(2, 1_500_000, 55),
        ];
        assert_eq!(
            pick1(mt_net::MergePolicy::Priority, &all_saturated),
            Some(1)
        );
    }

    #[test]
    fn carrier_score_is_relative_load_with_probe_floor() {
        // Keeping up: offered == delivered → score 1.0.
        let ok = cap_slot(0, 0, 0, 1_000_000.0, 1_000_000.0);
        assert!((carrier_score(&ok) - 1.0).abs() < 1e-9);
        // Over-committed uplink: 2 MiB/s offered on a 1 MiB/s path → 2.0.
        let over = cap_slot(0, 0, 0, 2_000_000.0, 1_000_000.0);
        assert!((carrier_score(&over) - 2.0).abs() < 1e-9);
        // No report yet → probed at PROBE_BPS: 64 KiB/s offered → 2.0.
        let probe = cap_slot(0, 0, 0, 2.0 * PROBE_BPS, 0.0);
        assert!((carrier_score(&probe) - 2.0).abs() < 1e-9);
        // Idle + no report → 0 (looks free).
        let idle = cap_slot(0, 0, 0, 0.0, 0.0);
        assert_eq!(carrier_score(&idle), 0.0);
    }

    #[test]
    fn balanced_capacity_aware_bypasses_the_saturated_adapter() {
        // The user's saturation complaint: adapter 0 (Wi-Fi) is at its
        // ceiling — it is OFFERED 1.6 MiB/s but only DELIVERS 1.0 — while
        // adapter 1 (Ethernet) has headroom (offered 0.2, delivers 2.0).
        // Capacity-aware Balanced must pick adapter 1 even though adapter
        // 0 has the SHALLOWER writer queue (queue depth alone is not a
        // saturation signal).
        let slots = [
            cap_slot(0, 10_000, 30, 1.6 * 1024.0 * 1024.0, 1.0 * 1024.0 * 1024.0),
            cap_slot(1, 900_000, 40, 0.2 * 1024.0 * 1024.0, 2.0 * 1024.0 * 1024.0),
        ];
        assert_eq!(pick1(mt_net::MergePolicy::Balanced, &slots), Some(1));
        // Equal relative load (both 0.5, above the probe floor) →
        // capacity-proportional tie via the cursor.
        let tied = [
            cap_slot(0, 0, 30, 1.0 * 1024.0 * 1024.0, 2.0 * 1024.0 * 1024.0),
            cap_slot(1, 0, 40, 0.5 * 1024.0 * 1024.0, 1.0 * 1024.0 * 1024.0),
        ];
        let mut cursor = 0u64;
        let seq: Vec<usize> = (0..2)
            .map(|_| pick_carrier_index(mt_net::MergePolicy::Balanced, &tied, &mut cursor).unwrap())
            .collect();
        assert_eq!(seq, vec![0, 1]);
    }

    #[test]
    fn balanced_spreads_proportionally_to_reported_capacity() {
        // 10:1 capacity ratio. Greedy min-relative-load picking converges
        // on the equilibrium where every carrier's assign/deliver ratio is
        // equal — i.e. the fat path ends up carrying ~10x the thin one's
        // share. Assert the crossover points around that equilibrium.
        let fat = cap_slot(0, 0, 30, 0.0, 10_000_000.0);
        let thin = cap_slot(1, 0, 40, 3_000_000.0, 1_000_000.0);
        // fat score 0 < thin score 3.0 → fat wins; still winning at 0.4.
        let mut slots = [fat, thin];
        assert_eq!(pick1(mt_net::MergePolicy::Balanced, &slots), Some(0));
        slots[0].assign_bps = 4_000_000.0; // 0.4 < 3.0
        assert_eq!(pick1(mt_net::MergePolicy::Balanced, &slots), Some(0));
        // Near equilibrium (fat 0.99 vs thin 1.0) fat still wins…
        slots[0].assign_bps = 9_900_000.0; // 0.99
        slots[1].assign_bps = 1_000_000.0; // 1.0
        assert_eq!(pick1(mt_net::MergePolicy::Balanced, &slots), Some(0));
        // …and flips the moment its relative load exceeds thin's.
        slots[0].assign_bps = 10_100_000.0; // 1.01 > 1.0
        assert_eq!(pick1(mt_net::MergePolicy::Balanced, &slots), Some(1));
    }

    #[test]
    fn priority_spills_when_relative_load_exceeds_ratio() {
        // Adapter 0 is #1 in user order and its writer queue is EMPTY —
        // but the peer reports it only delivers 1 MiB/s while it is being
        // offered 1.2 MiB/s (score 1.2 ≥ PRIORITY_SPILL_RATIO) → spill to
        // adapter 1 even though its queue is deeper.
        let c0_ceiling = [
            cap_slot(0, 0, 30, 1.2 * 1024.0 * 1024.0, 1.0 * 1024.0 * 1024.0),
            cap_slot(1, 300_000, 40, 0.1 * 1024.0 * 1024.0, 4.0 * 1024.0 * 1024.0),
        ];
        assert_eq!(
            pick1(mt_net::MergePolicy::Priority, &c0_ceiling),
            Some(1),
            "queue-empty but over-reported #1 must spill"
        );
        // Just under the ratio (1.1 < 1.15) → #1 keeps filling.
        let c0_healthy = [
            cap_slot(0, 0, 30, 1.1 * 1024.0 * 1024.0, 1.0 * 1024.0 * 1024.0),
            cap_slot(1, 300_000, 40, 0.1 * 1024.0 * 1024.0, 4.0 * 1024.0 * 1024.0),
        ];
        assert_eq!(pick1(mt_net::MergePolicy::Priority, &c0_healthy), Some(0));
        // Everything over-reported → the least RELATIVE load takes the
        // excess (0.9 beats 2.5), not the least-queued.
        let all_over = [
            cap_slot(
                0,
                1_000_000,
                30,
                0.9 * 1024.0 * 1024.0,
                1.0 * 1024.0 * 1024.0,
            ),
            cap_slot(1, 100_000, 40, 5.0 * 1024.0 * 1024.0, 2.0 * 1024.0 * 1024.0),
        ];
        assert_eq!(pick1(mt_net::MergePolicy::Priority, &all_over), Some(0));
    }

    #[test]
    fn mixed_reports_probe_the_unreported_carrier() {
        // One reporter (delivering fine, score 0.5) vs one silent peer
        // being offered 64 KiB/s → probed score 2.0: the reported carrier
        // wins despite the silent one having the empty queue.
        let slots = [
            cap_slot(0, 500_000, 30, 0.5 * 1024.0 * 1024.0, 1.0 * 1024.0 * 1024.0),
            cap_slot(1, 0, 40, 64.0 * 1024.0, 0.0),
        ];
        assert_eq!(pick1(mt_net::MergePolicy::Balanced, &slots), Some(0));
    }

    /// S18 (BLEST): among EQUAL-score carriers, one whose writer queue
    /// needs > BALANCED_DRAIN_CAP_MS to drain is skipped — the frame rides
    /// the empty same-score carrier instead of waiting behind the backlog
    /// (HoL avoidance at the peer's reorder buffer).
    #[test]
    fn balanced_blest_guard_skips_slow_draining_tied_carrier() {
        // Equal relative load (both 1.0, well above the probe floor).
        // Carrier 0: 1 MiB queued on a 2 MiB/s path = 500 ms drain
        // (> cap) → BLOCKED. Carrier 1: empty queue → picked.
        let slots = [
            cap_slot(0, 1_048_576, 30, 2_048_000.0, 2_048_000.0),
            cap_slot(1, 0, 40, 2_048_000.0, 2_048_000.0),
        ];
        assert_eq!(
            pick1(mt_net::MergePolicy::Balanced, &slots),
            Some(1),
            "tied score: the empty-queue carrier must win"
        );
        // Both blocked → the score leader still takes the frame (the bond
        // must not stall; the leader is always eligible by construction).
        let both = [
            cap_slot(0, 2_097_152, 30, 2_048_000.0, 2_048_000.0),
            cap_slot(1, 1_048_576, 40, 1_024_000.0, 1_024_000.0),
        ];
        assert_eq!(
            pick1(mt_net::MergePolicy::Balanced, &both),
            Some(0),
            "both blocked → the score leader (0: 1.0 vs 1: 1.0, first tie) still picks"
        );
    }

    /// S18 (BLEST, the S14 reconciliation): a deep queue alone never
    /// disqualifies the SCORE LEADER — queue depth is not a saturation
    /// signal (the S14 lesson); only near-equal scores get the guard.
    #[test]
    fn balanced_blest_guard_never_bypasses_the_score_leader() {
        // Leader (score 0.1) has the DEEP queue (500 ms drain); the
        // follower (score 1.6) is empty. The leader keeps the frame.
        let slots = [
            cap_slot(
                0,
                1_048_576,
                30,
                0.2 * 1024.0 * 1024.0,
                2.0 * 1024.0 * 1024.0,
            ),
            cap_slot(1, 0, 40, 1.6 * 1024.0 * 1024.0, 1.0 * 1024.0 * 1024.0),
        ];
        assert_eq!(
            pick1(mt_net::MergePolicy::Balanced, &slots),
            Some(0),
            "score leader with a deep queue still wins (S14 semantics)"
        );
    }

    /// S18 (ECF): with delivery reports, LowestLatency = earliest
    /// completion — RTT plus queue-drain time — so a low-RTT carrier with
    /// a deep backlog correctly loses to an empty slower one.
    #[test]
    fn lowest_latency_ecf_prefers_earliest_completion() {
        // Carrier 0: 20 ms RTT but 1 MiB queued on 2 MiB/s = 500 ms drain
        // → completion ≈ 520 ms. Carrier 1: 60 ms RTT, empty → 60 ms.
        let slots = [
            cap_slot(0, 1_048_576, 20, 2_048_000.0, 2_048_000.0),
            cap_slot(1, 0, 60, 2_048_000.0, 2_048_000.0),
        ];
        assert_eq!(
            pick1(mt_net::MergePolicy::LowestLatency, &slots),
            Some(1),
            "empty 60 ms path beats backed-up 20 ms path (520 ms completion)"
        );
        // Same shape with shallow queues → raw RTT decides (the classic
        // behavior): 20 ms beats 60 ms.
        let shallow = [
            cap_slot(0, 10_000, 20, 2_048_000.0, 2_048_000.0),
            cap_slot(1, 0, 60, 2_048_000.0, 2_048_000.0),
        ];
        assert_eq!(pick1(mt_net::MergePolicy::LowestLatency, &shallow), Some(0));
        // Mixed reports (one silent): the ECF arm needs rates; the
        // sampled-RTT arm handles unknowns (existing behavior).
        let mixed = [cap_slot(0, 0, 25, 1_000_000.0, 1_000_000.0), slot(1, 0, 90)];
        assert_eq!(pick1(mt_net::MergePolicy::LowestLatency, &mixed), Some(0));
    }

    /// S18: the ECF completion estimate itself (RTT + queue/rate).
    #[test]
    fn ecf_completion_is_rtt_plus_drain_time() {
        let s = cap_slot(0, 300_000, 25, 1_200_000.0, 1_200_000.0);
        // 300000/1200000 s = 250 ms; + 25 ms RTT = 275 ms.
        assert!((ecf_completion_ms(&s) - 275.0).abs() < 1e-6);
        // Unreported rate → the probe floor drains the queue: 32 KiB/s.
        let silent = cap_slot(1, 32_768, 10, 0.0, 0.0);
        assert!((ecf_completion_ms(&silent) - 1010.0).abs() < 1e-6);
    }

    /// S26 (R2): a carrier death landing BETWEEN the usable-set snapshot
    /// and the carrier handoff used to surface as `None` from
    /// `pick_carrier` while OTHER carriers were healthy — the "no live
    /// bond carrier" runner flake (the mid-stream death test's second-half
    /// write failing with the surviving carrier never picked). The
    /// re-picking pick makes `None` reachable ONLY when a fresh snapshot
    /// has no usable carrier: flip one carrier's alive flag from a live
    /// thread while another stays usable, and pick continuously —
    /// `None` is a bug, deterministically.
    #[test]
    fn pick_carrier_never_returns_none_while_a_usable_carrier_exists() {
        let ep = Endpoint::server(7);
        {
            let mut cs = ep.carriers.write().expect("carrier lock");
            for i in 0..2 {
                let (tx, _rx) = mpsc::channel(4);
                let c = Carrier::new(u64::try_from(i).unwrap_or(0) + 1, i, format!("c{i}"), tx);
                c.verified.store(true, Ordering::Relaxed);
                cs.push(c);
            }
        }
        let flipper = ep.carrier_of(0).expect("carrier 0");
        let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let stop_flag = Arc::clone(&stop);
        let churn_target = Arc::clone(&flipper);
        let churn = std::thread::spawn(move || {
            while !stop_flag.load(Ordering::Relaxed) {
                // Death-storm the first carrier's alive flag — exactly the
                // atomic flips a concurrent carrier_died performs.
                let now = !churn_target.alive.load(Ordering::Relaxed);
                churn_target.alive.store(now, Ordering::Relaxed);
            }
        });
        for (picks, _) in (0..100_000).enumerate() {
            assert!(
                ep.pick_carrier().is_some(),
                "pick_carrier returned None while carrier 1 stayed usable \
                 (pick {picks} — the torn-pick flake)"
            );
        }
        stop.store(true, Ordering::Relaxed);
        churn.join().expect("flipper thread");
        // Sanity: with the churned carrier parked dead, picks keep flowing.
        flipper.alive.store(false, Ordering::Relaxed);
        assert!(ep.pick_carrier().is_some_and(|(i, c)| i == 1 && c.usable()));
        // And a genuinely empty usable set is an honest None.
        flipper.alive.store(false, Ordering::Relaxed);
        if let Some(c1) = ep.carrier_of(1) {
            c1.alive.store(false, Ordering::Relaxed);
        }
        assert!(ep.pick_carrier().is_none(), "all dead must be None");
    }
}

// ---------------------------------------------------------------------------
// S26 stale-writer accounting
// ---------------------------------------------------------------------------

#[cfg(test)]
mod inbound_publish_tests {
    use super::*;
    use tokio::net::{TcpListener, TcpStream};
    use tokio::time::timeout;

    const BOND: u32 = 17;
    const SESSION: u32 = 3;
    const DEADLINE: Duration = Duration::from_secs(5);

    async fn setup() -> (Arc<Endpoint>, Arc<Session>, TcpStream) {
        let ep = Endpoint::server(BOND);
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let stream = TcpStream::connect(listener.local_addr().unwrap())
            .await
            .unwrap();
        let (mut peer, _) = listener.accept().await.unwrap();
        ep.attach_carrier(Box::new(stream), "inbound-test".into(), None)
            .await
            .unwrap();
        assert_eq!(read(&mut peer).await.kind, Kind::Hello);
        let session = ep.create_remote_session(SESSION);
        (ep, session, peer)
    }

    async fn read(peer: &mut TcpStream) -> Frame {
        timeout(DEADLINE, frame::read_frame(peer))
            .await
            .expect("wire response timed out")
            .unwrap()
    }

    async fn write(peer: &mut TcpStream, frame: Frame) {
        peer.write_all(&frame.encode_to_vec()).await.unwrap();
    }

    async fn open(peer: &mut TcpStream) {
        let target = mt_net::TargetAddr {
            host: mt_net::Host::Ip(std::net::Ipv4Addr::LOCALHOST.into()),
            port: 80,
        };
        let payload = frame::encode_target(&target);
        write(peer, Frame::session(Kind::Open, BOND, SESSION, 0, payload)).await;
    }

    async fn data(peer: &mut TcpStream, seq: u64, bytes: &[u8]) {
        let frame = Frame::session(Kind::Data, BOND, SESSION, seq, bytes.to_vec());
        write(peer, frame).await;
    }

    async fn open_and_flush_ack(peer: &mut TcpStream) {
        open(peer).await;
        write(peer, Frame::control(Kind::Ping, BOND, 100, vec![])).await;
        assert_eq!(
            read(peer).await,
            Frame::session(Kind::Ack, BOND, SESSION, 0, vec![])
        );
        assert_eq!(
            read(peer).await,
            Frame::control(Kind::Pong, BOND, 100, vec![])
        );
    }

    async fn expect_error(ep: &Endpoint, peer: &mut TcpStream, first_failed: u64) {
        // Inspect every response through a heartbeat *after* CLOSE. This
        // also catches a bad ACK released by the coalescer's ping flush.
        let mut saw_close = false;
        timeout(DEADLINE, async {
            loop {
                let response = frame::read_frame(&mut *peer).await.unwrap();
                match response.kind {
                    Kind::Ack => {
                        assert_eq!((response.bond_id, response.session), (BOND, SESSION));
                        assert!(
                            response.seq < first_failed,
                            "ACK covered failed delivery: {response:?}"
                        );
                    }
                    Kind::Close => {
                        assert!(!saw_close, "duplicate CLOSE");
                        assert_eq!((response.bond_id, response.session), (BOND, SESSION));
                        assert_eq!(response.payload, vec![CloseReason::Error as u8]);
                        saw_close = true;
                        write(peer, Frame::control(Kind::Ping, BOND, 101, vec![])).await;
                    }
                    Kind::Pong => {
                        assert!(saw_close);
                        assert_eq!(response, Frame::control(Kind::Pong, BOND, 101, vec![]));
                        break;
                    }
                    _ => panic!("unexpected frame: {response:?}"),
                }
            }
        })
        .await
        .expect("peer did not receive CLOSE(Error) and the subsequent PONG");
        timeout(DEADLINE, async {
            while ep.session_of(SESSION).is_some() {
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("terminal session not reaped");
    }

    #[tokio::test]
    async fn failed_open_closes_with_error_without_ack() {
        let (ep, session, mut peer) = setup().await;
        drop(ep.take_inbound(SESSION).unwrap());
        open(&mut peer).await;
        expect_error(&ep, &mut peer, 0).await;
        assert_eq!(lock(&session.reorder).expected(), 1);
        assert!(session.closed());
        assert!(!session.opened_delivered.load(Ordering::Relaxed));
        assert_eq!(session.backlog.load(Ordering::Relaxed), 0);
        assert_eq!(lock(&session.ack_coalesce).pending, None);
    }

    #[tokio::test]
    async fn failed_data_is_neither_charged_nor_acknowledged() {
        let (ep, session, mut peer) = setup().await;
        open_and_flush_ack(&mut peer).await;
        let (_, mut rx) = ep.take_inbound(SESSION).unwrap();
        assert!(matches!(rx.try_recv(), Ok(Inbound::Opened(_))));
        drop(rx);
        data(&mut peer, 1, b"not published").await;
        expect_error(&ep, &mut peer, 1).await;
        assert_eq!(lock(&session.reorder).expected(), 2);
        assert!(session.closed());
        assert_eq!(session.backlog.load(Ordering::Relaxed), 0);
        assert!(lock(&session.ack_coalesce)
            .pending
            .into_iter()
            .all(|seq| seq < 1));
    }

    #[tokio::test]
    async fn partial_batch_charges_only_the_successful_prefix() {
        let (ep, session, mut peer) = setup().await;
        open_and_flush_ack(&mut peer).await;
        session
            .close_rx_after_next_data
            .store(true, Ordering::Relaxed);
        // Single carrier FIFO: seqs 2 and 3 wait for 1. The hook closes
        // the actual receiver just after 1 is sent, before 2 in that batch.
        data(&mut peer, 2, b"failed").await;
        data(&mut peer, 3, b"suffix").await;
        data(&mut peer, 1, b"prefix").await;
        expect_error(&ep, &mut peer, 2).await;
        assert_eq!(lock(&session.reorder).expected(), 4);
        assert!(session.closed());
        assert!(lock(&session.ack_coalesce)
            .pending
            .into_iter()
            .all(|seq| seq < 2));
        let mut rx = lock(&session.inbound_rx).take().unwrap();
        assert!(matches!(rx.try_recv(), Ok(Inbound::Opened(_))));
        let Ok(Inbound::Data(prefix)) = rx.try_recv() else {
            panic!("missing successful prefix");
        };
        assert_eq!(prefix.as_slice(), b"prefix");
        assert_eq!(session.backlog.load(Ordering::Relaxed), prefix.len());
        session.account_read(prefix.len());
        assert_eq!(session.backlog.load(Ordering::Relaxed), 0);
        assert!(matches!(
            rx.try_recv(),
            Err(mpsc::error::TryRecvError::Disconnected)
        ));
    }
}

#[cfg(test)]
mod writer_accounting_tests {
    use super::*;

    /// A writer task's post-batch accounting used `carrier_of(idx)` — a
    /// SLOT lookup — after each completed write. A batch that completes
    /// after the slot was replaced (carrier death → respawn → attach all
    /// fit inside one slow socket write) subtracted the OLD queue's bytes
    /// from the REPLACEMENT's zeroed counter (unsigned underflow of the
    /// scheduler's backlog input) and credited the old bytes to the new
    /// carrier's `bytes_up`.
    ///
    /// Deterministic sequence — no timing sleeps as synchronization: the
    /// old writer's batch is queued and only then the slot is replaced
    /// (the production race with the interleaving compressed), then the
    /// old writer finishes and must account to ITS OWN carrier object.
    /// The completion sync point is the old carrier's own counter
    /// draining to zero; the deadline-bounded poll keeps a regression
    /// loud instead of hung.
    #[tokio::test]
    async fn stale_writer_accounts_to_its_own_carrier_not_the_replacement() {
        let ep = Endpoint::server(7);

        // A real loopback socket pair for the OLD writer: its writes must
        // succeed so the batch flows through the full accounting path.
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let old_client = tokio::net::TcpStream::connect(addr).await.unwrap();
        let _old_peer = listener.accept().await.unwrap().0;
        let old_stream: ProxyStream = Box::new(old_client);
        let (_old_r, old_w) = tokio::io::split(old_stream);

        // Carrier 1 occupies slot 0; its writer task is spawned exactly
        // as attach_carrier spawns it.
        let (tx1, rx1) = mpsc::channel::<Vec<u8>>(WRITER_QUEUE);
        let old_carrier = Carrier::new(1, 0, "old".into(), tx1.clone());
        ep.carriers
            .write()
            .expect("carrier lock")
            .push(Arc::clone(&old_carrier));
        tokio::spawn(Arc::clone(&ep).writer_task(0, 1, Arc::clone(&old_carrier), old_w, rx1));

        // The replacement occupies the same slot BEFORE the old writer
        // finishes its batch — exactly the respawn-replaces-slot race.
        let (tx2, rx2) = mpsc::channel::<Vec<u8>>(WRITER_QUEUE);
        let new_carrier = Carrier::new(2, 0, "new".into(), tx2.clone());
        ep.carriers.write().expect("carrier lock")[0] = Arc::clone(&new_carrier);
        assert!(ep.carrier_of(0).is_some_and(|c| c.generation == 2));

        // Queue a batch on the OLD carrier (send_bytes's accounting: the
        // bytes sit in the old writer's channel) and hand it over.
        let payload = vec![0xA5u8; 4096];
        old_carrier
            .queued
            .fetch_add(payload.len() as u64, Ordering::Relaxed);
        tx1.send(payload.clone()).await.expect("old writer alive");

        // Sync on the OLD carrier's own counter draining: the corrected
        // accounting lands here; against the buggy code the fetch_sub
        // hit the replacement and this deadline fires.
        let deadline = Instant::now() + Duration::from_secs(5);
        while old_carrier.queued.load(Ordering::Relaxed) != 0 {
            assert!(
                Instant::now() < deadline,
                "the stale writer never accounted to its own carrier — \
                 its batch was charged to the replacement"
            );
            tokio::time::sleep(Duration::from_millis(10)).await;
        }

        // The replacement's counters were never touched: no underflow of
        // `queued`, no stolen `bytes_up`.
        assert_eq!(
            new_carrier.queued.load(Ordering::Relaxed),
            0,
            "the stale writer corrupted the replacement's backlog counter"
        );
        assert_eq!(
            new_carrier.bytes_up.load(Ordering::Relaxed),
            0,
            "the stale writer credited its bytes to the replacement"
        );
        // Normal accounting for the old writer: its own delivery stats.
        assert_eq!(
            old_carrier.bytes_up.load(Ordering::Relaxed),
            payload.len() as u64,
            "the old writer must still credit its own carrier"
        );

        // And the replacement's own writer still accounts normally.
        let new_client = tokio::net::TcpStream::connect(addr).await.unwrap();
        let _new_peer = listener.accept().await.unwrap().0;
        let new_stream: ProxyStream = Box::new(new_client);
        let (_new_r, new_w) = tokio::io::split(new_stream);
        tokio::spawn(Arc::clone(&ep).writer_task(0, 2, Arc::clone(&new_carrier), new_w, rx2));
        let payload2 = vec![0x5Au8; 2048];
        new_carrier
            .queued
            .fetch_add(payload2.len() as u64, Ordering::Relaxed);
        tx2.send(payload2).await.expect("new writer alive");
        let deadline = Instant::now() + Duration::from_secs(5);
        while new_carrier.queued.load(Ordering::Relaxed) != 0 {
            assert!(
                Instant::now() < deadline,
                "the replacement writer's own accounting never ran"
            );
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert_eq!(
            new_carrier.bytes_up.load(Ordering::Relaxed),
            2048,
            "the replacement writer must credit its own carrier"
        );
    }
}

// ---------------------------------------------------------------------------
// S26 follow-up: close-flush ACK liveness (D.6) + parked-frame cap (D.7)
// ---------------------------------------------------------------------------

#[cfg(test)]
mod close_flush_tests {
    use super::*;

    /// D.6 regression: the tail ACK of a closing session must stay
    /// reachable. The old `close_session` removed the session from the
    /// session map BEFORE spawning the flush, and the ACK handler routes
    /// through that map — the delayed tail ACK of a healthy close was
    /// dropped, the flush waited on an impossible drain, and the CLOSE
    /// went out only after the WHOLE 30 s grace burned (measured: every
    /// small-tail `write → shutdown → read_to_end` integration test took
    /// ~30 s on both platforms; the residual CI outer-deadline failures
    /// were that burn plus runner load).
    ///
    /// Deterministic probe: one real TCP carrier, one tracked tail frame
    /// (unacked), a close with notify_peer, and the tail ACK written by
    /// the peer AFTER the close began. The CLOSE must arrive on the
    /// carrier within the 5 s window — against the pre-fix removal the
    /// ACK is dropped and the CLOSE only exists at t+30 s, so this
    /// deadline is loud.
    #[tokio::test]
    async fn delayed_ack_after_close_still_drains_and_closes() {
        use tokio::io::AsyncWriteExt as _;

        let ep = Endpoint::server(7);

        // A real loopback socket pair as the carrier: the endpoint's
        // writer flushes frames to `peer`, and the peer's injected ACK is
        // processed by the endpoint's reader task (the production path).
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let carrier_conn = tokio::net::TcpStream::connect(addr).await.unwrap();
        let mut peer = listener.accept().await.unwrap().0;
        let carrier_stream: ProxyStream = Box::new(carrier_conn);
        ep.attach_carrier(carrier_stream, "peer-0".into(), None)
            .await
            .expect("carrier attached");

        // A remote session with one unacked tail frame (server→client).
        // The frame must be ADMITTED (send_data), not just tracked: the
        // sealed boundary is what the flush waits on, so without an
        // admitted seq this test would pass before the ACK is even sent
        // and would no longer pin the D.6 late-ACK property.
        let s = ep.create_remote_session(7);
        ep.send_data(&s, b"tail").await.expect("tail send");
        assert_eq!(s.confirmed_through(), 0, "the tail is unconfirmed");

        // Close toward the peer: the flush window starts with seq 0
        // unacked and the session still ACK-reachable.
        ep.close_session(&s, CloseReason::Eof, true).await;
        assert!(s.closed(), "close_session marks the session closed");
        assert_eq!(
            ep.session_count(),
            1,
            "still in the map while flushing (D.6)"
        );

        // The tail ACK arrives AFTER the close began — the coalescer's
        // heartbeat flush is exactly this shape in production (≤1 s late).
        tokio::time::sleep(Duration::from_millis(100)).await;
        let ack = Frame::session(Kind::Ack, 7, 7, 0, Vec::new()).encode_to_vec();
        peer.write_all(&ack).await.unwrap();

        // The CLOSE must ride the carrier promptly. Frames arrive in
        // write order (HELLO, the tail DATA, then CLOSE) — CLOSE never
        // overtakes DATA, so seeing DATA before CLOSE also pins the
        // ordering invariant on the record.
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        let mut saw_data = false;
        let mut saw_close = false;
        while !saw_close {
            assert!(
                std::time::Instant::now() < deadline,
                "the CLOSE never arrived — the delayed tail ACK was dropped \
                 for the closing session and the flush burned the grace (D.6)"
            );
            let read = tokio::time::timeout(
                Duration::from_millis(250),
                crate::frame::read_frame(&mut peer),
            )
            .await;
            match read {
                Ok(Ok(f)) => match f.kind {
                    Kind::Data => {
                        assert_eq!(f.seq, 0, "the tail DATA precedes the CLOSE");
                        saw_data = true;
                    }
                    Kind::Close => saw_close = true,
                    _ => {} // HELLO / PING / PONG traffic
                },
                Ok(Err(_)) | Err(_) => {
                    // EOF would be a defect (the carrier is alive); a
                    // per-read timeout just loops the deadline poll.
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
            }
        }
        assert!(saw_data, "the CLOSE must never overtake the unacked DATA");

        // The flush window ended → the session was reaped (D.6): nothing
        // can look it up anymore, so the map is clean.
        let reap_deadline = std::time::Instant::now() + Duration::from_secs(2);
        while ep.session_count() != 0 {
            assert!(
                std::time::Instant::now() < reap_deadline,
                "the closing session was never reaped after its flush"
            );
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    /// D.7 regression: parking bypasses the bounded writer-channel
    /// backpressure, so an app that keeps writing into a total blackout
    /// used to buffer without bound. The parked-frame cap fails the
    /// session with a defined Error instead — never a silent discard (the
    /// write surfaces the error; the session is closed for both sides).
    #[tokio::test]
    async fn parked_frame_cap_fails_the_session_instead_of_growing_unbounded() {
        let ep = Endpoint::server(9);
        // No carrier attached at all: every pick is None, every frame parks.
        let s = ep.create_remote_session(1);
        let mut last = Ok(());
        for seq in 0..=(PARKED_FRAME_CAP as u64) {
            last = ep
                .send_tracked_slice(&s, Kind::Data, seq, &[0xA5u8; 1024])
                .await;
            if last.is_err() {
                break;
            }
        }
        let err = last.expect_err("the parked-frame cap must trip");
        assert!(
            err.to_string().contains("parked-frame cap exceeded"),
            "a defined cap failure was expected, got: {err}"
        );
        assert!(s.closed(), "the capped session is failed, not parked");
        assert_eq!(
            lock(&s.unacked).len(),
            PARKED_FRAME_CAP,
            "the parked backlog stays bounded at exactly the cap"
        );
        assert!(
            lock(&s.unacked)
                .values()
                .all(|(c, _, _)| *c == PARKED_CARRIER),
            "the bounded backlog is parked (replayable once a carrier returns)"
        );
    }

    /// Attach a real loopback carrier, consume its HELLO, and hand back
    /// the peer end. Keeps every byte on the production writer/reader
    /// path; no frames are injected into the endpoint by hand.
    async fn attach_loopback(ep: &Arc<Endpoint>, name: &str) -> tokio::net::TcpStream {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let conn = tokio::net::TcpStream::connect(listener.local_addr().unwrap())
            .await
            .unwrap();
        let (mut peer, _) = listener.accept().await.unwrap();
        ep.attach_carrier(Box::new(conn), name.into(), None)
            .await
            .unwrap();
        let hello =
            tokio::time::timeout(Duration::from_secs(5), crate::frame::read_frame(&mut peer))
                .await
                .expect("carrier HELLO timed out")
                .unwrap();
        assert_eq!(hello.kind, Kind::Hello);
        peer
    }

    /// E58 regression (the first Execution 57 blocker): a concurrent
    /// replay pass removes the last outstanding frame from the replay map
    /// for the duration of its retransmission. The flush used to read that
    /// transient map emptiness as "everything delivered" and authorize a
    /// clean `CLOSE(Eof)` although the peer had never confirmed the tail.
    ///
    /// Deterministic schedule: one real tail frame is stranded by a
    /// carrier death, the production `replay_stranded` pass (test task)
    /// takes it out and is paused by the test-only gate, THEN the close
    /// starts. The flush must keep waiting (no CLOSE) until a real
    /// cumulative ACK confirms the tail; only then may `CLOSE(Eof)` go
    /// out. No sleep or yield is used as the correctness signal - the
    /// bounded wait is only the negative observation gate.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn close_does_not_treat_a_replay_owned_tail_as_delivered() {
        use tokio::io::AsyncWriteExt as _;

        const BOND: u32 = 21;
        const SESSION: u32 = 5;
        let ep = Endpoint::server(BOND);
        let mut data_peer = attach_loopback(&ep, "data").await;

        let s = ep.create_remote_session(SESSION);
        ep.send_data(&s, b"tail")
            .await
            .expect("admit and send the tail");

        // The tail's DATA reaches the data carrier (production writer).
        // Only carrier 0 exists at this point, so the tail cannot be
        // owned by any other carrier regardless of scheduler choice.
        let tail = tokio::time::timeout(
            Duration::from_secs(5),
            crate::frame::read_frame(&mut data_peer),
        )
        .await
        .expect("tail DATA never reached the wire")
        .unwrap();
        assert_eq!((tail.kind, tail.seq), (Kind::Data, 0));

        // Second live carrier: it must carry the eventual CLOSE while the
        // first carrier (which owns the tail frame) is dead.
        let mut close_peer = attach_loopback(&ep, "close").await;

        // Strand the tail: the carrier that owns it dies, so the replay
        // map is the only place its obligation survives.
        ep.carrier_of(0)
            .expect("data carrier")
            .alive
            .store(false, Ordering::Relaxed);

        // Pause the FIRST replay pass after it removed the frame.
        let (removed_tx, removed_rx) = tokio::sync::oneshot::channel();
        let (resume_tx, resume_rx) = tokio::sync::oneshot::channel();
        *ep.replay_gate.lock().expect("gate lock") = Some(ReplayGate {
            removed: removed_tx,
            resume: resume_rx,
        });
        let replay = tokio::spawn({
            let ep = Arc::clone(&ep);
            let s = Arc::clone(&s);
            async move { ep.replay_stranded(&s).await }
        });
        assert_eq!(
            tokio::time::timeout(Duration::from_secs(5), removed_rx)
                .await
                .expect("replay never took the stranded tail")
                .unwrap(),
            0,
            "the stranded tail is the frame under test"
        );

        // Close now. The map is empty at this instant, but seq 0 was
        // ADMITTED and is NOT confirmed - a clean close is forbidden.
        ep.close_session(&s, CloseReason::Eof, true).await;
        assert!(s.closed());

        // Negative observation (bounded gate): no CLOSE may be delivered
        // while the only outstanding frame is unconfirmed.
        match tokio::time::timeout(
            Duration::from_millis(250),
            crate::frame::read_frame(&mut close_peer),
        )
        .await
        {
            Err(_) => {}
            Ok(Ok(frame)) => {
                panic!("clean CLOSE was authorised for an unconfirmed replay-owned tail: {frame:?}")
            }
            Ok(Err(e)) => panic!("close carrier failed: {e}"),
        }

        // Confirm the tail with a real cumulative ACK from the peer.
        let ack = Frame::session(Kind::Ack, BOND, SESSION, 0, Vec::new()).encode_to_vec();
        close_peer.write_all(&ack).await.unwrap();
        let ack_deadline = std::time::Instant::now() + Duration::from_secs(5);
        while s.confirmed_through() < 1 {
            assert!(
                std::time::Instant::now() < ack_deadline,
                "the endpoint never processed the tail ACK"
            );
            tokio::task::yield_now().await;
        }

        // Release the paused replay pass: it must NOT resurrect the
        // confirmed frame, and the flush must now complete cleanly.
        resume_tx.send(()).unwrap();
        replay.await.unwrap();

        let close = tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                let frame = crate::frame::read_frame(&mut close_peer).await.unwrap();
                if frame.kind == Kind::Close {
                    break frame;
                }
            }
        })
        .await
        .expect("confirmed close never delivered a CLOSE");
        assert_eq!(close.seq, 0);
        assert_eq!(
            close.payload,
            vec![CloseReason::Eof as u8],
            "a confirmed tail must still end in a clean EOF"
        );
        let reap_deadline = std::time::Instant::now() + Duration::from_secs(5);
        while ep.session_of(SESSION).is_some() {
            assert!(
                std::time::Instant::now() < reap_deadline,
                "the confirmed session instance was never reaped"
            );
            tokio::task::yield_now().await;
        }
        assert_eq!(s.outstanding_frames(), 0);
    }

    /// E58 regression (the second Execution 57 blocker): grace expiry with
    /// an unconfirmed final boundary used to send `CLOSE(Eof)` - a clean
    /// end-of-stream for a truncated transfer. The terminal reason must be
    /// `Error`, and the correct session instance must be reaped.
    ///
    /// The paused clock advances the production 30 s grace virtually, so
    /// the REAL constant is exercised (no test-only deadline override).
    #[tokio::test(start_paused = true)]
    async fn grace_expiry_with_unconfirmed_data_closes_with_error() {
        const BOND: u32 = 31;
        const SESSION: u32 = 8;
        let ep = Endpoint::server(BOND);
        let mut peer = attach_loopback(&ep, "peer").await;

        let s = ep.create_remote_session(SESSION);
        ep.send_data(&s, b"never-acked")
            .await
            .expect("admit and send the tail");
        assert_eq!(s.confirmed_through(), 0, "nothing is confirmed yet");

        ep.close_session(&s, CloseReason::Eof, true).await;
        assert!(s.closed());

        // Virtual budget larger than the 30 s grace; the paused clock
        // advances the flush window itself.
        let close = tokio::time::timeout(Duration::from_secs(120), async {
            loop {
                let frame = crate::frame::read_frame(&mut peer).await.unwrap();
                if frame.kind == Kind::Close {
                    break frame;
                }
            }
        })
        .await
        .expect("the grace window never produced a CLOSE");
        assert_eq!(
            close.payload,
            vec![CloseReason::Error as u8],
            "expiry with unconfirmed DATA must be a terminal Error, not a clean Eof"
        );

        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while ep.session_of(SESSION).is_some() {
            assert!(
                std::time::Instant::now() < deadline,
                "the expired session instance was never reaped"
            );
            tokio::task::yield_now().await;
        }
    }

    /// E58 (independent-review finding 1): on a HALF-close whose transfer
    /// expires unconfirmed, the peer treats CLOSE(Error) as a full close
    /// and reaps SILENTLY - it sends nothing back. If the local side only
    /// changed the peer-visible reason, the application's read side would
    /// wait forever for an EOF that can never arrive. The truncated
    /// half-close must therefore deliver a terminal local Error event and
    /// reap this instance, without waiting for the peer.
    ///
    /// No carrier is attached: the frame parks in the replay map, the
    /// production grace window expires under the paused clock, and the
    /// terminal event is observed on the session's real inbound channel
    /// (the exact channel `BondStream` reads).
    #[tokio::test(start_paused = true)]
    async fn half_close_expiry_terminates_the_local_read_side() {
        let ep = Endpoint::server(51);
        let (s, mut rx) = ep.open_local_session().expect("local session");
        ep.send_data(&s, b"never-acked")
            .await
            .expect("admit and park the tail");
        ep.half_close_session(&s);
        assert!(
            s.write_closed.load(Ordering::Relaxed),
            "half-close marks the write side"
        );

        // Virtual budget well beyond the 30 s grace; the paused clock
        // advances the real window.
        let msg = tokio::time::timeout(Duration::from_secs(180), rx.recv())
            .await
            .expect("the truncated half-close never terminated the read side")
            .expect("the session channel closed without a terminal event");
        match msg {
            Inbound::Eof(reason) => assert_eq!(
                reason,
                CloseReason::Error,
                "a truncated half-close must surface a terminal Error, not a clean Eof"
            ),
            other => panic!("unexpected terminal message: {other:?}"),
        }
        assert!(s.closed(), "the local instance must be terminated");

        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while ep.session_of(s.id).is_some() {
            assert!(
                std::time::Instant::now() < deadline,
                "the expired half-close instance was never reaped"
            );
            tokio::task::yield_now().await;
        }
    }

    /// E60 review F2: acceptance through a reserved slot must charge the
    /// carrier's `queued` (backpressure) and `assigned` (rate EWMA)
    /// counters exactly like `send_bytes`, or the writer task's per-batch
    /// decrement wraps `queued` and Balanced/Priority scheduling corrupts.
    #[tokio::test]
    async fn slot_acceptance_charges_the_carrier_it_queues_on() {
        use std::task::{Context, Poll, Waker};

        let ep = Endpoint::server(71);
        let (tx, _rx) = mpsc::channel::<Vec<u8>>(4);
        let carrier = Carrier::new(1, 0, "slot".into(), tx);
        carrier.verified.store(true, Ordering::Relaxed);
        ep.carriers
            .write()
            .expect("carrier lock")
            .push(Arc::clone(&carrier));

        let (s, _inbox) = ep.open_local_session().unwrap();
        let waker = Waker::noop();
        let mut cx = Context::from_waker(waker);
        let mut pending = None;
        assert!(matches!(
            ep.poll_accept_frame(&s, &mut pending, &mut cx, b"hello"),
            Poll::Ready(Ok(()))
        ));
        let queued = carrier.queued.load(Ordering::Relaxed);
        let assigned = carrier.assigned.load(Ordering::Relaxed);
        // E68 R6a: assert the EXACT framed length (header + payload), not
        // mere positivity - a wrong-length charge would corrupt Balanced/
        // Priority scheduling and wrap on the writer decrement.
        let expected = Frame::session(Kind::Data, 71, s.id, 0, b"hello".to_vec())
            .encode_to_vec()
            .len() as u64;
        assert_eq!(
            queued, expected,
            "queued must equal the exact framed length"
        );
        assert_eq!(
            assigned, expected,
            "assigned must equal the exact framed length"
        );
        assert_eq!(s.outstanding_frames(), 1, "accepted frame not tracked");
    }

    /// E60 review F4: a write pending on a carrier whose queue then closes
    /// (writer gone) must recover in a later poll - reserve errors, the
    /// death-retry re-picks/parks, and the CURRENT buffer is accepted into
    /// the parked backlog exactly once. While pending, nothing is admitted.
    #[tokio::test]
    async fn pending_reservation_recovers_when_its_carrier_channel_closes() {
        use std::task::{Context, Poll, Waker};

        let ep = Endpoint::server(72);
        let (tx, rx) = mpsc::channel::<Vec<u8>>(1);
        let carrier = Carrier::new(1, 0, "dying".into(), tx);
        carrier.verified.store(true, Ordering::Relaxed);
        ep.carriers
            .write()
            .expect("carrier lock")
            .push(Arc::clone(&carrier));
        carrier.tx.try_send(vec![0u8; 8]).unwrap(); // fill the 1-slot queue

        let (s, _inbox) = ep.open_local_session().unwrap();
        let waker = Waker::noop();
        let mut cx = Context::from_waker(waker);
        let mut pending = None;
        assert!(matches!(
            ep.poll_accept_frame(&s, &mut pending, &mut cx, b"survivor"),
            Poll::Pending
        ));
        assert_eq!(
            s.outstanding_frames(),
            0,
            "a pending reservation must not admit anything"
        );

        drop(rx); // writer side gone: reserve_owned errors on the next poll
        assert!(matches!(
            ep.poll_accept_frame(&s, &mut pending, &mut cx, b"survivor"),
            Poll::Ready(Ok(()))
        ));
        assert_eq!(
            s.outstanding_frames(),
            1,
            "the current buffer must be accepted exactly once (parked)"
        );
    }

    /// E68 R6b: a reservation pending on carrier A must not accept stale
    /// data when A's slot is REPLACED by carrier B while the reservation
    /// waits. After A's channel closes, the accepting poll re-picks B,
    /// charges B (never the replaced A), and admits exactly the current
    /// buffer once - no sequence is consumed while pending.
    #[tokio::test]
    async fn pending_reservation_recovers_by_repiking_a_replaced_carrier() {
        use std::task::{Context, Poll, Waker};

        let ep = Endpoint::server(73);
        let (tx_a, rx_a) = mpsc::channel::<Vec<u8>>(1);
        let carrier_a = Carrier::new(1, 0, "old".into(), tx_a);
        carrier_a.verified.store(true, Ordering::Relaxed);
        ep.carriers
            .write()
            .expect("carrier lock")
            .push(Arc::clone(&carrier_a));
        carrier_a.tx.try_send(vec![0u8; 8]).unwrap(); // A's queue full

        let (s, _inbox) = ep.open_local_session().unwrap();
        let waker = Waker::noop();
        let mut cx = Context::from_waker(waker);
        let mut pending = None;
        assert!(matches!(
            ep.poll_accept_frame(&s, &mut pending, &mut cx, b"replacement"),
            Poll::Pending
        ));
        assert_eq!(s.outstanding_frames(), 0, "pending must not admit");

        // Replace slot 0 with carrier B (new generation, empty queue),
        // then kill A's channel so the pending reservation errors.
        let (tx_b, _rx_b) = mpsc::channel::<Vec<u8>>(4);
        let carrier_b = Carrier::new(2, 0, "new".into(), tx_b);
        carrier_b.verified.store(true, Ordering::Relaxed);
        ep.carriers.write().expect("carrier lock")[0] = Arc::clone(&carrier_b);
        drop(rx_a);

        assert!(matches!(
            ep.poll_accept_frame(&s, &mut pending, &mut cx, b"replacement"),
            Poll::Ready(Ok(()))
        ));
        assert_eq!(s.outstanding_frames(), 1, "accepted exactly once, on B");
        let expected = Frame::session(Kind::Data, 73, s.id, 0, b"replacement".to_vec())
            .encode_to_vec()
            .len() as u64;
        assert_eq!(
            carrier_b.queued.load(Ordering::Relaxed),
            expected,
            "charge must land on the replacement carrier"
        );
        assert_eq!(
            carrier_a.queued.load(Ordering::Relaxed),
            0,
            "replaced carrier must not be charged"
        );
        assert_eq!(carrier_a.assigned.load(Ordering::Relaxed), 0);
        let tagged = lock(&s.unacked)
            .get(&0)
            .map(|(idx, gen, _)| (*idx, *gen))
            .expect("tracked");
        assert_eq!(tagged, (0, 2), "frame must be tagged to generation 2 (B)");
    }

    /// E68 R2 characterization: total carrier blackout during the close
    /// flush, restored BEFORE grace expiry. The tail must replay onto the
    /// restored carrier and the close must still end clean (CLOSE(Eof))
    /// only after the cumulative ACK - never a clean EOF for unconfirmed
    /// data, and no duplicate/gap in what the peer receives.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn blackout_then_restore_delivers_tail_and_clean_close() {
        use tokio::io::AsyncWriteExt as _;

        const BOND: u32 = 74;
        const SESSION: u32 = 9;
        let ep = Endpoint::server(BOND);
        let mut peer_a = attach_loopback(&ep, "a").await;

        let s = ep.create_remote_session(SESSION);
        ep.send_data(&s, b"tail")
            .await
            .expect("admit and send the tail");
        let first = tokio::time::timeout(
            Duration::from_secs(5),
            crate::frame::read_frame(&mut peer_a),
        )
        .await
        .expect("tail DATA never reached carrier A")
        .unwrap();
        assert_eq!((first.kind, first.seq), (Kind::Data, 0));

        // Total blackout: the only carrier dies; the tail strands. (No
        // sweeper runs in unit tests, so flip the production alive flag
        // directly - the same strand method as the E58 replay test.)
        ep.carrier_of(0)
            .expect("carrier A")
            .alive
            .store(false, Ordering::Relaxed);
        drop(peer_a);
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while !ep.all_carriers_dead() {
            assert!(
                std::time::Instant::now() < deadline,
                "carrier A death was never observed"
            );
            tokio::time::sleep(Duration::from_millis(10)).await;
        }

        // Close begins during the blackout: flush parks the tail and waits.
        ep.close_session(&s, CloseReason::Eof, true).await;
        assert!(s.closed());
        assert_eq!(
            s.confirmed_through(),
            0,
            "nothing confirmed during blackout"
        );

        // Restore a carrier well inside the grace window.
        let mut peer_b = attach_loopback(&ep, "b").await;
        let replayed = tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                let f = crate::frame::read_frame(&mut peer_b).await.unwrap();
                if f.kind == Kind::Data {
                    break f;
                }
            }
        })
        .await
        .expect("stranded tail never replayed onto the restored carrier");
        assert_eq!(
            (replayed.seq, replayed.payload.as_slice()),
            (0, b"tail".as_slice())
        );

        // Peer confirms cumulatively; only now may a clean CLOSE follow.
        let ack = Frame::session(Kind::Ack, BOND, SESSION, 0, Vec::new()).encode_to_vec();
        peer_b.write_all(&ack).await.unwrap();
        let close = tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                let f = crate::frame::read_frame(&mut peer_b).await.unwrap();
                if f.kind == Kind::Close {
                    break f;
                }
            }
        })
        .await
        .expect("confirmed restore never delivered a CLOSE");
        assert_eq!(
            close.payload,
            vec![CloseReason::Eof as u8],
            "restored+confirmed tail must end in a clean EOF"
        );
        let reap_deadline = std::time::Instant::now() + Duration::from_secs(5);
        while ep.session_of(SESSION).is_some() {
            assert!(
                std::time::Instant::now() < reap_deadline,
                "restored session instance was never reaped"
            );
            tokio::task::yield_now().await;
        }
    }
}
