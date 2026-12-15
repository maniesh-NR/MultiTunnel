//! E75 shared types for the retrieval gateway: backend identity, operations,
//! normalized retrieval records and structured failure classification.
//!
//! CONTRACT (E75 §9/§10): every backend adapter returns the SAME normalized
//! shapes regardless of upstream API; MCP tool schemas stay stable across
//! backends; failure classification separates infrastructure/implementation
//! failures (fallback-eligible) from explicit destination outcomes
//! (terminal: denial / auth-wall / rate-limit).

use serde::{Deserialize, Serialize};
use std::time::Duration;

/// The nine evaluated candidates (§2) plus the pseudo-backend "auto".
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum BackendId {
    Flaresolverr,
    Trawl,
    Byparr,
    Solverr,
    Scrapling,
    Crawl4ai,
    Firecrawl,
    Browserless,
    Fastcrw,
}

impl BackendId {
    pub const ALL: [BackendId; 9] = [
        BackendId::Flaresolverr,
        BackendId::Trawl,
        BackendId::Byparr,
        BackendId::Solverr,
        BackendId::Scrapling,
        BackendId::Crawl4ai,
        BackendId::Firecrawl,
        BackendId::Browserless,
        BackendId::Fastcrw,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            BackendId::Flaresolverr => "flaresolverr",
            BackendId::Trawl => "trawl",
            BackendId::Byparr => "byparr",
            BackendId::Solverr => "solverr",
            BackendId::Scrapling => "scrapling",
            BackendId::Crawl4ai => "crawl4ai",
            BackendId::Firecrawl => "firecrawl",
            BackendId::Browserless => "browserless",
            BackendId::Fastcrw => "fastcrw",
        }
    }

    pub fn parse(s: &str) -> Option<BackendId> {
        BackendId::ALL
            .into_iter()
            .find(|b| b.as_str() == s.to_ascii_lowercase())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The client settings pick-list (mt-service) must stay in sync with
    /// the gateway catalog (this crate).
    #[test]
    fn companion_backend_list_matches_catalog() {
        let tail = &mt_service::WEB_COMPANION_BACKENDS[1..];
        let catalog: Vec<&str> = BackendId::ALL.iter().map(|b| b.as_str()).collect();
        assert_eq!(tail, catalog.as_slice());
        assert_eq!(mt_service::WEB_COMPANION_BACKENDS[0], "auto");
    }
}

/// The retrieval operation selects the operation-specific ranking (§10).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Operation {
    /// Plain HTML / text retrieval.
    Html,
    /// Markdown conversion of the page.
    Markdown,
    /// Raw JSON document.
    Json,
    /// Raw XML document.
    Xml,
    /// JavaScript-rendered page (browser required).
    Render,
    /// Structured extraction from HTML.
    Extract,
    /// Screenshot capture (browser required).
    Screenshot,
}

impl Operation {
    pub fn as_str(self) -> &'static str {
        match self {
            Operation::Html => "html",
            Operation::Markdown => "markdown",
            Operation::Json => "json",
            Operation::Xml => "xml",
            Operation::Render => "render",
            Operation::Extract => "extract",
            Operation::Screenshot => "screenshot",
        }
    }

    pub fn parse(s: &str) -> Option<Operation> {
        Some(match s.to_ascii_lowercase().as_str() {
            "html" | "text" => Operation::Html,
            "markdown" | "md" => Operation::Markdown,
            "json" => Operation::Json,
            "xml" => Operation::Xml,
            "render" | "js" => Operation::Render,
            "extract" => Operation::Extract,
            "screenshot" | "shot" => Operation::Screenshot,
            _ => return None,
        })
    }
}

/// Capability set a backend advertises; a backend must support the requested
/// operation before being selected (§10).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CapabilitySet {
    pub http_fetch: bool,
    pub browser_render: bool,
    pub screenshots: bool,
    pub markdown: bool,
    pub json: bool,
    pub xml: bool,
    pub extract: bool,
    pub native_mcp: bool,
    pub flaresolverr_compat: bool,
}

impl CapabilitySet {
    pub fn supports(&self, op: Operation) -> bool {
        match op {
            Operation::Html | Operation::Markdown => self.http_fetch || self.markdown,
            Operation::Json => self.json || self.http_fetch,
            Operation::Xml => self.xml || self.http_fetch,
            Operation::Render => self.browser_render,
            Operation::Extract => self.extract || self.browser_render || self.http_fetch,
            Operation::Screenshot => self.screenshots,
        }
    }
}

/// Structured failure classification (§9). Drives the fallback ladder:
/// only `Infrastructure` / `Unsupported` / `Timeout` / `InvalidResponse` are
/// fallback-eligible; destination-side outcomes are terminal or deferred.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorClass {
    /// Backend process down / connection refused / crash (fallback-eligible).
    Infrastructure,
    /// Requested operation not supported by this backend (fallback-eligible).
    Unsupported,
    /// Backend-specific timeout where the origin has not denied access
    /// (fallback-eligible).
    Timeout,
    /// Backend returned an unparseable/invalid response (fallback-eligible).
    InvalidResponse,
    /// Explicit destination access denial / auth wall / captcha required:
    /// TERMINAL — never cycle backends to circumvent (§10).
    DestinationDenied,
    /// Destination rate-limited: DEFERRED, not circumvented.
    DestinationRateLimited,
    /// Gateway-side policy rejection (SSRF/metadata/private/loopback).
    PolicyDenied,
    /// Gateway auth failure.
    Unauthorized,
    /// Global deadline exhausted across attempts.
    DeadlineExceeded,
    /// Concurrency limit saturated.
    Overloaded,
}

impl ErrorClass {
    pub fn fallback_eligible(self) -> bool {
        matches!(
            self,
            ErrorClass::Infrastructure
                | ErrorClass::Unsupported
                | ErrorClass::Timeout
                | ErrorClass::InvalidResponse
        )
    }

    pub fn terminal(self) -> bool {
        matches!(
            self,
            ErrorClass::DestinationDenied
                | ErrorClass::DestinationRateLimited
                | ErrorClass::PolicyDenied
                | ErrorClass::Unauthorized
        )
    }
}

/// Normalized retrieval request (§9).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RetrievalRequest {
    pub url: String,
    #[serde(default = "default_op")]
    pub operation: Operation,
    #[serde(default = "default_max_bytes")]
    pub max_bytes: usize,
    /// Requested backend: "auto" or a specific candidate id (§15).
    #[serde(default = "default_auto")]
    pub backend: String,
    /// Allow fallback down the ladder on eligible failures (§15).
    #[serde(default = "default_true")]
    pub allow_fallback: bool,
}

fn default_op() -> Operation {
    Operation::Markdown
}
fn default_max_bytes() -> usize {
    2 * 1024 * 1024
}
fn default_auto() -> String {
    "auto".to_string()
}
fn default_true() -> bool {
    true
}

/// Normalized retrieval response (§9) — identical across backends.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RetrievalResponse {
    pub backend: String,
    pub backend_version: String,
    pub operation: Operation,
    pub requested_url: String,
    pub final_url: String,
    pub origin_status: Option<u16>,
    pub content_type: String,
    pub bytes: usize,
    pub truncated: bool,
    pub content: String,
    /// PNG screenshot as base64 when operation == screenshot.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub screenshot_b64: Option<String>,
    pub extraction_method: String,
    pub elapsed_ms: u128,
    /// Ordered list of (backend, outcome) attempts — fallback provenance (§10).
    pub attempts: Vec<AttemptRecord>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AttemptRecord {
    pub backend: String,
    pub outcome: String,
    pub error_class: Option<ErrorClass>,
    pub elapsed_ms: u128,
}

/// Health snapshot of one backend (§11).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BackendHealth {
    pub backend: String,
    pub state: String,
    pub recent_successes: u32,
    pub recent_failures: u32,
    pub ewma_latency_ms: Option<f64>,
    pub last_success_age_s: Option<u64>,
    pub last_error: Option<String>,
    pub last_error_class: Option<ErrorClass>,
    pub consecutive_failures: u32,
    pub cooldown_until_age_s: Option<u64>,
    pub installed: bool,
    pub running: bool,
    pub supports: Vec<String>,
    pub benchmark_rank: Option<usize>,
}

/// One scored candidate in a ranking (§8 normalization output).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RankedBackend {
    pub backend: String,
    pub score: f64,
    pub eligible: bool,
    pub reason: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Deadline {
    pub started: std::time::Instant,
    pub budget: Duration,
}

impl Deadline {
    pub fn new(budget: Duration) -> Self {
        Deadline {
            started: std::time::Instant::now(),
            budget,
        }
    }
    pub fn remaining(&self) -> Duration {
        self.budget.saturating_sub(self.started.elapsed())
    }
    pub fn elapsed_ms(&self) -> u128 {
        self.started.elapsed().as_millis()
    }
    pub fn is_exhausted(&self) -> bool {
        self.started.elapsed() >= self.budget
    }
}
