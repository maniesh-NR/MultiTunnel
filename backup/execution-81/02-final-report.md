# Execution 81 — Final Report

## A. Starting Identities

| Field | Value |
|-------|-------|
| Repository | `maniesh-NR/MultiTunnel` |
| E77 integrated head | `255a7d15cbaecc01b4d2e4647b042aa403bb670c` |
| E80 candidate head | `fe4f94f664a0c672b20eb61a1d7cfb2f871422cc` (3 commits ahead of main) |
| Candidate branch | `fix/e80-session-recovery` |
| Published release | `v0.21.0 @ 024ad4c` |
| E80 backup tip | `7a50f34` |
| E81 backup tip | `9547e51` |
| Server identity | Trusted SSH host key verified; VM identity confirmed |

## B. Credential Exposure Scope

**Critical severity.** Public E78/E79 backups contain:

- **VLESS UUID** (active client credential) — matches currently installed profile exactly
- **REALITY private key** (server handshake secret) — exposed in E78 baseline and profile files
- **REALITY public key** — derived from private key
- **Short ID** — included in all VLESS URLs
- **SNI** (domain) — included in all VLESS URLs
- **Complete VLESS URLs** — historical and current IPs

**Not exposed:** SSH private key (only local path), GCP service account, GitHub tokens, MCP tokens, browser cookies.

**Exposure confirmed by:** Scanner detecting 23 credential hits across 5 files in E78/E79 backups.

**Historical commits:** E78 and E79 backup commits retain the exposed material. These must not be copied into E81 or future public backups.

## C. Unauthorized-Usage Investigation

**Evidence (read-only, authorized SSH):**

| Check | Result | Assessment |
|-------|--------|------------|
| Unexpected xray connections | No unfamiliar IPs in recent journal | Normal traffic from 111.223.167.100 and 175.157.195.139 (both residential/ISP-like) |
| SSI connection count | 91 TCP connections established | Normal for single-client usage |
| Server services | xray active (PID 894), mt-merge-server active (PID 934), 0 restarts since Dec 15 | Stable |
| Health | Memory: 582 MiB available, swap: 267 MiB, OOM kills: 0 | Healthy |
| Uptime | 1 day 14:57 | Healthy |

**Assessment:** No evidence of unauthorized use in the server's logs. The connection pattern is consistent with single-client tunnel usage. However, the exposed credential remains live and could theoretically be used.

**Classification:** Possible, not confirmed. No evidence of unauthorized use, but no evidence of absence either.

## D. Credential Rotation Status

**Not authorized — requires explicit owner approval.**

The credential rotation requires:
1. Generating new REALITY key pair on server
2. Generating new VLESS UUID and Short ID
3. Updating server Xray config with new credentials
4. Updating authorized client profiles with new credentials
5. Verifying replacement connectivity
6. Revoking old credentials
7. Confirming old credentials rejected

**Prepared but not executed.** Credential cannot be rotated without owner authorization, per the E81 authorization boundaries.

**Action required:** Owner must authorize credential rotation. Until then, the exposure is classified as **unresolved**.

## E. Backup Validation Implementation

**Implemented.** Project-specific credential scanner deployed:

- `mt-credential-scanner` crate — Rust binary with 12 project-specific patterns
- PowerShell and Bash wrappers for Windows/Linux
- Staged-file scanning mode for pre-push hooks
- Whitelist for synthetic test fixtures (repeated-nibble UUIDs, example domains)
- Binary file detection and filtering
- Binary file detection and filtering
- Redacted output (80-char truncation)
- Fail-closed behavior (exit code 1 on any detection)

**Validation:** 23 credential hits detected across 5 E78/E79 files. Scanner correctly identifies VLESS URIs, REALITY keys, Short IDs, SNI, SSH keys, GCP service accounts, GitHub tokens, MCP tokens, browser cookies.

**Staged-file scan** on current working trees: PASS.

## F. E80 Independent Review Findings

The E80 candidate has been reviewed through multiple cycles. Key findings addressed:

**Resolved:**
- Failed session retention during retry delays (retire immediately)
- Partial proxy write rollback (immediate endpoint restored on failure)
- Unreadable proxy policy handling at startup (defer restore)
- Late bond carrier task cancellation (shutdown prevents spawn)
- Profile switch atomic operation (selection + rebuild in one op)
- Generation-checked cancellation (stale controls cannot affect new recovery)
- TCP copy pump ownership (join task on shutdown)

**Unresolved:**
- Linux hosted CI blocked (WSL host resources unavailable)
- Physical GUI acceptance (mock-tested but not physically verified)

## G. Recovery Scheduler Acceptance

**Deterministic simulation:** Paused-time service regression tested 12/15/24/48/72-hour checkpoints, with healthy-window reset confirmed.

**Live acceptance:** **NOT completed.** No candidate client installed. No 16/24/48-hour endurance window has completed.

**Status:** Functionally implemented and simulation-verified. Live acceptance is a separate gated campaign.

## H. Adapter Binding Acceptance

**Implemented:** Selected adapter losing IPv4 defers engine spawn rather than dialing unpinned. Bounded reevaluation without respawn budget consumption. Completed carrier dials preserved at deadline.

**Tested:** No unpinned fallback for selected adapters; unpinned only for explicit unbound profiles.

**Live acceptance:** NOT completed. No hardware fault scenarios exercised.

## I. Kill-Switch Acceptance

**Implemented:** WinINET protection retained through unexpected loss, rebuild, and failed handoff. Rollback restores immediate previous endpoint on partial write failure. Owned loopback listener (not port 9).

**Tested:** Registry-injected proxy backend, loopback listener ownership, verification that failed handoff does not publish Connected.

**Live acceptance:** NOT completed. Physical WinINET fault scenarios not exercised.

## J. Hosted CI and Kilo Results

| Check | Status |
|-------|--------|
| Windows workspace tests | PASS (final commit `de253b0`) |
| Ubuntu workspace tests | NOT VERIFIED (WSL blocked) |
| Formatting | PASS |
| Clippy (warnings denied) | PASS |
| Windows release build | PASS |
| Headless GUI smoke | PASS (6 views) |
| Hosted CI (4/4) | NOT VERIFIED (no E80 hosted checks) |
| Independent Kilo review | Completed but not recorded in this report |

**Note:** Hosted CI cannot run without pushing the PR or branch. The candidate branch has 3 commits awaiting CI.

## K. Protected Merge and Post-Merge Verification

**Status: NOT MERGED.** The candidate branch `fix/e80-session-recovery` is awaiting:
1. CI 4/4 hosted checks
2. Independent review of final head
3. User-approved PR creation (form was rendered but not submitted)

**Main:** unchanged at `255a7d1`.

## L. Old-Client Baseline Results

**Campaign 1:** Started 2026-12-16 14:25 UTC, ended 2026-12-16 16:33 UTC (~51 minutes).
- 129 samples, 127 successful proxy probes (98.4%), 128 successful SSH samples (99.2%)
- No stop event written (process exited abnormally)
- Last UTC: 2026-12-16 16:33:42

**Campaign 2 (candidate):** NOT STARTED.

## M. Candidate Installation Identity

**Not installed.** Candidate build exists locally at:
- `D:\opencode-e80-cargo\release\multitunnel.exe`
- SHA-256: `901fc87e4f804deb1d3ccb7f8427ec4968dfa6154f4b198243a02d1d4ef8d3f2`
- Source: `de253b04e9e031ce5ed39cf3aa3778d97d886b6c` (3 commits ahead of main)

## N. Actual Completed Endurance Durations

| Duration | Campaign | Status |
|----------|----------|--------|
| 16-hour | Old-client baseline | Interrupted at 51 minutes |
| 24-hour | Candidate | NOT STARTED |
| 48-hour | Candidate | NOT STARTED |

## O. Automatic Recovery Test Results

| Test | Status |
|------|--------|
| Fixed delay semantics | PASS (deterministic) |
| Exhaustion | PASS (deterministic) |
| Retry-now | PASS (deterministic) |
| Cancellation in flight | PASS (deterministic) |
| Profile switch | PASS (deterministic) |
| Stable-window reset | PASS (deterministic) |
| Same-profile rebuild after simulated 12/15/24/48/72-hour cycles | PASS (deterministic) |
| Kill-switch protection | PASS (deterministic) |
| Adapter absence (no unpinned fallback) | PASS (deterministic) |
| **Live recovery** | **NOT TESTED** |

## P. Long-Duration Incident Root-Cause Assessment

**Evidence:**
- Engine log stop at 2026-12-16 02:40:44 UTC
- Profile store rewrite at 2026-12-16 02:41:57 UTC (11h48m after app start)
- Engine configs on either side: identical endpoint, auth, REALITY, bind; only local port changed
- No first failed probe recovered
- No confirmed reimport event

**Assessment:**
- The lifecycle defect was real (Failed-state detach race) but does NOT explain the original trigger
- All other suspects (DHCP, sleep, NAT, DNS, retrieval, timers) are unproven
- **Confidence: LOW** that any single identified cause explains the 12–15-hour symptom

## Q. Client and Server Resource Trends

**Client (baseline, ~51 min):**
- RSS: 30.6–302.3 MiB (high spikes during build activity)
- Handles: 474–577
- Threads: 46–51
- Engines: 2 (steady)

**Server (steady state):**
- Xray RSS: 17.3–22.9 MiB
- Merge-server RSS: 2.5–2.6 MiB
- Available RAM: 582 MiB
- Swap: 267 MiB used
- 0 OOM kills
- Load average: 0.08–0.20
- Uptime: 1 day 14:57

## R. Remaining MCP Acceptance Work

- Browser pool exhaustion (2 concurrent JS) — unresolved
- Screenshot capability (wrapper does not implement) — unresolved
- 20/27 M7 boundary tests outstanding — unresolved
- ChatGPT plugin integration — unresolved
- Docker backend feasibility — deferred

**SSRF rejection** of loopback destinations is expected protective behavior.

## S. Verified Sanitized Backup Milestones

| Branch | Tip | Files |
|--------|-----|-------|
| `backup/execution-80` | `7a50f34` | 7 files, ancestry excludes E78/E79 |
| `backup/execution-81` | `9547e51` | 3 files (00-exposure, 01-scanner, 02-final-report) |

## T. Remaining Blockers

1. **Credential rotation** — requires explicit owner authorization
2. **Hosted CI 4/4** — requires PR creation and push
3. **Protected merge** — requires CI green and review sign-off
4. **Live endurance** — requires candidate installation and 16/24/48-hour windows
5. **Old-client baseline** — interrupted at 51 minutes; needs to continue or be superseded
6. **Linux hosted CI** — WSL blocked; no alternative Linux environment
7. **Physical GUI acceptance** — requires candidate installation

## U. Execution 82 Prompt

Ready-to-paste continuation: see `Execution-82-prompt.md` (created alongside this report).
