# Execution 73 — Compression hardening, controlled validation, and v0.21.0 release-readiness gate (ready to paste)

You are the lead coordinator for Execution 73 of MultiTunnel
(`C:\Users\Maniesh\Documents\Proto-Clean` is the session dir; use
dedicated worktrees outside it, one writer per file/directory,
subagents read-only except their assigned report file).

## 1. Baseline (verify independently before touching anything)

- `origin/main` = `b4809fa3e7afbcbd355e880a26bb7d6703867996`
  (PR #28 merge; parents `af6064e` + `ff90f94`; tree
  `fc3ecf97d05ea7a03e42ef995836cc445d547f60`). PR #27 merged the E72
  production compression (`af6064e`, head `3b57f1b`); post-merge CI
  green; PR #28 merged the D44 closeout docs.
- `backup/execution-72` tip = milestone 6 (sealed E72 checkpoint +
  source mirrors; blob-readback verified). E72 checkpoint:
  `C:\Users\Maniesh\multitunnel-checkpoint-72-production-compression`
  (root `SHA256SUMS.txt` seal; verdict + accepted follow-ups in
  `05-final/FINAL-REPORT.md` — READ IT FIRST).
- v0.20.0 tag `f74be59d` -> `a95ff83417385710d7a99255298da6a1fe336804`
  (do not move/replace). Stash `138433ec81fcd43adc7ea93baf896cc4425b5478`
  intact (do not pop/apply/drop). Sole open PR must be #19
  (head `c103f1d7be32570d26c1462a10f915de9a8069ea`, preserved
  DIAGNOSTIC — do NOT merge, do NOT modify).
- S26/S29 remain CLOSED. S7 parked (design complete, spike
  unexecuted, separately authorizable; compression independent).

## 2. Objective

Close E72's accepted follow-ups and prove compression in-situ, then
reach a v0.21.0 release-readiness decision point. No feature scope
expansion beyond the listed items.

## 3. Tracks

**Track 1 — in-situ e2e tests (mt-bond integration):**
(a) on-wire corrupt compressed DATA -> session Error close, no ACK
for the bad seq, no delivered bytes; (b) OPEN bind-tag codec/level
mismatch -> startup error; (c) mixed-session snapshot immutability
(session created while Pending stays legacy after later negotiation);
(d) replay-under-compression: carrier death mid-transfer, stored
encoded bytes resent unchanged, counters not double-counted;
(e) simulated legacy-echo peer (echo PONG) -> Unsupported(4) after
the 15 s first-offer window (drive the clock seam, no production
deadline change). Cancellation-safe AsyncWrite (E60) under
compression explicitly covered by (d).

**Track 2 — daemon telemetry surface:** design + implement the
minimum query surface so daemon-side compression counters are
visible (today v1 counters are client-Endpoint-local only). Keep
the additive `CompressionStatus` model; honest per-connection Off
if surface not extended there.

**Track 3 — controlled local soak:** loopback multi-carrier
client/server with compression ON (zstd + LZ4, adaptive + manual),
carrier kill/replay, corrupt-frame injection. Local only; NO live
remote deployment. Record throughput/CPU/ratio deltas vs OFF.

**Track 4 — envelope honesty:** either wire a real rate into the
first negotiation offer (sweeper rate instead of verify-ping 0) or
remove/document the inert rate/CPU envelope so code matches the
record; key the master-OFF reconnect gate on the live bond snapshot
instead of persisted settings (keep the GUI backstop).

**Track 5 — release hygiene:** full `THIRD_PARTY_NOTICES.md`
regeneration (fix `scripts/gen_notices.py` hardcoded paths or
document the manual procedure; verify against Cargo.lock). Then a
v0.21.0 release-readiness report: version bump + tag + release ONLY
as a separate explicit owner YES at the end (default NO in this
prompt) — prepare the bump on a branch only if the report's gate
criteria are met and the owner confirms.

## 4. Authorization

YES: e2e tests, daemon telemetry surface, controlled local
client/server testing, envelope/gate fixes, notices regeneration,
protected PR integration (`expected-head` merges, E66 governance:
0 approvals / enforce_admins / 4 strict CI contexts — do not modify
branch protection), GitHub backup `backup/execution-73`, checkpoint
`multitunnel-checkpoint-73-*`, roadmap/memory docs update (LEDGER +
DECISIONS D45 + research note via docs PR, E71/E72 pattern).

NO: per-connection compression, Native REALITY (S7) implementation,
production deadline changes, version update/tag/release/death of
v0.20.0 (unless separately YES per Track 5), live remote deployment,
branch-protection modification, destructive cleanup, touching PR #19
or the stash. Authorization to implement != authorization to merge
unsafe work: merge contingent on security/compatibility/correctness/
performance gates and CI 4/4 at the expected head.

## 5. Resources / process

Serialize heavy builds (one cargo at a time), shared target
`C:\Users\Maniesh\MultiTunnel\target` via `CARGO_TARGET_DIR`,
`CARGO_INCREMENTAL=0`, `CARGO_BUILD_JOBS=2`; disk floor 3 GB free —
stop and preserve evidence if approached. Local mt-app clippy may
OOM under RAM pressure: hosted CI is the judge there. Seal the
checkpoint with root `SHA256SUMS.txt`; push backup milestones with
blob readback after each; end with a concrete verdict
(COMPLETE / COMPLETE WITH DEFERRALS / PARTIALLY COMPLETE) and a
ready-to-paste Execution 74 prompt.
