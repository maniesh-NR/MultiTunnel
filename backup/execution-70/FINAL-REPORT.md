EXECUTION 70 - COMPRESSION FEASIBILITY: FINAL REPORT
======================================================
Verdict: COMPLETE (feasibility study) - CONDITIONAL GO recorded (D42)
for a future separately authorized limited compression implementation;
NO production implementation in E70 (unauthorized). Documentation
integrated via PR #25; experimental harness preserved here and in the
local checkpoint only.

A. Executive verdict
---------------------
Owner amendment (2026-12-13) scoped E70 as the compression feasibility
study and deferred the S7 bounded spike. All owner §13 acceptance
evidence is produced: complete interface concept, master-toggle
behavior, independent auto/manual controls, algorithm descriptions +
comparison content, benchmark-grounded slider mappings, supported/
rejected codec disposition, adaptive policy, negotiation/fallback,
persistence design, telemetry design, security disposition, measured
strength-range performance (169 harness rows), and a final go/no-go.
Disposition: stream-bonding only; Zstandard + LZ4 frame only; ceilings
13/9; default OFF; rejected Brotli/LZ4-HC/Snappy/DEFLATE/LZMA2 for v1
on measured grounds. No code, wire, version, dependency, tag or
release changes. S26/S29 remain CLOSED.

B. Repository and checkpoint integrity
----------------------------------------
Start main ddd2894327a11ecdc9de56328186c1ba8ef60cf3 (tree
693120ca6c7379ea949cbe41bc17d28d222d8cab, PR #24 merge). Final main
45f4280f1a977dbed3942dbe880cfa12c7598bbb (tree
4383bb5844a035a504a582af4237b9e771a62046) - verified identical to PR
head a6fc92246af684f5eea44c709e9ef07990ca6261. Ancestry ddd2894 ->
a6fc922 -> merge 45f4280 preserved. Stash 138433ec81fcd43adc7ea93baf8
964cc4425b5478 untouched. Evidence: local checkpoint
multitunnel-checkpoint-70-compression-feasibility (sealed SHA256SUMS)
plus this backup branch. Precursor E69 checkpoint
multitunnel-checkpoint-69-reliability-features/06-compression holds
the working feasibility70/ directory.

C. Benchmarks (experimental/, harness only)
----------------------------------------------
bench.py + results.csv (169 rows, 0 errors) + BENCHMARKS.md.
Methodology and caveats in BENCHMARKS.md: standalone Python bindings,
synthetic deterministic workloads, median-of-repeats timing, round-trip
asserts, 1.5 Mbps and 100 Mbps slow/fast-link models incl. processing
time. NOT in-tunnel measurements. Headlines: json slow-link winner
zstd@10 (170.9ms, -87.8% vs raw); text brotli@9 tied zstd@13; fast-link
winner zstd@1; strongest settings collapse (brotli@11 +554.8ms vs
best, zstd@19 +126/+152ms); incompressible overhead +5B..+1,030B per
256KiB (bypass mandatory); lzma 1KiB +67.5% vs raw; non-monotonic steps
recorded incl. LZ4-HC level-0 aliasing.

D. Codec disposition (D42)
-----------------------------
SUPPORT: Zstandard (primary), LZ4 frame (speed niche). Automatic
selects within the two by link rate/CPU at session establishment.
REJECT v1: Brotli (no advantage over Zstd after CPU tail), LZ4-HC
(worst incompressible overhead, aliasing trap), Snappy (weakest ratio,
redundant), DEFLATE (dominated by Zstd), LZMA2 (archival; tiny-payload
processing). Only supported codecs exposed in any future selector.

E. Controls, adaptive policy, bypass
--------------------------------------
Master toggle default OFF, prefs preserved, subordinates deactivated
(iced greyed placeholders + guards). Algorithm and strength modes fully
independent (4 combinations). Slider ladders (benchmark-approved
ceilings): Zstd 0-24:1, 25-44:3, 45-64:7, 65-84:10, 85-100:13; LZ4
0-33:0, 34-66:4, 67-100:9. Lowest manual != OFF. Adaptive: link-rate
envelopes (>=50Mbps fastest-only; 2-50 zstd<=7/lz4<=4; <=2Mbps full
envelope), CPU step-downs (70%/85%), 5s dwell + >10% benefit hysteresis.
Bypass: 256B gate, net-savings incl. overhead, 1/32 sampling, >=5s
reevaluation, CPU-aware, per-direction counters; NOT side-channel
protection.

F. Negotiation, timing, replay
---------------------------------
Stream-bonding mode only (both ends MultiTunnel); per-connection mode
negotiates to honest legacy-uncompressed. Capability exchange in
bond-control payload at session establishment; mutual minimum; never
compressed frames pre-commit; manual prefs persist on refusal.
Master/algorithm/mode/strength = reconnect-required; adaptation and
bypass immediate inside envelope; decoding never changes mid-session.
Compress once at admission; replay byte-identical; per-block pure
decompression after dedup. Multi-codec per connection = future gate.

G. Interface, persistence, telemetry
---------------------------------------
Settings>Advanced>Tunnel Performance>Tunnel Compression per
INTERFACE-AND-CONFIG.md (972 lines): master toggle, mode selector,
algorithm dropdown, description panel, expandable comparison table,
slider+numeric twin (iced 0.13.4 hover-only keyboard - not claimed),
requested-vs-negotiated readouts, server-compat/reconnect indicators,
security warning (draft copy §1.6), restore-defaults. Persistence: 4
serde-default SettingsView fields, existing configs load OFF, global
v1. Telemetry: per-direction counters (logical/encoded/metadata/
saved/ratio/goodput/physical/proc-times/bypass-by-reason), counted
once, no replay double-count, logical != physical.

H. Security disposition
-------------------------
SECURITY-DISPOSITION.md (binding input to any future gate): CRIME/
BREACH-class length oracle is the material risk (default OFF + warning
are the controls; bypass is not protection); decoder output capped at
max DATA payload; negotiated window ceilings; CPU bounds; decompression
failure = fatal honest error; downgrade reported, never disguised.

I. Hosted validation
----------------------
PR #25 head a6fc922: run 49017425046 - lint/test(windows)/test(ubuntu)/
cross-check all success (+Kilo). Post-merge main 45f4280: run
49017795084 - 4/4 required success. Docs-only PR; job logs not
inspected (HTTP 403 standing rule). Protection verified live before
merge, unchanged: 4 contexts strict, approvals 0 (D39), admins
enforced, force-push/deletion disallowed.

J. PR inventory and dispositions
-----------------------------------
Open after E70: exactly 1 - #19 (preserved DIAGNOSTIC, unchanged).
#25 merged history-preserving with expected-head safeguard (a6fc922);
resulting tree verified identical (4383bb58...). Feature branch left
in place (no deletion authorized).

K. Remaining / open owner decisions
-------------------------------------
Q1 placement scope confirmation (stream-only recommended) - blocking
for implementation authorization; Q2 auto-reconnect vs defer (recommend
defer); Q3 global vs per-profile (recommend global v1); Q5 poll vs push
(recommend poll); Q6 telemetry graph overlay (deferrable); Q7 warning
wording approval. Q4 shortlist closed here; Q8 ceilings closed by
benchmarks. Future implementation entry criteria: Rust-side ladder
re-benchmark, decoder fuzzing, dependency/license record.

L. Recommended next milestone
-------------------------------
Separately authorized limited compression implementation per D42 (or
the deferred S7 bounded spike - owner chooses order). Owner E70
requirements carry forward verbatim into that execution.
