# E72 Track E — security validation + independent review disposition

Status: COMPLETE with fixes (lead, 2026-12-13).

## Decoder fuzz campaign (bounded, seeded — no libFuzzer claim)
- `seeded_mutation_never_panics_or_overcaps`: 512 seeds × 4 production
  frame cases (zstd 3/10, LZ4 4/9 over 4 KiB text): byte-flip,
  truncate (incl. to 0), append garbage, zero-span. Invariants per
  case: no panic, output ≤16 KiB cap, any Ok re-encodes/decodes to
  itself. Every run deterministic (fixed xorshift seeds).
- `ping_ext_and_open_bind_random_never_panics`: lengths 0–63 ×16,
  with/without MTC1 magic at offset 16; parsers + wire decode total.
- Deterministic bounds tests: unnegotiated codec rejected, unknown
  id, 64 KiB→tiny zstd over-cap, oversized-window (isolated from
  output cap after review P2#4), truncated, trailing garbage,
  LZ4 BD-code-7 precheck, empty blocks (explicit after P2#3).

## Independent review (subagent, read-only, diff b7603cc..4a2e22c)
Verdict: merge-with-fixes, no P0. Decoder bounds, negotiation gating,
transport invariants (encode-once, decode pre-ACK, snapshot
immutability, OFF byte-identical) verified sound by reading.

### P1 — FIXED before merge
- Legacy-echo timeout unreachable: `current_offer` re-stamped the
  offer timestamp every sweep. Fix: first-offer timestamp preserved
  across re-offers; expiry extracted to `check_comp_offer_expiry`;
  regression test `comp_offer_expiry_terminalizes_legacy_peer`
  (backdated 16s + re-offer ⇒ Unsupported(REASON_LEGACY_ECHO)).

### P2 dispositions
- #2 OPEN bind level ignored → FIXED (level equality required).
- #3 Empty zstd block relied on backend error → FIXED (explicit guard + test both codecs).
- #4 Window test masked by output cap → FIXED (8 KiB content, window_log 20 ⇒ Corrupt via ceiling).
- #5 Rate/CPU envelope effectively inert (first offer rate 0, cpu 0.0) → DOCUMENTED accepted: sender-local latency adaptation is the operative mechanism; comment in `server_negotiate`.
- #6 Slider inert in automatic mode but shown as live → FIXED (requested line labels it "applies in manual mode").
- #7 Recv counters not rolled back on handoff failure → FIXED (`rollback_recv` + saturating CAS loop + test).
- #8 Master-OFF gate keys off persisted settings → ACCEPTED P2: GUI backstop (`compression_pending_reconnect`) keeps the UI honest in edge cases; dataplane_changed covers mode switches.
- #9 Notices zstd wording muddled → FIXED (explicit BSD-2/BSD-3 parts).

### Accepted test-gap follow-ups (not merge blockers)
In-situ on-wire corrupt-DATA e2e (decoder unit coverage + read-verified
handoff path), OPEN bind-mismatch integration test, mixed
Pending-then-negotiated session-snapshot integration test,
replay-under-compression counter test. Mutation corpus scope:
4 KiB text frames only (discriminator-byte and LZ4 header-field
targeted variants are future campaign extensions).

## Local verification at fix commit
mt-bond 88 lib + 20 integration green; clippy -D warnings clean
(mt-bond); mt-app `cargo check` clean (full mt-app clippy OOMs
locally on RAM — hosted CI is the judge). Hosted CI 4/4 required
pre-merge via PR #27.
