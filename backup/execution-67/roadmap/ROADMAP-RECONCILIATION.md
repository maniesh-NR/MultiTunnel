# Execution 67 — Track D: Roadmap Reconciliation (READ-ONLY)

Sources inspected (local checkout `C:\Users\Maniesh\MultiTunnel` unless noted):
`harness/ROADMAP.md`, `harness/memory/STATE.md`, `harness/memory/LEDGER.md` (tail),
`harness/memory/DECISIONS.md` (tail, D35–D38 + origin/main D39),
`PROJECT_MEMORY.md` (durable sections L1–463; script-generated tail from L465 noted, not relied on),
`harness/HARNESS.md`, `.github/workflows/release.yml`, `README.md` Release/Security sections,
`Cargo.toml` (workspace version).

## Head discrepancy that must be understood first

| Ref | Commit | What it shows |
|---|---|---|
| Local checkout HEAD (`feat/ui-foundation-phase`) | `35e42d3` docs: record cancellation-safe write admission | ROADMAP L574 still reads `## S26 follow-up - mt-bond integration deadlines [ ]` and L637 `S26 follow-up remains OPEN pending exact-candidate hosted verification.` This is the **pre-merge** state. |
| `origin/main` (authoritative) | `a95ff834` Merge PR #21 `release/prepare-v0.20.0` | Same heading flipped to `[x]`; E66 closure bullet added (origin/main ROADMAP L637–650); workspace version `0.20.0` (commit `e516e56`); D39 solo-maintainer governance added. No `v0.20.0` tag exists yet (remote tag query empty). |

**S26 is CLOSED and S29 is CLOSED.** The local `[ ]` is stale-branch lag, not an open milestone. Historical bullets inside the S26 follow-up section (e.g. origin/main L636 `S26 remains OPEN pending final acceptance`) are superseded by the L637 closure bullet in the same section. No new roadmap IDs are invented in this report.

Line references below use the **local checkout** numbering unless prefixed `origin/main`. Local and origin numbering are identical through the S26 follow-up heading (L574); origin inserts the E66 closure text after L636, shifting S29 by +10.

---

## 1. Milestone inventory

### 1.1 Completed roadmap milestones (actual ROADMAP headings)

| Milestone (verbatim heading) | Status evidence |
|---|---|
| `## S0 — Bootstrap (orchestrator) [x]` (L6) | Closed; skeleton + toolchain. |
| `## S1 — Foundation: config + xrayconf + netmerge [x]` (L14) | `> S1 CLOSED 2026-11-12` (L296–301), 2×APPROVE. |
| `## S2 — Runtime: supervisor + sysproxy + elevate [x]` (L24) | `> S2 CLOSED 2026-11-13` (L35–41), round-2 2×APPROVE. |
| `## S3 — Interface: tray + icon + release binaries [x]` (L43) | `> S3 CLOSED 2026-11-13` (L53–60). Residual noted then: first REAL-Windows run is the smoke test (L59). |
| `## S4 — Ship: server script, docs, release [x]` (L62) | `> S4 CLOSED 2026-11-13` (L73–81); v0.1.0 shipped. |
| `## S5 — v0.2.0: P2 backlog hardening [x]` (L83) | `> S5 CLOSED 2026-11-16` (L98–104); v0.2.0 tagged/released. |
| `## S6 — v0.3: All-in-One + Material You GUI + native core [x]` (L106) | `> S6 CLOSED 2026-11-18` (L157–167); v0.3.0 released; v0.3.1 hotfix (L169–176, D15 bare-launch=GUI). |
| `## S8 — Adapter bonding menu (CLOSED v0.4.0, 2026-11-18)` (L178) | Delivered list L185–198; tagged v0.4.0. |
| `## S9 — Stream bonding … (v0.5.0)` (L200, no marker in heading) | `> S9 CLOSED 2026-11-18` (L242–260); mt-bond + daemon + GUI shipped, v0.5.0 tagged. Closure is narrative, not a `[x]` marker — do not treat the missing marker as "open". |
| `## S10 — Rendering fixes … (v0.6.0) [x]` (L262) | Acceptance L282–287; v0.6.0 tagged (LEDGER L158). S10.1 follow-up also closed (LEDGER L164, v0.6.1). |
| `## S25 — Windows local TCP port-exclusion detection + listener-port validation [x]` (L303) | Delivered L312–365 incl. PR #14 header-anchor follow-up (183cd55); shipped in v0.19.1 (L558–572). The `RELEASE TRACKING` note at L367–370 is historical (pre-v0.19.0) and superseded by L558–572. |
| `## S26 — mt-bond carrier-lifecycle race … [x]` (L372) + `## S26 follow-up - mt-bond integration deadlines` (L574; `[ ]` local, `[x]` origin/main) | R1–R5 + D.6/D.7 closeout (L518–556), E53 terminal handoff (L588–599), E56 half-close (L600–612), E58 transmission invariant (L613–627), E60 cancellation (L628–636). **CLOSED E66 on origin/main (L637–650).** |
| `## S29 - UI foundation: visual hierarchy + keyboard safety net (Execution 21) [x]` (L642) | Foundation scope complete (L644–645); owner acceptance E42 + closure E43 (L754–760 local / L764–770 origin). `This status does not establish merge or release readiness` (L645) — that caveat was satisfied separately by the E66 merge of PR #20. |

### 1.2 Completed stages recorded in LEDGER/PROJECT_MEMORY but with **no ROADMAP heading**

ROADMAP jumps S10 → (S7 parked, out of order at L289) → S25. Stages S11–S24 were released and closed per LEDGER/PROJECT_MEMORY, but ROADMAP has no sections for them. This is a documentation-coverage gap, not open work. For completeness only (no IDs invented, no headings fabricated):

- S11 stream-bonding field fix → v0.6.2 (LEDGER L165–172); S12 balanced/priority scheduling → v0.7.0 (L174–181, D23);
- S13 Status scroll/graph frame → v0.7.1 (L183–186); S14 saturation scheduling + memory graph → v0.8.0 (L191–195);
- S15 logo/titlebar/tray → v0.9.0 (L196–200, D25); S16 About/banner/tray tooltip → v0.10.0 (L202–206, D26);
- S17 titlebar version/speeds + Logs nav → v0.11.0 (L207–211, D27); S18 color wheel/theme modes + BLEST/ECF → v0.12.0 (L212–215, D28);
- S19 server editing/speed test/diagnostics/kill-switch → v0.13.0 (L217–218); S20 Copilot-review fixes → v0.13.1 (L219–220);
- S21 P0 reconnect bind + perf + QoS → v0.14.0 (L221); S22 v0.15.0 asks (L222); S23 open-folder/reset/research → v0.16.0 (L223–226);
- S24 stale-bind self-heal + honest probes → v0.17.0 (L227–229, PROJECT_MEMORY L96–118). v0.18.0 is referenced as already tagged by the time S25 merged (LEDGER L230); its stage text is not in ROADMAP.

### 1.3 Partially completed

| Item | What is done | What remains (evidence) |
|---|---|---|
| S29 / UI-25 keyboard safety net | Escape dismisses topmost overlay / disarms reset, 4+2 tests (ROADMAP L676–685; L711–721). | Full keyboard accessibility is **not implemented and not claimed**: iced 0.13 has no focus traversal/focus-ring/accessibility tree (L677–680; STATE L94–98). Deferred explicitly: origin/main L769–770 `UI-25 remains Escape-only overlay dismissal; full keyboard accessibility and the existing non-blocking UI follow-ups remain deferred.` |
| S26 follow-up (integration deadlines) | Transport remediation E53/E56/E58/E60 implemented, locally verified; hosted CI 4/4 on candidate + post-merge (origin L639–640). | Milestone closed E66. Residuals only — see §2. The pre-E66 "rare one-test wedge" (ROADMAP L552–556 `UNRESOLVED… Do NOT claim it is eliminated`; PROJECT_MEMORY L85–95 tracing-subscriber next move) is **not** carried into the E66 residuals list (origin L646–648); treat as superseded by E66 acceptance unless it recurs, in which case PROJECT_MEMORY L91–92 (`init tracing_subscriber in the integration tests (env-gated), catch one wedge on a runner, correlate the trace`) is the documented next move. Do not re-label it eliminated. |
| profiles.json locking | In-process serialization done: `Core.store_mtx` serializes read-modify-write (S21 H3, LEDGER L221; PROJECT_MEMORY L236–237). | Cross-process locking still open (LEDGER L221 `profiles.json locking (partially addressed by store_mtx in-process; cross-process locking still open)`). |
| S6 v0.3.1 backlog (ROADMAP L165–166) | Several items later landed in other stages: same-tag engine file races (S21 H2 deterministic FNV-1a stems, LEDGER L221); body-size caps (S20 64 KiB head cap, LEDGER L219); GUI autostart surface exists today (`crates/mt-platform/src/autostart.rs`, `mt-app` settings `autostart` toggle in `screens.rs`/`app.rs`). | The L165–166 sentence is a 2026-11-18 snapshot; it must not be read as a current open list item-by-item. Remaining explicitly-parked items are in §1.4. |

### 1.4 Deferred / parked / outstanding (not started or deliberately postponed)

1. **S7 — Native REALITY core (parked)** — the only unfinished *named* ROADMAP heading. Verbatim (L289–294):
   > `## S7 — Native REALITY core (parked)`
   > `Pure-Rust VLESS+REALITY+vision client (hand-rolled TLS 1.3 with Chrome ClientHello fingerprint + x25519 session_id auth, ported from the MIT-licensed xray-core reference) to retire the managed engine for good.`
   > `Design notes at stage open.`
   No acceptance criteria, no tests, no `[ ]` marker are stated. "Parked" + "Design notes at stage open" = not E68-ready as an implementation.
2. **PROJECT_MEMORY parked backlog** (L404–406, durable section): `subscription auto-update, vmess validation, profiles.json locking, engine log rotation, listener max_conns, upstream iced migration, S7 native REALITY core.` Spot-checks this session: no `max_conns`, log-rotation, single-instance, or subscription-auto-update implementation found in `crates/`+`src/` (grep empty); vmess parsing/validation does exist (`crates/mt-links/src/link.rs` parse_vmess validates uuid/port/net), so that item needs re-verification before being treated as open — it is **not** evidenced as a current defect.
3. **LEDGER S21 parked list** (L221): single-instance guard H4 (`needs a CreateMutexW design decision`), BufReader-style carrier read batching, `MAX_PAYLOAD 64 KiB protocol bump (needs a coordinated mt-merge-server update on the user's VM)`, upstream-iced migration. (The carrier-lifecycle item on that list is retired — it became S26.)
4. **UI remainder** (see §1.6).
5. **v0.20.0 tag/release** — prepared, not published (see §1.5).

### 1.5 Release / version policy and follow-ups

- **Single-line version**: `[workspace.package] version` in root `Cargo.toml` is the one bump point; titlebar/tray/doctor/CLI/update UA all read it via `CARGO_PKG_VERSION` (README L401–403 `it moves in lock-step with the release tag - one workspace version line`; PROJECT_MEMORY L371–373). Local tree: `0.19.1`. Origin/main: `0.20.0` (bump commit `e516e56`: `Cargo.toml` + 2 `Cargo.lock` entries only).
- **Bump-before-tag convention (learned the hard way)**: v0.19.0 was tagged from a tree still at 0.18.0, so its binaries identified as 0.18.0; per owner decision the tag/release/assets stayed **immutable** and the correction shipped as v0.19.1 (ROADMAP L558–572; PROJECT_MEMORY L119–130). Any future tag must bump first and verify compiled identity (zero stale version strings) — the v0.19.1 verification ritual at ROADMAP L564–567 is the template.
- **Release gate**: `.github/workflows/release.yml` triggers on `v*` tags and re-runs fmt + clippy + workspace tests + vendored-iced tests *before* building; packaging fails loudly on missing files and `fail_on_unmatched_files: true` (release.yml L18–29, L38–76). README L752–760 mirrors this. Tag pushes bypass ci.yml, hence the duplicate gates.
- **Backup ritual**: `harness/backup.sh <label>` at end of every stage; `v*` tags trigger release.yml (HARNESS.md L44–53). CI retrigger convention since S26: empty commit; GitHub rerun-failed-jobs stays unused (STATE L184–185).
- **Current follow-up**: v0.20.0 is *prepared* (version bump + S26 closure merged to main) but **no tag or GitHub Release was published in E66** — origin/main PROJECT_MEMORY completion record: `no tag or GitHub release was published in E66 (RELEASE_AUTHORIZATION remained NO)`. Publishing v0.20.0 therefore still needs an explicit owner authorization flip; it is not authorized by the closures above.
- **Governance (D39, origin/main DECISIONS tail)**: solo-maintainer — required approving reviews 1→0, `enforce_admins` ON, all four required CI contexts retained. Independent technical review remains an engineering requirement by process, not by GitHub flag.

### 1.6 UI / usability remainder

- Full keyboard accessibility beyond Escape: deferred, blocked on iced 0.13 public APIs (ROADMAP L677–680, L758–760 local). Tooltip/help triggers are hover-only, NOT keyboard reachable (L690–691).
- Non-blocking Low/Info follow-ups (ROADMAP L717–721): paste text survives a paste-preview Escape (derived state, recomputed — assessed acceptable, LEDGER L243); Escape auto-repeat dismisses one layer per tick (no repeat flag in iced 0.13; a KeyReleased latch could stick if the release is lost); ~72 inline `.size(ts.*)` sites remain in `screens.rs`, mostly component-internal labels the convention exempts, plus some secondary-role body text not yet converted (`follow-up, not a defect`, L719–721).
- Production hardware-loss layout: the S29 fixture (`--fixture no-adapters`) is fixture-only; `production hardware-loss or reappearance behavior was not verified` (ROADMAP L732–734) and captures `do not test Open Adapters interaction… or demonstrate production hardware-loss recovery` (L747–749; STATE L147–149). The original UI-07 Status integration remains in place unverified under real hardware loss/reappearance.
- Verification contracts for any future GUI change: `--smoke` never enters the iced runtime so it cannot catch layout panics; real-launch smoke + Xvfb rig at sf=1.0 and 1.5 required (PROJECT_MEMORY L450–459).

### 1.7 Networking remainder

- mt-bond residuals (§2): pending-pump termination, carrier-blackout no-gap, Kind trust boundary, best-effort SO_LINGER.
- Parked perf/protocol items: carrier read batching; `MAX_PAYLOAD` 64 KiB bump needing coordinated server-daemon update (LEDGER L221) — a wire change, owner-coordinated.
- S7 native REALITY core (parked): would retire the managed Xray engine — the largest networking item, no design notes yet.
- Known-good invariants that must be preserved in any networking work (origin/main L640–646): ordered OPEN/DATA publication, atomic capacity probe/insertion, failed-handoff terminal handling, cumulative-ACK frontier with admission/sealing linearization, replay safety, confirmed transmission before clean CLOSE, grace-expiry Error, half-close terminal notification, target reset/abort, cancellation-safe AsyncWrite, bounded buffering.

---

## 2. Residual-risk register

Severities and owners below are **proposed** assignments for planning (solo-maintainer repo: "owner" = responsible workstream, not a named person). Evidence is quoted so the planner can re-grade.

| # | Residual | Evidence | Severity (proposed) | Owner (proposed) | Suggested placement |
|---|---|---|---|---|---|
| R1 | **Pending-pump termination** — a daemon pump pending on target I/O has no session-termination exit. `session_pump` awaits the opposite pump (`crates/mt-bond/src/daemon.rs` L401–414: down-first branch `up.await`, up-clean branch `down.await`) with no select on session-closed while pending; a target that never EOFs (or never reads) can pin the pump/session. | Origin ROADMAP L646 `Residuals tracked as release/future work (pending-pump termination, …)`; LEDGER exec66 `Residuals unchanged and non-blocking: pending-pump termination, …`. Half-close-during-pending-write *notification* is already tested (`half_close_during_a_pending_target_write_is_not_lost`, daemon.rs L959), but termination of a *pending pump on termination* is the open half. | **Medium** — hang/leak impact, no data-corruption claim. | mt-bond daemon workstream | **E68 scope (first code item).** Add termination-select + regression: kill/close session while up-pump blocked in `write_all` to a non-reading target and while down-pump blocked in `read`; assert pump task ends and session reaped. |
| R2 | **Carrier-blackout no-gap residual** — a CLOSE lost in a blackout that outlives both grace windows leaves a fully-caught-up peer (no reorder gap → stall sweeper never fires) hanging until its app gives up. Sender side is bounded by `CLOSE_GRACE_TIMEOUT` 30 s (`endpoint.rs` L79–88). | DECISIONS D37 residuals (L1024–1025): `A fully blacked-out bond with a caught-up peer retains the documented D.32/D.7 no-gap residual.` LEDGER L238 residual (2); origin ROADMAP L647. | **Medium-Low** — needs permanent blackout + no-gap precondition; impact is a hang, sender retries 30 s. | mt-bond endpoint workstream | E68 scope (design first): stall-sweeper coverage for no-gap peers or receiver-side close timeout; must not shorten the 30 s grace (D32 sizing rationale, endpoint.rs L80–87). |
| R3 | **Frame-Kind trust boundary** — wire Kinds are *not* authenticated beyond the carrier/Xray edge. Unknown kind bytes are rejected (`frame.rs` L215–220), unadmitted ACKs ignored (D37, DECISIONS L968–971), but a peer able to write carrier frames can still send valid-Kind Open/Data/Ack/Close for admitted sessions; ACKs from a lying peer cannot be detected. Dispatch trusts `frame.kind` directly (`endpoint.rs` L1146–1244); Open is documented `client→server only` (`frame.rs` L48) with no direction enforcement in dispatch. | D37: `A hostile peer can lie in an ACK; rejecting unadmitted sequences bounds the damage but no ACK-based scheme can detect a peer that falsely acknowledges data it dropped (protocol trust boundary, unchanged)` (DECISIONS L1018–1020); origin ROADMAP L647 `Kind trust boundary`. Intended deployment bounds exposure: data path is loopback merge port behind the REALITY edge (PROJECT_MEMORY L26–30). | **Medium** if merge port/carrier is reachable by untrusted local/network actor; **Low** in intended loopback+REALITY deployment. Grade Medium until deployment assumption is recorded. | mt-bond protocol workstream | Document trust boundary (threat model) in E68; any enforcement change (direction checks, per-kind session-state checks) is a protocol decision — no wire-format change without coordinated client+daemon update and owner approval. |
| R4 | **Best-effort SO_LINGER** — abortive target teardown arms `SO_LINGER=0` via `let _ = sock.set_linger(…)` (`daemon.rs` L57–65, comment: `Best-effort`). If setsockopt fails, the truncated stream may close with FIN instead of RST. | daemon.rs L58–64; origin ROADMAP L648. Existing red/green coverage: `established_target_reset_after_request_eof_is_an_error` (daemon.rs L1050ff). | **Low** — failure requires setsockopt failure; worst case target mistakes partial request for complete one. | mt-bond daemon workstream | Release/future-work register (not E68-critical). Optional E68 micro-item: log/metric on setsockopt failure; do not claim RST is guaranteed. |
| R5 | **SOCKS timing flake history** — `socks_probe_total_deadline_bounds_byte_dripping_proxy` (`src/core_proc.rs` L791–825) flaked on shared runners (≥350 ms lower bound failed under scheduling noise; bound already widened 900→1500 ms with rationale in-test L817–821). No product-defect evidence; passes 5/5 isolated (LEDGER exec58). | core_proc.rs L811–823; LEDGER L247 `passes 5/5 in isolation`; origin ROADMAP L648 `SOCKS timing history`. | **Low (test-only)** | root crate / core_proc workstream | E68 parallel test-hardening (optional, test-only): keep discrimination err-vs-success + ≥350 ms; do not widen production probe budgets to silence it. |
| R6a | **E60 follow-up test — charge-length assert** — `slot_acceptance_charges_the_carrier_it_queues_on` (`endpoint.rs` L3771–3800) asserts `queued > 0` and `queued == assigned`, **not** the exact framed length (header+payload). A wrong-length charge that stays positive/equal would pass. | endpoint.rs L3796–3800. | **Low** (test strength; code was F2-reviewed) | mt-bond endpoint tests | E68 test-only, parallelizable. |
| R6b | **E60 follow-up test — replacement-during-pending** — `pending_reservation_recovers_when_its_carrier_channel_closes` (endpoint.rs L3803–3845) covers channel-close recovery; it does not cover the reserved slot being *replaced* (generation change, endpoint.rs L204–207 F2 retained-carrier comment) while a reservation is pending. | endpoint.rs L3808–3844 vs L204–207. | **Low** (test gap on the exact race class S26 fixed) | mt-bond endpoint tests | E68 test-only, parallelizable; assert charge lands on the originally reserved carrier object / no underflow of replacement (cf. `stale_writer_accounts_to_its_own_carrier_not_the_replacement`, L3264). |
| R6c | **E60 follow-up test — real-waker** — endpoint tests use `Waker::noop()` (L3789, L3822); outbound manual polls use a noop context (`outbound.rs` L880–884 `the waker is noop, so a leaked Context is never used to wake`). No test proves the pending reservation registers and fires a *real* waker (no lost wakeup under a real executor park). | outbound.rs L880–884; endpoint.rs L3789/L3822. Gated-queue tests (outbound L681ff) do run on a real executor, but the poll-level reservation tests do not. | **Low** (test gap; lost-wakeup would hang a write) | mt-bond outbound tests | E68 test-only, parallelizable: park a real future on a gated queue, free capacity from another task, assert completion without further polling. |
| R7 | **Unsigned artifacts** — release binaries are not code-signed; SmartScreen/"unknown publisher" + UAC expected. No signing step exists in release.yml. | README L780–784 (`Unsigned binaries. Release artifacts are not code-signed…`); QUICKSTART L60. | **Low-Medium (usability/trust)** — documented, but first-run friction for every user. | Release owner (solo maintainer) | Release backlog, **not** an E68 code item unless owner obtains a certificate: signing requires an owner decision (cert purchase/identity) — authorization boundary. E68 may at most record the decision. |
| R8 | **Disk pressure** — 9.9G sandbox rootfs; repeated ENOSPC during gates (workspace test + windows clippy + zigbuild cannot coexist; E60 Linux local run skipped for disk-full, hosted Ubuntu CI became the Linux gate). | STATE L178–180 (`clean target/debug/incremental before big rebuilds (ENOSPC history); CARGO_INCREMENTAL=0 helps`); PROJECT_MEMORY L421–422; ROADMAP origin L635 `local Linux not re-run (disk-full)`; LEDGER L199/L223. | **Low (ops)** — costs local-gate confidence, not product correctness. | Host/release-prep workstream | Preflight checklist for every E68+ gate run (clean `target/debug/incremental`, `CARGO_INCREMENTAL=0`, stage binaries before wiping, sequence host/windows/release builds). No code change. |

---

## 3. Execution 68 recommendation

### 3.1 Determination (from ROADMAP text only)

ROADMAP (origin/main) contains exactly two unfinished threads:

1. **The E66 residual list** under the now-closed S26 follow-up heading — explicitly `tracked as release/future work` (origin/main L646–648, quoted in §3.2). These are the highest-priority unfinished *approved* items: the closure bullet itself carries them forward.
2. **S7 — Native REALITY core (parked)** (ROADMAP L289–294, quoted in §1.4) — the only unfinished *named* heading. It states no acceptance criteria and its own text defers even design notes to "stage open". It is **not** E68-ready as an implementation milestone, and unparking it needs an owner decision.

**Recommended E68 milestone identity:** the residual list in the S26 CLOSED paragraph (origin/main ROADMAP L646–648) under heading `## S26 follow-up - mt-bond integration deadlines [x]` (origin/main L574). This is **not** a new S-ID and does **not** reopen S26: the milestone is closed; E68 executes its tracked residuals as release/future work. S7 remains parked unless the owner separately unparks it (design-notes stage only, per its own L294).

### 3.2 Verbatim ROADMAP basis

Origin/main ROADMAP L637–650:

> - **S26 CLOSED (Execution 66, 2026-12-12):** Foundation candidate 35e42d3 integrated to main as merge commit 003c9e4f (tree 9496c0e0... identical to the accepted tree); hosted CI run 48838643203 4/4 on the candidate and post-merge CI on the merge commit. Transport guarantees (D37/D38): ordered OPEN/DATA publication, atomic capacity probe/insertion, failed-handoff terminal handling, cumulative-ACK frontier with admission/sealing linearization, replay safety, confirmed transmission before clean CLOSE, grace-expiry Error, half-close terminal notification, target reset/abort, cancellation-safe AsyncWrite, bounded buffering. Independent final-source review GO. **Residuals tracked as release/future work (pending-pump termination, carrier-blackout no-gap residual, Kind trust boundary, best-effort SO_LINGER, SOCKS timing history, follow-up tests).**

Local ROADMAP L574 heading (status flipped on origin/main):

> `## S26 follow-up - mt-bond integration deadlines [ ]` *(local pre-merge tree; `[x]` on origin/main)*

### 3.3 Current status

- Milestone: **closed** (E66, 2026-12-12; hosted CI 4/4 on candidate `35e42d3` and post-merge). Residuals explicitly `unchanged and non-blocking` (LEDGER exec66) — they do not block the already-prepared v0.20.0 version bump, but pending-pump termination (R1) and no-gap (R2) are hang-class risks that justify being first in E68.
- Local checkout docs lag origin/main by the E66 closure + D39 + 0.20.0 bump; E68 planning must read origin/main, not the feat-branch tree, for status.

### 3.4 Acceptance criteria (proposed, derived item-for-item from the residual list)

E68 is complete when **all** of the following hold on one exact candidate:

1. **R1 pending-pump termination**: deterministic regression(s) — session termination while the up-pump is blocked in a target write and while the down-pump is blocked in a target read — pump tasks end, session reaped, no leaked task; fix must not alter E58 frontier/half-close semantics.
2. **R2 no-gap blackout**: documented behaviour + regression for CLOSE delivery to a fully-caught-up peer through a blackout exceeding the old 3 s box but inside the 30 s grace (`close_is_delivered_when_carrier_recovery_outlives_the_close_budget` class, ROADMAP L511–516), and grace-expiry still emits `CLOSE(Error)` — never clean EOF for unconfirmed data (D37).
3. **R3 Kind trust boundary**: written threat-model note (what a carrier peer can and cannot do post-D37 frontier checks); any code enforcement limited to direction/state checks that need **no wire change**, or explicitly deferred with owner approval if a wire change is required.
4. **R4 SO_LINGER**: failure is at minimum observable (log) — or a recorded decision to keep silent best-effort with the existing reset test as the guarantee boundary. No claim that RST is unconditional.
5. **R5 SOCKS timing**: either the flake is reproduced-and-hardened test-side (production budgets unchanged), or it is reclassified with evidence (isolated pass counts) and left tracked. No production timeout widening to silence a test.
6. **R6a/R6b/R6c E60 follow-up tests**: exact charge-length assert (framed length), replacement-during-pending reservation test, real-waker park/resume test — all red-before/green-after where a defect is claimed; if a test exposes a defect, it is fixed under the same preservation rules, not by weakening the test.
7. **Full gates on the exact candidate** (PROJECT_MEMORY Verification Contracts L440–463): fmt clean; clippy host + windows-gnu `-D warnings`; `cargo test --workspace` 0 failed; vendored iced 6/0; zigbuild PE32+ ×4 + linux ELF; `mt-app --smoke` exit 0 + real-launch smoke; hosted CI 4/4 on the candidate **and** post-merge. Independent technical review GO (D39 process gate) — GitHub approval count is 0, but the review requirement itself is not waived.

Out of E68 scope (explicitly): reopening/changing any closed S26/S29 guarantee; wire-format changes (incl. Kind set, `MAX_PAYLOAD` bump); deadline changes (`CLOSE_GRACE_TIMEOUT` 30 s, stall/backlog caps); S7 implementation; code-signing; v0.20.0 tag/release publication.

### 3.5 Dependencies

- **Code**: `crates/mt-bond/src/{daemon.rs` (R1, R4), `endpoint.rs` (R2, R3, R6a, R6b), `outbound.rs` (R6c), `frame.rs` (R3 read-only unless approved)`}`; `src/core_proc.rs` tests only (R5).
- **Docs**: residuals register in ROADMAP S26 closure paragraph / DECISIONS (new D-item only via normal decision record — do not mint an S-ID).
- **External**: none for R1/R2/R5/R6. R3 wire enforcement would depend on a coordinated mt-merge-server update on the user's VM (same constraint as the parked MAX_PAYLOAD item, LEDGER L221) — hence excluded unless owner approves. R7 signing depends on an owner-obtained certificate.
- **Host**: disk preflight (R8) before any local gates; hosted Ubuntu CI is the authoritative Linux gate when local Linux cannot run (precedent origin ROADMAP L635–636).

### 3.6 Parallel opportunities

- **Parallel-safe (test-only, disjoint files)**: R6a + R6b (`endpoint.rs` tests), R6c (`outbound.rs` tests), R5 (`src/core_proc.rs` tests) — four independent test tracks, no shared production lines.
- **Sequential (same-file production paths)**: R1 (`daemon.rs` pumps) before/merged separately from R2 (`endpoint.rs` close path) — both touch session lifecycle; run as separate candidate commits with red/green evidence each, or one owner serializes them.
- **Independent**: R3 threat-model note (docs) and R4 observability micro-change can proceed in parallel with the test tracks.

### 3.7 Preservation requirements

- S26 **CLOSED** and S29 **CLOSED** stay closed; E68 work is recorded as their tracked residuals, never as a reopened stage or a new invented ID.
- Preserve every transport guarantee enumerated at origin/main L640–646 (ordered publication, frontier, replay safety, confirmed-before-CLOSE, grace-expiry Error, half-close notification, target abort, cancellation-safe AsyncWrite, bounded buffering incl. `PARKED_FRAME_CAP`).
- Preserve D37/D38 invariants: unadmitted ACKs ignored; admission/sealing linearized; Pending (AsyncWrite) commits nothing; accepted bytes are endpoint-owned.
- v0.19.0 tag/release/assets remain immutable (precedent ROADMAP L562–563); any version change follows bump-before-tag + compiled-identity verification (L564–567).
- No production deadline shortened to make a test pass (E58 precedent: paused-clock tests drive the real 30 s window, DECISIONS L1009–1014).

### 3.8 Authorization boundaries

- **Within E68 approval (normal PR + 4/4 CI + independent review per D39)**: R1/R2 fixes with no wire/deadline change, R6 tests, R5 test-only hardening, R3/R4 documentation + observability-only changes.
- **Needs explicit owner authorization beyond E68**: any wire-format or Kind-set change; any `MAX_PAYLOAD` bump; any CLOSE_GRACE/stall deadline change; unparking S7 (at most a design-notes stage per ROADMAP L294); code-signing/certificate procurement (R7); **tagging/publishing v0.20.0 or any release** (`RELEASE_AUTHORIZATION` remained NO at E66 — a fresh explicit YES is required, with the bump-before-tag + identity-verification ritual).
- **Never authorized by this reconciliation**: editing closed-stage history in ROADMAP/LEDGER, claiming the pre-E66 integration wedge "eliminated", or claiming full keyboard accessibility for S29/UI-25.

---

*End of Track D report. Repository files were not modified; no builds were run.*
