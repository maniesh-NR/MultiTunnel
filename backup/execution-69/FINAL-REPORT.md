EXECUTION 69 - RELIABILITY FEATURES: FINAL REPORT
==================================================
Verdict: COMPLETE WITH DEFERRALS - Engine log rotation and listener
max_conns implemented, independently reviewed (GO), integrated via PR
#24 with hosted CI green on both OS legs; Xray-core licensing
corrected to MPL-2.0 (D41); S7 assessed as a separately-authorized
bounded spike only (complete native core NO-GO now).

A. Executive verdict
---------------------
Track A (engine log rotation) and Track B (listener max_conns) are
implemented with settings + GUI plumbing, regression tests, and an
independent review (GO; 7 P2 findings, all addressed before merge).
Licensing verified against upstream: Xray-core is MPL-2.0; operative
docs that said Apache-2.0/MIT and implied upstream-digest verification
of runtime downloads were corrected; DECISIONS D41 records the
erratum without rewriting S16 history. S7: production stays
ManagedEngine; a bounded native component behind LinkFactory with
ManagedEngine fallback is the recommended spike under separate
authorization. Merged via PR #24 as ddd2894 (tree identical to PR
head). S26/S29 remain CLOSED; v0.20.0 tag/release untouched (no
version change).

B. Repository and checkpoint integrity
----------------------------------------
Start main f3e4f6f6b531b74bb390da694f71eaccd11d6820 (tree
c791b40fc6bf7339c3c0ed4e47c823c2b9044606, PR #23 merge). Final main
ddd2894327a11ecdc9de56328186c1ba8ef60cf3 (tree
693120ca6c7379ea949cbe41bc17d28d222d8cab) - verified byte-identical
tree to PR head 4aea61a. Ancestry f3e4f6f -> 4810692 -> 4b0f7a4 ->
797d96e -> 9bcbd59 -> 4aea61a -> merge ddd2894 preserved. Stash
138433ec81fcd43adc7ea93baf896cc4425b5478 untouched. E69 checkpoint
multitunnel-checkpoint-69-reliability-features: initial recovery
milestone sealed at preflight (00-recovery, 10 records); final seal
after this report (section T). Reporting reconciliations carried
from preflight: PR #23 CI actual run 48962295329 (not 48933720058);
E67 seal = 39 records (E68 conflated E66's 40); E68 did not
separately seal an initial milestone.

C. Track A - engine log rotation (mt-engine) - IMPLEMENTED
-------------------------------------------------------------
MultiTunnel-owned RotatingLog writer (no new dependency) replaces
the append-only std::fs::File behind the shared per-cycle handle.
Contract: EnginePolicy.log_max_bytes (default 10 MiB; 0 = default)
and log_retained (default 3 backups, clamp 16). Rotation is checked
BEFORE a write that would cross the threshold; only <stem>.log[.n]
names are ever touched; symlinks are never followed (symlinked
active path unlinked and replaced with a regular file; symlinked
backup destinations unlinked before rename). Byte counting resumes
from the existing file size at open (restart continuity). Backups
above a lowered cap are removed at rotation. A single chunk larger
than the threshold written to an empty file is written whole (the
documented overshoot case; pump chunks are <=4 KiB). Failure
handling: if the post-rename reopen fails, the backup is moved back
to the active path before the error propagates; the write fallback
truncates by recreating the file (set_len(0) does not work through
a Windows append-only handle - found by the new retained=0 test).
Tests (+8 mt-engine lib): normalize/defaults/clamp, threshold shift
order, retained=1, retained=0 truncate-in-place, stale-backup
removal, oversized chunk, restart continuity, unrelated-file
isolation, symlink safety (#[cfg(unix)]; exercised by hosted Ubuntu
CI, assessed by reading on Windows).

D. Track B - listener max_conns (mt-net) - IMPLEMENTED
---------------------------------------------------------
ProxyServer::with_max_conns(u32): per-listener cap (SOCKS and HTTP
each construct their own semaphore in accept_loop); 0 = unlimited
(historical behavior, sem = None, code path unchanged); clamp
100_000. An owned permit is try_acquired at accept BEFORE spawning
the connection task; excess sockets are closed immediately (stream
dropped via continue). The excess path continues before the active
counter increment and before track_conn, so established-connection,
idle-notify, and shutdown force-close semantics are untouched
(independent review confirmed). Tests (+5 mt-net): default 0 +
clamp (pure), excess SOCKS closed then permit recovery after holder
exits, excess HTTP closed, per-listener independence (full HTTP
request succeeds while SOCKS permit held), shutdown with held
permit returns. Synchronization polls the shared.active counter
(incremented only after permit acquisition) instead of fixed
sleeps - review P2-6.

E. Settings and GUI plumbing - IMPLEMENTED
---------------------------------------------
SettingsView: engine_log_max_bytes: u64 (serde default 10 MiB),
engine_log_retained: u32 (serde default 3), listener_max_conns: u32
(serde default 0), all D8 version-free: older settings.json loads
with stock caps; Default impl equals serde defaults (existing
stock-defaults test covers); new round-trip test (+1 mt-service).
RealService: shared rotation cell (max_bytes, retained) mirrors the
log-level cell - production EngineLinkFactory shares it, refreshed
from settings at every connect AND in test_latency (review P2-5),
applied via ManagedEngine::with_log_rotation at build;
listener_max_conns applied via ProxyServer::with_max_conns from the
same settings snapshot as the rest of connect_flow. GUI: three
numeric Advanced fields (engine log max bytes / backups kept / max
conns per listener) via a generic advanced_number_field, with
apply-time clamps matching the labels (review P2-7).

F. Track C - S7 feasibility and licensing - COMPLETE (design only)
---------------------------------------------------------------------
Full assessment: roadmap/S7-AND-LICENSING.md (subagent, lead-verified
against code). Licensing: Xray-core is MPL-2.0 (upstream
XTLS/Xray-core main/LICENSE). No Xray version is pinned anywhere;
engine locator and server installer resolve releases/latest at
download time. Downloads are extracted behind a basename allowlist
and hashed into a SELF-GENERATED local SHA256SUMS (accept-with-warn;
MULTITUNNEL_ENGINE_STRICT=1 refuses) - this is local
tamper-evidence, NOT verification against an upstream digest.
Corrected operative docs: README.md (was Apache-2.0 +
"SHA256-verified"), THIRD_PARTY_NOTICES.md (was "verified against
the published SHA256SUMS when present"), QUICKSTART.md (was
"downloaded and verified"), LICENSE + THIRD_PARTY_NOTICES
embedded-build conditionals, ROADMAP S7 (was "MIT-licensed ...
ported from"). DECISIONS D41 erratum; S16-era historical records
intentionally not rewritten. Legal posture: official release builds
embed no Xray bits and spawn an unmodified upstream child, so no
MPL duties attach to MultiTunnel's own source; a hypothetical
MT_EMBED_ENGINE build WOULD trigger MPL-2.0 duties for that artifact
and must pin the upstream tag + ship license/source notice.
Clean-room/black-box is a risk strategy, not an MPL requirement.

G. Track D - PR recount - COMPLETE
-------------------------------------
pr/PR-RECOUNT-E69.md (subagent): 21 PRs total - 1 open (#19, draft,
head c103f1d7be32570d26c1462a10f915de9a8069ea, unchanged), 19 merged,
1 closed-unmerged (#1 historical). Re-verified live by lead at merge
time (only #19 open; main f3e4f6f protected).

H. Independent review
------------------------
Separate subagent ses_d949db2b6ffelDEL96WjRQFWvD
(review/independent-review.txt): verdict GO, no P0/P1, 7 P2
findings. All addressed before commit: P2-1 rotate reopen-restore;
P2-2 stale backups above lowered cap removed; P2-3 retained=0
branch test + append-handle truncation bug found and fixed via
File::create; P2-4 handle-semantics comment corrected; P2-5
test_latency refreshes shared cells; P2-6 active-counter polling
replaces 150 ms sleeps, shutdown test renamed to match what it
proves; P2-7 GUI apply-time clamps. Unix symlink test assessed by
reading: would pass.

I. Native validation (local, PR head content)
-----------------------------------------------
fmt --check clean; git diff --check clean; clippy --workspace
--all-targets -D warnings clean; workspace tests 641 passed / 0
failed (627 baseline + 14 new: mt-net lib 62->67, mt-engine lib
11->19, mt-service lib 43->44); release build OK (multitunnel +
mt-app); mt-app --smoke exit 0; multitunnel version -> 0.20.0.
Validation budget: shared C:\Users\Maniesh\MultiTunnel\target with
CARGO_INCREMENTAL=0, serialized (CARGO_BUILD_JOBS=2 after disk
pressure - section V).

J. Hosted validation
-----------------------
PR #24 head 4aea61a: run 49010405516 - lint success, test
(windows-latest) success, test (ubuntu-latest) success, cross-check
success (4/4 required contexts; Kilo Code Review also success).
Post-merge main ddd2894: run 49011786484 - 4/4 required contexts
success. Job logs are not retrievable (HTTP 403); applicability is
claimed from check metadata only, never from literal log inspection.

K. Complete current PR inventory
-----------------------------------
Open after E69 merge: exactly 1 - #19 (draft, head c103f1d,
preserved DIAGNOSTIC OR EXPERIMENTAL). Merged: 20 total incl.
#20/#21/#22/#23/#24. Closed-unmerged: #1 historical.

L. PR dispositions and integration outcomes
---------------------------------------------
#19: preserved unmerged, unchanged (E67 disposition stands).
#24 (feat/reliability-features 4810692+4b0f7a4+797d96e+9bcbd59+
4aea61a): merged history-preserving with expected-head safeguard
(4aea61a) as ddd2894; resulting tree verified identical to PR head
tree (693120ca...). Protection verified live before merge and NOT
modified: 4 required contexts strict, required approvals 0
(D39 solo policy), enforce_admins true, force-push/deletion
disallowed, no rulesets.

M. Final main and integrated tree identities
----------------------------------------------
Main ddd2894327a11ecdc9de56328186c1ba8ef60cf3, tree
693120ca6c7379ea949cbe41bc17d28d222d8cab. v0.20.0 tag object
f74be59dcf701f0be50367bf17feb6fb588d884b -> a95ff834... unchanged;
never moved or deleted. No new tag, no release (not authorized).

N. GitHub backup branch, commits and independent readback
------------------------------------------------------------
Branch backup/execution-69 (from ddd2894): evidence commit carrying
this directory, plus the finalize commit carrying READBACK.txt with
the independent readback result (fetch + tree listing + hash
comparison against local files). Text evidence only: reports,
review text, recount, licensing assessment, validation summary -
no tokens, credentials, configs, keys, unsanitized logs, bundles,
stash contents, build outputs, or published binaries. Local
checkpoint bundles remain the protected copies.

O. S26 and S29 closure status
-------------------------------
S26 CLOSED, S29 CLOSED (unchanged; E69 does not reopen either).

P. Native REALITY feasibility and proposed design requirements
-----------------------------------------------------------------
Updated assessment (roadmap/S7-AND-LICENSING.md): complete native
core remains NO-GO now (hand-rolled REALITY/TLS-1.3 + vision interop
against unpinned stock servers, external crypto review/fuzzing,
unproven perf vs Go Xray). Recommended: separately authorized
bounded spike - a narrow native VLESS+REALITY component behind the
existing LinkFactory seam with ManagedEngine fallback preserved,
black-box/clean-room provenance (no Xray source copied), MPL-2.0
posture documented per D41 (no MPL code is linked in the spike
unless separately reviewed and noticed). Go/no-go criteria and
interop matrix are specified in the assessment (stock-server interop
incl. wrong-pbk/sid honest failure, bind-heal/payload-probe parity,
perf thresholds vs Go baseline, security review gate).

Q. Ranked remaining feature backlog
-------------------------------------
1. S7 bounded spike (design gate passed in E69; implementation NOT
   authorized - separate authorization required).
2. Single-instance guard (sysproxy snapshot race; needs mutex design).
3. Subscription auto-update (highest user benefit; fetch/parse have
   zero callers and unbounded body fetch - schema/merge semantics first).
4. Cross-process profiles.json locking (in-process store_mtx only today).
5. UI-25 bounded keyboard operability via app-level logical focus
   (no a11y tree without iced migration).
6. Carrier read batching (measure-first).
7. 64 KiB MAX_PAYLOAD (wire-breaking vs VM daemon; V2 negotiation only).
8. Upstream iced migration (enabler; verify vendored D21 fixes upstream).
Done in E69: engine log rotation, listener max_conns (former #1/#2).

R. Recommended next development milestone
-------------------------------------------
Execution 70: S7 bounded spike design-gate execution (throwaway
interop spike OUTSIDE crates/ or behind an off-by-default feature,
clean-room provenance log, stock-Xray interop matrix, perf baseline
vs Go Xray, external-review checklist) ending in an explicit
go/no-go record. No production native implementation, no
wire/deadline/version changes without separate authorization.
Ready-to-paste prompt: roadmap/EXECUTION-70-PROMPT.md.

S. Remaining defects, limitations and deferred work
------------------------------------------------------
Deferred (explicit): S7 native implementation (spike only next);
single-instance guard; subscription auto-update semantics;
cross-process profiles locking; 64 KiB payload negotiation.
Non-blocking residuals unchanged from E68: SOCKS timing flake
mechanism UNRESOLVED (test-only diagnostics in place); down-pump
send_data().await not raced against termination (pre-existing,
rescued by up-exit abort path); carrier-blackout no-gap residual;
Frame-Kind direction enforcement (protocol decision, D40); unsigned
artifacts; disk pressure on the dev host (section V). Review P2
residuals accepted: post-rename reopen failure window is further
narrowed by the restore path but remains theoretical; GUI numeric
fields follow the existing port-field edit semantics (intermediate
keystrokes parse-or-reject).

T. Final checkpoint integrity
-------------------------------
Local checkpoint multitunnel-checkpoint-69-reliability-features:
00-recovery sealed at preflight (10 records); final seal (manifest
with SHA256 per file) written after this report and mirrored by the
backup branch READBACK.txt ids. Recovery: git clone --mirror from
recovery.bundle; worktree add --detach
ddd2894327a11ecdc9de56328186c1ba8ef60cf3.

U. Complete ready-to-paste Execution 70 prompt
------------------------------------------------
See roadmap/EXECUTION-70-PROMPT.md in this backup directory (and
04-roadmap/ in the local checkpoint): S7 bounded spike gate with
clean-room provenance, interop matrix, perf go/no-go thresholds;
production stays ManagedEngine; no version/wire/deadline changes.

V. Authorization compliance and operational notes
----------------------------------------------------
Executed only what E69 authorized: rotation + max_conns
implementation with settings/GUI plumbing and regression tests,
S7/licensing design assessment, license corrections, all-open-PR
review, eligible PR integration (#24), GitHub backup, roadmap/
LEDGER/DECISIONS advancement. NOT done (not authorized): no Native
REALITY production code, no wire/deadline changes, no new
dependencies, no branch-protection changes, no force-push/history
rewrite, no PR closure/branch deletion (#19 preserved; feature
branch left in place), no version update, no tag, no release, stash
untouched. Operational incident: mid-execution the dev disk hit
25 MB free (workspace build failed on os error 112, leaving two
corrupt crate artifacts). Reclaimed ~12 GB of REBUILDABLE artifacts
only: shared target debug/incremental (unused under
CARGO_INCREMENTAL=0) and target/ directories of two
closed-execution worktrees (multitunnel-58-remediation,
multitunnel-remediation-s26; sources untouched); purged corrupt
tinyvec/palette outputs; finished serialized (CARGO_BUILD_JOBS=2).
Repeated server restarts during E69 caused several reverted edits;
final state was re-verified from disk (git status/diff + full test
gates) before committing - no work was claimed from memory.
