# E76 Final Report — Incidents A–F remediation (execution 76)

Date: 2026-12-15. Branch `fix/e76-incident-ab` (38e2783, 8fa04fc). PR #36
(open, base `main` @ f7a5625, head @ 8fa04fc). Backup: `backup/execution-76`
@ 6cf2691 (milestone 09). Status: **A/B/C code fixes complete + verified;
D/§9/§10 dispositioned; runtime remediation + campaign 8 / M5 / M7 / live
checks BLOCKED (VM unreachable).**

> Sanitized: no server addresses, credentials, or cookies. Raw logs stay
> local-only (checkpoint `00-evidence/raw`).

## 1. Evidence located and preserved (previously "not found")

The 13 supplied diagnostic/Xray logs were located on disk
(`AppData\Roaming\MultiTunnel\logs`) and preserved immutably with SHA256 in
the checkpoint `00-evidence/raw/` (26 files: the two named diagnostics, all
engine logs, engine state JSONs from the 12-14/15 window; read-only).
Sanitized analysis in `01-incident-evidence/` (`engine-log-analysis.md`,
`E76-C-D-9-10-disposition.md`). Raw logs are NOT published.

Reconciled counts (sanitized): ~17,245 TCP records total (~17,233
engine-only; the brief's 77/17,233 are raw counts — intentional vs
auto-recovery restarts not separated), 5 REALITY cert warnings, 40×10048,
6 APIPA bind failures, ~77 spawn markers, 3 aborted first-link probes, and
a measured **+6h30m** header-vs-embedded-Xray offset (both timestamp
sources preserved; no silent tz assumption).

## 2. Incident-by-incident (historical vs current; confirmed vs hypothesis)

- **A — APIPA bind source.** LOG: Ethernet pinned to APIPA 169.254.20.53 →
  Xray bind fail, Wi-Fi live (v0.19.1 diagnostic; 6 APIPA bind-failure
  markers across logs). SOURCE-CONFIRMED: `resolve_bonded`/`AdapterBindSource`
  used `ipv4.first()` which can be APIPA. **FIXED** (bind_ip non-APIPA
  preference, APIPA-only skip, no unpin). Deterministic tests added. Current
  main is fixed; runtime confirmation on the VM still BLOCKED.
- **B — degraded connect.** LOG: v0.21.0 per-connection mode probed only
  `links.first()` (Wi-Fi) and aborted all 3 when Wi-Fi failed though
  Ethernet was healthy (3 aborted probes). SOURCE-CONFIRMED:
  `connect_flow` probed `links.first()` only and aborted all. **FIXED**
  (pre-bind all-link probe + pure `plan_links`: bond → per-conn degraded →
  fail only if all; before any listener binds). Tests: degraded connect with
  1 dead link succeeds; all-dead fails without listeners. Current main
  fixed; runtime BLOCKED.
- **C — port conflict / single instance.** LOG: HTTP 30080 → 10048 ×20 →
  connect failed (v0.19.1; 40 markers). No single-instance guard existed
  (H4 parked). **FIXED**: lock-file guard (PID liveness, stale reclaim) on
  gui/connect/tray; address-in-use bind errors now surface port +
  best-effort owner PID (Windows netstat, read-only) and state the holder is
  NOT terminated; partial init releases the first-bound listener (tested).
  Runtime confirmation BLOCKED.
- **D — REALITY "received real certificate".** LOG: 5 warnings on one
  connection ID (4019482745) within ~8s (embedded time), one engine log.
  **HYPOTHESIS, not confirmed MITM** (could be redirect/legit cert change).
  Per §D: NO auth weakening, no cert-validation disabling, no secret
  rotation. Disposition: verify when VM reachable (compare cert chain to
  expected REALITY pubkey/SNI). No code change (correctly not inferred from
  the warning alone).
- **E — (no independent code change required by the supplied logs; folded
  into the C/D disposition and the §9 classification).**
- **F — engine restarts / TCP counts.** The 77 spawns / 17,233 TCP are raw
  counts (intentional vs auto-recovery not separated). SOURCE-CONFIRMED:
  `mt-engine` already has bounded recovery (budget 5, backoff 1s→30s,
  Degraded, structured reasons) + S24 bind-fail self-heal → **no F code
  change needed**. Do not restart healthy engines for another adapter's
  failure (the per-link B fix preserves this).

## 3. GCP health

SSH: CONNECTION TIMEOUT (no TCP accept; progressed from E75 banner stall);
68/68 bounded attempts failed. gcloud compute API: SERVICE_DISABLED (no
infra-management API access). Not assumed destroyed. No retry loops (bounded
only). Blocks runtime root-cause evidence/remediation, campaign 8, M5 deploy,
M7 live acceptance, live companion/prod checks, plugin install, prod health
re-verify.

## 4. Adapter fix / degraded mode / port-conflict / REALITY / engine lifecycle

- Adapter fix: A (non-APIPA bind, APIPA-only skip, no unpin, private IPv4
  kept). Degraded mode: B (≥1 healthy → connect; all-dead → fail before
  bind; stream→per-conn fallback preserved; transport/routing/cancellation/
  replay invariants preserved; no S26/S29 reopen without evidence).
- Port-conflict: C (guard + diagnostics + rollback; no auto-terminate).
- REALITY: D (documented, no action, hypothesis).
- Engine lifecycle: F (already bounded/structured; no change; kill-on-drop
  covers connect-abort engine rollback).

## 5. Regression / review / integration

- `cargo test --lib` 199/199; `-p mt-net` 69/69; main bin 8/8; e2e 2/2;
  doc 0. clippy `--all-targets -- -D warnings` clean (root + mt-net);
  `fmt --check` clean; Windows release build OK (4m20s).
- New tests: plan_links (2), incident_b degraded/all-dead (2),
  single_instance conflict/stale (2), bind-conflict owner-PID (1),
  partial-init rollback (1).
- PR #36 open (expected-head merge after CI 4/4 + independent review).
  PR #19 untouched. No tags/releases moved. No firewall/resize/recreate, no
  production compression changes, no interception/circumvention/public
  proxies. E74/E75 boundaries preserved (main f7a5625, backup f025e65,
  v0.21.0 @ 024ad4c). Kilo independent review + hosted CI 4/4 pending on
  PR #36.

## 6. MCP status / checkpoints / backups

- GitHub: PR #36 created (API). Backup milestones 00–08 + 09 published and
  readback-verified (remote==local, blobs match, secret scan NONE). Milestone
  10 (this report + E77 prompt) published below.
- Checkpoints: `multitunnel-checkpoint-76-retrieval-deployment` (immutable:
  00-initial, 00-evidence/raw with SHA256, 01-incident-evidence,
  06-audit, 06-plugin, 05-integration/REPORT-E76.md, E77-PROMPT.md,
  E76-JOURNAL.md); `multitunnel-76-backup` @ backup/execution-76.
- Blocked: VM down (SSH timeout, compute API disabled) → all runtime/
  campaign/M5/M7/live items. §12 gate: browser campaigns NOT resumed until
  VM headroom + tunnel stability established.