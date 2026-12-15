# execution-77 journal — connectivity hardening (PR #36 remediation)

Outcome: PR #36 MERGED into main (merge commit 255a7d1; parents f7a5625 + 76d53d8).
GCP runtime work BLOCKED (Compute Engine API SERVICE_DISABLED; VM not assumed destroyed).
§12 gate: do not resume E75 / campaign 8 / M5 / M7 / live until authorized connectivity
restored AND headroom + tunnel stability established.

Milestones (each pushed + readback-verified: local commit SHA == remote, and tree match):
- 00-baseline: E77 starting state (Kilo findings, E0282) + GCP preflight + main-tip correction.
- 09-incident-fixes (+ supplement): commits A/B/C/lint/E/WAIT_ABANDONED with SHAs, audits
  (D no-change, E defect+fix), verification matrix, linux-clippy repro method, and the
  WAIT_ABANDONED + Workstream D dispositions.
- 10-final-report-e77: final report A-P + ready-to-paste E78 prompt + post-merge verification.

Commits (branch fix/e76-incident-ab, rebased onto real main f7a5625; the E77 summary had
main-tip inverted — f7a5625 is 65 commits ahead of c02181af):
- acfe37d / bcd6603  E76 A/B and C (incidents)
- bf0c2ff  E0282 Option<String> (ubuntu build fix)
- cf074b1  probe_links_mask completion-order + deadline/cancel + deterministic tests (A)
- 3e9a2cb  OS-backed crash-safe single-instance lock (state-dir keyed; sidecar diagnostics-only;
           never kills/signals) + libc (B)
- 0442769  linux clippy fixes in the unix path (never-read File field; open truncate undefined)
- 996a1a9  Workstream E: address-aware bounded netstat owner-PID hint + 5 unit tests
- 76d53d8  WAIT_ABANDONED => acquire (crash recovery) + deterministic test (Kilo finding)

Linux lint root-cause: unix-only clippy in single_instance (invisible to windows clippy);
reproduced via a zig-cc shim linux-target clippy (zig 0.17.1); fixed (allow(dead_code) on the
held File; explicit truncate(true) on the lock-file open).

Audits:
- Workstream D (APIPA): hypothesis DISPROVEN (current_bind runtime-fresh; APIPA skipped at bind,
  intentionally pinned mid-session). D1 policy gap (sticky degraded, no rebuild; audit calls it a
  policy choice, not mandatory) / D2 latent / D3 latent / D4 coverage — documented, NO code change.
- Workstream E (netstat): defect established+reproduced (port-only misattribution; unbounded
  netstat in async) -> fixed (address-aware matcher + bounded async + 5 tests).

Merge: GraphQL mergePullRequest (REST /pulls/36/merge returned 404 with a write-capable token
across bodies/methods). Merge commit 255a7d1; parents f7a5625 + 76d53d8; PR #36 closed/merged;
post-merge CI on 255a7d1: 4/4 green (test ubuntu/windows, lint, cross-check).

GCP: authenticated, but Compute Engine API SERVICE_DISABLED -> cannot enumerate VM / obtain
target / SSH. No indefinite retries; no API enablement, no VM/firewall/SSH changes, no paid
resources; VM not assumed destroyed. Runtime remediation / E75 deploy / campaign 8 / M5 / M7 /
live: BLOCKED until API enabled + VM reachable + §12 headroom+tunnel-stability.