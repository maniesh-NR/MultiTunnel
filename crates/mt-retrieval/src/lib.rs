//! mt-retrieval — E75 web-retrieval backend gateway.
//!
//! CONTRACT (Execution 75 amendment): modular authenticated retrieval
//! gateway over nine evaluated candidates; benchmark-derived ranking and
//! bounded fallback ladder; SSRF destination policy at the network boundary;
//! loopback-only authenticated MCP endpoint; supervisor with lazy start /
//! warm pool / idle retire / bounded restarts that NEVER touches the
//! production tunnel (xray, mt-merge-server). No circumvention of destination
//! access controls: benchmark destinations are owner-controlled fixtures
//! only, and destination denials/rate-limits are terminal, never retried on
//! other backends.
//!
//! IMPLEMENTATION NOTES: async everywhere (tokio + async_trait); no
//! unwrap/expect in non-test code; thiserror for errors; tracing for
//! diagnostics (no println! in libs); bearer token compared via sha256 only
//! (token itself never logged or serialized); retrieved content is treated
//! as untrusted and never influences routing policy.

pub mod adapters;
pub mod catalog;
pub mod companion;
pub mod config;
pub mod error;
pub mod fallback;
pub mod health;
pub mod mcp;
pub mod policy;
pub mod ranking;
pub mod server;
pub mod supervisor;
pub mod types;

use std::path::Path;
use std::sync::Arc;

pub use error::GatewayError;
pub use fallback::Gateway;
pub use ranking::RankingReport;

/// Build a ranking report for pre-benchmark operation: all nine candidates
/// eligible in catalog order with zero scores (no fabricated measurements).
pub fn provisional_ranking() -> RankingReport {
    let global: Vec<types::RankedBackend> = types::BackendId::ALL
        .iter()
        .map(|id| types::RankedBackend {
            backend: id.as_str().to_string(),
            score: 0.0,
            eligible: true,
            reason: Some("provisional: benchmark pending".to_string()),
        })
        .collect();
    let mut per_operation = std::collections::HashMap::new();
    for op in [
        types::Operation::Html,
        types::Operation::Markdown,
        types::Operation::Json,
        types::Operation::Xml,
        types::Operation::Render,
        types::Operation::Extract,
        types::Operation::Screenshot,
    ] {
        per_operation.insert(op.as_str().to_string(), global.clone());
    }
    RankingReport {
        weights: ranking::Weights::default(),
        global,
        per_operation,
        generated_from: "provisional (catalog order, no measurements)".to_string(),
    }
}

/// Benchmark-derived ranking compiled into the binary: the E75 M4 campaign
/// output produced by `mt-bench-report` from the VM results
/// (05-integration/bench/results-final). Used when no `ranking_file` is
/// configured. If the embedded copy ever fails to parse we log and fall back
/// to the labeled provisional report — never fabricated measurements.
pub fn embedded_ranking() -> RankingReport {
    let raw = include_str!("../ranking/e75.ranking.json");
    match serde_json::from_str(raw) {
        Ok(r) => r,
        Err(e) => {
            tracing::error!("embedded e75 ranking failed to parse: {e}; using provisional");
            provisional_ranking()
        }
    }
}

/// Load config + ranking (file if configured, else the embedded M4 ranking)
/// and build the shared gateway.
pub fn build_gateway(cfg: &config::GatewayConfig) -> Result<Arc<Gateway>, GatewayError> {
    let ranking = match &cfg.ranking_file {
        Some(p) => {
            let raw = std::fs::read_to_string(p)?;
            serde_json::from_str(&raw).map_err(|e| {
                GatewayError::BadRequest(format!("ranking file {}: {}", p.display(), e))
            })?
        }
        None => embedded_ranking(),
    };
    Ok(Arc::new(Gateway::new(cfg, ranking)))
}

/// Full server entry: config path + token from env/file.
pub async fn run_from_config_path(path: &Path) -> Result<(), GatewayError> {
    let cfg = config::GatewayConfig::load(path)?;
    let token = config::load_token()?;
    let gateway = build_gateway(&cfg)?;
    server::run_server(cfg, token, gateway).await
}
