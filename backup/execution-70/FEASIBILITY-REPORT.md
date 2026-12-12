# Execution 70 — Tunnel Compression Feasibility Report

**Verdict: CONDITIONAL GO** — for a future, separately authorized,
limited implementation (stream-bonding mode only; Zstandard + LZ4;
default OFF; benchmark-capped strengths; mandatory incompressible
bypass; binding security disposition). **NO-GO** for Brotli, LZ4-HC,
Snappy, DEFLATE and LZMA2 in v1, for per-connection-mode compression,
for default-ON, and for any mid-session decoding-requirement change.
Production compression is NOT implemented in E70 and remains
unauthorized; this report is the design/benchmark evidence package.

Evidence companions (this directory): `BENCHMARKS.md` + `results.csv`
(169 harness rows, 0 errors), `bench.py` (experimental source),
`INTERFACE-AND-CONFIG.md` (972-line interface/config/telemetry design;
its §2.2 ceilings are superseded by §5 below where benchmarks demand
lower caps), `../SECURITY-DISPOSITION.md`, `../EXECUTION-70-PROMPT-AMENDED.md`.

Benchmark numbers below are standalone Python-binding harness
measurements on synthetic workloads (`BENCHMARKS.md` methodology) —
ratios/overheads/crossovers transfer; absolute MB/s will differ in a
Rust implementation and must be re-measured at the implementation gate.

## 1. Master toggle (owner §2)

- `compression_enabled: bool`, default **false** (serde default; absent
  in older `settings.json` → OFF). OFF = legacy uncompressed behavior,
  zero compression processing, subordinate prefs preserved inert.
- GUI: subordinate rows are rendered deactivated (iced 0.13.4 has no
  disabled state for `pick_list`/`slider`; placeholder greyed rows +
  `update()` message guards — INTERFACE §1.3).
- Requested != negotiated is a first-class distinction: settings hold
  the request; a `CompressionStatus` in the status snapshot reports
  the negotiated reality (algorithm, effective strength, bypass state,
  “server unsupported → legacy uncompressed”, reconnect-required).
- Timing (INTERFACE §3): master toggle, algorithm, mode and manual
  strength are **reconnect-required** (they change what the peer must
  decode). Only the bypass and adaptive movement *within the negotiated
  envelope* are immediate. No decoding requirement ever changes
  mid-session.

## 2. Algorithm disposition (owner §4, §12)

| Codec | Disposition | Measured basis (harness) |
|---|---|---|
| **Zstandard** | **SUPPORT (primary)** | Best all-rounder: json slow-link winner @10 (170.9 ms, −87.8% vs raw @1.5 Mbps); fast-link winner @1 both workloads (text 6.26 ms/−70.2%, json 3.82 ms/−81.8% @100 Mbps). text @3: ratio 0.229, comp 118 MB/s, decomp 676 MB/s. Incompressible overhead +15 B/256 KiB. |
| **LZ4 (frame)** | **SUPPORT (speed niche)** | Fastest useful compression (@0: 418 MB/s comp, 1806 MB/s decomp, text ratio 0.348 — weakest ratio of the shortlist but near-zero processing cost; @100 Mbps still −62.3% vs raw). The low-latency/fast-link option. Overhead +35 B. |
| Brotli | REJECT v1 | Text slow-link winner only @9 (310.1 ms) — statistically tied with zstd@13 (312.8 ms); @11 collapses (+554.8 ms vs its best on text). No measured advantage over Zstandard once CPU tail-risk is priced in. Revisit only with Rust-side data. |
| LZ4 HC | REJECT v1 | Ratio ≈ LZ4 frame @16, but worst incompressible overhead (**+1,030 B**, 0.393%) from block framing + stored-size prefix, and level 0 aliases the library default (9) — a mapping trap. LZ4 frame covers the family better. |
| Snappy | REJECT v1 | Fastest compressor (624 MB/s) but weakest ratio (text 0.308, json 0.240 vs zstd@10 0.112): at slow links it loses ~165 ms/256 KiB to zstd@10 on json. Redundant with LZ4@0/Zstd@1 for the speed niche; no levels to adapt. |
| DEFLATE | REJECT v1 | Respectable slow-link totals (@9 best-in-family) but dominated: zstd@3 matches its ratio at ~11x the compression throughput (118 vs 10.7 MB/s) and 3x decompression. Adds a third codec for no measured win; server side is also MultiTunnel, so no interop need. |
| LZMA/LZMA2 | REJECT v1 | Best ratios at high presets, worst live-traffic profile: tiny-payload processing disaster (1 KiB @ preset 6: **+67.5% vs raw** at 1.5 Mbps despite ratio 0.617), preset-9/extreme end-to-end losses, heavy memory. Archival codec; owner-sanctioned rejection category. |
| Automatic | SUPPORT | Selects within {Zstandard, LZ4} by measured link rate + CPU headroom (§4). |

Only Zstandard and LZ4 are exposed in the eventual production selector;
rejected codecs remain documented candidates (owner §4/§5) with their
measured reasons recorded here, not hidden.

## 3. Strength slider mappings (owner §3, §12) — benchmark-approved

Stored value is normalized `u8` 0–100 (default 50); bands 0–24 Fastest,
25–74 Balanced, 75–100 Strongest. 100% is the **approved ceiling**, never
the codec maximum. Lowest manual (0%) still compresses at the fastest
approved setting — distinct from OFF. Only benchmark-swept levels are
exposed in v1 (interpolated levels require a Rust-side re-benchmark at
the implementation gate).

| Slider | Zstandard level | LZ4 frame level |
|---|---|---|
| 0–24 (Fastest) | 1 | 0 |
| 25–44 | 3 | 0 |
| 45–64 (Balanced) | 7 | 4 |
| 65–84 | 10 | 4 |
| 85–100 (Strongest) | **13 (ceiling)** | **9 (ceiling)** |

Ceiling rationale (measured): zstd@16/@19 are *worse end-to-end* than
@10/@13 at 1.5 Mbps (+126…+152 ms/256 KiB) and catastrophic at fast
links (text @13 already +139% vs raw @100 Mbps). LZ4 frame @16 trails
@9 end-to-end on both workloads. Compression throughput collapses
before ratio stops improving — the crossover, not the codec maximum,
sets the ceiling. Non-monotonic steps observed (zstd json @10→@13
+459 B; HC @0 aliasing) are documented in `BENCHMARKS.md`; the ladder
above skips levels that measured worse than a neighbor on the corpus.

## 4. Adaptive policy (owner §3, §6)

Independent of algorithm choice (all four auto/manual combinations per
owner §6). Signals: per-direction effectiveness EMA, payload-size
distribution, measured physical throughput, process CPU headroom,
first-call compression latency. Hard envelope (negotiated at session
establishment; adaptation moves only inside it):

- Link ≥ 50 Mbps: fastest settings only (Zstd 1 / LZ4 0) — strong
  settings measured *losing* at 100 Mbps. Consider stored-biasing.
- Link 2–50 Mbps: Zstd ≤7 / LZ4 ≤4.
- Link ≤ 2 Mbps: full approved envelope (Zstd ≤13 / LZ4 ≤9) — slow
  links are where CPU spend buys real time (best slow15 totals are
  70–88% below raw).
- CPU ≥70% sustained → step down one notch; ≥85% → stored/bypass-only
  until recovery. Minimum dwell 5 s; a step requires >10% predicted
  total-time benefit (hysteresis against oscillation).
- Effectiveness EMA ratio >0.95 over the sampling window → stored-biased
  (the encrypted-traffic case; see §6).

Algorithm-Automatic picks LZ4 when latency/CPU dominates (fast link or
CPU pressure), Zstandard otherwise (slow link / bulk). This selection
is made at session establishment and re-evaluated only at session
boundaries — never mid-session (owner §6/§8).

## 5. Algorithm descriptions (owner §5) — measured content

Qualitative + harness-measured (text256k anchors; full table in
`BENCHMARKS.md`/`results.csv`). GUI panel copy derives from this; raw
upstream benchmark claims are never presented as MultiTunnel results.

- **Zstandard (supported):** compression potential high (text 0.19–0.23,
  json 0.10–0.15 across approved levels); compression speed 1–178 MB/s
  by level; decompression 630–970+ MB/s; CPU scales steeply above level
  10; memory: window capped by negotiation (≤8 MiB recommended ceiling);
  added latency negligible at levels 1–7, material at 13 on small
  blocks; recommended for slow-link/bulk text-like traffic; limitation:
  levels ≥16 measured counterproductive — excluded.
- **LZ4 frame (supported):** potential moderate (0.26–0.35 text);
  compression up to ~418 MB/s, decompression ~1800–2600 MB/s; lowest CPU
  and latency of the shortlist; memory minimal (≤64 KiB window);
  recommended for fast links/interactive traffic; limitation: weakest
  ratio — on a 1.5 Mbps link it leaves ~15% transfer time on the table
  vs Zstandard.
- **Brotli (rejected):** potential high, decompression fast, but
  compression collapses above q9 (q11: 0.35 MB/s class) — interactive
  latency tail; window memory up to 16 MiB.
- **LZ4 HC (rejected):** near-LZ4-frame ratios at high cost; +1,030 B
  incompressible expansion; level-0 aliasing trap.
- **Snappy (rejected):** fastest compression, weakest ratio, no strength
  levels; single operating point.
- **DEFLATE (rejected):** ubiquitous but dominated by Zstandard at every
  measured operating point.
- **LZMA2 (rejected):** archival ratios; per-call setup makes 1 KiB
  payloads *slower than raw by 67.5%* at 1.5 Mbps; heavy memory at high
  presets. Unsuitable for live tunnel traffic.

## 6. Incompressible bypass (owner §7)

Mandatory in all modes (measured: every codec expands random data,
+5…+1,030 B/256 KiB). Sender-local, per block, per direction (INTERFACE
§5): size gate 256 B; emit stored unless compressed size + codec framing
+ protocol discriminator beats raw by the minimum net saving; 1/32
sampling probes with ≥5 s reevaluation and hysteresis; CPU-aware
(bypass under pressure, §4); per-direction effectiveness counters;
per-reason bypass counters in telemetry (§8). **Not** side-channel
protection (`SECURITY-DISPOSITION.md`).

## 7. Negotiation & compatibility (owner §8) — the hard constraint

Compression can only exist where both ends are MultiTunnel: **stream-
bonding mode only**. Per-connection mode terminates in the stock Xray
engine (no MultiTunnel endpoint to negotiate with), so negotiated state
there is honestly “legacy uncompressed”. Capability exchange rides the
existing bond-control payload at session establishment (zero frozen-
header change; D40 trust model respected — loopback merge behind the
REALITY edge). Mutual min(caps); never emit compressed frames before
commit; manual prefs persist when a server refuses (mirrors the
`bond_mode=stream` fallback precedent). Unsupported ⇒ legacy behavior,
accurately reported; requested-vs-negotiated is visible in the GUI (§1).

Granularity: negotiated per session. Replay retransmits the identical
encoded block from the replay map (compressed exactly once at
admission; decompression is a pure per-block function after dedup).
Per-block multi-codec framing (codec byte per block, independently
decodable blocks, no cross-block dictionary) is specified only as a
future gate — v1 does not switch codecs mid-session.

## 8. Persistence (owner §11)

Four `SettingsView` fields, all `#[serde(default)]`, `Default` matching
(pinned by the existing stock-defaults test): `compression_enabled`
(false), `compression_mode` ("automatic"), `compression_algorithm`
("automatic"; validated set {automatic, lz4, zstd} in production,
others reserved), `compression_strength` (u8, default 50, service
rejects >100). Existing configs load with compression OFF; no version
bump. Global-only in v1 (per-profile overrides deferred — INTERFACE
§7.2); prefs preserved while the master toggle is OFF.

## 9. Telemetry (owner §10)

Per-direction `CompressionDirectionStats` (upload/download independent):
original logical bytes, encoded DATA bytes, metadata overhead, bytes
saved (derived), achieved ratio + % saving, application goodput,
physical carrier throughput (reconciled against existing `LinkStatus`
counters — logical savings never presented as physical capacity),
current algorithm + effective strength, compression/decompression
processing time, bypass counts by reason, CPU overhead where measurable.
Counted once at admission/compression; replay never recounts
(INTERFACE §8). Surfaced as a Status-screen card; dense series can
feed the existing speed-graph overlay later (open question Q6).

## 10. Security disposition (owner §8/§13)

Full text: `../SECURITY-DISPOSITION.md`. Headlines: compression-before-
encryption length oracle is the material risk — mitigated by default
OFF, explicit GUI warning (draft copy in INTERFACE §1.6; bypass
explicitly “not side-channel protection”), negotiated-only activation;
decoder output capped at the existing max DATA payload and window
ceilings negotiated to bound decompression bombs/memory; CPU bounds in
§4; decompression failure = fatal honest session error; downgrade to
legacy is reported, never disguised. Forward dependency note: pure-Rust
LZ4 (lz4_flex) exists; Zstandard typically binds the C library — the
implementation gate chooses and records licenses (no candidate is
license-blocked; §2 of the disposition).

## 11. Interface concept (owner §9)

Settings → Advanced → Tunnel Performance → Tunnel Compression, inserted
after the E69 rows in the existing Advanced card, reusing verbatim
idioms (`bond_mode_row` pick lists, `qos_fair` toggler + `help_icon`,
`port_field`/`number_field` geometry, `warning_text`, `section_heading`):
master toggle; mode selector; algorithm dropdown (Automatic + supported
codecs; rejected candidates not exposed); description panel (§5);
expandable comparison table; strength slider + numeric twin (iced
`slider` exists in 0.13.4; keyboard is hover-arrows only — no Tab/focus,
D35/UI-25, **not claimed**; the numeric field is the typed path);
requested-vs-negotiated readouts; server-compatibility and
reconnect-required indicators; security warning; restore-defaults.
Full layout: `INTERFACE-AND-CONFIG.md` §1–§3. No unrelated GUI redesign.

## 12. Open decisions for the owner (INTERFACE §9.2, lead triage)

- Q1 placement: stream-bonding-only (recommended, §7) vs designing a
  per-connection server component — **blocking scope decision** for any
  implementation authorization.
- Q2: auto-reconnect on compression-setting change vs defer to next
  connect (recommend defer; simpler and surprise-free).
- Q3: global (v1 recommendation) vs per-profile.
- Q4: shortlist decided here ({Zstandard, LZ4}); dependency/license
  specifics at the implementation gate.
- Q5: snapshot-poll vs push event for negotiated status (poll fits the
  existing snapshot architecture).
- Q6: telemetry graph overlay (deferrable).
- Q7: security-warning final wording approval (draft in INTERFACE §1.6).
- Q8: ceilings — **closed by these benchmarks** (§3).

## 13. Recommendation and entry criteria for a future execution

CONDITIONAL GO: authorize (separately) a limited implementation —
stream-bonding only, Zstandard+LZ4, default OFF, §3 ceilings, §4
adaptive envelope, §6 bypass, §7 negotiation honesty, §10 security
bounds — with Rust-side re-benchmark of the exact ladders, decoder
fuzzing, and the Q1/Q2/Q7 owner decisions as entry criteria.
NO-GO stands for the rejected codecs, per-connection mode, default-ON,
and mid-session switching. These requirements carry forward into every
subsequent compression execution (owner §13). The deferred S7 bounded
spike remains a separate, later gate (owner amendment).
