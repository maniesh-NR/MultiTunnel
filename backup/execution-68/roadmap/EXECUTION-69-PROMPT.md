# Execution 69 — Bounded Reliability Batch and S7 Native REALITY Design Gate

## Mission
Execute the highest-ranked bounded reliability items from the E67/E68
backlog ranking, then produce a go/no-go design package for a bounded
native REALITY component (S7 design stage only). No release publication.

## Authorization settings (owner to confirm in the E69 prompt)
- RELIABILITY_IMPLEMENTATION_AUTHORIZATION = YES (scoped items below only)
- S7_DESIGN_SPIKE_AUTHORIZATION = YES (design + throwaway interop spike only;
  NO production Native REALITY implementation)
- WIRE_PROTOCOL_CHANGE_AUTHORIZATION = NO
- PRODUCTION_DEADLINE_CHANGE_AUTHORIZATION = NO
- VERSION_UPDATE_AUTHORIZATION = NO
- RELEASE_AUTHORIZATION = NO
- BRANCH_PROTECTION_MODIFICATION_AUTHORIZATION = NO

## Baseline
- main f3e4f6f6b531b74bb390da694f71eaccd11d6820 (E68 hardening merged; tree
  c791b40fc6bf7339c3c0ed4e47c823c2b9044606). v0.20.0 tag/release immutable.
- Protection: 4 required CI contexts (strict), 0 required approvals (D39),
  admins enforced. S26/S29 CLOSED. Stash 138433ec... untouched.
- Evidence: E67 checkpoint (7A1334C4...), E68 checkpoint (root manifest in
  its 05-receipt.txt), backup branches backup/execution-67 and
  backup/execution-68 (readback-verified).

## Scope A — Engine log rotation (bounded)
- Problem (E68 Track D evidence): engine logs are append-only
  (crates/mt-engine engine.rs ~L980); the 7-day sweep cannot touch active
  files, so logs grow unbounded.
- Implement spawn-time rotation: cap active engine log file size/count at
  engine (re)spawn, preserving current-file diagnostics for support.
- Deterministic tests via existing engine test seams; no log-content
  format break for support tooling; no new dependencies.
- Acceptance: rotation triggers at the configured bound in test;
  engine still starts and pipes correctly after rotation; fmt/clippy/test
  green; independent review.

## Scope B — Listener max_conns (bounded)
- Problem: public listener accept loop spawns unbounded per-connection
  tasks (crates/mt-net server.rs ~L777); no settings field exists.
- Add a bounded concurrency limit (configurable with a safe default,
  enforced at accept time; excess connections rejected/closed promptly
  without task spawn). Preserve existing per-connection handling.
- Tests: limit enforcement under load (deterministic gated peer),
  default preserves current behavior for normal loads, metrics/log line
  on rejection without secrets.
- Acceptance: deterministic regression + full mt-net/mt-bond gates green.

## Scope C — S7 design gate (no production implementation)
Deliverables (documents + optional throwaway spike outside crates/):
1. License correction record: Xray-core is MPL-2.0 (THIRD_PARTY_NOTICES);
   ROADMAP/README MIT/Apache statements corrected via the docs commit.
   Clean-room provenance plan (no code copying from Xray without MPL
   compliance review).
2. Interop plan: test matrix against stock Xray server (unpinned upstream
   versions), REALITY auth handshake (x25519 session_id), xtls-rprx-vision
   flow, fallback to ManagedEngine on any mismatch.
3. Perf baseline: measure current Go Xray vision throughput/latency on a
   loopback bench; define go/no-go thresholds for a Rust component.
4. Threat model + crypto review requirements (hand-rolled TLS 1.3 /
   Chrome ClientHello fingerprint risks, fuzzing plan).
5. Spike report (optional, time-boxed): capability probe only - no
   production Outbound wiring.
6. Go/no-go recommendation with cost estimate for complete native core
   vs bounded component vs stay on engine.

## Validation
- cargo fmt --check; git diff --check; clippy -D warnings;
  cargo test --workspace (expect 627 + new); cargo build --release;
  GUI/CLI smoke; hosted CI 4/4 on the PR; independent review GO.
- One scoped PR for A+B (docs/license correction may ride along);
  spike artifacts stay out of production crates.

## Boundaries
No S7 production implementation; no wire/deadline changes; no version
bump; no tag/release; no protection changes; PR #19 remains preserved
unmerged (re-port ci-trace only if the wedge recurs on current main).
