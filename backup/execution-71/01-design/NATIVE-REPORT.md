# Execution 71 — Native Rust compression prototype report

Verdict: **CONDITIONAL GO** (see §8). Prototype is experimental,
checkpoint/backup only; no production code, wire, dependency or version
changes. Track E independent review completed (§7): GO-WITH-FIXES, all
three P1s closed in the prototype and re-verified (23/23 tests, fmt +
clippy `-D warnings` clean). Benchmark numbers below are final
(128-row native CSV).

## 1. Prototype (Track A/B/D artifacts)

Standalone crate `prototype/` (own `Cargo.toml`/`Cargo.lock`, NOT a
workspace member): deps `zstd 0.13.6` (C zstd 1.6.0 via zstd-sys),
`lz4_flex 0.11.7` (pure Rust), `serde`/`serde_json` (dev).
- `lib.rs`: negotiated-only activation (`Negotiated::legacy()` = stored
  fallback), mutual-cap negotiation, per-block framing (1-byte codec
  discriminator; stored/zstd/lz4), compress-once-at-admission encode,
  pure per-block decode with hard output cap (`MAX_BLOCK_OUT` = 16 KiB =
  mt-bond `MAX_PAYLOAD`), LZ4 declared-size validated before allocation.
- `policy.rs`: slider ladders + adaptive envelope (link-rate/CPU).
- `stats.rs`: per-direction counters; replay is a structural no-op.
- `config.rs`: 4 serde-default fields (enabled=false, mode/algorithm
  "automatic", strength 50); service validation rejects unknown/>100.
- `main.rs`: native benchmark harness (this report's data).
Tests: **23 passed / 0 failed** (`cargo test --release`; fmt clean;
clippy --all-targets -D warnings clean), incl. round-trips, bypass
(small + incompressible), legacy fallback, oversize zstd rejection,
oversized-window frame rejection, huge declared LZ4 size rejection,
unnegotiated-codec decode rejection, corrupt/truncated →
error-not-panic, stored-block replay, dictionary-free independence,
binding ceiling/stored_only, NaN fail-closed envelope, stats
no-double-count with Block-derived counts, config migration + load
validation. (Count was 15 before Track E; the 8 added tests pin the
P1/P2 fixes in §7.)

## 2. Native benchmarks at real DATA-block sizes (Track C)

Method: release opt-3, adaptive repeats (target ~250 ms samples,
median), deterministic xorshift workloads (text/json/random/mixed),
block sizes 1/4/16/64 KiB, round-trip asserted every row. Full data:
`prototype/results-native.csv` (128 rows). Python E70 numbers are
context only; everything below is native.

16 KiB (the real `MAX_PAYLOAD`) headline rows:

| workload | codec@level | ratio | comp MB/s | decomp MB/s | µs/block comp | vs raw @1.5Mbps | vs raw @100Mbps |
|---|---|---|---|---|---|---|---|
| text | zstd@1 | 0.226 | 236 | 502 | 66 | −77.3% | −72.4% |
| text | zstd@3 | 0.210 | 228 | 554 | 69 | −78.9% | −73.8% |
| text | zstd@7 | 0.189 | 20.4 | 814 | 767 | **−80.2%** | −22.6% |
| text | zstd@10 | 0.187 | 14.8 | 704 | 1059 | −80.1% | −0.5% |
| text | zstd@13 | 0.173 | 4.7 | 625 | 3323 | −78.9% | **+170.9%** |
| text | zstd@19 | 0.170 | 2.4 | 691 | 6638 | −75.4% | +423.4% |
| json | zstd@1 | 0.142 | 484 | 919 | 32 | −85.8% | **−83.4%** |
| json | zstd@3 | 0.149 | 384 | 1056 | 41 | −85.0% | −82.0% |
| json | zstd@7 | 0.134 | 58 | 1116 | 270 | **−86.3%** | −66.0% |
| json | zstd@10 | 0.134 | 32.5 | 1093 | 481 | −86.1% | −50.0% |
| json | zstd@13 | 0.132 | 8.0 | 873 | 1961 | −84.6% | +62.8% |
| text | lz4_flex | 0.440 | 581 | 1240 | 27 | −55.9% | −53.9% |
| mixed | zstd@7 | 0.311 | 131 | 1978 | 120 | −68.7% | −65.9% (@3) |
| mixed | lz4_flex | 0.370 | 1240 | 2648 | 13 | −63.0% | — |
| random | zstd@1 | 1.001 | 1270 | 19531 | 12 | +0.1% | — |
| random | lz4_flex | 1.004 | 3255 | 10417 | 5 | +0.4% | — |

Findings:
1. **Crossover confirmed natively, optimum shifted down.** At 16 KiB the
   slow-link optimum is level 7 (level 10 ties; 13 already loses
   end-to-end on text). The E70 ceiling of 13 is safe-sided but the
   useful operating cap at protocol block sizes is **10**, and the
   default slow-link operating point is **7**. Literal E71 requirement
   ("ceilings 13/9 subject to native measurements") → revise ladder top
   band 85–100 from 13 to 10 for ≤16 KiB blocks.
2. **Level cliff 3→7 at 16 KiB** (text 228→20 MB/s; 767 µs/block):
   levels ≥7 are bulk/slow-link tools; interactive traffic must stay
   ≤3 (69 µs/block) or bypass. Per-block latency, invisible at 256 KiB
   Python chunks, is a first-class adaptive input.
3. **Fast links punish strength catastrophically** (zstd@13 +171% vs raw
   @100 Mbps text; @19 +423/+550%). The E70 envelope (≥50 Mbps → ≤1…3)
   is validated and mandatory.
4. **LZ4 (lz4_flex block)**: 27 µs/block @16 KiB, ratio 0.44 text —
   ~2× weaker ratio than zstd@3 for ~2.5× lower latency; still −54%
   @100 Mbps and −56% @1.5 Mbps vs raw. Valid speed niche. BUT:
   **pure-Rust lz4_flex has no frame levels** (single effort point), so
   the approved LZ4 0–9 ladder cannot be represented without C bindings
   (`lz4-sys`, frame API via the `lz4` crate). Prototype slider maps to
   bypass aggressiveness for LZ4 (`lz4_effort_for_slider`). **Binding
   decision for the production gate**: accept single-point LZ4, or take
   the C dependency for a real ladder. (Changes the E70 assumption that
   both codecs have ladders.)
5. **Small blocks**: 1 KiB ratios degrade (zstd@3 text 0.33; lz4 0.51);
   @13 latency 110 µs@1KiB → 610 µs@4KiB with no end-to-end gain —
   size-aware capping belongs in the envelope (small blocks: ≤7).
6. **Random**: expansions tiny (+~10 B zstd, +~70 B lz4 per 16 KiB) and
   compression is nearly free (12 µs) — bypass still correct (net-saving
   test stores; saves the CPU probe cost on bulk encrypted traffic).

Adaptive policy validation (policy.rs vs tables above): envelope caps
(≥50 Mbps→1…3; 2–50→7; ≤2→10 revised; CPU≥70%→≤3; ≥85%→stored-only)
match every measured crossover. Recommended revision: slow-link cap 10
(not 13) and a per-block latency budget (step down when median comp
latency/block exceeds ~500 µs unless link ≤2 Mbps).

## 3. Negotiation experiment (Track B)

`negotiate()` + `encode_block/decode_block` demonstrate: mutual-cap
intersection, manual-preference persistence on refusal, legacy stored
fallback (byte-identical to today's behavior), discriminator-accounted
bypass (size gate 256 B; store unless compressed+1 < raw), unknown-codec
and oversize/corrupt rejection. Zero production framing touched; the
experiment is wire-compatible in shape with the D42 design (capability
in session-establishment payload, per-block ids, compress-once/replay).

## 4. Config / interface / telemetry prototype (Track D)

Config slice validated natively (migration + validation + round-trip
tests, §1). Telemetry counting proven (replay no-op test). GUI: no
throwaway iced app built — the E70 interface design (compression block
in Advanced, iced slider hover-only keyboard caveat, deactivation idiom)
stands as the spec; building a pixel prototype against a forked mt-app
was judged disproportionate and risky for production-tree purity. The
implementation execution builds it against real helpers. Recorded as a
scoped deferral inside Track D, not a silent omission.

## 5. S7 reconciliation (read-only)

E69 completed the S7 design/licensing assessment (bounded spike
recommended; complete native core NO-GO). The E70 owner amendment
deferred the spike; E71 does not execute it. Compression prototype is
edge-agnostic (operates on mt-bond payloads inside whatever edge
carries them) — no dependency on Native REALITY in either direction.
S7 gate status: **design complete, spike unexecuted, still separately
authorizable**. No new S7 work was needed or done beyond this record.

## 6. PR review (Track F, partial — integration after §7)

Live open PRs at E71 start: exactly #19 (head c103f1d, unchanged) →
disposition reused: preserved, do not merge. No other eligible existing
PRs. E71 documents integrate via a fresh docs-only PR (D43 process),
experimental source stays out of main (backup/checkpoint only).

## 7. Security + transport review (Track E)

Independent review complete (`02-review/independent-review.txt`):
**GO-WITH-FIXES** for progressing toward a future production gate;
NO-GO for production wire activation until P1s close (now closed in
the prototype, below) plus decoder fuzzing and in-situ pump validation
(§8c/e). Verified sound by the reviewer: LZ4 declared-size
pre-validation, no panic/unwrap/index paths in non-test lib code,
dictionary-free per-block independence, honest legacy fallback,
`record_replay` true no-op, serde defaults == `Default`, monotonic
ladder/envelope math.

P1s — all fixed in the prototype and pinned by new tests (23/23):
- **P1-1 decoder ignored negotiation**: `decode_block` now takes
  `&Negotiated`; compressed blocks whose codec ≠ negotiated codec
  (including any compressed block in a legacy session) return
  `UnsupportedForNegotiation`. Stored always allowed.
- **P1-2 zstd window uncapped**: decoder sets `WindowLogMax`
  15 (32 KiB = 2× `MAX_BLOCK_OUT`) via `bulk::Decompressor` before
  decoding; oversized-window frame test rejects. Output cap itself was
  verified exact in zstd 0.13.6 non-experimental builds.
- **P1-3 ceiling/stored_only advisory only**: single authoritative path
  slider → envelope → clamped level inside `negotiate` (new signature),
  re-clamped at encode (`MAX_ZSTD_LEVEL` = 10), `stored_only` carried
  in session state and checked first at encode; constructors clamp.

P2s closed cheaply alongside: internal `max_out` clamp to
`MAX_BLOCK_OUT`; stored-block replay test (determinism explicitly
non-load-bearing); Block-derived stats admission
(`record_admitted_block`); envelope fails closed on NaN/non-finite;
config `load_and_validate` + exhaustive-deny `explicit_codec`; LZ4
slider implemented as minimum-net-saving threshold
(`lz4_min_saving_for_slider`) and lz4_flex `safe-decode`/
`checked-decode` features pinned explicitly. Remaining P2/P3 items are
production-gate obligations (framing-layer input caps, pump-level
AsyncWrite/ACK/CLOSE validation, decoder fuzzing, stats threading
model) recorded in the review file and §8.

## 8. Verdict and entry criteria

**CONDITIONAL GO** for a future separately authorized limited
production implementation (stream-bonding only), contingent on:
(a) ladder revision — operating cap 10 at ≤16 KiB blocks, latency-aware
envelope (§2.1/2.2); (b) LZ4 binding decision — single-point lz4_flex
vs C frame ladder (§2.4); (c) decoder fuzzing of zstd/lz4 paths before
activation (Track E P1s already closed in prototype, §7); (d) owner
decisions Q1 placement, Q2 reconnect behavior, Q7 warning wording;
(e) in-situ re-validation inside real mt-bond pumps (cancellation/
replay/admission interaction under the real AsyncWrite lifecycle —
prototype proves the framing algebra, not the pump integration).
Track E P1s are closed in the prototype (§7); what remains before
activation is fuzzing + (e), which stay binding.
NO-GO remains for: rejected codecs, per-connection mode, default-ON,
mid-session switching, codec-max strength mapping.
