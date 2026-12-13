# Execution 72 — Limited production compression implementation gate (DRAFT from E71 findings)

## Mission
Implement tunnel compression for production behind the D42/D43 design,
**only if** the owner confirms the entry decisions below. Stream-bonding
mode only. Default OFF. This prompt is void for production wiring until
every entry criterion is checked.

## Authorization settings (owner to confirm in the E72 prompt)
- COMPRESSION_PRODUCTION_IMPLEMENTATION_AUTHORIZATION = YES/NO (decides everything)
- PRODUCTION_WIRE_CHANGE_AUTHORIZATION = YES/NO (per-block codec discriminator + session capability exchange in mt-bond)
- PRODUCTION_DEPENDENCY_AUTHORIZATION = per-codec (zstd crate; LZ4 binding per §Entry (b))
- VERSION_UPDATE_AUTHORIZATION = NO (default)
- RELEASE_AUTHORIZATION = NO (default)
- BRANCH_PROTECTION_MODIFICATION_AUTHORIZATION = NO

## Entry criteria (all must close first)
(a) Ladder revision adopted: operating cap Zstd 10 at ≤16 KiB blocks
    (E71 native: @10 ties @7 slow-link, @13 already loses end-to-end and
    costs 3.3 ms/block text); slider top band 85–100 → 10.
(b) LZ4 binding decision: single-point pure-Rust lz4_flex (no levels;
    slider = bypass aggressiveness) vs C `lz4` frame bindings (real
    0–9 ladder, native dep + build cost). Owner picks; record license.
(c) Decoder fuzzing (zstd + lz4/malformed-frame corpora) green before
    activation. (Track E P1s were closed in the E71 prototype: decoder
    negotiation gate, zstd WindowLogMax 32 KiB ceiling, binding
    ceiling/stored-only at encode — carry those fixes forward verbatim.)
(d) Owner decisions: Q1 placement (stream-only recommended), Q2
    reconnect-on-change (recommend defer-to-next-connect), Q7 security
    warning final wording.
(e) In-situ validation plan inside real mt-bond pumps: compression at
    admission only (never in cancellable poll paths), replay resends the
    STORED encoded block from the replay map (never re-encodes —
    determinism across lib versions/levels is not load-bearing),
    cumulative-ACK/CLOSE semantics unchanged — proven by new gated tests
    incl. cancellation-during-pending with compression on.

## Implementation scope (if authorized)
1. mt-bond: negotiated caps at session establishment (bond-control
   payload; frozen header unchanged); per-block discriminator;
   compress-once at admission into replay map; decode with hard caps
   (output ≤ MAX_PAYLOAD, window ceilings negotiated); stored bypass
   (256 B gate, net-saving incl. overhead, sampling, CPU-aware);
   decompression failure = fatal honest session error.
2. Settings: 4 serde-default fields exactly as prototyped
   (config.rs); service validation; global-only v1.
3. GUI: Advanced → Tunnel Performance → Tunnel Compression per E70
   INTERFACE design (slider+numeric twin, deactivation idiom,
   requested-vs-negotiated status, warning copy per Q7).
4. Telemetry: per-direction stats (count once; replay never recounts),
   Status screen card.
5. Adaptive: envelope from E71 native crossovers (≥50 Mbps → ≤1–3;
   2–50 → ≤7; ≤2 Mbps → ≤10; CPU 70% step-down, 85% stored-only;
   per-block latency budget ~500 µs median step-down trigger).

## Validation
fmt/diff/clippy clean; workspace tests (baseline 641 + new);
cancellation/replay/ACK regression suite with compression ON;
decoder fuzz runs; release build + smoke; GUI manual check;
independent review GO; hosted CI 4/4; PR merge expected-head;
backup/execution-72 with readback; checkpoint seal.

## Boundaries
No default-ON; no per-connection mode; no rejected codecs
(Brotli/LZ4-HC/Snappy/DEFLATE/LZMA2 stay out); no codec-max mapping;
no mid-session decode switching; PR #19 preserved; stash untouched.
If entry criteria cannot close, E72 returns DESIGN REVISION REQUIRED
with specifics instead of wiring anything.
