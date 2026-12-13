# Compression acceptance (Execution 74, D46)

Final compression acceptance for the E72/E73 negotiated-compression
path: targeted hardening (PR #32), REALITY validation, decoder
fuzzing, v0.21.0 publication, and the coordinated GCP production
merge-server upgrade. Published v0.20.0 untouched throughout.

## What changed (PR #32, merged 32d682c)

- §9 log cleanup: the 17 throughput-proportional `UP:`/`DOWN:` pump
  eprintlns in `daemon.rs` are gated behind `MT_BOND_PUMP_DEBUG=1`
  (default OFF; `1`/`true`/`yes` enable). Failure- and session-shaped
  lines (write failures, EOFs, termination, channel close,
  `FINISH_CLOSE`) stay unconditional; the `MT_COMPRESSION_STATS_SECS`
  aggregate stats line is untouched.
- §8 adaptive startup: `RATE_UNKNOWN = u64::MAX` sentinel rides the
  existing offer-rate ext field (body bytes 8..16) while the
  aggregate inbound goodput is unmeasured — no wire change. New
  servers map the sentinel to the top band (ceiling 1, conservative
  low-cost start); pre-E74 servers band `u64::MAX` into the same
  ≥50 Mbps band (ceiling 1) — mixed-version pairs converge. Measured
  rates keep their bands (≥50 Mbps→1, ≥2→7, else 10); after the
  first measurement a later idle (0) reading keeps the stale measured
  rate instead of flapping to the slow band (`next_offer_rate` latch).
- §7 Error-CLOSE promptness: `flush_then_close` skips the 30 s
  confirmation wait for `CloseReason::Error` (one best-effort
  `replay_stranded` pass first); the CLOSE delivery loop and clean
  `Eof` closes are unchanged, `CLOSE_GRACE_TIMEOUT` untouched. Red
  evidence: PR #30 Windows CI flake (`Elapsed` at 10 s). A1/A2 test
  bounds re-tightened 45 s → 20 s; new red/green test with permanently
  dropped ACKs measures 160 µs.
- §6 bounded carrier-stall repro (tests only, no production change):
  real-FIN carrier kill (the E73 soak mechanism) recovers byte-exact
  in <2 s with respawn, 10/10 (`e74_carrier_kill_recovers_bounded`);
  a half-open socket fails closed at the 10 s stall watchdog as
  designed (`e74_carrier_halfopen_fails_closed_bounded` pins
  boundedness, accepting byte-exact recovery when the peer learns of
  the death quickly). Classification: `STALL_TIMEOUT` 10 s <
  `PONG_TIMEOUT` 20 s, so half-open fails closed before peer-side
  reaping — the designed backstop, not a data-integrity defect.
  Matches the E73 watchlist (loopback faithful kills pass; the
  forwarded off-mode kill residual is pre-existing and unchanged).
- §10 decoder fuzzing: libFuzzer (cargo-fuzz 0.13.2, nightly
  1.102.0-nightly, clang 21, ASan) on the authorized Linux VM against
  the PR #32 head (d79914e); targets `decode_wire_payload`,
  `decode_block`, `parse_ping_ext`, `parse_open_bind`; 240 s per
  target, rss-limited. Result: 1,861,853 + 1,166,016 + 5,568,095 +
  6,528,683 runs (~14.7 M total), ZERO crashes/OOMs/timeouts/panics.
- §11 security-policy verification: enforcement remains client
  opt-in (serde default false) + server caps (default OFF) +
  stream-mode only; no code-level workload restriction was added, so
  unrestricted activation stays disabled; production permission
  restored to OFF at closeout.

## Validation

- Local (Windows host): mt-bond 102 lib + 26 integration green, clippy
  clean, fmt applied. CI 4/4 on PR #32 (d79914e) and post-merge
  (32d682c), and on PR #33 (eee9584) + post-merge (024ad4c).
- Independent review of the PR #32 diff: APPROVE (info/low findings
  only; no blockers).
- G2 REALITY (GCP VM): candidate = zigbuild x86_64 from 32d682c
  (2,047,856 B, sha256 338AB1D6…) on loopback 17443
  `--compression auto`; narrow reversible test route (second client
  UUID + finalRule 127.0.0.1:17443, one xray restart, reverted after;
  prod UUID/config untouched, sha-verified). Local Xray dokodemo →
  VLESS+REALITY 443. zstd-manual / lz4-manual / adaptive-auto all
  byte-exact (256 KiB compressible/random + 1 MiB), mid-transfer kill
  recovered (respawn dials_a=2) in all three, post-kill roundtrip ok,
  counters ~95% saved on compressible. adaptive-auto negotiated
  max_level=1 — the §8 sentinel effective over REALITY. off mode
  byte-exact for sessions; its kill test fails with a bond error,
  identical to the E73 forwarded off-mode residual. ~44 MB total
  (budget 500 MB).
- Fuzz: §10 above — clean (no crashes); authoritative log in
  checkpoint-74 04-gcp-local/vm_fuzz_summary.txt (VM ~/vm_fuzz_run.out).
- Release: annotated tag v0.21.0 at 024ad4c (post-merge CI 4/4);
  release.yml run 49111012573 success — assets
  multitunnel-v0.21.0-windows-x64.zip (sha256 c4479820…),
  mt-merge-server-x86_64-unknown-linux-gnu (524ed9a7…),
  mt-merge-server-aarch64-unknown-linux-gnu (940693eb…), plus
  SHA256SUMS.txt uploaded via API; release body patched via API;
  all four re-downloaded and hash-verified.
- G5: production mt-merge-server upgraded to the verified published
  x86_64 artifact (524ed9a7…) via systemd with compression OFF
  (unit ExecStart unchanged); rollback drill verified (backup
  dc42510b… restored and serving, then v0.21.0 re-installed);
  controlled activation over REALITY (transient --compression auto on
  7443 + test-UUID route): zstd-manual and adaptive-auto negotiated,
  byte-exact sessions, kill recovery, adaptive max_level=1 (§8 live);
  permission restored to OFF; xray prod config restored
  (sha 2725ccb6…); prod route via prod UUID re-verified byte-exact
  (legacy OFF). Final permission state: OFF. See checkpoint-74
  JOURNAL closeout.
