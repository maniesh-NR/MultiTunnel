# E77 baseline (starting state for Execution 77 connectivity hardening)

Carried forward from E76 final (582c44f). PR #36 (fix/e76-incident-ab) had two
Kilo findings open and ubuntu+lint CI failing (E0282):

- CRITICAL src/real_service.rs probe collection: index-order await discarded
  results from links completing while an earlier link hung (Kilo).
- WARNING src/single_instance.rs: empty/partial lock file treated as stale and
  deleted by a concurrent instance (Kilo).

E77 remediation (committed on fix/e76-incident-ab, rebased onto real main f7a5625):
- A: probe_links_mask -> JoinSet completion-order + per-link AtomicBool slots +
  overall deadline + abort_all (cancel); panics leave slot false. Deterministic
  ScriptedLink tests (first/middle/last hang, all hang/fail/succeed, panic).
- B: OS-backed exclusive single-instance lock keyed by state dir (Windows named
  mutex; Unix flock on a kept lock file). PID sidecar is diagnostics-only, never
  authority/reclaim; never kills/signals. Real concurrent-process tests (8 race
  -> exactly one winner) + crash/corrupt-metadata/re-release/access-denied.
- C: explicit Option<String> hint fixes E0282 (ubuntu lint/test).
