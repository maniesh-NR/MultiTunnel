//! E75 backend supervisor (§12): resource-aware lifecycle — lazy start on
//! demand, small warm pool, idle retirement, bounded restarts, failed-service
//! detection. HARD RULE: it never stops/restarts the production tunnel
//! (xray, mt-merge-server) — protected_processes is checked before any
//! stop/kill, and the supervisor only ever manages its own service specs.

use crate::config::{BackendConfig, ServiceSpec, SupervisorConfig};
use crate::error::GatewayError;
use crate::types::BackendId;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::process::Command;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ServiceState {
    Stopped,
    Starting,
    Running,
    Failed,
}

#[derive(Debug, Clone)]
struct Entry {
    spec: ServiceSpec,
    state: ServiceState,
    last_used: Instant,
    restarts: Vec<Instant>,
    pid: Option<u32>,
}

#[derive(Clone)]
pub struct Supervisor {
    cfg: SupervisorConfig,
    entries: Arc<Mutex<HashMap<BackendId, Entry>>>,
}

impl Supervisor {
    pub fn new(cfg: SupervisorConfig, backends: Vec<BackendConfig>) -> Self {
        let mut entries = HashMap::new();
        for b in backends {
            if let Some(id) = BackendId::parse(&b.id) {
                entries.insert(
                    id,
                    Entry {
                        spec: b.service.clone(),
                        state: ServiceState::Stopped,
                        last_used: Instant::now(),
                        restarts: Vec::new(),
                        pid: None,
                    },
                );
            }
        }
        Supervisor {
            cfg,
            entries: Arc::new(Mutex::new(entries)),
        }
    }

    pub fn clone_handle(&self) -> Supervisor {
        self.clone()
    }

    fn protected(&self, name: &str) -> bool {
        self.cfg
            .protected_processes
            .iter()
            .any(|p| name.contains(p.as_str()))
    }

    pub async fn is_running(&self, id: BackendId) -> bool {
        self.entries
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&id)
            .map(|e| e.state == ServiceState::Running)
            .unwrap_or(false)
    }

    /// Lazy start with bounded restarts (§12). Cold-start time is measured
    /// and recorded in the service log.
    pub async fn ensure_running(&self, id: BackendId) -> Result<(), GatewayError> {
        {
            let entries = self.entries.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(e) = entries.get(&id) {
                if e.state == ServiceState::Running || e.state == ServiceState::Starting {
                    return Ok(());
                }
            }
        }
        let spec = {
            let entries = self.entries.lock().unwrap_or_else(|e| e.into_inner());
            entries.get(&id).map(|e| e.spec.clone())
        };
        let Some(spec) = spec else {
            return Err(GatewayError::Infrastructure {
                backend: id.as_str().into(),
            });
        };
        if spec.kind == "none" || spec.kind.is_empty() {
            // externally managed service; assume up, health tracked by probes
            let mut entries = self.entries.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(e) = entries.get_mut(&id) {
                e.state = ServiceState::Running;
                e.last_used = Instant::now();
            }
            return Ok(());
        }
        // restart budget
        {
            let mut entries = self.entries.lock().unwrap_or_else(|e| e.into_inner());
            let e = entries
                .get_mut(&id)
                .ok_or_else(|| GatewayError::Infrastructure {
                    backend: id.as_str().into(),
                })?;
            let now = Instant::now();
            e.restarts.retain(|t| {
                now.duration_since(*t) < Duration::from_secs(self.cfg.restart_window_s)
            });
            if e.restarts.len() as u8 >= self.cfg.max_restarts && e.state == ServiceState::Failed {
                return Err(GatewayError::Infrastructure {
                    backend: id.as_str().into(),
                });
            }
            e.state = ServiceState::Starting;
            e.restarts.push(now);
        }
        let t0 = Instant::now();
        let r = self.start(&id, &spec).await;
        let mut entries = self.entries.lock().unwrap_or_else(|e| e.into_inner());
        let e = entries
            .get_mut(&id)
            .ok_or_else(|| GatewayError::Infrastructure {
                backend: id.as_str().into(),
            })?;
        match r {
            Ok(pid) => {
                e.state = ServiceState::Running;
                e.pid = pid;
                e.last_used = Instant::now();
                tracing::info!(backend = %id.as_str(), cold_start_ms = t0.elapsed().as_millis(), "supervisor started backend");
                Ok(())
            }
            Err(err) => {
                e.state = ServiceState::Failed;
                Err(err)
            }
        }
    }

    async fn start(&self, id: &BackendId, spec: &ServiceSpec) -> Result<Option<u32>, GatewayError> {
        let backend = id.as_str().to_string();
        let name = spec
            .container_name
            .clone()
            .unwrap_or_else(|| format!("e75-{}", id.as_str()));
        match spec.kind.as_str() {
            "docker" => {
                let image = spec
                    .image
                    .clone()
                    .ok_or_else(|| GatewayError::BadRequest("docker spec missing image".into()))?;
                let hp = spec.host_port.ok_or_else(|| {
                    GatewayError::BadRequest("docker spec missing host_port".into())
                })?;
                let cp = spec.container_port.unwrap_or(8191);
                let mut cmd = Command::new("docker");
                cmd.arg("run")
                    .arg("-d")
                    .arg("--name")
                    .arg(&name)
                    .arg("--memory")
                    .arg(format!("{}m", spec.memory_mib))
                    .arg("--cpus")
                    .arg("1.5")
                    .arg("--shm-size")
                    .arg("256m")
                    .arg("-p")
                    .arg(format!("127.0.0.1:{}:{}", hp, cp));
                for e in &spec.env {
                    cmd.arg("-e").arg(e);
                }
                cmd.arg(&image)
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null());
                let out = cmd
                    .output()
                    .await
                    .map_err(|_| GatewayError::Infrastructure {
                        backend: backend.clone(),
                    })?;
                if !out.status.success() {
                    return Err(GatewayError::Infrastructure {
                        backend: backend.clone(),
                    });
                }
                Ok(None)
            }
            "process" => {
                if spec.command.is_empty() {
                    return Err(GatewayError::BadRequest(
                        "process spec missing command".into(),
                    ));
                }
                let mut cmd = Command::new(&spec.command[0]);
                cmd.args(&spec.command[1..])
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .kill_on_drop(true);
                if let Some(cwd) = &spec.cwd {
                    cmd.current_dir(cwd);
                }
                let child = cmd.spawn().map_err(|_| GatewayError::Infrastructure {
                    backend: backend.clone(),
                })?;
                Ok(child.id())
            }
            "mcp-stdio" => {
                // managed by the adapter itself (crw); nothing to start here
                Ok(None)
            }
            other => Err(GatewayError::BadRequest(format!(
                "unknown service kind {other}"
            ))),
        }
    }

    /// Stop one backend, refusing protected names (§12 hard rule).
    pub async fn stop(&self, id: BackendId) -> Result<(), GatewayError> {
        let name = format!("e75-{}", id.as_str());
        if self.protected(&name) || self.protected(id.as_str()) {
            return Err(GatewayError::BadRequest(
                "refusing to manage a protected production process".into(),
            ));
        }
        let (spec, pid) = {
            let entries = self.entries.lock().unwrap_or_else(|e| e.into_inner());
            match entries.get(&id) {
                Some(e) => (e.spec.clone(), e.pid),
                None => return Ok(()),
            }
        };
        match spec.kind.as_str() {
            "docker" => {
                let _ = Command::new("docker").args(["stop", &name]).output().await;
                let _ = Command::new("docker")
                    .args(["rm", "-f", &name])
                    .output()
                    .await;
            }
            "process" => {
                if let Some(pid) = pid {
                    let _ = Command::new("kill").arg(pid.to_string()).output().await;
                }
            }
            _ => {}
        }
        let mut entries = self.entries.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(e) = entries.get_mut(&id) {
            e.state = ServiceState::Stopped;
            e.pid = None;
        }
        Ok(())
    }

    /// Idle retirement (§12): keep the `warm_pool` most-recently-used backends.
    pub async fn retire_idle(&self) {
        let now = Instant::now();
        let to_stop: Vec<BackendId> = {
            let entries = self.entries.lock().unwrap_or_else(|e| e.into_inner());
            let mut running: Vec<(BackendId, Instant)> = entries
                .iter()
                .filter(|(_, e)| e.state == ServiceState::Running)
                .map(|(id, e)| (*id, e.last_used))
                .collect();
            running.sort_by_key(|(_, t)| *t);
            let keep = self.cfg.warm_pool;
            let mut to_stop: Vec<BackendId> = Vec::new();
            for (i, (id, last)) in running.iter().enumerate() {
                if i < running.len().saturating_sub(keep)
                    && now.duration_since(*last) > Duration::from_secs(self.cfg.idle_retire_s)
                {
                    to_stop.push(*id);
                }
            }
            to_stop
        };
        for id in to_stop {
            tracing::info!(backend = %id.as_str(), "supervisor retiring idle backend");
            let _ = self.stop(id).await;
        }
    }

    pub fn touch(&self, id: BackendId) {
        if let Some(e) = self
            .entries
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get_mut(&id)
        {
            e.last_used = Instant::now();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{BackendConfig, ServiceSpec};

    fn cfg() -> SupervisorConfig {
        SupervisorConfig::default()
    }

    fn backend(id: &str, kind: &str) -> BackendConfig {
        BackendConfig {
            id: id.into(),
            endpoint: "http://127.0.0.1:1".into(),
            enabled: true,
            secret: None,
            service: ServiceSpec {
                kind: kind.into(),
                ..Default::default()
            },
        }
    }

    #[test]
    fn protected_processes_never_stopped() {
        let s = Supervisor::new(cfg(), vec![backend("flaresolverr", "docker")]);
        // "e75-xray" style names must be refused
        let r = futures_block(s.stop(BackendId::Flaresolverr));
        assert!(r.is_ok());
        // direct protected check
        assert!(s.protected("mt-merge-server"));
        assert!(s.protected("xray"));
        assert!(!s.protected("e75-flaresolverr"));
    }

    fn futures_block<F: std::future::Future>(f: F) -> F::Output {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap_or_else(|e| panic!("rt: {e}"))
            .block_on(f)
    }

    #[tokio::test]
    async fn none_kind_marks_running_without_process() {
        let s = Supervisor::new(cfg(), vec![backend("trawl", "none")]);
        s.ensure_running(BackendId::Trawl)
            .await
            .unwrap_or_else(|e| panic!("{e:?}"));
        assert!(s.is_running(BackendId::Trawl).await);
    }
}
