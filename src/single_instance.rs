//! Single-instance guard (Incident C / H4) — E77 hardened with an OS-backed
//! exclusive lock, keyed per state dir (consistent with the unix flock file
//! and isolated for tests using unique temp dirs; all production entry
//! points share the platform state dir via `acquire_default` and thus
//! conflict, covering GUI/connect/tray).
//!
//! Kilo WARNING (E76): the previous create-new + write-PID + PID-liveness
//! scheme let a concurrent instance observe an empty/partial lock file and
//! delete the live owner's lock, and treated PID liveness as the ownership
//! authority (mis-handling PID reuse / access-denied / partial writes).
//!
//! E77: ownership authority is the OS, via a platform exclusive lock held
//! for the guard lifetime:
//!   - Windows: a named mutex keyed by a hash of the state dir (kernel
//!     object; ownership released and the object cleaned up when the owning
//!     process exits/crashes — crash-safe).
//!   - Unix (Linux/BSD/macOS): an exclusive non-blocking `flock()` on a lock
//!     file in the state dir, held open for the guard lifetime (the kernel
//!     releases it on exit/crash).
//!
//! The lock file is KEPT (never unlinked while it could be owned) to avoid
//! an unlink-while-held race; its contents are irrelevant to ownership. A
//! PID sidecar (`single-instance.owner`) is written for DIAGNOSTICS only
//! after the OS lock is acquired and is NEVER used to decide ownership or
//! to reclaim — unreadable/partial/stale metadata never affects ownership,
//! and no process is killed or signalled by the guard itself.
//!
//! Read-only with respect to other processes: never kills or signals another
//! process; a conflict is refused with a clear message.

use std::path::Path;

/// A held single-instance OS lock. Dropping it releases the OS lock
/// (Windows: release + close the mutex handle; Unix: the held `File` closes,
/// releasing flock). Keep it alive for the process lifetime.
#[derive(Debug)]
pub struct InstanceGuard {
    #[cfg(windows)]
    mutex: windows_sys::Win32::Foundation::HANDLE,
    #[cfg(unix)]
    // Held open solely to keep the flock; dropping (or process exit) closes the
    // fd and releases the lock. Intentionally never read (the lock is the
    // open file description / inode, not file contents) — hence allow(dead_code).
    #[allow(dead_code)]
    file: std::fs::File,
}

impl Drop for InstanceGuard {
    fn drop(&mut self) {
        #[cfg(windows)]
        unsafe {
            use windows_sys::Win32::Foundation::CloseHandle;
            use windows_sys::Win32::System::Threading::ReleaseMutex;
            // Best-effort release; closing the handle also releases ownership
            // if still held. The kernel cleans the named object on last close.
            let _ = ReleaseMutex(self.mutex);
            CloseHandle(self.mutex);
        }
        // unix: the `file` field drops here, closing the fd and releasing
        // flock. The lock FILE is intentionally not unlinked (see docs).
    }
}

/// Acquire the single-instance guard for `state_dir`. Fails (clear,
/// credential-free message) if another live instance holds the OS lock for
/// that state dir; crash-safe (the OS releases the lock on owner exit/crash,
/// so there is no stale lock to reclaim). Does NOT kill or signal another
/// process.
pub fn acquire(state_dir: &Path) -> Result<InstanceGuard, String> {
    std::fs::create_dir_all(state_dir).map_err(|e| {
        format!(
            "single-instance: cannot create state dir {}: {e}",
            state_dir.display()
        )
    })?;
    acquire_impl(state_dir)
}

#[cfg(windows)]
fn dir_tag(state_dir: &Path) -> u64 {
    // FNV-1a over the path string → stable per-state-dir tag for the mutex
    // name (per-state-dir single instance, matching the unix flock file).
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in state_dir.to_string_lossy().as_bytes() {
        h ^= *b as u64;
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

/// E77: classification of a non-blocking WaitForSingleObject result.
/// WAIT_OBJECT_0 and WAIT_ABANDONED both mean THIS caller owns the mutex;
/// WAIT_ABANDONED is the crash-recovery case (prior owner died while holding
/// it, ownership granted to the waiter) and must NOT be treated as failure.
/// WAIT_TIMEOUT is a genuine conflict with a live holder.
#[cfg(windows)]
#[derive(Debug, PartialEq)]
enum WaitOutcome {
    Acquired,
    Conflict,
    Failed(&'static str),
}

#[cfg(windows)]
fn classify_wait(rc: u32) -> WaitOutcome {
    use windows_sys::Win32::Foundation::{WAIT_ABANDONED, WAIT_OBJECT_0, WAIT_TIMEOUT};
    match rc {
        WAIT_OBJECT_0 | WAIT_ABANDONED => WaitOutcome::Acquired,
        WAIT_TIMEOUT => WaitOutcome::Conflict,
        _ => WaitOutcome::Failed("unexpected wait result"),
    }
}

#[cfg(windows)]
fn acquire_impl(state_dir: &Path) -> Result<InstanceGuard, String> {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{CreateMutexW, WaitForSingleObject};
    // Wide, NUL-terminated mutex name keyed by the state dir (per-install,
    // consistent with the unix flock file; isolated for tests using unique
    // temp dirs, while production entry points share the platform state dir
    // via acquire_default and thus conflict).
    let tag = dir_tag(state_dir);
    let mut name = String::from("Local\\MultiTunnel-SingleInstance-");
    name.push_str(&format!("{tag:016x}"));
    name.push('\0');
    let name: Vec<u16> = name.encode_utf16().collect();
    // SAFETY: CreateMutexW with a valid wide name and null security attrs;
    // returns a handle or NULL.
    let handle = unsafe { CreateMutexW(std::ptr::null_mut(), 0, name.as_ptr()) };
    if handle.is_null() {
        return Err("single-instance: could not create the mutex (access denied?)".to_string());
    }
    // Try to take ownership without blocking. With initial-owner = FALSE the
    // mutex is unowned on creation; the first process to wait-and-get
    // WAIT_OBJECT_0 owns it; WAIT_ABANDONED (prior owner crashed) also grants
    // ownership to this caller; the rest get WAIT_TIMEOUT (a real conflict).
    // SAFETY: WaitForSingleObject on a valid mutex handle with 0 timeout.
    match classify_wait(unsafe { WaitForSingleObject(handle, 0) }) {
        WaitOutcome::Acquired => {
            let _ = write_owner_sidecar(state_dir); // diagnostics only; best-effort
            Ok(InstanceGuard { mutex: handle })
        }
        WaitOutcome::Conflict => {
            unsafe { CloseHandle(handle) };
            Err(conflict_message(state_dir))
        }
        WaitOutcome::Failed(why) => {
            unsafe { CloseHandle(handle) };
            Err(format!(
                "single-instance: could not acquire the mutex ({why})"
            ))
        }
    }
}

#[cfg(unix)]
fn acquire_impl(state_dir: &Path) -> Result<InstanceGuard, String> {
    use std::os::unix::io::AsRawFd;
    let lock_path = state_dir.join("single-instance.lock");
    // Lock-file content is irrelevant (ownership is the flock on the inode;
    // diagnostics go to a separate sidecar we never read from this file), so
    // truncate(true) is safe and makes the open options explicit — the flock
    // is unaffected by truncation (it is inode-based, not content-based).
    let file = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(true)
        .open(&lock_path)
        .map_err(|e| {
            format!(
                "single-instance: cannot open lock {}: {e}",
                lock_path.display()
            )
        })?;
    // Exclusive non-blocking flock on the held-open fd. The kernel releases it
    // when the fd closes (process exit/crash) — crash-safe, no stale lock.
    // SAFETY: flock on a valid fd from the opened file with LOCK_EX|LOCK_NB.
    let rc = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
    if rc != 0 {
        let err = std::io::Error::last_os_error();
        drop(file); // close the fd (no lock held)
        return if err.raw_os_error() == Some(libc::EWOULDBLOCK) {
            Err(conflict_message(state_dir))
        } else {
            Err(format!("single-instance: flock failed: {err}"))
        };
    }
    let _ = write_owner_sidecar(state_dir); // diagnostics only; best-effort
    Ok(InstanceGuard { file })
}

/// Best-effort diagnostics sidecar (PID + start). NEVER used for ownership
/// or reclaim; written only after the OS lock is held; failures are ignored
/// (the lock is still valid). On unix the lock file is kept (not unlinked)
/// to avoid an unlink-while-held race; the sidecar is a separate diagnostics
/// file that the next owner overwrites.
fn write_owner_sidecar(state_dir: &Path) -> Result<(), String> {
    let p = state_dir.join("single-instance.owner");
    let pid = std::process::id();
    let started = unix_now();
    std::fs::write(&p, format!("pid {pid}\nstarted {started}\n")).map_err(|e| {
        format!(
            "single-instance: cannot write owner sidecar {}: {e}",
            p.display()
        )
    })
}

fn conflict_message(state_dir: &Path) -> String {
    let sidecar = state_dir.join("single-instance.owner");
    let other = std::fs::read_to_string(&sidecar).ok().and_then(|t| {
        t.lines()
            .find_map(|l| l.strip_prefix("pid ")?.trim().parse::<u32>().ok())
    });
    match other {
        Some(pid) => format!(
            "another MultiTunnel instance is already running (pid {pid}) and owns the proxy \
             ports; refusing to start a second instance (single-instance guard: OS lock held)"
        ),
        None => "another MultiTunnel instance is already running and owns the proxy ports; \
                 refusing to start a second instance (single-instance guard: OS lock held)"
            .to_string(),
    }
}

fn unix_now() -> u64 {
    use std::time::{SystemTime, UNIX_EPOCH};
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Acquire using the platform state directory (the same one `RealService`
/// uses) — for the process entry points that own the proxy ports AND perform
/// configuration/system-proxy mutations. The guard is held for the entry
/// point's lifetime (the process lifetime of gui/connect/tray), so it covers
/// those mutations, not merely listener startup.
pub fn acquire_default() -> Result<InstanceGuard, String> {
    acquire(
        crate::real_service::ServicePaths::from_platform()
            .state_dir
            .as_path(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::{Path, PathBuf};

    fn scratch() -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!("mt-si-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("scratch dir");
        dir
    }

    #[test]
    fn reacquire_after_normal_release() {
        let dir = scratch();
        let g1 = acquire(&dir).expect("first acquire");
        // release (drop) then re-acquire in the same process must succeed:
        // the OS lock is released on drop (crash-safe counterpart).
        drop(g1);
        let g2 = acquire(&dir).expect("re-acquire after release");
        drop(g2);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn garbage_metadata_does_not_block() {
        let dir = scratch();
        // Garbage in the lock file AND sidecar: with no OS lock held, content
        // must be irrelevant (the OS lock is the authority, not metadata).
        std::fs::write(dir.join("single-instance.lock"), "not a pid\n\x00garbage")
            .expect("write garbage lock");
        std::fs::write(dir.join("single-instance.owner"), "pid notanumber\n")
            .expect("write garbage sidecar");
        let g = acquire(&dir).expect("garbage metadata must not block acquisition");
        drop(g);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// E77 Workstream B: N REAL concurrent processes race for the lock;
    /// exactly one wins. (Same-process sequential tests are insufficient.)
    ///
    /// E90 synchronization fix: the pre-fix version had the winner hold
    /// for a fixed 400 ms then exit 0. Under load, a loser process could
    /// be spawned/started AFTER that hold elapsed and legitimately
    /// acquire the (now free) lock — a child-readiness race in the TEST,
    /// not a mutex defect (observed flake: "got 2"). Deterministic
    /// barrier instead of sleep tuning:
    ///   1. children wait for a `go` marker file, then race `acquire`
    ///      simultaneously;
    ///   2. losers write `lost-<pid>` markers before exiting 1;
    ///   3. the winner waits until ALL losers have recorded their
    ///      attempt (bounded) before exiting 0 — so it can never
    ///      release the lock before every contender has tried.
    #[test]
    fn concurrent_process_single_owner() {
        const CONTENDERS: usize = 8;
        // Child mode (env-gated): barrier-wait, acquire, record outcome.
        if let Ok(p) = std::env::var("MT_SI_CHILD_RACE") {
            let dir = Path::new(&p);
            let pid = std::process::id();
            // 1. Barrier: wait for the parent's go signal (bounded).
            let go = dir.join("si-go");
            let mut released = false;
            for _ in 0..2000 {
                if go.exists() {
                    released = true;
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            if !released {
                std::process::exit(2);
            }
            match acquire(dir) {
                Ok(_g) => {
                    let _ = std::fs::write(dir.join(format!("won-{pid}")), "");
                    // 3. Hold until every loser has attempted (bounded):
                    //    never release before all contenders tried.
                    for _ in 0..2000 {
                        let lost = std::fs::read_dir(dir)
                            .map(|rd| {
                                rd.filter_map(|e| e.ok())
                                    .filter(|e| {
                                        e.file_name().to_string_lossy().starts_with("lost-")
                                    })
                                    .count()
                            })
                            .unwrap_or(0);
                        // The winner never writes a `lost-` marker, so every
                        // marker belongs to a distinct vanquished contender.
                        if lost >= CONTENDERS - 1 {
                            break;
                        }
                        std::thread::sleep(std::time::Duration::from_millis(5));
                    }
                    std::process::exit(0);
                }
                Err(_) => {
                    let _ = std::fs::write(dir.join(format!("lost-{pid}")), "");
                    std::process::exit(1);
                }
            }
        }
        let dir = scratch();
        let mut children = Vec::new();
        for _ in 0..CONTENDERS {
            let exe = std::env::current_exe().expect("current exe");
            let child = std::process::Command::new(exe)
                .env("MT_SI_CHILD_RACE", dir.to_string_lossy().to_string())
                // positional FILTER (not --exact): runs only this test in the
                // child, which takes the env-gated child branch and exits.
                .arg("concurrent_process_single_owner")
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .spawn()
                .expect("spawn child");
            children.push(child);
        }
        // Release all contenders simultaneously (barrier).
        std::fs::write(dir.join("si-go"), "").expect("write go barrier");
        let mut winners = 0usize;
        let mut unexpected = 0usize;
        for mut c in children {
            let code = c.wait().expect("wait child").code().unwrap_or(-1);
            match code {
                0 => winners += 1,
                1 => {}
                // A child that timed out on the barrier (2) or died abnormally
                // never raced: the trial is invalid, never a silent pass.
                _ => unexpected += 1,
            }
        }
        assert_eq!(
            unexpected, 0,
            "all contenders must exit 0 (won) or 1 (lost); got {unexpected} abnormal exits"
        );
        assert_eq!(
            winners, 1,
            "exactly one concurrent process must acquire; got {winners}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// E77 Workstream B: owner crash releases the OS lock (crash-safe); while
    /// the owner lives, a second process conflicts (metadata is not authority).
    #[test]
    fn owner_crash_releases_lock_and_metadata_not_authority() {
        // Child mode (env-gated): acquire and hold until killed.
        if let Ok(p) = std::env::var("MT_SI_CHILD_HOLD") {
            let _g = match acquire(Path::new(&p)) {
                Ok(g) => g,
                Err(_) => std::process::exit(1),
            };
            std::thread::sleep(std::time::Duration::from_secs(30));
            std::process::exit(0);
        }
        let dir = scratch();
        let exe = std::env::current_exe().expect("current exe");
        let mut child = std::process::Command::new(exe)
            .env("MT_SI_CHILD_HOLD", dir.to_string_lossy().to_string())
            .arg("owner_crash_releases_lock_and_metadata_not_authority")
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .expect("spawn child");
        // Wait until the child holds (a second acquire from this process
        // must conflict — the OS lock, not any metadata, is the authority).
        let mut held = false;
        for _ in 0..60 {
            std::thread::sleep(std::time::Duration::from_millis(50));
            if acquire(&dir).is_err() {
                held = true;
                break;
            }
        }
        assert!(held, "child should hold the OS lock");
        // Corrupt the metadata while held: ownership must STILL be the lock.
        std::fs::write(dir.join("single-instance.owner"), "pid garbage\n")
            .expect("corrupt sidecar");
        std::fs::write(dir.join("single-instance.lock"), "garbage\n").expect("corrupt lock");
        assert!(
            acquire(&dir).is_err(),
            "conflict must be driven by the OS lock, not metadata"
        );
        // Kill the owner (crash): the OS releases the lock → acquire succeeds.
        child.kill().expect("kill child");
        let _ = child.wait();
        let g = acquire(&dir).expect("acquired after owner crash (crash-safe)");
        drop(g);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn access_denied_is_clear() {
        let dir = scratch();
        // Best-effort: a read-only directory must yield a clear error, not a
        // panic or an unrelated kill. (Unix chmod; Windows best-effort skip.)
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o555))
                .expect("chmod readonly");
            let err = acquire(&dir).expect_err("read-only dir must fail");
            assert!(
                err.contains("single-instance")
                    || err.contains("permission")
                    || err.contains("Permission"),
                "unexpected error: {err}"
            );
            let _ = std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755));
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// E77: WAIT_ABANDONED means the prior owner died while holding the mutex
    /// and ownership is granted to the caller (crash recovery) — it must map
    /// to Acquired, not a failure. Regression for the Kilo finding (the old
    /// catch-all refused startup in exactly this crash case).
    #[cfg(windows)]
    #[test]
    fn wait_abandoned_is_acquire_not_failure() {
        use windows_sys::Win32::Foundation::{WAIT_ABANDONED, WAIT_OBJECT_0, WAIT_TIMEOUT};
        assert_eq!(classify_wait(WAIT_OBJECT_0), WaitOutcome::Acquired);
        assert_eq!(
            classify_wait(WAIT_ABANDONED),
            WaitOutcome::Acquired,
            "abandoned (prior owner crashed) => caller owns it"
        );
        assert_eq!(classify_wait(WAIT_TIMEOUT), WaitOutcome::Conflict);
        assert_eq!(
            classify_wait(9999),
            WaitOutcome::Failed("unexpected wait result")
        );
    }
}
