//! E75 gateway configuration. Loads from a JSON file; the bearer token is
//! NEVER stored in the file — it comes from the MT_RETRIEVAL_TOKEN env var
//! (or a 0600 token file path in MT_RETRIEVAL_TOKEN_FILE); only its sha256
//! is kept in memory for constant-time comparison.

use crate::error::GatewayError;
use crate::health::HealthConfig;
use crate::policy::DestinationPolicy;
use crate::types::BackendId;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::time::Duration;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BackendConfig {
    pub id: String,
    /// loopback endpoint of the backend service, e.g. http://127.0.0.1:28191
    pub endpoint: String,
    #[serde(default)]
    pub enabled: bool,
    /// Per-backend bearer token (backend's own auth, e.g. browserless TOKEN).
    /// Never serialized into reports/backups.
    #[serde(default, skip_serializing)]
    pub secret: Option<String>,
    /// How the supervisor starts/stops this backend.
    #[serde(default)]
    pub service: ServiceSpec,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ServiceSpec {
    /// "docker" | "process" | "mcp-stdio" | "none"
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub image: Option<String>,
    #[serde(default)]
    pub host_port: Option<u16>,
    #[serde(default)]
    pub container_port: Option<u16>,
    #[serde(default)]
    pub env: Vec<String>,
    #[serde(default)]
    pub command: Vec<String>,
    #[serde(default)]
    pub cwd: Option<String>,
    #[serde(default = "default_mem_mib")]
    pub memory_mib: u32,
    #[serde(default)]
    pub container_name: Option<String>,
}

fn default_mem_mib() -> u32 {
    700
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FallbackConfig {
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default = "default_attempts")]
    pub max_attempts: u8,
    #[serde(default = "default_backend_timeout_s")]
    pub per_backend_timeout_s: u64,
    #[serde(default = "default_global_deadline_s")]
    pub global_deadline_s: u64,
    #[serde(default = "default_concurrency")]
    pub concurrency: usize,
    /// Bounded cache capacity (entries).
    #[serde(default = "default_cache_entries")]
    pub cache_max_entries: usize,
    /// Cache TTL in seconds.
    #[serde(default = "default_cache_ttl_s")]
    pub cache_ttl_s: u64,
    /// Maximum cached response bytes (larger responses are not cached).
    #[serde(default = "default_cache_max_bytes")]
    pub cache_max_bytes: usize,
}

fn default_true() -> bool {
    true
}
fn default_attempts() -> u8 {
    4
}
fn default_backend_timeout_s() -> u64 {
    25
}
fn default_global_deadline_s() -> u64 {
    60
}
fn default_concurrency() -> usize {
    8
}

fn default_cache_entries() -> usize {
    256
}

fn default_cache_ttl_s() -> u64 {
    300
}

fn default_cache_max_bytes() -> usize {
    1 << 20
}

impl Default for FallbackConfig {
    fn default() -> Self {
        FallbackConfig {
            enabled: true,
            max_attempts: default_attempts(),
            per_backend_timeout_s: default_backend_timeout_s(),
            global_deadline_s: default_global_deadline_s(),
            concurrency: default_concurrency(),
            cache_max_entries: default_cache_entries(),
            cache_ttl_s: default_cache_ttl_s(),
            cache_max_bytes: default_cache_max_bytes(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SupervisorConfig {
    /// Warm pool: keep this many backends running after use (§12).
    #[serde(default = "default_warm")]
    pub warm_pool: usize,
    /// Retire a backend after this idle time (§12).
    #[serde(default = "default_idle_s")]
    pub idle_retire_s: u64,
    /// Bounded restarts per backend per window (§12).
    #[serde(default = "default_max_restarts")]
    pub max_restarts: u8,
    #[serde(default = "default_restart_window_s")]
    pub restart_window_s: u64,
    /// Process names the supervisor must NEVER manage (production tunnel).
    #[serde(default = "default_protected")]
    pub protected_processes: Vec<String>,
}

fn default_warm() -> usize {
    1
}
fn default_idle_s() -> u64 {
    300
}
fn default_max_restarts() -> u8 {
    3
}
fn default_restart_window_s() -> u64 {
    600
}
fn default_protected() -> Vec<String> {
    vec![
        "xray".to_string(),
        "mt-merge-server".to_string(),
        "systemd".to_string(),
    ]
}

impl Default for SupervisorConfig {
    fn default() -> Self {
        SupervisorConfig {
            warm_pool: default_warm(),
            idle_retire_s: default_idle_s(),
            max_restarts: default_max_restarts(),
            restart_window_s: default_restart_window_s(),
            protected_processes: default_protected(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GatewayConfig {
    /// Bind address — MUST be loopback in every shipped deployment.
    #[serde(default = "default_bind")]
    pub bind: String,
    #[serde(default = "default_port")]
    pub port: u16,
    #[serde(default)]
    pub backends: Vec<BackendConfig>,
    #[serde(default)]
    pub policy: DestinationPolicy,
    #[serde(default)]
    pub fallback: FallbackConfig,
    #[serde(default)]
    pub supervisor: SupervisorConfig,
    #[serde(default)]
    pub health: HealthConfig,
    /// Optional benchmark ranking report JSON (M4 output).
    #[serde(default)]
    pub ranking_file: Option<PathBuf>,
}

fn default_bind() -> String {
    "127.0.0.1".to_string()
}
fn default_port() -> u16 {
    17450
}

impl Default for GatewayConfig {
    fn default() -> Self {
        GatewayConfig {
            bind: default_bind(),
            port: default_port(),
            backends: Vec::new(),
            policy: DestinationPolicy::default(),
            fallback: FallbackConfig::default(),
            supervisor: SupervisorConfig::default(),
            health: HealthConfig::default(),
            ranking_file: None,
        }
    }
}

impl GatewayConfig {
    pub fn load(path: &Path) -> Result<GatewayConfig, crate::error::GatewayError> {
        let raw = std::fs::read_to_string(path)?;
        let mut cfg: GatewayConfig = serde_json::from_str(&raw).map_err(|e| {
            GatewayError::BadRequest(format!("config parse error at {}: {}", path.display(), e))
        })?;
        if cfg.bind != "127.0.0.1" && cfg.bind != "::1" {
            return Err(GatewayError::BadRequest(
                "gateway must bind loopback only (public proxy is prohibited)".into(),
            ));
        }
        // secrets from env, never from the file
        for b in &mut cfg.backends {
            let env_name = format!("MT_BACKEND_SECRET_{}", b.id.to_ascii_uppercase());
            if let Ok(v) = std::env::var(&env_name) {
                b.secret = Some(v);
            }
            // backend endpoints must be loopback (SSRF hardening): a gateway
            // must never be configured to fetch through a non-loopback backend
            // origin.
            if !b.endpoint.is_empty() {
                let parsed = url::Url::parse(&b.endpoint).map_err(|_| {
                    GatewayError::BadRequest(format!("invalid backend endpoint {}", b.endpoint))
                })?;
                let host = parsed.host().ok_or_else(|| {
                    GatewayError::BadRequest(format!(
                        "backend endpoint missing host {}",
                        b.endpoint
                    ))
                })?;
                let loopback = match host {
                    url::Host::Ipv4(ip) => ip.is_loopback(),
                    url::Host::Ipv6(ip) => ip.is_loopback(),
                    url::Host::Domain(d) => d.eq_ignore_ascii_case("localhost"),
                };
                if !loopback {
                    return Err(GatewayError::BadRequest(format!(
                        "backend endpoint must be loopback: {}",
                        b.endpoint
                    )));
                }
            }
        }
        Ok(cfg)
    }

    pub fn backend_id(&self, id: &str) -> Option<BackendId> {
        BackendId::parse(id)
    }
}

/// Resolve the bearer token from env/file. Returns the token itself; the
/// server keeps only sha256(token) for comparison.
pub fn load_token() -> Result<String, crate::error::GatewayError> {
    if let Ok(t) = std::env::var("MT_RETRIEVAL_TOKEN") {
        if !t.is_empty() {
            return Ok(t);
        }
    }
    if let Ok(p) = std::env::var("MT_RETRIEVAL_TOKEN_FILE") {
        let raw = std::fs::read_to_string(p)?;
        let t = raw.trim().to_string();
        if !t.is_empty() {
            return Ok(t);
        }
    }
    Err(GatewayError::BadRequest(
        "MT_RETRIEVAL_TOKEN (or MT_RETRIEVAL_TOKEN_FILE) is required".into(),
    ))
}

pub fn token_sha256(token: &str) -> [u8; 32] {
    use sha2::{Digest, Sha256};
    let mut h = Sha256::new();
    h.update(token.as_bytes());
    h.finalize().into()
}

/// Constant-time-ish comparison via sha256 of both sides.
pub fn token_matches(presented: &str, expected_hash: &[u8; 32]) -> bool {
    let presented_hash = token_sha256(presented);
    let mut diff = 0u8;
    for (a, b) in presented_hash.iter().zip(expected_hash.iter()) {
        diff |= a ^ b;
    }
    diff == 0
}

/// Generate a fresh random bearer token (hex, 32 bytes) for operators.
pub fn generate_token() -> String {
    let bytes: [u8; 32] = rand::random();
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

pub fn default_deadline(cfg: &FallbackConfig) -> Duration {
    Duration::from_secs(cfg.global_deadline_s)
}
