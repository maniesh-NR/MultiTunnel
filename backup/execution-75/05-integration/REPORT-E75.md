# Execution 75 — FINAL REPORT (sealed 2026-12-15)

Scope executed: evaluate all 9 self-hosted web-retrieval backends on the GCP VM against
owner-controlled fixtures only; build a modular authenticated MCP retrieval gateway with
a benchmark-derived fallback ladder + supervisor; add a MultiTunnel "Web Access
Companion" UI; integrate via a protected PR with verified backups.

## A. E74 preservation — VERIFIED
- PR #35 merged into main as f7a562586711184fa0703896020a00f0b72fbe9f (expected-head only,
  CI 4/4 green + Kilo Code Review green on head 14c23d7).
- Open PRs after merge: **only #19** (vibe/s28-ci-wedge-observability) — untouched, unmerged.
- Tags unchanged: v0.21.0 @ 024ad4c, v0.20.0 @ a95ff834 (and all older). No version bump,
  no new release, no branch-protection change.
- Prod (VM) was never modified: xray config sha256 2725ccb6…, mt-merge-server
  524ed9a7… :7443 unit OFF — re-check scripted in deploy-gateway/verify_gateway.sh.

## B. Nine candidate dispositions (fixture-only; no circumvention; no fabricated data)
| backend | license | disposition | evidence |
|---|---|---|---|
| flaresolverr v3.5.2 | MIT | **APPROVED** — only correctness-gate passer (1/44 warm ok; static marker @55.3s, rest 40–60s timeouts under the 700m cap on the swapping 952MB VM) | run3 |
| trawl 2.0.0 | AGPL | REJECTED (0/44; health 200, bench conn-refused) | run3 |
| byparr :latest | GPL | REJECTED (rc124, all timeouts, 0/44) | run3 |
| solverr :latest | GPL | REJECTED (health timeout/conn-reset, 0/44) | run3 |
| browserless v2.66.0 | SSPL | REJECTED (408 timeouts 31–35s, 0/44; SSPL internal-only anyway) | run3 |
| crawl4ai 0.9.6 | Apache-2.0 | REJECTED (rc124 ×2, 60–83s timeouts, 0/44) | run2/run5 |
| fastcrw crw-mcp@0.56.0 | AGPL | REJECTED — terminal destination denial: binary hardcodes an SSRF CIDR blocklist (127/8 etc.) with no owner allowlist; all 44 records "Access to 127.0.0.1 is not allowed" | run4 |
| firecrawl v2.11.0 | AGPL | **DEFERRED** — root compose needs foundationdb+rabbitmq+redis+source builds; infeasible on the authorized 2vCPU/952MB/28GB VM; resizing prohibited | campaign.jsonl |
| scrapling 0.5.4 | BSD | **BLOCKED (infra + deps)** — runs 3–7 hit missing modules one at a time (curl_cffi → playwright_blocker → patchright → browserforge); full pinned set `scrapling[fetchers]==0.5.4` + `scrapling install` + pip-freeze manifest prepared; final run8 could not start: VM sshd banner stall (see I) | runs 3–7 |

Gates before scoring: no warm data → DEFERRED; 0% success → REJECTED (correctness gate);
rc124 → eligible w/ partial note; license class recorded. Normalization defined pre-ranking
(min–max per metric over measured candidates; missing = 0, recorded). §8 weights:
correctness .30 / reliability .20 / latency .15 / RAM .10 / CPU .10 / session .05 /
MCP-compat .05 / maintenance .05. Sensitivity latency+50%/correctness−50%: top-3 STABLE.
Artifacts: 04-ranking/{e75.ranking.json, e75.raw.json, RANKING.md}; embedded copy at
crates/mt-retrieval/ranking/e75.ranking.json.

## C. Ranking (global; eligible first then score)
1. flaresolverr 92.1 (eligible) · then ineligible: solverr 54.9, trawl 50.0, byparr 44.7,
   browserless 44.6, fastcrw 35.0, crawl4ai 30.0, firecrawl 20.0 (DEFERRED), scrapling 0.0
   (blocked). Per-operation ladders in e75.ranking.json.

## D. Gateway (merged in PR #35, head 14c23d7)
- crates/mt-retrieval: one adapter trait over all 9 candidates (docker / process /
  mcp-stdio); loopback-only bind enforced at config load (127.0.0.1:17450); bearer on all
  endpoints except /healthz, sha256 constant-time compare, token via MT_RETRIEVAL_TOKEN or
  0600 MT_RETRIEVAL_TOKEN_FILE, --gen-token; never logged/serialized.
- SSRF policy at the network boundary: metadata 169.254.169.254 always denied; loopback/
  private/link-local denied unless owner-allowlisted (fixtures 127.0.0.1, 172.17.0.1,
  localhost); non-canonical IP literals (2130706433, 0x7f000001, 0177.0.0.1) denied unless
  the raw spelling is allowlisted; DNS-resolved zero addrs denied; redirect final-URL
  re-validated, content discarded on denial; retrieved content untrusted.
- Fallback ladder: benchmark-ranked over ENABLED backends; only
  Infrastructure/Unsupported/Timeout/InvalidResponse are fallback-eligible (bounded
  attempts, per-backend timeout, global deadline, concurrency cap, singleflight);
  DestinationDenied/DestinationRateLimited/PolicyDenied/Unauthorized are TERMINAL.
- Supervisor: lazy start, warm pool, idle retire, bounded restarts; protected_processes =
  xray, mt-merge-server, systemd — never touched.
- MCP: POST /mcp JSON-RPC (initialize/ping/tools/list/tools/call; tools webpage_fetch,
  webpage_backends), REST POST /fetch, GET /healthz, /admin/* (backends, ranking
  reset/override, health reset). Reachable via existing SSH port-forward; independent of
  the client toggle.
- mt-service WebCompanionSettings (default disabled) + mt-app Settings→Advanced "Web
  Access Companion" card; companion bin on 127.0.0.1:17451 returns 503 master_off while
  the master toggle is OFF and proxies to the gateway when ON.
- Tests: 10 integration + unit tests green; fmt/clippy -D warnings green; local binary
  smoke 26/26 PASS (05-integration/SMOKE-E75.md).

## E. Deployment (M5) — BLOCKED by VM infra (see I); package staged and validated
- 03-bench/deploy-gateway/: gateway.json (placeholder REDACTED-BENCH-TOKEN only),
  deploy_gateway.sh (generates real token.env 0600 VM-side via --gen-token + openssl,
  seds placeholder VM-locally, hard-fails if placeholder remains), verify_gateway.sh,
  mt-retrieval-gateway.service, ranking.json. upload_gateway.py is LOCAL-ONLY (not pushed).
- Linux release bins (zigbuild, post-fix): mt-retrieval-gateway 4803864 B sha256
  cdf4f7e9…, mt-companion 3985384 B 848c915e…, mt-bench-report 769760 B 1785ad71….

## F. Security acceptance (M7)
- Local binary smoke (the shipped binaries, loopback): 26/26 — 401 no/bad bearer; MCP
  ping/tools/list/tools/call; SSRF denials incl. numeric/hex literals; origin-500 terminal;
  allowlisted fixture fetch with backend+attempts provenance; admin/backends; companion
  503 master_off → proxying when ON; server MCP independent of the toggle.
- VM live probes (verify_gateway.sh incl. xray sha re-check + mt-merge-server OFF):
  BLOCKED — VM unreachable (I).

## G. PR / CI
- PR #35 feat/e75-retrieval-gateway → main, merged expected-head 14c23d7 → f7a56258.
  CI 4/4 success on the PR head (lint, test ubuntu, test windows, cross-check); Kilo Code
  Review success. PR #19 remains the sole open PR. Post-merge main CI running on the
  identical tree.

## H. Backups
- backup/execution-75 sealed at this commit: milestones 1–4b journaled
  (JOURNAL.md), 03-bench harness + vm-results + results-final, 04-ranking, deploy-gateway
  package, 05-integration SMOKE-E75.md + this report + E76-PROMPT.md.
  Readback-verified after every push (remote==local, all blobs match, secret scan NONE;
  the local-only upload_gateway.py was removed from the pushed tree).

## I. Blockers (recorded, not hidden)
- GCP VM sshd banner stall since ~2026-12-15 ~05:00 (TCP/22 connects; ICMP + TCP
  handshakes answered by the kernel; no SSH banner for 7h+, 80+ bounded retries;
  TLS/443 also hangs → application layer stalled, likely swap storm from the bench
  containers). gcloud compute API disabled → no serial console. No firewall/network
  change attempted (prohibited). Consequences: scrapling run8 (pinned full dependency
  set ready), VM gateway deploy (M5) and live VM security acceptance (M7) are queued
  behind recovery; harness is interruption-tolerant (run_campaign.sh + e75-campaign@.service,
  atomic meta, resume) so run8 can start with one SSH session when the VM answers.
- scrapling: exact blocker = ModuleNotFoundError chain across runs 3–7 (each fixed dep
  revealed the next; full set now pinned) + VM SSH stall preventing the confirming run.
- firecrawl: DEFERRED by resource infeasibility on the authorized VM (no resizing allowed).

## J. E76 prompt
See E76-PROMPT.md (this directory / backup tree) — ready to paste.
