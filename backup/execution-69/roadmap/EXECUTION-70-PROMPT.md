# Execution 70 — S7 Bounded Native REALITY Spike Gate

## Mission
Execute the E69-recommended bounded S7 spike: prove (or refute) that a
narrow native VLESS+REALITY component behind the existing
`LinkFactory` seam can interoperate with a stock, unpinned Xray
server, with ManagedEngine fallback preserved. End with an explicit
go/no-go record. Production stays ManagedEngine throughout. No
release publication.

## Authorization settings (owner to confirm in the E70 prompt)
- S7_SPIKE_AUTHORIZATION = YES (throwaway/feature-gated spike +
  interop harness only; NO production Native REALITY implementation,
  NO default-path wiring)
- RELIABILITY_IMPLEMENTATION_AUTHORIZATION = NO (no new features
  beyond the spike; bug fixes to spike code only)
- WIRE_PROTOCOL_CHANGE_AUTHORIZATION = NO (mt-bond wire unchanged;
  the spike speaks REALITY to the SERVER, not a new client protocol)
- PRODUCTION_DEADLINE_CHANGE_AUTHORIZATION = NO
- VERSION_UPDATE_AUTHORIZATION = NO
- RELEASE_AUTHORIZATION = NO
- BRANCH_PROTECTION_MODIFICATION_AUTHORIZATION = NO
- NEW_DEPENDENCIES = NO by default (any crypto dependency beyond the
  current tree requires explicit owner approval with license note)

## Baseline
- main ddd2894327a11ecdc9de56328186c1ba8ef60cf3 (E69 merged; tree
  693120ca6c7379ea949cbe41bc17d28d222d8cab). v0.20.0 tag/release
  immutable. PR #24 merged; PR #19 preserved unmerged (c103f1d).
- Protection: 4 required CI contexts (strict), 0 required approvals
  (D39), admins enforced. S26/S29 CLOSED. Stash 138433ec untouched.
- Evidence: backup/execution-69 (FINAL-REPORT A-V, licensing
  assessment roadmap/S7-AND-LICENSING.md, D41 erratum in DECISIONS).
- Validation budget: dev-host disk is tight - reuse
  C:\Users\Maniesh\MultiTunnel\target with CARGO_INCREMENTAL=0,
  serialize builds (CARGO_BUILD_JOBS=2), clean rebuildable artifacts
  only; never delete sources. Expect hosted Ubuntu CI as the
  full-suite gate if local disk blocks the workspace run.

## Licensing constraints (from D41 - binding)
- Xray-core is MPL-2.0. The spike must be black-box/clean-room: no
  Xray source copied or translated line-by-line. Keep a provenance
  log (what was read: protocol behavior, our own generated configs,
  Xray's public docs/wire behavior; what was written independently).
- No MPL code linked into any binary without a separate reviewed
  decision + notice. Downloads remain latest-release, not
  digest-verified (existing locator behavior; do not "fix" silently).

## Scope A — Interop spike (throwaway or off-by-default)
1. Capability probe: native component performs VLESS+REALITY
   handshake (hand-rolled TLS 1.3 + Chrome ClientHello fingerprint +
   x25519 session_id auth per the E69 assessment) against a STOCK
   Xray server (latest upstream, unpinned, set up via existing
   server scripts in a scratch env), then passes payload bytes
   (echo round-trip) through xtls-rprx-vision.
2. Honest-failure matrix: wrong pbk, wrong/expired sid, truncated
   handshake, non-REALITY server - each must fail cleanly and never
   report "connected to dest".
3. Fallback proof: with the spike registered behind LinkFactory
   (feature-gated or test-only), any mismatch falls back to
   ManagedEngine and the existing transport suite stays green.
4. Where it lives: spike crate/harness OUTSIDE production crates/
   path by default (e.g. tests/ or an examples/ harness), or behind
   an off-by-default cargo feature with zero default-path change.
   No production Outbound wiring without a follow-up authorization.

## Scope B — Perf baseline and go/no-go thresholds
1. Loopback bench: current Go Xray vision throughput/latency vs the
   spike on identical hardware (record machine, server version).
2. Pre-register thresholds BEFORE measuring (e.g. spike within 20%
   of Go Xray throughput on loopback bulk transfer; handshake
   latency budget) - no post-hoc threshold shopping.
3. Security review checklist: hand-rolled TLS 1.3 / REALITY auth
   risks, constant-time requirements, fuzzing plan for the parser
   surface, external crypto review as a hard gate before any
   production consideration.

## Scope C — Decision record
1. Spike report: interop matrix results, perf numbers vs thresholds,
   provenance log, defect list.
2. Explicit GO/NO-GO for (a) bounded component continued behind
   LinkFactory, (b) complete native core, (c) stay on ManagedEngine.
   Cost/risk estimate per option. NO-GO is a successful outcome if
   the evidence says so.
3. Record the decision in DECISIONS.md + ROADMAP S7 + LEDGER;
   update the ranked backlog accordingly.

## Validation
- cargo fmt --check; git diff --check; clippy -D warnings;
  cargo test --workspace (expect 641 + spike tests, or hosted-only
  with disk note); cargo build --release; GUI/CLI smoke unchanged;
  hosted CI 4/4 if a PR is opened; independent review required.
- Spike artifacts must not change default-path behavior: prove with
  the existing suite green on the same tree.

## Boundaries
No production Native REALITY implementation; no default-path wiring;
no wire/deadline changes; no version bump; no tag/release; no
protection changes; PR #19 remains preserved unmerged; stash
untouched; no sudo/firewall changes on the dev host; server-side
test rigs live in scratch environments only.
