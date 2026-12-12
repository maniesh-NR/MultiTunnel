# Execution 70 — compression security disposition (lead draft)

Status: feasibility-stage security analysis. No production implementation
is authorized by E70. If compression is later authorized, this disposition
becomes binding input to that execution's design gate.

## Where compression would sit

Compression would operate on mt-bond DATA payloads between the client
daemon and the merge server daemon, i.e. inside the REALITY/TLS edge
(the D40 trust model: loopback merge port behind the REALITY edge;
unknown frame kinds rejected at decode). The mt-bond wire does not
change in E70. Any future framing (codec id per block, stored-vs-
compressed flag) is a wire change requiring its own authorization.

## Threat 1 — compression side channel (the material risk)

Compressing before encrypting creates a length oracle when an attacker
can influence part of the compressed plaintext and observe ciphertext
lengths (CRIME/BREACH family). In tunnel terms: a web attacker who can
get chosen content reflected into the victim's tunneled traffic (e.g.
same-session requests carrying secrets) could, over many samples,
infer secret bytes from compressed-length differences.

Dispositions:

- The incompressible-data bypass is NOT a countermeasure to this: it
  only avoids sending a larger representation. It must never be
  presented as side-channel protection (owner requirement, agreed).
- Default OFF (master toggle, owner-mandated) is the primary control:
  users who do not opt in get today's behavior.
- The GUI security warning must say plainly, in user language, that
  compression can leak information about tunneled content to an
  observer who can inject traffic, and recommend leaving it off for
  sensitive browsing. Draft wording lives in INTERFACE-AND-CONFIG.md.
- Optional future countermeasure (research item, NOT E70 scope):
  length padding of encoded blocks to fixed buckets. It reduces the
  oracle's resolution at direct bandwidth cost and interacts with the
  adaptive policy; only revisit if compression ships.
- Per-direction effectiveness counters help detect "compression is
  doing nothing" (encrypted/already-compressed payloads) and the
  adaptive policy should then prefer stored blocks — an efficiency
  property, not a secrecy claim.

## Threat 2 — decompression bombs / memory exhaustion

A peer (or a compromised server, or MITM inside the trust boundary —
see D40) sending crafted compressed blocks must not be able to force
unbounded allocation:

- Decoder output MUST be capped at the protocol's existing maximum
  payload for one DATA block; oversize output = framing error, session
  fails closed. Decompress with an explicit output limit, never
  "decompress until stream end" into an unbounded buffer.
- Per-codec window/dictionary ceilings must be enforced at negotiate
  time (e.g. Zstandard windowLog cap, LZMA2 dictionary cap, Brotli
  window cap) and the decoder must reject streams exceeding them.
  Ceilings are part of the negotiated capability set, not constants
  an attacker can raise.
- Concurrent decompressions bounded by the existing session/carrier
  structure; no new unbounded task spawning per block.

## Threat 3 — CPU exhaustion

Strongest settings collapse throughput (E70 benchmarks: Brotli q11 and
Zstd level 19 are ~100–400x slower than the fastest settings for small
ratio gains). A hostile or merely busy peer could turn compression
into a CPU sink:

- Slider mappings must cap at benchmark-approved parameters well below
  codec extremes (owner requirement); the adaptive policy has hard
  CPU/latency bounds and falls back toward stored/fast settings under
  pressure.
- Compression work happens on the sending side only; receiving-side
  decompression of approved codecs is fast (benchmarks confirm), but
  the output cap above still applies.

## Threat 4 — integrity / correctness under replay and switching

- Each DATA block must be independently decodable (no cross-block
  dictionary state by default), carrying its codec id and stored/
  compressed flag in framing, so replay re-sends the identical encoded
  block. Re-compressing on replay is forbidden (state mismatch risk);
  the decoder treats each block idempotently.
- Codec switching, if ever enabled mid-connection, happens only at
  block boundaries under the per-block codec id — never by mutating a
  negotiated session parameter mid-stream. E70 recommendation: codec
  is negotiated per session; per-block ids exist for stored bypass and
  future-proofing, algorithm changes take effect at session boundary
  or reconnect (see interface design).
- Decompression failure = fatal session error with honest status
  ("compression error, tunnel closed"), never silent delivery of
  partial/garbage bytes as application data.

## Threat 5 — downgrade / confusion

- Negotiation is mutual-capability only: a server without compression
  support means legacy uncompressed operation, reported as such.
  "Requested ON, effective OFF (server unsupported)" must be a
  first-class status (owner requirement).
- Client must never send compressed frames to a peer that did not
  negotiate them; version/capability mismatch fails to plain legacy,
  not to a guess.

## Licensing / dependency posture for a future implementation gate

No new dependencies are authorized in E70. For the future gate, codec
licensing (to be re-verified at that time) is not a blocker for any
candidate: LZ4 (BSD-2-Clause), Zstandard (BSD-3-Clause/GPLv2+ dual —
BSD terms usable), Snappy (BSD-3-Clause), Brotli (MIT), DEFLATE/zlib
(zlib license), LZMA2/liblzma (MIT/public-domain mix). Pure-Rust
implementations exist for LZ4 (lz4_flex), Snappy (snap), DEFLATE
(flate2/miniz_oxide) and Brotli; Zstandard and LZMA2 typically bind
the C libraries. Dependency choice belongs to the implementation
execution; E70 only records that licensing does not pre-select the
winner — benchmarks and the security bounds above do.

## Bottom line

Compression is deployable in principle under: default OFF + explicit
warning, negotiated-only activation, per-block independent framing,
hard decoder output/window caps, benchmark-capped strength ranges,
and honest effective-state reporting. None of these exist today; all
are design requirements carried into any future compression execution
(owner §13 carry-forward). E70 recommends a conditional GO to a
future, separately authorized, limited implementation (see the
feasibility report), not an unconditional one.
