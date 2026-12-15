# E77 incident fixes — commits, audits, verification

All on branch fix/e76-incident-ab, rebased onto real main f7a5625 (see 00-baseline
for the main-tip correction: remote main is f7a5625, NOT c02181af).

## Commits (oldest -> newest)
- bf0c2ff  fix(e77): type the non-Windows hint (Option<String>) — fixes E0282 ubuntu build
- 3e9a2cb  fix(e77): OS-backed exclusive single-instance lock (state-dir keyed; Windows named
           mutex / Unix flock on kept lock file; PID sidecar diagnostics-only, never authority;
           never kills/signals) + real concurrent-process tests
- cf074b1  fix(e77): probe_links_mask completion-order collection (JoinSet + per-link
           AtomicBool slots + overall deadline + abort_all/cancel); panics leave slot false;
           deterministic ScriptedLink tests (first/middle/last hang, all hang/fail/succeed, panic)
- acfe37d  fix(incident A/B): prefer non-APIPA bind source; per-link degraded connect (E76)
- bcd6603  fix(incident C): single-instance guard + port-conflict owner PID + partial-init rollback (E76)
- 0442769  fix(e77): silence linux clippy in single_instance unix path (unused ile field;
           open truncate-undefined) — the ubuntu lint failure
- 996a1a9  fix(e77): address-aware bounded netstat owner-PID hint (Workstream E)

## Kilo findings (from 8fa04fc) — addressed
- CRITICAL probe collection index-order discard -> cf074b1 (completion order + deadline/cancel)
- WARNING empty-lock-deleted / PID-liveness authority -> 3e9a2cb (OS lock authority; sidecar
  diagnostics-only; never deletes/reclaims; never kills/signals)

## Workstream D (APIPA runtime recovery) — audit pending (subagent), disposition recorded later

## Workstream E (netstat owner-PID) — audit ESTABLISHED defect, fixed in 996a1a9
Verdict: port-only + first-row matching misattributed the PID (reproduced for IPv4-specific
and IPv6-loopback targets); unbounded blocking netstat in async code (repo convention bounds
subprocess calls). Localization + failure-collapse assessed benign/acceptable.
Fix: pure address-aware netstat_owner_pid (exact / family-correct wildcard; no port-only
fallback) + bounded async (2s timeout, success check) in_use_owner_hint; 5 deterministic
unit tests (misattribution regression, family-awareness, no-conflict->None, wildcard,
malformed). Windows-gated (parses Windows netstat). All 74 mt-net tests pass; 5 new pass.

## Linux lint root-cause + reproduction (for the ubuntu lint leg)
The lint job runs cargo clippy --workspace --all-targets -- -D warnings on ubuntu NATIVE.
Two unix-only clippy errors in single_instance.rs were invisible to windows clippy (the
#[cfg(unix)] path is not compiled on windows). Reproduced locally by cross-compiling to the
linux target with a zig-cc shim (zig 0.17.1 via pip ziglang; translates
x86_64-unknown-linux-gnu -> x86_64-linux-gnu). Fix: documented #[allow(dead_code)] on the
held-open File (it exists to keep the flock; dropping releases it) and explicit truncate(true)
on the lock-file open (content irrelevant; flock is inode-based). Verified: linux clippy clean,
windows build/test/clippy clean, fmt clean.

## Verification matrix (local, before push)
- windows: build workspace OK; clippy --workspace --all-targets -D warnings OK; fmt --all --check OK
- linux (zig shim repro of ubuntu lint): clippy --workspace --all-targets -D warnings OK
- root lib tests: 206 passed
- mt-net tests: 74 passed (incl. 5 new netstat_owner_pid tests)
- ubuntu CI test leg: green (on bf0c2ff, E0282 fixed)
