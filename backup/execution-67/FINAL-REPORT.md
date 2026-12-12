EXECUTION 67 - v0.20.0 PUBLICATION, PR CONSOLIDATION, GITHUB BACKUP AND ROADMAP ADVANCEMENT: FINAL REPORT
=============================================================================================================
Verdict: COMPLETE - v0.20.0 published and verified; eligible PRs integrated; GitHub backup verified

A. Executive verdict
---------------------
v0.20.0 published from the exact accepted commit and independently verified
(all assets, architectures, version identity, checksums). Complete PR
inventory: exactly one open PR (#19, diagnostic) — reviewed, classified
DIAGNOSTIC OR EXPERIMENTAL, preserved unmerged; its Wedge A/B analysis was
salvaged into mainline docs via PR #22 (merged, CI green). Durable GitHub
backup on backup/execution-67 with independent readback verification.
Roadmap reconciled; Execution 68 prompt prepared. No blockers remain.

B. Repository and checkpoint integrity
----------------------------------------
E66 checkpoint verified (manifest 5C65FE04..., 40/40). Start main
a95ff83417385710d7a99255298da6a1fe336804 (tree 9a610897...). Final main
e5373ca0fb86b33ff9fe7abcca64c8746e4b8178 (tree e3fc835778e3f0ea0d1aec03ee0a605820477d2f)
after the docs-salvage merge. Stash 138433ec intact. Disk ~5.6 GB free at
preflight, healthy throughout (downloads ~11 MB).

C. Release publication
------------------------
Annotated tag v0.20.0 (tag object f74be59dcf701f0be50367bf17feb6fb588d884b)
peeled to a95ff83417385710d7a99255298da6a1fe336804; pushed refs/tags/v0.20.0
only. Release workflow run 48936366801 (push, attempt 1): build-linux-daemon
150510555864 success, build-windows 150510556226 success. GitHub release id
479190668, published (not draft/prerelease), assets: the 3 expected binaries
+ SHA256SUMS.txt (868788742). Release notes finalized from the E66 draft.
Job logs were not inspected (403-class limitation); applicability rests on
run metadata, workflow definition, and asset verification below.

D. Artifact verification
--------------------------
- multitunnel-v0.20.0-windows-x64.zip (6,873,037 B,
  ac8819f33b132eab3f49da19e36dbee3b27491be7c14c5cef9e075bf99c634b1):
  ZIP integrity OK (testzip None); contents exactly: multitunnel.exe,
  multitunnel-tray.exe, config.example.json, LICENSE, THIRD_PARTY_NOTICES.md,
  README.md, QUICKSTART.md, server/setup-xray-reality.sh,
  server/setup-merge-daemon.sh (no unexpected files). Extracted
  multitunnel.exe is PE32+ x64, prints "MultiTunnel 0.20.0 ...", contains
  "0.20.0" x9 / "0.19.1" x0, GUI smoke ok (6 ticks, 0 events, 6 views).
- mt-merge-server-x86_64-unknown-linux-gnu (1,926,984 B,
  92934cb6caa65820d9d64e9a91cb956c3f60d82d58ba6bd40da2831a302340af):
  ELF64, machine 0x3e (x86_64). Static inspection only (not executed).
- mt-merge-server-aarch64-unknown-linux-gnu (1,961,832 B,
  3a5a39b406efe7af2919c93e7aa5e4ed59e70d9747ce480a11822c34e6cd07fd):
  ELF64, machine 0xb7 (AArch64). Static inspection only (no native run claimed).
- SHA256SUMS.txt (320 B) uploaded to the release and re-download-verified
  byte-identical. All artifacts UNSIGNED (no signing in release.yml).

E. Complete PR inventory
--------------------------
Total PRs 19 (#4/#5 are issues): open 1 (#19 draft), merged 17
(#2,#3,#6,#7,#8,#9,#10,#11,#12,#13,#14,#15,#16,#17,#18,#20,#21),
closed-unmerged 1 (#1, 2026-11-22, superseded). Performed by independent
Track B subagent ses_d975241eaffeIjxhE4ZcRrB10w (read-only; report in
02-pr-review/PR-INVENTORY-AND-REVIEW.md).

F. PR disposition matrix
--------------------------
| PR | Title | Roadmap | Findings | Disposition | Next action |
| #19 | S28 CI wedge observability (ci-trace) | S26 residual-wedge instrument (backlog-aligned, not a fix) | Diagnostic-only by design; instrumentation-only endpoint hunks on pre-#20 code; dirty vs current main (8/11 files rewritten by #20/#21); head CI never fully green; unique Wedge A/B analysis not on main | DIAGNOSTIC OR EXPERIMENTAL | Preserved unmerged (+patch in backup). Salvage merged via #22. Future: fresh ci-trace re-port only if wedge recurs post-#20; then close #19. |
No other open PRs exist. No PR was merged indiscriminately; #19 was not
merged or closed.

G. PR integrations
--------------------
- #20 (Foundation+S26, E66) and #21 (v0.20.0 prep, E66): previously merged.
- #22 "docs: salvage PR #19 wedge analysis into mainline records"
  (head 545bfddcf00714dc818d085897f3e6918a5db9a1, base a95ff83): CI run on
  head 4/4 required + Kilo success; merged as
  e5373ca0fb86b33ff9fe7abcca64c8746e4b8178 (tree e3fc8357...); post-merge
  push run 48941060084 4/4 success. Scope: ROADMAP +9 lines, LEDGER +1 entry.
- No other integrations (none eligible).

H. Unmerged work preservation
-------------------------------
PR #19 head c103f1d7be32570d26c1462a10f915de9a8069ea preserved three ways:
remote branch vibe/s28-ci-wedge-observability (untouched), full patch
(75,164 B, SHA256 3a60c327...) in backup branch pr-review/pr19-full.patch
and local checkpoint 02-pr-review/, plus the Track B review report and the
salvaged analysis now on main. PR itself left open/draft as found.

I. GitHub backup
------------------
Branch backup/execution-67 (from a95ff83), text evidence only.
Commits: b0a490d32940275b9d72af19ce9b7583189bdd3f (preflight/release baseline),
20f52178c08a2914cfb7ec20117571b1967b948f (release verification + PR evidence
+ roadmap), and the finalization commit carrying this report (id in the
local receipt 05-receipt.txt).
Contents at milestone 2: JOURNAL, release notes, remote-refs, SHA256SUMS,
ASSET-HASHES, release-final.json, release-jobs.json, PR review + full #19
patch, pr22-merge record, ROADMAP-RECONCILIATION, EXECUTION-68-PROMPT.
Excluded (sensitive/local-only): recovery bundles (contain stash ref),
all credentials/tokens, configs with secrets, downloaded binaries (recoverable
from the release), executor target dirs.
Readback: independent fetch + archive extraction + SHA256 recomputation
against the sealed local copies (details in 05-receipt.txt). Local bundles
(00-recovery + final) remain the protected recovery copies on this host.

J. Roadmap reconciliation
---------------------------
Independent Track D subagent ses_d975241e8ffeqKeRBaH8IGJcVa (read-only;
04-roadmap/ROADMAP-RECONCILIATION.md). Completed: S0-S6, S8, S9 (narrative),
S10, S25, S26 [x] incl. follow-up, S29 [x]; S11-S24 closed/released per
ledger with no ROADMAP headings (documentation gap noted, none invented).
Remaining named item: S7 Native REALITY core (parked, design-notes-at-open,
no acceptance criteria) + parked backlog (subscription auto-update,
cross-process profiles locking, engine log rotation, listener max_conns,
upstream-iced migration, single-instance, carrier read batching, 64 KiB
MAX_PAYLOAD bump) and UI-25 full keyboard accessibility (iced 0.13-blocked,
Escape-only by design). v0.20.0 now published in E67 (Track D observed it
untagged at review time).

K. S26 and S29 status
-----------------------
S26 CLOSED (E66, intact; E67 salvage docs do not reopen it).
S29 CLOSED (unchanged).

L. Remaining risks
--------------------
Release limitations: unsigned artifacts; carrier-blackout no-gap residual;
pending-pump termination limits.
Future improvements (non-blocking): frame-Kind trust boundary documentation,
best-effort SO_LINGER observability, SOCKS timing-flake test hardening,
E60 follow-ups (charge-length assert, replacement-during-pending,
real-waker tests), PR #19 fresh ci-trace re-port only if wedge recurs,
host disk care. No release blockers remain.

M. Resource and parallel-workstream accounting
------------------------------------------------
Lead agent executed Tracks A (release) and C (backup) directly. Track B and
Track D were independent read-only subagents (above session IDs) with
verified on-disk reports; no agent edited shared files concurrently.
Builds serialized (E66 validation reused; no redundant workspace rebuild in
E67). One transient ls-remote TLS failure recovered on retry; one backup
push took >10 min in background and completed verified.

N. Final checkpoint integrity
-------------------------------
Local checkpoint multitunnel-checkpoint-67-release-pr-backup sealed by root
SHA256SUMS.csv after this report (counts/hash in the final chat message and
05-receipt.txt). Initial milestone (8 records) + final recovery bundle
verify-okay. Remote backup readback recorded in 05-receipt.txt.

O. Execution 68 recommendation
--------------------------------
Ready-to-paste prompt preserved at 04-roadmap/EXECUTION-68-PROMPT.md:
"S26 Residual Hardening (mt-bond)" — R1 pending-pump termination regression,
R2 carrier-blackout characterization, R3 Kind trust-boundary note, R4
SO_LINGER observability, R5 SOCKS test-only hardening, R6 E60 follow-up
tests; acceptance via red/green + full gates + independent review + hosted
CI 4/4; no wire/deadline changes without separate authorization; S7 stays
parked until a design-stage execution opens it. Authorize separately.
