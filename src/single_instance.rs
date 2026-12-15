//! Single-instance guard (Incident C / H4).
//!
//! The proxy listens on fixed per-install TCP ports; a second instance
//! racing them produces WSAEADDRINUSE (10048) and two writers on the same
//! sysproxy snapshot. This guard makes a second instance refuse to start
//! with a clear message instead.
//!
//! Authority: a lock file (`single-instance.lock`) in the state directory,
//! created with `create_new` and holding our PID. On conflict the recorded
//! PID is liveness-checked (Windows: OpenProcess; Linux: /proc) so a stale
//! lock from a crashed process is reclaimed automatically instead of
//! blocking startup. The file is removed on release (Drop); the PID check
//! covers crash leftovers. This is READ-ONLY with respect to other
//! processes — it never kills or signals another process.

use std::path::{Path, PathBuf};

/// A held single-instance lock. Dropping it releases the lock (removes the
/// lock file). Keep it alive for the process lifetime.
#[derive(Debug)]
pub struct InstanceGuard {
    path: PathBuf,
}

impl Drop for InstanceGuard {
    fn drop(&mut self) {
        // Best-effort release. A concurrent acquirer reclaims a leftover
        // via the PID liveness check (stale → reclaimed), so a failed
        // remove here is not fatal.
        let _ = std::fs::remove_file(&self.path);
    }
}

fn lock_path(state_dir: &Path) -> PathBuf {
    state_dir.join("single-instance.lock")
}

fn read_pid(path: &Path) -> Option<u32> {
    let text = std::fs::read_to_string(path).ok()?;
    text.lines()
        .find_map(|l| l.strip_prefix("pid ")?.trim().parse::<u32>().ok())
}

/// Is `pid` alive? Best-effort; `false` when unknown (treated as stale and
/// reclaimed). Windows: OpenProcess query. Linux: /proc. Other unix:
/// conservative reclaim (documented; not a target platform).
fn pid_alive(pid: u32) -> bool {
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::{CloseHandle, FALSE};
        use windows_sys::Win32::System::Threading::{
            OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
        };
        // SAFETY: OpenProcess with a valid pid and read-only query access;
        // the handle is closed immediately. A NULL result means the PID
        // does not exist (or is inaccessible — treated as not-alive/stale).
        let h = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, FALSE, pid) };
        if h.is_null() {
            false
        } else {
            unsafe { CloseHandle(h) };
            true
        }
    }
    #[cfg(all(unix, target_os = "linux"))]
    {
        Path::new(&format!("/proc/{pid}")).exists()
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        let _ = pid;
        false
    }
}

/// Acquire the single-instance guard for `state_dir`. Fails (with a
/// credential-free message) if another live instance holds it; reclaims a
/// stale lock left by a dead process.
pub fn acquire(state_dir: &Path) -> Result<InstanceGuard, String> {
    std::fs::create_dir_all(state_dir).map_err(|e| {
        format!(
            "single-instance: cannot create state dir {}: {e}",
            state_dir.display()
        )
    })?;
    let path = lock_path(state_dir);
    let pid = std::process::id();
    for _ in 0..2 {
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
        {
            Ok(mut f) => {
                use std::io::Write as _;
                let _ = writeln!(f, "pid {pid}");
                let _ = writeln!(f, "started {}", unix_now());
                // The lock is the file's existence + PID, not the open
                // handle (closing keeps it removable on every platform).
                drop(f);
                return Ok(InstanceGuard { path });
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => match read_pid(&path) {
                Some(other) if pid_alive(other) => {
                    return Err(format!(
                        "another MultiTunnel instance is already running (pid {other}) and owns \
                         the proxy ports; refusing to start a second instance \
                         (single-instance guard: {})",
                        path.display()
                    ));
                }
                _ => {
                    // Stale lock from a dead process → reclaim and retry once.
                    let _ = std::fs::remove_file(&path);
                }
            },
            Err(e) => {
                return Err(format!(
                    "single-instance: cannot create lock {}: {e}",
                    path.display()
                ))
            }
        }
    }
    Err("single-instance: could not acquire the lock (retry after stale removal)".to_string())
}

fn unix_now() -> u64 {
    use std::time::{SystemTime, UNIX_EPOCH};
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Acquire using the platform state directory (the same one `RealService`
/// uses) — for the process entry points that own the proxy ports.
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
    fn second_acquire_conflicts_and_release_clears() {
        let dir = scratch();
        let g1 = acquire(&dir).expect("first acquire");
        let err = acquire(&dir).expect_err("second acquire must conflict");
        assert!(
            err.contains("another MultiTunnel instance") && err.contains("pid"),
            "unexpected error: {err}"
        );
        drop(g1);
        let g2 = acquire(&dir).expect("acquire after release");
        drop(g2);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn stale_lock_is_reclaimed() {
        let dir = scratch();
        // A dead process's lock: a PID that cannot be alive on Windows or
        // Linux (far above any realistic pid ceiling).
        std::fs::write(
            dir.join("single-instance.lock"),
            "pid 999999999\nstarted 0\n",
        )
        .expect("write stale lock");
        let g = acquire(&dir).expect("stale lock reclaimed");
        drop(g);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
