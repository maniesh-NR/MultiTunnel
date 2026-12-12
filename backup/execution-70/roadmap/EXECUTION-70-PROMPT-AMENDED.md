# Execution 70 — AMENDED by owner requirements (2026-12-13)

Owner amendment (received after E69 close) supersedes the lead-authored
S7-spike framing of E70 in `backup/execution-69/roadmap/EXECUTION-70-PROMPT.md`:
Execution 70 is the **compression feasibility study** with comprehensive
user-control design requirements. Production compression implementation
remains UNAUTHORIZED during E70. All existing E70 security, performance,
compatibility, preservation, PR-integration and backup safeguards are
retained. The S7 bounded spike is DEFERRED (not cancelled) to a
subsequent separately-authorized execution; this disposition is recorded
in the E70 feasibility report.

## Authorization settings (E70 as amended)
- COMPRESSION_FEASIBILITY_AUTHORIZATION = YES (study, benchmarks,
  interface/config/telemetry design, experimental harness OUTSIDE
  production crates)
- COMPRESSION_PRODUCTION_IMPLEMENTATION_AUTHORIZATION = NO
- S7_SPIKE_AUTHORIZATION = DEFERRED by this amendment (separate later gate)
- WIRE_PROTOCOL_CHANGE_AUTHORIZATION = NO (production framing unchanged)
- PRODUCTION_DEADLINE_CHANGE_AUTHORIZATION = NO
- VERSION_UPDATE_AUTHORIZATION = NO
- RELEASE_AUTHORIZATION = NO
- BRANCH_PROTECTION_MODIFICATION_AUTHORIZATION = NO
- NEW_PRODUCTION_DEPENDENCIES = NO (scratch benchmark libs in the
  checkpoint only; any production codec dependency needs its own gate)

## Mandatory owner requirements (summary; full text = E70 amendment)
1. Master toggle OFF/ON, default OFF; OFF = fully uncompressed legacy
   behavior, prefs preserved, subordinate controls deactivated;
   requested vs negotiated state distinguished; no mid-session decode
   surprises.
2. Strength modes independent of algorithm selection: Automatic/
   Adaptive (bounded sampling + hysteresis over effectiveness, payload
   size, compressibility, CPU headroom, throughput, savings, latency,
   server caps, approved bounds) and Manual slider 0-100% (Fastest/
   Balanced/Strongest labels, numeric display, nonlinear per-codec
   mapping to benchmark-approved ranges only; lowest manual != OFF).
3. Algorithm selector (dropdown): Automatic, LZ4, LZ4 HC, Zstandard,
   Snappy, DEFLATE, Brotli, LZMA/LZMA2 - candidates only; expose only
   interoperable benchmark-approved codecs in production.
4. Accessible per-algorithm descriptions (potential/speeds/CPU/memory/
   latency/strength range/workloads/limitations/live-traffic
   suitability) + expandable comparison table; qualitative first,
   measured MultiTunnel data when available; never misrepresent
   upstream benchmarks as measured.
5. Four independent auto/manual combinations supported; switching
   granularity decided safely (no unsafe codec switching, no replay
   inconsistency; multi-codec per connection only with unambiguous
   per-block independently-decodable framing).
6. Incompressible bypass in ALL modes (codec+protocol overhead
   accounted; min payload / min net savings / sampling / reevaluation /
   CPU-aware / per-direction) - explicitly NOT side-channel protection.
7. Negotiation: mutual caps only; unsupported => legacy uncompressed,
   honest effective-state reporting, never unsupported compressed
   frames; session trust model (D40) respected.
8. Interface: Settings > Advanced > Tunnel Performance > Tunnel
   Compression (master toggle, mode, selector, description panel,
   comparison table, slider, requested/negotiated states, server
   compat + reconnect indicators, security warning, restore-defaults),
   existing UI conventions, iced-feasible, keyboard operable where
   supported, no unrelated redesign.
9. Telemetry: per-direction original/encoded/metadata/saved/ratio/
   savings %/goodput/physical throughput/algorithm+strength/proc
   times/bypass count/CPU overhead; no replay double-count; logical
   savings != physical capacity claims.
10. Persistence: backward-compatible fields (master, mode, algorithm
    preference + manual algorithm, normalized strength, profile
    scoping decision); existing configs load with compression OFF.
11. Benchmarks: full strength ranges per codec (not defaults only);
    strength->params/ratio/throughputs/CPU/memory/latency/goodput;
    1-2 Mbps slow-link scenarios + faster; encrypted/incompressible
    workloads; non-monotonicity allowed; results select slider
    mappings, candidate codecs, adaptive thresholds.
12. Acceptance evidence in the feasibility report: complete interface
    concept, toggle behavior, independent controls, descriptions +
    comparison content, slider mappings, supported/rejected codecs,
    adaptive policy, negotiation/fallback, persistence, telemetry,
    security disposition, measured strength-range performance,
    final go/no-go. Preserve design + results + experimental source
    in local checkpoint AND GitHub backup; integrate only approved
    documentation via protected PR; no experimental codecs in
    production; no wire/version/release changes.
13. Carry these requirements into every subsequent compression
    execution.

## Baseline
- main ddd2894327a11ecdc9de56328186c1ba8ef60cf3 (E69 merged by PR #24;
  tree 693120ca6c7379ea949cbe41bc17d28d222d8cab). v0.20.0 immutable.
- Protection: 4 required CI contexts strict, 0 approvals (D39),
  admins enforced. S26/S29 CLOSED. Stash 138433ec untouched.
- Evidence: backup/execution-69 + checkpoint-69 (18 records sealed).
- Disk budget: reuse MultiTunnel/target CARGO_INCREMENTAL=0,
  serialize (jobs=2), reclaim rebuildable artifacts only.
