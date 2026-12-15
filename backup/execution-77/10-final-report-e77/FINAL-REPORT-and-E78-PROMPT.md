# Execution 77 — Final Report (A–P) + E78 Prompt (ready to paste)

Status: PR #36 MERGED. GCP runtime work BLOCKED (Compute API SERVICE_DISABLED).
Local evidence only; no secrets/tokens. Server addresses / GCP identifiers are internal
and must be sanitized before any GitHub publication.

## 0. Outcome summary
- PR #36 (fix/e76-incident-ab) MERGED into main via merge commit **255a7d1**
  (parents: f7a5625 = pre-merge main, and 76d53d8 = the exact PR head / expected-head).
  76d53d8 is an ancestor of main. Local branch fix/e76-incident-ab @ 76d53d8.
- All three material Kilo findings from the original review are resolved IN THE CURRENT HEAD:
  (1) probe collection completion-order (cf074b1), (2) empty-lock/PID-liveness single-instance
  (3e9a2cb), (3) WAIT_ABANDONED crash-recovery (76d53d8, deterministic test).
- CI on head 76d53d8: 4/4 green (test windows, test ubuntu, lint, cross-check); lint green.
- GCP runtime remediation / E75 deploy / campaign 8 / M5 / M7 / live acceptance: BLOCKED —
  Compute Engine API SERVICE_DISABLED on the project (see §G). VM existence NOT assumed destroyed.

## A. Probe collection completion-order + cancel (Workstream A) — FIXED, TESTED
`probe_links_mask` rewritten from index-order sequential await to a JoinSet with per-link
AtomicBool slots written on completion, an overall budget, and abort_all() on deadline
(cancel, not detach). Panics leave their slot false (unhealthy) without corrupting others.
Deterministic ScriptedLink/ScriptedProbe tests: first/middle/last hang, all hang/fail/succeed,
panic — all with fast-return assertions (no long waits). Kilo CRITICAL addressed.

## B. OS-backed exclusive single-instance lock (Workstream B) — FIXED, TESTED
Replaced create-new + write-PID + PID-liveness (which let a concurrent instance delete a
live owner's lock and treated PID liveness as authority) with an OS-held exclusive lock keyed
by the state dir: Windows named mutex (CreateMutexW + WaitForSingleObject(0)); Unix flock
(LOCK_EX|LOCK_NB) on a KEPT lock file (never unlinked while held). Ownership is released by
the kernel on exit/crash (crash-safe). The single-instance.owner sidecar is DIAGNOSTICS-ONLY
(written after the lock, never used to reclaim or signal). Never kills/signals another process.
Real concurrent-process tests (8 racing processes → exactly one winner) + crash-release,
corrupt-metadata-not-authority, re-release, access-denied, and WAIT_ABANDONED-is-acquire.
Kilo WARNING (empty-lock-deleted) and the later WAIT_ABANDONED finding addressed.
  - WAIT_ABANDONED fix (76d53d8): extracted classify_wait (WAIT_OBJECT_0|WAIT_ABANDONED =>
    Acquired, WAIT_TIMEOUT => Conflict, other => Failed) + deterministic test — WAIT_ABANDONED
    is the crash-recovery case (prior owner died, ownership granted to caller) and must not
    be treated as failure.

## C. E0282 cross-platform build (Workstream C) — FIXED
Explicit `Option<String>` on the non-Windows port-conflict hint (server.rs ~489), fixing the
ubuntu E0282 (ubuntu lint/test leg now green). Verified on windows build + linux compile.

## D. APIPA runtime recovery (Workstream D) — AUDITED, NO CODE CHANGE
Hypothesized defect (stale cached bind source / APIPA treated as permanently valid / wrong
branch) is DISPROVEN: `AdapterBindSource::current_bind` re-enumerates adapters every call
(runtime-fresh, holds only an id); APIPA is skipped at bind time (resolve_bonded) and
deliberately pinned mid-session (commit acfe37d "a mid-session APIPA return does not unpin"
— intentional, to avoid mis-egress). Audited and documented (no change), per
"implement only where a defect is established":
  * D1 recovery-liveness POLICY GAP (not changed; product decision): after the 5-respawn
    budget, `degraded` is sticky (never cleared) and nothing rebuilds the bond set /
    re-resolves, so auto re-bind works only inside the respawn window; afterwards a link
    stays dead until manual reconnect (mixed-adapter link deprioritized but never
    removed/rebuilt). The audit explicitly calls this a policy call (the "does not unpin"
    design is intentional) and does NOT assert it is a mandatory defect. Left as a product
    decision (whether to rebuild the bond set on APIPA/None vs pin-and-degrade).
  * D2 latent: refresh_bind is trigger-dependent (respawn / bind-signature), no independent
    liveness re-resolution — if the bind-broken signature is not emitted, a stale pin could
    persist. Lower severity.
  * D3 minor/latent: enumerate_adapters fail-open (empty vec on error) -> current_bind None
    -> engine dials unpinned for one spawn (narrow; contradicts "never silently unpin"
    intent). Not changed (latent; would require altering the fail-open contract).
  * D4 coverage gaps (not itself a defect): no unit test for the APIPA-only skip in
    resolve_bonded; the APIPA->valid-IP recovery path is untested. Noted for follow-up.

## E. netstat owner-PID matching (Workstream E) — AUDIT ESTABLISHED DEFECT, FIXED, TESTED
Audit established + reproduced: the old hint matched on PORT ONLY and returned the first
LISTENING row, misattributing the PID (IPv4 loopback row for a LAN-IP target; IPv4 wildcard
for an IPv6-loopback target), and invoked netstat with no timeout from async code
(repo convention bounds subprocess calls). Localization and failure-collapse assessed
benign/acceptable.
Fixed in 996a1a9: a pure address-aware `netstat_owner_pid(output, target)` parses LISTENING
rows into (addr, port, PID) and returns a row that actually CONFLICTS with the target
(exact, or family-correct wildcard 0.0.0.0/[::]; a specific row conflicts with a same-family
wildcard target), preferring exact — with NO same-port/different-address fallback. Plus a
bounded async `in_use_owner_hint` (tokio::process, 2s timeout, success check; timeout/
non-zero exit => None; still read-only, never signals). 5 deterministic unit tests
(misattribution regression, family-awareness, no-conflict->None, wildcard target/cover,
malformed/non-LISTENING skip). Windows-gated (parses Windows netstat). All 74 mt-net tests
pass (5 new). Note: added tokio "process" feature to mt-net.

## F. Linux lint root-cause + fix (blocking the ubuntu lint leg)
The lint job runs `cargo clippy --workspace --all-targets -- -D warnings` on ubuntu NATIVE.
Two unix-only clippy errors in single_instance.rs were invisible to windows clippy (the
#[cfg(unix)] path is not compiled on windows): a never-read held-open `File` field and an
OpenOptions with undefined truncate behavior. Fixed (0442769): documented #[allow(dead_code)]
on the held-open File (it exists to keep the flock; dropping releases it) and explicit
truncate(true) on the lock-file open (content irrelevant; flock is inode-based). Verified by
reproducing the ubuntu lint locally via a linux-target clippy run using a zig-cc shim
(zig 0.17.1 via pip ziglang; translates x86_64-unknown-linux-gnu -> x86_64-linux-gnu) —
after the fix, linux clippy -D warnings is clean; windows build/test/clippy clean; fmt clean.
(Note: reproducing linux clippy on Windows needed a zig cc shim because the linux target has
no local C compiler and WSL/Docker were unavailable; the shim is documented here for reuse.)

## G. Bounded GCP preflight — BLOCKED (recorded, VM not assumed destroyed)
Authenticated as the project service account, but the Compute Engine API is SERVICE_DISABLED
on the project: `gcloud compute instances list` -> PERMISSION_DENIED / reason SERVICE_DISABLED
("API has not been used ... before or it is disabled"). Consequence: cannot enumerate/get the
VM, cannot obtain target IP/zone, therefore the SSH leg (host-identity /
timeout-vs-refusal-vs-banner-vs-auth classification) is not possible (no reachable target);
no indefinite retries. Not done (by design / not authorized): enabling the Compute API,
creating/modifying any VM, firewall/SSH-auth-policy changes, or any paid/new resource.
Impact: runtime remediation (E75/E76 deploy), M5 deploy, M7 live acceptance, live
companion/plugin, prod health re-verify, and campaign 8 are BLOCKED on GCP until the API is
enabled and the VM is reachable. §12 gate: do NOT resume E75 / campaign 8 until headroom +
tunnel stability are established; do not treat the disabled API as proof the VM was destroyed.

## H. Backups (readback-verified) — backup/execution-77
- 00-baseline: E77 starting state (Kilo findings, E0282) + GCP preflight + main-tip correction.
- 09-incident-fixes (+ supplement): commits A/B/C/lint/E/WAIT_ABANDONED with SHAs, audits
  (D no-change, E defect+fix), verification matrix, linux-clippy repro method, and the
  WAIT_ABANDONED + Workstream D dispositions.
- 10-final-report-e77: this final report + E78 prompt + post-merge verification (added below).
Each milestone pushed and readback-verified (local commit SHA == remote, and tree match).

## I. Main-tip correction (important)
The E77 continuation summary claimed "actual main is c02181af, f7a5625 stale." That was
INVERTED: remote main (origin/main) is f7a5625, which is 65 commits AHEAD of c02181af
(c02181af is its ancestor and predates v0.21.0, 024ad4c). The branch was rebased onto the
REAL main f7a5625 cleanly (5 commits replayed, no conflicts), re-verified, and merged.

## J. Verification matrix (local, before merge)
- windows: build workspace OK; clippy --workspace --all-targets -D warnings OK;
  fmt --all --check OK; root lib tests 206 passed; mt-net tests 74 passed (incl. 5 new
  netstat_owner_pid tests + wait_abandoned test + concurrent-process + crash + corrupt + re-release).
- linux (zig-cc shim reproduction of the ubuntu lint): clippy --workspace --all-targets
  -D warnings clean (both before/after the E fix; new windows-gated E code excluded on linux,
  no dead code).
- CI on head 76d53d8: test (windows) success, test (ubuntu) success, lint success,
  cross-check success; Kilo Code Review check success; mergeable_state clean.

## K. Merge record
- Merged via GraphQL mergePullRequest (the REST /pulls/36/merge endpoint returned 404 even
  with a write-capable owner token across bodies/methods; the token could comment and push
  branches, so the REST merge 404 was endpoint/permission-specific — GraphQL succeeded).
- Merge commit 255a7d1 on main; parents f7a5625 (pre-merge main) + 76d53d8 (PR head /
  expected-head). PR #36 state: closed, merged. A status comment was left on the PR.
- Post-merge: main tip == merge commit 255a7d1; 76d53d8 is an ancestor of main; local branch
  up to date with main (no stray commits). Post-merge CI on the merge commit / main CONFIRMED
  4/4 green: test (ubuntu), test (windows), lint, cross-check — all completed/success.

## L. Temp/tooling cleanup
Diagnostic scripts used under Documents/Proto-Clean (tmp_*.py) and a zig-cc shim under
tools/zigshim were temporary; temp build caches (linux cross-target) and a stale git
index.lock (caused one transient "Out of diskspace" on a backup commit) were cleaned.
The backup/execution-77 milestone pushes and readbacks are durable.

## M. Hard NO-list compliance
No merge with failed CI / unresolved material findings (merged only after 4/4 green + all
findings in-head fixed + mergeable clean). No branch-protection changes, tag moves, version
bumps/releases, VM delete/recreate/resize/paid resources, firewall/SSH-auth-policy changes,
unrelated prod changes, production compression changes, transparent interception/circumvention,
sandbox bypass, destructive historical-evidence cleanup, or secrets/cookies in reports or
pushed backups. Server addresses/GCP identifiers kept local (sanitized before any GitHub
publication). Raw evidence preserved locally; unrelated stash preserved.

## N. Sealed-state note
E76 sealed state preserved; PR #19 (c103f1d7) untouched; no tags/releases moved;
E74/E75 boundaries intact (main was f7a5625, now 255a7d1 with the #36 merge on top;
v0.21.0 @ 024ad4c unchanged).

---

# E78 PROMPT (ready to paste)

Execution 78 — resume sealed E76 state; do NOT resume E75 / campaign 8 / M5 / M7 / live
acceptance until the §12 gate is satisfied (authorized GCP connectivity restored AND headroom
+ tunnel stability established). PR #36 is MERGED (merge commit 255a7d1 on main, base
f7a5625; head 76d53d8; all Kilo findings in-head fixed; CI 4/4 green). GCP runtime work is
BLOCKED: Compute Engine API SERVICE_DISABLED on the project (VM existence NOT assumed
destroyed).

Do:
1. Post-merge verification: confirm main tip == merge commit 255a7d1, PR #36 merged, and
   CI on the merge commit / main is green. (Local branch fix/e76-incident-ab @ 76d53d8 is
   merged; no stray commits.)
2. Bounded GCP preflight (read-only, authorized): SSH host identity; distinguish
   timeout vs refusal vs banner vs auth vs host-key; no indefinite retries; do NOT assume the
   VM is destroyed; keep REALITY cert chain distinct from the REALITY public key (not
   equivalent). Record the blocker if the Compute API is still disabled.
3. Only if (and only when) the Compute API is enabled and the VM is reachable, AND headroom
   + tunnel stability are established per §12: resume the sealed E76 state and the scoped
   E75 deployment / campaign 8 / M5 / M7 live acceptance / live companion-plugin / prod
   health re-verify — incrementally, with readback-verified backup milestones and the same
   hard NO-list (no paid resources, no firewall/SSH-auth-policy changes, no unrelated prod
   changes, no secrets in reports/backups, sanitize server addresses before GitHub
   publication, preserve raw evidence + stash).
4. Optional follow-ups from the E77 audits (only if product decides): D1 policy decision on
   self-heal scope (rebuild bond set on APIPA/None vs pin-and-degrade within budget) and the
   D4 tests (APIPA-only skip; APIPA->valid-IP recovery); D3 fail-closed enumeration vs the
   current fail-open-unpin narrow case; D2 trigger-dependent re-resolution. D is currently
   audited with NO code change (hypothesized defect disproven; D1 an intentional policy gap).

Constraints to carry forward: hard NO-list as in E77 (no merge with failed CI/unresolved
material findings; no branch-protection/tag/version/VM/firewall/SSH-auth changes; no secrets
in reports/pushed backups; sanitize before GitHub publication; preserve raw evidence + stash;
do not assume the GCP VM is destroyed; §12 gate before resuming E75/campaign 8).