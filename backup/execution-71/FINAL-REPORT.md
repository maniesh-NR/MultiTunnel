# Execution 71 — Final report

**Verdict: CONDITIONAL GO** (D43) for a future separately authorized
limited production implementation of tunnel compression
(stream-bonding only, default OFF). No production code, wire protocol,
dependency, version, release, or branch-protection changes were made.
Published v0.20.0 untouched. S26/S29 remain CLOSED.

## Tracks

- **A (native prototype)**: standalone Rust crate (checkpoint +
  `backup/execution-71/prototype/`; NOT a workspace member): zstd
  0.13.6 + lz4_flex 0.11.7 (safe-decode/checked-decode pinned).
  Negotiation/legacy fallback, per-block framing with stored bypass,
  compress-once admission, decoder caps, config, stats, policy.
  Gates: **23/23 tests**, fmt clean, clippy `--all-targets -D warnings`
  clean (`CARGO_INCREMENTAL=0`, serialized).
- **B (negotiation experiment)**: mutual-cap intersection,
  preference persistence on refusal, honest legacy stored fallback,
  negotiation-gated decode. Zero production framing touched.
- **C (native benchmarks)**: 128 rows at real 1/4/16/64 KiB DATA
  blocks (`results-native.csv`), round-trip asserted every row.
  At 16 KiB: slow-link optimum zstd@7 (text −80.2% vs raw @1.5 Mbps,
  767 µs/block); @10 ties; @13 loses end-to-end (3.3 ms/block,
  +171% vs raw @100 Mbps) → **operating cap revised 13 → 10 (D43)**.
  Level cliff 3→7 (228→20 MB/s) makes per-block latency a first-class
  adaptive signal. **lz4_flex has no pure-Rust level ladder** (581 MB/s,
  27 µs/block single point) → LZ4 binding (single-point vs C frame
  ladder) is an explicit owner/gate decision.
- **D (config/interface/telemetry prototype)**: config slice proven
  (serde defaults, old-file loads OFF, load validation, exhaustive
  codec mapping); telemetry counted once from the admitted Block
  (replay no-op). GUI pixels NOT prototyped — E70 interface design
  stands as spec; building against forked mt-app judged
  disproportionate/risky for production-tree purity (scoped deferral,
  recorded in NATIVE-REPORT §4).
- **E (independent security/transport review)**: GO-WITH-FIXES. All 3
  P1s closed in-prototype + pinned by tests: negotiation-gated decode,
  zstd `WindowLogMax` 32 KiB ceiling, binding ceiling/stored-only at
  encode. Cheap P2 closures included; remaining items (decoder
  fuzzing, framing-layer caps, in-situ pump validation) are
  production-gate obligations.
- **F (PR review + integration + backup)**: live open PRs at start:
  exactly #19 (unchanged head `c103f1d`) → disposition reused,
  preserved unmerged. Docs-only PR #26 (head `73e63f3`, required CI
  4/4 green) merged with expected-head safeguard as `b7603cc`
  (tree `91028441…` verified identical to head tree; parents
  `45f4280` + `73e63f3`). Carries research doc + D43 + LEDGER exec71.

## S7 reconciliation (read-only)

Design/licensing assessment complete in E69; bounded spike deferred
by the E70 owner amendment, unexecuted, separately authorizable.
Compression is edge-agnostic (mt-bond payloads, any edge transport);
no dependency on Native REALITY in either direction.

## Evidence locations

- GitHub backup branch `backup/execution-71`: milestone 1 `ae7f95f`
  (initial checkpoint), milestone 2 `38a82d6` (prototype + results),
  milestone 3 `807c5e2` (review + P1 closures), this finalize commit.
  Readback hash-verified after each milestone (0 mismatches).
- Local checkpoint `multitunnel-checkpoint-71-native-compression-prototype`
  (sealed SHA256SUMS over all records except the cargo `target/` cache).
- E70 baseline verified at start: main `45f4280`, backup-70 tip
  `0d160de`, tag `f74be59d`, checkpoint-70 seal 13/13.

## Entry criteria for the future implementation gate (E72 draft)

(a) Ladder cap 10 adopted; (b) LZ4 binding decided; (c) decoder
fuzzing green; (d) owner Q1/Q2/Q7; (e) in-situ mt-bond pump validation
under compression (cancellation-safe AsyncWrite, sequence admission,
cumulative ACK, stored-block replay, confirmed CLOSE). A ready-to-paste
Execution 72 prompt is in `01-design/EXECUTION-72-PROMPT.md`.

## Incidents (disclosed)

Two socket resets during the run (one write-tool call, one review
subagent attempt — relaunched cleanly) and one server restart that
interrupted the milestone-3 push after commit; recovered by verifying
state and pushing `807c5e2` intact. No evidence loss. One writer per
file/directory held throughout (reviewer wrote only its review file).
