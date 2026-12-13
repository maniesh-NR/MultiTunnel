# Production adaptive tunnel compression (Execution 72, D42/D43/D44)

Status: IMPLEMENTED and MERGED (PR #27, merge commit `af6064e`,
head `3b57f1b`). Default OFF on both ends. No version change, tag,
release, or live deployment in this execution; the feature rides the
next tagged release. Published v0.20.0 untouched.

Full evidence (exploration reports, lead design synthesis, benchmark
CSVs, security review disposition, journal) lives in the sealed
local checkpoint `multitunnel-checkpoint-72-production-compression`
and GitHub branch `backup/execution-72`. This note is the mainline
summary.

## What shipped

- **Scope (owner Q1):** stream-bonding (`mt-bond`) only. Per-connection
  mode honestly reports compression inactive/unsupported. Native
  REALITY (S7) untouched and independent in both directions.
- **Activation:** BOTH explicit client opt-in (GUI/settings) AND
  server-operator permission are required. Server permission:
  `mt-merge-server --compression {off|auto|zstd|lz4}` or
  `MT_COMPRESSION` env, default off. Absent either side (or a pre-E72
  peer), traffic is byte-identical legacy framing.
- **Wire:** NO 24-byte header or VERSION change (a new Kind or a
  version bump would kill legacy carriers). Negotiation rides
  trailing PING/PONG bytes as an `"MTC1"` extension (S14 precedent):
  OFFER/ACCEPT/DECLINE with DECLINE reasons (server-disabled,
  no-common-codec, bad-version, legacy-echo). The codec is a 1-byte
  payload-local discriminator inside `Kind::Data`. OPEN carries an
  `"MTB1"` bind tag (codec + level) the server validates against its
  installed negotiation. Negotiated logical chunk cap is 16383 bytes
  (the discriminator byte costs one byte of the 16384 limit).
- **Codecs (exact-pinned, `crates/mt-bond` only):**
  - `zstd =0.13.6`, `default-features=false` + `arrays`; legacy-format
    decode compiled OFF. Operating ceiling 10 (D43). Decoder:
    `window_log_max(15)` (32 KiB), single-frame, output hard-capped,
    full-consumption check.
  - `lz4 =1.28.1` (lz4-sys vendored C 1.10.0, static). Operating
    ceiling 9. Frame checksums ON. C dispatch verified: levels 0-1
    fast, 2-12 HC. Mandatory BD-byte (<= code 4) + content-size
    pre-checks before the C decoder runs.
  - Stored bypass for tiny (<256 B), incompressible, CPU-stressed or
    adaptively-suppressed blocks. Encode error falls back to stored;
    a write never fails because of compression.
- **Transport invariants (preserved):** encode exactly once at
  admission (OPEN and retransmission replay never re-encode; replay
  resends stored encoded bytes); decode post-insert/pre-ACK under
  the reorder guard; malformed compressed DATA closes the session
  with Error (never a false cumulative ACK, never a clean CLOSE for
  unconfirmed data); backlog charged on decoded bytes; per-session
  negotiated snapshot immutable for the session lifetime;
  cancellation-safe AsyncWrite (E60), sequence admission, cumulative
  ACK and confirmed-transmission CLOSE (E58) semantics unchanged.
- **Adaptive (sender-local):** EWMA encode latency steps the level
  down (>500 us/block sustained) or into stored-only, and back up
  (<200 us/block sustained), always inside the negotiated ceilings.
  Manual mode never adapts.

## Settings / GUI / telemetry (owner Q2-Q8)

- Four additive serde-default `SettingsView` fields
  (`compression_enabled=false` default, mode, algorithm, strength);
  no schema bump; old settings files load OFF; import path validated.
- Advanced settings block: master toggle (sub-controls inert while
  OFF), mode/algorithm pickers, strength slider + numeric twin
  (draft while dragging, commit on release), codec comparison,
  security warning, requested-vs-negotiated status lines.
- Change semantics: slider/algorithm/mode persist WITHOUT
  auto-reconnect and apply at the next connect/safe boundary; a
  pending-reconnect indicator plus explicit "Reconnect now" appear
  when requested != negotiated. Master OFF on a live stream bond is
  the one exception: an explained safe reconnect, so the GUI never
  claims effective OFF while compressed traffic is still active.
- Telemetry: additive `CompressionStatus` on the existing 1-second
  status poll; dedicated Status-screen card (per-direction blocks,
  original/encoded/metadata bytes, bytes saved, codec time). v1
  counters are client-Endpoint-local (the daemon has no query
  surface yet); per-connection mode reports Off honestly.

## Security posture (Track E)

- Default OFF; the eligible-workload restriction is the enforceable
  operator form: both endpoint operators opt in for their own tunnel
  ("trusted workloads" only), no traffic classification attempted.
  Bypass/stored fallbacks are robustness/CPU mechanisms and are
  explicitly NOT side-channel protection; the GUI warning says so.
- Deterministic seeded mutation campaign over both decoders and the
  negotiation parsers (512 seeds x flip/truncate/extend/zero-span;
  no panics, output hard-capped). Honestly labelled: a bounded
  deterministic robustness test, not libFuzzer coverage.
- Independent final-diff review: merge-with-fixes, no P0. Fixed
  before merge: legacy-echo 15 s terminalization (per-sweep offer
  re-stamping made it unreachable; first-offer timestamp now
  preserved, regression-tested), OPEN bind level check, explicit
  empty-block rejection for both codecs, oversized-window test
  isolated from the output cap, recv-counter rollback on handoff
  failure, automatic-mode slider labelling. Documented/accepted:
  the rate/CPU negotiation envelope is effectively inert (first
  offer rides the verify ping at rate 0) - sender-local latency
  adaptation is the operative protection.

## Benchmarks (Track C, production encode path)

Harness committed at `crates/mt-bond/examples/compression_bench.rs`.
Both slider ladders validated and KEPT: zstd 0-24->1, 25-44->3,
45-64->7, 65-100->10; LZ4 0-24->1, 25-44->2, 45-64->4, 65-84->7,
85-100->9. LZ4 HC gains are real on text/json-class data (json
16 KiB: 28.6% fast -> 25.0% HC4 -> 24.5% @9) and saturate at level
4; the top bands cost ~1.6x HC4 encode time for <=0.5 pt and are
acceptable as explicit manual choice under the adaptive latency
gates. Incompressible data always takes the stored bypass. Decode
never exceeded ~50 us/block in any measured case. No LZ4 deferral.

## Integration record

- PR #27 head `3b57f1b` (commits `b94ac06` mt-bond core, `4a2e22c`
  settings/GUI/telemetry + bench + mutation tests + release fix,
  `3b57f1b` Track E review fixes). Required CI 4/4 green, including
  the windows leg and the cross leg (vendored C codecs compile under
  zig-cc/musl-cross). Merged expected-head as `af6064e` (tree
  `8539dd8d18b956a27c7472e8406b4d313df9c42a`, parents `b7603cc` +
  `3b57f1b`); post-merge main CI success.
- Local gates: mt-bond 88 lib + 20 integration, mt-service 46,
  mt-app + root suites green; fmt and mt-bond clippy `-D warnings`
  clean (local mt-app clippy OOMs under RAM pressure; hosted CI is
  the judge and was green).
- Release hygiene: `release.yml` aarch64 leg gained
  `CC_aarch64_unknown_linux_gnu` + `AR_aarch64_unknown_linux_gnu`;
  `THIRD_PARTY_NOTICES.md` gained lz4/lz4-sys (MIT), zstd/zstd-safe
  (BSD-3-Clause), zstd-sys (BSD-3-Clause AND BSD-2-Clause) and
  vendored-C BSD-2 notes (liblz4 1.10.0; Zstandard C 1.6.0 under
  BSD-2 with legacy decode OFF). Full notices regeneration deferred
  (the file predates ~79 other lockfile entries; pre-existing).

## Accepted follow-ups (non-blocking)

In-situ on-wire corrupt-DATA e2e test; OPEN bind-mismatch,
mixed-session snapshot and replay-under-compression counter
integration tests; daemon-side compression telemetry surface;
rate/CPU envelope wiring; master-OFF gate keyed on the live snapshot
instead of persisted settings; full `THIRD_PARTY_NOTICES.md`
regeneration. S7 (Native REALITY bounded spike) remains parked,
separately authorizable. PR #19 preserved unmerged; S26/S29 remain
CLOSED; stash untouched.
