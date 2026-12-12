# Execution 68 — S26 Residual Hardening (mt-bond)

## Mission
Close the non-blocking S26 residuals carried in the ROADMAP S26 CLOSED entry
(origin/main) without reopening S26/S29 acceptance. No wire-protocol or
deadline changes unless separately authorized.

## Baseline
- main e5373ca0fb86b33ff9fe7abcca64c8746e4b7a0d07732cfa0d03 (or newer; re-verify live).
- v0.20.0 published (tag on a95ff83...); do not move it.
- Protection: 4 required CI contexts (strict), 0 required approvals (D39),
  admins enforced.

## Scope (in order)
R1. Pending-pump termination: add a regression proving the daemon session
    pump terminates when the peer half-close notification races a blocked
    target write on current main; fix only if the regression fails.
R2. Carrier-blackout no-gap residual: characterize with a deterministic
    test (dead bond, caught-up peer); document exact bound; fix only if a
    bounded, wire-compatible remedy exists without deadline changes.
R3. Frame-Kind trust boundary: record the threat-model note (bond layer
    assumes authenticated carriers via REALITY tunnel); no protocol change
    without separate authorization.
R4. Best-effort SO_LINGER: surface setsockopt failure as a tracing warn;
    keep forget() semantics; add/extend the truncated-forward regression
    to cover the failure path if injectable without new dependencies.
R5. SOCKS timing flake: test-only hardening of
    socks_probe_total_deadline_bounds_byte_dripping_proxy (no production
    deadline change, no weaker assertion). Preserve first failure if seen.
R6. E60 follow-up tests: exact charge-length assert for slot acceptance;
    replacement-carrier-during-pending regression; real-waker wakeup test
    for poll_accept_frame.

## Acceptance
- Each item: red/green or explicitly documented negative result with evidence.
- cargo fmt/clippy -D warnings clean; workspace 621+new tests green locally;
  hosted CI 4/4 on the PR head; independent review for any production change.
- One scoped PR (or two if R1/R2 require code vs test-only split); merge
  only under policy-compliant approval (0 required) with expected-head
  safeguard; verify integrated tree.

## Boundaries
No new features (S7 native REALITY stays parked pending design stage),
no wire/deadline changes, no dependency upgrades, no tag/release,
S26/S29 remain CLOSED.
