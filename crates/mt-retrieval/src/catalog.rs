//! E75 static candidate catalog (§2/§13/§14): identity, pinned version,
//! license, deployment identity and advertised capabilities for all nine
//! candidates. Upstream-documented facts live here; MEASURED facts are
//! attached at runtime from the benchmark report (ranking.rs).

use crate::types::{BackendId, CapabilitySet};
use serde::{Deserialize, Serialize};

/// Static description of one evaluated candidate.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CandidateInfo {
    pub id: String,
    pub name: String,
    pub repo: String,
    pub pinned_version: String,
    pub license: String,
    pub license_class: String,
    pub description: String,
    pub deploy: String,
    pub default_port: u16,
    pub caps: CapabilitySet,
    /// Provisional classification from M2 feasibility review (§19); final
    /// classification is attached after benchmarks/security acceptance.
    pub provisional: String,
}

pub fn catalog() -> Vec<CandidateInfo> {
    vec![
        CandidateInfo {
            id: BackendId::Flaresolverr.as_str().into(),
            name: "FlareSolverr".into(),
            repo: "https://github.com/FlareSolverr/FlareSolverr".into(),
            pinned_version: "v3.5.2".into(),
            license: "MIT".into(),
            license_class: "permissive".into(),
            description: "Reference Cloudflare-bypass session API (/v1). Loopback-only raw browser control; gateway is the sole authenticated entry point.".into(),
            deploy: "docker ghcr.io/flaresolverr/flaresolverr:v3.5.2".into(),
            default_port: 8191,
            caps: CapabilitySet {
                http_fetch: true, browser_render: true, screenshots: false, markdown: false,
                json: true, xml: true, extract: true, native_mcp: false, flaresolverr_compat: true,
            },
            provisional: "APPROVED WITH RESTRICTIONS (loopback-only, never bundled)".into(),
        },
        CandidateInfo {
            id: BackendId::Trawl.as_str().into(),
            name: "TRAWL".into(),
            repo: "https://github.com/germondai/trawl".into(),
            pinned_version: "v2.0.0".into(),
            license: "AGPL-3.0".into(),
            license_class: "copyleft-network (separate service only; never bundled)".into(),
            description: "Challenge-aware retrieval with FlareSolverr-compatible /v1 and native MCP (/mcp, Streamable HTTP) plus documented publicOnly destination restriction.".into(),
            deploy: "docker ghcr.io/germondai/trawl:2.0.0 (MCP_ENABLED=true)".into(),
            default_port: 8191,
            caps: CapabilitySet {
                http_fetch: true, browser_render: true, screenshots: true, markdown: true,
                json: true, xml: true, extract: true, native_mcp: true, flaresolverr_compat: true,
            },
            provisional: "APPROVED WITH RESTRICTIONS (AGPL; separate service)".into(),
        },
        CandidateInfo {
            id: BackendId::Byparr.as_str().into(),
            name: "Byparr".into(),
            repo: "https://github.com/ThePhaseless/Byparr".into(),
            pinned_version: "v3.1.1".into(),
            license: "GPL-3.0".into(),
            license_class: "copyleft (separate service only; never bundled)".into(),
            description: "FlareSolverr-style /v1 browser-session API on port 8191.".into(),
            deploy: "docker ghcr.io/thephaseless/byparr:v3.1.1".into(),
            default_port: 8191,
            caps: CapabilitySet {
                http_fetch: true, browser_render: true, screenshots: false, markdown: false,
                json: true, xml: true, extract: true, native_mcp: false, flaresolverr_compat: true,
            },
            provisional: "APPROVED WITH RESTRICTIONS (GPL; loopback-only)".into(),
        },
        CandidateInfo {
            id: BackendId::Solverr.as_str().into(),
            name: "Solverr".into(),
            repo: "https://github.com/unseensnick/Solverr".into(),
            pinned_version: "v1.9.2".into(),
            license: "GPL-3.0".into(),
            license_class: "copyleft (separate service only; never bundled)".into(),
            description: "Small FlareSolverr-compatible solver service on port 8191 (low upstream activity — 25 stars).".into(),
            deploy: "docker ghcr.io/unseensnick/solverr:v1.9.2".into(),
            default_port: 8191,
            caps: CapabilitySet {
                http_fetch: true, browser_render: true, screenshots: false, markdown: false,
                json: true, xml: true, extract: true, native_mcp: false, flaresolverr_compat: true,
            },
            provisional: "APPROVED WITH RESTRICTIONS (GPL; maturity watch)".into(),
        },
        CandidateInfo {
            id: BackendId::Scrapling.as_str().into(),
            name: "Scrapling".into(),
            repo: "https://github.com/D4Vinci/Scrapling".into(),
            pinned_version: "v0.5.3".into(),
            license: "BSD-3-Clause".into(),
            license_class: "permissive".into(),
            description: "Python scraping engine (Playwright optional, HTTP mode without browser); native MCP server. Benchmarked via supervised local adapter service.".into(),
            deploy: "pip venv service wrapper (supervised)".into(),
            default_port: 28197,
            caps: CapabilitySet {
                http_fetch: true, browser_render: true, screenshots: true, markdown: true,
                json: true, xml: true, extract: true, native_mcp: true, flaresolverr_compat: false,
            },
            provisional: "APPROVED".into(),
        },
        CandidateInfo {
            id: BackendId::Crawl4ai.as_str().into(),
            name: "Crawl4AI".into(),
            repo: "https://github.com/unclecode/crawl4ai".into(),
            pinned_version: "v0.9.6".into(),
            license: "Apache-2.0".into(),
            license_class: "permissive".into(),
            description: "LLM-oriented crawler (Playwright/Chromium) with markdown/JSON extraction and self-hosted MCP server. Benchmarked via supervised local adapter service.".into(),
            deploy: "pip venv service wrapper (supervised)".into(),
            default_port: 28198,
            caps: CapabilitySet {
                http_fetch: true, browser_render: true, screenshots: true, markdown: true,
                json: true, xml: false, extract: true, native_mcp: true, flaresolverr_compat: false,
            },
            provisional: "APPROVED".into(),
        },
        CandidateInfo {
            id: BackendId::Firecrawl.as_str().into(),
            name: "Firecrawl".into(),
            repo: "https://github.com/firecrawl/firecrawl".into(),
            pinned_version: "v2.11.0".into(),
            license: "AGPL-3.0".into(),
            license_class: "copyleft-network (separate service only; never bundled)".into(),
            description: "Self-hosted scrape API (/v1/scrape, port 3002, self-issued API key) + separate MCP server. Heavy compose deployment (app+redis+playwright).".into(),
            deploy: "docker compose @ v2.11.0".into(),
            default_port: 3002,
            caps: CapabilitySet {
                http_fetch: true, browser_render: true, screenshots: true, markdown: true,
                json: true, xml: false, extract: true, native_mcp: true, flaresolverr_compat: false,
            },
            provisional: "APPROVED WITH RESTRICTIONS (AGPL; resource-heavy)".into(),
        },
        CandidateInfo {
            id: BackendId::Browserless.as_str().into(),
            name: "Browserless".into(),
            repo: "https://github.com/browserless/browserless".into(),
            pinned_version: "v2.66.0".into(),
            license: "SSPL-1.0 OR commercial".into(),
            license_class: "restrictive (internal owner-operated use only; not distributable)".into(),
            description: "Chromium-as-a-service REST/WS/CDP on port 3000 with token auth; /scrape and /screenshot; native MCP server. Raw CDP stays loopback-only.".into(),
            deploy: "docker ghcr.io/browserless/chromium:v2.66.0".into(),
            default_port: 3000,
            caps: CapabilitySet {
                http_fetch: true, browser_render: true, screenshots: true, markdown: true,
                json: true, xml: true, extract: true, native_mcp: true, flaresolverr_compat: false,
            },
            provisional: "APPROVED WITH RESTRICTIONS (SSPL/commercial; loopback+token only)".into(),
        },
        CandidateInfo {
            id: BackendId::Fastcrw.as_str().into(),
            name: "fastCRW".into(),
            repo: "https://github.com/fastcrw/crw".into(),
            pinned_version: "v0.56.0".into(),
            license: "AGPL-3.0 (MCP server); SDKs MIT".into(),
            license_class: "copyleft-network (separate process only; never bundled)".into(),
            description: "npm MCP crawler (crw-mcp, stdio) — HTTP-oriented, no browser engine; cold start per spawn is its dominant cost.".into(),
            deploy: "npx crw-mcp@0.56.0 (supervised stdio process)".into(),
            default_port: 0,
            caps: CapabilitySet {
                http_fetch: true, browser_render: false, screenshots: false, markdown: true,
                json: true, xml: true, extract: true, native_mcp: true, flaresolverr_compat: false,
            },
            provisional: "APPROVED WITH RESTRICTIONS (AGPL; HTTP-only)".into(),
        },
    ]
}

pub fn candidate(id: BackendId) -> Option<CandidateInfo> {
    catalog().into_iter().find(|c| c.id == id.as_str())
}
