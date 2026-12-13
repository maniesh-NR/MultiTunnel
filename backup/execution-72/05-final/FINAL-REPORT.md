# Execution 72 — Final report

**Verdict: COMPLETE.** Limited production adaptive tunnel
compression (D42/D43) implemented, security-validated, benchmarked,
independently reviewed, and merged to `main` with hosted CI 4/4
green at the expected head and post-merge. Stream-bonding only,
**default OFF** on both ends; published v0.20.0 untouched; no
version change, tag, release, or live deployment. S26/S29 remain
CLOSED; S7 remains parked (independent, separately authorizable).

## Integration record

- Feature commits on `feat/adaptive-tunnel-compression`:
  `b94ac06` (mt-bond compression core + endpoint integration),
  `4a2e22c` (settings/GUI/telemetry + Track C bench + Track E
  mutation tests + aarch64 C-cross release fix + notices),
  `3b57f1b` (Track E review fixes).
- PR #27 (head `3b57f1b`): required CI 4/4 SUCCESS (lint, test
  ubuntu, test windows, cross-check — the windows-gnu and
  zig-cc/aarch64 legs prove the vendored C codecs compile).
  Merged expected-head as `af6064e` (tree
  `8539dd8d18b956a27c7472e8406b4d313df9c42a`, parents `b7603cc` +
  `3b57f1b`). Post-merge push CI on `af6064e`: success.
- Docs PR #28 (head `ff90f94`): D44 + LEDGER exec72 + research
  summary; CI 4/4 green; merged expected-head as `b4809fa` (tree
  `fc3ecf97d05ea7a03e42ef995836cc445d547f60`, parents `af6064e` +
  `ff90f94`). Current main: `b4809fa3e7afbcbd355e880a26bb7d6703867996`.

## What shipped

- **Wire (no header/VERSION change):** `"MTC1"` trailing PING/PONG
  negotiation extension (OFFER/ACCEPT/DECLINE + reasons), 1-byte
  payload-local codec discriminator inside `Kind::Data`, `"MTB1"`
  OPEN bind tag (codec+level validated), negotiated chunk cap 16383.
- **Codecs:** `zstd =0.13.6` (default-features=false + arrays,
  legacy decode OFF; operating cap 10; decoder window ceiling
  32 KiB, single-frame, full-consumption) and `lz4 =1.28.1`
  (lz4-sys vendored C 1.10.0 static; operating cap 9; checksums on;
  BD/content-size pre-check before the C decoder). Stored bypass
  for tiny/incompressible/CPU-stressed blocks; encode error = stored
  fallback.
- **Transport invariants preserved:** encode once at admission
  (never OPEN/replay; replay resends stored bytes), decode
  post-insert/pre-ACK, corrupt DATA = Error close (no false ACK, no
  clean CLOSE for unconfirmed data), backlog on decoded bytes,
  immutable per-session snapshot, E58/E60 semantics untouched.
- **Adaptive:** sender-local EWMA encode-latency stepping inside
  negotiated ceilings; manual mode never adapts.
- **Settings/GUI (owner Q1-Q8):** 4 additive serde-default fields
  (no schema bump), Advanced block + Status card on the 1 s poll,
  strength draft/commit, pending-reconnect indicator + Reconnect
  now, master-OFF explained safe reconnect, security warning
  (bypass != side-channel protection; both operators opt in for
  their own tunnel = enforceable eligible-workload restriction).

## Tracks

- **A (codecs/deps):** zstd pin + LZ4 C-frame gate GO conditional;
  C dispatch (0-1 fast, 2-12 HC) verified in-source.
- **B (protocol):** frozen 24-byte header sufficient; capability
  exchange in trailing PING/PONG bytes (S14 precedent); decode
  post-insert/pre-ACK under the reorder guard.
- **C (benchmarks, production path):** both slider ladders KEPT
  (zstd 0-24->1, 25-44->3, 45-64->7, 65-100->10; LZ4 0-24->1,
  25-44->2, 45-64->4, 65-84->7, 85-100->9). LZ4 HC gains real
  (json 16 KiB 28.6% -> 25.0% @HC4 -> 24.5% @9), saturating at 4.
  No LZ4 deferral. CSVs in `03-benchmarks/`.
- **D (settings/GUI/telemetry):** as above; mt-service 46 tests,
  mt-app handler + import-validation tests green; master-OFF live
  reconnect exception tested.
- **E (security):** seeded mutation campaign (512 seeds x 4 frame
  cases; no panic, hard output cap; honestly not libFuzzer) +
  independent review MERGE-WITH-FIXES no P0. P1 fixed (legacy-echo
  timeout: first-offer timestamp preserved + regression test);
  P2s fixed (#2 bind level, #3 empty-block guards, #4 window-test
  isolation, #6 slider labelling, #7 counter rollback, #9 notices
  wording); #5 documented accepted (rate/CPU envelope inert;
  latency adaptation operative); #8 accepted with GUI backstop.
  Full disposition: `04-security/TRACK-E-REVIEW.md`.

## Local gates (recorded; hosted CI authoritative)

mt-bond 88 lib + 20 integration; mt-service 46; mt-app + root
suites green; fmt clean; mt-bond clippy `-D warnings` clean.
Local mt-app clippy OOMs under RAM pressure (CI green is the
judge there). Builds serialized on the shared target
(`CARGO_INCREMENTAL=0`, `CARGO_BUILD_JOBS=2`).

## Accepted follow-ups (non-blocking, for E73)

In-situ on-wire corrupt-DATA e2e test; OPEN bind-mismatch,
mixed-session snapshot, replay-counter integration tests; daemon
compression telemetry surface; rate/CPU envelope wiring (or honest
removal); master-OFF gate on live snapshot; full
`THIRD_PARTY_NOTICES.md` regeneration (script paths hardcoded;
pre-existing ~79-entry staleness beyond the 5 E72 crates).
Ready-to-paste Execution 73 prompt: `05-final/EXECUTION-73-PROMPT.md`.

## Preserved state (verified at seal)

- v0.20.0 tag `f74be59d` -> `a95ff83417385710d7a99255298da6a1fe336804`
  unchanged (ls-remote).
- Stash `138433ec81fcd43adc7ea93baf896cc4425b5478` intact
  (`stash@{0}` present; feat/pastel-accent-presets WIP).
- PR #19 sole open PR, head `c103f1d7be32570d26c1462a10f915de9a8069ea`,
  preserved unmerged (live API).
- Branch protection untouched (0 approvals, enforce_admins, 4
  strict contexts — E66 governance; merges used expected-head).
- Backup `backup/execution-72`: milestones 1-5 pushed + blob
  readback verified; milestone 6 (this seal) pushed + verified.
  Local checkpoint sealed with root `SHA256SUMS.txt`.
