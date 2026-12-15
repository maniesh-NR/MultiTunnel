# Execution 75 � Retrieval Backend Evaluation + MCP Gateway + MultiTunnel Web Access Companion

Checkpoint: C:\Users\Maniesh\multitunnel-checkpoint-75-retrieval-gateway (04-gcp-local is LOCAL-ONLY, never pushed).
Worktree: C:\Users\Maniesh\multitunnel-75-retrieval @ feat/e75-retrieval-gateway (from origin/main 42df369).
Backup worktree: C:\Users\Maniesh\multitunnel-75-backup @ backup/execution-75.

## Milestones
- M1: initial sealed checkpoint + backup/execution-75 milestone 1 (state: main 42df369, PR #19 sole open, tags v0.20.0@a95ff834 / v0.21.0@024ad4c, VM 2vCPU/952MB/8.0GB free, xray:443 + mt-merge-server:7443 v0.21.0 524ed9a7... active and preserved).
- M2: candidate feasibility inventory (9 repos: identity/license/release/maintenance/API).
- M3: isolated VM installs + standardized benchmark campaign (owner-controlled fixtures only).
- M4: eligibility gates + normalized scoring + global/operation-specific rankings.
- M5: common adapter interface + authenticated MCP gateway + fallback ladder + supervisor (VM deploy).
- M6: MultiTunnel client Settings->Advanced->Web Access Companion UI + config persistence.
- M7: security acceptance (SSRF/metadata/private-range, auth, loopback-only bind, untrusted content).
- M8: E2E acceptance + independent review + protected PR(s) + verified backups + final report + E76 prompt.

## Hard boundaries (NO-list enforced)
No circumvention of destination access controls; benchmark destinations = owner-controlled fixtures only.
No public unauthenticated proxy (gateway binds 127.0.0.1, token auth). No transparent HTTPS interception.
No Xray / mt-merge-server / compression changes. No version bump, no release, no branch-protection change.
No paid subscriptions, no resizing. No credentials in reports/backups. PR #19 preserved.

## Milestone 3 status (backup/execution-75 @ this commit)
- M3 IN PROGRESS: harness + VM run1/run2 evidence in 03-bench/ (see 03-bench/BENCH-NOTES.md).
  Run1 exposed a harness bug (probe URLs missing http:// scheme); fixed for run2.
  Campaign 2 running on the VM: flaresolverr/byparr resource-bound under the 700m container cap
  on the swapping 952MB VM (2400s bench caps); firecrawl DEFERRED (root compose needs
  foundationdb/rabbitmq/redis + source builds; infeasible on authorized hardware; no resizing).
  Local bench token string redacted from all artifacts; no credentials in backups.

## Milestone 4 status (backup/execution-75 @ this commit)
- M3 COMPLETE (campaigns 1-7 archived; best-of assembly in 03-bench/results-final).
- M4 COMPLETE for available data: gates + normalized scoring + global/per-op rankings in
  04-ranking/ (e75.ranking.json = the copy embedded in crates/mt-retrieval/ranking/ and
  shipped as deploy-gateway/ranking.json; e75.raw.json + RANKING.md = evidence).
  Dispositions: flaresolverr APPROVED (only candidate passing the correctness gate, 1/44);
  trawl/byparr/solverr/browserless/crawl4ai/fastcrw REJECTED (0% on owner-controlled
  fixtures; fastcrw additionally hard-SSRF-denies loopback with no allowlist knob);
  firecrawl DEFERRED (compose infeasible on authorized 2vCPU/952MB VM, no resizing);
  scrapling pending run8 with pinned scrapling[fetchers]==0.5.4 (dependency chain fully
  resolved from upstream metadata; VM sshd banner stall blocks the run for now).
- Weight sensitivity: top-3 stable under latency+50%/correctness-50%.
- Harness hardened: interruption-tolerant run_campaign.sh + e75-campaign@.service
  (unique run id, atomic meta json with pid/start/end/exit, incremental results,
  E75_SKIP_EXISTING resume); bench token redacted everywhere (verified NONE leak).
- Code on feat/e75-retrieval-gateway: a1b7f6f (embedded ranking fallback + robust
  mt-bench-report IO) + 5c396ca (refreshed ranking). fmt/clippy -D warnings/tests green.
- VM sshd banner stall since ~05:00 (TCP/ICMP/443 fine): long retry loop running;
  run8 + M5 deploy + M7 verify queued behind recovery.

## Milestone 4b — binary smoke fixes (feat/e75-retrieval-gateway @ 14c23d7, pushed)
- Local end-to-end smoke of the actual mt-retrieval-gateway/mt-companion
  binaries against a loopback fixture + wrapper: 26/26 PASS
  (see 05-integration/SMOKE-E75.md).
- Fixes committed: enabled:false backends no longer installed/laddered;
  runtime ladder = all measured backends in benchmark rank order restricted
  to enabled (eligible lead); non-canonical IP literals denied unless the raw
  spelling is allowlisted; IPv6 bracket handling. Tests +fmt/clippy green.
- PR #35 head moved 5c396ca -> 14c23d7; CI reruns on the new head.
- VM sshd still stalled (banner timeout; 50+ bounded retries): run8 (scrapling
  pinned rerun), M5 gateway deploy, M7 verify remain queued.

## SEAL — Execution 75 closed 2026-12-15
- PR #35 merged expected-head 14c23d7 -> main f7a56258 (CI 4/4 + Kilo Code Review green).
  Open PRs: only #19. Tags v0.20.0/v0.21.0 untouched. Prod xray 2725ccb6... /
  mt-merge-server OFF untouched.
- Dispositions: flaresolverr APPROVED (1/44); trawl/byparr/solverr/browserless/crawl4ai/
  fastcrw REJECTED (fastcrw = hard SSRF blocklist, terminal); firecrawl DEFERRED
  (compose infeasible on authorized VM); scrapling BLOCKED (dep chain pinned, VM sshd
  stall prevented run8).
- Backup branch sealed at this commit; readback-verified (blobs + secret scan NONE).
- Final report: 05-integration/REPORT-E75.md. Next prompt: 05-integration/E76-PROMPT.md.
- Blocker: VM sshd banner stall since ~05:00 (kernel answers TCP/ICMP only); run8,
  M5 deploy, M7 VM verify queued for E76 when the VM answers.
