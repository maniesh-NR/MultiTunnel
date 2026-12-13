# Execution 72 journal (lead-maintained)

## Baseline (verified 2026-12-13)
- main b7603cc3e4c44b1be226bf6066964a09f64eb440 tree 91028441be8886baf01bb466ee0d3065d920b369; post-merge CI 4/4 success.
- backup/execution-71 tip 374cf61; checkpoint-71 seal 15/15; v0.20.0 tag f74be59d->a95ff834 unchanged; stash 138433ec intact; open PRs: only #19 (c103f1d, preserved).
- Resources: disk free ~11.0 GB (floor 3 GB); RAM free ~1.1 GB of 14.8 (serialize builds, CARGO_BUILD_JOBS=2, CARGO_INCREMENTAL=0, shared target C:\Users\Maniesh\MultiTunnel\target); 12 cores; rustc 1.100.0; targets windows-msvc + linux-gnu; MSVC via cc crate (no cc/clang on PATH).

## Milestones
- M1 (initial): checkpoint-72/00-initial sealed 4 records (RESUME, inventory, worktrees, recovery.bundle 17.9MB local-only); backup/execution-72 = 51d3c0b (4 files, readback 0 mismatches). Worktrees: multitunnel-72-compression (feat/adaptive-tunnel-compression), multitunnel-72-backup.

## Explorations launched (read-only subagents, reports in 01-exploration/)
- A codec/deps: A-codec-deps.txt (zstd pin + LZ4 C-frame gate).
- B protocol: B-protocol.txt (capability extension + mt-bond admission design).
- D GUI/settings: D-gui-settings.txt (SettingsView, Advanced UI, status chain).

## Lead security-policy draft (Track E, pre-B-refinement)
Source: E70 SECURITY-DISPOSITION (binding) + E72 s25.
- Default OFF; client opt-in (GUI master) AND server-operator permit
  required to negotiate compression ON; absent either => legacy
  stored-only + honest status (Requested != Effective).
- Eligible-workload restriction (enforceable form): both endpoint
  operators explicitly opt in for their own tunnel ("trusted
  workloads" only); no traffic classification attempted; unclassifiable
  or mixed-sensitivity traffic guidance = leave OFF (warning copy).
  Server permit mechanism TBD from B (daemon config/env/CLI point).
- Decoder: negotiation-gated, output <= MAX_PAYLOAD internal clamp,
  zstd WindowLogMax 32KiB, LZ4 frame limits TBD by A gate, malformed =
  terminal session error, never false ACK of undecodable DATA.
- Bypass is NOT side-channel protection; no dictionaries/history;
  per-block independent; replay = stored encoded block.

## Track A complete (01-exploration/A-codec-deps.txt)
- zstd = "=0.13.6" in crates/mt-bond only (both binaries link mt-bond). LEAD Q1: default-features=false + ["arrays"] (legacy frames off; own encoder never emits them).
- LZ4 GATE: GO conditional — lz4 = "=1.28.1" (lz4-sys 1.11.1+lz4-1.10.0, static vendored C). Verified C dispatch: levels 0-1 fast, 2-12 HC (clamp 12). LEAD Q2: keep frame checksums ON. Q3: operating ceiling 9 (Q8), ladder anchors TBD by production-path bench. Q4: BD-byte pre-check + take(cap+1) MANDATORY in codec module.
- MANDATORY same-change edit: release.yml aarch64 leg gains CC_/AR_aarch64_unknown_linux_gnu (else gcc-cross daemon breaks). Regenerate THIRD_PARTY_NOTICES (add manual BSD-2 note for vendored liblz4 C). Risks: zig-cc compile of zstd-sys C unproven (first CI is the test; no_asm escape hatch exists).

## Track D complete (01-exploration/D-gui-settings.txt)
- Settings: append 4 fields after listener_max_conns (mt-service lib.rs:877), serde defaults, Default mirror, NO schema bump (export/import auto-portable); validation in real_service.rs:2116-2152 + settings_io validate_settings.
- LEAD Q2 implementation (owner-decided in E72 s5): persisted slider/algorithm/mode changes do NOT auto-reconnect (dataplane_changed untouched); pending-reconnect indicator derived (requested != negotiated) + Reconnect now via NEW service reconnect() (mock+real; real = disconnect+connect sequence reusing :2244-2254 machinery). Master OFF toggle = immediate safe disable = save OFF + service reconnect to a legacy session, UI copy states the interruption; effective state from snapshot until then (never fake OFF).
- Telemetry: additive CompressionStatus on StatusSnapshot (1s poll unchanged); counters client-Endpoint-local v1 (daemon has no query surface); per-connection fills Off/unsupported.
- GUI: block between E69 rows and allow-LAN (screens.rs:2715-2716); greyed placeholder rows + handler guards when OFF (iced has no disabled slider/pick_list); slider draft-on-change/commit-on-release + numeric twin; card between diag_card and bottom_card on Status.

## Status
A+D complete; B exploration running. No production source modified yet.
Next: integrate A/B/D findings -> design record -> implement Track A+B
(mt-bond) -> Track D -> tests -> fuzz -> benchmarks -> independent
review -> PR gates.

## Phases 1+2 complete (mt-bond compression + endpoint integration)
- crates/mt-bond/src/compression.rs (new): codecs, negotiation wire (MTC1 ext, MTB1 bind), ladders (zstd cap 10, lz4 cap 9), adaptive state, counters. Deps exact-pinned: zstd =0.13.6 (default-features=false, arrays), lz4 =1.28.1, dev-only lz4_flex =0.11.7. Cargo.lock updated (7 packages).
- Endpoint: per-session Negotiated snapshot; encode once at admission (poll path + send_data, never OPEN/replay); decode post-insert/pre-ACK, backlog on decoded bytes; 16383 chunk cap negotiated; PING server answer/PONG client install first-wins; sweeper re-offer + 15s legacy-echo terminalization; daemon serve_with_caps; mt_merge_server --compression (+MT_COMPRESSION env). Legacy/OFF byte-identical (all pre-existing tests pass unchanged).
- Tests: 14 unit (incl. flex cross-decode) + 6 e2e negotiation tests; mt-bond 84 lib + 20 integration green; clippy/fmt clean.
- Commit b94ac06 on feat/adaptive-tunnel-compression; backup milestone 3 = 0051e50 on backup/execution-72, pushed, blob readback 9/9 identical.
- Next: Track D (mt-service settings/status + GUI), release.yml aarch64 CC/AR fix + THIRD_PARTY_NOTICES, Track C benchmarks + Track E fuzz/review, PR #27.

## Track D complete; Track C complete; Track E tests complete (lead)
- Track D (commit 4a2e22c): mt-service CompressionStatus/SettingsView fields + validation; RealService request derivation, status mapping, reconnect(), master-OFF live reconnect exception; GUI settings block (toggle/mode/algorithm/strength draft-commit, security warning, requested-vs-negotiated, pending indicator + Reconnect now, codec comparison) + Status telemetry card; settings_io import validation. Tests: mt-service 46, mt-app green, root e72 test green (validation/derivation/mapping).
- Track C (03-benchmarks/TRACK-C-BENCHMARK.md): production-path bench (examples/compression_bench.rs committed). Zstd + LZ4 ladders validated; LZ4 HC gains saturate at level 4 on json-class data, cap 9 kept (manual opt-in; adaptive latency gates protect CPU). No LZ4 deferral.
- Track E tests: seeded_mutation_never_panics_or_overcaps (512 seeds × 4 frame cases: flip/truncate/extend/zero) + ping_ext_and_open_bind_random_never_panics; mt-bond 86 lib + 20 integration green; fmt + mt-bond clippy -D warnings clean. Local mt-app clippy OOMs (RAM) — CI is the judge there.
- release.yml aarch64 CC_/AR_ fix + THIRD_PARTY_NOTICES E72 additions (lz4/lz4-sys/zstd/zstd-safe/zstd-sys + vendored-C BSD-2 notes) in 4a2e22c.
- Independent final-diff review (Track E) launched on b7603cc..4a2e22c; PR #27 after verdict + fixes.

## Track E review complete; fixes committed (3b57f1b)
- Verdict merge-with-fixes, no P0 (04-security/TRACK-E-REVIEW.md). P1 legacy-echo timeout fixed + regression test; P2s fixed (#2 bind level, #3 empty-block guard, #4 window-test isolation, #6 slider labelling, #7 counter rollback, #9 notices wording), #5 documented accepted, #8 accepted w/ GUI backstop. Remaining test gaps recorded as follow-ups.
- mt-bond 88+20 green, clippy clean; mt-app cargo check clean.
- Next: push + backup milestone 5, PR #27, CI 4/4, expected-head merge if green.

## FINAL — PR #27 + #28 merged; checkpoint sealed (verdict COMPLETE)
- Backup milestone 5 = 65dd203 pushed, blob readback 4/4 identical (@3b57f1b vs backup).
- PR #27 (head 3b57f1b): required CI 4/4 green incl. windows + cross (vendored C codecs compile). Merged expected-head as af6064e (tree 8539dd8d..., parents b7603cc+3b57f1b). Post-merge main CI run 49075067381 success.
- Docs PR #28 (head ff90f94bf1c499825f99c10c0240de2b66f45426): D44 + LEDGER exec72 + docs/research/2026-12-13-production-compression.md. CI 4/4 green; merged expected-head as b4809fa (tree fc3ecf97..., parents af6064e+ff90f94). Current main b4809fa3e7afbcbd355e880a26bb7d6703867996.
- Preserved state re-verified live at seal: v0.20.0 tag f74be59d->a95ff834 unchanged (ls-remote); stash 138433ec intact; sole open PR #19 head c103f1d preserved unmerged (API); branch protection untouched.
- 05-final/FINAL-REPORT.md (verdict COMPLETE) + 05-final/EXECUTION-73-PROMPT.md written; root SHA256SUMS.txt seals the checkpoint; backup milestone 6 carries the seal set + docs-PR source mirrors, pushed + readback-verified.
