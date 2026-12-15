# E76 Milestone 09 — Incident A/B/C fixes + tests, evidence found, C/D/§9/§10 disposition

Date: 2026-12-15. Branch: `fix/e76-incident-ab` (commits 38e2783, 8fa04fc).
PR: #36 (open, base `main` @ f7a5625, head @ 8fa04fc).
Status: code fixes complete + verified; runtime remediation + campaign 8 /
M5 / M7 / live checks BLOCKED (VM unreachable — see "Blocked").

> Sanitized: no server addresses, credentials, or cookies. Raw logs stay
> local-only (`00-evidence/raw` in the E76 checkpoint, never pushed).

## Incidents A/B/C — fixes (all unit-tested)

- **A — APIPA bind source** (`crates/mt-platform/src/adapters.rs`,
  `src/real_service.rs` `resolve_bonded`): `NetAdapter::bind_ip` prefers the
  first non-APIPA IPv4; APIPA-only adapters are skipped at bind time (never
  silently unpinned; a mid-session APIPA return does not unpin); valid
  private IPv4 is kept. Root cause: `ipv4.first()` could yield 169.254.x.x
  on DHCP failure → Xray bind "not valid in its context" while other
  adapters stayed live.
- **B — degraded per-link connect** (`src/real_service.rs`): `connect_flow`
  probes EVERY link concurrently (bounded budget) BEFORE binding the local
  listeners, then a pure `plan_links` planner chooses: stream bond when
  available/usable, else per-connection over the healthy subset (degraded),
  failing only when ALL are unhealthy — before any listener is bound (the
  Incident C partial-init rollback). The old `links.first()`-only abort is
  gone. `test_latency` still probes the top-priority link by design (a
  diagnostic, not the connect path).
- **C — port conflicts / single instance** (`src/single_instance.rs` new,
  `crates/mt-net/src/server.rs`, hooks in `src/main.rs` / `src/bin/tray.rs`):
  lock-file single-instance guard (create_new + PID; Windows `OpenProcess` /
  Linux `/proc` liveness; automatic stale reclaim) on all in-process entry
  points — a second instance refuses to start with a clear message and never
  kills another process. Address-in-use bind failures surface the port + a
  best-effort read-only owner PID (Windows `netstat`) and state the holder is
  NOT terminated. Partial init releases the first-bound listener on a
  second-bind failure (tested). Engine rollback on a failed connect relies
  on the documented `ManagedEngine` kill-on-drop (the attempt's link handles
  drop) — no change needed.

## Tests / regression / gates (all green)

- `cargo test --lib`: 199/199 (incl. 2 new plan_links + 2 new incident_b +
  2 new single_instance). `cargo test -p mt-net`: 69/69 (incl. 2 new Incident
  C: bind-conflict names port + owner without terminating; partial-init
  releases the first listener). main bin 8/8, e2e 2/2, doc-tests 0.
- `cargo clippy --all-targets -- -D warnings`: clean (root + mt-net).
- `cargo fmt --check`: clean. Windows release build: OK.
- New tests: `plan_links_stream_prefers_bond`, `plan_links_per_connection_mode`,
  `incident_b_degraded_connect_one_dead_link_per_connection`,
  `incident_b_all_dead_links_fail_without_listeners`,
  `single_instance::second_acquire_conflicts_and_release_clears`,
  `single_instance::stale_lock_is_reclaimed`,
  `bind_conflict_names_port_and_owner_without_terminating`,
  `partial_init_releases_first_listener_on_second_bind_failure`.

## Evidence found (13 supplied logs) + counts

The 13 supplied diagnostic/Xray logs were located on disk
(`AppData\Roaming\MultiTunnel\logs`), preserved immutably with SHA256 in the
checkpoint (local-only), and analyzed. Reconciled sanitized counts:
~17,245 TCP records total (~17,233 engine-only; the 77/17,233 in the brief
are raw counts — intentional vs auto-recovery restarts not separated here),
5 REALITY "received real certificate" warnings, 40×10048/address-in-use,
6 APIPA bind failures, ~77 spawn markers, 3 aborted first-link probes, and a
measured **+6h30m** header-vs-embedded-Xray offset (both preserved; no silent
tz assumption). Full analysis: checkpoint `01-incident-evidence/`.

## Incident D / §9 / §10 disposition (sanitized)

- **D (REALITY):** the 5 warnings are on a single connection ID within ~8s
  (embedded time). The warning alone does not prove MITM (could be a
  redirect/legit cert change). No auth weakening, cert-validation disabling,
  or secret rotation performed. Hypothesis to verify when the VM is reachable
  (compare the presented cert chain to the expected REALITY pubkey/SNI).
- **§9:** the connect now classifies per link and fails only when all are
  unhealthy with a specific message ("all N links failed the connectivity
  probe (link i: …)"); bond-unavailable shows merge-server guidance only
  when that is the actual cause. Local SOCKS acceptance vs remote
  connectivity is distinguished (engine-level per-link probe before bind).
- **§10:** both timestamp sources preserved; the +6h30m offset is measured
  and documented, not assumed.

## Blocked (VM unreachable — SSH CONNECTION TIMEOUT, no TCP accept; gcloud
compute API SERVICE_DISABLED)

Runtime root-cause confirmation/remediation, campaign 8, M5 gateway deploy,
M7 live security acceptance, live companion/plugin checks, and prod health
re-verify are all blocked. Not resumed per §12 until VM headroom + tunnel
stability are established. No retry loops (bounded attempts only).

## Integration / boundaries

- PR #36 (open) — expected-head merge after CI 4/4 + independent review.
  PR #19 untouched. No tags/releases moved. No firewall/resize/recreate, no
  production compression changes, no interception/circumvention/public
  proxies. E74/E75 boundaries preserved (main f7a5625, backup f025e65,
  v0.21.0 @ 024ad4c).