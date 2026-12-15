## Supplement (later E77 commits + Workstream D disposition)

- 76d53d8 fix(e77): treat WAIT_ABANDONED as acquire (crash recovery), not failure.
  Kilo review finding: the Windows mutex catch-all refused startup on WAIT_ABANDONED,
  but WAIT_ABANDONED means the prior owner died and ownership is granted to the caller
  (the crash-recovery case). Fixed via a testable classify_wait (WAIT_OBJECT_0|WAIT_ABANDONED
  => Acquired, WAIT_TIMEOUT => Conflict, other => Failed) + deterministic test
  wait_abandoned_is_acquire_not_failure. All 6 single_instance tests pass; windows+linux clippy clean.

- Workstream D (APIPA runtime recovery) audit disposition: NO code change.
  The hypothesized defect (stale cached bind source / APIPA treated as permanently valid /
  wrong branch) is DISPROVEN: AdapterBindSource::current_bind re-enumerates adapters every
  call (runtime-fresh, holds only an id), and APIPA is skipped at bind time (resolve_bonded)
  and deliberately pinned mid-session (commit acfe37d: 'a mid-session APIPA return does not
  unpin' — intentional, to avoid mis-egress). Audit surfaced (no change; documented):
  * D1 recovery-liveness POLICY GAP: after the 5-respawn budget, `degraded` is sticky (never
    cleared) and nothing rebuilds the bond set / re-resolves, so auto re-bind works only
    inside the respawn window; afterwards a link stays dead until manual reconnect (mixed-
    adapter link deprioritized but never removed/rebuilt). Audit explicitly calls this a
    policy call (the 'does not unpin' design is intentional) and does NOT assert it is a
    mandatory defect — left as a product decision, not changed here.
  * D2 latent: refresh_bind is trigger-dependent (respawn / bind-signature), no independent
    liveness re-resolution — if the bind-broken signature is not emitted, a stale pin could
    persist. Latent, lower severity.
  * D3 minor/latent: enumerate_adapters fail-open (empty vec on error) -> current_bind None
    -> engine dials unpinned for one spawn (narrow; contradicts 'never silently unpin'
    intent). Not changed (latent; would require altering the fail-open contract).
  * D4 coverage gaps: no unit test for the APIPA-only skip in resolve_bonded; the
    APIPA->valid-IP recovery path is untested. Noted for follow-up; not itself a defect.
  Conclusion: implement D only where a defect is established; the headline hypothesis is not
  a defect, and D1 is an intentional policy choice — so D is audited+documented, not fixed,
  in this remediation.