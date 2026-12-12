//! Xray core process management (stage S2 — implementer agent S2-A).
//!
//! CONTRACT (fixed by orchestrator; keep signatures stable):
//! - `CoreProc::new(bin, cfg_path, log_dir)`
//! - `start()` spawns `xray run -c <cfg>` with stdout+stderr appended to
//!   `<log_dir>/xray.log` (create dir first); on Windows set
//!   CREATE_NO_WINDOW (0x0800_0000) via CommandExt so no console flashes.
//! - `stop()` kills + reaps, marks manual so the exit is NOT an "unexpected
//!   exit"; safe when not running; `running()` reflects live state.
//! - `exited_unexpectedly()` -> bool consumed-once flag set by the waiter
//!   thread when the child dies on its own.
//! - `wait_for_port(addr, timeout)` — TcpStream::connect_timeout loop.
//! - `socks_probe(proxy_addr, host, port, timeout)` — hand-rolled SOCKS5:
//!   greeting 05 01 00 → expect 05 00; CONNECT with the ATYP that matches
//!   the host literal — 05 01 00 01 + 4 address bytes for IPv4,
//!   05 01 00 04 + 16 bytes for IPv6, 05 01 00 03 len host for a domain
//!   (S2-REV-C P2-7) → expect 05 00 ..; drain bound address per ATYP;
//!   full chain test (local core → tunnel → server → internet).
//!   Pure std, no deps.
//! - Unit tests: in-test SOCKS5 stub server (TcpListener + thread) for
//!   probe success/refusal; timeout math; log file creation.
//!
//! IMPLEMENTATION NOTES (S2-A1 decisions, "pick one and document it"):
//! - `new(bin, cfg_path, log_dir)`: all three args are `impl Into<PathBuf>`,
//!   so `&str`, `String`, `&Path`, `&PathBuf` and `PathBuf` all work.
//! - Waiter thread: pure std cannot block in `Child::wait()` inside a helper
//!   thread while `stop()` kills the child through the same handle (no
//!   cross-thread handle duplication without unsafe/PID races), so the
//!   waiter polls `try_wait()` every 50 ms while holding the child mutex.
//!   Semantics match a blocking `wait()`: the exit is observed exactly once,
//!   the child slot is cleared (reaped), and the manual-stop flag arbitrates
//!   "unexpected" vs "stopped".
//! - Thread lifecycle: the waiter is *joined* — by `stop()` and by the next
//!   `start()` (covers restarts after an unexpected exit). No leaks.
//! - stdout/stderr are `Stdio::piped()`; two detached pump threads append
//!   everything to `<log_dir>/xray.log` and self-terminate on pipe EOF,
//!   which follows child death + reap (kill/wait or try_wait). No leaks.
//!   Since S5 both pumps (and the spawn header) share ONE append-mode
//!   handle behind a mutex (`Arc<Mutex<File>>`, S2-REV-C P2-4): each
//!   write_all is exclusive, so one pump's write can never split MID-
//!   WRITE into another's (the pre-S5 two-handle bug). A logical line
//!   spanning two pipe reads can still interleave with the other
//!   stream's write between them — log cosmetics only; per-stream byte
//!   order and content are always preserved.
//! - `start()` while already running is an error; `exited_unexpectedly` is
//!   intentionally NOT reset by `start()` (consumed-once belongs to the
//!   reader), while `stop_flag` IS reset so a fresh cycle starts clean.
//! - The log header (timestamp + command) is written BEFORE the spawn
//!   attempt, so failed spawns are always diagnosable.

use std::fs::{self, OpenOptions};
use std::io::{Read, Write};
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::error::Result;

/// Poll interval of the child-waiter thread.
const WAITER_POLL_MS: u64 = 50;
/// Delay between `wait_for_port` attempts (contract: 300 ms).
const PORT_STEP_MS: u64 = 300;
/// Log file created under `log_dir` (contract).
const LOG_FILE: &str = "xray.log";

/// Poison-tolerant lock: no panics in non-test code. A poisoned mutex here
/// only means another thread panicked mid-IO — the guarded data stays valid.
fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Owns and supervises the `xray` core child process.
#[derive(Debug)]
pub struct CoreProc {
    bin: PathBuf,
    cfg_path: PathBuf,
    log_dir: PathBuf,
    /// The live child if any; `None` once stopped or exited (reaped).
    child: Arc<Mutex<Option<Child>>>,
    /// JoinHandle of the waiter thread; joined on stop()/next start().
    waiter: Mutex<Option<JoinHandle<()>>>,
    /// Set by `stop()` so the waiter treats the exit as intentional.
    stop_flag: Arc<AtomicBool>,
    /// Consumed-once (swap) flag: child died without a manual stop.
    exited_unexpectedly: Arc<AtomicBool>,
    /// Kill-on-close job object owning the current child (Windows only;
    /// dropped/replaced together with the child cycle).
    #[cfg(windows)]
    job: Mutex<Option<JobObjectHandle>>,
}

impl CoreProc {
    /// Creates a supervisor handle. All path arguments accept anything that
    /// converts into a `PathBuf` (`&str`, `String`, `&Path`, `PathBuf`).
    pub fn new(
        bin: impl Into<PathBuf>,
        cfg_path: impl Into<PathBuf>,
        log_dir: impl Into<PathBuf>,
    ) -> Self {
        Self {
            bin: bin.into(),
            cfg_path: cfg_path.into(),
            log_dir: log_dir.into(),
            child: Arc::new(Mutex::new(None)),
            waiter: Mutex::new(None),
            stop_flag: Arc::new(AtomicBool::new(false)),
            exited_unexpectedly: Arc::new(AtomicBool::new(false)),
            #[cfg(windows)]
            job: Mutex::new(None),
        }
    }

    /// Spawns `xray run -c <cfg>`. Creates `log_dir` and writes a header
    /// line (timestamp + command) to `<log_dir>/xray.log` first, so failed
    /// spawns are diagnosable; spawn errors mention the binary path.
    /// Returns an error if a child is already running.
    pub fn start(&self) -> Result<()> {
        // Contract check FIRST (S2-REV-C P0-1): while a child is alive its
        // waiter never exits, so joining before this check blocked
        // indefinitely (and then silently double-started).
        if lock(&self.child).is_some() {
            return Err(crate::err!("core already running: {}", self.bin.display()));
        }
        // Join a leftover waiter from the previous cycle: the child slot is
        // empty, so that waiter has observed the death (or is between its
        // final poll and thread-exit) — the join is instant. Prevents leaks.
        // Hardening (S2-REV-C round-2 P1): join only FINISHED handles. A
        // still-live waiter here means another caller is mid-cycle
        // (unreachable via Supervisor: op_lock serializes all call sites) —
        // waiter_loop self-terminates (empty slot / stop flag), so
        // detaching instead of blocking is always safe.
        if let Some(h) = lock(&self.waiter).take() {
            if h.is_finished() {
                let _ = h.join();
            }
        }

        let mut slot = lock(&self.child);
        if slot.is_some() {
            // Unreachable given the first check (nothing else spawns), but a
            // cheap re-check under the slot lock costs nothing.
            return Err(crate::err!("core already running: {}", self.bin.display()));
        }

        // 1. log dir + header (must exist even if the spawn then fails).
        fs::create_dir_all(&self.log_dir)
            .map_err(|e| crate::err!("cannot create log dir {}: {}", self.log_dir.display(), e))?;
        let log_path = self.log_dir.join(LOG_FILE);
        // The ONE append handle for the whole cycle: the spawn header and
        // both output pumps go through it, so every append is exclusive
        // (S2-REV-C P2-4). With separate handles, a concurrent stdout and
        // stderr write_all could split/interleave lines.
        let shared_log = open_shared_log(&log_path)?;
        {
            let ts = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0);
            let mut log = lock(&shared_log);
            writeln!(
                &mut *log,
                "[ts {ts}] spawn: {} run -c {}",
                self.bin.display(),
                self.cfg_path.display()
            )
            .map_err(|e| crate::err!("cannot write log header: {}", e))?;
            let _ = log.flush();
        }

        // 2. spawn (fresh cycle: clear the manual-stop flag first).
        self.stop_flag.store(false, Ordering::SeqCst);
        let mut cmd = Command::new(&self.bin);
        cmd.arg("run")
            .arg("-c")
            .arg(&self.cfg_path)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            // CREATE_NO_WINDOW: the core runs headless, no console flash.
            cmd.creation_flags(0x0800_0000);
        }
        let mut child = cmd
            .spawn()
            .map_err(|e| crate::err!("failed to spawn core {}: {}", self.bin.display(), e))?;

        // 2.5 Windows: put the child in a kill-on-close job so it cannot
        //     outlive this process (2026-11-17 audit REV-C#2). CREATE_NO_WINDOW
        //     detaches the core from our console, so Ctrl+C (process death)
        //     would otherwise orphan xray.exe on the SOCKS port forever —
        //     which then feeds the foreign-listener false-Connected bug.
        //     Failure is degraded, not fatal: stop() still works; only the
        //     crash/Ctrl+C orphan protection is lost for this run.
        #[cfg(windows)]
        {
            // Drop any job from a previous cycle (closing the handle is
            // safe: the slot checks above guarantee its child is gone).
            *lock(&self.job) = None;
            match make_kill_on_close_job(&child) {
                Ok(job) => *lock(&self.job) = Some(job),
                Err(e) => {
                    let mut log = lock(&shared_log);
                    let _ = writeln!(&mut *log, "[warn] kill-on-close job not established: {e}");
                }
            }
        }

        // 3. pump piped output into the log (EOF-terminated threads).
        let stdout = match child.stdout.take() {
            Some(s) => s,
            None => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(crate::err!("core spawned without stdout pipe"));
            }
        };
        let stderr = match child.stderr.take() {
            Some(s) => s,
            None => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(crate::err!("core spawned without stderr pipe"));
            }
        };
        pump_to_log(stdout, Arc::clone(&shared_log));
        pump_to_log(stderr, shared_log);

        // 4. publish the child, then start the waiter thread.
        *slot = Some(child);
        drop(slot);
        let handle = thread::spawn({
            let slot = Arc::clone(&self.child);
            let stop = Arc::clone(&self.stop_flag);
            let exited = Arc::clone(&self.exited_unexpectedly);
            move || waiter_loop(slot, stop, exited)
        });
        *lock(&self.waiter) = Some(handle);
        Ok(())
    }

    /// Kills + reaps the child and marks the stop as manual. Safe when not
    /// running and idempotent.
    pub fn stop(&self) {
        // Mark manual FIRST: any exit observed from now on is intentional.
        self.stop_flag.store(true, Ordering::SeqCst);
        let child = lock(&self.child).take();
        if let Some(mut c) = child {
            let _ = c.kill();
            let _ = c.wait();
        }
        // Close the kill-on-close job (its only member is dead anyway).
        #[cfg(windows)]
        {
            *lock(&self.job) = None;
        }
        // The waiter sees the empty slot (or the stop flag) and exits.
        let handle = lock(&self.waiter).take();
        if let Some(h) = handle {
            let _ = h.join();
        }
    }

    /// True while a spawned child has neither been stopped nor reaped.
    pub fn running(&self) -> bool {
        lock(&self.child).is_some()
    }

    /// Direct liveness question to OUR child, independent of the 50 ms
    /// waiter poll: a dead child is reaped on the spot (the waiter then
    /// exits without setting `exited_unexpectedly`, and `running()` flips
    /// false, which the supervisor's tick treats as a death). `false` when
    /// never started, already stopped or already exited. Used right after
    /// `wait_for_port`/`socks_probe` success to prove the port was answered
    /// by OUR core and not by a foreign process (2026-11-17 audit REV-C#1).
    pub fn child_alive(&self) -> bool {
        let mut slot = lock(&self.child);
        match slot.as_mut() {
            None => false,
            Some(c) => match c.try_wait() {
                Ok(None) => true,
                // Exited (or broken handle): reap + clear, then report dead.
                Ok(Some(_)) | Err(_) => {
                    *slot = None;
                    false
                }
            },
        }
    }

    /// Consumed-once check: did the child die without a manual stop?
    /// Returns the previous value and resets to `false`.
    pub fn exited_unexpectedly(&self) -> bool {
        self.exited_unexpectedly.swap(false, Ordering::SeqCst)
    }

    /// Loops `TcpStream::connect_timeout` (≤300 ms per attempt, 300 ms
    /// sleeps) until `addr` accepts a connection or `timeout` elapses.
    /// `Ok(())` on the first successful connect.
    pub fn wait_for_port(addr: &str, timeout: Duration) -> Result<()> {
        let target: SocketAddr = addr
            .parse()
            .map_err(|e| crate::err!("invalid address '{}': {}", addr, e))?;
        let deadline = Instant::now()
            .checked_add(timeout)
            .ok_or_else(|| crate::err!("wait_for_port: timeout overflow"))?;
        let step = Duration::from_millis(PORT_STEP_MS);
        let mut last: Option<std::io::Error> = None;
        loop {
            let now = Instant::now();
            if now >= deadline {
                return Err(crate::err!(
                    "{} not reachable within {} ms (last error: {})",
                    addr,
                    timeout.as_millis(),
                    last.map(|e| e.to_string())
                        .unwrap_or_else(|| "none".to_string())
                ));
            }
            match TcpStream::connect_timeout(&target, step.min(deadline - now)) {
                Ok(_) => return Ok(()),
                Err(e) => last = Some(e),
            }
            let after = Instant::now();
            if after < deadline {
                thread::sleep(step.min(deadline - after));
            }
        }
    }

    /// Hand-rolled SOCKS5 client probe (pure std, no deps): greeting
    /// `05 01 00` → expect `05 00`; CONNECT `05 01 00 03 len host port` →
    /// expect reply version 05 and status 00 (errors name the status code
    /// otherwise); drains BND.ADDR/BND.PORT per ATYP. Read/write timeouts
    /// are set on the socket, so nothing blocks forever.
    pub fn socks_probe(proxy_addr: &str, host: &str, port: u16, timeout: Duration) -> Result<()> {
        let target: SocketAddr = proxy_addr
            .parse()
            .map_err(|e| crate::err!("invalid proxy address '{}': {}", proxy_addr, e))?;
        // Total deadline (S2-REV-C P1-1): per-read timeouts alone let a
        // byte-dripping proxy keep every individual read just inside its
        // window and stall the probe forever. The budget is re-armed on the
        // socket before every read below.
        let deadline = Instant::now()
            .checked_add(timeout)
            .ok_or_else(|| crate::err!("socks5: timeout {timeout:?} is too large"))?;
        let mut s = TcpStream::connect_timeout(&target, timeout)
            .map_err(|e| crate::err!("socks5: cannot reach proxy {}: {}", proxy_addr, e))?;
        refresh_socket_budget(&mut s, deadline)?;

        // Greeting: offer no-auth (00) only.
        s.write_all(&[0x05, 0x01, 0x00])
            .map_err(|e| crate::err!("socks5: send greeting: {}", e))?;
        let mut g = [0u8; 2];
        socks_read_exact(&mut s, &mut g, deadline)?;
        if g[0] != 0x05 || g[1] != 0x00 {
            return Err(crate::err!(
                "socks5: greeting refused (ver 0x{:02x}, method 0x{:02x})",
                g[0],
                g[1]
            ));
        }

        // CONNECT with the ATYP matching the host literal
        // (S2-REV-C P2-7; see build_connect_request).
        let req = build_connect_request(host, port)?;
        refresh_socket_budget(&mut s, deadline)?; // write budget for CONNECT
        s.write_all(&req)
            .map_err(|e| crate::err!("socks5: send CONNECT: {}", e))?;

        // Reply head: VER, REP, RSV, ATYP.
        let mut head = [0u8; 4];
        socks_read_exact(&mut s, &mut head, deadline)?;
        if head[0] != 0x05 {
            return Err(crate::err!("socks5: bad reply version 0x{:02x}", head[0]));
        }
        if head[1] != 0x00 {
            return Err(crate::err!(
                "socks5: connect refused by proxy (status 0x{:02x})",
                head[1]
            ));
        }
        // Drain BND.ADDR + BND.PORT per ATYP.
        match head[3] {
            0x01 => {
                let mut b = [0u8; 6];
                socks_read_exact(&mut s, &mut b, deadline)?;
            }
            0x03 => {
                let mut l = [0u8; 1];
                socks_read_exact(&mut s, &mut l, deadline)?;
                let mut b = vec![0u8; l[0] as usize + 2];
                socks_read_exact(&mut s, &mut b, deadline)?;
            }
            0x04 => {
                let mut b = [0u8; 18];
                socks_read_exact(&mut s, &mut b, deadline)?;
            }
            a => return Err(crate::err!("socks5: unknown ATYP 0x{:02x}", a)),
        }
        Ok(())
    }
}

/// Build the SOCKS5 CONNECT request for `host`:`port` (pure, byte-exact —
/// unit-tested per ATYP): `05 01 00` + ATYP section + port (big-endian).
/// ATYP 0x01 + 4 address bytes for an IPv4 literal, ATYP 0x04 + 16 bytes
/// for an IPv6 literal (a bare literal — `parse_probe_target` unwraps the
/// `[...]` form), ATYP 0x03 + one-byte length + domain otherwise
/// (S2-REV-C P2-7 — the request previously ALWAYS used ATYP 03, which is
/// wrong for IP literals and cannot carry an IPv6 address at all).
fn build_connect_request(host: &str, port: u16) -> Result<Vec<u8>> {
    let mut req = Vec::with_capacity(22);
    if let Ok(v4) = host.parse::<Ipv4Addr>() {
        req.extend_from_slice(&[0x05, 0x01, 0x00, 0x01]);
        req.extend_from_slice(&v4.octets());
    } else if let Ok(v6) = host.parse::<Ipv6Addr>() {
        req.extend_from_slice(&[0x05, 0x01, 0x00, 0x04]);
        req.extend_from_slice(&v6.octets());
    } else {
        let hb = host.as_bytes();
        if hb.len() > 255 {
            return Err(crate::err!("socks5: host too long ({} bytes)", hb.len()));
        }
        req.extend_from_slice(&[0x05, 0x01, 0x00, 0x03, hb.len() as u8]);
        req.extend_from_slice(hb);
    }
    req.extend_from_slice(&port.to_be_bytes());
    Ok(req)
}

/// Waiter thread body: watches the child and flips the consumed-once flag
/// when it dies without a manual stop. Exits when the child slot is empty
/// (stop() took it / we reaped it) or the stop flag is set (stop() in
/// flight); joined by stop() and by the next start() — no leaks.
fn waiter_loop(slot: Arc<Mutex<Option<Child>>>, stop: Arc<AtomicBool>, exited: Arc<AtomicBool>) {
    let mut died = false;
    loop {
        let done = {
            let mut g = lock(&slot);
            match g.as_mut() {
                // stop() took the child; it owns kill+reap now.
                None => true,
                Some(c) => match c.try_wait() {
                    // Exited on its own: try_wait reaps; clear the slot so
                    // running() flips false.
                    Ok(Some(_)) => {
                        *g = None;
                        died = true;
                        true
                    }
                    Ok(None) => false,
                    // Broken handle: treat as an exit we did not cause.
                    Err(_) => {
                        *g = None;
                        died = true;
                        true
                    }
                },
            }
        };
        if done || stop.load(Ordering::SeqCst) {
            break;
        }
        thread::sleep(Duration::from_millis(WAITER_POLL_MS));
    }
    if died && !stop.load(Ordering::SeqCst) {
        exited.store(true, Ordering::SeqCst);
    }
}

/// One append-mode log handle shared by the spawn header and BOTH output
/// pumps (S2-REV-C P2-4): every append locks the mutex, giving per-write
/// exclusivity — one pump's write_all can never split mid-write into
/// another's (the pre-S5 two-handle bug). Logical lines spanning two pipe
/// reads can still interleave between writes — log cosmetics only; all
/// bytes and per-stream order are preserved.
///
/// (Doc softened per S5-REV-C P2-5; the mutex exists so one handle's write
/// is never torn by a concurrent write the way two independent handles could.
type SharedLog = Arc<Mutex<fs::File>>;

/// Open the log in append mode and wrap it as the cycle-wide shared
/// handle (see [`SharedLog`]).
fn open_shared_log(log_path: &Path) -> Result<SharedLog> {
    let file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(log_path)
        .map_err(|e| crate::err!("cannot open log {}: {}", log_path.display(), e))?;
    Ok(Arc::new(Mutex::new(file)))
}

/// Pump body (synchronous, testable): append everything readable from
/// `pipe` to the SHARED log handle until EOF (which follows child death +
/// reap). Each chunk is written while holding the mutex, i.e. each write
/// is exclusive. Unusable-log behavior is unchanged since S2: a failed
/// write silently drops that chunk and the pump keeps draining — the pump
/// never panics, never errors the process, and never blocks the other
/// pump.
fn pump_pipe_to_log<R: Read>(mut pipe: R, log: &SharedLog) {
    let mut buf = [0u8; 4096];
    loop {
        match pipe.read(&mut buf) {
            Ok(0) | Err(_) => break,
            Ok(n) => {
                let mut log = lock(log);
                let _ = log.write_all(&buf[..n]);
            }
        }
    }
}

/// Detached pump thread for one child pipe (stdout or stderr): runs
/// [`pump_pipe_to_log`] until pipe EOF. The shared handle is opened ONCE
/// per cycle by `start()` — if that open fails, `start()` errors before
/// any pump exists, preserving the documented
/// silent-drop-on-open-failure semantics (the child's output is dropped
/// rather than the process failing; the pre-S5 header write already
/// required the same open). With the single shared handle there is no
/// second per-pump open left to fail.
fn pump_to_log<R: Read + Send + 'static>(pipe: R, log: SharedLog) {
    thread::spawn(move || pump_pipe_to_log(pipe, &log));
}

/// Re-arm the socket read/write timeouts to the remaining probe budget.
/// Returns `Err` once the total deadline has passed (S2-REV-C P1-1).
fn refresh_socket_budget(s: &mut TcpStream, deadline: Instant) -> Result<()> {
    let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
        return Err(crate::err!(
            "socks5: probe timed out (total budget exhausted)"
        ));
    };
    if remaining.is_zero() {
        return Err(crate::err!(
            "socks5: probe timed out (total budget exhausted)"
        ));
    }
    s.set_read_timeout(Some(remaining))
        .map_err(|e| crate::err!("socks5: set_read_timeout: {}", e))?;
    s.set_write_timeout(Some(remaining))
        .map_err(|e| crate::err!("socks5: set_write_timeout: {}", e))?;
    Ok(())
}

/// read_exact with SOCKS5 context AND a total deadline (S2-REV-C P1-1):
/// the socket timeout is re-armed to the remaining budget before EVERY
/// underlying read. Per-read timeouts alone never expire while each byte
/// arrives inside the current window — a byte-dripping proxy could
/// otherwise stretch one logical read (and the whole probe) indefinitely.
fn socks_read_exact(s: &mut TcpStream, buf: &mut [u8], deadline: Instant) -> Result<()> {
    let mut filled = 0usize;
    while filled < buf.len() {
        refresh_socket_budget(s, deadline)?;
        match s.read(&mut buf[filled..]) {
            Ok(0) => {
                return Err(crate::err!(
                    "socks5: short read ({} bytes): connection closed",
                    buf.len()
                ));
            }
            Ok(n) => filled += n,
            Err(e) => {
                return Err(crate::err!(
                    "socks5: short read ({} bytes): {}",
                    buf.len(),
                    e
                ));
            }
        }
    }
    Ok(())
}

// ---- Windows: kill-on-close job object (2026-11-17 audit REV-C#2) --------

/// Owned HANDLE wrapper: dropping it closes the job handle, which (with
/// JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE) makes the kernel kill every process
/// still inside the job — the core cannot outlive this process.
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
        // SAFETY: the handle was created by CreateJobObjectW in
        // make_kill_on_close_job and is only ever closed here.
        unsafe { windows_sys::Win32::Foundation::CloseHandle(self.0) };
    }
}

/// Create an unnamed job object marked kill-on-close and put `child` into
/// it. The handle is NOT inheritable (NULL security attributes), so the
/// child cannot accidentally keep the job alive itself.
#[cfg(windows)]
fn make_kill_on_close_job(child: &Child) -> Result<JobObjectHandle> {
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
        return Err(crate::err!(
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
        return Err(crate::err!("SetInformationJobObject failed: {e}"));
    }
    // SAFETY: `job` is a valid job handle; the child raw handle is a valid
    // process handle owned by `Child` (valid for the lifetime of the call).
    if unsafe { AssignProcessToJobObject(job, child.as_raw_handle()) } == 0 {
        let e = std::io::Error::last_os_error();
        // SAFETY: as above.
        unsafe { CloseHandle(job) };
        return Err(crate::err!("AssignProcessToJobObject failed: {e}"));
    }
    Ok(JobObjectHandle(job))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;
    use std::sync::atomic::AtomicUsize;

    /// Unique tag for temp paths (pid + counter): keeps parallel tests apart.
    fn unique_tag() -> String {
        static SEQ: AtomicUsize = AtomicUsize::new(0);
        format!(
            "mt-a1-{}-{}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::SeqCst)
        )
    }

    /// Grab an ephemeral loopback port and release it (the port is then dead).
    fn free_loopback_port() -> u16 {
        let l = TcpListener::bind("127.0.0.1:0").expect("bind 127.0.0.1:0");
        let port = l.local_addr().expect("local_addr").port();
        drop(l);
        port
    }

    /// Minimal SOCKS5 stub server: validates the probe's wire format and
    /// answers with `status` in the final reply (0x00 = success).
    /// Defense-in-depth (S2-REV-B P2-3): the accept is NONBLOCKING with a
    /// 10 s cap, so a probe that never connects can never hang the join.
    fn stub_socks(listener: TcpListener, status: u8) -> JoinHandle<()> {
        listener
            .set_nonblocking(true)
            .expect("stub: listener nonblocking");
        thread::spawn(move || {
            let mut sock = None;
            let give_up = Instant::now() + Duration::from_secs(10);
            while sock.is_none() && Instant::now() < give_up {
                match listener.accept() {
                    Ok((s, _)) => sock = Some(s),
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(10));
                    }
                    Err(_) => return,
                }
            }
            let Some(mut s) = sock else { return }; // probe never came
                                                    // Winsock does not DOCUMENT whether accept()ed sockets inherit
                                                    // the listener's NONBLOCKING mode (S2-REV-B round-2 P1); force
                                                    // blocking explicitly so read_exact on the windows-latest CI
                                                    // leg can never WouldBlock-race the probe's greeting.
            let _ = s.set_nonblocking(false);
            let _ = s.set_read_timeout(Some(Duration::from_secs(5)));
            let mut g = [0u8; 3];
            s.read_exact(&mut g).expect("stub: read greeting");
            assert_eq!(g, [0x05, 0x01, 0x00], "stub: unexpected greeting");
            s.write_all(&[0x05, 0x00]).expect("stub: reply greeting");
            let mut head = [0u8; 4];
            s.read_exact(&mut head).expect("stub: read request head");
            assert_eq!(head[0], 0x05, "stub: bad request version");
            assert_eq!(head[3], 0x03, "stub: probe must use domain ATYP");
            let mut l = [0u8; 1];
            s.read_exact(&mut l).expect("stub: read host length");
            let mut hb = vec![0u8; l[0] as usize];
            s.read_exact(&mut hb).expect("stub: read host");
            let mut p = [0u8; 2];
            s.read_exact(&mut p).expect("stub: read port");
            // VER REP RSV ATYP(01) + BND.ADDR(4) + BND.PORT(2)
            s.write_all(&[0x05, status, 0x00, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00])
                .expect("stub: send reply");
            let _ = s.flush();
        })
    }

    /// (a) probe success against an in-test stub server.
    #[test]
    fn socks_probe_success() {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let addr = listener.local_addr().expect("addr").to_string();
        let stub = stub_socks(listener, 0x00);
        CoreProc::socks_probe(&addr, "example.com", 443, Duration::from_secs(3))
            .expect("probe should succeed against the stub");
        stub.join().expect("stub thread");
    }

    /// (b) refusal (reply status 0x05) → Err naming the status.
    #[test]
    fn socks_probe_refusal_names_status() {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let addr = listener.local_addr().expect("addr").to_string();
        let stub = stub_socks(listener, 0x05);
        match CoreProc::socks_probe(&addr, "example.com", 443, Duration::from_secs(3)) {
            Ok(()) => panic!("probe must fail on refusal status 0x05"),
            Err(e) => assert!(e.0.contains("0x05"), "error must name the status: {}", e.0),
        }
        stub.join().expect("stub thread");
    }

    /// (b2) start() while a child is running must Err promptly, never join
    /// the live waiter (S2-REV-C P0-1 — used to hang, then double-start).
    #[test]
    #[cfg(unix)]
    fn start_while_running_errors_promptly() {
        let dir = std::env::temp_dir().join(unique_tag() + "-start-twice");
        fs::create_dir_all(&dir).expect("mkdir");
        let fake = dir.join("slow.sh");
        fs::write(&fake, "#!/bin/sh\nexec sleep 30\n").expect("write fake");
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&fake, fs::Permissions::from_mode(0o755)).expect("chmod");
        let cp = CoreProc::new(fake, dir.join("cfg.json"), dir.join("logs"));
        cp.start().expect("first start");
        let t0 = Instant::now();
        let err = cp.start().expect_err("second start must error");
        assert!(
            t0.elapsed() < Duration::from_secs(1),
            "second start blocked for {:?}",
            t0.elapsed()
        );
        assert!(err.0.contains("already running"), "{}", err.0);
        cp.stop();
        let _ = fs::remove_dir_all(&dir);
    }

    /// (b3) total deadline (S2-REV-C P1-1): a proxy that drips VALID SOCKS5
    /// reply bytes slowly (80 ms apart) defeats per-read timeouts forever —
    /// every read completes just inside its window. Only the probe's total
    /// budget ends it: the fixed code dies at ~500 ms (mid-drain); without
    /// the deadline the probe would return Ok at ~880 ms and this test fails
    /// on expect_err.
    #[test]
    #[cfg(unix)]
    fn socks_probe_total_deadline_bounds_byte_dripping_proxy() {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let addr = listener.local_addr().expect("addr").to_string();
        thread::spawn(move || {
            if let Ok((mut s, _)) = listener.accept() {
                // Valid replies, one byte every 80 ms: greeting [05 00],
                // head [05 00 00 01], BND.ADDR/BND.PORT [00 ×6], then hold.
                for byte in [0x05u8, 0x00, 0x05, 0x00, 0x00, 0x01, 0, 0, 0, 0, 0, 0] {
                    if s.write_all(&[byte]).is_err() {
                        break;
                    }
                    thread::sleep(Duration::from_millis(80));
                }
                // Hold the socket open: the probe must die at its budget.
                thread::sleep(Duration::from_secs(5));
            }
        });
        let t0 = Instant::now();
        let err = CoreProc::socks_probe(&addr, "example.com", 443, Duration::from_millis(500))
            .expect_err("the drip server must hit the total deadline");
        assert!(
            t0.elapsed() >= Duration::from_millis(350),
            // E68 R5: keep the probe error text in the failure output so a
            // recurrence is diagnosable (the historical flake signature was
            // elapsed-only). Assertion strength is unchanged.
            "probe ran {:?} — failed before the budget: {}",
            t0.elapsed(),
            err.0
        );
        assert!(
            t0.elapsed() < Duration::from_millis(1500),
            "probe ran {:?} — budget not enforced as expected (loaded-runner \
             tolerance: 2026-11-17, the 900 ms bound flaked on a shared \
             ubuntu runner at ~1 s of pure scheduling noise; the real \
             discrimination is err-vs-success plus the >= 350 ms bound)",
            t0.elapsed()
        );
        assert!(err.0.contains("socks5"), "{}", err.0);
    }

    /// (c) probe against a dead port → Err quickly (timeout math works).
    #[test]
    fn socks_probe_dead_port_fails_fast() {
        let addr = format!("127.0.0.1:{}", free_loopback_port());
        let t0 = Instant::now();
        let res = CoreProc::socks_probe(&addr, "example.com", 443, Duration::from_secs(2));
        assert!(res.is_err(), "dead proxy port must fail");
        assert!(
            t0.elapsed() < Duration::from_secs(5),
            "must fail fast, took {:?}",
            t0.elapsed()
        );
    }

    /// (d) wait_for_port: Ok against a live listener; Err against a closed
    /// port with a 500 ms timeout.
    #[test]
    fn wait_for_port_ok_then_closed_timeout() {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let open = listener.local_addr().expect("addr").to_string();
        CoreProc::wait_for_port(&open, Duration::from_secs(3))
            .expect("live listener must be reachable");

        let closed = format!("127.0.0.1:{}", free_loopback_port());
        let t0 = Instant::now();
        assert!(
            CoreProc::wait_for_port(&closed, Duration::from_millis(500)).is_err(),
            "closed port must time out"
        );
        assert!(
            t0.elapsed() < Duration::from_secs(5),
            "timeout must be respected, took {:?}",
            t0.elapsed()
        );
    }

    /// (e) spawn failure: start() errs mentioning the bin, and log_dir (plus
    /// the header line) is created first.
    #[test]
    fn start_failure_creates_log_dir_and_logs_command() {
        let tag = unique_tag();
        let tmp = std::env::temp_dir();
        let bin = tmp.join(format!("no-such-dir-{tag}")).join("xray-core");
        let cfg = tmp.join(format!("cfg-{tag}.json"));
        let log_dir = tmp.join(format!("logs-{tag}"));

        let cp = CoreProc::new(&bin, &cfg, &log_dir);
        assert!(!cp.running());
        assert!(!cp.exited_unexpectedly());

        let msg = match cp.start() {
            Ok(()) => panic!("spawn of a missing binary must fail"),
            Err(e) => e.0,
        };
        assert!(
            msg.contains("xray-core"),
            "error must mention the bin: {msg}"
        );
        assert!(log_dir.is_dir(), "start() must create log_dir first");
        let log = fs::read_to_string(log_dir.join("xray.log")).expect("log file");
        assert!(
            log.contains("run -c"),
            "header must record the command: {log}"
        );
        let _ = fs::remove_dir_all(&log_dir); // best-effort cleanup
    }

    /// (a2) CONNECT request bytes per ATYP (pure; S2-REV-C P2-7): IPv4 →
    /// 0x01 + 4 octets, IPv6 → 0x04 + 16 octets, domain → 0x03 + length
    /// prefix (unchanged shape), port big-endian; oversize domains error.
    #[test]
    fn connect_request_bytes_per_atyp() {
        // IPv4 literal → ATYP 01 + 4 address bytes.
        assert_eq!(
            build_connect_request("127.0.0.1", 1080).unwrap(),
            vec![0x05, 0x01, 0x00, 0x01, 127, 0, 0, 1, 0x04, 0x38]
        );
        // IPv6 literals (bare, i.e. already unwrapped from "[...]") →
        // ATYP 04 + 16 address bytes.
        let r = build_connect_request("::1", 443).unwrap();
        assert_eq!(
            r,
            vec![
                0x05, 0x01, 0x00, 0x04, // VER CMD RSV ATYP
                0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, // ::1
                0x01, 0xBB, // port 443
            ]
        );
        assert_eq!(
            build_connect_request("2001:db8::1", 80).unwrap(),
            vec![
                0x05, 0x01, 0x00, 0x04, 0x20, 0x01, 0x0d, 0xb8, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1,
                0x00, 0x50,
            ]
        );
        // Domain → ATYP 03 + one-byte length + bytes (unchanged shape).
        let mut want = vec![0x05, 0x01, 0x00, 0x03, 11];
        want.extend_from_slice(b"example.com");
        want.extend_from_slice(&80u16.to_be_bytes());
        assert_eq!(build_connect_request("example.com", 80).unwrap(), want);
        // The length prefix is one byte: oversize domains are rejected.
        let long = "a".repeat(256);
        assert!(build_connect_request(&long, 80).is_err());
        // 255 bytes is still fine.
        let edge = "a".repeat(255);
        assert!(build_connect_request(&edge, 80).is_ok());
    }

    /// Captured CONNECT request seen by a stub: ATYP + address bytes + port.
    #[derive(Debug, PartialEq)]
    struct CapturedConnect {
        atyp: u8,
        addr: Vec<u8>,
        port: u16,
    }

    /// SOCKS5 stub that records the probe's CONNECT request (any ATYP) and
    /// answers success. Same nonblocking-accept + deadline pattern as
    /// `stub_socks`, so a probe that never connects can never hang the
    /// join; a capture that never happened surfaces as `None` in the test.
    fn stub_socks_capture(
        listener: TcpListener,
    ) -> (JoinHandle<()>, Arc<Mutex<Option<CapturedConnect>>>) {
        listener
            .set_nonblocking(true)
            .expect("stub: listener nonblocking");
        let captured = Arc::new(Mutex::new(None));
        let sink = Arc::clone(&captured);
        let handle = thread::spawn(move || {
            let mut sock = None;
            let give_up = Instant::now() + Duration::from_secs(10);
            while sock.is_none() && Instant::now() < give_up {
                match listener.accept() {
                    Ok((s, _)) => sock = Some(s),
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(10));
                    }
                    Err(_) => return,
                }
            }
            let Some(mut s) = sock else { return };
            // Force blocking explicitly (see stub_socks note on Winsock).
            let _ = s.set_nonblocking(false);
            let _ = s.set_read_timeout(Some(Duration::from_secs(5)));
            let mut g = [0u8; 3];
            if s.read_exact(&mut g).is_err() {
                return;
            }
            if s.write_all(&[0x05, 0x00]).is_err() {
                return;
            }
            let mut head = [0u8; 4];
            if s.read_exact(&mut head).is_err() {
                return;
            }
            let addr = match head[3] {
                0x01 => {
                    let mut b = [0u8; 4];
                    if s.read_exact(&mut b).is_err() {
                        return;
                    }
                    b.to_vec()
                }
                0x03 => {
                    let mut l = [0u8; 1];
                    if s.read_exact(&mut l).is_err() {
                        return;
                    }
                    let mut b = vec![0u8; l[0] as usize];
                    if s.read_exact(&mut b).is_err() {
                        return;
                    }
                    b
                }
                0x04 => {
                    let mut b = [0u8; 16];
                    if s.read_exact(&mut b).is_err() {
                        return;
                    }
                    b.to_vec()
                }
                _ => return,
            };
            let mut p = [0u8; 2];
            if s.read_exact(&mut p).is_err() {
                return;
            }
            *lock(&sink) = Some(CapturedConnect {
                atyp: head[3],
                addr,
                port: u16::from_be_bytes(p),
            });
            // VER REP RSV ATYP(01) + BND.ADDR(4) + BND.PORT(2)
            let _ = s.write_all(&[0x05, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00]);
            let _ = s.flush();
        });
        (handle, captured)
    }

    /// (a3) Wire-level ATYP selection (S2-REV-C P2-7): the probe must send
    /// ATYP 01 for an IPv4 literal, 04 for an IPv6 literal, and 03 for a
    /// domain — verified end-to-end against a capturing stub (the request
    /// bytes match `build_connect_request`).
    #[test]
    fn socks_probe_sends_atyp_matching_host_kind() {
        let cases: [(&str, u8, Vec<u8>); 4] = [
            ("127.0.0.1", 0x01, vec![127, 0, 0, 1]),
            (
                "::1",
                0x04,
                vec![0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1],
            ),
            (
                "2001:db8::1",
                0x04,
                vec![0x20, 0x01, 0x0d, 0xb8, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1],
            ),
            ("example.com", 0x03, b"example.com".to_vec()),
        ];
        for (host, want_atyp, want_addr) in cases {
            let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
            let addr = listener.local_addr().expect("addr").to_string();
            let (stub, captured) = stub_socks_capture(listener);
            CoreProc::socks_probe(&addr, host, 443, Duration::from_secs(3))
                .unwrap_or_else(|e| panic!("probe against stub ({host}): {e}"));
            stub.join().expect("stub thread");
            let got = lock(&captured)
                .take()
                .unwrap_or_else(|| panic!("stub never captured a CONNECT request for {host}"));
            assert_eq!(got.atyp, want_atyp, "ATYP for {host}: {got:?}");
            assert_eq!(got.addr, want_addr, "address bytes for {host}: {got:?}");
            assert_eq!(got.port, 443, "port for {host}: {got:?}");
        }
    }

    /// Test reader that yields exactly one line per `read()` call, so every
    /// line travels through the shared log handle as its own write — the
    /// exact interleave hazard the single `Arc<Mutex<File>>` removes.
    struct LineReader {
        chunks: Vec<Vec<u8>>,
        next: usize,
    }

    impl Read for LineReader {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            if self.next >= self.chunks.len() {
                return Ok(0); // EOF
            }
            let chunk = &self.chunks[self.next];
            let n = chunk.len().min(buf.len());
            buf[..n].copy_from_slice(&chunk[..n]);
            self.next += 1;
            Ok(n)
        }
    }

    /// (f) Pump interleave (S2-REV-C P2-4): two pumps sharing ONE append
    /// handle write distinct known lines (each line its own write through
    /// the mutex); every line in the resulting log must be one of the
    /// written lines, unsplit, and both pumps must be represented. Threads
    /// are joined directly, so the test is deterministic and fast.
    #[test]
    fn shared_log_handle_keeps_lines_unsplit() {
        let dir = std::env::temp_dir().join(unique_tag() + "-shared-log");
        fs::create_dir_all(&dir).expect("mkdir");
        let path = dir.join(LOG_FILE);
        let handle = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
            .expect("open shared log");
        let shared: SharedLog = Arc::new(Mutex::new(handle));

        const LINES: usize = 50;
        let mk = |prefix: char| -> Vec<Vec<u8>> {
            (0..LINES)
                .map(|i| format!("{prefix}-line-{i:03}\n").into_bytes())
                .collect()
        };
        let expected: std::collections::HashSet<String> = ['A', 'B']
            .iter()
            .flat_map(|p| mk(*p))
            .map(|b| String::from_utf8(b).unwrap().trim_end().to_string())
            .collect();

        let a = LineReader {
            chunks: mk('A'),
            next: 0,
        };
        let b = LineReader {
            chunks: mk('B'),
            next: 0,
        };
        let shared_b = Arc::clone(&shared);
        let t1 = thread::spawn(move || pump_pipe_to_log(a, &shared));
        let t2 = thread::spawn(move || pump_pipe_to_log(b, &shared_b));
        t1.join().expect("pump A");
        t2.join().expect("pump B");

        let body = fs::read_to_string(&path).expect("read log back");
        let lines: Vec<&str> = body.lines().collect();
        assert_eq!(lines.len(), 2 * LINES, "every line must be intact");
        for line in &lines {
            assert!(
                expected.contains(*line),
                "line was split or interleaved: {line:?}"
            );
        }
        assert!(
            lines.iter().any(|l| l.starts_with("A-")),
            "pump A output missing"
        );
        assert!(
            lines.iter().any(|l| l.starts_with("B-")),
            "pump B output missing"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    /// Fake "xray" for the lifecycle tests: ignores its arguments and
    /// either stays alive 120 s or exits immediately (2026-11-17 audit
    /// REV-B: the manual-vs-unexpected semantics previously had no direct
    /// unit test — only indirect coverage via the supervisor rig).
    #[cfg(unix)]
    fn write_stub_core(dir: &std::path::Path, immediate_exit: bool) -> PathBuf {
        let p = dir.join(if immediate_exit {
            "exit-core.sh"
        } else {
            "sleep-core.sh"
        });
        let body = if immediate_exit {
            "#!/bin/sh\nexit 0\n"
        } else {
            "#!/bin/sh\nexec sleep 120\n"
        };
        fs::write(&p, body).expect("write stub core");
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&p, fs::Permissions::from_mode(0o755)).expect("chmod +x");
        p
    }

    /// stop() is a MANUAL stop: child reaped, running() false, and the
    /// unexpected-exit flag never flips. child_alive() agrees (2026-11-17
    /// audit REV-C#1 support).
    #[test]
    #[cfg(unix)]
    fn manual_stop_is_not_an_unexpected_exit() {
        let tag = unique_tag();
        let dir = std::env::temp_dir().join(format!("mt-cp-manual-{tag}"));
        fs::create_dir_all(&dir).unwrap();
        let bin = write_stub_core(&dir, false);

        let cp = CoreProc::new(&bin, dir.join("cfg.json"), dir.join("logs"));
        cp.start().expect("spawn sleep core");
        assert!(cp.running());
        assert!(cp.child_alive(), "live child must report alive");
        assert!(!cp.exited_unexpectedly());

        cp.stop();
        assert!(!cp.running(), "stopped child must be reaped");
        assert!(!cp.child_alive());
        assert!(!cp.exited_unexpectedly(), "manual stop is not unexpected");
        assert!(!cp.exited_unexpectedly(), "flag stays consumed");
        cp.stop(); // idempotent
        let _ = fs::remove_dir_all(&dir);
    }

    /// Self-exit: the waiter flips the consumed-once flag exactly once and
    /// clears the slot; child_alive() observes the death without waiting
    /// for the 50 ms waiter poll.
    #[test]
    #[cfg(unix)]
    fn self_exit_flips_the_consumed_once_flag() {
        let tag = unique_tag();
        let dir = std::env::temp_dir().join(format!("mt-cp-selfexit-{tag}"));
        fs::create_dir_all(&dir).unwrap();
        let bin = write_stub_core(&dir, true);

        let cp = CoreProc::new(&bin, dir.join("cfg.json"), dir.join("logs"));
        cp.start().expect("spawn exit core");
        // The waiter polls every 50 ms; allow a few seconds.
        let deadline = Instant::now() + Duration::from_secs(5);
        while cp.running() && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(20));
        }
        assert!(!cp.running(), "waiter must reap the self-exited child");
        assert!(cp.exited_unexpectedly(), "self-exit must flip the flag");
        assert!(!cp.exited_unexpectedly(), "flag is consumed exactly once");
        assert!(!cp.child_alive());
        let _ = fs::remove_dir_all(&dir);
    }
}
