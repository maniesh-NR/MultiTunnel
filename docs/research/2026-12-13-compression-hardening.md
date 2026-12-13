# Compression hardening (Execution 73, D45)

## What changed
- Track A (tests): MITM frame-proxy in-situ tests (corrupt DATA fails
  only its session with in-order-prefix delivery; OPEN bind mismatch
  never reaches target; encoded replay exactly-once), cancellation-
  under-compression (E60 A/B on negotiated snapshot), snapshot
  immutability, legacy-echo PONG handler, deterministic decoder
  extensions (discriminator/codec gating, LZ4 header variants,
  legacy/skippable zstd magics fail-closed, near-max 16383 + caps).
  No libFuzzer claim: host lacks nightly/clang; extended bounded
  deterministic mutation was the authorized fallback.
- Track B (daemon telemetry): `MT_COMPRESSION_STATS_SECS=<n>` opt-in
  aggregate stderr lines every n s + final line at shutdown; no
  listener/protocol change.
- Track C (corrections): verify ping carries no offer; first offer
  rides the first sweeper ping with aggregate inbound goodput as the
  envelope rate (ext body bytes 8..16; report-field fallback for
  pre-fix clients; trailing bytes ignored by old parsers — mixed
  versions converge, no EXT_VER bump). Rate 0 = unmeasured (slow
  band); goodput is not capacity; CPU not fabricated into
  negotiation (sender-local AdaptiveState stepping bounds it); LZ4
  ceiling not rate-reduced. Master-OFF gate keys off the LIVE bond
  snapshot (Negotiated|Pending, stream mode), not persisted settings;
  stored preferences preserved.
- Track E (notices): gen_notices.py repo-relative + CARGO_HOME;
  THIRD_PARTY_NOTICES.md regenerated vs live Cargo.lock (470 registry
  + 2 vendored iced = 472; E72 vendored-C notes/elections preserved).

## Validation
- mt-bond 99 lib + 23 integration green locally; root e73 test green;
  clippy/fmt clean; hosted CI 4/4 authoritative.
- Local loopback soak (checkpoint-only harness): modes off /
  adaptive-auto / zstd-manual / lz4-manual / declined byte-exact
  (100B..1MiB), carrier-kill recovery via real socket shutdown,
  corrupt scenarios fail-closed. zstd 5,849,187→282,848 B,
  lz4 →309,461 B over the soak set (debug build, loopback only).
- GCP (isolated candidate, SSH-forwarded transport — explicitly NOT
  REALITY): candidate mt-merge-server (x86_64 Linux cross-build)
  ran as a user process on VM loopback with `--compression auto`;
  production service/Xray/firewall untouched and verified. zstd /
  lz4 / adaptive negotiated byte-exact with kill+respawn; daemon
  stats aggregate 17,498,112 B original → 875,608 B encoded.
  Production binary confirmed pre-compression (byte scan); its
  upgrade and any REALITY-path validation remain separate owner
  decisions, not taken here.

## Review record
Independent review (approve-with-fixes, no P0): P1-1 aggregate rate
was computed but never serialized (multi-carrier silently kept E72
per-carrier behaviour) — fixed on the wire + wire-shaped test.
P1-2 SIGTERM never reached graceful shutdown (ctrl_c is SIGINT-only)
so the Track B final line was unreachable under systemd — fixed
(unix terminate handler registered inside the runtime task; first
attempt panicked outside runtime context on the VM and was caught
by redeploy validation). Notices cp1252 byte repaired. All fixes
revalidated locally and on the isolated GCP candidate (SIGTERM
final line observed).

## Integration record
PR #29 merged as `7419619` (expected head `2b464b9`) after hosted CI
4/4 green (lint, test windows-latest, test ubuntu-latest,
cross-check). The independent-review fixes (wire rate, SIGTERM,
notices encoding) landed pre-merge in `2b464b9`. This closeout
(D45 + LEDGER exec73) follows as a docs-only PR.

## Accepted follow-ups (E74 watchlist, non-blocking)
- Gate/remove pre-existing per-chunk UP:/DOWN: daemon log spam
  (confirmed not introduced by E73; flooded on the VM at volume).
- First-offer rate-0 opportunism: suppress offering while aggregate
  is unmeasured, or accept documented slow-band start (decision).
- Intermittent carrier-kill stall family: local flag-kill variant
  5/~9 manual-mode stalls; GCP SSH-forwarded off-mode kill 1 pass /
  3 stalls (compressed 6/6 pass; faithful loopback passes). Same
  long-documented S19 family; focused reproduction assigned to E74.
- Production mt-merge-server upgrade to a compression-capable build
  + REALITY-carrier validation: separate authorization required.
