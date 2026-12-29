//! Managed engine child process ([`ManagedEngine`]) + `mt_net::Outbound`.
//!
//! CONTRACT (harness/CONTRACTS-S6.md "Expert E"):
//! - `ManagedEngine::new(spec, locator: Arc<dyn EngineLocator>, state_dir,
//!   log_dir)` — lazily spawns on first connect; free loopback port via
//!   bind(127.0.0.1:0)-then-drop (retry once with a fresh port if the
//!   child fails to bind); config `state_dir/<stem>.json` 0600
//!   (embeds the UUID); child `xray run -c <path>` with piped
//!   stdout/stderr appended to private `log_dir/<stem>.log` when available;
//!   kill-on-drop; unexpected-exit detection → respawn with
//!   backoff 1s→2s→…→30s, budget 5, then the outbound errors (fail-open
//!   at the data plane is mt-net's job, not ours).
//! - `#[async_trait] impl Outbound` — connects through the engine's
//!   private loopback SOCKS via `mt_net::Socks5Outbound`; `probe` = full
//!   socks CONNECT through the engine (real tunnel RTT).
//! - `with_command(test_hook)` — alternate binary+args for tests.
//!
//! IMPLEMENTATION NOTES (S6-E decisions, "pick one and document it"):
//! - CHILD MODEL: `std::process::Child` (NOT `tokio::process`) in a
//!   poison-tolerant `std::sync::Mutex` slot — the exact `core_proc`
//!   discipline. Kill-on-drop is then a plain sync `Drop` (no runtime
//!   needed), and the proven waiter/pump thread design carries over. The
//!   async layer only resolves binaries (locator), waits for ports,
//!   sleeps the backoff and speaks SOCKS5 (via mt-net).
//! - WAITER ARCHITECTURE (ported from `core_proc`): a per-cycle waiter
//!   thread polls `try_wait()` every 100 ms (lock held only per poll),
//!   reaps the child, clears the slot on death, and logs unexpected
//!   exits. Every waiter carries its cycle's generation token and exits
//!   when a newer cycle owns the slot, so respawns never leave stale
//!   watchers. Connect paths never trust the 100 ms poll: they ask
//!   `try_wait()` directly (the `core_proc::child_alive` discipline — a
//!   success must be attributable to OUR child). Any exit we did not
//!   cause (including a clean exit 0) is "unexpected".
//! - PORT-PICK RETRY: a free port is grabbed with bind(127.0.0.1:0)-then-
//!   drop. The TOCTOU race (something else binds it first) shows up as
//!   "port never comes up / child exits first" during the port wait; the
//!   whole spawn (fresh port, fresh config write, fresh header) is then
//!   retried ONCE per spawn cycle. Both tries are ONE respawn attempt;
//!   only after the second try fails does the attempt count against the
//!   respawn budget.
//! - RESPAWN POLICY: on demand, inside `ensure_alive` (first connect
//!   after an unexpected exit). A background respawner was considered and
//!   rejected — two spawn paths means spawn races; the contract ties
//!   respawn to "(connect failure + dead child)". Cold start (never
//!   spawned) gets no delay on attempt 1; respawn attempt n waits
//!   `backoff_base * 2^(n-1)` capped at `backoff_cap` (defaults 1 s → 2 s
//!   → 4 s → 8 s → 16 s, cap 30 s, budget 5). Budget exhaustion marks the
//!   standalone engine DEGRADED until rebuilt. A supervised link may start
//!   another episode after a `backoff_cap` cooldown so an otherwise healthy
//!   session need not be rebuilt. Concurrent connects serialize on a spawn
//!   mutex and re-check liveness after it, so a respawn episode is shared,
//!   never doubled.
//! - LOG FORWARDING: ONE append-mode file handle per spawn cycle is
//!   shared by the header writer and both pump threads (per-write mutex
//!   exclusivity — `core_proc` S2-REV-C P2-4). Raw output stays in the
//!   private rotating log. A failed write drops that chunk; detection
//!   continues. The header carries local instance, generation and port, never the
//!   config path or its contents (contract test asserts absence).
//! - LOG ROTATION (E69): the shared handle is a size-rotating writer
//!   ([`EnginePolicy::log_max_bytes`] / [`EnginePolicy::log_retained`],
//!   defaults 10 MiB / 3 backups). Rotation happens BEFORE a write that
//!   would cross the threshold; only `<stem>.log[.n]` names are touched
//!   and symlinks are never followed (see `RotatingLog`).
//! - KILL-ON-DROP: the owner takes, terminates and reaps its child before
//!   returning. The same slot arbitrates waiter, cancellation and probe
//!   cleanup. Only the caller taking the child records its terminal event.
//! - TUNNEL-LEVEL FAILURES: if the SOCKS5 handshake fails while the child
//!   is ALIVE, the error propagates untouched (mt-net failover decides);
//!   exactly one transparent respawn+retry happens only when the child is
//!   dead.
//! - S24 (issues #4/#5) STALE-BIND SELF-HEAL + HONEST PROBES: the engine's
//!   SOCKS probe requires PAYLOAD bytes through the tunnel (Xray's inbound
//!   replies success before the outbound dial completes, so a handshake-
//!   only probe reports a fully dead engine as healthy); the outbound
//!   `bind: ... not valid` (WSAEADDRNOTAVAIL) signature in the child's
//!   output trips a bind-broken flag, and the next `ensure_alive` forces a
//!   respawn that re-resolves the pinned address through the optional
//!   [`SendThroughSource`] — every spawn regenerates the config from the
//!   CURRENT effective bind, so a tether re-address heals within a few
//!   probe intervals instead of blackholing the link for hours.
//! - FILENAMES: the tag is sanitized (`[A-Za-z0-9._-]`, else `-`) before
//!   it enters `<stem>.json` / `<stem>.log` (see [`engine_file_stem`]).
//! - `with_command`/`with_policy` are builder methods that must be used
//!   before the first connect (they mutate through `Arc::get_mut` and
//!   silently no-op once the engine is shared with its threads).

use std::io::Write as _;
use std::net::{Ipv4Addr, SocketAddr};
#[cfg(unix)]
use std::os::unix::fs::OpenOptionsExt as _;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, Weak};
use std::thread::ThreadId;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use mt_net::{Outbound, ProxyStream, Socks5Outbound, TargetAddr};
use tokio::net::TcpStream;
use tokio::time::sleep;

use crate::{generate_config, EngineLocator, EngineSpec, SendThroughSource};

/// Waiter poll interval (reap latency bound; `core_proc` discipline).
const WAITER_POLL_MS: u64 = 100;
/// Port-up probe step for the spawn wait loop.
const PORT_STEP_MS: u64 = 100;
/// S24 (issue #4): the Xray/Golang error text for a dial from a source
/// address that is no longer assigned to any interface (Windows
/// WSAEADDRNOTAVAIL). A stale `sendThrough` pin produces a stream of
/// exactly this signature while the engine child stays alive.
const BIND_FAIL_SIGNATURE: &str = "bind: The requested address is not valid";
/// S24/E90: distinct signature failures within [`BIND_FAIL_WINDOW_SECS`] that
/// trip the bind-broken flag. E90 replaced the pre-fix consecutive-line
/// heuristic (reset by ANY nonmatching line) with this time-windowed
/// accumulation: in the Dec 19 2026 Ethernet-4 incident, 307 bind errors
/// arrived with a median of 13 ordinary Xray lines interleaved between
/// them, so the longest consecutive streak was 2 and the old detector
/// never tripped. Ordinary output (incl. local SOCKS `accepted` lines,
/// which prove nothing about outbound health) must not erase evidence;
/// failures instead expire out of the window.
const BIND_FAIL_THRESHOLD: u32 = 3;
/// S24/E90: sliding window for bind-failure accumulation (seconds).
const BIND_FAIL_WINDOW_SECS: u64 = 30;
/// S24/E90: hard cap on retained failure records (bounded memory).
const BIND_FAIL_MAX_RETAINED: usize = 64;
const NO_ADDRESS: &str = "Selected adapter unavailable; waiting for a usable IPv4 address";
const ADDRESS_CHANGED: &str = "Local address changed; verifying replacement link";

fn usable_bind(source: &dyn SendThroughSource, allow_loopback: bool) -> Option<String> {
    let ip = source.current_bind()?.parse::<Ipv4Addr>().ok()?;
    (!ip.is_link_local()
        && !ip.is_unspecified()
        && !ip.is_multicast()
        && !ip.is_broadcast()
        && (allow_loopback || !ip.is_loopback()))
    .then(|| ip.to_string())
}
/// Windows: CREATE_NO_WINDOW — the core runs headless, no console flash
/// (`core_proc` discipline).
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// E69: default per-engine log rotation threshold (10 MiB). A policy
/// value of 0 selects this default.
pub const DEFAULT_LOG_MAX_BYTES: u64 = 10 * 1024 * 1024;
/// E69: default number of rotated backup logs retained per engine
/// (`<stem>.log.1` … `<stem>.log.<n>`), in addition to the active log.
pub const DEFAULT_LOG_RETAINED: usize = 3;
/// E69: hard upper bound on retained rotated backups (clamp).
pub const MAX_LOG_RETAINED: usize = 16;

/// Normalize a policy rotation config: `0` bytes = default threshold,
/// retained clamped to [`MAX_LOG_RETAINED`].
fn normalize_log_rotation(max_bytes: u64, retained: usize) -> (u64, usize) {
    let max_bytes = if max_bytes == 0 {
        DEFAULT_LOG_MAX_BYTES
    } else {
        max_bytes
    };
    (max_bytes, retained.min(MAX_LOG_RETAINED))
}

/// E69: size-rotating append writer for one engine log.
///
/// Rotation is checked BEFORE each write: if the active file already
/// holds bytes and this chunk would push it past `max_bytes`, the file
/// is rotated first (`<stem>.log` → `<stem>.log.1`, older backups shift
/// up, the oldest beyond `retained` is deleted) and a fresh active file
/// is opened. A single chunk larger than `max_bytes` written to an
/// empty file is written whole (the one documented overshoot case —
/// pump chunks are ≤4 KiB in practice, so this cannot occur from the
/// pumps; it only guards pathological direct writes). Only the derived
/// `<path>`, `<path>.1` … names are ever touched — unrelated files in
/// the log directory are never read, moved, or deleted. Symlinks are
/// never followed: a symlinked active path is unlinked and replaced
/// with a regular file, and symlinked backup destinations are unlinked
/// before a rename lands on them.
struct RotatingLog {
    path: PathBuf,
    file: std::fs::File,
    written: u64,
    max_bytes: u64,
    retained: usize,
}

impl RotatingLog {
    fn backup_path(&self, index: usize) -> PathBuf {
        let mut s = self.path.clone().into_os_string();
        s.push(format!(".{index}"));
        PathBuf::from(s)
    }

    /// Unlink `p` if it is a symlink (never follow it).
    fn unlink_symlink(p: &Path) {
        if let Ok(md) = std::fs::symlink_metadata(p) {
            if md.file_type().is_symlink() {
                let _ = std::fs::remove_file(p);
            }
        }
    }

    fn rotate(&mut self) -> std::io::Result<()> {
        let _ = self.file.flush();
        // Swap in a second append-mode handle (opens the same file, no
        // truncation), then drop the first. std handles on Windows are
        // opened with delete sharing, so the renames below succeed with
        // the spare handle still open (the rotation tests exercise this
        // on Windows); the spare is replaced by the fresh-active handle
        // at the end, and by the truncate-in-place handle for
        // retained == 0.
        let spare = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.path)?;
        let old = std::mem::replace(&mut self.file, spare);
        drop(old);
        self.written = 0;
        if self.retained == 0 {
            // No backups retained: truncating the active file is the
            // whole rotation. Pre-existing backups are left alone.
            // NOTE: `File::create` (CREATE_ALWAYS) is required here —
            // `set_len(0)` on an append-only handle fails on Windows
            // (the handle has append-data access only). The installed
            // handle is a sequential write handle at offset 0; pump
            // writes are sequential, so no append semantics are lost.
            self.file = std::fs::File::create(&self.path)?;
            return Ok(());
        }
        // Shift backups up, oldest first: .<retained-1> → .<retained>,
        // …, .1 → .2. The previous .<retained> is removed so at most
        // `retained` backups exist after the shift.
        for i in (1..self.retained).rev() {
            let src = self.backup_path(i);
            let dst = self.backup_path(i + 1);
            if src.exists() {
                Self::unlink_symlink(&dst);
                let _ = std::fs::remove_file(&dst);
                let _ = std::fs::rename(&src, &dst);
            }
        }
        // E69 review P2-2: if the user LOWERED `retained`, stale higher
        // backups from the old setting would otherwise linger forever.
        // Remove everything above the current cap (bounded by
        // MAX_LOG_RETAINED, so this is at most 16 unlinks).
        for i in (self.retained + 1)..=MAX_LOG_RETAINED {
            let stale = self.backup_path(i);
            Self::unlink_symlink(&stale);
            let _ = std::fs::remove_file(&stale);
        }
        // Active → .1, then reopen a fresh active file. If the reopen
        // fails, move .1 back to the active path so the backup just
        // created is never stranded/truncated by the caller's fallback.
        let first = self.backup_path(1);
        Self::unlink_symlink(&first);
        let _ = std::fs::remove_file(&first);
        std::fs::rename(&self.path, &first)?;
        match std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.path)
        {
            Ok(fresh) => {
                self.file = fresh;
                Ok(())
            }
            Err(e) => {
                let _ = std::fs::remove_file(&self.path);
                let _ = std::fs::rename(&first, &self.path);
                Err(e)
            }
        }
    }
}

impl std::io::Write for RotatingLog {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        if self.written > 0 && self.written.saturating_add(buf.len() as u64) > self.max_bytes {
            // Rotation failure must never lose the chunk silently into a
            // broken handle: fall back to truncating the active file.
            if self.rotate().is_err() {
                // Truncate by recreating the file: `set_len(0)` does
                // not work through a Windows append-only handle, and a
                // recreated handle also resets any mid-file cursor.
                if let Ok(fresh) = std::fs::File::create(&self.path) {
                    self.file = fresh;
                } else {
                    let _ = self.file.set_len(0);
                }
                self.written = 0;
            }
        }
        let n = self.file.write(buf)?;
        self.written = self.written.saturating_add(n as u64);
        Ok(n)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.file.flush()
    }
}

/// One rotating log handle shared by the header and both output pumps
/// (single-handle discipline: one pump's write is never torn by a
/// concurrent write from the other).
type SharedLog = Arc<Mutex<RotatingLog>>;

/// Poison-tolerant lock (repo discipline).
fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Alternate binary+args for the child (test hook / `with_command`).
/// The engine appends the config path as the FINAL argument; the default
/// production command is `xray run -c <path>`. A fake engine therefore
/// reads its SOCKS port from the same config file a real Xray would get.
#[derive(Debug, Clone)]
pub struct EngineCommand {
    /// Program to exec.
    pub program: PathBuf,
    /// Arguments placed before the appended config path.
    pub args: Vec<String>,
}

/// Tunables for the spawn/respawn machinery. Defaults implement the
/// contract: budget 5 respawns, backoff 1 s doubling to a 30 s cap,
/// 10 s port-up wait.
#[derive(Debug, Clone, Copy)]
pub struct EnginePolicy {
    /// Respawn attempts per recovery episode before degrading.
    pub max_respawns: u32,
    /// Delay before the first respawn attempt; doubles per attempt.
    pub backoff_base: Duration,
    /// Upper bound on a respawn delay.
    pub backoff_cap: Duration,
    /// Budget for one port-up wait (per spawn try).
    pub port_wait: Duration,
    /// E69: engine-log rotation threshold in bytes. `0` selects
    /// [`DEFAULT_LOG_MAX_BYTES`] (10 MiB).
    pub log_max_bytes: u64,
    /// E69: number of rotated backup logs retained per engine, in
    /// addition to the active log. Clamped to [`MAX_LOG_RETAINED`].
    pub log_retained: usize,
    /// E104 test-only seam: permit loopback IPv4 as a `sendThrough` bind
    /// source. Production defaults to `false`, so the production guard
    /// (`usable_bind` rejects loopback sources) is unchanged. The isolated
    /// Xray loopback topology (127.0.0.2/.3) sets this to `true` to exercise
    /// per-adapter bonding deterministically without physical adapters.
    pub allow_loopback_bind: bool,
}

impl Default for EnginePolicy {
    fn default() -> Self {
        Self {
            max_respawns: 5,
            backoff_base: Duration::from_secs(1),
            backoff_cap: Duration::from_secs(30),
            port_wait: Duration::from_secs(10),
            log_max_bytes: DEFAULT_LOG_MAX_BYTES,
            log_retained: DEFAULT_LOG_RETAINED,
            allow_loopback_bind: false,
        }
    }
}

impl EnginePolicy {
    /// Delay before respawn `attempt` (1-based): `base * 2^(attempt-1)`,
    /// capped. Pure and unit-tested.
    fn delay_before_attempt(&self, attempt: u32) -> Duration {
        let exp = attempt.saturating_sub(1).min(30);
        self.backoff_base
            .saturating_mul(2u32.saturating_pow(exp))
            .min(self.backoff_cap)
    }
}

/// Library error surface (`thiserror`; D10: never echoes credentials).
#[derive(Debug, thiserror::Error)]
pub enum EngineError {
    /// Respawn budget exhausted; the engine refuses further connects.
    #[error(
        "engine `{tag}` degraded after {attempts} failed respawn attempts (drop and rebuild to recover)"
    )]
    Degraded { tag: String, attempts: u32 },
    /// No binary resolvable and no command override set.
    #[error("engine `{tag}`: no engine binary resolved and no command override set")]
    NoBinary { tag: String },
}

/// Correlates events without exposing profile names, adapter IDs or addresses.
/// IDs are process-local. A generation is reserved before each startup.
#[derive(Clone, Debug)]
pub struct EngineObservation {
    pub instance: u64,
    pub generation: u64,
    pub event: EngineEvent,
}

static NEXT_INSTANCE: AtomicU64 = AtomicU64::new(1);

#[derive(Default)]
struct Outbox {
    events: std::collections::VecDeque<EngineObservation>,
    dispatching: bool,
    /// E96 (Phase G): thread currently draining the outbox. Lets a handler's
    /// own re-entrant `dispatch()` return while making concurrent callers
    /// wait until delivery completes, so a `Dispatch` guard's drop never
    /// returns with its episode's events still queued in another thread.
    dispatcher: Option<ThreadId>,
}

/// One observed lifecycle transition of a managed engine.
#[derive(Debug, Clone)]
pub enum EngineEvent {
    /// `ensure_alive` began a spawn/respawn attempt.
    StartRequested {
        tag: String,
        attempt: u32,
        cold: bool,
    },
    /// E90: OS process creation succeeded (`Command::spawn` returned).
    ProcessCreated { tag: String, pid: u32 },
    /// E90 (Windows): child assigned to the kill-on-close job object.
    JobAssigned { tag: String },
    /// A spawn attempt finished without a live child.
    StartFailed {
        tag: String,
        attempt: u32,
        reason: StartFailReason,
    },
    /// Child spawned, port came up, child verified alive.
    Started { tag: String, port: u16 },
    /// The child process exited.
    Stopped { tag: String, manual: bool },
    /// Respawn budget exhausted; the engine is DEGRADED.
    Degraded { tag: String, attempts: u32 },
    /// S24 stale-bind flag tripped; a forced respawn will re-resolve.
    BindBroken { tag: String },
}

/// Why a spawn attempt failed to produce a live engine.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StartFailReason {
    /// `Command::spawn` could not start the binary.
    SpawnSyscall,
    /// The SOCKS port never came up within the budget.
    PortNotUp,
    /// The child exited before the port came up.
    ChildDiedBeforePort,
    /// The child exited right after the port came up.
    ChildDiedAfterPort,
    /// No engine binary resolvable and no command override.
    NoBinary,
    /// Provisioning the binary failed before a process existed.
    Provisioning,
    /// The OS could not contain the new process.
    JobSetup,
    /// The requested output pipes were not available.
    OutputPipe,
    /// Port allocation, configuration, or local log setup failed.
    LocalSetup,
    /// The caller dropped a pending startup (including timeout).
    Cancelled,
}

impl std::fmt::Display for StartFailReason {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{self:?}")
    }
}

/// Classify by the operation that failed, never by text supplied by an OS,
/// external binary, profile name or download service.
fn classify_start_error(e: &anyhow::Error) -> StartFailReason {
    if matches!(
        e.downcast_ref::<EngineError>(),
        Some(EngineError::NoBinary { .. })
    ) {
        StartFailReason::NoBinary
    } else {
        e.downcast_ref::<StartFailReason>()
            .copied()
            .unwrap_or(StartFailReason::LocalSetup)
    }
}

/// Live child state. Guarded by one poison-tolerant `std::sync::Mutex`
/// behind an `Arc` (waiter/pumps never keep the engine itself alive).
#[derive(Default)]
struct LiveState {
    child: Option<Child>,
    socks_addr: Option<SocketAddr>,
    /// Windows kill-on-close job owning `child` (S6-REV-C P1-2): the ONLY
    /// handle lives here, so if this process dies for ANY reason (including
    /// TerminateProcess / Ctrl+C / power loss, where Drop never runs) the
    /// kernel closes the handle and kills the engine. Replaced together
    /// with `child` on every respawn (dropping the old one is safe — the
    /// old child is already dead in the respawn path, and `retire`
    /// has already killed it in the abandon path).
    #[cfg(windows)]
    job: Option<JobObjectHandle>,
    /// Cycle token: waiters exit when a newer cycle owns the slot.
    generation: u64,
    /// Only the payload probe for this generation can admit a supervised link.
    verified: bool,
    hint: Option<&'static str>,
    /// Set when the respawn budget is exhausted.
    degraded_at: Option<tokio::time::Instant>,
    /// Session probe deadlines must not reset a failed episode's budget.
    attempts: u32,
    retry_after: Option<tokio::time::Instant>,
    /// True once any spawn attempt has been made (cold-start detection).
    spawned_once: bool,
    /// S24/E90 (issue #4): recent outbound bind-failure observations
    /// (WSAEADDRNOTAVAIL class) as `(instant, connection id)` pairs.
    /// Distinct connection ids within [`BIND_FAIL_WINDOW_SECS`] feed the
    /// detector; the same logical connection repeating the signature
    /// counts once. Cleared at every spawn; entries expire by time, NOT
    /// by interleaved ordinary output.
    bind_failures: std::collections::VecDeque<(Instant, String)>,
    /// S24/E90: set when the windowed detector tripped — the pinned source
    /// address is stale (or the local routing is broken); the next
    /// `ensure_alive` forces a respawn so the bind source re-resolves.
    /// Cleared at every spawn.
    bind_broken: bool,
}

impl LiveState {
    fn begin_generation(&mut self) -> u64 {
        debug_assert!(self.child.is_none());
        self.generation = self.generation.wrapping_add(1);
        self.bind_failures.clear();
        self.bind_broken = false;
        self.verified = false;
        self.spawned_once = true;
        self.generation
    }
}

struct EngineInner {
    instance: u64,
    spec: EngineSpec,
    locator: Option<Arc<dyn EngineLocator>>,
    command: Option<EngineCommand>,
    policy: EnginePolicy,
    state_dir: PathBuf,
    log_dir: PathBuf,
    /// S24 (issue #4): optional live source for the pinned bind address;
    /// consulted at every spawn cycle. `None` (tests, unbound engines) →
    /// the spec's serialized `send_through` stays authoritative.
    bind_source: Option<Arc<dyn SendThroughSource>>,
    /// S24: the EFFECTIVE `send_through` used for config generation and
    /// the config/log file stem. Initialized from `spec.send_through`;
    /// refreshed from `bind_source` at every spawn cycle. Poison-tolerant
    /// std Mutex (repo rule: no async lock held across sync pumps).
    bind: Mutex<Option<String>>,
    /// Serializes respawn episodes (tokio Mutex: sleeps happen inside).
    spawn_lock: tokio::sync::Mutex<()>,
    state: Arc<Mutex<LiveState>>,
    /// Optional lifecycle event sink (Execution 89 Phase C). Production
    /// wires this to tracing/logs; tests capture it deterministically.
    on_event: Option<Arc<dyn Fn(EngineObservation) + Send + Sync>>,
    outbox: Mutex<Outbox>,
    /// Signalled when the active dispatcher finishes draining the outbox.
    dispatch_done: Condvar,
    reprobe: tokio::sync::Notify,
    supervised: bool,
    #[cfg(all(test, windows))]
    reject_job: bool,
}

/// Declared before the episode guard so cancellation also delivers events
/// only after releasing the async mutex.
struct Dispatch<'a>(&'a EngineInner);

impl Drop for Dispatch<'_> {
    fn drop(&mut self) {
        self.0.dispatch();
    }
}

/// E97: releases the outbox dispatcher slot on scope exit, including unwind,
/// so a panicking lifecycle handler cannot deadlock later dispatches.
struct DispatchReset<'a>(&'a EngineInner);

impl Drop for DispatchReset<'_> {
    fn drop(&mut self) {
        let mut out = lock(&self.0.outbox);
        out.dispatching = false;
        out.dispatcher = None;
        self.0.dispatch_done.notify_all();
    }
}

struct PendingStart<'a> {
    owner: &'a EngineInner,
    generation: u64,
    attempt: u32,
    completed: bool,
}

impl Drop for PendingStart<'_> {
    fn drop(&mut self) {
        if !self.completed {
            // E95 (Phase C) + E96 (Phase G): append the child's manual
            // `Stopped` and the terminal `StartFailed` together (Stopped
            // first, canonical order) so a shutdown/finish can never observe
            // the child's stop without its paired terminal event.
            self.owner.retire_failed_start(
                self.generation,
                self.attempt,
                StartFailReason::Cancelled,
                self.owner.tag().to_owned(),
            );
        }
    }
}

/// A supervised Xray child bound to one link. Kill-on-drop; self-heals
/// with backoff; connects through its private loopback SOCKS port.
pub struct ManagedEngine {
    inner: Arc<EngineInner>,
}

impl ManagedEngine {
    /// Production constructor: resolves the binary through `locator`.
    pub fn new(
        spec: EngineSpec,
        locator: std::sync::Arc<dyn EngineLocator>,
        state_dir: PathBuf,
        log_dir: PathBuf,
    ) -> Self {
        Self {
            inner: Arc::new(EngineInner {
                instance: NEXT_INSTANCE.fetch_add(1, Ordering::Relaxed),
                bind: Mutex::new(spec.send_through.clone()),
                spec,
                locator: Some(locator),
                command: None,
                policy: EnginePolicy::default(),
                state_dir,
                log_dir,
                bind_source: None,
                spawn_lock: tokio::sync::Mutex::new(()),
                state: Arc::new(Mutex::new(LiveState::default())),
                on_event: None,
                outbox: Mutex::default(),
                dispatch_done: Condvar::new(),
                reprobe: tokio::sync::Notify::new(),
                supervised: false,
                #[cfg(all(test, windows))]
                reject_job: false,
            }),
        }
    }

    /// Builder: attach a live source for the pinned bind address (S24,
    /// issue #4). The engine re-resolves the source at EVERY
    /// spawn/respawn and rewrites the config when the adapter's address
    /// moved. Must be called before the first connect (same `Arc::get_mut`
    /// discipline as the other builders).
    pub fn with_bind_source(mut self, source: Arc<dyn SendThroughSource>) -> Self {
        if let Some(inner) = Arc::get_mut(&mut self.inner) {
            inner.bind_source = Some(source);
        }
        self
    }

    /// Builder: run `command` instead of the locator-resolved Xray (test
    /// hook). The config path is appended as the final argument. Must be
    /// called before the first connect.
    pub fn with_command(mut self, command: EngineCommand) -> Self {
        if let Some(inner) = Arc::get_mut(&mut self.inner) {
            inner.command = Some(command);
        }
        self
    }

    /// Builder: override the respawn/port-wait policy (tests shrink the
    /// backoff to keep the suite fast). Must be called before the first
    /// connect.
    pub fn with_policy(mut self, policy: EnginePolicy) -> Self {
        if let Some(inner) = Arc::get_mut(&mut self.inner) {
            inner.policy = policy;
        }
        self
    }

    /// E69: builder: set the engine-log rotation caps (`0` bytes =
    /// default 10 MiB; retained clamped to [`MAX_LOG_RETAINED`]).
    /// Must be called before the first connect.
    pub fn with_log_rotation(mut self, max_bytes: u64, retained: usize) -> Self {
        if let Some(inner) = Arc::get_mut(&mut self.inner) {
            inner.policy.log_max_bytes = max_bytes;
            inner.policy.log_retained = retained;
        }
        self
    }

    /// Execution 89 Phase C: attach a lifecycle event sink. Must be called
    /// before the first connect (same `Arc::get_mut` discipline as the
    /// other builders).
    pub fn with_event_handler(self, handler: Arc<dyn Fn(EngineEvent) + Send + Sync>) -> Self {
        self.with_lifecycle_handler(Arc::new(move |observation| handler(observation.event)))
    }

    /// Like `with_event_handler`, including instance and generation identity.
    pub fn with_lifecycle_handler(
        mut self,
        handler: Arc<dyn Fn(EngineObservation) + Send + Sync>,
    ) -> Self {
        if let Some(inner) = Arc::get_mut(&mut self.inner) {
            inner.on_event = Some(handler);
        }
        self
    }

    /// Session-managed engines admit new dials only after a payload probe.
    /// Standalone callers without a running prober retain lazy startup.
    pub fn with_supervised_probes(mut self) -> Self {
        if let Some(inner) = Arc::get_mut(&mut self.inner) {
            inner.supervised = true;
        }
        self
    }

    /// The link tag (stable `Outbound` name).
    pub fn tag(&self) -> &str {
        &self.inner.spec.tag
    }

    /// Make sure a child is up and return its private loopback SOCKS
    /// address. This is the respawn-episode driver (see module docs).
    pub async fn ensure_alive(&self) -> anyhow::Result<SocketAddr> {
        Ok(self.ensure_slot().await?.0)
    }

    async fn ensure_slot(&self) -> anyhow::Result<(SocketAddr, u64)> {
        let _dispatch = Dispatch(&self.inner);
        let _episode = self.inner.spawn_lock.lock().await;
        // Polling is independent of child verbosity. A quiet child may never
        // log an invalid-bind line after the selected adapter changes address.
        let current = self.inner.source_status();
        let (generation, broken) = self.inner.inspect_slot(current);
        if broken || current.is_some() {
            self.inner.retire(generation);
        } else if let Some(addr) = self.inner.child_addr_if_alive(generation) {
            return Ok((addr, generation));
        }
        anyhow::ensure!(current != Some(NO_ADDRESS), "{NO_ADDRESS}");
        let tag = self.inner.spec.tag.clone();
        let policy = self.inner.policy;
        let mut attempt = {
            let mut st = lock(&self.inner.state);
            if let Some(at) = st.degraded_at {
                // A session link gets another bounded episode after cooldown.
                // Standalone engines retain their sticky degradation contract.
                if self.inner.supervised && at.elapsed() >= policy.backoff_cap {
                    st.attempts = 0;
                    st.degraded_at = None;
                } else {
                    return Err(EngineError::Degraded {
                        tag,
                        attempts: self.inner.policy.max_respawns,
                    }
                    .into());
                }
            }
            st.attempts
        };
        let cold = !lock(&self.inner.state).spawned_once;
        loop {
            if attempt >= policy.max_respawns {
                lock(&self.inner.state).degraded_at = Some(tokio::time::Instant::now());
                let generation = lock(&self.inner.state).generation;
                self.inner.record(
                    generation,
                    EngineEvent::Degraded {
                        tag: tag.clone(),
                        attempts: attempt,
                    },
                );
                tracing::warn!(
                    instance = self.inner.instance,
                    "respawn budget exhausted; engine degraded"
                );
                return Err(EngineError::Degraded {
                    tag,
                    attempts: attempt,
                }
                .into());
            }
            attempt += 1;
            // Cold start: attempt 1 is immediate. Respawns: 1s→2s→4s→…→cap.
            // `cold` is true only for the very first spawn ever; once
            // `spawned_once` is set, later attempts in this same episode
            // are not cold (attempt 2+ of a failing cold start included).
            let is_cold = cold && attempt == 1;
            if !cold || attempt > 1 {
                let delay = policy.delay_before_attempt(attempt);
                let deadline = *lock(&self.inner.state)
                    .retry_after
                    .get_or_insert_with(|| tokio::time::Instant::now() + delay);
                tokio::time::sleep_until(deadline).await;
            }
            // Retry a port race once. Both tries are part of one policy
            // attempt, with distinct child generations and terminal events.
            for port_try in 0..2 {
                self.inner.refresh_bind()?;
                {
                    let mut st = lock(&self.inner.state);
                    st.retry_after = None;
                    if self.inner.supervised {
                        st.attempts = attempt;
                    }
                }
                match self
                    .inner
                    .start_one(attempt, is_cold && port_try == 0)
                    .await
                {
                    Ok(slot) => return Ok(slot),
                    Err(e) => {
                        let reason = classify_start_error(&e);
                        tracing::warn!(attempt, ?reason, "engine startup failed");
                        if !matches!(
                            reason,
                            StartFailReason::PortNotUp
                                | StartFailReason::ChildDiedBeforePort
                                | StartFailReason::ChildDiedAfterPort
                        ) {
                            break;
                        }
                    }
                }
            }
        }
    }
}

impl EngineInner {
    fn inspect_slot(&self, change: Option<&'static str>) -> (u64, bool) {
        let mut st = lock(&self.state);
        if let Some(reason) = change {
            st.hint = Some(reason);
            st.verified = false;
        }
        // The pumps can still be draining until the child is detached.
        // Only begin_generation may clear the one-shot detector latch.
        (st.generation, st.bind_broken)
    }

    fn tag(&self) -> &str {
        &self.spec.tag
    }

    fn push_event(&self, out: &mut Outbox, generation: u64, event: EngineEvent) {
        if self.on_event.is_none() {
            return;
        }
        if out.events.len() == 128 {
            out.events.pop_front();
        }
        out.events.push_back(EngineObservation {
            instance: self.instance,
            generation,
            event,
        });
    }

    fn record(&self, generation: u64, event: EngineEvent) {
        if self.on_event.is_none() {
            return;
        }
        let mut out = lock(&self.outbox);
        self.push_event(&mut out, generation, event);
    }

    /// E96 (Phase G): retire a failed/cancelled spawn and append its terminal
    /// `Stopped` (when a child exists) followed by `StartFailed` in ONE outbox
    /// critical section. Preserves the canonical `Stopped -> StartFailed`
    /// order while making an unpaired `Stopped` unobservable to a concurrent
    /// dispatcher (restores E95 Phase C pairing without reversing the order).
    fn retire_failed_start(
        &self,
        generation: u64,
        attempt: u32,
        reason: StartFailReason,
        tag: String,
    ) {
        let mut st = lock(&self.state);
        if st.generation == generation {
            if let Some(mut child) = st.child.take() {
                let _ = child.kill();
                #[cfg(windows)]
                {
                    st.job = None;
                }
                let _ = child.wait();
                st.socks_addr = None;
                st.verified = false;
                let mut out = lock(&self.outbox);
                self.push_event(
                    &mut out,
                    generation,
                    EngineEvent::Stopped {
                        tag: self.tag().to_owned(),
                        manual: true,
                    },
                );
                self.push_event(
                    &mut out,
                    generation,
                    EngineEvent::StartFailed {
                        tag,
                        attempt,
                        reason,
                    },
                );
                return;
            }
        }
        let mut out = lock(&self.outbox);
        self.push_event(
            &mut out,
            generation,
            EngineEvent::StartFailed {
                tag,
                attempt,
                reason,
            },
        );
    }

    fn dispatch(&self) {
        let Some(handler) = &self.on_event else {
            return;
        };
        let me = std::thread::current().id();
        let mut out = lock(&self.outbox);
        loop {
            if out.dispatching {
                // A handler may call dispatch() re-entrantly; that call is a
                // no-op because this thread drains the outbox in order.
                if out.dispatcher == Some(me) {
                    return;
                }
                // Another thread is delivering events. Wait for it to finish
                // draining so our events are not left queued when a
                // Dispatch guard drops (shutdown/cancellation observability).
                out = self
                    .dispatch_done
                    .wait(out)
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                continue;
            }
            out.dispatching = true;
            out.dispatcher = Some(me);
            break;
        }
        // E97: even if a handler panics, the dispatcher slot must be released
        // or every later dispatch waits on `dispatch_done` forever.
        let _reset = DispatchReset(self);
        while let Some(event) = out.events.pop_front() {
            drop(out);
            handler(event);
            out = lock(&self.outbox);
        }
        // Release the outbox guard BEFORE the reset guard re-locks it.
        drop(out);
    }
    fn source_status(&self) -> Option<&'static str> {
        let src = self.bind_source.as_ref()?;
        match usable_bind(src.as_ref(), self.policy.allow_loopback_bind) {
            None => Some(NO_ADDRESS),
            Some(ip) if lock(&self.bind).as_ref() != Some(&ip) => Some(ADDRESS_CHANGED),
            _ => None,
        }
    }

    /// S24 (issue #4): re-resolve the pinned bind address from the live
    /// source (called once per spawn cycle, BEFORE the config is written).
    /// An unavailable source is a recoverable failure, not permission
    /// to dial over a different interface.
    fn refresh_bind(&self) -> anyhow::Result<()> {
        let Some(source) = &self.bind_source else {
            return Ok(());
        };
        let current = usable_bind(source.as_ref(), self.policy.allow_loopback_bind);
        if current.is_none() {
            lock(&self.state).hint = Some(NO_ADDRESS);
            anyhow::bail!("{NO_ADDRESS}");
        }
        let mut bind = lock(&self.bind);
        if *bind != current {
            tracing::info!(instance = self.instance, "effective source bind changed");
            *bind = current;
        }
        Ok(())
    }

    /// The spec AS EFFECTIVELY CONFIGURED: the frozen endpoint identity
    /// plus the CURRENT effective `send_through` (S24). Drives the config
    /// generation AND the config/log file stem, so every spawn cycle
    /// writes a config that matches the bind it will actually dial from.
    fn effective_spec(&self) -> EngineSpec {
        let mut spec = self.spec.clone();
        spec.send_through = lock(&self.bind).clone();
        spec
    }

    fn config_path(&self) -> PathBuf {
        self.state_dir
            .join(format!("{}.json", engine_file_stem(&self.effective_spec())))
    }

    fn log_path(&self) -> PathBuf {
        self.log_dir
            .join(format!("{}.log", engine_file_stem(&self.effective_spec())))
    }

    /// Liveness question to OUR child, independent of the 100 ms waiter
    /// poll (`core_proc::child_alive` discipline): a dead child is reaped
    /// on the spot and its address cleared.
    fn child_addr_if_alive(&self, generation: u64) -> Option<SocketAddr> {
        let mut st = lock(&self.state);
        if st.generation != generation {
            return None;
        }
        let status = st.child.as_mut()?.try_wait();
        if matches!(status, Ok(None)) {
            return st.socks_addr;
        }
        self.finish_child(&mut st, false, status.is_err());
        drop(st);
        self.reprobe.notify_one();
        None
    }

    /// Only the slot owner can report the terminal event. This covers
    /// early exits, timeout, cancellation, concurrent waiters and Drop.
    fn finish_child(&self, st: &mut LiveState, manual: bool, terminate: bool) {
        let Some(mut child) = st.child.take() else {
            return;
        };
        if terminate {
            let _ = child.kill();
        }
        #[cfg(windows)]
        {
            st.job = None;
        }
        let _ = child.wait();
        st.socks_addr = None;
        st.verified = false;
        if !manual {
            st.hint = Some("Engine exited unexpectedly; reconnecting this link");
        }
        self.record(
            st.generation,
            EngineEvent::Stopped {
                tag: self.tag().to_owned(),
                manual,
            },
        );
    }

    fn retire(&self, generation: u64) {
        let mut st = lock(&self.state);
        if st.generation == generation {
            self.finish_child(&mut st, true, true);
        }
    }

    async fn start_one(
        self: &Arc<Self>,
        attempt: u32,
        cold: bool,
    ) -> anyhow::Result<(SocketAddr, u64)> {
        let generation = lock(&self.state).begin_generation();
        let tag = self.tag().to_owned();
        self.record(
            generation,
            EngineEvent::StartRequested {
                tag: tag.clone(),
                attempt,
                cold,
            },
        );
        let mut pending = PendingStart {
            owner: self,
            generation,
            attempt,
            completed: false,
        };
        let result: anyhow::Result<SocketAddr> = async {
            let command = self.resolve_command().await?;
            let addr = pick_free_port()?;
            self.spawn_once(&command, addr, generation).await?;
            // Serialize the final transition with the waiter's terminal
            // event. An exit between readiness and publication wins here.
            let st = lock(&self.state);
            if st.generation != generation || st.child.is_none() {
                return Err(anyhow::Error::msg(StartFailReason::ChildDiedAfterPort));
            }
            self.record(
                generation,
                EngineEvent::Started {
                    tag: tag.clone(),
                    port: addr.port(),
                },
            );
            Ok(addr)
        }
        .await;
        pending.completed = true;
        match result {
            Ok(addr) => Ok((addr, generation)),
            Err(error) => {
                // E96 (Phase G): stop/reap the child (if any) and append
                // `Stopped -> StartFailed` in one outbox critical section.
                let reason = classify_start_error(&error);
                self.retire_failed_start(generation, attempt, reason, tag);
                lock(&self.state).hint = Some("Engine failed to launch; check engine diagnostics");
                Err(error)
            }
        }
    }

    /// Resolve the command for this spawn cycle: explicit override wins,
    /// otherwise `locate()` (never downloads) with `ensure()` (may
    /// download) as fallback — the all-in-one app self-provisions on
    /// first connect.
    async fn resolve_command(&self) -> anyhow::Result<EngineCommand> {
        if let Some(cmd) = &self.command {
            return Ok(cmd.clone());
        }
        let tag = self.tag();
        let locator = self.locator.as_ref().ok_or_else(|| EngineError::NoBinary {
            tag: tag.to_owned(),
        })?;
        let bin = match locator.locate() {
            Some(bin) => bin,
            None => locator
                .ensure()
                .await
                .map_err(|e| e.context(StartFailReason::Provisioning))?,
        };
        Ok(EngineCommand {
            program: bin,
            args: vec!["run".into(), "-c".into()],
        })
    }

    /// One spawn try: write config 0600, open the shared log, spawn with
    /// CREATE_NO_WINDOW on Windows, pump output, publish the child, start
    /// the waiter, wait for the port, re-verify our child answered.
    async fn spawn_once(
        self: &Arc<Self>,
        command: &EngineCommand,
        addr: SocketAddr,
        generation: u64,
    ) -> anyhow::Result<()> {
        let tag = self.tag();

        // 1. Config (embeds the UUID → 0600, tmp + rename) from the
        //    EFFECTIVE spec (S24: the current bind, not the stale one).
        let spec = self.effective_spec();
        let cfg_path = self.config_path();
        write_config_0600(&cfg_path, &generate_config(&spec, addr))?;

        // 2. Log dir + shared append handle + header. The header NEVER
        //    names the config path or anything from inside it.
        let (log_max_bytes, log_retained) =
            normalize_log_rotation(self.policy.log_max_bytes, self.policy.log_retained);
        let log = std::fs::create_dir_all(&self.log_dir)
            .ok()
            .and_then(|()| open_shared_log(&self.log_path(), log_max_bytes, log_retained).ok());
        if let Some(log) = &log {
            let ts = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0);
            let mut g = lock(log);
            let _ = writeln!(
                &mut *g,
                "[ts {ts}] spawn engine instance={} generation={generation} socks_port={}",
                self.instance,
                addr.port()
            );
            let _ = g.flush();
        } else {
            tracing::warn!(
                instance = self.instance,
                "engine log unavailable; continuing supervision"
            );
        }

        // 3. Spawn.
        let mut cmd = Command::new(&command.program);
        cmd.args(&command.args)
            .arg(&cfg_path)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }
        let mut child = cmd
            .spawn()
            .map_err(|e| anyhow::Error::new(e).context(StartFailReason::SpawnSyscall))?;
        // E90: process creation succeeded — record pid before any later
        // failure point (job assignment, port wait) can abandon the spawn.
        self.record(
            generation,
            EngineEvent::ProcessCreated {
                tag: tag.to_owned(),
                pid: child.id(),
            },
        );

        // 3b. Windows: put the child in a kill-on-close job object
        //     (S6-REV-C P1-2). Assignment failures are fatal for this
        //     spawn — without the job, an abnormal death of THIS process
        //     would orphan the engine.
        #[cfg(windows)]
        let job = {
            let establish = || {
                #[cfg(test)]
                if self.reject_job {
                    anyhow::bail!("injected job assignment failure");
                }
                make_kill_on_close_job(&child)
            };
            let j = establish().map_err(|e| {
                // Never leave the child running outside a job.
                let _ = child.kill();
                let _ = child.wait();
                // The child was created then stopped: close the lifecycle
                // pair so ProcessCreated is not left dangling.
                self.record(
                    generation,
                    EngineEvent::Stopped {
                        tag: tag.to_owned(),
                        manual: true,
                    },
                );
                e.context(StartFailReason::JobSetup)
            })?;
            // E90: kill-on-close containment established.
            self.record(
                generation,
                EngineEvent::JobAssigned {
                    tag: tag.to_owned(),
                },
            );
            Some(j)
        };

        // 4. Both output pipes feed the same per-generation detector.
        let pipes = child.stdout.take().zip(child.stderr.take());
        // Publish ownership before starting either pump. The episode mutex
        // keeps the address private until the listener has passed its checks.
        {
            let mut st = lock(&self.state);
            st.socks_addr = Some(addr);
            #[cfg(windows)]
            {
                st.job = job;
            }
            st.child = Some(child);
        }
        let (stdout, stderr) =
            pipes.ok_or_else(|| anyhow::Error::msg(StartFailReason::OutputPipe))?;
        pump_to_log(stdout, log.clone(), Arc::downgrade(self), generation)?;
        pump_to_log(stderr, log, Arc::downgrade(self), generation)?;
        spawn_waiter(Arc::downgrade(self), generation);

        // 6. Wait for the port; bail early if the child dies first.
        wait_port_up(addr, self.policy.port_wait, self, generation).await?;
        // REV-C#1 lesson: prove OUR child, not a foreign listener, took
        // the port.
        if self.child_addr_if_alive(generation).is_none() {
            return Err(anyhow::Error::msg(StartFailReason::ChildDiedAfterPort));
        }
        Ok(())
    }
}

/// Grab a free loopback port: bind 127.0.0.1:0, read it, drop the
/// listener. The TOCTOU race is handled by the spawn-cycle retry.
fn pick_free_port() -> anyhow::Result<SocketAddr> {
    let s = std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
    let addr = s.local_addr()?;
    drop(s);
    Ok(addr)
}

// ---- Windows: kill-on-close job object (S6-REV-C P1-2) --------------------
// Ported from the v0.2 core_proc discipline (2026-11-17 audit REV-C#2): Drop
// alone cannot guarantee "the engine cannot outlive this process" —
// TerminateProcess, console Ctrl+C and power loss never run destructors. The
// kernel CAN: a job object with JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE kills
// every process inside it the moment the last handle closes, and our process
// death closes all our handles unconditionally.

/// Owned job HANDLE: dropping closes it → kernel kill of the job members.
#[cfg(windows)]
struct JobObjectHandle(windows_sys::Win32::Foundation::HANDLE);

// SAFETY: a job HANDLE is a reference to a kernel object with no thread
// affinity — it can be closed from any thread (access is serialized by the
// enclosing Mutex anyway). The raw-pointer type of HANDLE is an artifact of
// the windows-sys definition, not memory in need of thread-local access.
#[cfg(windows)]
unsafe impl Send for JobObjectHandle {}

#[cfg(windows)]
impl std::fmt::Debug for JobObjectHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("JobObjectHandle").finish_non_exhaustive()
    }
}

#[cfg(windows)]
impl Drop for JobObjectHandle {
    fn drop(&mut self) {
        // SAFETY: the handle was created by make_kill_on_close_job and is
        // only ever closed here.
        unsafe { windows_sys::Win32::Foundation::CloseHandle(self.0) };
    }
}

/// Create an unnamed kill-on-close job and put `child` into it. The handle
/// is NOT inheritable (NULL security attributes), so the child cannot
/// accidentally keep the job alive itself.
#[cfg(windows)]
fn make_kill_on_close_job(child: &Child) -> anyhow::Result<JobObjectHandle> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation,
        SetInformationJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
        JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    };

    // SAFETY: unnamed job object (both pointers NULL) — cannot fail on
    // arguments; only resource exhaustion can make it return NULL.
    let job = unsafe { CreateJobObjectW(std::ptr::null_mut(), std::ptr::null()) };
    if job.is_null() {
        return Err(anyhow::anyhow!(
            "CreateJobObjectW failed: {}",
            std::io::Error::last_os_error()
        ));
    }
    let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = unsafe { std::mem::zeroed() };
    info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
    // SAFETY: `job` is a valid job handle; `info` is a properly aligned
    // struct of exactly the declared information class' size.
    let ok = unsafe {
        SetInformationJobObject(
            job,
            JobObjectExtendedLimitInformation,
            &mut info as *mut _ as *const core::ffi::c_void,
            std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
        )
    };
    if ok == 0 {
        let e = std::io::Error::last_os_error();
        // SAFETY: `job` is valid and not yet handed out.
        unsafe { CloseHandle(job) };
        return Err(anyhow::anyhow!("SetInformationJobObject failed: {e}"));
    }
    // SAFETY: `job` is a valid job handle; the child raw handle is a valid
    // process handle owned by `Child` (valid for the lifetime of the call).
    if unsafe { AssignProcessToJobObject(job, child.as_raw_handle()) } == 0 {
        let e = std::io::Error::last_os_error();
        // SAFETY: as above.
        unsafe { CloseHandle(job) };
        return Err(anyhow::anyhow!("AssignProcessToJobObject failed: {e}"));
    }
    Ok(JobObjectHandle(job))
}

/// Poll `addr` until a TCP connect succeeds or `budget` elapses; bails
/// early when our child dies (bind failure → immediate fresh-port retry).
async fn wait_port_up(
    addr: SocketAddr,
    budget: Duration,
    owner: &EngineInner,
    generation: u64,
) -> anyhow::Result<()> {
    tokio::time::timeout(budget, async {
        let step = Duration::from_millis(PORT_STEP_MS);
        loop {
            if owner.child_addr_if_alive(generation).is_none() {
                return Err(anyhow::Error::msg(StartFailReason::ChildDiedBeforePort));
            }
            match tokio::time::timeout(step, TcpStream::connect(addr)).await {
                Ok(Ok(_)) => return Ok(()),
                Ok(Err(_)) => sleep(step).await,
                Err(_) => continue,
            }
        }
    })
    .await
    .map_err(|_| anyhow::Error::msg(StartFailReason::PortNotUp))?
}

/// Waiter thread body (`core_proc` discipline + generation token): reap
/// the child when it dies, clear the slot, log unexpected exits. Exits
/// when the slot is empty, the child died, or a newer cycle owns it.
fn waiter_loop(owner: Weak<EngineInner>, generation: u64) {
    while let Some(inner) = owner.upgrade() {
        if inner.child_addr_if_alive(generation).is_none() {
            inner.dispatch();
            break;
        }
        drop(inner);
        std::thread::sleep(Duration::from_millis(WAITER_POLL_MS));
    }
}

/// Detached waiter thread; failure to spawn one is degraded, not fatal
/// (liveness checks still work; only backstop reaping is lost).
fn spawn_waiter(owner: Weak<EngineInner>, generation: u64) {
    let spawned = std::thread::Builder::new()
        .name(format!("mt-engine-waiter-{generation}"))
        .spawn(move || waiter_loop(owner, generation));
    if let Err(e) = spawned {
        tracing::warn!("mt-engine: waiter thread spawn failed: {e}");
    }
}

/// S24/E90 (issue #4): inspect one complete child output line for the stale-
/// bind error signature (Windows WSAEADDRNOTAVAIL class).
///
/// E90 CORRECTION of the pre-fix heuristic: the original detector counted
/// CONSECUTIVE signature lines and reset the counter on ANY nonmatching
/// line. Historical replay of the Dec 19 2026 extended Ethernet-4 log
/// (307 bind errors, median 13 ordinary lines interleaved between them,
/// longest consecutive matching run = 2) proved the old detector could
/// never trip during a prolonged genuine bind failure — ordinary Xray
/// output, including local SOCKS `accepted` lines (which say nothing
/// about outbound health), erased the evidence.
///
/// Corrected policy: record each DISTINCT connection's signature failure
/// with its observation instant; trip `bind_broken` at
/// [`BIND_FAIL_THRESHOLD`] distinct connections within the sliding
/// [`BIND_FAIL_WINDOW_SECS`] window. Nonmatching lines never reset the
/// accumulator — failures expire by time alone. Repeated fragments from
/// the same logical connection (same bracketed numeric id in the Xray
/// line) count once. All of this is per-engine state, so one adapter's
/// failures cannot affect another engine's recovery.
#[cfg(test)]
fn note_child_line(state: &Arc<Mutex<LiveState>>, line: &str) {
    note_child_line_at(state, line, Instant::now());
}

#[cfg(test)]
fn note_child_line_at(state: &Arc<Mutex<LiveState>>, line: &str, now: Instant) {
    if let Some(id) = failure_id(line) {
        let mut st = lock(state);
        let generation = st.generation;
        record_failure(&mut st, generation, id, now);
    }
}

fn failure_id(line: &str) -> Option<String> {
    let (prefix, _) = line.split_once(BIND_FAIL_SIGNATURE)?;
    parse_conn_id(prefix)
}

/// The two pipe threads may acquire the mutex in a different order than
/// they sampled time. Retain by age across the entire bounded queue.
fn record_failure(st: &mut LiveState, generation: u64, id: String, now: Instant) -> bool {
    if st.generation != generation {
        return false;
    }
    st.bind_failures.retain(|(time, _)| {
        now.saturating_duration_since(*time) <= Duration::from_secs(BIND_FAIL_WINDOW_SECS)
    });
    if st.bind_failures.iter().any(|(_, c)| c == &id) {
        return false;
    }
    st.bind_failures.push_back((now, id));
    while st.bind_failures.len() > BIND_FAIL_MAX_RETAINED {
        let _ = st.bind_failures.pop_front();
    }
    let distinct = st.bind_failures.len() as u32;
    if distinct >= BIND_FAIL_THRESHOLD && !st.bind_broken {
        st.bind_broken = true;
        st.verified = false;
        st.hint = Some("Source bind failed; checking the selected adapter");
        return true;
    }
    false
}

/// Require a complete bracketed decimal ID in the log header. Anonymous
/// fragments cannot establish three *distinct* failures. Independently,
/// probes also compare the live source with the configured address.
fn parse_conn_id(line: &str) -> Option<String> {
    let mut header = line.split_ascii_whitespace();
    let mut first = header.next()?;
    if !first.starts_with('[') {
        // Xray: YYYY/MM/DD HH:MM:SS[.fraction] [level] [id]. Never
        // search an arbitrary message body for unrelated numeric brackets.
        let time = header.next()?;
        let numeric = |s: &str, sep: char, widths: [usize; 3]| {
            let mut parts = s.split(sep);
            widths.into_iter().all(|n| {
                parts
                    .next()
                    .is_some_and(|v| v.len() == n && v.bytes().all(|b| b.is_ascii_digit()))
            }) && parts.next().is_none()
        };
        let hms = match time.split_once('.') {
            Some((hms, fraction))
                if !fraction.is_empty() && fraction.bytes().all(|b| b.is_ascii_digit()) =>
            {
                hms
            }
            Some(_) => return None,
            None => time,
        };
        if !numeric(first, '/', [4, 2, 2]) || !numeric(hms, ':', [2, 2, 2]) {
            return None;
        }
        first = header.next()?;
    }
    let token = match first {
        "[Info]" | "[Debug]" | "[Warning]" | "[Warn]" | "[Error]" => header.next()?,
        _ => first,
    };
    let digits = token.strip_prefix('[')?.strip_suffix(']')?;
    if digits.is_empty() || digits.len() > 20 || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    digits.parse::<u64>().ok().map(|n| n.to_string())
}

fn observe_output(owner: &Weak<EngineInner>, generation: u64, line: &[u8]) {
    let Some(inner) = owner.upgrade() else { return };
    let text = String::from_utf8_lossy(line);
    if let Some(id) = failure_id(&text) {
        let mut st = lock(&inner.state);
        if st.child.is_some() && record_failure(&mut st, generation, id, Instant::now()) {
            inner.record(
                generation,
                EngineEvent::BindBroken {
                    tag: inner.tag().to_owned(),
                },
            );
            drop(st);
            // One stored permit per engine. Recovery never depends on a
            // subscriber being present or keeping up.
            inner.reprobe.notify_one();
            inner.dispatch();
        }
    }
}

/// Child output is sensitive. Keep it in the private rotating log only;
/// support tracing receives typed lifecycle observations.
fn pump_pipe_to_log<R: std::io::Read>(
    mut pipe: R,
    log: Option<SharedLog>,
    owner: Weak<EngineInner>,
    generation: u64,
) {
    let mut buf = [0u8; 4096];
    let mut carry: Vec<u8> = Vec::new();
    loop {
        match pipe.read(&mut buf) {
            Ok(0) | Err(_) => break,
            Ok(n) => {
                if let Some(log) = &log {
                    let mut g = lock(log);
                    let _ = g.write_all(&buf[..n]);
                }
                carry.extend_from_slice(&buf[..n]);
                while let Some(pos) = carry.iter().position(|&b| b == b'\n') {
                    let line: Vec<u8> = carry.drain(..=pos).collect();
                    observe_output(&owner, generation, &line[..line.len() - 1]);
                }
                if carry.len() > 8192 {
                    // Cap carry even when a child never emits a newline.
                    observe_output(&owner, generation, &carry);
                    carry.clear();
                }
            }
        }
    }
    if !carry.is_empty() {
        observe_output(&owner, generation, &carry);
    }
}

/// Detached pump thread for one child pipe.
fn pump_to_log<R: std::io::Read + Send + 'static>(
    pipe: R,
    log: Option<SharedLog>,
    owner: Weak<EngineInner>,
    generation: u64,
) -> anyhow::Result<()> {
    std::thread::Builder::new()
        .name(format!("mt-engine-pump-{generation}"))
        .spawn(move || pump_pipe_to_log(pipe, log, owner, generation))
        .map_err(|e| anyhow::Error::new(e).context(StartFailReason::OutputPipe))?;
    Ok(())
}

/// Open the engine log in append mode, wrapped as the cycle-wide shared
/// rotating handle. The byte count starts from the existing file size
/// (restart continuity: a log left near the threshold by a previous
/// process rotates promptly instead of growing a full extra cycle).
/// A symlinked log path is unlinked and replaced with a regular file —
/// appends never follow a link out of the log directory.
fn open_shared_log(log_path: &Path, max_bytes: u64, retained: usize) -> anyhow::Result<SharedLog> {
    RotatingLog::unlink_symlink(log_path);
    let file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(log_path)
        .map_err(|e| anyhow::anyhow!("cannot open engine log {}: {e}", log_path.display()))?;
    let written = file.metadata().map(|m| m.len()).unwrap_or(0);
    Ok(Arc::new(Mutex::new(RotatingLog {
        path: log_path.to_path_buf(),
        file,
        written,
        max_bytes,
        retained,
    })))
}

/// Sanitize a tag for use in filenames: keep `[A-Za-z0-9._-]`, map
/// everything else to `-`, never empty.
fn sanitize_tag(tag: &str) -> String {
    let mut out: String = tag
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.') {
                c
            } else {
                '-'
            }
        })
        .collect();
    if out.is_empty() {
        out.push_str("engine");
    }
    out
}

/// S21 P0 fix (H2): the config/log file stem for an engine spec.
///
/// Historically the stem was the sanitized tag alone — and profile tags
/// are NOT unique (subscription links routinely share one `#fragment`).
/// Two engines with the same tag — e.g. the live session's engine and a
/// temporary probe/speed-test tunnel engine built from a DIFFERENT
/// profile with the same tag — shared one `engine-<tag>.json`, so the
/// temp spawn REWROTE the live engine's config; the live child's next
/// respawn then dialed the wrong server, exhausted its respawn budget
/// and went permanently DEGRADED while the GUI kept showing Connected.
///
/// The stem therefore appends a deterministic FNV-1a hash of the FULL
/// endpoint identity (address, port, uuid, sni, public key, short id,
/// fingerprint, spiderX, sendThrough): the same profile across
/// reconnects keeps reusing the same file (no proliferation), while two
/// different profiles that share a tag never collide again.
/// NOTE (L7 re-dispositioned E103): sendThrough (local bind) is intentionally
/// INCLUDED so concurrent engines on the same remote endpoint but different
/// local binds (e.g. X01 Ethernet+Wi-Fi) get distinct config/log stems;
/// excluding it would collide them. Orphan-on-bind-change hygiene needs a
/// separate active-stem cleanup design (see FINDINGS-REGISTER L7).
pub fn engine_file_stem(spec: &EngineSpec) -> String {
    // FNV-1a 64-bit, hand-rolled (zero-dependency rule) and fed through
    // the public lib re-export. Separate every field with \0 so
    // ("a" "bc") and ("ab" "c") cannot hash alike.
    const FNV_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
    const FNV_PRIME: u64 = 0x0000_0100_0000_01b3;
    let mut hash = FNV_OFFSET;
    let feed = |bytes: &[u8], hash: &mut u64| {
        for b in bytes.iter().chain(std::iter::once(&0u8)) {
            *hash ^= u64::from(*b);
            *hash = hash.wrapping_mul(FNV_PRIME);
        }
    };
    feed(spec.endpoint.address.as_bytes(), &mut hash);
    feed(&spec.endpoint.port.to_le_bytes(), &mut hash);
    feed(spec.endpoint.uuid.as_bytes(), &mut hash);
    feed(spec.endpoint.sni.as_bytes(), &mut hash);
    feed(spec.endpoint.public_key.as_bytes(), &mut hash);
    feed(spec.endpoint.short_id.as_bytes(), &mut hash);
    feed(spec.endpoint.fingerprint.as_bytes(), &mut hash);
    feed(
        spec.endpoint.spider_x.as_deref().unwrap_or("").as_bytes(),
        &mut hash,
    );
    feed(
        spec.endpoint.spider_x.as_deref().unwrap_or("").as_bytes(),
        &mut hash,
    );
    feed(
        spec.send_through.as_deref().unwrap_or("").as_bytes(),
        &mut hash,
    );
    format!(
        "engine-{}-{:08x}",
        sanitize_tag(&spec.tag),
        (hash >> 32) as u32
    )
}

/// Write the config pretty-printed + newline. POSIX: a fresh 0600 tmp
/// file is renamed over the destination (atomic, embeds the UUID).
/// Windows: no POSIX perms; the profile ACLs apply.
fn write_config_0600(path: &Path, cfg: &serde_json::Value) -> anyhow::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut body = serde_json::to_string_pretty(cfg)?;
    body.push('\n');
    let tmp = path.with_extension("tmp");
    {
        #[cfg(unix)]
        {
            let mut f = std::fs::OpenOptions::new()
                .create(true)
                .write(true)
                .truncate(true)
                .mode(0o600)
                .open(&tmp)?;
            f.write_all(body.as_bytes())?;
            f.flush()?;
        }
        #[cfg(not(unix))]
        {
            std::fs::write(&tmp, body.as_bytes())?;
        }
    }
    std::fs::rename(&tmp, path)?;
    Ok(())
}

#[async_trait::async_trait]
impl Outbound for ManagedEngine {
    fn name(&self) -> &str {
        self.inner.tag()
    }

    fn traffic_generation(&self) -> Option<u64> {
        if !self.inner.supervised {
            return Some(0);
        }
        let st = lock(&self.inner.state);
        (st.verified && !st.bind_broken && st.child.is_some()).then_some(st.generation)
    }

    fn recovery_hint(&self) -> Option<&'static str> {
        lock(&self.inner.state).hint
    }

    fn request_reverify(&self) {
        // E96 (Phase B/C): controlled re-verification of the SAME engine
        // instance: retire the current child so the next probe's ensure_slot
        // spawns a fresh child on this instance. A degraded engine stays
        // degraded (the recovery falls back to a full-session rebuild).
        let generation = lock(&self.inner.state).generation;
        self.inner.retire(generation);
    }

    async fn wait_for_reprobe(&self) {
        self.inner.reprobe.notified().await;
    }

    async fn connect(&self, target: &TargetAddr) -> anyhow::Result<ProxyStream> {
        let _dispatch = Dispatch(&self.inner);
        let (addr, generation) = if self.inner.supervised {
            // The prober is the single owner of session engine replacement.
            // Do not hold a new application request behind respawn backoff.
            let generation = {
                let st = lock(&self.inner.state);
                anyhow::ensure!(st.verified && !st.bind_broken, "link awaiting verification");
                st.generation
            };
            if let Some(reason) = self.inner.source_status() {
                let mut st = lock(&self.inner.state);
                if st.generation == generation && st.verified {
                    st.verified = false;
                    st.hint = Some(reason);
                    self.inner.reprobe.notify_one();
                }
                anyhow::bail!("{reason}");
            }
            let addr = self
                .inner
                .child_addr_if_alive(generation)
                .ok_or_else(|| anyhow::anyhow!("engine exited before dial"))?;
            (addr, generation)
        } else {
            self.ensure_slot().await?
        };
        match Socks5Outbound::new(addr).connect(target).await {
            Ok(s) => {
                let st = lock(&self.inner.state);
                anyhow::ensure!(
                    st.generation == generation
                        && !st.bind_broken
                        && st.child.is_some()
                        && (!self.inner.supervised || st.verified),
                    "engine retired during dial"
                );
                Ok(s)
            }
            Err(e) => {
                // Tunnel failure with a live child propagates untouched; a
                // dead child gets exactly one transparent respawn+retry.
                // A ProxyUnreachable ALWAYS forces the respawn: the engine's
                // own port refused the connection, so nothing was sent
                // upstream — and the kernel can tear an engine's socket down
                // before the process is reaped (2026-11-17 CI race), which
                // makes `child_alive()` a lying witness for that window. A
                // hung engine with a dead listener is indistinguishable from
                // that case, and both want the same medicine.
                let port_dead = e
                    .downcast_ref::<mt_net::NetError>()
                    .is_some_and(|ne| matches!(ne, mt_net::NetError::ProxyUnreachable(_, _)));
                if !port_dead && self.inner.child_addr_if_alive(generation).is_some() {
                    return Err(e);
                }
                tracing::warn!(
                    instance = self.inner.instance,
                    "engine port unreachable; forcing respawn"
                );
                self.inner.retire(generation);
                if self.inner.supervised {
                    self.inner.reprobe.notify_one();
                    return Err(e);
                }
                let addr = self.ensure_alive().await?;
                Socks5Outbound::new(addr).connect(target).await
            }
        }
    }

    async fn probe(&self, target: &TargetAddr) -> anyhow::Result<Duration> {
        let _dispatch = Dispatch(&self.inner);
        for retry in [false, true] {
            let (addr, generation) = self.ensure_slot().await?;
            let result = payload_probe(addr, target).await;
            if let Err(e) = &result {
                let port_dead = e
                    .downcast_ref::<mt_net::NetError>()
                    .is_some_and(|ne| matches!(ne, mt_net::NetError::ProxyUnreachable(_, _)));
                if port_dead || self.inner.child_addr_if_alive(generation).is_none() {
                    self.inner.retire(generation);
                    if !retry {
                        continue;
                    }
                    return result;
                }
            }
            let change = self.inner.source_status();
            let mut st = lock(&self.inner.state);
            anyhow::ensure!(
                st.generation == generation && !st.bind_broken && st.child.is_some(),
                "probe result belongs to a retired or invalid engine"
            );
            if let Some(reason) = change {
                st.verified = false;
                st.hint = Some(reason);
                self.inner.reprobe.notify_one();
                anyhow::bail!("{reason}");
            }
            st.verified = result.is_ok();
            if st.verified {
                st.attempts = 0;
            }
            st.hint = result
                .is_err()
                .then_some("Connection verification failed; checking remote endpoint");
            return result;
        }
        unreachable!("at most one transparent probe retry")
    }
}

/// S24 (issue #5) HONEST PROBE: a handshake-only probe LIES. Xray's SOCKS
/// inbound replies success the moment the CONNECT is accepted — before the
/// outbound dial completes — so a probe that drops the stream right after
/// the handshake reports a fully dead engine (stale `sendThrough` pin)
/// as healthy, and the merge layer keeps spreading connections into a
/// blackhole. The probe therefore requires PAYLOAD bytes through the
/// tunnel: an HTTP HEAD request is written and at least one response byte
/// must come back within the payload deadline. The merge-layer probe
/// budget (5 s) and the connect-flow budgets wrap this whole probe.
async fn payload_probe(addr: SocketAddr, target: &TargetAddr) -> anyhow::Result<Duration> {
    let started = Instant::now();
    // Full SOCKS5 CONNECT (handshake included) → the stream to `target`.
    let stream = Socks5Outbound::new(addr).connect(target).await?;
    mt_net::verify_payload(stream, target).await?;
    Ok(started.elapsed())
}

impl Drop for ManagedEngine {
    fn drop(&mut self) {
        let generation = lock(&self.inner.state).generation;
        self.inner.retire(generation);
        self.inner.dispatch();
    }
}

#[cfg(test)]
mod replay;

#[cfg(test)]
mod tests {
    use super::*;

    // --- pure policy math (contract: 1s→2s→…→30s, budget 5) ---

    #[test]
    fn default_policy_matches_contract() {
        let p = EnginePolicy::default();
        assert_eq!(p.max_respawns, 5);
        assert_eq!(p.backoff_base, Duration::from_secs(1));
        assert_eq!(p.backoff_cap, Duration::from_secs(30));
        assert_eq!(p.port_wait, Duration::from_secs(10));
    }

    #[test]
    fn backoff_sequence_is_doubling_with_cap() {
        let p = EnginePolicy::default();
        assert_eq!(p.delay_before_attempt(1), Duration::from_secs(1));
        assert_eq!(p.delay_before_attempt(2), Duration::from_secs(2));
        assert_eq!(p.delay_before_attempt(3), Duration::from_secs(4));
        assert_eq!(p.delay_before_attempt(4), Duration::from_secs(8));
        assert_eq!(p.delay_before_attempt(5), Duration::from_secs(16));
        // Attempt 6+ would be 32 s — capped at 30 s (and beyond budget).
        assert_eq!(p.delay_before_attempt(6), Duration::from_secs(30));
        assert_eq!(p.delay_before_attempt(10), Duration::from_secs(30));
        // Tiny test policy scales down proportionally.
        let t = EnginePolicy {
            backoff_base: Duration::from_millis(50),
            backoff_cap: Duration::from_millis(200),
            ..EnginePolicy::default()
        };
        assert_eq!(t.delay_before_attempt(1), Duration::from_millis(50));
        assert_eq!(t.delay_before_attempt(2), Duration::from_millis(100));
        assert_eq!(t.delay_before_attempt(3), Duration::from_millis(200));
    }

    // --- tag sanitization for engine-<tag> filenames ---

    #[test]
    fn sanitize_tag_maps_hostile_characters() {
        assert_eq!(sanitize_tag("eu-west"), "eu-west");
        assert_eq!(sanitize_tag("srv/1:8080"), "srv-1-8080");
        assert_eq!(sanitize_tag("a b\tc"), "a-b-c");
        assert_eq!(sanitize_tag("隧道"), "--");
        assert_eq!(sanitize_tag(""), "engine");
    }

    // --- S21: engine_file_stem — same-tag profiles must not collide ---

    use crate::VlessRealityEndpoint;

    const STEM_UUID: &str = "aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee";
    const STEM_PBK: &str = "0123456789_-ABCDEFGHIJKLMNOPQRSTUVWXYZabcde";

    fn stem_spec(tag: &str, address: &str, port: u16, uuid: &str) -> EngineSpec {
        EngineSpec {
            tag: tag.into(),
            endpoint: VlessRealityEndpoint {
                address: address.into(),
                port,
                uuid: uuid.into(),
                sni: "tunnel.example.org".into(),
                public_key: STEM_PBK.into(),
                short_id: "0123abcd".into(),
                fingerprint: "chrome".into(),
                spider_x: None,
            },
            send_through: None,
            log_level: None,
        }
    }

    #[test]
    fn engine_stem_is_deterministic_for_the_same_spec() {
        let a = stem_spec("node", "203.0.113.10", 443, STEM_UUID);
        let b = stem_spec("node", "203.0.113.10", 443, STEM_UUID);
        assert_eq!(engine_file_stem(&a), engine_file_stem(&b));
    }

    #[test]
    fn engine_stem_separates_same_tag_different_endpoints() {
        // The H2 regression: two profiles share the tag but differ in the
        // endpoint — the stems (and thus the config/log files) must differ.
        let a = stem_spec("node", "203.0.113.10", 443, STEM_UUID);
        let b = stem_spec("node", "203.0.113.11", 443, STEM_UUID);
        let c = stem_spec("node", "203.0.113.10", 8443, STEM_UUID);
        let d = stem_spec(
            "node",
            "203.0.113.10",
            443,
            "ffffffff-0000-4ccc-8ddd-eeeeeeeeeeee",
        );
        let sa = engine_file_stem(&a);
        assert_ne!(sa, engine_file_stem(&b));
        assert_ne!(sa, engine_file_stem(&c));
        assert_ne!(sa, engine_file_stem(&d));
    }

    #[test]
    fn engine_stem_send_through_is_part_of_the_identity() {
        // The local bind (send_through) IS part of the stem: concurrent engines
        // on the same remote endpoint but different local binds (e.g. X01
        // Ethernet+Wi-Fi) must get distinct config/log stems (see L7 note).
        let mut a = stem_spec("node", "203.0.113.10", 443, STEM_UUID);
        let b = stem_spec("node", "203.0.113.10", 443, STEM_UUID);
        a.send_through = Some("192.168.1.10".into());
        assert_ne!(engine_file_stem(&a), engine_file_stem(&b));
    }

    #[test]
    fn engine_stem_shape_is_tag_plus_eight_hex() {
        let stem = engine_file_stem(&stem_spec("eu/west 1", "203.0.113.10", 443, STEM_UUID));
        let suffix = stem.rsplit('-').next().expect("stem has a suffix");
        assert_eq!(suffix.len(), 8);
        assert!(suffix.chars().all(|c| c.is_ascii_hexdigit()));
        assert!(stem.starts_with("engine-eu-west-1-"));
    }

    // --- S24/E90 (issue #4): time-windowed bind-failure detector ---
    // E90 historical replay (Dec 19 2026 extended Ethernet-4 log): 307
    // bind errors, longest consecutive run = 2, median 13 interleaved
    // ordinary lines. The pre-fix consecutive-reset detector NEVER trips
    // on that ordering; the windowed detector trips at the 3rd distinct
    // connection inside 30 s. Tests D01–D08 below pin both behaviors.

    const SIG: &str = "failed to dial: bind: The requested address is not valid in its context.";

    /// Signature line carrying Xray's bracketed connection id.
    fn sig_with_id(id: u64) -> String {
        format!("2026/12/19 18:13:25.692982 [Info] [{id}] app/proxyman/outbound: failed to process outbound traffic > proxy/vless/outbound: failed to find an available destination > common/retry: [transport/internet/tcp: failed to dial to dest > dial tcp 192.168.0.2:0->203.0.113.1:443: bind: The requested address is not valid in its context.] > common/retry: all retry attempts failed")
    }

    const ACCEPTED: &str =
        "2026/12/19 18:13:26.000000 [Info] [999] proxy/socks: connection accepted from 127.0.0.1";
    const INFO_CHATTER: &str = "2026/12/19 18:13:26.100000 [Info] [998] proxy/socks: disconnect";

    /// One complete child line per call (the pump splits on newline).
    fn note_sig(state: &Arc<Mutex<LiveState>>, times: usize) {
        let first = lock(state).bind_failures.len();
        for id in first..first + times {
            note_child_line(state, &format!("[Info] [{id}] {SIG}"));
        }
    }

    #[test]
    fn s24_signature_streak_trips_at_threshold() {
        let state = Arc::new(Mutex::new(LiveState::default()));
        note_sig(&state, BIND_FAIL_THRESHOLD as usize - 1);
        assert!(!lock(&state).bind_broken, "below threshold");
        note_sig(&state, 1);
        let st = lock(&state);
        assert!(st.bind_broken, "third distinct signature trips");
        assert_eq!(st.bind_failures.len() as u32, BIND_FAIL_THRESHOLD);
    }

    /// D02/D03 (E90 corrected semantics): ordinary output — including
    /// local SOCKS `accepted` lines, which prove nothing about outbound
    /// health — must NOT erase bind-failure evidence. (Pre-fix behavior
    /// reset the streak here; that is the defect under repair.)
    #[test]
    fn s24_ordinary_chatter_does_not_reset_evidence() {
        let state = Arc::new(Mutex::new(LiveState::default()));
        note_sig(&state, 2);
        note_child_line(&state, "connection accepted from 127.0.0.1");
        note_child_line(&state, INFO_CHATTER);
        note_sig(&state, 1);
        let st = lock(&state);
        assert!(
            st.bind_broken,
            "interleaved chatter must not reset the accumulator"
        );
        assert_eq!(st.bind_failures.len() as u32, BIND_FAIL_THRESHOLD);
    }

    /// D05: historical ordering miniature — bind,bind,13x ordinary,
    /// bind (longest consecutive run = 2, as in the real 307-error log).
    /// Pre-fix detector: never trips. Corrected: trips on the 3rd
    /// distinct connection within the window.
    #[test]
    fn e90_d05_historical_ordering_trips_windowed_detector() {
        let state = Arc::new(Mutex::new(LiveState::default()));
        let t0 = Instant::now();
        note_child_line_at(&state, &sig_with_id(111), t0);
        note_child_line_at(&state, &sig_with_id(222), t0 + Duration::from_secs(1));
        for _ in 0..13 {
            note_child_line_at(&state, ACCEPTED, t0 + Duration::from_secs(2));
        }
        assert!(
            !lock(&state).bind_broken,
            "two distinct failures: below threshold"
        );
        note_child_line_at(&state, &sig_with_id(333), t0 + Duration::from_secs(10));
        assert!(
            lock(&state).bind_broken,
            "third distinct failure in window trips"
        );
    }

    /// D07: repeated fragments of ONE logical connection count once.
    #[test]
    fn e90_d07_same_connection_counts_once() {
        let state = Arc::new(Mutex::new(LiveState::default()));
        let t0 = Instant::now();
        for _ in 0..5 {
            note_child_line_at(&state, &sig_with_id(424242), t0);
        }
        let st = lock(&state);
        assert!(
            !st.bind_broken,
            "one connection must not trip recovery alone"
        );
        assert_eq!(st.bind_failures.len(), 1);
    }

    /// D08/window expiry: a lone historic failure followed by a long
    /// healthy period decays away; it cannot combine with much later
    /// failures to trip the detector.
    #[test]
    fn e90_d08_failures_expire_outside_window() {
        let state = Arc::new(Mutex::new(LiveState::default()));
        let t0 = Instant::now();
        note_child_line_at(&state, &sig_with_id(1), t0);
        let later = t0 + Duration::from_secs(BIND_FAIL_WINDOW_SECS + 10);
        note_child_line_at(&state, &sig_with_id(2), later);
        note_child_line_at(&state, &sig_with_id(3), later + Duration::from_secs(1));
        assert!(
            !lock(&state).bind_broken,
            "expired failure must not count toward a later pair"
        );
        note_child_line_at(&state, &sig_with_id(4), later + Duration::from_secs(2));
        assert!(
            lock(&state).bind_broken,
            "three fresh distinct failures trip"
        );
    }

    /// D09/E90 review: retention is hard-capped at BIND_FAIL_MAX_RETAINED;
    /// once full, the OLDEST distinct failure is evicted first (bounded
    /// memory, newest evidence preserved).
    #[test]
    fn e90_d09_retention_cap_evicts_oldest() {
        let state = Arc::new(Mutex::new(LiveState::default()));
        let t0 = Instant::now();
        let overflow = BIND_FAIL_MAX_RETAINED as u64 + 16;
        for i in 0..overflow {
            note_child_line_at(&state, &sig_with_id(7000 + i), t0);
        }
        let st = lock(&state);
        assert!(st.bind_broken);
        assert_eq!(st.bind_failures.len(), BIND_FAIL_MAX_RETAINED);
        assert!(
            st.bind_failures.iter().all(|(_, id)| id != "7000"),
            "oldest distinct failure must be evicted first"
        );
        assert!(
            st.bind_failures
                .iter()
                .any(|(_, id)| id == &format!("{}", 7000 + overflow - 1)),
            "newest failure must be retained"
        );
    }

    #[test]
    fn s24_spawn_reset_clears_the_flag() {
        let state = Arc::new(Mutex::new(LiveState::default()));
        note_sig(&state, BIND_FAIL_THRESHOLD as usize);
        assert!(lock(&state).bind_broken);
        lock(&state).begin_generation();
        assert!(!lock(&state).bind_broken);
        assert!(lock(&state).bind_failures.is_empty());
    }

    // --- E69 log rotation ---

    fn rot_test_dir(name: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .subsec_nanos();
        let dir = std::env::temp_dir().join(format!(
            "mt-engine-rot-{}-{}-{nanos}",
            name,
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn read(p: &Path) -> Vec<u8> {
        std::fs::read(p).unwrap_or_default()
    }

    #[test]
    fn rotation_normalize_defaults_and_clamps() {
        assert_eq!(
            normalize_log_rotation(0, 3),
            (DEFAULT_LOG_MAX_BYTES, DEFAULT_LOG_RETAINED)
        );
        assert_eq!(normalize_log_rotation(123, 999), (123, MAX_LOG_RETAINED));
        assert_eq!(normalize_log_rotation(123, 0), (123, 0));
        let p = EnginePolicy::default();
        assert_eq!(p.log_max_bytes, DEFAULT_LOG_MAX_BYTES);
        assert_eq!(p.log_retained, DEFAULT_LOG_RETAINED);
    }

    #[test]
    fn rotation_at_threshold_shifts_backups() {
        let dir = rot_test_dir("threshold");
        let path = dir.join("engine-x.log");
        let log = open_shared_log(&path, 100, 2).unwrap();
        {
            let mut g = lock(&log);
            g.write_all(&[b'a'; 60]).unwrap();
            g.write_all(&[b'b'; 60]).unwrap(); // 60+60 > 100 → rotate first
            g.write_all(&[b'c'; 60]).unwrap(); // rotate again
            g.flush().unwrap();
        }
        assert_eq!(read(&path), vec![b'c'; 60]);
        assert_eq!(read(&dir.join("engine-x.log.1")), vec![b'b'; 60]);
        assert_eq!(read(&dir.join("engine-x.log.2")), vec![b'a'; 60]);
        assert!(!dir.join("engine-x.log.3").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn rotation_retained_one_keeps_only_latest_backup() {
        let dir = rot_test_dir("retained1");
        let path = dir.join("engine-x.log");
        let log = open_shared_log(&path, 10, 1).unwrap();
        {
            let mut g = lock(&log);
            for chunk in *b"abcd" {
                g.write_all(&[chunk; 8]).unwrap();
            }
            g.flush().unwrap();
        }
        assert_eq!(read(&path), vec![b'd'; 8]);
        assert_eq!(read(&dir.join("engine-x.log.1")), vec![b'c'; 8]);
        assert!(!dir.join("engine-x.log.2").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn rotation_retained_zero_truncates_in_place() {
        let dir = rot_test_dir("retained0");
        let path = dir.join("engine-x.log");
        // A pre-existing backup must be left alone (retained=0 rotation
        // never touches backups).
        std::fs::write(dir.join("engine-x.log.1"), b"old-backup").unwrap();
        let log = open_shared_log(&path, 10, 0).unwrap();
        {
            let mut g = lock(&log);
            g.write_all(&[b'a'; 8]).unwrap();
            g.write_all(&[b'b'; 8]).unwrap(); // crosses → truncate, then write
            g.flush().unwrap();
        }
        assert_eq!(read(&path), vec![b'b'; 8]);
        assert_eq!(read(&dir.join("engine-x.log.1")), b"old-backup".to_vec());
        assert!(!dir.join("engine-x.log.2").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn rotation_removes_stale_backups_above_lowered_cap() {
        let dir = rot_test_dir("stalecap");
        let path = dir.join("engine-x.log");
        // Leftovers from a previous higher `retained` setting.
        for i in 1..=5 {
            std::fs::write(dir.join(format!("engine-x.log.{i}")), format!("stale-{i}")).unwrap();
        }
        let log = open_shared_log(&path, 10, 2).unwrap();
        {
            let mut g = lock(&log);
            g.write_all(&[b'a'; 8]).unwrap();
            g.write_all(&[b'b'; 8]).unwrap(); // rotate with cap now 2
            g.flush().unwrap();
        }
        assert_eq!(read(&path), vec![b'b'; 8]);
        assert_eq!(read(&dir.join("engine-x.log.1")), vec![b'a'; 8]);
        assert!(dir.join("engine-x.log.2").exists(), ".2 is within the cap");
        for i in 3..=5 {
            assert!(
                !dir.join(format!("engine-x.log.{i}")).exists(),
                "stale .{i} above the lowered cap must be removed"
            );
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn rotation_oversized_chunk_to_empty_file_written_whole() {
        let dir = rot_test_dir("oversized");
        let path = dir.join("engine-x.log");
        let log = open_shared_log(&path, 100, 2).unwrap();
        {
            let mut g = lock(&log);
            g.write_all(&[b'x'; 200]).unwrap(); // documented overshoot
            g.flush().unwrap();
        }
        assert_eq!(read(&path).len(), 200);
        assert!(!dir.join("engine-x.log.1").exists());
        // The NEXT small write rotates the oversized file away whole.
        {
            let mut g = lock(&log);
            g.write_all(b"y").unwrap();
            g.flush().unwrap();
        }
        assert_eq!(read(&path), b"y".to_vec());
        assert_eq!(read(&dir.join("engine-x.log.1")).len(), 200);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn rotation_counts_preexisting_bytes_across_restart() {
        let dir = rot_test_dir("restart");
        let path = dir.join("engine-x.log");
        std::fs::write(&path, vec![b'o'; 90]).unwrap();
        let log = open_shared_log(&path, 100, 2).unwrap();
        {
            let mut g = lock(&log);
            g.write_all(&[b'n'; 20]).unwrap(); // 90+20 > 100 → rotate first
            g.flush().unwrap();
        }
        assert_eq!(read(&path), vec![b'n'; 20]);
        assert_eq!(read(&dir.join("engine-x.log.1")), vec![b'o'; 90]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn rotation_never_touches_unrelated_files() {
        let dir = rot_test_dir("unrelated");
        let other = dir.join("keep.txt");
        let other_log = dir.join("someone-elses.log");
        std::fs::write(&other, b"precious").unwrap();
        std::fs::write(&other_log, b"also precious").unwrap();
        let path = dir.join("engine-x.log");
        let log = open_shared_log(&path, 10, 2).unwrap();
        {
            let mut g = lock(&log);
            for chunk in *b"abcde" {
                g.write_all(&[chunk; 8]).unwrap();
            }
            g.flush().unwrap();
        }
        assert_eq!(read(&other), b"precious".to_vec());
        assert_eq!(read(&other_log), b"also precious".to_vec());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn rotation_never_follows_symlinks() {
        use std::os::unix::fs::symlink;
        let dir = rot_test_dir("symlink");
        let victim = dir.join("victim.txt");
        std::fs::write(&victim, b"victim-bytes").unwrap();
        let path = dir.join("engine-x.log");
        symlink(&victim, &path).unwrap();
        let log = open_shared_log(&path, 10, 2).unwrap();
        {
            let mut g = lock(&log);
            g.write_all(b"hello-world-rotation").unwrap();
            g.flush().unwrap();
        }
        // The link target was never written through; the active path is
        // now a regular file holding our bytes.
        assert_eq!(read(&victim), b"victim-bytes".to_vec());
        assert!(!std::fs::symlink_metadata(&path)
            .unwrap()
            .file_type()
            .is_symlink());
        assert_eq!(read(&path), b"hello-world-rotation".to_vec());
        // A symlinked .1 destination is unlinked on rotation, not
        // followed: the victim survives the next rotation too.
        symlink(&victim, dir.join("engine-x.log.1")).ok();
        {
            let mut g = lock(&log);
            g.write_all(&[b'z'; 40]).unwrap();
            g.flush().unwrap();
        }
        assert_eq!(read(&victim), b"victim-bytes".to_vec());
        assert_eq!(
            read(&dir.join("engine-x.log.1")),
            b"hello-world-rotation".to_vec()
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    // --- free port picker never returns port 0 and is loopback ---

    #[tokio::test]
    async fn pick_free_port_is_loopback_and_reusable() {
        let addr = pick_free_port().unwrap();
        assert!(addr.ip().is_loopback());
        assert_ne!(addr.port(), 0);
        // The listener was dropped; the port must be bindable again.
        let s = std::net::TcpListener::bind(addr).unwrap();
        drop(s);
    }

    // --- Execution 89 Phase C: lifecycle event emission / failure
    // classification (deterministic; no real xray, no interpreter needed) ---

    use std::sync::Mutex;

    use crate::EngineLocator;

    const EV_UUID: &str = "aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee";
    const EV_PBK: &str = "0123456789_-ABCDEFGHIJKLMNOPQRSTUVWXYZabcde";

    fn ev_spec(tag: &str) -> EngineSpec {
        EngineSpec {
            tag: tag.into(),
            endpoint: VlessRealityEndpoint {
                address: "203.0.113.10".into(),
                port: 443,
                uuid: EV_UUID.into(),
                sni: "tunnel.example.org".into(),
                public_key: EV_PBK.into(),
                short_id: "0123abcd".into(),
                fingerprint: "chrome".into(),
                spider_x: None,
            },
            send_through: None,
            log_level: None,
        }
    }

    /// Locator that resolves nothing; `with_command` overrides it.
    struct NeverLocator;

    #[async_trait::async_trait]
    impl EngineLocator for NeverLocator {
        fn locate(&self) -> Option<PathBuf> {
            None
        }
        async fn ensure(&self) -> anyhow::Result<PathBuf> {
            Err(anyhow::anyhow!("no engine available (test locator)"))
        }
    }

    /// Tiny policy so the failing-spawn path reaches degradation fast.
    fn ev_policy() -> EnginePolicy {
        EnginePolicy {
            max_respawns: 1,
            backoff_base: Duration::from_millis(10),
            backoff_cap: Duration::from_millis(50),
            port_wait: Duration::from_millis(100),
            log_max_bytes: 0,
            log_retained: 1,
            allow_loopback_bind: false,
        }
    }

    fn ev_dir(name: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .subsec_nanos();
        let dir = std::env::temp_dir().join(format!(
            "mt-engine-ev-{}-{}-{nanos}",
            name,
            std::process::id()
        ));
        std::fs::create_dir_all(dir.join("state")).unwrap();
        std::fs::create_dir_all(dir.join("logs")).unwrap();
        dir
    }

    fn ev_engine(tag: &str, state: PathBuf, logs: PathBuf) -> ManagedEngine {
        ManagedEngine::new(ev_spec(tag), Arc::new(NeverLocator), state, logs)
            .with_command(EngineCommand {
                program: "no-such-mt-engine-binary".into(),
                args: vec![],
            })
            .with_policy(ev_policy())
    }

    type EventSink = Arc<dyn Fn(EngineEvent) + Send + Sync>;
    type EventLog = Arc<Mutex<Vec<EngineEvent>>>;

    /// Sink that records every lifecycle event into a shared vec.
    fn capture() -> (EventSink, EventLog) {
        let events: EventLog = Arc::new(Mutex::new(Vec::new()));
        let sink = events.clone();
        let handler: EventSink = Arc::new(move |e| sink.lock().unwrap().push(e));
        (handler, events)
    }

    /// E90/Phase F: mock adapter-bind provider (simulated re-address).
    struct MockBind(Arc<Mutex<Option<String>>>);

    impl SendThroughSource for MockBind {
        fn current_bind(&self) -> Option<String> {
            self.0.lock().unwrap().clone()
        }
    }

    /// E90/Phase F+H2: the adapter bind is re-resolved at EVERY spawn
    /// cycle, so a tether/hotspot re-address heals at the next respawn
    /// instead of blackholing a stale pin. An adapter that is gone or has
    /// no IPv4 must DEFER the spawn (error) rather than dial unpinned.
    #[tokio::test]
    async fn e90_f2_bind_source_re_resolves_per_spawn_and_defers_when_absent() {
        let d = ev_dir("bindrefresh");
        let cell: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
        let (handler, events) = capture();
        let engine = ManagedEngine::new(
            ev_spec("t4"),
            Arc::new(NeverLocator),
            d.join("state"),
            d.join("logs"),
        )
        .with_command(EngineCommand {
            program: "no-such-mt-engine-binary".into(),
            args: vec![],
        })
        .with_policy(ev_policy())
        .with_bind_source(Arc::new(MockBind(cell.clone())))
        .with_event_handler(handler);

        // Adapter present with IPv4: refresh pins it.
        *cell.lock().unwrap() = Some("192.168.0.2".into());
        engine.inner.refresh_bind().expect("refresh with address");
        assert_eq!(
            engine.inner.effective_spec().send_through.as_deref(),
            Some("192.168.0.2")
        );

        // Re-address (hotspot switch): the next spawn cycle re-resolves.
        *cell.lock().unwrap() = Some("192.168.0.9".into());
        engine
            .inner
            .refresh_bind()
            .expect("refresh after re-address");
        assert_eq!(
            engine.inner.effective_spec().send_through.as_deref(),
            Some("192.168.0.9"),
            "stale pin must not survive a re-address"
        );

        // Adapter vanished / IPv4-less: spawn is DEFERRED, never unpinned.
        *cell.lock().unwrap() = None;
        let res = engine.ensure_alive().await;
        assert!(res.is_err(), "missing adapter must defer the spawn");
        let ev = events.lock().unwrap().clone();
        assert!(
            !ev.iter()
                .any(|e| matches!(e, EngineEvent::ProcessCreated { .. })),
            "no child may be spawned while the adapter is unusable: {ev:?}"
        );
        assert!(
            !ev.iter()
                .any(|e| matches!(e, EngineEvent::StartRequested { .. })),
            "a deferred spawn must not log an unpaired StartRequested: {ev:?}"
        );
        assert_eq!(
            engine.inner.effective_spec().send_through.as_deref(),
            Some("192.168.0.9"),
            "deferred spawn keeps the last known bind (no unpinned dial)"
        );
        let _ = std::fs::remove_dir_all(&d);
    }

    #[tokio::test]
    async fn start_failed_is_classified_as_spawn_syscall() {
        let d = ev_dir("syscall");
        let (handler, events) = capture();
        let engine = ev_engine("t1", d.join("state"), d.join("logs")).with_event_handler(handler);
        let res = engine.ensure_alive().await;
        assert!(res.is_err(), "spawn of missing binary must fail");
        let ev = events.lock().unwrap().clone();
        let requested: Vec<_> = ev
            .iter()
            .filter(|e| matches!(e, EngineEvent::StartRequested { .. }))
            .collect();
        let failed: Vec<_> = ev
            .iter()
            .filter(|e| {
                matches!(
                    e,
                    EngineEvent::StartFailed {
                        reason: StartFailReason::SpawnSyscall,
                        ..
                    }
                )
            })
            .collect();
        let started: Vec<_> = ev
            .iter()
            .filter(|e| matches!(e, EngineEvent::Started { .. }))
            .collect();
        assert_eq!(requested.len(), 1, "exactly one start request");
        assert_eq!(failed.len(), 1, "exactly one spawn-syscall failure");
        assert_eq!(started.len(), 0, "no started event for a failed spawn");
    }

    #[tokio::test]
    async fn budget_exhaustion_emits_degraded_then_stops_requesting() {
        let d = ev_dir("degraded");
        let (handler, events) = capture();
        let engine = ev_engine("t2", d.join("state"), d.join("logs")).with_event_handler(handler);
        // max_respawns = 1: one failing attempt, then Degraded.
        let res = engine.ensure_alive().await;
        assert!(res.is_err());
        let ev = events.lock().unwrap().clone();
        let degraded: Vec<_> = ev
            .iter()
            .filter(|e| matches!(e, EngineEvent::Degraded { attempts: 1, .. }))
            .collect();
        assert_eq!(
            degraded.len(),
            1,
            "exactly one Degraded event with 1 attempt"
        );
        // A second call must hit the early degraded return and emit nothing new.
        let before = events.lock().unwrap().len();
        let res2 = engine.ensure_alive().await;
        assert!(res2.is_err());
        let after = events.lock().unwrap().len();
        assert_eq!(before, after, "degraded engine must not request new starts");
        let requested_total: usize = events
            .lock()
            .unwrap()
            .iter()
            .filter(|e| matches!(e, EngineEvent::StartRequested { .. }))
            .count();
        assert_eq!(
            requested_total, 1,
            "only one StartRequested across both calls"
        );
    }

    /// H1 (E90): immediate-exit child fixture — the test binary itself as
    /// a harmless disposable child exits before any port comes up; the
    /// failure must classify as ChildDiedBeforePort (not SpawnSyscall).
    #[tokio::test]
    async fn immediate_exit_child_classified_child_died_before_port() {
        let d = ev_dir("imexit");
        let (handler, events) = capture();
        let engine = ManagedEngine::new(
            ev_spec("t3"),
            Arc::new(NeverLocator),
            d.join("state"),
            d.join("logs"),
        )
        .with_command(EngineCommand {
            program: std::env::current_exe().unwrap_or_else(|_| "no-such".into()),
            args: vec!["--e90-child-nonexistent-filter".into()],
        })
        // Realistic port budget: the disposable child's own startup takes
        // longer than the 100ms failing-spawn policy; with a production-
        // scale budget its exit is observed before the deadline.
        .with_policy(EnginePolicy {
            port_wait: Duration::from_secs(10),
            ..ev_policy()
        })
        .with_event_handler(handler);
        let res = engine.ensure_alive().await;
        assert!(res.is_err(), "immediate-exit child must fail to start");
        let ev = events.lock().unwrap().clone();
        let created = ev
            .iter()
            .filter(|e| matches!(e, EngineEvent::ProcessCreated { .. }))
            .count();
        let died_before = ev
            .iter()
            .filter(|e| {
                matches!(
                    e,
                    EngineEvent::StartFailed {
                        reason: StartFailReason::ChildDiedBeforePort,
                        ..
                    }
                )
            })
            .count();
        assert!(
            created >= 1,
            "process creation must be observed, got {created}"
        );
        assert_eq!(
            created,
            ev.iter()
                .filter(|e| matches!(e, EngineEvent::Stopped { manual: false, .. }))
                .count()
        );
        assert_eq!(
            created,
            ev.iter()
                .filter(|e| matches!(e, EngineEvent::StartFailed { .. }))
                .count()
        );
        assert!(
            died_before >= 1,
            "immediate exit must classify ChildDiedBeforePort, events: {ev:?}"
        );
        let _ = std::fs::remove_dir_all(&d);
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn injected_job_failure_is_typed_and_reaped_once() {
        let d = ev_dir("job");
        let (handler, events) = capture();
        let mut engine = ev_engine("job", d.join("state"), d.join("logs"))
            .with_command(EngineCommand {
                program: std::env::current_exe().unwrap(),
                args: vec!["--unknown-fixture-flag".into()],
            })
            .with_event_handler(handler);
        Arc::get_mut(&mut engine.inner).unwrap().reject_job = true;
        engine.ensure_alive().await.unwrap_err();
        drop(engine);
        assert!(matches!(
            lock(&events).as_slice(),
            [
                EngineEvent::StartRequested { .. },
                EngineEvent::ProcessCreated { .. },
                EngineEvent::Stopped { manual: true, .. },
                EngineEvent::StartFailed {
                    reason: StartFailReason::JobSetup,
                    ..
                },
                EngineEvent::Degraded { .. },
            ]
        ));
        let _ = std::fs::remove_dir_all(d);
    }

    /// Harmless process for tests that deliberately delay readiness.
    #[test]
    fn waiting_child() {
        if std::env::args_os()
            .last()
            .is_some_and(|arg| Path::new(&arg).extension().is_some_and(|e| e == "json"))
        {
            std::thread::park_timeout(Duration::from_secs(20));
        }
    }

    fn waiting_command() -> EngineCommand {
        EngineCommand {
            program: std::env::current_exe().unwrap(),
            args: vec![
                "--exact".into(),
                "engine::tests::waiting_child".into(),
                "--".into(),
            ],
        }
    }

    #[tokio::test]
    async fn shutdown_during_port_wait_stops_and_reaps_created_child_once() {
        let d = ev_dir("port-cancel");
        let (handler, events) = capture();
        let engine = ev_engine("cancel", d.join("state"), d.join("logs"))
            .with_command(waiting_command())
            .with_policy(EnginePolicy::default())
            .with_event_handler(handler);
        {
            let start = engine.ensure_alive();
            tokio::pin!(start);
            tokio::select! {
                result = &mut start => panic!("pending child unexpectedly finished: {result:?}"),
                _ = tokio::time::sleep(Duration::from_millis(150)) => {}
            }
            assert!(lock(&engine.inner.state).child.is_some());
        }
        assert!(lock(&engine.inner.state).child.is_none());
        drop(engine);
        let ev = lock(&events);
        assert_eq!(
            ev.iter()
                .filter(|e| matches!(e, EngineEvent::Stopped { manual: true, .. }))
                .count(),
            1
        );
        assert!(matches!(
            ev.last(),
            Some(EngineEvent::StartFailed {
                reason: StartFailReason::Cancelled,
                ..
            })
        ));
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn observation_between_inspection_and_retirement_does_not_rearm() {
        let d = ev_dir("overlap");
        let (handler, events) = capture();
        let engine = ev_engine("overlap", d.join("s"), d.join("l")).with_event_handler(handler);
        let inner = &engine.inner;
        let weak = Arc::downgrade(inner);
        let publish = || {
            let cmd = waiting_command();
            let child = Command::new(cmd.program)
                .args(cmd.args)
                .arg("synthetic.json")
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .unwrap();
            let mut st = lock(&inner.state);
            let generation = st.begin_generation();
            st.child = Some(child);
            st.socks_addr = Some("127.0.0.1:0".parse().unwrap());
            generation
        };
        let old = publish();
        for _ in 0..5 {
            observe_output(&weak, old, SIG.as_bytes());
            observe_output(&weak, old, sig_with_id(1).as_bytes());
        }
        assert_eq!(inner.inspect_slot(None), (old, false));
        for n in [2, 3] {
            observe_output(&weak, old, sig_with_id(n).as_bytes());
        }
        assert_eq!(inner.inspect_slot(None), (old, true));
        observe_output(&weak, old, sig_with_id(4).as_bytes());
        inner.retire(old);
        let current = publish();
        waiter_loop(weak.clone(), old);
        inner.retire(old);
        for n in 5..10 {
            observe_output(&weak, old, sig_with_id(n).as_bytes());
        }
        assert_eq!(inner.inspect_slot(None), (current, false));
        assert!(inner.child_addr_if_alive(current).is_some());
        assert!(lock(&inner.state).bind_failures.is_empty());
        inner.dispatch();
        assert!(matches!(
            lock(&events).as_slice(),
            [
                EngineEvent::BindBroken { .. },
                EngineEvent::Stopped { manual: true, .. }
            ]
        ));
        drop(engine);
        let _ = std::fs::remove_dir_all(d);
    }

    #[tokio::test]
    async fn cancelled_provisioning_delivers_one_terminal_event_outside_locks() {
        struct Offline;
        #[async_trait::async_trait]
        impl EngineLocator for Offline {
            fn locate(&self) -> Option<PathBuf> {
                None
            }
            async fn ensure(&self) -> anyhow::Result<PathBuf> {
                std::future::pending().await
            }
        }
        let d = ev_dir("cancel");
        let owner = Arc::new(Mutex::new(Weak::<EngineInner>::new()));
        let reference = owner.clone();
        let events = Arc::new(Mutex::new(Vec::new()));
        let seen = events.clone();
        let engine = ManagedEngine::new(
            ev_spec("cancel"),
            Arc::new(Offline),
            d.join("s"),
            d.join("l"),
        )
        .with_lifecycle_handler(Arc::new(move |obs| {
            let inner = lock(&reference).upgrade().unwrap();
            assert!(inner.state.try_lock().is_ok());
            assert!(inner.spawn_lock.try_lock().is_ok());
            inner.dispatch();
            lock(&seen).push(obs);
        }));
        *lock(&owner) = Arc::downgrade(&engine.inner);
        assert!(
            tokio::time::timeout(Duration::from_millis(20), engine.ensure_alive())
                .await
                .is_err()
        );
        let events = lock(&events);
        assert_eq!(events.len(), 2);
        assert_eq!(events[0].instance, events[1].instance);
        assert_eq!(events[0].generation, events[1].generation);
        assert!(matches!(
            events[0].event,
            EngineEvent::StartRequested { .. }
        ));
        assert!(matches!(
            events[1].event,
            EngineEvent::StartFailed {
                reason: StartFailReason::Cancelled,
                ..
            }
        ));
        let _ = std::fs::remove_dir_all(d);
    }

    /// E97: a panicking lifecycle handler must not poison the outbox.
    /// E96 review hardening observation: `dispatch` left `dispatching`
    /// set on unwind, so every later dispatch blocked forever.
    #[test]
    fn panicking_handler_does_not_poison_dispatch() {
        use std::sync::atomic::{AtomicBool, Ordering as AtomicOrdering};
        let d = ev_dir("dispatch-panic");
        let first = Arc::new(AtomicBool::new(true));
        let flag = first.clone();
        let engine = ManagedEngine::new(
            ev_spec("dispatch-panic"),
            Arc::new(NeverLocator),
            d.join("s"),
            d.join("l"),
        )
        .with_lifecycle_handler(Arc::new(move |_obs| {
            if flag.swap(false, AtomicOrdering::SeqCst) {
                panic!("injected handler panic");
            }
        }));
        let inner = Arc::clone(&engine.inner);
        inner.record(
            1,
            EngineEvent::Started {
                tag: "t".into(),
                port: 1,
            },
        );
        let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| inner.dispatch()));
        assert!(panicked.is_err(), "the injected panic must propagate");
        let waiter = Arc::clone(&engine.inner);
        let handle = std::thread::spawn(move || waiter.dispatch());
        std::thread::sleep(Duration::from_millis(500));
        let stuck = !handle.is_finished();
        if stuck {
            // Release the waiter so the test can finish; without a fix this
            // is the reproduced deadlock.
            let mut out = lock(&engine.inner.outbox);
            out.dispatching = false;
            out.dispatcher = None;
            engine.inner.dispatch_done.notify_all();
        }
        handle.join().unwrap();
        let _ = std::fs::remove_dir_all(d);
        assert!(
            !stuck,
            "a second dispatch blocked forever after a handler panic"
        );
    }

    /// E98: the E97 `DispatchReset` must release ALL drain waiters, not one.
    #[test]
    fn panicking_handler_releases_all_waiters() {
        use std::sync::atomic::{AtomicBool, Ordering as AtomicOrdering};
        let d = ev_dir("dispatch-panic-waiters");
        let first = Arc::new(AtomicBool::new(true));
        let flag = first.clone();
        let engine = ManagedEngine::new(
            ev_spec("dispatch-panic-waiters"),
            Arc::new(NeverLocator),
            d.join("s"),
            d.join("l"),
        )
        .with_lifecycle_handler(Arc::new(move |_obs| {
            if flag.swap(false, AtomicOrdering::SeqCst) {
                panic!("injected handler panic");
            }
        }));
        let inner = Arc::clone(&engine.inner);
        inner.record(
            1,
            EngineEvent::Started {
                tag: "t".into(),
                port: 1,
            },
        );
        let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| inner.dispatch()));
        assert!(panicked.is_err(), "the injected panic must propagate");
        let mut handles = Vec::new();
        for _ in 0..2 {
            let waiter = Arc::clone(&engine.inner);
            handles.push(std::thread::spawn(move || waiter.dispatch()));
        }
        std::thread::sleep(Duration::from_millis(500));
        let stuck = handles.iter().any(|h| !h.is_finished());
        if stuck {
            let mut out = lock(&engine.inner.outbox);
            out.dispatching = false;
            out.dispatcher = None;
            engine.inner.dispatch_done.notify_all();
        }
        for h in handles {
            h.join().unwrap();
        }
        let _ = std::fs::remove_dir_all(d);
        assert!(
            !stuck,
            "all waiting dispatchers must be released after a handler panic"
        );
    }

    #[test]
    fn operation_context_distinguishes_start_failures_from_untrusted_text() {
        for reason in [
            StartFailReason::Provisioning,
            StartFailReason::OutputPipe,
            StartFailReason::JobSetup,
            StartFailReason::PortNotUp,
        ] {
            let error = anyhow::anyhow!("spawn failed").context(reason);
            assert_eq!(classify_start_error(&error), reason);
        }
        assert_eq!(
            classify_start_error(&anyhow::anyhow!("spawn failed")),
            StartFailReason::LocalSetup
        );
    }

    /// H4 (E90): 100 deterministic detector recovery cycles. Each cycle:
    /// the same state is reset with the production generation transition,
    /// three distinct bind failures interleaved with ordinary accepted
    /// output trip `bind_broken`, then spawn-reset clears it. Asserts no
    /// unbounded accumulation and no cross-cycle leakage. (Mocked/engine-
    /// level verification — NOT real Windows system-proxy verification;
    /// proxy protection itself is covered by real_service mock-backend
    /// tests, see E90 checkpoint inventory.)
    #[test]
    fn e90_h4_hundred_detector_cycles() {
        let state = Arc::new(Mutex::new(LiveState::default()));
        for cycle in 0..100u64 {
            let t0 = Instant::now();
            let base = cycle * 10;
            note_child_line_at(&state, &sig_with_id(base + 1), t0);
            note_child_line_at(&state, ACCEPTED, t0);
            note_child_line_at(&state, &sig_with_id(base + 2), t0 + Duration::from_secs(5));
            note_child_line_at(&state, INFO_CHATTER, t0 + Duration::from_secs(5));
            assert!(
                !lock(&state).bind_broken,
                "cycle {cycle}: two distinct failures must not trip"
            );
            note_child_line_at(&state, &sig_with_id(base + 3), t0 + Duration::from_secs(9));
            {
                let st = lock(&state);
                assert!(
                    st.bind_broken,
                    "cycle {cycle}: third distinct failure trips"
                );
                assert!(st.bind_failures.len() <= BIND_FAIL_MAX_RETAINED);
            }
            assert_eq!(lock(&state).begin_generation(), cycle + 1);
            assert!(
                !lock(&state).bind_broken,
                "cycle {cycle}: reset between cycles"
            );
        }
    }
}
