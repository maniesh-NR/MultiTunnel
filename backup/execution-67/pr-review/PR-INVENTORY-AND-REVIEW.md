# PR Inventory and Review — maniesh-NR/MultiTunnel (Execution 67, Track B)

Read-only analysis. No repository files edited, no cargo builds run, nothing pushed/merged/commented.
Local checkout `C:\Users\Maniesh\MultiTunnel` @ `35e42d3` (`feat/ui-foundation-phase`, merged into main
via PR #20 merge commit `003c9e4`); `origin/main` verified = `a95ff83417385710d7a99255298da6a1fe336804 (a95ff83)`.
All "current main" checks below were done against the `a95ff83` tree (`git grep`/`git show`), not the working tree.

Method: GitHub MCP `list_pull_requests` (state=open and state=closed, perPage=100, single page sufficient —
totals < 100), cross-checked with `search_pull_requests` (`is:pr is:open` / `is:merged` / `is:closed is:unmerged`),
`pull_request_read` (get / get_files / get_commits / get_check_runs / get_status / get_reviews /
get_review_comments / get_comments / get_diff), plus local `git log/diff/grep` against `a95ff83`.

## 1. Inventory summary

| State | Count | Numbers |
|---|---|---|
| Open | **1** | #19 (draft) |
| Merged (historical) | 17 | #2, #3, #6, #7, #8, #9, #10, #11, #12, #13, #14, #15, #16, #17, #18, #20, #21 |
| Closed, unmerged (historical) | 1 | #1 "S19 review…" (closed 2026-11-22) |
| Total PRs | 19 | #4/#5 in the numbering are issues (fixed by #9), hence the gaps |

Most recent merges integrated into `a95ff83`: **#20** "Foundation Phase integration and S26 transport reliability
remediation" (merged 2026-12-12T04:51:16Z) and **#21** "Prepare v0.20.0 release and close S26" (merged
2026-12-12T05:03:45Z; head `e516e56` = v0.20.0 bump, merge commit = `a95ff83` itself). 19 remote branches still
exist on GitHub, including heads of already-merged PRs (branch hygiene only; not PRs).

## 2. The one open PR: #19

| Field | Value |
|---|---|
| Number / title | #19 — "S28: CI wedge observability — trace registry, env-gated subscriber, independent diag-trace job" |
| URL | https://github.com/maniesh-NR/MultiTunnel/pull/19 |
| Author | maniesh-NR (commits authored by "Vibe Nuage Agent", co-authored maniesh-NR) |
| State / draft | open, **draft** |
| Head | `vibe/s28-ci-wedge-observability` @ `c103f1d7be32570d26c1462a10f915de9a8069ea` |
| Base | `main` @ `3ff9eb33cb38195ddb8b4eb978e5871c7494870c` (2026-12-05, pre-#20/#21) |
| Commits | 3: `ad1d72c` S28 implementation; `fb728ce` **empty-commit CI retrigger** (zero diff, verified); `c103f1d` ledger entry with captured-wedge analysis |
| Size | +1149 / −21, 11 files |
| Created / updated | 2026-12-05T17:23:36Z / 2026-12-05T17:42:00Z (no activity since) |
| Mergeable state | **`dirty`** (GitHub-computed conflicts vs current main) |
| Labels / assignees / milestone | none |
| Reviews / review threads / comments | 0 / 0 / 0 |
| Combined commit status | `pending`, 0 statuses (no classic status checks) |
| Check runs on head `c103f1d` (2026-12-05T17:42Z) | 5 success (`diag-trace` ubuntu+windows, `test` ubuntu, `lint`, `cross-check`), 1 failure (`test` windows-latest) — i.e. head was never fully green, and checks are 7 days stale vs `a95ff83` |

### Files changed (verified via MCP `get_files` and local `git diff 3ff9eb3..c103f1d`)

| File | +/− | Nature |
|---|---|---|
| `crates/mt-bond/src/trace_registry.rs` (new) | +903 | bond→test registry + hand-rolled env-gated `CiTraceSubscriber`, with unit tests |
| `.github/workflows/ci.yml` | +43 | new independent `diag-trace` job (ubuntu+windows, no `needs:`), trace artifact `if: always()` |
| `crates/mt-bond/src/endpoint.rs` | +86/−6 | tracing callsites only (ping/pong trace, ack-flushed debug, flush-window/CLOSE-expiry warns, `bond=` field on carrier events) |
| `crates/mt-bond/tests/integration.rs` | +58 | `trace_init()`/`register_bond()` helpers + registration at all 11 bond-creation sites (count verified) |
| `crates/mt-bond/Cargo.toml` | +10 | `[features] ci-trace = []` (default OFF) |
| `crates/mt-bond/src/outbound.rs` | +9 | feature-gated read-only `bond_id()` accessor |
| `crates/mt-bond/src/lib.rs` | +4 | feature-gated `pub mod trace_registry` |
| `PROJECT_MEMORY.md`, `harness/ROADMAP.md`, `harness/memory/LEDGER.md`, `harness/memory/STATE.md` | +40/−15 | docs/ledger (incl. the Wedge A/B analysis in `c103f1d`) |

### Staleness / conflict analysis vs `a95ff83`

- Merge-base(`c103f1d`, `a95ff83`) = `3ff9eb3` = PR base. Main has **22 commits** not in the PR branch
  (all of #20 Foundation+S26 remediation and #21 v0.20.0 prep).
- **8 of the 11 PR files were also changed on main since the base** (`endpoint.rs`, `outbound.rs`,
  `mt-bond/Cargo.toml`, `tests/integration.rs`, `PROJECT_MEMORY.md`, `ROADMAP.md`, `LEDGER.md`, `STATE.md`;
  main-side diff on just those 8 files: +2939/−258). Only `ci.yml`, `mt-bond/src/lib.rs`, and the new
  `trace_registry.rs` are untouched on main. GitHub agrees: `mergeable_state = dirty`.
- The overlap is in exactly the rewritten transport paths: main-side `8591183` (ordered OPEN/DATA admission,
  per-session guard), `732b2c0` (directional shutdown/final data), `4009922` (confirmed CLOSE transmission),
  `7aed817` (cancellation-safe `AsyncWrite`, `outbound.rs` +626 in that commit alone). `flush_then_close` still
  exists on main (`endpoint.rs:2001`) but is rewritten (liveness-aware active-retransmission window,
  `endpoint.rs:2016-2074`), so PR trace anchors ("CLOSE sent (in flight)", "delivery window expired") were
  written against the pre-remediation close loop and must be re-anchored, not cherry-picked blindly.
  `flush_session_ack` (`endpoint.rs:1476`) is structurally similar, so that one hunk is the most portable.

### Technical correctness (as authored, Dec 5)

- Endpoint hunks verified line-by-line: **instrumentation only**. The ack hunk converts `if let Err` to
  `match` preserving the `schedule_bytes` call and error log verbatim; the only extra work is one
  `lock(&session.unacked).len()` read before the existing `clear()` and a `first_send` bool. No changes to
  lifecycle, carrier selection, ACK/replay, close semantics, timeouts, or lock ordering in the diff.
- Registry: refcounted guards, Drop cleanup (incl. panic unwinding and early returns), same-test
  re-registration idempotent, foreign-test collision refused with a loud warn, tracing events emitted
  **after** releasing the table lock (deadlock avoidance documented and tested). Sound design for its purpose.
- Subscriber: env-gated (`MT_BOND_TRACE=1`), foreign-subscriber tolerant, event-capped (20 000 default /
  30 000 in CI) with one explicit limit line, bounded 4096-line sink, field-name privacy redaction,
  `[<test>]` attribution with honest `?` fallback. Minor defects (diag-only impact): the span map is never
  evicted on span close (unbounded in principle, tiny in practice for these tests); `expect()` on a poisoned
  registry/sink lock inside `Guard::drop` could panic during unwinding in `ci-trace` builds; `sole_active()`
  double-checks `active()==1` then calls `sole_owner()` (redundant but harmless).
- Production surface: everything except the new `endpoint.rs` callsites is behind `cfg(feature="ci-trace")`,
  so default binaries compile no registry/subscriber. The new callsites themselves are **unconditional**
  tracing macros (trace/debug level) — behaviorally inert without a subscriber, but they do compile into
  production and would add per-ping/per-ACK-flush lines wherever a debug/trace subscriber is installed.
  Worth a conscious decision (keep vs cfg-gate) on any re-port.
- CI job: `shell: bash` + `tee` correctly fails through the pipe on GH runners; artifact uploaded
  `if: always()`; failures deliberately unsuppressed. Cost/design note: it duplicates the bonded suite on
  both OSes and will itself go red whenever the residual wedge fires (observed: ubuntu diag legs red in
  runs 47547584866 and 47548953658 per the PR's own ledger entry, while the final head run had diag green
  and ordinary `test (windows)` red). Action versions are major-tag pinned, consistent with the existing workflow.

### Transport-invariant risk

As authored: **low for default builds** — no ordered OPEN/DATA, ACK-frontier, admission/sealing, replay,
confirmed-CLOSE, cancellation-safe-write, or bounded-buffering logic is altered (see hunks above); the
subscriber's caps bound its own buffering. The risk is entirely in the *port*: conflict resolution against
the rewritten close (`4009922`), shutdown (`732b2c0`), ordered-admission (`8591183`), and cancellation-safe
`AsyncWrite` (`7aed817`) paths must re-verify each invariant at the new anchor points. A naive
"resolve conflicts and merge" would be unsafe review practice even though the original diff is inert.

### Test adequacy (as authored)

Strong for a diagnostic: registry/subscriber unit tests (cleanup, early-return, idempotence, collision,
panic unwinding, 8×25 concurrent registration, 16-thread contention; render/attribution, disabled mode,
foreign subscriber, event limit, redaction, parallel attribution, sole-owner fallback), `register_bond`
wired at all 11 integration sites, author-reported local gates clean (fmt, clippy `-D warnings` default +
ci-trace incl. windows-gnu, workspace 564/0 default-feature, ci-trace 54 lib + 11 integration serial
11/11). Caveats: no independent review ever landed (0 reviews/comments); head CI never fully green
(windows ordinary test failed on the wedge itself); author-reported gates were not re-run here (read-only task).

## 3. PR #19 special attention: diagnostic-only? unique value? already incorporated?

- **Diagnostic-only: yes, explicitly.** The PR body and ledger state the wedge is "NOT fixed and NOT
  root-caused"; it changes no runtime behavior and its CI job exists to capture a trace artifact when the
  (still-open) residual wedge next fires. Its two captured instances (ledger `c103f1d`) localize the stall to
  the **daemon's echo-relay / close-forwarding path** on ubuntu runners — heartbeat healthy, ping/ACK-flush
  starvation refuted for Wedge A — on pre-#20 code.
- **Unique production value: none directly; real diagnostic value.** Nothing in it ships to users. Its value
  is (a) the `ci-trace` apparatus itself, and (b) the Wedge A/B trace analysis in the `c103f1d` ledger entry,
  which **is not on main** (main's `PROJECT_MEMORY.md:85-92` still lists the residual wedge as top backlog
  with the pre-#19 hypothesis "suspected ping/ACK-flush starvation").
- **Already incorporated: no.** `git grep` of `a95ff83` for `ci-trace|trace_registry|MT_BOND_TRACE|diag-trace`
  returns nothing; main `ci.yml` has only `test`/`lint`/`cross-check`. The *need* it addresses is still open
  on main; only its code and analysis are missing — and both are anchored to a close/outbound implementation
  that #20 rewrote, so the captured A/B instances may not even reproduce as-is.
- Roadmap alignment: aligned as a backlog instrument (S28 authorized Option 1; main still prescribes
  "init a tracing subscriber (env-gated), catch a wedge, correlate the trace"), misaligned as a merge
  candidate today (draft, dirty, stale docs hunks against FOUNDATION-rewritten memory files, empty commit).

## 4. Classification, next action, integration order

Exactly one class per open PR (there is only one):

| PR | Classification | Smallest next action |
|---|---|---|
| #19 | **DIAGNOSTIC OR EXPERIMENTAL** | Maintainer decision, in order: (1) salvage the Wedge A/B analysis from `c103f1d` into main's memory docs (small docs-only change; the analysis is currently only on the PR branch); (2) then either close #19 as superseded-by-rewrite, **or** re-port `ci-trace` fresh onto current main as a new draft — re-anchored trace points in the new `flush_then_close`/confirmed-CLOSE path, `bond_id()` accessor onto rewritten `outbound.rs`, registrations onto the current integration suite, regenerated docs hunks, drop empty commit `fb728ce`, fix span-map eviction + `expect()`-in-Drop, decide cfg-gating of endpoint callsites, re-run fmt/clippy (default + ci-trace)/serial integration gates. Do not merge #19 as-is. |

Dependency graph: #19 has **no dependencies and blocks nothing**. Its only prerequisite context is current
main (`#20`/`#21` already merged) as the re-port target. Suggested integration order for the backlog:
(1) docs-salvage of the A/B analysis → (2) optional fresh `ci-trace` re-port PR, merged standalone (after
v0.20.0 only if a diag job is wanted before the next release cut; otherwise defer until the wedge next
appears on post-#20 main CI, to avoid paying a second flaky bonded-suite job for nothing) → (3) close #19.
No other ordering constraints exist in the open-PR set.

## 5. Historical PRs (brief, for the record)

Merged (17): #2 dependabot cargo bump; #3 S23 open-folder/reset; #6/#7/#8 UI clarity/layout; #9 S24
stale-bind self-heal; #10 page alignment; #11 truncated OPEN reject; #12/#13/#14 port-exclusion detection;
#15 S26 carrier-lifecycle race; #16 S26 close-flush ACK liveness (D.6/D.7); #17 v0.19.1 version correction;
#18 S26 closeout docs; #20 Foundation Phase + S26 transport remediation; #21 v0.20.0 release prep.
Closed unmerged (1): #1 S19 review (2026-11-22, superseded by the S19–S23 line). Nothing historical is
reopenable or relevant to the current open set beyond #20/#21 being the rebase target noted above.
