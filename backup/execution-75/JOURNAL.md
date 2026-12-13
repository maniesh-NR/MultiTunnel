# Execution 75 — Retrieval Backend Evaluation + MCP Gateway + MultiTunnel Web Access Companion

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
