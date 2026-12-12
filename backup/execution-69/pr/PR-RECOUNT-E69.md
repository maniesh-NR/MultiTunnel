# PR Recount — maniesh-NR/MultiTunnel (Execution 69, Track D-lite)

Read-only recount via GitHub MCP (`list_pull_requests` state=all/open/closed with
pagination loop, `perPage=100`, terminated on short page; cross-checked with
`search_pull_requests` `is:open` / `is:merged` / `is:closed is:unmerged`;
`pull_request_read` get/get_check_runs/get_status for #19; `list_branches`
paginated). No remote writes/comments/merges, no edits to repo files, no builds.
Baseline: E67 `PR-INVENTORY-AND-REVIEW.md` at
`multitunnel-checkpoint-67-release-pr-backup\02-pr-review\`.

## Totals

| State | Count | Numbers |
|---|---|---|
| Open | **1** | #19 |
| Merged | **19** | #2, #3, #6, #7, #8, #9, #10, #11, #12, #13, #14, #15, #16, #17, #18, #20, #21, #22, #23 |
| Closed, unmerged | **1** | #1 |
| **Total PRs** | **21** | Numbering 1–23 minus #4/#5, which are issues (fixed by #9) |

All three methods agree: `list` all=21 / open=1 / closed=20 (=19 merged + 1 unmerged);
search totals open=1, merged=19, closed-unmerged=1. Pagination: 21 PRs and 23 branches
each fit page 1 (`perPage=100`); loop terminated on the short page — no page 2 exists.

### Reconciliation vs E67 (arithmetic — read carefully)

- E67 claimed **1 open, 17 merged, 1 closed-unmerged = 19 PRs**, and its merged list
  already included **#20 and #21** (merged 2026-12-12T04:51:16Z and 05:03:45Z, before
  the E67 inventory was written).
- Since the E67 inventory, exactly **two** new PRs were opened, both against `main`
  and both merged: **#22** (created 06:14:51Z, merged 06:20:58Z) and **#23**
  (created 10:17:10Z, merged 10:26:43Z, both 2026-12-12).
- Hence merged 17 → **19**, total 19 → **21**, open unchanged at 1. Adding all of
  #20–#23 to E67's 17 would double-count #20/#21 (they are inside the 17) and
  overstate merged as 21 / total as 23 — that arithmetic is wrong. There is no
  #24 or later PR.
- **Any PR opened against `main` since E67 closeout:** only #22 and #23 (above);
  neither is open. No other new PRs.

## Open PRs (only #19) — unchanged since E67

| Field | Value |
|---|---|
| Number / title | #19 — "S28: CI wedge observability — trace registry, env-gated subscriber, independent diag-trace job" |
| Author | maniesh-NR |
| State / draft | open, **draft=true** |
| Head | `vibe/s28-ci-wedge-observability` @ `c103f1d7be32570d26c1462a10f915de9a8069ea` |
| Base | `main` @ `3ff9eb33cb38195ddb8b4eb978e5871c7494870c` |
| Created / updated | 2026-12-05T17:23:36Z / **2026-12-05T17:42:00Z** |
| Mergeable state | `dirty` |
| Size | 3 commits, 11 files, +1149 / −21 |
| Combined status | `pending`, 0 statuses |
| Check runs on head (run 47549357625, 2026-12-05T17:42–17:44Z) | 6 total: 5 success (`diag-trace (ubuntu-latest)`, `diag-trace (windows-latest)`, `test (ubuntu-latest)`, `lint`, `cross-check`), 1 failure (`test (windows-latest)`) |

**Flag ANY change: none.** Head SHA is exactly the expected
`c103f1d7be32570d26c1462a10f915de9a8069ea`, and title, author, base SHA, draft
state, `dirty` mergeable_state, +1149/−21/11-files/3-commits, timestamps, and the
5-success/1-failure check summary are all byte-identical to the E67 review.
`updated_at` has not moved since 2026-12-05 — no pushes, comments, or edits.

## Closed-unmerged (1)

| PR | Title | Closed |
|---|---|---|
| #1 | S19 review: server editing, offline exit-IP + speed test, diagnostics mode, kill switch (v0.13.0) | 2026-11-22T04:10:07Z (base `v0.12-line`, head `main` @ 4923566) |

## Merged since E67 inventory (for the record)

| PR | Title | Head branch / SHA | Merged |
|---|---|---|---|
| #22 | docs: salvage PR #19 wedge analysis into mainline records | `docs/salvage-s28-wedge-analysis` @ 545bfddcf00714dc818d085897f3e6918a5db9a1 | 2026-12-12T06:20:58Z |
| #23 | Post-release transport hardening (E68 R1-R6) | `feat/post-release-transport-hardening` @ 58f50733540e5597ba51a60a5676d29e5e930c27 | 2026-12-12T10:26:43Z |

(#20/#21 merged before the E67 inventory; see reconciliation above. All other
merged PRs #2–#18 are unchanged historical entries.)

## Branches & protection (via `list_branches`, 23 branches)

| Branch | Exists? | SHA | Protected | Note |
|---|---|---|---|---|
| `main` | yes | `f3e4f6f6b531b74bb390da694f71eaccd11d6820` | **true** | Only protected branch |
| `release/prepare-v0.20.0` | yes | `e516e5616fd6c407eaf3b79ab9a68c548bf688c1` | false | Head of merged #21; branch not deleted |
| `feat/post-release-transport-hardening` | yes | `58f50733540e5597ba51a60a5676d29e5e930c27` | false | Head of merged #23; branch not deleted |
| `backup/execution-68` | yes | `7abbd82929a99d30f84f146c310ca17ac465314e` | false | Backup branch only — no PR has this head |
| `backup/execution-67` | yes | `b208b65007509e0dfa2300bbb52222afbde32258` | false | Also present (not asked, noted for completeness) |

All other 18 branches are likewise `protected=false`; `main` is the sole
protected branch. Heads of merged PRs generally still exist remotely (branch
hygiene only, not PRs).

## Surprises

None beyond the reconciliation trap: the only surprise is that a naive
"+#20,#21,#22,#23 since E67" count double-counts — #20/#21 were already inside
E67's 17 merged. True new-since-E67 PRs: **#22 and #23 only**. Open set is
exactly {#19}, unchanged in every field.
