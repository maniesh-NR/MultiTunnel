# Execution 74 — ready-to-paste prompt

Copy everything below the line into a fresh session.

---

Execute Execution 74 on MultiTunnel. Read this prompt fully first.
Re-verify every identity below before any mutation; if anything
differs, STOP and report. Do not repeat E70–E73 campaigns.

## Verified starting state (re-verify)
- Remote: github.com/maniesh-NR/MultiTunnel (origin). Actual clone:
  `C:\Users\Maniesh\MultiTunnel` (local branch stale — never trust it);
  session dir is an unrelated old S8 tree — never run repo commands there.
- main after E73 closeout: PR #29 merged `7419619` (feat
  `feat/compression-hardening` @ `2b464b9`), fix PR #31 merged
  `d14fe3a` (A1/A2 timeout bound), docs PR #30 merged `c46aecf`
  (D45 + LEDGER exec73 + research doc) — final main
  `c46aecf4891ab915193de2f2c88f0f3d5cbe68ce`. Confirm `origin/main` head.
- Tag v0.20.0 `f74be59d`→`a95ff834…` unchanged. Stash
  `138433ec81fcd43adc7ea93baf896cc4425b5478` intact — do not touch.
- PR #19 (head `c103f1d7…`) sole other open PR — preserve unmerged.
- Governance (E66): 0 required approvals, `enforce_admins=true`,
  4 required CI contexts strict. Do not modify.

## What E73 established (do not redo)
- Compression wire: `MTC1` trailing PING/PONG negotiation, `MTB1`
  OPEN bind tag, 1-byte DATA discriminator, 24-byte header / VERSION 1
  frozen. Default OFF both ends. zstd cap 10 / LZ4 cap 9.
- E73 fix: `Offer.rate_bps` (aggregate inbound goodput) serialized in
  the offer ext body bytes 8..16; parser prefers ext, falls back to
  per-carrier report field for pre-fix clients; old parsers ignore
  trailing bytes. Verify ping carries no offer. Rate 0 = slow band.
- Daemon telemetry: `MT_COMPRESSION_STATS_SECS=<n>` env opt-in,
  aggregate stderr lines + `(final)` line at shutdown (SIGTERM now
  handled on Unix inside the runtime task).
- Master-OFF gate keys off LIVE snapshot (`compression_live_disable_needed`).
- GCP: production VM binary is PRE-compression (byte-scan verified).
  Isolated candidate validation passed over SSH-forwarded transport
  (explicitly NOT REALITY). Sensitive GCP material lives ONLY in
  checkpoint `04-gcp-local/` — never back up to GitHub; sanitized
  evidence in `04-gcp/` (IP-checked).

## E74 scope (owner to confirm/fill TBDs before authorizing)
1. **UP:/DOWN: log-spam gating (P2, pre-existing).** Unconditional
   per-chunk `eprintln!` in `crates/mt-bond/src/daemon.rs` (~409–563)
   floods daemon stderr (confirmed on VM). Gate behind an env flag or
   convert to tracing (would need a subscriber in `mt_merge_server::main`).
   Decide mechanism; keep Track B stats lines always available.
2. **Carrier-kill stall reproduction (S19 family).** Observations:
   local flag-wrapper kill (instant poll errors, socket open) stalled
   ~5/~9 manual-mode attempts, 10 s Stall close; faithful real socket
   shutdown passes local soak + manual reruns; GCP SSH-forwarded
   off-mode kill 1 pass / 3 stalls (compressed modes 6/6 pass).
   Reproduce deterministically, isolate whether timing/transport
   artifact or product race; do not claim either without evidence.
3. **First-offer rate-0 decision.** First sent offer commonly still
   carries rate 0 (sweeper pings only to verified carriers; EWMA
   seeded 0). Decide: suppress offering while aggregate unmeasured,
   or accept documented slow-band start. Implement the decision + test.
4. **Error-close promptness decision.** `flush_then_close` sends the
   peer CLOSE only after the E58 confirmation window
   (`CLOSE_GRACE_TIMEOUT`=30 s), so peer-visible session errors can
   surface ~30 s late under load (E73 A1/A2 tests now bound 45 s for
   this reason; PR #31). Decide whether `CloseReason::Error` closes
   should skip/shorten the confirmation wait (session already failed
   locally in `finish_close`). Any change touches E58 machinery —
   needs its own tests + review; do not bundle with item 2.
5. **Production upgrade decision package (NO deployment without
   separate explicit authorization).** If authorized: upgrade plan for
   the VM `mt-merge-server` (systemd, loopback 7443) to a
   compression-capable build with verified backup/rollback, plus
   REALITY-carrier validation (Xray on 443 untouched until authorized).
   GCP access facts: SSH user/key and VM addressing are in checkpoint-73
   `04-gcp-local/` (local-only). Cross-build recipe: pip ziglang +
   cargo-zigbuild, prepend site-packages ziglang dir to PATH.

## Authorized / not authorized (owner fills)
- Authorized YES: [TBD]
- Authorized NO (defaults): live production service replacement,
  public firewall change, GCP provisioning/resizing, version update,
  tag creation, release, branch-protection modification,
  per-connection compression, Native REALITY implementation,
  production deadline changes, destructive cleanup.

## Invariants (preserve)
Default OFF; cancellation-safe AsyncWrite (E60); sequence admission,
cumulative ACK, replay ownership, confirmed transmission before clean
CLOSE; S26/S29 CLOSED; S7 parked; do not modify published v0.20.0.
Serialize heavy builds: shared target
`C:\Users\Maniesh\MultiTunnel\target`, `CARGO_INCREMENTAL=0`,
`CARGO_BUILD_JOBS=2`; disk floor 3 GB free; local mt-app clippy may
OOM under RAM pressure (hosted CI judges). No nightly/clang on host
(libFuzzer impractical — bounded deterministic mutation fallback).

## Deliverables
Checkpoint `multitunnel-checkpoint-74-*` with sealed `00-initial/`
(RESUME, inventory, worktrees, local-only recovery bundle), JOURNAL,
track evidence; worktrees from origin/main; PR → 4/4 CI →
expected-head merge → docs PR (next D-number + LEDGER exec74) →
post-merge CI verify → seal (root `SHA256SUMS.txt`, sanitized
evidence only) → GitHub backup branch with blob-match readback →
final report + ready-to-paste E75 prompt. NO version/tag/release/
production replacement unless separately authorized above.
