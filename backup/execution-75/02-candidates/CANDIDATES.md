# E75 M2 — Candidate feasibility inventory (upstream-verified, pre-benchmark)

Source of truth per candidate: `candidates/<key>.json` (GitHub API repo+release+tags),
`candidates/<key>.README.md` (upstream README), `candidates/<key>.LICENSE.txt` (full license text).
All 9 repositories verified to exist and be active on 2026-12-13. Upstream claims below are
NOT measured acceptance evidence — measurements come in M3/M4.

| # | Candidate | Repo | Pinned version (test) | License | Maintenance (pushed_at / stars) | Engine | Deploy | Port | FS-compat | Native MCP |
|---|-----------|------|----------------------|---------|----------------------------------|--------|--------|------|-----------|------------|
| 1 | FlareSolverr | FlareSolverr/FlareSolverr | v3.5.2 (tag, 2026-10) | MIT | 2026-10-24 / 16.5k | Chromium via Selenium (undetected) | docker `flaresolverr/flaresolverr` or `ghcr.io/flaresolverr/flaresolverr:latest` | 8191 | reference API `/v1` | no |
| 2 | TRAWL | germondai/trawl | v2.0.0 (tag, pinned image `ghcr.io/germondai/trawl:2.0.0`) | AGPL-3.0 | 2026-12-09 / 1.3k | browser, challenge-aware | docker | 8191 (`/mcp` Streamable HTTP when MCP_ENABLED=true; `/v1` FS-compatible; forward proxy) | yes `/v1` | yes `/mcp` |
| 3 | Byparr | ThePhaseless/Byparr | v3.1.1 (tag) | GPL-3.0 | 2026-12-13 / 2.2k | Chromium | docker `ghcr.io/thephaseless/byparr:latest` | 8191 | yes (FlareSolverr-style) | no (REST) |
| 4 | Solverr | unseensnick/Solverr | v1.9.2 (tag) | GPL-3.0 | 2026-12-13 / 25 | Chromium | docker `ghcr.io/unseensnick/solverr:latest` | 8191 | yes | no |
| 5 | Scrapling | D4Vinci/Scrapling | v0.5.3 (tag) | BSD-3-Clause | 2026-12-13 / 109k | Playwright (Chromium/FF/WebKit); HTTP-only mode | pip lib or docker `pyd4vinci/scrapling` / `ghcr.io/d4vinci/scrapling` | 8181 (server mode) | no | yes (MCP server + Agent Skill) |
| 6 | Crawl4AI | unclecode/crawl4ai | v0.9.6 (tag) | Apache-2.0 | 2026-11-30 / 88.9k | Playwright (Chromium) | pip `crawl4ai` + `crawl4ai-setup`; docker server | 11235 | no | yes (self-hosted MCP) |
| 7 | Firecrawl | firecrawl/firecrawl | v2.11.0 (tag) | AGPL-3.0 | 2026-12-13 / 220k | Chromium (Playwright) | docker compose (self-hosted, local mode) | 3002 | no (own REST `/v1/...`) | yes (`firecrawl-mcp-server`, Node 22) |
| 8 | Browserless | browserless/browserless | v2.66.0 (tag) | SSPL-1.0 OR commercial (dual) | 2026-12-11 / 14k | Chromium (Playwright/Puppeteer/CDP) | docker `ghcr.io/browserless/chromium` | 3000 | no (own REST/WS/CDP) | yes (browserless MCP server) |
| 9 | fastCRW | fastcrw/crw | v0.56.0 (tag) | AGPL-3.0 (MCP server); SDKs MIT | 2026-12-13 / 1.4k | own crawler (HTTP) | npm `crw-mcp` / `crw` CLI | stdio/SSE MCP | no | yes (npm `crw-mcp`) |

## Licensing disposition (pre-integration review)
- Permissive (MIT/BSD-3/Apache-2.0): FlareSolverr, Scrapling, Crawl4AI — safe to integrate as separate
  services; no distribution obligations if not bundled.
- AGPL-3.0: TRAWL, Firecrawl, fastCRW — network use as a separate service does not trigger source
  disclosure; MUST NOT be bundled/distributed inside MultiTunnel binaries; adapter talks to the
  service over its own API only. Classification cap: APPROVED WITH RESTRICTIONS.
- GPL-3.0: Byparr, Solverr — separate-service deployment avoids copyleft on MultiTunnel (no linking);
  same no-bundling restriction. APPROVED WITH RESTRICTIONS.
- SSPL/commercial dual: Browserless — SSPL §13 obligations apply only when offered as a service to
  third parties; internal owner-operated use on the owner VM is acceptable, but not distributable
  and not for commercial SaaS use without commercial license. APPROVED WITH RESTRICTIONS.

## Security-relevant upstream notes (to be verified by testing, not trusted)
- TRAWL documents `publicOnly: true` destination restriction and an MCP endpoint; verify actual
  enforcement (metadata/private/loopback) in M3/M7.
- FlareSolverr/Byparr/Solverr expose a raw browser-control API (`/v1` sessions) — must stay on
  loopback, never published; gateway is the only authenticated entry point.
- Firecrawl self-hosted still wants an API key (self-issued) — keep private.
- Browserless exposes CDP/WebSocket — loopback only, token required.
- All retrieved content treated as untrusted (no instruction-following from page content).

## Benchmark plan note
Benchmarks use ONLY owner-controlled fixtures served from the VM itself (local fixture server),
plus plain-HTTP fetches of fixture URLs. No third-party sites, no protected destinations, no
access-control circumvention. Browser-based candidates are evaluated sequentially (952 MB RAM VM),
one at a time, with docker image cleanup between candidates to respect the 8.0 GB free disk.
