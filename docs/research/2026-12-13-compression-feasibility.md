# Compression feasibility study (Execution 70)

Status: **feasibility only — no production implementation.** Production
compression remains unauthorized; nothing in this document changes the
wire protocol, defaults, or shipped behavior. Owner requirements for
this study (master toggle, independent auto/manual controls, algorithm
descriptions, incompressible bypass, negotiation honesty, telemetry,
persistence, extended benchmarks) are carried into every subsequent
compression execution (E70 amendment §13).

Full evidence package (169-row benchmark CSV, harness source, 972-line
interface/config/telemetry design, security disposition): GitHub backup
branch `backup/execution-70` and the local E70 checkpoint. Benchmark
numbers cited here are standalone harness measurements on synthetic
workloads — ratios, overheads and crossovers transfer; absolute MB/s
must be re-measured in any Rust implementation.

## Verdict

**CONDITIONAL GO** for a future, separately authorized limited
implementation: stream-bonding mode only; Zstandard + LZ4 only;
default OFF; benchmark-capped strengths; mandatory incompressible
bypass; binding security disposition. **NO-GO** for Brotli, LZ4-HC,
Snappy, DEFLATE, LZMA2 in v1; for per-connection-mode compression; for
default-ON; for mid-session decoding changes.

## Master toggle and controls

- `compression_enabled` (bool, **default OFF**; serde default so older
  configs load with compression disabled). OFF = legacy uncompressed
  behavior with zero compression processing; subordinate preferences
  are preserved but inert, and subordinate GUI controls are visually
  deactivated (iced 0.13.4 has no disabled state for pick lists/sliders:
  greyed placeholder rows + message guards).
- Requested vs negotiated state is always distinguished in the GUI:
  settings hold the request; a status snapshot reports the negotiated
  algorithm/strength or the honest fallback ("server unsupported →
  legacy uncompressed").
- Timing: master toggle, algorithm, mode and manual strength are
  **reconnect-required** (they change what the peer must decode). Only
  the incompressible bypass and adaptive movement inside the negotiated
  envelope are immediate. Decoding requirements never change
  mid-session.
- Strength modes and algorithm selection are **independent**
  preferences (all four auto/manual combinations). Manual strength is
  a 0–100% slider (Fastest/Balanced/Strongest bands + numeric value;
  numeric field twin serves as the typed path — iced's slider keyboard
  support is hover-only, no Tab/focus, not claimed). Lowest manual
  strength still compresses at the fastest approved setting; it is
  distinct from OFF.

## Codec disposition (measured)

Harness slow-link results (1.5 Mbps, incl. processing time, 256 KiB
workloads): json winner Zstandard@10 (170.9 ms, −87.8% vs raw); text
winner Brotli@9 (310.1 ms) statistically tied with Zstandard@13
(312.8 ms). At 100 Mbps only fast settings win (Zstandard@1 both
workloads); strong settings lose outright (text Zstandard@13 +139% vs
raw). Every codec expands incompressible data (+5 B Brotli … +1,030 B
LZ4-HC per 256 KiB) — the stored/bypass path is mandatory everywhere.

| Codec | Disposition | Basis |
|---|---|---|
| Zstandard | Support (primary) | Best all-rounder; wins or ties nearly every measured operating point; +15 B incompressible overhead |
| LZ4 (frame) | Support (speed niche) | ~418 MB/s compression, ~1800+ MB/s decompression; weakest ratio but near-zero processing cost; the low-latency option |
| Brotli | Reject v1 | No advantage over Zstandard once its q11 CPU collapse (+554.8 ms vs best) is priced in |
| LZ4 HC | Reject v1 | Worst incompressible overhead (+1,030 B); level-0 aliasing trap; LZ4 frame covers the family |
| Snappy | Reject v1 | Fastest compression, weakest ratio; redundant with LZ4@0/Zstd@1 |
| DEFLATE | Reject v1 | Dominated by Zstandard (~11x slower compression at equal ratio); no interop need (server is also MultiTunnel) |
| LZMA/LZMA2 | Reject v1 | Archival profile: 1 KiB payloads measure +67.5% vs raw at 1.5 Mbps (per-call setup); heavy memory |

Rejected candidates stay documented with their measured reasons; only
supported, benchmark-approved codecs are exposed in the eventual
selector. Algorithm descriptions (potential, speeds, CPU, memory,
latency, strength range, workloads, limitations, live-traffic
suitability) are specified per codec in the backup evidence — qualitative
text plus these measured anchors, never upstream marketing numbers
presented as MultiTunnel results. Strength never maps to codec maxima:
approved ceilings are **Zstandard 13** and **LZ4 frame 9** (stronger
settings measured worse end-to-end); only benchmark-swept levels are
exposed.

Slider ladders (normalized % → codec level, plateaus): Zstandard
0–24→1, 25–44→3, 45–64→7, 65–84→10, 85–100→13; LZ4 frame 0–33→0,
34–66→4, 67–100→9.

## Adaptive policy

Bounded sampling + hysteresis inside the negotiated envelope, driven
by per-direction effectiveness, payload-size distribution, measured
physical throughput and CPU headroom: ≥50 Mbps → fastest settings only
(strong settings lose at fast links); 2–50 Mbps → Zstd ≤7/LZ4 ≤4;
≤2 Mbps → full approved envelope. CPU ≥70% sustained steps down;
≥85% forces stored/bypass bias. Minimum dwell 5 s; steps require >10%
predicted total-time benefit. Automatic algorithm selection (LZ4 for
latency/CPU pressure, Zstandard otherwise) happens at session
establishment only.

## Bypass, negotiation, replay

- **Incompressible bypass (all modes):** sender-local per-block size
  gate (256 B), net-savings test accounting codec + protocol overhead,
  1/32 sampling with ≥5 s reevaluation, CPU-aware bypass,
  per-direction counters. Explicitly **not** side-channel protection.
- **Placement constraint:** compression exists only where both ends are
  MultiTunnel — stream-bonding mode. Per-connection mode has no
  MultiTunnel server endpoint, so its negotiated state is honestly
  legacy-uncompressed. Capabilities exchange in the bond-control
  payload at session establishment (zero frozen-header change, D40
  trust model intact); mutual minimum of capabilities; never send
  compressed frames before commit; manual preferences persist when a
  server refuses.
- **Replay:** each block compressed exactly once at admission and
  replayed byte-identical from the replay map; decompression is a pure
  per-block function after dedup. Per-block multi-codec framing is a
  future gate only.

## Persistence and telemetry

Four proposed `SettingsView` fields (`compression_enabled`,
`compression_mode`, `compression_algorithm`, `compression_strength` —
all serde-defaulted, Default-matching, compression OFF for existing
configs). Global-only in v1; per-profile overrides deferred.

Per-direction telemetry (upload/download independent): original logical
bytes, encoded DATA bytes, metadata overhead, derived bytes saved,
achieved ratio and savings %, application goodput, physical carrier
throughput (never conflated with logical savings), current
algorithm/strength, compression/decompression processing time, bypass
counts by reason, CPU overhead where measurable. Counted once at
admission/compression; replay never recounts.

## Security (binding for any future implementation)

Compression-before-encryption creates a length/compressibility oracle
(CRIME/BREACH class) when an attacker can influence tunneled plaintext
and observe lengths. Controls: default OFF, explicit GUI warning
(bypass is a performance feature, not protection), negotiated-only
activation, decoder output capped at the existing maximum DATA payload
with negotiated window ceilings (decompression-bomb bound), CPU bounds
on strength, decompression failure = fatal honest session error, and
downgrade-to-legacy always reported accurately. Entry criteria for a
future execution also include Rust-side re-benchmarking and decoder
fuzzing. Open owner decisions (placement scope, reconnect behavior,
global vs per-profile, warning wording) are recorded in the backup
evidence §9.2.
