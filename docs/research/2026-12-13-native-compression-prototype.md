# Native compression prototype findings (Execution 71)

Status: **experimental prototype only — no production implementation.**
E71 built a standalone Rust prototype (checkpoint + `backup/execution-71`;
not a workspace member, no production tree/wire/dependency changes) and
measured it natively at real mt-bond DATA-block sizes
(`MAX_PAYLOAD` = 16 KiB). E70's Python results were treated as evidence
to confirm or revise, not as substitutes. Full data: 128-row native CSV,
`results-native.csv`, in the backup package.

## Verdict

**CONDITIONAL GO** for a future separately authorized limited
implementation (stream-bonding only, default OFF), contingent on the
entry criteria in the E71 backup report: adopt the revised ladder cap,
decide the LZ4 binding, finish decoder fuzzing,
confirm owner decisions Q1/Q2/Q7, and prove pump-level integration
(cancellation/replay/ACK) in situ. D42 governs; this document records
the native evidence and two revisions to E70 assumptions.

## What natively changed vs E70 (Python, 256 KiB chunks)

- **Optimum shifted down.** At 16 KiB blocks the slow-link optimum is
  Zstandard level 7 (text 310→ native: −80.2% vs raw @1.5 Mbps, 20 MB/s,
  767 µs/block); level 10 ties; **level 13 already loses end-to-end**
  (−78.9%, 3.3 ms/block) — at 256 KiB Python chunks 13 was still near-best.
  Recommended operating cap at protocol block sizes: **10**, default
  slow-link point 7. The E70 ceiling (13) never operates unsafely, but
  the slider's top band should map to 10 for ≤16 KiB blocks.
- **Level cliff 3→7** (text @16 KiB: 228 → 20 MB/s). Levels ≥7 are bulk
  tools; interactive traffic stays ≤3 (69 µs/block) or bypasses.
  Per-block compress latency (invisible in the Python campaign) is now a
  first-class adaptive signal (~500 µs median step-down budget).
- **Fast-link punishment confirmed and sharper**: Zstd@13 @100 Mbps is
  +171% vs raw on text (+63% json); @19 +423/+550%. The E70 envelope
  (≥50 Mbps → fastest settings only) is validated as mandatory.
- **LZ4 has no pure-Rust level ladder.** `lz4_flex` (block framing)
  measured excellent as a single point — 581 MB/s, 27 µs/block @16 KiB,
  text ratio 0.440, −53.9% vs raw @100 Mbps — but offers no strength
  levels. The E70-approved LZ4 0–9 ladder requires C frame bindings
  (`lz4-sys`/`lz4` crate). **Binding decision deferred to the owner/
  implementation gate**: single-point pure-Rust LZ4 (slider = bypass
  aggressiveness) vs C dependency for a real ladder. Zstandard (the
  primary codec) is unaffected — its native ladder is confirmed.
- Random data: expansions remain trivial (Zstd +~10 B, LZ4 +~70 B per
  16 KiB) and compression nearly free; bypass (net-saving test incl.
  discriminator) remains correct and is exercised by prototype tests.

## Prototype-proven mechanics (23/23 tests, after independent review)

Negotiated-only activation with honest legacy stored fallback; mutual
capability intersection with manual-preference persistence; per-block
independent framing (no dictionary state); compress-once-at-admission
with stored-block replay; strict decoder caps (output ≤ cap clamped
internally; LZ4 declared size validated before allocation; Zstd
window capped at 32 KiB via `WindowLogMax` and oversize/corrupt/
truncated rejected, never panics, never partial output); decoder
rejection of unnegotiated codecs; binding strength ceiling (10) and
stored-only envelope at encode time; small + incompressible automatic
stored bypass; telemetry counted once from the admitted Block itself
(replay is a structural no-op — no double counting); config migration
(old settings load with compression OFF), load-time validation, and
exhaustive-deny codec mapping. The independent Track E review returned
GO-WITH-FIXES; its three P1 findings (negotiation-blind decode,
uncapped zstd window, advisory-only ceiling) were closed in the
prototype and are pinned by tests.
GUI pixels were not prototyped (E70 interface design stands as spec;
the implementation execution builds against real mt-app helpers) —
recorded as a scoped Track D deferral in the backup report.

## Security posture carried forward

Length-oracle controls unchanged from D42 (default OFF, warning,
negotiated-only). Decoder bounds proven in prototype tests, including
the Track E P1 closures above. Remaining gate items before any
activation: decoder fuzzing and in-situ pump integration validation.
Decompression failure must fail the session honestly; downgrade to
legacy is reported, never disguised.

## What this does not change

No production codecs, framing, settings semantics, defaults, version
or release. S7 (Native REALITY) remains design-complete/unexecuted and
independent — compression operates on mt-bond payloads regardless of
edge transport. PR #19 remains preserved unmerged.
