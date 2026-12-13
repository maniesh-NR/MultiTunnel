# Execution 73 — Final report

**Verdict: COMPLETE.** Compression hardening (D45) implemented,
independently reviewed (approve-with-fixes, no P0s; both P1s fixed
pre-merge and revalidated on GCP), and merged to `main` with hosted
CI 4/4 green at the expected head and post-merge. Default-OFF
negotiation, wire invariants, and E58/E60 semantics preserved;
published v0.20.0 untouched; no version change, tag, release, or
production deployment. S26/S29 CLOSED; S7 parked.

## Integration record

- Feature commits on `feat/compression-hardening`:
  `bdde3ef` (Track B telemetry + Track C corrections),
  `b2a0879` (Track A in-situ tests + decoder hardening),
  `53a0d19` (notices regeneration), `2b464b9` (review fixes:
  aggregate rate on wire, SIGTERM graceful shutdown, notices
  encoding).
- PR #29 (head `2b464b9`): required CI 4/4 SUCCESS (lint, test
  ubuntu, test windows, cross-check). Merged expected-head as
  `7419619` (parents `b4809fa` + `2b464b9`). Post-merge CI on
  `7419619`: 4/4 SUCCESS (verified via commit check-runs API).
- CI flake + fix: docs PR #30's windows leg failed in A1
  (`e73_mitm_corrupt_data_fails_session_bond_survives`, read pending
  at the test's 10 s bound while the server had error-closed) —
  the peer Error CLOSE is bounded by the designed 30 s
  `CLOSE_GRACE_TIMEOUT` flush-confirmation window, tighter than
  which the test bound was invalid under load. PR #31 (test-only,
  head `9a24a5e`): A1/A2 read bounds 10 s → 45 s; CI 4/4; merged
  expected-head as `d14fe3a` (parents `7419619` + `9a24a5e`).
  Post-merge CI on `d14fe3a`: 4/4 SUCCESS.
- Docs PR #30 (head `e87c8d3`, rebased onto post-#31 main as
  `6f9e044`): D45 + LEDGER exec73 + research doc; CI 4/4; merged
  expected-head as `c46aecf` (parents `d14fe3a` + `6f9e044`).
  Post-merge CI on `c46aecf`: 4/4 SUCCESS (commit check-runs API).
  Final main: `c46aecf4891ab915193de2f2c88f0f3d5cbe68ce`.

## What changed

- **Track A (tests, no libFuzzer claim):** MITM frame-proxy tests
  (corrupt DATA fails only its session with in-order-prefix
  delivery; OPEN bind mismatch never reaches target; encoded
  replay exactly-once; bond survives each with fault-fired proofs),
  cancellation-under-compression (E60 A/B), snapshot immutability,
  legacy-echo PONG, deterministic decoder extensions
  (discriminator/codec gating, LZ4 header variants, legacy/
  skippable zstd magics fail-closed, near-max 16383 + caps). Host
  has no nightly/clang; extended bounded deterministic mutation was
  the authorized fallback, stated honestly.
- **Track B (daemon telemetry):** `MT_COMPRESSION_STATS_SECS=<n>`
  opt-in aggregate stderr lines every n s + `(final)` line at
  shutdown; no listener, no protocol change, no session ids.
- **Track C (corrections):** verify ping carries no offer; first
  offer rides the first sweeper ping. `Offer.rate_bps` (aggregate
  inbound goodput) is serialized into the offer ext body bytes
  8..16; parsers prefer ext with per-carrier report-field fallback
  for pre-fix clients; old parsers ignore trailing bytes —
  mixed-version pairs converge, no EXT_VER bump, header/VERSION
  unchanged. Rate 0 = unmeasured (slow band); goodput ≠ capacity;
  CPU not fabricated into negotiation; LZ4 ceiling not
  rate-reduced. Master-OFF gate keys off the LIVE bond snapshot,
  stored preferences preserved across toggle-off.
- **Review fixes (`2b464b9`):** P1-1 aggregate rate had been
  computed but never serialized (multi-carrier silently kept E72
  per-carrier behaviour) — fixed on the wire + wire-shaped test.
  P1-2 SIGTERM never reached graceful shutdown (`ctrl_c` is
  SIGINT-only) so the Track B final line was unreachable under
  systemd — Unix terminate handler registered inside the runtime
  task (first attempt registered in main and panicked on the VM;
  caught by redeploy validation). Notices cp1252 byte repaired.
- **Track E (notices):** generator repo-relative + `CARGO_HOME`;
  `THIRD_PARTY_NOTICES.md` regenerated vs live lock (470 registry
  + 2 vendored iced = 472, valid UTF-8; E72 vendored-C notes and
  elections preserved).

## Validation

- Local: mt-bond 99 lib + 23 integration green (×3 after the
  timeout fix); root e73 master-OFF test green; clippy
  `-p mt-bond --all-targets` clean; fmt clean. Hosted CI 4/4
  authoritative at every merge.
- Local loopback soak (checkpoint-only harness, not shipped):
  off / adaptive-auto / zstd-manual / lz4-manual / declined
  byte-exact (100 B..1 MiB), carrier-kill recovery via real socket
  shutdown, corrupt scenarios fail-closed. zstd 5,849,187 →
  282,848 B, lz4 → 309,461 B over the soak set (debug/loopback).
  Track B exercised end-to-end (39 stats lines).
- GCP Track D (isolated candidate, SSH-forwarded transport —
  explicitly NOT REALITY): x86_64-Linux candidate ran as a user
  process on VM loopback only (`--compression auto` for that
  instance); production service/Xray/firewall untouched and
  verified unchanged (PID/listeners before and after). zstd / lz4
  / adaptive negotiated byte-exact with kill+respawn; daemon
  stats aggregate 17,498,112 B original → 875,608 B encoded;
  SIGTERM final line observed. Production binary confirmed
  pre-compression by byte scan — its upgrade and any REALITY-path
  validation require separate owner authorization.

## Accepted follow-ups (E74 watchlist, non-blocking)

- Gate/remove pre-existing per-chunk `UP:`/`DOWN:` daemon log spam
  (confirmed not introduced by E73; floods stderr at volume).
- Error-close promptness: decide whether `flush_then_close` should
  skip the confirmation wait for `CloseReason::Error` (E58
  machinery; separate review). Until then, peer-visible errors can
  take up to the 30 s grace under load — tests bound accordingly.
- First-offer rate-0 opportunism: suppress offering while the
  aggregate is unmeasured, or accept the documented slow-band
  start (decision).
- Intermittent carrier-kill stall family (S19): local flag-kill
  variant ~5/~9 stalls vs faithful shutdown passes; GCP
  SSH-forwarded off-mode kill 1 pass / 3 stalls (compressed 6/6).
  Focused reproduction assigned to E74; neither claimed defect nor
  claimed clean.
- Production `mt-merge-server` upgrade + REALITY-carrier
  validation: separate authorization required.
Ready-to-paste Execution 74 prompt: `05-final/EXECUTION-74-PROMPT.md`.

## Preserved state (verified at seal)

- v0.20.0 tag `f74be59d` → `a95ff83417385710d7a99255298da6a1fe336804`
  unchanged (ls-remote).
- Stash `138433ec81fcd43adc7ea93baf896cc4425b5478` intact.
- PR #19 sole open PR, head `c103f1d7be32570d26c1462a10f915de9a8069ea`,
  preserved unmerged (live API).
- Branch protection untouched (E66 governance; merges used
  expected-head).
- Backup `backup/execution-73`: milestones 1–7 pushed + blob
  readback verified; final milestone (this seal) pushed + verified.
  Sensitive GCP material remains local-only in `04-gcp-local/`
  (never backed up); sanitized evidence IP-checked.
  Local checkpoint sealed with root `SHA256SUMS.txt`.
