# Execution 76 — FINAL REPORT (sealed 2026-12-15; infra-blocked items marked)

Resume of sealed E75 (main f7a56258, backup/execution-75 f025e65). Outcome: all
locally-actionable work completed and verified; remote work blocked by a GCP VM
infrastructure failure (SSH now CONNECTION TIMEOUT at TCP level; gcloud compute
API SERVICE_DISABLED). Per E76 §16 this is reported as a remaining blocker with
verified progress preserved, not as an indefinite wait.

## A. Infrastructure recovery outcome
BLOCKED (not recovered). SSH: CONNECTION TIMEOUT at TCP connect (no SYN-ACK),
progression from E75's banner stall (TCP-open/no-banner) to full TCP refusal.
No instance-status/resource inspection possible (compute API SERVICE_DISABLED).
No VM deletion/recreate/resize/firewall/SSH-policy changes (prohibited). No
remote remediation or termination performed (nothing actionable without SSH;
no positively identified abandoned process could be confirmed). Xray and
mt-merge-server health NOT re-verified (unverified, not assumed).

## B. Root-cause findings and confidence
UNRESOLVED / LOW CONFIDENCE (evidence requires SSH). Suspected from prior
E75 observation: swap/CPU exhaustion from concurrent heavyweight bench
containers on the 952MB/2vCPU VM (campaign7-era), possibly compounded by
browser accumulation; the transition from banner-stall to TCP-refusal is
consistent with a host-level stall/OOM or kernel-level hang, but this is
inference, not evidence. Collection plan (read-only, on recovery): dmesg
(OOM killer), journal/kernel logs, reboot history, df/inodes, sshd logs,
browser process accumulation, docker ps/disk, vmstat/swap, runner failures —
preserve sanitized evidence BEFORE any remediation, then decide on terminating
only positively identified abandoned E75 processes. E75 benchmarking plausibly
contributed (heavyweight sequential-but-memory-hungry containers under caps on
a small VM); the harness v2 (milestone 02) now enforces deadlines/limits/teardown.

## C. All nine candidate dispositions (audited, E76 §6)
Recovered raw results audited (02-corrected-benchmark-evidence/audit/
E75-DISPOSITIONS-AUDIT.md). The 44 warm records per candidate are ALL positive
retrieval cases. flaresolverr 1/44 = 1 of 44 positive retrievals (the other 43
client-side 'timed out', 0.3-70,012 ms, recorded as invalid_response — the
harness class for client timeouts; resource-contention on the swapping VM).
- flaresolverr — sole gate-eligible; honest caveat: heavy contention, not
  proof of production reliability at 1/44.
- trawl — installation OK, bench conn-refused ~0.5ms (process/API ambiguity);
  NOT permanently rejected (reassess).
- byparr — rc124 + 40s timeouts (resource exhaustion under caps); reassess.
- solverr — health timeout/conn-reset (resource/process instability); reassess.
- browserless — 23/44 HTTP 200 empty detail (/scrape needs 'elements' =
  API-usage/config component) + 14x 408 + 5x 400 + 2 http_None; reassess with
  correct payload + isolation.
- crawl4ai — rc124 x2, 60-83s timeouts (browser under swap); reassess.
- scrapling — no measurements; ModuleNotFoundError chain runs 2-6 in archives
  (one missing dep per run); run7 never landed/fetched before the stall;
  campaign 8 ready (pinned scrapling[fetchers]==0.5.4 + install + manifest
  regeneration + smoke gate) but NOT run (VM blocked).
- firecrawl — no measurements; compose infeasible on authorized 2vCPU/952MB/28GB
  (foundationdb+rabbitmq+redis+source builds); legitimate deferral, no resize.
- fastcrw — ALL 44 tool_error 'Access to 127.0.0.1 is not allowed': hardcoded
  SSRF CIDR blocklist in crw-mcp@0.56.0 with no owner allowlist knob. This is
  a valid SECURITY/DESTINATION-RESTRICTION rejection; retain unless a resolvable,
  independently verified allowlist path exists (none found; binary inspection).
No candidate is permanently rejected on infrastructure-invalidated evidence
alone. Valid negatives preserved: fastcrw (security), firecrawl (deferral).

## D. The 1/44 result — explanation
Numerator 1 / denominator 44, all positive cases. The single success was a
'static' retrieval returning FIXTURE-STATIC-OK at 55,343 ms; the other 4 'static'
attempts and all js/json/xml/long/redirect/extract/shot/concurrent4 attempts
timed out (40-70 s) under the 700m cap on the swapping VM. It is NOT adequate
reliability evidence; E75's APPROVED label means 'only candidate past the
gate', and E76 §10 states the fallback ladder currently has NO second
production-approved backend.

## E. Validated benchmark results
Only the recovered E75 warm sets are valid (archived in backup/execution-75
vm-results2..6 + results-final). No new runs completed in E76 (VM blocked).
Harness v2 (campaign2.py/run_campaign2.sh) is ready with deadlines/limits/
teardown/snapshots for safe reruns (milestone 02).

## F. Updated backend rankings
No refresh with new valid data. Standing: 1) flaresolverr 92.1 (sole eligible);
others ineligible/excluded per the audit (reassessment-pending vs valid
negatives as in C). Per-operation ladders and exclusion reasons remain in
crates/mt-retrieval/ranking/e75.ranking.json (embedded). Refresh triggers:
campaign 8 or a successful targeted rerun -> mt-bench-report -> re-embed -
re-run sensitivity -> republish. Confidence: low-moderate for the rejected-
on-timeouts group (resource-influenced); high for fastcrw security rejection
and firecrawl deferral.

## G. Effective MCP fallback ladder
[flaresolverr] only — the implemented ladder has NO second production-approved
backend today (per §10). Enabled-but-reassessment-pending backends are not in
the approved ladder; they remain enabled-optional for reassessment. All adapters
and catalog entries preserved (nothing removed).

## H. Resource-protection measures (implemented, harness v2)
Per-candidate 1800s + global 5400s deadlines (watchdogs + outer timeout belt);
docker --pids-limit=384 + --tmpfs /tmp size=512m (v2 additions) alongside the
existing memory/swap/cpu/shm caps; finally-teardown per candidate (containers,
venv wrapper pidfiles, host playwright browsers, log rotation); resource
snapshots (free/df/vmstat) per candidate; sequential execution; bounded logs.
Designed to stop campaigns before they threaten SSH/Xray/OS/MultiTunnel headroom.

## I. Actual deployed service inventory
NO new deployment completed in E76 (VM blocked). E75 deployment package staged
and validated (deploy-gateway/: gateway.json with placeholder token, deploy_
gateway.sh (token.env 0600 VM-side), verify_gateway.sh, systemd unit, ranking.
json). Linux release bins built (post-fix hashes in E75 report). The gateway
was NOT installed/enabled on the VM in E76. (The only running services remain
whatever the VM had before the stall — unverified from here.)

## J. Live security acceptance
NOT EXECUTED (VM blocked). Prepared: verify_gateway.sh (401s, SSRF denials
incl. 2130706433/hex/octal, origin-500 terminal, fixture fetch, MCP tools/list,
admin, prod sha). Local binary smoke 26/26 covers the same classes off-VM.
Network-boundary SSRF for browser subresources/redirects and oversized/
concurrency/timeout/session-isolation probes are in the M7 script/plan, pending
deployment. Independent security acceptance before external connectivity: not
achieved (no external connectivity was created).

## K. MultiTunnel companion acceptance
Local evidence 26/26 (default OFF + 503 master_off, persistence fields, auto vs
manual, optional fallback, requested-vs-effective backend, health reporting,
honest unavailable/rejected states, functional when enabled, MCP independence;
tunnel paths untouched by PR #35 — additive default-disabled settings + card).
Live GUI/prod-settings/under-load verification: VM-blocked, not claimed.
See 06-companion-integration/COMPANION-ACCEPTANCE.md.

## L. ChatGPT plugin installation and invocation status
PREPARED, NOT INSTALLED/INVOKED. Connector config + exact owner steps in
06-plugin/ChatGPT-plugin-config.md and backup milestone 07. No public exposure
created (gateway loopback-only; external connectivity needs owner-approved
exposure + independent M7 acceptance, outside authorization). Local MCP
protocol success is not treated as proof of ChatGPT-side installation/invocation
(per §14). Account linking, if required, needs owner interaction; exact supported
steps documented. No unrestricted sandbox network access claimed.

## M. Production tunnel health
NOT RE-VERIFIED (VM blocked; no changes made). E75 ended with xray config
sha256 2725ccb6... and mt-merge-server 524ed9a7... :7443 OFF; those were
preserved and were not touched in E76. Live health unverified pending SSH.

## N. Verified backup and checkpoint records
- E76 checkpoint (immutable): C:\Users\Maniesh\multitunnel-checkpoint-76-retrieval-deployment
  (E75 copy + E76-JOURNAL.md + 06-audit + 06-plugin + report/E77 here).
- backup/execution-76 incremental milestones, each pushed + readback-verified
  (remote==local, blobs match, secret scan NONE): 00-baseline @ fe2d493,
  02-corrected-benchmark-evidence @ 71ab7df, 01-infrastructure-status /
  03-final-ranking / 07-plugin-configuration @ 9912bb3, 06-companion-integration
  @ 3c3bb8b, and this final report as the seal (below).
- backup/execution-75 @ f025e65 untouched (E75 seal intact).
- No credentials in any pushed artifact (secret scans NONE; upload_gateway.py
  stays LOCAL-ONLY; bench tokens redacted).

## O. Remaining blockers
1. GCP VM unreachable (SSH CONNECTION TIMEOUT; compute API disabled) — blocks:
   runtime root-cause evidence + any remediation, campaign 8, targeted
   reassessments, M5 deployment, M7 live acceptance, live companion/prod checks,
   plugin installation (needs exposure + acceptance), production health re-verify.
2. Consequently: ranking not refreshed with new data; fallback ladder still
   single-backend; live deployment NOT complete (per §16).
3. ChatGPT plugin install/invocation: needs owner-approved exposure + account
   linking (owner interaction) — outside current authorization.

## P. E77 prompt
See E77-PROMPT.md (this directory + backup tree), ready to paste.

## What completes the execution (on SSH recovery, in order)
1. vm_e75_state.sh diagnostic dump -> preserve sanitized evidence -> decide
   abandoned-process termination (only positively identified E75 processes) ->
   verify xray/mt-merge-server health.
2. Redeploy harness (vm_e75_deploy_bench.sh, includes campaign2.py/run_campaign2.sh)
   -> scrapling campaign 8 (smoke gate + run_campaign2.sh run8 scrapling,
   resume-not-repeat) -> verify meta/artifacts.
3. Targeted reassessments (trawl/solverr/byparr/browserless/crawl4ai) with
   corrected API usage + harness-v2 isolation; fastcrw retained unless a
   verified allowlist path exists; firecrawl re-check feasibility only.
4. mt-bench-report refresh -> re-embed ranking -> sensitivity -> milestone 03.
5. M5 deploy (upload/deploy_gateway.sh) + M7 verify_gateway.sh + independent
   security acceptance; companion live check; plugin exposure decision (owner).
6. New protected PR only if gateway code changes; CI 4/4 + review +
   expected-head merge; incremental backup/execution-76 milestones; final
   update of this report; E77 prompt.
