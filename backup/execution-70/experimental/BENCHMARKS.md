# Execution 70 compression benchmarks -- FEASIBILITY harness measurements

> **Measurement only. These are standalone Python-library harness measurements on synthetic workloads. They are NOT production-path measurements and do NOT represent in-tunnel performance** (no tunnel, encryption, framing, threading, or network stack is involved). Do not cite these numbers as in-tunnel performance.

## Environment

- Date (UTC): 2026-12-12T19:32:43+00:00
- Machine/platform: Windows-10-10.0.19045-SP0 | machine=AMD64 | processor=AMD64 Family 25 Model 80 Stepping 0, AuthenticAMD
- Python: 3.13.17 (C:\Users\Maniesh\AppData\Local\Programs\Python\Python313\python.exe)
- Library lz4 (dist): 4.4.5
- Library zstandard: 0.26.0
- Library brotli: 1.2.1
- Library python-snappy (dist): 0.7.3
- Library zlib (stdlib): 1.3.1
- Library lzma (stdlib): stdlib lzma module (liblzma)
- Harness wall-clock runtime: 49.8 s
- Rows: 169 total, 169 measured, 0 error rows

## Methodology

- Workloads (generated in-harness, deterministic seeds; all 256 KiB workloads exactly 262144 bytes): `text256k` English/source-like text (repeated sentences + varied tokens, seed 7001); `json256k` structured JSON records (seed 7002); `random256k` seeded-PRNG bytes (`random.Random(7003).randbytes`, incompressible case); `mixed256k` alternating 4 KiB blocks of the text and random data (text first); `zeros256k` all zero bytes. `small1k`/`small4k` are the first 1024/4096 bytes of `text256k`, run at each codec family's single mid setting only (frame-overhead sensitivity).
- Timing: `time.perf_counter()`, one untimed warmup compress+decompress per (codec, strength, workload), then timed repeats with the count adapted to the first timed call: <1 ms -> 51 repeats, <5 ms -> 31, <20 ms -> 15, <100 ms -> 9, <0.5 s -> 5, <2 s -> 3, otherwise 2. Observed repeat counts in this run: compress 3-51, decompress 9-51.
- Reported compress/decompress throughput is the median per-repeat throughput (MiB/s computed as bytes/(1024*1024)/seconds, labelled MB/s in the CSV).
- Round-trip correctness asserted for every row (decompress(compress(data)) == data); failures become error rows.
- Slow-link model (per row, all workloads): total = median_compress_seconds + compressed_bytes*8/rate, at decimal 1.5 Mbps (1,500,000 bit/s) and 100 Mbps (100,000,000 bit/s), compared against raw transfer raw_bytes*8/rate with no processing time. `*_vs_raw_pct` = (total-raw)/raw*100; negative means the compressed transfer including compression time beats raw transfer at that rate.
- Each codec is measured with its native framing exactly as called (see API table); headers/checksums differ by codec and are part of compressed_bytes. Per-call object construction (e.g. a fresh `ZstdCompressor`) is inside the timed call, as written.

## API parameters actually used

| codec (CSV name) | strengths (strength_label) | mid used for small payloads | call |
|---|---|---|---|
| lz4_frame | 0, 4, 9, 16 | 9 | `lz4.frame.compress(data, compression_level=0)` (level varies per row) |
| lz4_block_hc | 0, 3, 6, 9, 12 | 6 | `lz4.block.compress(data, mode="high_compression", compression=0)` (level varies per row) |
| zstandard | 1, 3, 7, 10, 13, 16, 19 | 7 | `zstandard.ZstdCompressor(level=1).compress(data)` (level varies per row) |
| snappy | default | default | `snappy.compress(data) / snappy.decompress(c)` (level varies per row) |
| deflate_zlib | 1, 6, 9 | 6 | `zlib.compress(data, level=1)` (level varies per row) |
| brotli | 1, 3, 5, 7, 9, 11 | 5 | `brotli.compress(data, quality=1)` (level varies per row) |
| lzma_xz | 0, 3, 6, 9, 9|EXTREME | 6 | `lzma.compress(data, format=lzma.FORMAT_XZ, preset=0)` (level varies per row) |

Notes on semantics observed in the installed bindings:
- `lz4.frame.compress(compression_level=...)`: valid 0-16 in the binding; 0-2 are the same lowest setting; values below 0 would enable fast acceleration (progressively skipping input) -- not used here; >16 clamps to 16.
- `lz4.block.compress(mode='high_compression', compression=...)`: binding docs state 1-12 (default 9); the installed binding accepts 0 (measured as-is, see results.csv). `store_size` defaults to True, adding a 4-byte original-size prefix. Observed in this run: compression=0 tracks level 9 in both ratio and speed and beats level 3 on text/json/mixed, i.e. 0 aliases the library default HC level rather than acting as the minimum -- treat @0 as 'default', not 'weakest' (this is the systematic non-monotonic step flagged below).
- `lzma.compress(format=lzma.FORMAT_XZ, preset=...)`: preset 0-9 trades dictionary size, memory, and effort for ratio (higher preset = larger/slower, better ratio in general). `9|lzma.PRESET_EXTREME` additionally enables liblzma's extreme settings. FORMAT_XZ means LZMA2 inside an XZ container, including XZ header/footer/check bytes in compressed_bytes.
- Snappy (python-snappy) exposes no strength levels; only the default exists.

## Slow-link winners (including compression time)

Best (minimum total time) per 262144-byte workload at each rate:

| workload | best @1.5 Mbps | 1.5 total ms | 1.5 vs raw | best @100 Mbps | 100 total ms | 100 vs raw |
|---|---|---|---|---|---|---|
| text256k | brotli@9 | 310.099 | -77.82% | zstandard@1 | 6.258 | -70.16% |
| json256k | zstandard@10 | 170.943 | -87.77% | zstandard@1 | 3.817 | -81.80% |
| random256k | snappy@default | 1398.208 | +0.01% | snappy@default | 20.999 | +0.13% |
| mixed256k | brotli@7 | 879.566 | -37.09% | snappy@default | 14.499 | -30.86% |
| zeros256k | zstandard@1 | 0.262 | -99.98% | lz4_block_hc@3 | 0.103 | -99.51% |

Raw transfer alone for 262144 bytes is 1398.10 ms at 1.5 Mbps and 20.97 ms at 100 Mbps. Reading: at 1.5 Mbps transfer time dominates, so even slow strong settings can win on text/json; at 100 Mbps the raw transfer is only ~21 ms, so compression time is decisive and only fast settings (or none) win. On `random256k` every setting loses to raw at both rates (see overhead section) -- that is the bypass case.

## Where stronger settings stop paying (text256k and json256k, 1.5 Mbps)

Per codec family: the strength with the minimum slow-link total (incl. compression time), versus the family's strongest setting. `max-best_ms` > 0 means the strongest setting is slower end-to-end than the best setting despite its smaller output; the ratio columns show what the extra CPU buys in size.

| workload | codec | best-by-slow15 | best_ms | strongest | strongest_ms | max-best_ms | compressed first->strongest (bytes) | slow15 first->strongest (ms) |
|---|---|---|---|---|---|---|---|---|
| text256k | lz4_frame | @9 | 374.186 | @16 | 380.076 | +5.89 | 91355->66287 | 487.825->380.076 |
| text256k | lz4_block_hc | @9 | 375.064 | @12 | 383.735 | +8.67 | 67308->66232 | 376.732->383.735 |
| text256k | zstandard | @13 | 312.771 | @19 | 439.158 | +126.39 | 60669->48114 | 324.972->439.158 |
| text256k | snappy | @default | 430.63 | @default | 430.63 | +0.00 | 80668->80668 | 430.63->430.63 |
| text256k | deflate_zlib | @9 | 336.15 | @9 | 336.15 | +0.00 | 67373->58833 | 364.392->336.15 |
| text256k | brotli | @9 | 310.099 | @11 | 864.859 | +554.76 | 62736->47576 | 335.982->864.859 |
| text256k | lzma_xz | @3 | 340.684 | @9|EXTREME | 382.413 | +41.73 | 62476->47704 | 350.223->382.413 |
| json256k | lz4_frame | @9 | 241.556 | @16 | 250.022 | +8.47 | 65681->42232 | 350.924->250.022 |
| json256k | lz4_block_hc | @0 | 237.589 | @12 | 246.709 | +9.12 | 43052->42177 | 237.589->246.709 |
| json256k | zstandard | @10 | 170.943 | @19 | 323.424 | +152.48 | 39200->26435 | 209.748->323.424 |
| json256k | snappy | @default | 353.757 | @default | 353.757 | +0.00 | 66268->66268 | 353.757->353.757 |
| json256k | deflate_zlib | @9 | 179.117 | @9 | 179.117 | +0.00 | 48767->31463 | 262.63->179.117 |
| json256k | brotli | @7 | 173.804 | @11 | 548.779 | +374.98 | 42397->25302 | 227.266->548.779 |
| json256k | lzma_xz | @3 | 185.26 | @9|EXTREME | 280.097 | +94.84 | 37288->25656 | 208.639->280.097 |

Interpretation is in the numbers above: compare `best-by-slow15` with the strongest setting per family/workload (full per-strength series in results.csv). Settings stronger than the best-by-slow15 point buy smaller outputs at a total-time loss at 1.5 Mbps; at 100 Mbps that crossover comes earlier (see `fast100_*` columns), because there is far less transfer time to save. Compress throughput (MB/s column) collapses at the strongest settings of the slow families -- that collapse, not ratio, is what ends the payoff.

## Incompressible overhead (random256k) -- the bypass case

`overhead_bytes_vs_raw` = compressed - original (262144). Positive means the codec expands incompressible data; a production design would need a stored/bypass path for such payloads. Per setting, in sweep order:

| codec | strength | compressed bytes | overhead bytes | overhead % |
|---|---|---|---|---|
| lz4_frame | 0 | 262179 | +35 | 0.013% expansion |
| lz4_frame | 4 | 262179 | +35 | 0.013% expansion |
| lz4_frame | 9 | 262179 | +35 | 0.013% expansion |
| lz4_frame | 16 | 262179 | +35 | 0.013% expansion |
| lz4_block_hc | 0 | 263174 | +1030 | 0.393% expansion |
| lz4_block_hc | 3 | 263174 | +1030 | 0.393% expansion |
| lz4_block_hc | 6 | 263174 | +1030 | 0.393% expansion |
| lz4_block_hc | 9 | 263174 | +1030 | 0.393% expansion |
| lz4_block_hc | 12 | 263174 | +1030 | 0.393% expansion |
| zstandard | 1 | 262159 | +15 | 0.006% expansion |
| zstandard | 3 | 262159 | +15 | 0.006% expansion |
| zstandard | 7 | 262159 | +15 | 0.006% expansion |
| zstandard | 10 | 262159 | +15 | 0.006% expansion |
| zstandard | 13 | 262159 | +15 | 0.006% expansion |
| zstandard | 16 | 262159 | +15 | 0.006% expansion |
| zstandard | 19 | 262159 | +15 | 0.006% expansion |
| snappy | default | 262159 | +15 | 0.006% expansion |
| deflate_zlib | 1 | 262230 | +86 | 0.033% expansion |
| deflate_zlib | 6 | 262230 | +86 | 0.033% expansion |
| deflate_zlib | 9 | 262230 | +86 | 0.033% expansion |
| brotli | 1 | 262149 | +5 | 0.002% expansion |
| brotli | 3 | 262149 | +5 | 0.002% expansion |
| brotli | 5 | 262149 | +5 | 0.002% expansion |
| brotli | 7 | 262149 | +5 | 0.002% expansion |
| brotli | 9 | 262149 | +5 | 0.002% expansion |
| brotli | 11 | 262149 | +5 | 0.002% expansion |
| lzma_xz | 0 | 262216 | +72 | 0.027% expansion |
| lzma_xz | 3 | 262216 | +72 | 0.027% expansion |
| lzma_xz | 6 | 262216 | +72 | 0.027% expansion |
| lzma_xz | 9 | 262216 | +72 | 0.027% expansion |
| lzma_xz | 9|EXTREME | 262216 | +72 | 0.027% expansion |

## Small-payload overhead (mid setting per family)

| codec@mid | small1k compressed (ratio, overhead) | small4k compressed (ratio, overhead) |
|---|---|---|
| lz4_frame@9 | 791 (0.772461, -233 B) | 2025 (0.494385, -2071 B) |
| lz4_block_hc@6 | 772 (0.753906, -252 B) | 2006 (0.489746, -2090 B) |
| zstandard@7 | 553 (0.540039, -471 B) | 1426 (0.348145, -2670 B) |
| snappy@default | 761 (0.743164, -263 B) | 1911 (0.466553, -2185 B) |
| deflate_zlib@6 | 535 (0.522461, -489 B) | 1427 (0.348389, -2669 B) |
| brotli@5 | 470 (0.458984, -554 B) | 1290 (0.314941, -2806 B) |
| lzma_xz@6 | 632 (0.617188, -392 B) | 1468 (0.358398, -2628 B) |

At 1 KiB, ratios are far worse than at 256 KiB: fixed framing bytes and per-call setup are a large fraction of a 1 KiB payload; at 4 KiB the effect shrinks but remains visible. See the table above for exact per-family bytes.
Processing time can dominate at 1 KiB: the worst small1k slow-link row is lzma_xz@6 at +67.47% vs raw (compress 0.169 MB/s, ratio 0.617188) -- per-call setup erases the transfer saving at tiny sizes.

## Non-monotonic ratio behavior

Detected by scanning each family's strengths in sweep order per workload and flagging any step where compressed_bytes increases as strength rises:

- lz4_block_hc text256k: @0=67308 B -> @3=75769 B (+8461 B despite stronger setting)
- lz4_block_hc json256k: @0=43052 B -> @3=49209 B (+6157 B despite stronger setting)
- zstandard json256k: @10=29460 B -> @13=29919 B (+459 B despite stronger setting)
- lzma_xz json256k: @9=25208 B -> @9|EXTREME=25656 B (+448 B despite stronger setting)
- lz4_block_hc mixed256k: @0=169799 B -> @3=172667 B (+2868 B despite stronger setting)
- brotli zeros256k: @9=13 B -> @11=14 B (+1 B despite stronger setting)

Reading: the lz4_block_hc @0->@3 step is the large systematic case (level 0 aliases the library default HC level -- see API notes); any remaining steps are small isolated inversions at individual settings. No increases were observed on random256k in this run (each family stores incompressible input at one identical size across strengths); on the other compressible workloads the pattern is otherwise monotonic decrease or flat.

## Caveats

- Harness measurements only (see banner): standalone Python bindings on this host, single-threaded as called, synthetic workloads. Absolute MB/s figures will not transfer to a future Rust/in-tunnel implementation; ratios, overhead magnitudes, and slow-link crossover behavior are the intended signal.
- Workload-dependent: text/json ratios do not generalize to encrypted or already-compressed traffic, which behaves like `random256k` (expansion -> bypass). `zeros256k` is the degenerate best case, included for completeness.
- Peak memory/RSS was not instrumented. Strong settings (e.g. zstd 19, brotli 11, lzma preset 9/extreme) are known to carry larger windows/dictionaries; a production decision needs memory measurement this harness does not provide.
- Timing is wall-clock on a shared dev host; treat small MB/s differences between neighbouring settings as noise. Compressed sizes are exact/deterministic.
- Full per-row data (every codec x strength x workload, slow/fast link totals, overheads): `results.csv` (columns: codec, strength_label, api_params, workload, input_bytes, compressed_bytes, ratio, savings_pct, compress_mb_s, decompress_mb_s, overhead_bytes_vs_raw, slow15_total_ms, slow15_vs_raw_pct, fast100_total_ms, fast100_vs_raw_pct).

