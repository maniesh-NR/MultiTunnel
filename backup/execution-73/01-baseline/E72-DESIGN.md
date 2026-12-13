# E72 lead design synthesis (from Tracks A/B/D + E70/E71 evidence)

Status: adopted by lead 2026-12-13. Governs implementation until the
independent review (Track E) or a gate failure revises it.

## Wire (Track B, frozen-header compatible)
- NO new Kind, NO VERSION bump, NO header change (legacy carrier death
  otherwise: frame.rs decode strictness).
- Capability exchange: trailing bytes >=16 on existing PING/PONG payloads
  (S14 precedent). Ext = "MTC1"|tag|ver|body. OFFER in client verify +
  sweeper pings while Pending; ACCEPT/DECLINE only as modified PONG echo
  from server. Bytes 8..16 remain valid inbound_bps always.
- DATA payloads in negotiated sessions: [codec_id u8][block], 0=stored,
  1=zstd, 2=lz4. Direction codec None => raw payload, no discriminator
  (byte-identical legacy). Negotiated logical chunk cap = MAX_PAYLOAD-1.
- OPEN trailing bind tag "MTB1"|codec_id|level (legacy decode_target
  ignores trailing). Mismatch vs session snapshot => startup error.
- Bond-state on Endpoint (Mutex): NotOffered/Pending/Negotiated/
  Unsupported(reason). Immutable per-session snapshot at creation is the
  ONLY encode/decode branch source. First-wins install; server installs
  before answering, client installs before verified.store.

## Codecs (Track A gate)
- zstd =0.13.6, default-features=false, features=["arrays"] (legacy
  decode frames OFF). Level clamp 1..=10 at encode (defense in depth).
  Decode: window_log_max(15) (32 KiB) before decode, output cap hard.
- lz4 =1.28.1 (lz4-sys vendored C 1.10.0, static). Frame format, builder
  defaults (checksums ON). Levels: 0-1 fast, 2-12 HC (C-verified);
  operating clamp 0..=9. Provisional slider ladder until Track C bench:
  0-24->1, 25-44->2, 45-64->4, 65-84->7, 85-100->9.
- zstd slider ladder (E71): 0-24->1, 25-44->3, 45-64->7, 65-100->10.
- LZ4 decode bounded: magic/FLG/BD pre-check (BD code <=4), content-size
  pre-check if flag set, take(cap+1), finish() + full-consumption check.
- release.yml aarch64 leg MUST gain CC_/AR_aarch64_unknown_linux_gnu in
  the same change (else gcc-cross daemon breaks). THIRD_PARTY_NOTICES
  regen + manual BSD-2 note for vendored liblz4 C.

## Negotiation semantics
- ClientRequest {enabled, pref(auto/zstd/lz4), adaptive|manual, slider}.
  OFF => NotOffered, byte-identical legacy (8B verify ping etc.).
- ServerCaps {zstd,lz4} from daemon --compression {off|auto|zstd|lz4}
  (+env fallback MT_COMPRESSION). Server permission REQUIRED (Q7):
  disabled => DECLINE(1). No common codec => DECLINE(2). Bad ext version
  => DECLINE(3) path (parser returns None -> legacy; decline only when
  magic matches but ver unsupported, handled in server handler).
- Codec choice: explicit pref must intersect; auto prefers zstd.
  Both directions same codec v1 (per-direction fields reserved).
- Levels: manual => mapped level (max=init). Adaptive => max = envelope
  ceiling (zstd<=10 by link-rate estimate from offer rate field; lz4 9),
  init zstd 3 / lz4 2, sender-local AdaptiveState adjusts per block
  (EWMA encode latency: >500us step down / stored-only at floor;
  <200us sustained +32 blocks step up; recovery from stored-only).
  Manual mode never adapts. stored_only binds at encode.
- Client validates ACCEPT strictly (codec in offered caps & pref,
  level<=offered ceiling & absolute cap) else ignores ext (legacy).

## Transport integration (Track B §3, mandatory points)
- Encode exactly once at admission, Ready poll only, no locks held,
  before admit_seq (accept_with_slot/accept_parked/send_data+tracked).
  Encode error => stored fallback block, never fail the write.
  Return count = ORIGINAL bytes accepted (16383 negotiated clamp in
  poll_write + send_data split).
- Replay map stores encoded frame bytes unchanged (zero-change path).
- Decode post-insert/pre-ACK under reorder guard; failure =>
  handoff_failed + closed=true under guard (existing machinery:
  finish_close Error, no false ACK, no false clean half-close).
- Backlog charges DECODED length at delivery (fix underflow).
  Reorder/carrier accounting stays on encoded/physical bytes.
- Effective chunk max per session snapshot.

## Security policy (Q7/E70 disposition, binding)
- Default OFF both ends. Client opt-in AND server operator permission
  (--compression) both required to negotiate. Unsupported/policy/
  pending all degrade to honest legacy stored, never error.
- Bypass is NOT side-channel protection (copy in GUI). No dictionaries/
  history; per-block independent; negotiation-gated decode; hard caps.
- Eligible workload = both operators explicitly opt in for their own
  tunnel ("trusted workloads"); no traffic classification attempted.

## Settings/GUI/telemetry (Track D)
- 4 additive SettingsView serde-default fields (enabled=false,
  mode=automatic, algorithm=automatic, strength=50), validated in
  service; no schema bump (export/import auto-portable).
- Q2: persist w/o auto-reconnect; pending indicator (requested !=
  negotiated) + Reconnect now (new service reconnect()); master OFF
  toggle = immediate safe disable via explained reconnect; effective
  state always from snapshot (never fake OFF).
- Telemetry: additive CompressionStatus on StatusSnapshot (1s poll);
  counters client-Endpoint-local v1 (daemon has no query surface);
  count once at admission/decode-delivery; replay never recounts.
- Per-connection mode: unsupported/inactive honest reporting.

## Validation gates before merge (§§25-31)
Decoder deterministic tests + bounded seeded mutation fuzz campaign
(honest harness labeling; no libFuzzer claim), in-situ matrix T1-T14
mapped to existing harnesses, production-path benchmarks (Track C),
independent review of final diff, hosted CI 4/4, expected-head merge.
LZ4 deferral path: if bench/gate fails, ship zstd-only with LZ4
selector hidden (config/protocol extension preserved).
