# S7 Feasibility and Residual-Backlog Ranking — Execution 68 (Track C+D)

Read-only assessment. No repository files edited, no builds run, no remote writes
(except this report). Local checkout `C:\Users\Maniesh\MultiTunnel` @ `35e42d3`
(`feat/ui-foundation-phase`, clean tree), matching the E67 checkpoint's local
reference. Part 1 reuses the E67 full review
(`multitunnel-checkpoint-67-release-pr-backup\02-pr-review\PR-INVENTORY-AND-REVIEW.md`)
and only records deltas.

## Part 1 — PR recheck (GitHub MCP `list_pull_requests` + `pull_request_read get`)

**The open set is unchanged since E67: exactly one open PR, #19.** No new or
changed PRs.

| Field | Value (E68 query) | vs E67 |
|---|---|---|
| Number / title | #19 "S28: CI wedge observability — trace registry, env-gated subscriber, independent diag-trace job" | unchanged |
| State / draft / merged | `open` / `true` / `false` | unchanged |
| Head | `vibe/s28-ci-wedge-observability` @ `c103f1d7be32570d26c1462a10f915de9a8069ea` | unchanged |
| Base | `main` @ `3ff9eb33cb38195ddb8b4eb978e5871c7494870c` | unchanged |
| Size | +1149 / −21, 11 files, 3 commits | unchanged |
| Created / updated | 2026-12-05T17:23:36Z / **2026-12-05T17:42:00Z** | unchanged (no activity since E67) |
| URL | https://github.com/maniesh-NR/MultiTunnel/pull/19 | unchanged |
| Mergeable state | `unknown` at query time | E67 recorded `dirty`; GitHub computes this transiently — with `updated_at` identical this is **not** a PR change |

E67 classification stands and is not repeated here: **#19 = DIAGNOSTIC** (draft,
stale vs post-#20/#21 main, do not merge as-is; salvage Wedge A/B analysis, then
close or fresh re-port). Nothing in Part 1 changes that disposition.

## Load-bearing discrepancy found during inspection (affects Part 2)

The three in-repo statements of the Xray-core license disagree:

- `harness/ROADMAP.md:293` (S7 brief): "ported from the **MIT-licensed** xray-core reference"
- `README.md:795`: "Xray-core (**Apache-2.0**)"
- `THIRD_PARTY_NOTICES.md:298`: Xray-core license = **MPL-2.0** (matches upstream XTLS/Xray-core)

`THIRD_PARTY_NOTICES.md:301-310` is the operative one today: Xray is downloaded
at user request, not redistributed, so MPL-2.0 imposes no obligations on this
project's own distribution *as a separate process*. A native port changes that
posture entirely (copied/translated code = MPL-covered files). **No S7 design
may proceed on the ROADMAP's "MIT reference" premise.** Correcting
ROADMAP/README wording is a prerequisite doc fix in any S7 stage.

---

## Part 2 — S7 native REALITY core: feasibility

### Original purpose / user benefit (as recorded)

`harness/ROADMAP.md:289-294`: "Pure-Rust VLESS+REALITY+vision client (hand-rolled
TLS 1.3 with Chrome ClientHello fingerprint + x25519 session_id auth …) to retire
the managed engine for good. Design notes at stage open." Parked since.

User-facing benefit if it worked: eliminate the self-provisioned external
`xray` binary (download/cache/verify per arch), one child process + loopback
SOCKS hop per linked adapter, respawn/bind-blackhole failure classes, and
unpinned-"latest" engine drift — i.e. deliver the "single Rust binary" the
project describes itself as (`Cargo.toml:9`, `PROJECT_MEMORY.md:24-29`).
No current top-backlog item is engine-caused (the top item is the mt-bond CI
wedge, E67/PR #19), so this benefit is strategic, not a painkiller.

### Current engine dependence (verified in code)

- **Single seam.** Production links are built only by `EngineLinkFactory`
  (`src/real_service.rs:353-432`): one `ManagedEngine` per profile/adapter,
  injected as `mt_net::Outbound`. `temp_link_for` (temp probe/speed/exit-IP
  tunnels) reuses the same factory (`src/real_service.rs:2391,2470,2621,2938`).
- **Exact supported subset.** `endpoint_from_profile`
  (`src/real_service.rs:438-489`) + `ENGINE_FLOW` (`:159`) accept only
  VLESS × REALITY × TCP with flow absent or `xtls-rprx-vision`. Everything else
  (vmess/ss/trojan, TLS/none security, ws/grpc/httpupgrade — all parseable by
  mt-links, `crates/mt-links/src/lib.rs:167-194`) is rejected before any engine
  exists. The engine therefore does **not** implement the profile model; it
  implements this one shape.
- **Config generation is the whole protocol surface today.**
  `generate_config` (`crates/mt-engine/src/lib.rs:121-184`) emits: loopback
  noauth TCP-only SOCKS inbound; one VLESS outbound, `flow=xtls-rprx-vision`
  hardcoded (`:143`, endpoint struct has no flow field, `:33-36`), `network=tcp`,
  `security=reality` with `serverName/fingerprint/publicKey/shortId/spiderX`
  (`:148-158`), `mux.enabled=false` (contract: mux would defeat bonding,
  `:159-162`), optional `sendThrough` adapter pin (`:164-166`), loglevel.
  No freedom/blackhole outbounds, no routing — mt-net decides.
- **Lifecycle.** `ManagedEngine` (`crates/mt-engine/src/engine.rs`): lazy spawn
  `xray run -c <config>` (`:8-9`), free-port bind-then-drop with one retry
  (`:34-40`), 0600 tmp+rename config embedding the UUID (`:26-30`), piped
  stdout/stderr to `log_dir/<stem>.log` + tracing (`:53-59`), kill-on-drop via
  Windows Job Object (`:60-64`), waiter-thread death detection, respawn
  backoff 1s→30s budget 5 then permanently DEGRADED (`:41-52`),
  `ensure_alive/spawn_cycle/spawn_once` (`:322,:511,:570`), honest payload
  probe (`:1127-1189`, S24: handshake-only success lies), S24 stale-bind
  self-heal via `SendThroughSource` re-resolved at every spawn (`:69-78`,
  `crates/mt-engine/src/lib.rs:97-115`), FNV-hashed config/log stems
  (`engine.rs:1008-1057`, S21 H2).
- **Binary supply.** `mt-platform` `EngineLocator`
  (`crates/mt-platform/src/engine.rs:1-18,222-307`): env override → exe-dir →
  SHA256SUMS-verified cache → optional embedded zip (`embedded` feature) →
  download of the **latest** Xray release zip (`Xray-windows-64.zip` /
  `Xray-linux-x86_64.zip`, `crates/mt-platform/src/update.rs:66-74`), zip-9
  extraction behind an allowlist. Server side likewise installs latest,
  never pinned (`server/setup-xray-reality.sh:5-6`).
- **Dependencies today.** No direct crypto/TLS dependency in `mt-engine`,
  `mt-bond`, or `mt-net` (their `Cargo.toml`s: tokio/serde/tracing/anyhow/
  socket2 only). `ring`, `rustls 0.23`, `sha2`, `chacha20` exist in
  `Cargo.lock` transitively via reqwest (mt-links `fetch`, mt-platform `net`)
  — usable primitives, but nothing in the data plane depends on them directly.
  Workspace MSRV is pinned high (`rust-version = "1.97"`, root `Cargo.toml:11-13`).

### What a native core actually has to implement

For the bounded subset above, a native `Outbound` must provide, per carrier:

1. **Per-adapter bound TCP connect** to `address:port` from the adapter's
   current IPv4 (today: Xray `sendThrough` + S24 re-resolution; tokio needs a
   bound std socket (`socket2`, already a direct dep of mt-bond) — IPv4-only
   semantics must be matched or explicitly widened).
2. **TLS 1.3 client handshake in REALITY mode**: Chrome-fingerprint
   ClientHello serialization (cipher/extension order, GREASE, key-share
   `x25519`, SNI = profile `sni`, ALPN), ephemeral X25519, and the REALITY
   **session_id authentication embedding** (auth material encrypted to the
   server public key `pbk`, carrying the `sid` short-id check and timestamp,
   `spider_x` behavior) — i.e. *not* standard rustls verification: the point
   of REALITY is borrowing the dest site's certificate
   (`server/setup-xray-reality.sh:16-18,27-29`).
3. **Server flight handling**: parse ServerHello/certificate/CertificateVerify/
   Finished, derive handshake + application keys (HKDF-SHA256, AEAD record
   layer), tolerate the dest-borrowed cert chain without PKI verification
   while still completing transcript hashes correctly.
4. **VLESS client encoding**: version/UUID/addon (flow `xtls-rprx-vision`,
   target address/port, TCP command), then application data under TLS.
5. **Vision flow behavior**: padding policy and TLS-in-TLS direct-splice/copy
   semantics Go Xray implements; a naive "encrypt everything forever" variant
   interoperates differently (perf/observability) and must be a conscious,
   measured choice, not an accident.
6. **`Outbound` contract parity**: `connect` + an S24-honest `probe`
   (payload bytes through the tunnel, not handshake success), cancellation
   safety, bounded buffering/backpressure, TCP_NODELAY, EOF/half-close mapping
   (mt-bond CLOSE semantics depend on carrier EOF fidelity — the S26 transport
   invariants), and D9 secret hygiene (no UUID/pbk/session-key logging;
   length-only errors).

### Compatibility requirements

- Must interoperate with **stock Xray server** (the installer tracks latest;
  users' VMs run assorted versions), borrowing a **real** dest site's cert —
  the existing gated rig documents that a synthetic `openssl s_server` dest
  silently breaks every REALITY handshake (`tests/e2e_real_xray.rs:24-29`),
  so interop evidence needs a real dest and ≥2 pinned server versions.
- Profile inputs are exactly the `VlessRealityEndpoint` fields
  (`crates/mt-engine/src/lib.rs:55-64`): `address, port, uuid, sni, public_key
  (43-char b64url), short_id (≤16 hex), fingerprint, spider_x`. Any deviation
  (non-chrome fingerprint, non-`/` spiderX if unsupported, non-vision flow)
  must fall back to ManagedEngine, not fail.
- Wire behavior is otherwise invisible to mt-bond: carriers are byte streams
  (`crates/mt-bond/src/frame.rs`, D17 framing). Stream-bonding and
  per-connection modes both ride `Outbound`, so a native impl behind the
  existing `LinkFactory` seam needs **no VM/daemon coordination** (unlike the
  MAX_PAYLOAD item in Part 3).

### Crypto/security review needs (gating, not optional)

- Audited primitives only (e.g. `ring` already in-lock, or RustCrypto
  `x25519-dalek`/`aes-gcm`/`hkdf`): never hand-rolled field arithmetic.
  Constant-time short-id/session comparisons; ephemeral + session keys
  zeroized (`zeroize` already transitive in lockfile); no secrets in logs
  (existing D9 tests are the pattern).
- Threat-model items a reviewer must sign: auth-bypass confusion (an
  unauthenticated handshake must fail the tunnel honestly, exactly as Xray's
  fallback-to-dest behaves — never silently "connect" to the dest),
  fingerprint/deviation detectability (REALITY's purpose is anti-probing;
  a wrong ClientHello is a security regression, not a cosmetic bug),
  timestamp/replay window in the session_id auth, downgrade/cipher-suite
  acceptance, and parser fuzzing (ServerHello/record parsing is untrusted
  input from the network).
- External/crypto review before any default-on switch; MSRV-1.97 dep audit
  for chosen crates; CVE watch pinned in `Cargo.lock`.

### Licensing

Per the discrepancy above: upstream Xray-core is **MPL-2.0**. Consequences:
(1) *Porting/translating* Xray code creates MPL-covered files whose source
must be made available — incompatible with the project's notices stance
("No GPL/AGPL/MPL component is linked into any binary",
`THIRD_PARTY_NOTICES.md:16-17`) unless isolated and accepted deliberately.
(2) A **clean-room** implementation from protocol behavior + interop tests
(no code copying) avoids MPL coverage but needs provenance discipline and a
recorded decision. (3) Using a permissively-licensed TLS stack as a library
dependency is fine either way. The ROADMAP S7 text must be corrected
(MIT → MPL-2.0) before design work; README:795 (Apache-2.0) likewise.

### Cross-platform

Native pure-Rust removes per-arch engine assets (`Xray-windows-64.zip` etc.),
the download/extract/verify pipeline, and child-process management — a real
portability win (Windows primary; Linux is dev-rig/daemon territory for the
client). Costs: source-bind connect differs per OS (manageable via socket2),
and the legacy v0.2 CLI path (`src/xrayconf.rs` + `src/supervisor.rs` +
`src/core_proc.rs`) is a *second* engine user S7's "retire for good" would
also have to address — a scope question the design stage must answer
(delete legacy path, or keep it on ManagedEngine indefinitely).

### Migration / fallback

Trivially reversible because specs derive from `Profile` and the seam is
`LinkFactory::build -> Vec<Arc<dyn Outbound>>`: capability-gate per profile
(exact engine-supported subset + supported fingerprint/spiderX) → native;
anything else → ManagedEngine; plus a settings kill-switch and bounded
auto-fallback on native handshake-failure classes (no flap loops). No data
migration, no server change, no daemon coordination.

### Perf validation (must precede any default-on)

Baseline vs native on the gated rig (`tests/e2e_real_xray.rs`, `MT_E2E_XRAY=1`):
single-carrier throughput, CPU per delivered bit, handshake latency,
small-request latency through bond, memory per carrier (vs per-link Xray
process). Go Xray's vision direct path is highly optimized; a correct-but-naive
record layer can plausibly be *slower* — the design stage must set numeric
gates (proposal: ≥ engine throughput −5%, CPU/bit no worse) and treat a miss
as "park again", not as a tuning footnote.

### Transport-correctness effects

Bond framing/order/ACK/CLOSE machinery (S26 invariants) is untouched *above*
the carrier. The risks concentrate at the new carrier's edges: EOF/half-close
fidelity (TLS `close_notify` vs TCP FIN mapping into VLESS/vision stream end),
cancellation of a half-open handshake inside `probe`, and backpressure
propagation (a slow TLS record writer must not become an unbounded buffer —
the D.7 parked-cap lesson). These are testable with the existing mt-bond
integration suite run over native carriers.

### Recommendation: **bounded native component** (design/spike stage only)

Complete native core: **rejected for now** — it is not one component but a
TLS stack plus unbounded protocol surface (all transports/security layers the
parser accepts but the engine rejects), against an unpinned, moving server
target, with MPL provenance unresolved. Indefinite park: **rejected as the
whole answer** only because a cheap design stage can settle licensing,
capability gating, crate choice, and bench gates. Continue-engine:
**yes for production** until/unless a bounded component passes the gates below.

Reasons, condensed: (1) the production subset is already exactly bounded —
VLESS×REALITY×TCP×vision — so a native `Outbound` behind `LinkFactory` is a
contained spike with engine fallback, not a big-bang replacement; (2) the
risk is concentrated in hand-rolled REALITY/TLS auth, which needs design +
external review + interop/bench evidence before code, let alone default-on;
(3) licensing must be corrected and clean-room provenance established first;
(4) user benefit is real but unmeasured (perf could regress vs Go vision),
and no current top backlog is engine-caused.

#### Design-stage (D0) scope — no implementation

1. Correct license statements (ROADMAP S7, README attribution) with a recorded
   clean-room-vs-MPL decision in `harness/memory/DECISIONS.md`.
2. Behavior spec from observation/interop (no Xray code copying): ClientHello
   shape, session_id auth construction, server-flight acceptance, vision
   padding/splice expectations, EOF mapping — each pinned to interop tests.
3. Capability matrix: exactly which `VlessRealityEndpoint` values route native
   vs engine (fingerprint/spiderX/flow/shortId bounds), fallback + kill-switch
   design, legacy-CLI-path disposition.
4. Crate selection + MSRV/security audit (ring-direct vs RustCrypto), secret
   lifecycle (zeroization points), fuzz targets list.
5. Bench/interop plan reusing `tests/e2e_real_xray.rs` with pinned server
   versions and a real dest; numeric go/no-go gates.
Non-goals: server-side REALITY, ws/grpc/httpupgrade, vmess/ss/trojan,
non-vision flows, fingerprint families beyond chrome, retiring ManagedEngine.

#### Acceptance criteria for any later implementation stage

- Interop: payload through stock Xray server (latest + one prior pinned
  minor) with real dest, per-connection and stream-bonded; wrong pbk/sid
  fails the probe honestly (never connects to dest as if tunneled).
- Capability/fallback: only engine-convertible profiles route native;
  kill-switch + bounded auto-fallback to ManagedEngine; path taken is logged.
- Adapter binding: carrier egresses from the adapter's *current* IPv4 and
  heals on re-address (S24 parity, verified by bind probe).
- Probe honesty: payload-byte probe semantics ported (no handshake-only ok).
- Transport: mt-bond integration suite green over native carriers; EOF/
  half-close and cancellation tests added.
- Perf: recorded bench vs ManagedEngine meets D0 gates (throughput/CPU/
  latency/memory), on loopback and at least one WAN path.
- Security: D9 no-secret-logging tests, constant-time compares, key
  zeroization, fuzz targets clean, external review signed, notices updated.
- Gates: fmt/clippy (host + windows-gnu) clean, workspace tests green,
  GUI smoke — the standing Verification Contracts
  (`PROJECT_MEMORY.md:438-463`).

---

## Part 3 — Backlog ranking

Scoring: **Benefit** if done well; **Effort** (Low = cheap); **Risk** during/
after change (Low = safe); **Testability** with existing harnesses. Composite
rank weighs all four, evidence first.

| # | Item | Benefit | Effort | Risk | Testability | Current-code evidence |
|---|---|---|---|---|---|---|
| 1 | Engine log rotation (spawn-time) | Med | Low | Low | High | Engine log opened append-only per spawn cycle (`crates/mt-engine/src/engine.rs:980-987`, opened at `:590`); no size cap/rotation anywhere. Partial mitigation exists: 7-day/newest-40 sweep of the whole log dir at service construction (`src/diagnostics.rs:122-158`, `src/real_service.rs:950-970`) — but it keeps newest 40 unconditionally and never touches a live/active file, so an active debug-level engine log grows without bound across respawns/restarts. |
| 2 | Listener `max_conns` | Med | Low | Low–Med | High | `accept_loop` spawns unbounded (`crates/mt-net/src/server.rs:777-805`); only an `active` counter (`:782-791`) and a finished-handle prune at 4096 (`:105,:384-389`) exist. No field in `SettingsView` (`crates/mt-service/src/lib.rs:757`). Threat is local processes generally, LAN peers when allow-LAN binds wide. |
| 3 | Single-instance enforcement | Med–High | Low–Med | Med | Med | No guard exists: no `CreateMutexW`/named-mutex/lockfile in `src/` or `crates/` (grep hits are docs/tests only); parked as H4 in `harness/memory/LEDGER.md:221` ("two app instances race the sysproxy snapshot; needs a CreateMutexW design decision"). `mt-app` entry (`crates/mt-app/src/main.rs:16`) acquires nothing. |
| 4 | Subscription auto-update | **High** | Med–High | Med | High (merge) / Med (sched.) | `parse_subscription`/`fetch_subscription` exist (`crates/mt-links/src/subscription.rs:19,77`) but have **zero callers** in `src/` and `crates/mt-app/src/` (grep: no matches) — manual subscription import is unwired too. No origin/URL field on `Profile` (`crates/mt-links/src/lib.rs:198-210`); frozen store shape (`store.rs:59-63`). Fetch reads unbounded body via `resp.text()` (`subscription.rs:96`, flagged since S6-REV-C) and has no scheme allowlist. Dedupe/upsert merge exists (`store.rs:72-93`). |
| 5 | Cross-process profiles locking | Med–High | Med | Med | Med–Low | In-process only: `Core.store_mtx` (`src/real_service.rs:804`, sites `:1903,:1919,:1934,:2731`) serializes RMW within one process; `load_store`/`save_store` (`:846-871`) do load→mutate→save with atomic rename (`crates/mt-links/src/store.rs:56-68`) — torn-file-safe, **lost-update-unsafe** across GUI+CLI processes. No file-lock dep in any `Cargo.toml` (no fs2/fd-lock; mt-links has no platform deps at all). |
| 6 | UI-25 keyboard operability (no iced migration) | Med | Med–High | Med | High (model) / Med (rig) | Only Escape exists: global key subscription maps Escape→dismiss-one-overlay (`crates/mt-app/src/app.rs:3100-3106`, tests `:5339+`). iced 0.13 has no focus traversal/ring/a11y tree (`crates/mt-app/src/theme.rs:659-662,:700-701`; `PROJECT_MEMORY.md:432-435`); hover-only help is explicitly not keyboard-reachable. ~100 interactive widgets across `screens.rs` (buttons/pick_lists/togglers/checkboxes/text_inputs). |
| 7 | Carrier read batching | Low–Med | Low–Med | Med | Med (correctness) / Low (benefit proof) | `read_frame` = 2× `read_exact` per frame, 24 B header + ≤16 KiB payload (`crates/mt-bond/src/frame.rs:237-254`); reader owns `ReadHalf<ProxyStream>` (`endpoint.rs:1085`) inside a `tokio::select!` shutdown loop (`:1089-1108`). Write side already batches via `write_vectored` (`endpoint.rs:675-692,:1055`). Benefit is syscall coalescing only when frames are already buffered — must be measured, not assumed. |
| 8 | 64 KiB `MAX_PAYLOAD` bump | Low–Med | Low (code) / High (deploy) | **High** | High (local) / Low (fleet) | `MAX_PAYLOAD = 16*1024` (`frame.rs:36-38`, rationale: spread smoothly); both ends enforce it (`frame.rs:227-232`); wire `VERSION=1` (`:33`). Byte caps stay 16 MiB (`endpoint.rs:55,57`) but `PARKED_FRAME_CAP=1024` frames (`:135`) becomes 64 MiB/session at 64 KiB unless retuned (`:1683`). Parked note: needs coordinated mt-merge-server update on the user's VM (`harness/memory/LEDGER.md:221`). |
| 9 | Upstream iced migration | Med (enabler) | **High** | High | Med | Vendored 0.13.0 patches carried via `[patch.crates-io]` (`Cargo.toml:67-80`); iced 0.13 is the terminal 0.13 line for the patched crates; four upstream bugs are patched locally (D21, `PROJECT_MEMORY.md:51-54`). Renderer pick (tiny-skia over wgpu for zig cross-compile) is documented at `crates/mt-app/Cargo.toml:11-18`. Standalone benefit is low; value is as an enabler (a11y tree, renderer). |

### Notes per item (design prerequisites)

1. **Engine log rotation** — Rotate at spawn-cycle boundaries only (the
   `SharedLog` handle is cycle-owned, `engine.rs:590,980-987`): rename
   `<stem>.log` → `<stem>.log.1` (keep N) or truncate past a size cap before
   opening. Never rotate under live pump threads; a failed rotation must fall
   back to append (pumps never panic). Pure temp-file unit tests cover it.
2. **Listener `max_conns`** — `Semaphore` permit (or the existing `active`
   counter with a hard check) acquired in `accept_loop`, RAII-released by the
   task; over-cap connections are closed promptly (fail-open, never queued
   unboundedly). Ship as a constant first; `SettingsView` plumbing (serde
   default, GUI field) is a separable second step. Mind shutdown drain:
   permits must not outlive aborted tasks.
3. **Single-instance** — Decide scope first: mt-app only, or every binary
   sharing `state_dir` (GUI + CLI `connect` + tray)? OS mutex
   (`CreateMutexW`, `Local\` vs `Global\` session semantics) with
   second-instance behavior = activate/focus existing window, not an error
   dialog; Linux fallback via lock file/`flock`. Windows two-process test is
   the honest proof; keep it out of the fast unit suite.
4. **Subscription auto-update** — Prerequisites in order: (a) harden fetch
   (bounded body — stream with cap, https-only or explicit plain-http warning,
   redirect policy; URL never logged, already the rule at
   `subscription.rs:100-108`); (b) schema: subscription origin (URL + group/id)
   on profiles with a versioned migration (D8 discipline; URL is a credential
   at rest — same handling as `profiles.json` 0600); (c) merge semantics:
   upsert by dedupe key (exists), what happens to vanished servers and to an
   *active* profile that disappears (never auto-switch/delete under a live
   session), failure must leave the store untouched (empty parse ≠ empty
   subscription); (d) scheduler on the existing 1 s tick/service layer with
   backoff, manual-refresh button first. Wire manual import as part of the
   same stage — today there is no caller at all.
5. **Cross-process profiles locking** — Hold an OS file lock (mandatory,
   fd-bound: `LockFileEx`/`flock`, released on process death — not a
   lockfile-existence/Renamable scheme) across each load→mutate→save in
   `real_service`, with a consistent lock order vs `store_mtx`. Crates choice
   matters: mt-links is platform-free today, so implement in the `real_service`
   layer or behind a trait with an in-process fake for tests. Also audit the
   legacy `src/profiles.rs` path — a lock on only one writer is no lock.
6. **UI-25 without migration** — What *is* possible on iced 0.13: the app
   already receives every key event globally (`app.rs:3093-3108`), so a
   logical focus model is buildable in app state: Tab/Shift-Tab cycling a
   per-screen action registry, Enter/Space dispatching the same `Message` as
   the click, arrows adjusting the focused pick_list/toggler, Alt+1…n screen
   nav, and a visible focus ring drawn via container border keyed by logical
   focus id; hover-only help becomes plain visible text. What is *not*
   possible: screen-reader semantics (no accessibility tree in 0.13) and true
   widget focus — `text_input` focus is internal/click-driven, so the model
   must define ownership (keys go to a logically-focused text field, never
   stolen as shortcuts; IME composition passes through). Sell it honestly as
   "keyboard operable", scoped first to primary flows (connect toggle, screen
   nav, settings apply, dialogs). Pure focus-model unit tests follow the
   existing Escape-test pattern; XTEST rig drive proves the rest. Full a11y
   (AccessKit tree) belongs to item 9.
7. **Carrier read batching** — Wrap each carrier reader in a `BufReader`
   (sized ≥ several frames) owned by `reader_task`; `read_frame` already
   worked on a borrow, and task-owned buffering also fixes the theoretical
   mid-frame drop on the shutdown `select!` (`endpoint.rs:1089-1108`).
   `read_exact` on a `BufReader` does not wait to fill, so no added latency.
   Gate on a bench: loopback + WAN throughput/CPU before/after; if <~2%
   CPU/syscall win, drop it. Daemon-side reader (`daemon.rs:133` hello path
   and stream reads) should change together or not at all.
8. **64 KiB `MAX_PAYLOAD`** — Do not flip the const. The honest version is a
   protocol `VERSION=2` negotiation: both ends advertise max-payload in the
   HELLO exchange, per-connection value = min(both), old peers keep 16 KiB.
   Retune frame-count caps to byte caps (`PARKED_FRAME_CAP`), re-check
   reorder/backlog asserts (`crates/mt-bond/src/lib.rs:56-59`), and expect
   mixed-version VM daemon + new client to degrade to 16 KiB, not break.
   Benefit case is weak (24 B header on 16 KiB is 0.15%; gain is syscall
   count, same class as item 7) and coarser frames worsen spreading/HoL —
   batching *reads* (item 7) captures most of the win with zero wire risk.
9. **Upstream iced migration** — Only as a deliberate enabler stage (a11y
   tree and/or renderer), and only after verifying upstream actually fixes
   the four D21-patched bugs (damage total-order, clip space, `fill_text`
   bounds, HiDPI transform order) — otherwise the vendor patches get rebased,
   not dropped. Budget for full GUI revalidation (rig at sf=1.0/1.5, per
   Verification Contracts §6) and the wgpu-vs-tiny-skia cross-compile
   question. Ranking it last standalone is not "never": it is the gate for
   UI-25-*full*.

### Suggested sequencing

Quick wins first: **1 → 2 → 3** (each independently shippable, low risk).
Then **4** (highest user benefit; design doc covers schema + fetch hardening
before code) and **5** (can ride along with 4's store changes, but keep the
lock work separable/reviewable). **6** as a bounded keyboard-operability
stage. **7** only with bench evidence. **8** only as a V2-negotiation design,
if at all. **9** only when full accessibility or a renderer upgrade justifies
it. S7 (Part 2) proceeds in parallel at design-stage pace only — it blocks
nothing above.

---

*Evidence method: `grep`/`read` over `C:\Users\Maniesh\MultiTunnel` @ `35e42d3`
(all `file:line` citations verified this execution); PR state via GitHub MCP
`list_pull_requests` (open, `perPage=100`) + `pull_request_read/get` for #19.
No builds, tests, or remote writes performed.*
