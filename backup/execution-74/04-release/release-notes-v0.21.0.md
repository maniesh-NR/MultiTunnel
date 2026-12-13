# MultiTunnel v0.21.0 - Compression Acceptance and Hardening Update

Builds on v0.20.0 (PR #32 hardening on the E72/E73 negotiated-compression path, merged as 32d682c; version bump eee9584).

## Highlights

- **Negotiated tunnel compression** (zstd/lz4, stream-mode only) remains **client opt-in and server default OFF** — unchanged permission model; enabling on the server is still the operator's `--compression` decision, and per-connection compression is not supported.
- **E74 hardening (PR #32)**:
  - Per-chunk `UP:`/`DOWN:` pump log spam is now gated behind `MT_BOND_PUMP_DEBUG=1` (default OFF); failure/session lines and the `MT_COMPRESSION_STATS_SECS` aggregate stats are unchanged.
  - Adaptive startup now begins at the conservative low-cost ceiling via a `RATE_UNKNOWN` sentinel in the existing offer field — wire-compatible with pre-v0.21.0 servers (they band it into the same ceiling-1 band), so mixed-version pairs converge; measured rates keep their bands and a stale measurement no longer flaps to the slow band.
  - Terminal **Error closes are prompt**: `flush_then_close` no longer waits out the 30 s confirmation window for `CloseReason::Error` (one best-effort replay pass first); clean EOF closes and `CLOSE_GRACE_TIMEOUT` semantics are unchanged. Fixes the PR #30 Windows CI flake class.
  - Carrier-stall behavior pinned by bounded characterization tests: a real carrier kill (FIN) recovers byte-exact in <2 s with respawn (10/10); a true half-open carrier fails closed at the 10 s stall watchdog by design.
- **Validated over real VLESS+REALITY** (narrow reversible test UUID, reverted afterwards): zstd/lz4/adaptive modes byte-exact end-to-end including mid-transfer carrier kill and respawn; legacy (compression OFF) byte-exact. Adaptive mode negotiated the new low-cost startup ceiling (max level 1) on a fresh unmeasured link.
- Decoder fuzzing (libFuzzer, 4 targets x 4 min on the Linux VM): see "Verification" below.

## Verification

- CI 4/4 required contexts green on the merged heads (PR #32: d79914e; PR #33: eee9584) plus post-merge runs.
- mt-bond: 102 lib + 26 integration tests green locally (Windows host), incl. the new E74 tests; clippy clean.
- GCP REALITY validation traffic: ~44 MB total (budget 500 MB), prod service/xray/firewall untouched (verified by hash + journal).
- Artifacts: `multitunnel-v0.21.0-windows-x64.zip`, `mt-merge-server-x86_64-unknown-linux-gnu`, `mt-merge-server-aarch64-unknown-linux-gnu` (unsigned, as before), plus `SHA256SUMS.txt`.

## Notes

- The production merge server was upgraded to this build with compression OFF (operator permission unchanged); controlled activation testing was performed over REALITY and the permission was restored to OFF.
- Known residual (carried from E73 watchlist, dispositioned): in legacy (compression OFF) mode over a forwarded transport, a mid-transfer carrier kill can fail the session with a bond error instead of recovering; negotiated modes recover reliably (6/6 E73, 3/3 E74 over REALITY, 10/10 loopback). Loopback real-FIN kills always recover.
