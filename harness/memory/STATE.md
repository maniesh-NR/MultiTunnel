# STATE — rewritten at the end of every stage. Last update: S26 closeout + v0.19.1 release correction (2026-12-05)

## Current position
- Stage: S26 CLOSED (PR #15 → 8f51e58) + the one-session closeout
  complete: residual CI root cause fixed (D.6 close-flush ACK liveness,
  PR #16 → cb5b880), parked-frame memory growth capped (D.7, same PR),
  v0.19.0 version mismatch corrected as v0.19.1 (PR #17 → 334017e, tag
  v0.19.1 on 334017e). Main HEAD 334017e; main CI #171 4/4 green;
  release run #30 triggered by the tag.
- v0.19.1 content: everything since v0.18.0 — S25 (b5bf3b0 +
  183cd55), S26 (R1–R5 + stale-writer D33) + D.6/D.7 closeout (D34).
  Compiled identity verified pre-tag: `multitunnel version` →
  "multitunnel 0.19.1", CLI banner 0.19.1, mt-app embeds 0.19.1 with
  zero 0.18.0 strings, `mt-app --smoke` exit 0.
- Workspace 564/0; fmt + clippy --workspace -D warnings clean; mt-bond
  integration 11/11 ×5 (3 serial ~18 s + 2 parallel ~11 s — was
  90.9 s before D.6: the systematic 30 s close-flush grace burn is
  GONE, both OS runners now finish the suite in ≤8 s).
- v0.19.0, its tag, release and assets are UNTOUCHED (owner decision);
  the mismatch is documented (tag cut from a tree whose manifest still
  said 0.18.0 — the bump-before-tag convention was missed in the S26
  rush; every previous release bumped first: v0.17.0→cae3f87,
  v0.18.0→f12e013).
- RELEASE VERIFIED (2026-12-05, post-tag audit in a fresh sandbox):
  run #30 (47508379867, tag v0.19.1 → 334017e) SUCCESS, both legs; 3
  assets download-verified — multitunnel.exe PE32+ x64 identifies as
  0.19.1 (7 strings, e.g. "MultiTunnel 0.19.1 diagnostics"), ZERO
  0.18.0 strings, tray PE32+ x64, both merge-server ELFs
  digest-verified (aarch64 d098830b…, x86_64 7c8d0119…, zip cd42c105…
  — match the release API digests); release notes hand-patched via the
  API (4708 chars, the v0.18.0 notes format). v0.19.0 re-audited
  UNCHANGED: tag → 8f51e58, 3 assets, digests match the 2026-12-02
  LEDGER record (zip 903a6154…, x86_64 9e300757…, aarch64 36c21a3b…).

## Next actions
1. Merge this docs closeout PR (branch s26-closeout-docs) once all four
   required CI checks are green; then harness/backup.sh s26-closeout
   and push; update_memory.py at session close.
2. Backlog (top): root-cause the RARE residual one-test outer-deadline
   wedge (simultaneous_death #168 windows; domain_targets #169 ubuntu —
   code-identical sibling runs green, the S19-documented flake
   pattern; NOT the D.6 burn, which is verified gone). Suspected
   ping/ACK-flush starvation under runner load. S28 instrumented the
   diagnosis path: mt-bond `ci-trace` feature (default off),
   bond→test registry + env-gated (`MT_BOND_TRACE=1`) subscriber, all
   11 integration tests registered, independent `diag-trace` CI job
   (ubuntu+windows) uploads the trace artifact on every outcome.
   Next move: catch a wedge in a diag-trace run, read the captured
   trace, and only then claim a root cause. ~1-in-3 runs on
   2026-12-05; costs an empty-commit retrigger each time.

## Watch items (updated)
- ANOTHER sandbox recycle hit after the closeout docs branch was
  pushed (the release-notes patch + asset download-verify ran in the
  fresh sandbox): rustup gone again, ~/.cargo and mt_env.sh gone
  again — reinstall rustup 1.100.1 + the zig 0.14.1 cross toolchain
  before any local cargo gates; working tree may show phantom mode
  flips (100644→100755, zero content diff) after a recycle — `git
  restore .` first, never commit them.
- Disk: 9.9G rootfs — the fresh sandbox starts at ~1.9G used (target/
  gone with the recycle); clean target/debug/incremental before big
  rebuilds (ENOSPC history); CARGO_INCREMENTAL=0 helps.
- job logs downloadable via the run-level logs endpoint with the
  embedded token (the job-level endpoint 401s); background jobs die
  between tool calls — run long builds in the foreground.
- The CI retrigger convention: empty commit on the branch (GitHub's
  rerun-failed-jobs stays unused — repo rule since S26).
- rig coordinate discipline unchanged; z-ai CLI quirks unchanged.

## Prior stages (compressed)
S26 (carrier-lifecycle race: R1-R5 + liveness chain, PR #15, D31/D32 +
D33 stale-writer) → S25 (port exclusions, PRs #13/#14) → S24 (stale-bind
self-heal, PR #9) → S23 (v0.16.0) → … full history in LEDGER.md and the
roadmap entries above.
