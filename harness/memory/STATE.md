# STATE - last update: Execution 68, S26 residual hardening (S26/S29 CLOSED; v0.20.0 published)

## Current position
- Execution 68 (2026-12-12) post-release hardening: R1 pending-pump
  termination fixed (session_pump races termination; red/green), R2
  blackout-restore characterized, R3 trust boundary recorded (D40),
  R4 linger-failure logging, R5 SOCKS diagnosability (unresolved,
  test-only), R6 exact-charge/replacement/real-waker regressions.
  v0.20.0 tag/release untouched; workspace version still 0.20.0.
- Stage: S26 transport remediation IMPLEMENTED AND LOCALLY VERIFIED
  (Execution 60, commit 7aed817; integrated to main as merge commit 003c9e4f,
  tree 9496c0e0...). S26 is CLOSED (Execution 66); the follow-up is complete.
  The S26 carrier-lifecycle race (R1-R5) was fixed in PR #15; the D.6/D.7
  closeout fixed the residual CI wedges in PR #16; the v0.19.0 version
  mismatch corrected as v0.19.1 in PR #17.
- Execution 58 (2026-12-11) implements the sender-owned transmission
  completion invariant and resolves both blockers that caused the
  Execution 57 candidate to be rejected: (1) close completion no longer
  reads replay-map emptiness (a concurrent replay temporarily removes the
  tail it is retransmitting) - it requires a monotonic cumulative-ACK
  frontier to reach the sealed sequence boundary; (2) grace expiry with
  unconfirmed DATA now terminates the peer with CLOSE(Error) instead of a
  misleading clean CLOSE(Eof). Sequence assignment and boundary sealing
  share one admission lock, so no write can slip past the boundary;
  replay/park/resume never resurrect a confirmed sequence; the outbound
  AsyncWrite resumes a parked write exactly once and drains it before
  shutdown. Independent-review follow-ups are also fixed: a truncated
  half-close delivers a local terminal Error (the read side can no longer
  hang), a truncated forward stream aborts the target socket (RST, never
  a clean FIN after a partial request), an ACK for an unadmitted sequence
  is ignored rather than clamped, and the late-ACK regression now uses a
  genuinely admitted tail.
- Execution 60 (2026-12-11) fixes the confirmed Execution 59 AsyncWrite
  cancellation defect in BondStream: a write returning Pending had already
  admitted/copied its bytes into a parked send_data future, so cancelling
  it still transmitted those bytes, a following shorter write returned the
  first buffer's count (11 for 5 bytes) and was dropped, and flush
  committed cancelled bytes. Waiting and acceptance are now separate:
  poll_write waits only on a payload-independent carrier-capacity
  reservation (no payload, no sequence) and admits exactly the current
  buffer's prefix in the poll returning Ready(Ok(n)); flush/shutdown
  discard an unused reservation and never commit cancelled bytes.
  Slot acceptance charges carrier queued/assigned like send_bytes, and a
  write pending across termination errors instead of silently succeeding.
  The two E59 diagnostics are permanent gated-queue regressions (plus
  flush/shutdown/repeated-poll/partial/termination coverage and two
  endpoint reservation tests); both fail on ba32ba9 and pass 3/3 here.
  Independent review: GO after F2/F3/F4 fixes. Hosted exact-candidate CI
  pending on this head; S26 remains OPEN.
- Execution 56's "0/17" diagnostic claim is RETRACTED: the fixture
  targeted the daemon's protocol listener with no responding target, so
  it never exercised the half-close response path. The real-target
  17-byte EOF-conditioned response control passes on 9866eb0 and after
  the Execution 57 sleep deletion; a 4 KiB echo is separate coverage.
- Execution 53 adds the terminal handoff and session ownership
  corrections: failed OPEN/DATA handoff claims terminal state under the
  reorder guard; async finish_close(Error, true) after release; DATA
  backlog reserved before enqueue, rolled back on failure; instance-
  specific session ownership (pump retains original Arc<Session>;
  cleanup uses Arc::ptr_eq); SessionRegistry with active/pending_close
  maps and atomic conditional removal; session ID allocator stops at
  zero (try_update), fresh bond required on exhaustion; upstream pump
  calls account_read on DATA dequeue.
- Execution 55 discovered a half-close truncation defect: the CLOSE frame
  handler sent local EOF before the downstream pump completed, silently
  truncating server response data. Execution 56 fixes this by deferring
  application-visible EOF until the downstream pump finishes.
- 12 focused regressions: 7 original ordering + 3 handoff wire (failed
  OPEN, failed DATA, partial batch) + 1 stale cleanup + 1 stale writer.
  Mutation protection: structural lock-held assertion catches publication-
  outside-lock regression.
- New deterministic regressions (Execution 58): the replay-owned tail
  must not be treated as delivered (test-only gate pauses the production
  replay between remove and reinsert), grace expiry with unconfirmed DATA
  must emit CLOSE(Error) and reap, a truncated half-close must deliver a
  local terminal Error, and a truncated forward stream must abort the
  target rather than send a clean FIN. All four fail with the pre-fix
  predicates restored and pass 3/3 on the final source.
- Windows: fmt clean, diff-check clean, workspace 621/0, clippy -D
  warnings clean, release build OK, mt-bond lib 64/64, integration 14/14.
- Linux: not re-run locally in Execution 60 (host disk-full during local
  builds; WSL not attempted); the authoritative Linux gate is hosted
  Ubuntu CI on this exact head. Historical note: full-workspace local
  attempts in earlier executions hit only the documented S17 socks-probe
  timing flake (passes 5/5 in isolation).
- S29 CLOSED (Execution 43). Foundation branch `feat/ui-foundation-phase`
  at 7aed817 plus this docs commit, pushed as a non-force fast-forward to
  PR #20 (draft); no merge, tag or release.

## Execution 21 (2026-12-08) - UI foundation
- Branch `feat/ui-foundation-phase`. The UI-10/UI-12/UI-25 work in
  `crates/mt-app/src/{theme.rs,screens.rs,app.rs}` and the docs are COMMITTED as
  `7edbd55` (see the Execution 22 entry below); the working tree is clean.
- UI-07 COMPLETION LANDED IN THE SAME COMMIT: `ea82c94` references
  `empty_states::*` without defining the module, so it does not build on its own.
  The Foundation commit `7edbd55` added the module and the five screen integrations.
- UI-10 DONE: 11 shared text-role helpers in `theme.rs`; 55 inline
  size/color sites converted in `screens.rs` (68 helper call sites in total);
  both scaffolds use `screen_title`.
- UI-25 PARTIAL BY DESIGN: iced 0.13 has no focus traversal, focus ring or
  accessibility tree, so Tab order / focus visibility / accessible names cannot
  be implemented with public APIs. Shipped an Escape safety net (topmost overlay
  dismissal, one layer per press) with 4 tests. Do NOT claim full keyboard
  accessibility.
- UI-12 DECIDED (D35): keep the public-API tooltip + inline captions (A/C);
  `advanced` NOT enabled (B rejected - no focus manager). Tooltip is hover-only.
- CRITICAL GUI CRASH FIXED: `empty_state` filled the scroll axis inside page
  scrollables -> iced panic on real launch. Now `Length::Shrink`. The headless
  `--smoke` path cannot catch layout panics (it never enters the iced runtime).
- GATES: fmt clean; diff --check clean; workspace 588/0; clippy --all-targets
  clean; release build OK; `--smoke` exit 0 (debug+release); real GUI launch
  alive 8-10 s with empty stderr (debug+release).
- INDEPENDENT ACCEPTANCE: PASS. Two read-only audit rounds; all High/Medium
  findings fixed and re-verified (Escape keeps an in-flight import preview / a
  saving Edit draft - 2 more tests; help_icon is a non-interactive container and
  sits beside its control; duplicate always-on-top switch removed; stale comments
  corrected). Open Low/Info: paste text survives paste-preview Escape; Escape
  auto-repeat dismisses per tick; ~70 inline text sites (mostly component labels).
- Xvfb rig pixel check: deferred at this baseline; completed in Execution 39
  (see the follow-up below).
- EXECUTION 22 (2026-12-08) PRE-COMMIT AUDIT: independent review verdict COMMIT
  WITH NOTES - all notes addressed (UI-07 scope stated; em-dashes restored in 6
  user-visible strings; duplicate banner comment removed; counts corrected;
  Xvfb check recorded as deferred). The user then authorized the commit.
- FOUNDATION PHASE COMMITTED (Execution 22, 2026-12-08):
  `7edbd553cd4b7c3bc7c5ac086a5c719d71abdd38`
  `feat(ui): complete foundation visual hierarchy and UI state improvements`,
  parent `ea82c94`, on `feat/ui-foundation-phase`; integrated baseline `c02181a`
  remains an ancestor. Exactly 8 files, 852 insertions, 347 deletions; working
  tree clean after the commit. Author identity recorded neutrally as the
  configured `Copilot App <223556219+Copilot@users.noreply.github.com>` (not
  changed, commit not rewritten). Post-commit checkpoint
  `multitunnel-checkpoint-22-postcommit` verified: bundle okay, 20 manifest
  entries, 0 mismatches. NO push, tag, merge, publication or history rewrite.
- Execution 23 (2026-12-08) reconciled this file and the LEDGER with the commit
  above; documentation only, no source change.

## Execution 41 (2026-12-09) - S29 follow-up

- Local implementation commit `e40e65841cff2f094601e6ad37e14bfa1777a78f`
  on `feat/ui-foundation-phase` matches the Execution 40 audited patch and
  Execution 39 validated source. The standalone `mt-app --fixture no-adapters`
  starts with 0 available, selected, and bonded adapters and 0 links.
  The dedicated card is fixture-only and disconnected; real-service behavior
  is unchanged.
- The Xvfb deferral is resolved. Eight originals from one ELF cover default
  and empty Status plus initial and scrolled Settings at both scales. The rig
  correlated process identity and runtime screen with each PNG, and both
  Settings runs moved 720 logical pixels. See the Execution 39 screenshot
  matrix and Execution 40 independent audit. AI-assisted review passed 8/8;
  the owner subsequently confirmed personal inspection and acceptance of all
  eight original PNGs in Execution 42. Execution 43 records S29 closure.
  These fixture-only captures do not test Open Adapters interaction, serve
  as a reference-image comparison, or demonstrate production hardware-loss
  recovery.
- Native Windows gates passed on the completed 593-test full rerun after a
  domain-target timeout in the initial run. The recurring failures are open
  under the roadmap's **S26 follow-up - mt-bond integration deadlines**.
- Evidence: `multitunnel-checkpoint-38-fixture-remediation`,
  `multitunnel-checkpoint-39-status-empty-state-remediation`,
  `multitunnel-checkpoint-40-precommit-audit`, and
  `multitunnel-checkpoint-41-commit-and-reconciliation`.
- Owner confirmation and closeout: `multitunnel-checkpoint-42-foundation-closeout-audit`
  and `multitunnel-checkpoint-43-s29-closure-integration-readiness`.

## Next actions

1. S29 and the documented Foundation implementation scope are complete.
   Verify required checks for the exact integration candidate before merging;
   S29 closure does not establish merge or release readiness.
2. Keep keyboard accessibility beyond Escape and the existing non-blocking
   UI improvements deferred. Any merge requires separate authorization.
3. Investigate the `mt-bond` deadlines before declaring release readiness;
   explicitly assess the unresolved risk for merge readiness.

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
