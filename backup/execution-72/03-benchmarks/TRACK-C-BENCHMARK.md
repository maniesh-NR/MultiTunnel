# E72 Track C — production-path benchmark disposition

Status: COMPLETE (lead-run, 2026-12-13). Harness committed as
`crates/mt-bond/examples/compression_bench.rs`; exercises the exact
`encode_block`/`decode_block` production path (admission/delivery).
Release build, shared target, Windows x86_64. Workloads: repetitive
text, zeros, semi (text/incompressible mix), random, dict
(512-word varied vocabulary), json (structured records). Sizes
1/4/16 KiB blocks. Raw CSVs retained in lead session temp
(`e72-bench.csv`, `e72-bench2.csv` — bench2 superset incl. dict/json).

## Headline numbers (encoded % of original; encode µs/block @16 KiB)

| workload | zstd1 | zstd3 | zstd7 | zstd10 | lz4-1 | lz4-2 | lz4-4 | lz4-9 |
|---|---|---|---|---|---|---|---|---|
| dict 16K | 34.8 (113µs) | 34.7 (112) | 34.6 (243) | 34.5 (398) | 52.8 (22) | 50.9 (61) | 50.5 (171) | 50.5 (174) |
| json 16K | 16.5 (46) | 16.9 (57) | 14.3 (458) | 14.2 (448) | 28.6 (22) | 28.1 (34) | 25.0 (121) | 24.5 (192) |
| json 4K | 18.6 | 18.9 | 17.3 | 17.3 | 32.4 | 32.0 | 29.7 | 29.6 |
| semi 16K | 51.0 (26) | 50.9 (58) | 50.8 (132) | 50.8 (480) | 51.1 (15) | 51.2 (74) | 51.5 (138) | 51.1 (140) |
| text/zeros | ≤2% all levels (flat) | | | | | | | |
| random | stored bypass (100.1% incl. tag) at every level | | | | | | | |

Decode: zstd 4–50µs/block (16K dict/json ~30µs), LZ4 12–24µs —
both far inside the latency budget; encode dominates.

## Ladder verdicts

- **LZ4 ladder KEPT as provisional** (0–24→1, 25–44→2, 45–64→4,
  65–84→7, 85–100→9; cap 9 never codec max 12): fast→HC4 gains are
  real on discriminating workloads (json16K 28.6%→25.0%) and nil on
  repetitive ones; HC4 captures nearly all of HC9's gain
  (25.0 vs 24.5%). Bands 65+ cost ~1.6× HC4 encode for ≤0.5pt —
  acceptable because manual mode is explicit user choice and
  adaptive mode only climbs while EWMA encode <200µs (16K json HC7
  ~195µs is the practical adaptive ceiling there). No deferral
  needed; LZ4 ships.
- **Zstd ladder KEPT** (E71): level 7/10 buy ~2pt on json-class
  data at 8× level-3 encode cost (16K json zstd7 = 458µs — near the
  adaptive step-down threshold 500µs, so adaptation naturally
  avoids dwelling there); repetitive workloads saturate at level 1.
- **Adaptive thresholds sane**: step-up <200µs and step-down
  >500µs sit between the measured level costs at 16 KiB; floor
  behaviour (stored-only) bounds worst-case CPU.

Reproduction: `cargo run --release -p mt-bond --example compression_bench`
