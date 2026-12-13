# Execution 74 — FINAL REPORT (closeout)

Date: 2026-12-13. Scope: final compression acceptance + v0.21.0 publication + coordinated GCP production merge-server upgrade. All gates G1–G5 passed.

## Gates

- **G1 hardening** — PR #32 (feat/compression-acceptance-e74, head d79914e) merged as 32d682c (expected-head), CI 4/4 pre- and post-merge. Contents: §9 pump-log gate (MT_BOND_PUMP_DEBUG, default off), §8 RATE_UNKNOWN sentinel (wire-compatible, mixed-version convergent, stale-rate latch), §7 Error-CLOSE promptness (scoped; CLOSE_GRACE_TIMEOUT and clean-Eof path untouched; A1/A2 bounds 45s→20s; red/green 160 µs), §6 bounded stall repro (tests only: real-FIN kill 10/10 <2 s; half-open fails closed at 10 s by design — no material defect). mt-bond 102 lib + 26 integration green, clippy clean. Independent review: APPROVE (info/low only). §10 fuzz: ~14.7 M runs across 4 libFuzzer targets on the VM, zero crashes. §11: permission model verified unchanged (client opt-in + server default OFF + stream-only); unrestricted activation remains disabled.
- **G2 REALITY validation** — candidate (zigbuild x86_64 from 32d682c, sha256 338AB1D6…) on VM loopback 17443 `--compression auto`; narrow reversible test route (2nd client UUID + finalRule 17443, one xray restart, reverted, prod untouched); local dokodemo → VLESS+REALITY 443. zstd-manual/lz4-manual/adaptive-auto byte-exact incl. mid-transfer kill recovery over REALITY (~44 MB of 500 MB budget); adaptive negotiated max_level=1 (§8 sentinel live). off mode byte-exact sessions (kill residual = pre-existing E73 watchlist item). Prod re-verified after revert (prod UUID accepted → 7443; config sha 2725ccb6; daemon untouched).
- **G3 release readiness** — PR #33 (release/prepare-v0.21.0, eee9584, version bump only) merged as 024ad4c (expected-head), CI 4/4 pre- and post-merge.
- **G4 publish v0.21.0** — annotated tag v0.21.0 @ 024ad4c, tag-only push; release run 49111012573 success (fmt/clippy/test gates inside); assets: multitunnel-v0.21.0-windows-x64.zip (c4479820…), mt-merge-server-x86_64-unknown-linux-gnu (524ed9a7…), mt-merge-server-aarch64-unknown-linux-gnu (940693eb…), SHA256SUMS.txt (uploaded via API), release body patched via API; all 4 assets re-downloaded and hash-verified.
- **G5 controlled prod upgrade** — verified published x86_64 artifact (524ed9a7…) installed on the VM via systemd, unit ExecStart unchanged → compression OFF; health OK (active, 127.0.0.1:7443). Rollback drill verified: backup binary dc42510b… restored and serving, then v0.21.0 re-installed. Controlled activation over REALITY (transient `--compression auto` on 7443 + test-UUID route): zstd-manual and adaptive-auto negotiated, byte-exact sessions, kill recovery, max_level=1 (§8 live on prod path). Permission restored to OFF; xray prod config restored (sha match); transient + test route removed; prod UUID route re-verified byte-exact (legacy OFF) against the v0.21.0 server. Final permission state: **OFF**.

## Preserved

- v0.20.0 tag/release untouched; stash 138433ec intact; sole open PR #19 (c103f1d7) preserved unmerged; S26/S29 CLOSED; S7 parked; E66 governance (0 approvals, enforce_admins, 4 strict CI contexts) unchanged; default OFF everywhere; no CLOSE_GRACE_TIMEOUT reduction; no firewall/unit/SSH-config changes; no per-connection compression; no native REALITY.
- Docs: PR #34 docs/e74-compression-acceptance (D46 + LEDGER exec74) — CI 4/4 on 70921bc,
  merged expected-head as 42df369; post-merge CI 4/4.

## Evidence

- checkpoint-74: JOURNAL.md (M1–M8), 00-initial sealed, 04-gcp-local (LOCAL-ONLY sensitive: IP/UUIDs/privateKey backups — never pushed), 05-integration (client harness, run logs, release assets + verify, CI JSON, fuzz summaries, release notes).
- GitHub: backup/execution-74 milestones 1–8 with blob readback.

## Known residuals (dispositioned, non-blocking)

- Legacy (OFF) mode mid-transfer carrier kill over a forwarded transport can fail the session with a bond error instead of recovering (E73 watchlist; reproduced over REALITY in off mode). Negotiated modes recover (E73 6/6, E74 3/3 over REALITY, 10/10 loopback real-FIN). Bounded fail-closed; no data corruption observed.
- New-dev-client vs pre-v0.21.0 server fails carrier verify (ping/offer wire drift) — moot after this upgrade; owner GUI (v0.20.0) ↔ v0.21.0 server verified compatible via legacy off-mode byte-exact run.
