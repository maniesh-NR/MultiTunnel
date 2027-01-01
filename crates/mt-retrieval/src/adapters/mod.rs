//! E75 backend adapters (§9): independent adapters behind one stable trait.
//! Each adapter talks ONLY to its own backend's loopback endpoint; the
//! gateway validates the destination URL before the call and re-validates
//! the backend-reported final URL afterwards (redirect-target check), so a
//! denied redirect never yields content.

pub mod browserless;
pub mod crw;
pub mod firecrawl;
pub mod fs_family;
pub mod wrapper;

use crate::catalog::CandidateInfo;
use crate::config::BackendConfig;
use crate::error::GatewayError;
use crate::policy::{DestinationPolicy, ValidatedDestination};
use crate::types::{BackendId, CapabilitySet, RetrievalRequest, RetrievalResponse};
use async_trait::async_trait;
use std::time::Duration;

#[async_trait]
pub trait BackendAdapter: Send + Sync {
    fn id(&self) -> BackendId;
    fn info(&self) -> &CandidateInfo;
    fn caps(&self) -> &CapabilitySet;
    /// Cheap liveness probe of the backend service itself.
    async fn health(&self) -> Result<(), GatewayError>;
    /// Perform one retrieval. `dest` is the gateway-validated destination.
    async fn retrieve(
        &self,
        req: &RetrievalRequest,
        dest: &ValidatedDestination,
        policy: &DestinationPolicy,
        timeout: Duration,
    ) -> Result<RetrievalResponse, GatewayError>;
}

/// Build a reqwest client that NEVER follows redirects itself — the gateway
/// follows them manually with policy re-validation (SSRF-safe redirects).
pub fn plain_client() -> Result<reqwest::Client, GatewayError> {
    reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|_| GatewayError::Infrastructure {
            backend: "gateway-http-client".into(),
        })
}

/// Classify an origin HTTP status from a backend-reported solution:
/// destination-side outcomes are TERMINAL (never circumvented, §10).
pub fn classify_origin_status(status: u16) -> GatewayError {
    match status {
        429 => GatewayError::DestinationRateLimited,
        s => GatewayError::DestinationDenied { status: Some(s) },
    }
}

/// Re-validate the backend-reported final URL; on denial the content is
/// discarded (terminal policy error).
pub async fn check_final_url(
    policy: &DestinationPolicy,
    backend: &str,
    final_url: &str,
) -> Result<(), GatewayError> {
    if final_url.is_empty() {
        return Ok(());
    }
    if let Err(e) = policy.validate_final(final_url).await {
        tracing::warn!(backend, "final url rejected by policy; discarding content");
        return Err(e);
    }
    Ok(())
}

/// Read a backend response body with a hard size cap to prevent unbounded
/// memory use (decompression/oversized payloads). Returns InvalidResponse
/// when the declared or actual size exceeds `max`.
pub async fn read_limited_bytes(
    resp: reqwest::Response,
    max: usize,
    backend: &str,
) -> Result<bytes::Bytes, GatewayError> {
    if let Some(cl) = resp
        .headers()
        .get(reqwest::header::CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.parse::<usize>().ok())
    {
        if cl > max {
            return Err(GatewayError::InvalidResponse {
                backend: backend.to_string(),
            });
        }
    }
    let raw = resp
        .bytes()
        .await
        .map_err(|_| GatewayError::InvalidResponse {
            backend: backend.to_string(),
        })?;
    if raw.len() > max {
        return Err(GatewayError::InvalidResponse {
            backend: backend.to_string(),
        });
    }
    Ok(raw)
}

pub fn make_adapter(cfg: &BackendConfig) -> Result<Box<dyn BackendAdapter>, GatewayError> {
    let id = BackendId::parse(&cfg.id)
        .ok_or_else(|| GatewayError::BadRequest(format!("unknown backend id {}", cfg.id)))?;
    let info = crate::catalog::candidate(id)
        .ok_or_else(|| GatewayError::BadRequest(format!("no catalog entry for {}", cfg.id)))?;
    let client = plain_client()?;
    Ok(match id {
        BackendId::Flaresolverr | BackendId::Byparr | BackendId::Solverr | BackendId::Trawl => {
            Box::new(fs_family::FsFamilyAdapter::new(
                id,
                info,
                cfg.endpoint.clone(),
                client,
            ))
        }
        BackendId::Browserless => Box::new(browserless::BrowserlessAdapter::new(
            info,
            cfg.endpoint.clone(),
            cfg.secret.clone().unwrap_or_default(),
            client,
        )),
        BackendId::Firecrawl => Box::new(firecrawl::FirecrawlAdapter::new(
            info,
            cfg.endpoint.clone(),
            cfg.secret.clone().unwrap_or_default(),
            client,
        )),
        BackendId::Scrapling => Box::new(wrapper::WrapperAdapter::new(
            id,
            info,
            cfg.endpoint.clone(),
            "/fetch",
            client,
        )),
        BackendId::Crawl4ai => Box::new(wrapper::WrapperAdapter::new(
            id,
            info,
            cfg.endpoint.clone(),
            "/crawl",
            client,
        )),
        BackendId::Fastcrw => Box::new(crw::CrwAdapter::new(info, cfg.service.command.clone())),
    })
}
