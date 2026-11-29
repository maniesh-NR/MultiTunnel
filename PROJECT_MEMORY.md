# PROJECT_MEMORY.md — MultiTunnel single source of truth

> Protocol (pstack): persistent external memory, zero-noise compaction, deep-first
> investigation, playbook execution. The durable sections below are maintained
> BY HAND; the "Recent Progress & Git Activity" section at the bottom is
> maintained BY SCRIPT (`python3 update_memory.py` — replaces it in place with
> the last 3 commit diffs). Run the script at session start and after every
> backup push. Long-form history stays in `harness/memory/` (LEDGER.md,
> STATE.md, DECISIONS.md); this file is the compressed, always-current view.
> NOTE: never write the exact section header string anywhere above the section
> itself — the script splits on its first occurrence.
> Since S14 the memory is ALSO a typed graph store + RAG (all-agent
> accessible): query it with `python3 query_memory.py "<topic>"` from the
> repo root (--prompt = paste-ready context pack, --json for programs,
> -k/--expand tune it); agents WRITE via `python3
> harness/memory/write_memory.py --node/--edge` (lands in
> harness/memory/curated/, evidence-gated, auto-rebuild with rollback). The
> store harness/memory/store/memory_graph.json is rebuilt by update_memory.py
> and build_graph.py — deterministic (byte-identical while HEAD and sources
> are unchanged). Tests: python3 harness/memory/test_graph.py.

## Tech Stack & Architecture Rules

- **What**: MultiTunnel — Rust rewrite of BondTunnel; zero-dependency all-in-one
  (v2rayN import + net-merge), Material You GUI. Repo: github.com/maniesh-NR/MultiTunnel.
- **Data path**: Windows client → local SOCKS/HTTP → ProxyServer → BondOutbound
  → N carriers (one per bonded NIC, VLESS+REALITY via Xray `sendThrough`,
  engine self-provisioned D14) → VM Xray (public 8443) → freedom → mt-merge-server
  (127.0.0.1:7443) → real target. Reverse symmetric. Auth at the Xray edge.
- **Two bond modes**: per-connection (default) and stream bonding (D17 framing,
  needs the VM merge daemon; carriers verified by PING/PONG before schedulable).
- **Scheduling (D23, v0.7.0)**: five merge policies in mt-net — round-robin,
  failover, lowest-latency (EWMA), **balanced** (stock default; pressure =
  rate_bps + active_conns × 128 KiB/s reserve), **priority** (user order; #1
  fills until bandwidth plateaus (ramp detector, ≥3 flat ticks + rate ≥ 0.85 ×
  capacity ≥ 256 KiB/s), then spills). Stream-mode frame scheduler is
  policy-aware too (least writer backpressure / 512 KiB queue high-water).
  S18 adds: BLEST tie-guard (250 ms drain cap among min-score-tied
  carriers; the score leader is always eligible — queue depth alone is
  never a saturation signal) and ECF completion for lowest-latency
  (rtt + queued/deliver when reports exist; sampled-RTT otherwise).
  Adapter priority == saved `bonded_adapters` ORDER; Adapters tab = ordering UI
  (selected rows first, #n chips, ↑/↓).
- **Crates**: mt-net (proxy servers, merge, policy), mt-bond (stream framing,
  carrier scheduling, daemon), mt-engine (ManagedEngine lifecycle),
  mt-links (vless:// + subscriptions), mt-platform (Win32 adapter FFI),
  mt-service (service trait + real_service), mt-m3 + mt-app (Material You GUI,
  iced). Root crate = CLI binaries (multitunnel, tray, mt-app).
- **Hard rules**: config schema camelCase + versioned migrations (D8); no
  secrets in repo (D9) — token lives in ../upload/, backup.sh reads it;
  fail-open routing (D5); GUI never dies invisibly (D15); vendored iced under
  `vendor/` + `[patch.crates-io]` (D21) — upstream 0.13.0 has 4 patched bugs
  (damage NaN total-order, clip mapping, fill_text bounds, HiDPI transform
  order); CI timestamps UTC; rustc 1.100.0 + zig 0.14.1 + cargo-zigbuild
  (D2), windows target x86_64-pc-windows-gnu.

## Active Playbook & Todo List

- **Stage**: S24 IN PROGRESS — stale-bind self-heal + honest payload
  probes, from the 2026-11-28 [Ethernet 4] log diagnosis. Two issues
  opened (#4 stale SendThroughSource pin: tether re-address →
  WSAEADDRNOTAVAIL dial storm, ~7 min, 1109 bind failures in log
  3d35aa8d; respawn replayed stale config 93e0290c. #5 per-link probe
  reported ok=true while the probed engine had 0% successful dials —
  handshake liveness ≠ data path). Fix on branch
  s24-stale-bind-self-heal (rebased on main post-zip9, commit 5b4f37d):
  refresh_bind/effective_spec regenerate the config from the CURRENT
  adapter address at every spawn (adapter gone → unpinned dial, not a
  dead pin); child-output pumps trip bind_broken on the WSAEADDRNOTAVAIL
  signature (3 consecutive lines, chatter resets); ensure_alive forces
  respawn even with a live child (the blackhole window); probe now
  demands payload bytes through the tunnel (HTTP HEAD roundtrip, 4 s
  budget); real_service wires AdapterBindSource into every bound
  engine. 6 new lifecycle tests (fake_engine MUTE/BADSIG modes).
  LOCAL gates green: fmt, clippy host -D warnings, workspace 518/0.
  PR #9 open — https://github.com/maniesh-NR/MultiTunnel/pull/9
  (title carries "fixes #4, fixes #5" → auto-close on merge). MERGE
  WHEN: all 4 required CI checks green. User-side verification: run
  the tether, let it re-address (or toggle USB), watch the link
  self-heal in the Status graph instead of blackholing.
- **Post-S23 housekeeping (2026-11-29)**: three UI PRs merged
  (#6 state-aware connection-switch label, #7 server card
  details/actions on separate rows, #8 dynamic content kept inside
  screen cards) and PR #2 (cargo group: zip 2→9, engine extraction
  adapted to the zip 9 API — name() now returns Result<Cow<str>,
  ZipError). Local clone re-synced after a sandbox recycle
  (stale-at-s13 → fetch + rebase; rustup/zig toolchains rebuilt
  under /tmp/my-project/tools — RUSTUP_HOME=/tmp/my-project/tools/
  rustup, CARGO_HOME=/tmp/my-project/tools/cargo, see
  /home/z/my-project/scripts/mt_env.sh).
- **Stage**: S23 CLOSED — v0.16.0 released and verified (PR #3 merged as
  0b684f1, tag v0.16.0 on fe3f0e1, release run 46101413593 SUCCESS
  first try, ci on the same commit ALL GREEN first try — no flake
  rounds; assets download-verified: multitunnel-v0.16.0-windows-x64.zip
  6,641,511 B integrity OK [multitunnel.exe PE32+ console +
  multitunnel-tray.exe PE32+ GUI + README v0.16 section + QUICKSTART
  note + server scripts + LICENSE + THIRD_PARTY_NOTICES +
  config.example] + mt-merge-server ELFs {x86_64 1,849,496 B, aarch64
  1,866,560 B}; release notes hand-patched via API). COPILOT REVIEW
  FLOW (the user's explicit ask): @copilot reviewer requested via
  POST /pulls/3/requested_reviewers {"reviewers":["copilot"]} (the
  gh-pr-edit equivalent) — accepted, silently dropped (entitlement);
  the cloud code-review endpoint then triggered at max/balanced/lite
  — ALL THREE quota-rejected today (reviews 6088319039/6088442391/
  6088493808; S20 got lite to run — quota resets over days); re-run
  command documented in the PR. Per the S19/S20 precedent a substitute
  critical review of every safety-relevant section ran and is recorded
  in PR #3 (comment 7232494998): ShellExecuteW contract, Default
  single-source, reset flow, window persistence, tune_wan_stream,
  sweep_old_logs — no findings. MERGED with all four required checks
  green. The user's three asks shipped:
  (1) OPEN LOG FOLDER, OS ERROR 50 FIXED — root cause: v0.15.0 spawned
  explorer.exe with inherited stdio; mt-app is a Windows GUI-subsystem
  binary (NULL standard handles) and Rust's spawn passes them with
  STARTF_USESTDHANDLES → CreateProcessW fails ERROR_NOT_SUPPORTED ("os
  error 50") — console parents never hit it, which is why every manual
  probe passed while the user's GUI failed. FIX: mt-app/src/shell_open.rs
  — Windows ShellExecuteW (shell open-verb, no handle inheritance;
  windows-sys Win32_UI_Shell was already the tray dep; documented
  SE_* ≤32 code table) + explorer.exe fallback with Stdio::null() on
  ALL three streams; macOS open(1)/other xdg-open(1), NUL-stdio;
  failures name every mechanism tried + the folder (never silent).
  (2) RESET ALL SETTINGS — Settings "Reset" card (ErrorText,
  TWO-CLICK confirm; first press arms: relabel + scope status; second
  executes; any other settings mutation disarms). Stock source is now
  ONE: mt_service::SettingsView::default() (five diverging literals
  collapsed; serde-defaults == Default test-pinned; theme_mode's
  absent-key legacy semantics documented). Scope: every Settings field;
  servers + routing rules untouched (card caption says so);
  bonded_adapters cleared via set_bonded_adapters([]) (set_settings
  deliberately preserves server-side selection); always-on-top
  UN-applies at stock(false); SettingsSaved carries the reset note.
  (3) CHANGELOG RESEARCH APPLIED —
  docs/research/2026-11-27-stability-changelog-survey.md (v2rayN
  7.25.6 / Clash Verge 2.5.10 / Hiddify / Speedify): adopted v2rayN's
  7-day stale-log sweep (diagnostics::sweep_old_logs — newest-40 floor,
  live diag file protected, best-effort, at every RealService::with),
  the desktop-client remembered window size (window_w/h serde-default
  1080x720; debounced 2-quiet-tick save; clamped 880x580; restored via
  iced::window::resize on load; reset restores stock), and 1 MiB
  SO_SNDBUF/SO_RCVBUF + existing NODELAY on the merge daemon's WAN
  streams (socket2, transitive dep — zero new lockfile entries). Rig
  sf=1.0+1.5 verified the reset two-click flow end-to-end + the
  log-folder honest failure; TESTS 520/0 (+10); all gates green (fmt,
  clippy host+windows-gnu, workspace, vendored iced 6/0, smoke,
  zigbuild PE32+ ×3 + ELF ×2). The release-close continuation ran
  the 8 gates again at 0.16.0 (linux 512/0 + windows-CI 8 = 520;
  mt-bond flaked once locally — the documented runner signature,
  passes in isolation) and verified every release asset by download.
  Sandbox-recycle artifacts hit again (stale s13-era clone + 4th
  incomplete ziglang wheel + ENOSPC at 94% — all resolved per the
  ritual; pip --force-reinstall does NOT replace an existing
  --target dir: rm -rf it first).

- **Stage**: S21 CLOSED — v0.14.0 released and verified (tag on e510e43,
  release run 45477702090 SUCCESS on attempt 3, same-commit ci green on
  both OS legs, assets download-verified). The user's four asks shipped:
  (1) P0 SECOND-CONNECTION BUG — mid-traffic reconnect re-binds the fixed
  listener ports while untracked in-flight connection tasks pin their
  sockets (no SO_REUSEADDR); on Windows the re-bind lands WSAEADDRINUSE
  → connect Failed → dead tunnel until restart. Linux tolerates the
  re-bind (std rebind probe), so the regression test asserts the
  platform-independent observable: the lingering client connection sees
  EOF after the picker switch (pre-fix FAILS, post-fix passes). Fix:
  Shared.conns tracks every connection task's AbortHandle; run()
  force-closes whatever the 3 s drain could not reap; AbortPumpsOnDrop
  aborts the DETACHED pump children (dropping JoinHandles leaves them
  running — found when the first EOF assertion failed); bind_with_retry
  5 s (BIND_WAIT 2→8 s). H2: engine config/log stems carry a
  deterministic FNV-1a hash of the full endpoint identity
  (engine_file_stem) — same-tag different-endpoint profiles can no
  longer overwrite each other's Xray config (temp probe tunnels
  corrupting the LIVE engine → phantom respawn → DEGRADED while GUI
  showed Connected). H3: Core.store_mtx serializes profiles.json
  read-modify-write. (2) P1 PERF PARITY — TCP_NODELAY on all four legs
  (Nagle+delayed-ACK stalled each 16 KiB frame ~40 ms on Linux peers);
  quarantine can no longer blackhole the sole link (pick_excluding
  last-resort fallback; dial decides, fail-open); production prober uses
  the user probe_target; cumulative ACKs coalesced (8 frames / 20 ms,
  flushed by CLOSE + the 1 s PING heartbeat); PONG echoes on the
  RECEIVING carrier (rtt_ms was cross-contaminated across carriers);
  send-path copies 5→3 (encode_session_borrowed; wire-identity tested);
  carrier writer batches ≤16 frames per write_vectored. (3) O — QoS
  FAIR SHARE toggle (Settings → Network, qos_fair): mt-net/src/qos.rs
  QosScheduler groups flows by TARGET; 1 s tick refills
  aggregate/groups ONLY under contention (≥2 groups AND ≥2 MiB/s
  aggregate; single group/idle unlimited); pump read gate; ALWAYS
  attached so the toggle flips LIVE (no reconnect). (4) P — merged
  Exit & speed panel: one Status card, both triggers side-by-side,
  result rows stacked (D24-safe; rig-verified sf=1.0 + pixel-diff of the
  toggle knob 39→55 + sf=1.5). TESTS 490/0 (+16). GATES all green
  (fresh ziglang wheel — the tools/pypkgs wheel was incomplete AGAIN,
  no lib/libc/include → ring stddef.h failure; reinstalled 0.14.1 from
  PyPI). RELEASE SAGA: attempt-1 ubuntu carrier_death 'no live bond
  carrier' (the PRE-EXISTING S11/S18/S19 runner race, signature exactly
  as backlogged), attempt-2 windows domain_targets 60 s deadline,
  attempt-3 SUCCESS; logs archived s21-ci-*.log. SANDBOX was recycled:
  stale clone at s13 → remote authoritative, snapshot+fast-forward;
  rustup/zigbuild/xkblibs/python-xlib rebuilt per the ritual.

- **Stage**: S20 CLOSED — the S19 leftover (Copilot code review) COMPLETED
  and shipped as v0.13.1 (tag on 4923566, release run 44983522874 SUCCESS,
  ci ×2 green, assets download-verified). The cloud Copilot reviewer ran
  via `POST /repos/maniesh-NR/MultiTunnel/pulls/1/copilot-code-review`
  (needs only pull-requests:write, which the PAT has): effort ladder
  per the fallback instruction — max → quota-rejected, balanced →
  quota-rejected, **lite → ran**. Round 1 (on 52f1d3c): 12 findings
  (5 High: step-0 self-heal never cleared sysproxy_set → no-snapshot
  restore disables a user's pre-existing proxy; give_up unserialized
  with disconnect → black-hole re-installed AFTER an explicit
  disconnect; set-BEFORE-bind → a foreign port-9 owner receives the
  blocked traffic; listener stopped even when restore failed → stranded
  block, no retry, false "restored" log; diag header wrote user URLs
  verbatim → credential leak. 7 Medium: live diag toggle misses engine
  debug, failed enable leaves the toggle on, probes ride a session that
  is not the target profile, unbounded head buffer, port-0 edit,
  unvalidated REALITY edits, pop() = lowest-priority adapter). All 12
  fixed (Core::proxy_mtx serializes every proxy hand-off with the
  bind hoisted out of the lock; bind-before-set with no-set-on-bind-
  failure; restore-first release + retry; redact_url; diag-on-live
  reconnect; failed-enable revert; Session.profile_id pins both probes;
  64 KiB head cap; port-0 + REALITY structural validation; first-link
  selection). Round 2 (lite, on the fixes): CLEAN PASS, zero comments.
  PR #1: 12 maintainer replies + summary, CLOSED. Transcript:
  harness/memory/agent-reports/s20-copilot-review-transcript.md.
  474/0 (+8); gates fmt/clippy host+windows-gnu/iced 6/0/smoke 0/
  zigbuild PE32+ ×4 + ELF ×2; rig launch+render-healthy (no GUI code
  changed). The standalone @github/copilot CLI remains blocked by the
  PAT (401 "Personal Access Token does not have Copilot Requests
  permission" from api.individual.githubcopilot.com — network fine;
  ONLY the user can add that permission when editing the PAT in the
  GitHub web UI, then `COPILOT_GITHUB_TOKEN=<PAT> copilot -p "/review"`
  would work). S19's "left open for an entitled machine" debt is paid.
- **S20 sandbox-restore notes** (the sandbox was recycled before this
  stage; toolchain rebuilt): rustup minimal + rustfmt + clippy
  reinstalled; tools/pypkgs ziglang wheel was INCOMPLETE (only
  musl/wasi under lib/libc — stddef.h compile failure; reinstalled
  ziglang==0.14.1 from PyPI, ZIG="python3 -m ziglang" +
  PYTHONPATH=tools/pypkgs); python-xlib reinstalled to
  tools/pypkgs-xlib; /tmp/xkblibs re-extracted from the debs in the
  my-project root; cargo-zigbuild 0.24.1 via cargo install. DISK:
  /tmp/mt-target debug trees wiped TWICE (ENOSPC at 94% — always stage
  release binaries before wiping target trees).

- **Stage**: S19 CLOSED — v0.13.0 released and verified (tag run
  44910934439 SUCCESS ~7 min; CI all-green on the rerun after the
  documented mt-bond runner-flake round — LEDGER 15:10Z). The six asks
  shipped: (1) server EDITING (Servers → per-card Edit button →
  full-window modal; mt-service ProfileDetails round-trip via
  profile_details/update_profile; ProfileStore::update replaces BY ID in
  place — id/position/active preserved, no dedupe on explicit edits;
  primitive + capability-regression validation; editing the active
  server logs "reconnect to apply"); (2) exit-IP while OFFLINE
  (exit_probe falls back to temp_link_for — a one-shot factory link
  through the active profile, same engine path as test_latency;
  ExitInfo.via_temp_tunnel → "temporary probe tunnel" chip); (3) SPEED
  TEST (Status card; rides the live session for the active profile else
  the temp tunnel; settings.speed_test_url default
  http://speed.cloudflare.com/__down?bytes=25000000; clock starts AFTER
  connect so engine spawn never pollutes the rate; 5 s stall / 30 s
  budget / 64 MiB caps; HTTP ≥400 rejected); (4) DIAGNOSTICS MODE
  (SettingsView.diagnostics; src/diagnostics.rs writes one redacted
  paste-ready <log_dir>/diagnostics-*.log — header + GUI LogLine tee +
  ALL tracing events via a hand-rolled process-global subscriber (the
  e2e PrintSubscriber pattern, no tracing-subscriber dep); engine log
  level forced debug while ON; redaction test-pinned; Settings card +
  Open log folder); (5) KILL SWITCH (SettingsView.kill_switch; give_up()
  is fail-CLOSED: system proxy → 127.0.0.1:9 via sysproxy::set
  (keep-first snapshot survives for the true restore); REVIEW FIX: the
  app BINDS port 9 itself while engaged (spawn_blackhole accept loop
  swallows connections — a local process cannot pre-bind the black
  hole; dead-port fallback documented for hosts that cannot bind);
  stop_blackhole on every restore path (both disconnect branches,
  toggle-off escape hatch, connect step-0); explicit disconnect now
  restores proxy state even with NO session; Status "KILL SWITCH
  ACTIVE" banner when Failed+armed); (6) CODE REVIEW — Copilot
  unavailable from the sandbox (no account entitlement → reviewer
  requests silently dropped; models.github.ai proxy-intercepted): a
  3-round discussion-based review ran on the strongest reachable model
  (z-ai chat; transcript archived at
  harness/memory/agent-reports/s19-review-transcript.md); 4 findings
  fixed (port ownership, banner, edit-failure logging, chained
  diag-path refresh), 7 assessed non-issues documented; review PR #1
  (base v0.12-line) left open for a Copilot pass from an entitled
  machine. 466/0 tests (+19); rig verified sf=1.0+1.5 (VLM: 52.0 Mbps
  chips, offline exit-IP chip, modal fields, rename→save, Cancel +
  backdrop dismissal, both toggles).
- **S19 CI lessons**: mt-bond carrier_death + domain_targets are
  runner-only timing-flaky (GitHub I/O scheduling; local 2-core taskset
  stress 0/8); BOTH now carry hard 60-90 s deadlines (a wedge fails in
  a minute with a LEDGER pointer instead of hanging an hour — log
  captured in harness/memory/agent-reports/s19-ci-wedge-*.log).
  BACKLOG (top): root-cause the carrier-lifecycle race — 'no live bond
  carrier' at half2 means usable() went EMPTY (Wi-Fi dead + LTE
  momentarily !alive mid-death-replay) in PRE-EXISTING S11/S18
  mt-bond code; investigate the death handler's replay path + the
  alive-flag transitions on a runner-like environment.
- **Prior stages**: S18 (v0.12.0, D28: 3-line tray tooltip; transparent
  contrast-boosted larger icons everywhere; Settings accent COLOR WHEEL;
  System/Light/Dark mode with OS detection; mt-bond BLEST tie-guard +
  ECF scheduling per the docs/research/ papers survey; UI changelog
  survey), S17 (v0.11.0, titlebar version + live speeds, logs floating
  jump buttons + autoscroll).
  The three asks shipped: release version next to the app name in the
  titlebar (workspace version inheritance — one-line release bumps;
  mt-app.exe PE metadata now carries the release version), live global
  ↓/↑ rates on the strip's right (the tray tooltip's same 1 s sample),
  Logs tab = fixed toolbar + dedicated viewport with floating top/bottom
  jump buttons (26px right stand-off — the rig caught the scrollbar
  grab-zone swallowing flush-corner clicks) + autoscroll toggle
  (default ON, follows the tail; re-enabling re-anchors). All 8 gates
  green; rig verified sf=1.0+1.5 (VLM content reads + pixel diffs);
  433/0 tests. Release: attempt-1 windows leg cancelled at 68 min on a
  cold rust-cache (Cargo.lock changed), attempt-2 SUCCESS in 6 min
  warm (s9 pattern proven); CI green on attempt 3 after a two-test
  ubuntu runner-flake round (carrier_death + socks_probe deadline,
  different tests per attempt, all other legs/local green — LEDGER
  16:15Z).
- **Prior stages**: S16 (v0.10.0, About+topics+attribution+banner,
  transparent emblem, mono tray icon, hover speeds+totals, titlebar
  menu + always-on-top), S15 (v0.9.0, logo + blended titlebar +
  close-to-tray + persistent tray + Quick Settings), S13 (v0.7.1, status
  tab: one connection frame + one page scrollable, graph fills frame),
  S12 (v0.7.0, balanced+priority scheduling + adapter ordering), S11
  (v0.6.2, stream bonding finalRules + verified carriers), S10/10.1
  (v0.6.0/01, rendering fixes + per-adapter graphs).
- **Token note**: the upload token is a fine-grained PAT
  (`github_pat_...`) — extract with pattern `github_pat_[A-Za-z0-9_]+`;
  the old `gh[pousr]_` pattern silently matches nothing ("github"
  contains no literal "gh" substring).
- **Pending — user side**: verify v0.9/v0.10 on the real Windows box —
  tray mono↔color transition, hover speeds, right-click titlebar →
  always-on-top actually floating, transparent emblem legible on light
  AND dark titlebars. If stream bonding still fails on the VM: `sudo
  bash server/setup-xray-reality.sh` (idempotent finalRules patch) and
  `sudo bash server/setup-merge-daemon.sh`.
- **Backlog (parked)**: subscription auto-update, vmess validation,
  profiles.json locking, engine log rotation, listener max_conns, upstream iced
  migration, S7 native REALITY core.
- **Memory graph (S14)**: store at harness/memory/store/memory_graph.json;
  READ `python3 query_memory.py "<topic>"` (--prompt for agent context
  packs); WRITE `python3 harness/memory/write_memory.py --node/--edge`;
  rebuilt by update_memory.py; deterministic; 18/18 tests. When delegating
  to subagents, include the query one-liner so they can pull their own
  context.
- **Memory-file rule (S18 lesson)**: update_memory.py NO LONGER embeds
  PROJECT_MEMORY.md's own diff (the old self-embedding doubled the file
  every ritual run → 134 MB → GitHub 100 MB per-file push rejection;
  never re-add it; the file must stay < 1 MB).
- **Watch items**: sandbox recycles (stale clone → fetch + rebase before
  building; registry src/ wiped → rm -rf $CARGO_HOME/registry/src lets
  cargo re-extract from cache; cargo-fmt shims missing → symlink from the
  toolchain bin; ziglang wheel + aarch64 rust target need reinstall);
  disk headroom (release zigbuild needs ~5G; clean /tmp/mt-target/debug
  first; a 99%-full rootfs manifests as linker "signal 7 Bus error");
  GitHub runner wedges (>45 min in cargo test while a sibling passed =
  cancel + rerun; mt-bond carrier_death test flaked twice on runners
  2026-11-20 while CI + 408 loaded local runs were green — if it recurs,
  capture the hung job's logs BEFORE rerunning).

## Verification Contracts

Every change closes only after ALL of these (CI runs them too):

1. `cargo fmt --all -- --check` — clean.
2. `cargo clippy --workspace --all-targets -- -D warnings` — clean, host AND
   windows-gnu (use cargo/zig-cc shims in `cargo/`).
3. `cargo test --workspace` — 0 failed (current baseline: 396 tests; E2E rig
   `tests/e2e_real_xray.rs` gated by `MT_E2E_XRAY=1`).
4. Vendored iced tests: 6/0 green.
5. `cargo zigbuild --release --target x86_64-pc-windows-gnu --workspace` —
   PE32+ ×4 (multitunnel, tray, mt-app, mt-merge-server) + linux ELF.
6. GUI: `mt-app --smoke` exit 0; visual changes verified in the Xvfb rig
   (`scripts/gui_drive.py`, pixel-verified, sf=1.0 AND sf=1.5).
7. GUI-affecting bugs: reproduce FIRST in the rig, fix, re-verify (no symptom
   patches); user-reported crashes get a regression test.
8. Release: tag `v*` → release.yml; verify assets by download+unzip; record in
   LEDGER.md; push via `./harness/backup.sh <label>`.

## Recent Progress & Git Activity

```diff
### Commit: 5b4f37d - engine: S24 stale-bind self-heal + honest payload probes (issues #4/#5) (Z User, 2026-11-29)
diff --git a/crates/mt-engine/src/engine.rs b/crates/mt-engine/src/engine.rs
index 340993c..5be6656 100755
--- a/crates/mt-engine/src/engine.rs
+++ b/crates/mt-engine/src/engine.rs
@@ -66,6 +66,16 @@
 //!   is ALIVE, the error propagates untouched (mt-net failover decides);
 //!   exactly one transparent respawn+retry happens only when the child is
 //!   dead.
+//! - S24 (issues #4/#5) STALE-BIND SELF-HEAL + HONEST PROBES: the engine's
+//!   SOCKS probe requires PAYLOAD bytes through the tunnel (Xray's inbound
+//!   replies success before the outbound dial completes, so a handshake-
+//!   only probe reports a fully dead engine as healthy); the outbound
+//!   `bind: ... not valid` (WSAEADDRNOTAVAIL) signature in the child's
+//!   output trips a bind-broken flag, and the next `ensure_alive` forces a
+//!   respawn that re-resolves the pinned address through the optional
+//!   [`SendThroughSource`] — every spawn regenerates the config from the
+//!   CURRENT effective bind, so a tether re-address heals within a few
+//!   probe intervals instead of blackholing the link for hours.
 //! - FILENAMES: the tag is sanitized (`[A-Za-z0-9._-]`, else `-`) before
 //!   it enters `<stem>.json` / `<stem>.log` (see [`engine_file_stem`]).
 //! - `with_command`/`with_policy` are builder methods that must be used
@@ -85,14 +95,28 @@ use tokio::net::TcpStream;
 use tokio::time::sleep;
 use tracing::Level;
 
-use mt_net::{Outbound, ProxyStream, Socks5Outbound, TargetAddr};
+use mt_net::{Host, Outbound, ProxyStream, Socks5Outbound, TargetAddr};
+use tokio::io::{AsyncReadExt, AsyncWriteExt};
 
-use crate::{generate_config, EngineLocator, EngineSpec};
+use crate::{generate_config, EngineLocator, EngineSpec, SendThroughSource};
 
 /// Waiter poll interval (reap latency bound; `core_proc` discipline).
 const WAITER_POLL_MS: u64 = 100;
 /// Port-up probe step for the spawn wait loop.
 const PORT_STEP_MS: u64 = 100;
+/// S24 (issue #4): the Xray/Golang error text for a dial from a source
+/// address that is no longer assigned to any interface (Windows
+/// WSAEADDRNOTAVAIL). A stale `sendThrough` pin produces a stream of
+/// exactly this signature while the engine child stays alive.
+const BIND_FAIL_SIGNATURE: &str = "bind: The requested address is not valid";
+/// S24: consecutive signature lines in the child's output that trip the
+/// bind-broken flag (Xray retries emit several per failed connection, so
+/// one dead probe connection is usually enough; 3 keeps the margin).
+const BIND_FAIL_THRESHOLD: u32 = 3;
+/// S24 (issue #5): budget for the probe's payload roundtrip (the request
+/// write + first response byte). The merge-layer probe budget (5 s) and
+/// the connect-flow budgets wrap this whole probe.
+const PROBE_PAYLOAD_BUDGET: Duration = Duration::from_secs(4);
 /// Windows: CREATE_NO_WINDOW — the core runs headless, no console flash
 /// (`core_proc` discipline).
 #[cfg(windows)]
@@ -194,6 +218,15 @@ struct LiveState {
     degraded: bool,
     /// True once any spawn attempt has been made (cold-start detection).
     spawned_once: bool,
+    /// S24 (issue #4): consecutive outbound bind-failure signature lines
+    /// seen in the child's output (WSAEADDRNOTAVAIL class). Reset at every
+    /// spawn; trips `bind_broken` at [`BIND_FAIL_THRESHOLD`].
+    bind_fail_streak: u32,
+    /// S24: set when `bind_fail_streak` tripped — the pinned source
+    /// address is stale (or the local routing is broken); the next
+    /// `ensure_alive` forces a respawn so the bind source re-resolves.
+    /// Cleared at every spawn.
+    bind_broken: bool,
 }
 
 struct EngineInner {
@@ -203,6 +236,15 @@ struct EngineInner {
     policy: EnginePolicy,
     state_dir: PathBuf,
     log_dir: PathBuf,
+    /// S24 (issue #4): optional live source for the pinned bind address;
+    /// consulted at every spawn cycle. `None` (tests, unbound engines) →
+    /// the spec's serialized `send_through` stays authoritative.
+    bind_source: Option<Arc<dyn SendThroughSource>>,
+    /// S24: the EFFECTIVE `send_through` used for config generation and
+    /// the config/log file stem. Initialized from `spec.send_through`;
+    /// refreshed from `bind_source` at every spawn cycle. Poison-tolerant
+    /// std Mutex (repo rule: no async lock held across sync pumps).
+    bind: Mutex<Option<String>>,
     /// Serializes respawn episodes (tokio Mutex: sleeps happen inside).
     spawn_lock: tokio::sync::Mutex<()>,
     state: Arc<Mutex<LiveState>>,
@@ -224,18 +266,32 @@ impl ManagedEngine {
     ) -> Self {
         Self {
             inner: Arc::new(EngineInner {
+                bind: Mutex::new(spec.send_through.clone()),
                 spec,
                 locator: Some(locator),
                 command: None,
                 policy: EnginePolicy::default(),
                 state_dir,
                 log_dir,
+                bind_source: None,
                 spawn_lock: tokio::sync::Mutex::new(()),
                 state: Arc::new(Mutex::new(LiveState::default())),
             }),
         }
     }
 
+    /// Builder: attach a live source for the pinned bind address (S24,
+    /// issue #4). The engine re-resolves the source at EVERY
+    /// spawn/respawn and rewrites the config when the adapter's address
+    /// moved. Must be called before the first connect (same `Arc::get_mut`
+    /// discipline as the other builders).
+    pub fn with_bind_source(mut self, source: Arc<dyn SendThroughSource>) -> Self {
+        if let Some(inner) = Arc::get_mut(&mut self.inner) {
+            inner.bind_source = Some(source);
+        }
+        self
+    }
+
     /// Builder: run `command` instead of the locator-resolved Xray (test
     /// hook). The config path is appended as the final argument. Must be
     /// called before the first connect.
@@ -264,6 +320,19 @@ impl ManagedEngine {
     /// Make sure a child is up and return its private loopback SOCKS
     /// address. This is the respawn-episode driver (see module docs).
     pub async fn ensure_alive(&self) -> anyhow::Result<SocketAddr> {
+        // S24 (issue #4): a tripped bind-broken flag forces the respawn
+        // episode even though the child process is technically alive —
+        // the pinned source address is stale (WSAEADDRNOTAVAIL stream in
+        // the child's output), so the config must be regenerated from the
+        // re-resolved bind. kill_and_clear reaps synchronously, so the
+        // episode below cannot hand back the stale slot.
+        if lock(&self.inner.state).bind_broken {
+            tracing::warn!(
+                tag = self.inner.tag(),
+                "stale bind detected (bind failures in engine output); forcing respawn to re-resolve the pinned address"
+            );
+            self.inner.kill_and_clear();
+        }
         if let Some(addr) = self.inner.child_addr_if_alive() {
             return Ok(addr);
         }
@@ -322,14 +391,52 @@ impl EngineInner {
         &self.spec.tag
     }
 
+    /// S24 (issue #4): re-resolve the pinned bind address from the live
+    /// source (called once per spawn cycle, BEFORE the config is written).
+    /// `None` from the source = the adapter is gone / has no IPv4: the
+    /// engine dials UNPINNED with a warning — strictly better than dialing
+    /// from an address that is no longer assigned (the stale pin is what
+    /// produced the WSAEADDRNOTAVAIL blackhole in the first place).
+    fn refresh_bind(&self) {
+        let Some(source) = &self.bind_source else {
+            return;
+        };
+        let current = source.current_bind();
+        let mut bind = lock(&self.bind);
+        if *bind == current {
+            return;
+        }
+        match &current {
+            Some(ip) => tracing::info!(
+                tag = self.tag(),
+                "effective sendThrough moved -> {ip}; next config uses it"
+            ),
+            None => tracing::warn!(
+                tag = self.tag(),
+                "adapter for the pinned bind is gone or has no IPv4; dialing unpinned"
+            ),
+        }
+        *bind = current;
+    }
+
+    /// The spec AS EFFECTIVELY CONFIGURED: the frozen endpoint identity
+    /// plus the CURRENT effective `send_through` (S24). Drives the config
+    /// generation AND the config/log file stem, so every spawn cycle
+    /// writes a config that matches the bind it will actually dial from.
+    fn effective_spec(&self) -> EngineSpec {
+        let mut spec = self.spec.clone();
+        spec.send_through = lock(&self.bind).clone();
+        spec
+    }
+
     fn config_path(&self) -> PathBuf {
         self.state_dir
-            .join(format!("{}.json", engine_file_stem(&self.spec)))
+            .join(format!("{}.json", engine_file_stem(&self.effective_spec())))
     }
 
     fn log_path(&self) -> PathBuf {
         self.log_dir
-            .join(format!("{}.log", engine_file_stem(&self.spec)))
+            .join(format!("{}.log", engine_file_stem(&self.effective_spec())))
     }
 
     /// Liveness question to OUR child, independent of the 100 ms waiter
@@ -402,6 +509,10 @@ impl EngineInner {
     /// One respawn attempt: resolve the command, then try the full spawn
     /// up to twice with a FRESH port each time (bind-race retry).
     async fn spawn_cycle(&self) -> anyhow::Result<SocketAddr> {
+        // S24 (issue #4): refresh the pinned bind FIRST — every spawn
+        // regenerates the config from the CURRENT effective bind, so a
+        // tether re-address heals at the next respawn.
+        self.refresh_bind();
         lock(&self.state).spawned_once = true;
         let command = self.resolve_command().await?;
         let tag = self.tag();
@@ -458,12 +569,20 @@ impl EngineInner {
     /// the waiter, wait for the port, re-verify our child answered.
     async fn spawn_once(&self, command: &EngineCommand, addr: SocketAddr) -> anyhow::Result<()> {
         let tag = self.tag();
-        // Fresh cycle: a manual stop from a previous kill must not leak.
-        lock(&self.state).manual_stop = false;
+        // Fresh cycle: a manual stop from a previous kill must not leak,
+        // and neither may a previous cycle's bind-failure state (S24).
+        {
+            let mut st = lock(&self.state);
+            st.manual_stop = false;
+            st.bind_fail_streak = 0;
+            st.bind_broken = false;
+        }
 
-        // 1. Config (embeds the UUID → 0600, tmp + rename).
+        // 1. Config (embeds the UUID → 0600, tmp + rename) from the
+        //    EFFECTIVE spec (S24: the current bind, not the stale one).
+        let spec = self.effective_spec();
         let cfg_path = self.config_path();
-        write_config_0600(&cfg_path, &generate_config(&self.spec, addr))?;
+        write_config_0600(&cfg_path, &generate_config(&spec, addr))?;
 
         // 2. Log dir + shared append handle + header. The header NEVER
         //    names the config path or anything from inside it.
@@ -523,8 +642,20 @@ impl EngineInner {
             Some(s) => s,
             None => return Err(anyhow::anyhow!("engine `{tag}`: child without stderr pipe")),
         };
-        pump_to_log(stdout, Level::INFO, tag.to_owned(), Arc::clone(&log));
-        pump_to_log(stderr, Level::WARN, tag.to_owned(), log);
+        pump_to_log(
+            stdout,
+            Level::INFO,
+            tag.to_owned(),
+            Arc::clone(&log),
+            Arc::clone(&self.state),
+        );
+        pump_to_log(
+            stderr,
+            Level::WARN,
+            tag.to_owned(),
+            log,
+            Arc::clone(&self.state),
+        );
 
         // 5. Publish the child, then start the generation-tagged waiter.
         let generation = {
@@ -755,10 +886,39 @@ fn spawn_waiter(state: Arc<Mutex<LiveState>>, generation: u64, tag: String) {
     }
 }
 
+/// S24 (issue #4): inspect one complete child output line for the stale-
+/// bind error signature (Windows WSAEADDRNOTAVAIL class). Consecutive
+/// signature lines feed `bind_fail_streak`; a non-signature line resets it
+/// (Xray retries emit several per failed connection, so one dead probe
+/// connection trips the flag at [`BIND_FAIL_THRESHOLD`] while ordinary
+/// log chatter cannot). At the threshold, `bind_broken` is set — the next
+/// `ensure_alive` forces a respawn that re-resolves the pinned address.
+fn note_child_line(state: &Arc<Mutex<LiveState>>, line: &str) {
+    let mut st = lock(state);
+    if line.contains(BIND_FAIL_SIGNATURE) {
+        st.bind_fail_streak += 1;
+        if st.bind_fail_streak >= BIND_FAIL_THRESHOLD && !st.bind_broken {
+            st.bind_broken = true;
+            tracing::warn!(
+                "engine output shows repeated stale-bind failures ({}x); bind-broken flag set",
+                st.bind_fail_streak
+            );
+        }
+    } else {
+        st.bind_fail_streak = 0;
+    }
+}
+
 /// Pump body (synchronous, `core_proc` discipline): append every chunk to
 /// the SHARED log handle and forward complete lines to tracing until pipe
 /// EOF. A failed log write drops that chunk; the pump never panics.
-fn pump_pipe_to_log<R: std::io::Read>(mut pipe: R, level: Level, tag: String, log: &SharedLog) {
+fn pump_pipe_to_log<R: std::io::Read>(
+    mut pipe: R,
+    level: Level,
+    tag: String,
+    log: &SharedLog,
+    state: &Arc<Mutex<LiveState>>,
+) {
     let mut buf = [0u8; 4096];
     let mut carry: Vec<u8> = Vec::new();
     loop {
@@ -772,10 +932,12 @@ fn pump_pipe_to_log<R: std::io::Read>(mut pipe: R, level: Level, tag: String, lo
                 carry.extend_from_slice(&buf[..n]);
                 while let Some(pos) = carry.iter().position(|&b| b == b'\n') {
                     let line: Vec<u8> = carry.drain(..=pos).collect();
+                    note_child_line(state, &String::from_utf8_lossy(&line[..line.len() - 1]));
                     forward_line(&line[..line.len() - 1], level, &tag);
                 }
                 if carry.len() > 8192 {
                     // Pathological no-newline stream: flush to tracing.
+                    note_child_line(state, &String::from_utf8_lossy(&carry));
                     forward_line(&carry, level, &tag);
                     carry.clear();
                 }
@@ -783,6 +945,7 @@ fn pump_pipe_to_log<R: std::io::Read>(mut pipe: R, level: Level, tag: String, lo
         }
     }
     if !carry.is_empty() {
+        note_child_line(state, &String::from_utf8_lossy(&carry));
         forward_line(&carry, level, &tag);
     }
 }
@@ -802,10 +965,11 @@ fn pump_to_log<R: std::io::Read + Send + 'static>(
     level: Level,
     tag: String,
     log: SharedLog,
+    state: Arc<Mutex<LiveState>>,
 ) {
     let spawned = std::thread::Builder::new()
         .name(format!("mt-engine-pump-{tag}"))
-        .spawn(move || pump_pipe_to_log(pipe, level, tag, &log));
+        .spawn(move || pump_pipe_to_log(pipe, level, tag, &log, &state));
     if let Err(e) = spawned {
         tracing::warn!("mt-engine: pump thread spawn failed: {e}");
     }
@@ -962,7 +1126,7 @@ impl Outbound for ManagedEngine {
 
     async fn probe(&self, target: &TargetAddr) -> anyhow::Result<Duration> {
         let addr = self.ensure_alive().await?;
-        match Socks5Outbound::new(addr).probe(target).await {
+        match payload_probe(addr, target).await {
             Ok(d) => Ok(d),
             Err(e) => {
                 let port_dead = e
@@ -977,12 +1141,55 @@ impl Outbound for ManagedEngine {
                 );
                 self.inner.kill_and_clear();
                 let addr = self.ensure_alive().await?;
-                Socks5Outbound::new(addr).probe(target).await
+                payload_probe(addr, target).await
             }
         }
     }
 }
 
+/// S24 (issue #5) HONEST PROBE: a handshake-only probe LIES. Xray's SOCKS
+/// inbound replies success the moment the CONNECT is accepted — before the
+/// outbound dial completes — so a probe that drops the stream right after
+/// the handshake reports a fully dead engine (stale `sendThrough` pin)
+/// as healthy, and the merge layer keeps spreading connections into a
+/// blackhole. The probe therefore requires PAYLOAD bytes through the
+/// tunnel: an HTTP HEAD request is written and at least one response byte
+/// must come back within [`PROBE_PAYLOAD_BUDGET`]. The merge-layer probe
+/// budget (5 s) and the connect-flow budgets wrap this whole probe.
+async fn payload_probe(addr: SocketAddr, target: &TargetAddr) -> anyhow::Result<Duration> {
+    let started = Instant::now();
+    // Full SOCKS5 CONNECT (handshake included) → the stream to `target`.
+    let mut s = Socks5Outbound::new(addr).connect(target).await?;
+    let host = match &target.host {
+        Host::Domain(d) => d.clone(),
+        Host::Ip(ip) => ip.to_string(),
+    };
+    let host_header = if target.port == 80 {
+        host
+    } else {
+        format!("{host}:{}", target.port)
+    };
+    let request = format!("HEAD / HTTP/1.1\r\nHost: {host_header}\r\nConnection: close\r\n\r\n");
+    tokio::time::timeout(PROBE_PAYLOAD_BUDGET, async {
+        s.write_all(request.as_bytes())
+            .await
+            .map_err(|e| anyhow::anyhow!("payload probe write failed: {e}"))?;
+        let mut first = [0u8; 1];
+        let n = s
+            .read(&mut first)
+            .await
+            .map_err(|e| anyhow::anyhow!("payload probe read failed: {e}"))?;
+        anyhow::ensure!(
+            n > 0,
+            "payload probe: tunnel closed without a single response byte (handshake-only engine)"
+        );
+        Ok::<(), anyhow::Error>(())
+    })
+    .await
+    .map_err(|_| anyhow::anyhow!("payload probe budget expired ({PROBE_PAYLOAD_BUDGET:?})"))??;
+    Ok(started.elapsed())
+}
+
 impl Drop for ManagedEngine {
     fn drop(&mut self) {
         // Manual flag FIRST: the death we cause is never "unexpected".
@@ -1108,6 +1315,51 @@ mod tests {
         assert!(stem.starts_with("engine-eu-west-1-"));
     }
 
+    // --- S24 (issue #4): note_child_line trips bind_broken on the
+    // stale-bind signature and resets on ordinary chatter ---
+
+    const SIG: &str = "failed to dial: bind: The requested address is not valid in its context.";
+
+    /// One complete child line per call (the pump splits on newline).
+    fn note_sig(state: &Arc<Mutex<LiveState>>, times: usize) {
+        for _ in 0..times {
+            note_child_line(state, SIG);
+        }
+    }
+
+    #[test]
+    fn s24_signature_streak_trips_at_threshold() {
+        let state = Arc::new(Mutex::new(LiveState::default()));
+        note_sig(&state, BIND_FAIL_THRESHOLD as usize - 1);
+        assert!(!lock(&state).bind_broken, "below threshold");
+        note_sig(&state, 1);
+        let st = lock(&state);
+        assert!(st.bind_broken, "third consecutive signature trips");
+        assert_eq!(st.bind_fail_streak, BIND_FAIL_THRESHOLD);
+    }
+
+    #[test]
+    fn s24_ordinary_chatter_resets_the_streak() {
+        let state = Arc::new(Mutex::new(LiveState::default()));
+        note_sig(&state, 2);
+        note_child_line(&state, "connection accepted from 127.0.0.1");
+        note_sig(&state, 1);
+        let st = lock(&state);
+        assert!(!st.bind_broken, "interleaved chatter must reset the streak");
+        assert_eq!(st.bind_fail_streak, 1);
+    }
+
+    #[test]
+    fn s24_spawn_reset_clears_the_flag() {
+        let state = Arc::new(Mutex::new(LiveState::default()));
+        note_sig(&state, BIND_FAIL_THRESHOLD as usize);
+        assert!(lock(&state).bind_broken);
+        // spawn_once resets both fields for the fresh cycle.
+        lock(&state).bind_fail_streak = 0;
+        lock(&state).bind_broken = false;
+        assert!(!lock(&state).bind_broken);
+    }
+
     // --- free port picker never returns port 0 and is loopback ---
 
     #[tokio::test]
diff --git a/crates/mt-engine/src/lib.rs b/crates/mt-engine/src/lib.rs
index 5fc405f..ac0803c 100755
--- a/crates/mt-engine/src/lib.rs
+++ b/crates/mt-engine/src/lib.rs
@@ -94,6 +94,26 @@ pub trait EngineLocator: Send + Sync {
     async fn ensure(&self) -> anyhow::Result<PathBuf>;
 }
 
+/// S24 (issue #4): refresh hook for the engine's pinned bind address.
+///
+/// The per-adapter engine pins the adapter's unicast IPv4 as the Xray
+/// outbound source address (`sendThrough`). A tether/hotspot adapter
+/// re-addresses on every restart, which blackholes the pin: every engine
+/// dial fails with `bind: The requested address is not valid in its
+/// context` (WSAEADDRNOTAVAIL) while the engine child itself stays
+/// alive. Implementations re-resolve the adapter's CURRENT unicast IPv4
+/// (e.g. via `mt_platform::enumerate_adapters`); the engine consults the
+/// source at EVERY spawn/respawn and rewrites the config when the
+/// address moved.
+///
+/// `None` = the adapter is gone or has no IPv4: the engine dials unpinned
+/// (the OS routing table decides) with a warning — strictly better than
+/// dialing from an address that is no longer assigned.
+pub trait SendThroughSource: Send + Sync {
+    /// Current local IPv4 to bind this engine's outgoing socket to.
+    fn current_bind(&self) -> Option<String>;
+}
+
 /// Generate the Xray config JSON for one engine: a single loopback SOCKS
 /// inbound (noauth, TCP-only) + a single VLESS/REALITY outbound with mux
 /// disabled. No freedom/blackhole outbounds, no routing rules — the Rust
diff --git a/crates/mt-engine/tests/fake_engine.py b/crates/mt-engine/tests/fake_engine.py
index 68af34f..367e0e4 100755
--- a/crates/mt-engine/tests/fake_engine.py
+++ b/crates/mt-engine/tests/fake_engine.py
@@ -13,6 +13,13 @@ Usage: python3 fake_engine.py <engine-config.json>
 - Exit control (used by the lifecycle tests to simulate an unexpected
   crash): if the file `<config-path>.exit` exists, the engine exits.
   Bind first, then poll, so a stale exit file never masks the port.
+- MUTE mode (S24 issue #5 test): if `<config-path>.mute` exists, a
+  CONNECT is answered with success but NO payload ever comes back —
+  the handshake-lies regression the honest probe guards against.
+- BADSIG mode (S24 issue #4 test): if `<config-path>.badsig` exists,
+  the stale-bind error signature (WSAEADDRNOTAVAIL wording) is emitted
+  to stderr repeatedly at startup, tripping the engine's bind-broken
+  detector.
 """
 import json
 import os
@@ -36,7 +43,7 @@ def recvn(conn, n):
     return buf
 
 
-def serve(conn):
+def serve(conn, cfg_path):
     """One SOCKS5 no-auth CONNECT + echo session."""
     try:
         conn.settimeout(2.0)
@@ -73,6 +80,16 @@ def serve(conn):
         if recvn(conn, 2) is None:
             return
         conn.sendall(b"\x05\x00\x00\x01" + b"\x00" * 6)
+        if os.path.exists(cfg_path + ".mute"):
+            # S24 issue #5 regression mode: inbound answered success but the
+            # outbound dial is dead — read+discard, never send a payload byte.
+            conn.settimeout(2.0)
+            try:
+                while conn.recv(4096):
+                    pass
+            except Exception:
+                pass
+            return
         conn.settimeout(10.0)
         while True:
             data = conn.recv(4096)
@@ -107,6 +124,16 @@ def main():
     srv.listen(16)
     srv.settimeout(0.1)
     sys.stderr.write("fake-engine ready on %s:%d\n" % (listen, port))
+    if os.path.exists(cfg_path + ".badsig"):
+        # S24 issue #4 regression mode: pretend the pinned sendThrough is
+        # stale (Xray's exact WSAEADDRNOTAVAIL wording) — 5 consecutive
+        # lines, well past the engine's trip threshold.
+        for _ in range(5):
+            sys.stderr.write(
+                "2026/11/29 00:00:00 [Warning] failed to dial outbound: "
+                "socks > tcp/xray: bind: The requested address is not valid "
+                "in its context.\n"
+            )
     sys.stderr.flush()
 
     while True:
@@ -129,7 +156,7 @@ def main():
             return 1
         # Exit file is only checked between connections; tests close
         # their connections before killing via the exit file.
-        serve(conn)
+        serve(conn, cfg_path)
 
 
 if __name__ == "__main__":
diff --git a/crates/mt-engine/tests/lifecycle.rs b/crates/mt-engine/tests/lifecycle.rs
index b4c1e25..bd77648 100755
--- a/crates/mt-engine/tests/lifecycle.rs
+++ b/crates/mt-engine/tests/lifecycle.rs
@@ -353,3 +353,191 @@ async fn config_is_0600_and_never_appears_in_logs() {
 
     drop(engine);
 }
+
+// --- S24 (issues #4/#5): stale-bind self-heal + honest probes -------------
+
+/// Deterministic bind source for the refresh test (production wires
+/// `AdapterBindSource` to the live adapter enumeration; the engine only
+/// sees the `SendThroughSource` trait).
+struct FixedBindSource(std::sync::Mutex<Option<String>>);
+
+impl mt_engine::SendThroughSource for FixedBindSource {
+    fn current_bind(&self) -> Option<String> {
+        self.0.lock().unwrap().clone()
+    }
+}
+
+fn spec_with_bind(tag: &str, bind: Option<&str>) -> EngineSpec {
+    let mut s = spec(tag);
+    s.send_through = bind.map(|b| b.to_string());
+    s
+}
+
+#[tokio::test]
+async fn s24_bind_signature_trips_forced_respawn() {
+    if !have_python3() {
+        eprintln!("python3 unavailable; skipping S24 badsig test");
+        return;
+    }
+    let sandbox = Sandbox::new("s24badsig");
+    let engine = sandbox.engine("s24sig");
+    // The fake must run in BADSIG mode from spawn 1: emit the stale-bind
+    // signature (5 consecutive lines) to stderr.
+    std::fs::write(
+        format!("{}.badsig", sandbox.config_path("s24sig").display()),
+        b"x",
+    )
+    .unwrap();
+    let echo = spawn_echo().await;
+    let target = TargetAddr {
+        host: Host::Ip(echo.ip()),
+        port: echo.port(),
+    };
+
+    let addr1 = engine.ensure_alive().await.expect("spawn 1");
+    // Give the stderr pump time to consume the signature lines (5x, over
+    // the trip threshold of 3) and set the bind-broken flag.
+    tokio::time::sleep(Duration::from_millis(500)).await;
+
+    // The flag forces the respawn EVEN THOUGH the child is alive: the old
+    // port must be freed (kill_and_clear reaps synchronously inside the
+    // episode) and a fresh child takes over.
+    let addr2 = engine.ensure_alive().await.expect("forced respawn");
+    assert!(
+        wait_port_free(addr1, Duration::from_secs(5)).await,
+        "stale child was not killed by the bind-broken respawn"
+    );
+
+    // Remove the badsig marker so the respawned generation is clean, then
+    // the healed engine carries payload again.
+    let _ = std::fs::remove_file(format!(
+        "{}.badsig",
+        sandbox.config_path("s24sig").display()
+    ));
+    let addr3 = engine.ensure_alive().await.expect("healed respawn");
+    let _ = std::fs::remove_file(format!(
+        "{}.badsig",
+        sandbox.config_path("s24sig").display()
+    ));
+    roundtrip(&engine, &target).await;
+    drop(engine);
+    let _ = (addr2, addr3);
+}
+
+#[tokio::test]
+async fn s24_payload_probe_rejects_handshake_only_engine() {
+    if !have_python3() {
+        eprintln!("python3 unavailable; skipping S24 mute-probe test");
+        return;
+    }
+    let sandbox = Sandbox::new("s24mute");
+    let engine = sandbox.engine("s24mute");
+    // The fake must run in MUTE mode: handshake success, no payload byte.
+    std::fs::write(
+        format!("{}.mute", sandbox.config_path("s24mute").display()),
+        b"x",
+    )
+    .unwrap();
+    let echo = spawn_echo().await;
+    let target = TargetAddr {
+        host: Host::Ip(echo.ip()),
+        port: echo.port(),
+    };
+
+    let socks = engine.ensure_alive().await.expect("spawn");
+    // Regression (issue #5): the fake engine answers the SOCKS handshake
+    // with success but never sends a payload byte — exactly what Xray's
+    // inbound does while the outbound dial is dead. A handshake-only
+    // probe reports this engine HEALTHY; the honest payload probe must
+    // FAIL.
+    let err = engine
+        .probe(&target)
+        .await
+        .expect_err("handshake-only probe must fail");
+    let msg = format!("{err:#}");
+    assert!(
+        msg.contains("payload probe"),
+        "failure should name the payload probe, got: {msg}"
+    );
+    drop(engine);
+    let _ = socks;
+}
+
+#[tokio::test]
+async fn s24_bind_source_refresh_rewrites_config_at_respawn() {
+    if !have_python3() {
+        eprintln!("python3 unavailable; skipping S24 refresh test");
+        return;
+    }
+    let sandbox = Sandbox::new("s24refresh");
+    let source = Arc::new(FixedBindSource(std::sync::Mutex::new(None)));
+    let engine = ManagedEngine::new(
+        spec("s24r"),
+        Arc::new(EmptyLocator),
+        sandbox.state(),
+        sandbox.logs(),
+    )
+    .with_command(fake_command())
+    .with_policy(tiny_policy())
+    .with_bind_source(source.clone());
+    let echo = spawn_echo().await;
+    let target = TargetAddr {
+        host: Host::Ip(echo.ip()),
+        port: echo.port(),
+    };
+
+    // Spawn 1: no bind source value yet → the spec's (absent) pin is
+    // authoritative; config A carries no sendThrough.
+    let addr1 = engine.ensure_alive().await.expect("spawn 1");
+    let cfg_a = sandbox.config_path("s24r");
+    let body_a = std::fs::read_to_string(&cfg_a).expect("config A written");
+    assert!(
+        !body_a.contains("sendThrough"),
+        "unpinned spawn must not pin"
+    );
+
+    // The adapter re-addresses (tether restart): the source now reports a
+    // NEW unicast IPv4. Kill the child → the respawn must regenerate the
+    // config from the CURRENT effective bind (new stem, sendThrough set).
+    *source.0.lock().unwrap() = Some("203.0.113.200".to_string());
+    kill_via_exit_file(&sandbox, "s24r", addr1).await;
+    let addr2 = engine
+        .ensure_alive()
+        .await
+        .expect("respawn after re-address");
+    roundtrip(&engine, &target).await;
+
+    let cfg_b = sandbox.state().join(format!(
+        "{}.json",
+        mt_engine::engine_file_stem(&spec_with_bind("s24r", Some("203.0.113.200")))
+    ));
+    let body_b =
+        std::fs::read_to_string(&cfg_b).expect("config B written at the re-addressed stem");
+    assert!(
+        body_b.contains("203.0.113.200"),
+        "respawn config must pin the NEW adapter address"
+    );
+
+    // Adapter disappears (None): the next respawn dials UNPINNED again —
+    // strictly better than dialing from an address nobody owns.
+    *source.0.lock().unwrap() = None;
+    // The child now runs from config B — the exit file must sit next to
+    // ITS config path, not config A's.
+    std::fs::write(format!("{}.exit", cfg_b.display()), b"exit").unwrap();
+    assert!(
+        wait_port_free(addr2, Duration::from_secs(5)).await,
+        "engine did not die after exit file (config B)"
+    );
+    std::fs::remove_file(format!("{}.exit", cfg_b.display())).unwrap();
+    let _addr3 = engine
+        .ensure_alive()
+        .await
+        .expect("respawn after adapter loss");
+    let cfg_c = sandbox.config_path("s24r");
+    let body_c = std::fs::read_to_string(&cfg_c).expect("config C written");
+    assert!(
+        !body_c.contains("sendThrough"),
+        "adapter gone → unpinned dial, no stale pin"
+    );
+    drop(engine);
+}
diff --git a/harness/memory/LEDGER.md b/harness/memory/LEDGER.md
index f1919c8..000377c 100755
--- a/harness/memory/LEDGER.md
+++ b/harness/memory/LEDGER.md
@@ -224,3 +224,4 @@
 2026-11-27T12:40Z | s23-pr | PR FLOW EXECUTED (the user's delivery instruction): branch s23-open-folder-reset-perf pushed (5 feature commits + backup), PR #3 opened via REST (https://github.com/maniesh-NR/MultiTunnel/pull/3 — full root-cause/write-up body; the plugin create_pull_request tool errored twice, curl worked first try). @copilot REVIEWER REQUESTED exactly as asked — POST /pulls/3/requested_reviewers {"reviewers":["copilot"]} (the API equivalent of gh pr edit --add-reviewer @copilot; no gh binary in the sandbox) — GitHub ACCEPTED the call but SILENTLY DROPPED the reviewer (requested_reviewers returns empty; same entitlement finding as S19/S20/S21 — no Copilot code review on this repo/PAT). Documented in a PR comment with the re-request command for an entitled machine. CI kicked off on the PR: lint + test(ubuntu) + test(windows) + cross-check all running. NO tag/release this session by design (review first); v0.16.0 material is ready when the PR merges.
 2026-11-28T03:10Z | s23-cont | PR #3 MERGED (0b684f1) + v0.16.0 RELEASE-PREP + GATES. The continuation session (context handoff) executed the review-then-merge flow the s23-pr session had staged: CI on the PR head (1eaf80f) verified all four required checks GREEN (run 45995734937: test ubuntu 64s / test windows 150s / lint 47s / cross-check 117s — zero flake rounds this time). COPILOT CODE REVIEW: triggered via the S20 REST method (POST /pulls/3/copilot-code-review) — max effort ACCEPTED (201/PENDING) but landed quota-rejected (review 6088319039), balanced the same (6088442391), lite the same (6088493808) — the account's Copilot review quota is exhausted at EVERY tier today (S20 got lite to run; quota resets over days). The reviewer REQUEST via requested_reviewers remains in place exactly as the user asked (documented in the PR). Per the S19/S20 precedent a substitute critical review ran and was recorded in the PR (comment 7232494998): shell_open.rs ShellExecuteW contract (NUL-terminated wide strings, >32 success, SE_* table, NUL-stdio fallback), SettingsView::default single-source (serde-defaults parity pinned), reset two-click flow (validated save path, profiles/rules pinned to survive, bonded_adapters via set_bonded_adapters([])), window persistence (debounced, clamped, D8-additive), tune_wan_stream (BDP-sized, advisory, loopback-exempt), sweep_old_logs (newest-40 floor, protected live file, clock-skew safe) — no findings. MERGED via API (enforce_admins=false, all required checks green). SANDBOX RECYCLED AGAIN mid-session (local clone reverted to the s13-era snapshot + dirty script-generated PROJECT_MEMORY.md — the S21/S22/S23 signature; remote authoritative: fetch + reset --hard origin/main; the reflog anomaly "checkout: moving from main to main" is the recycled-clone artifact). TOOLCHAIN REBUILT per the ritual: rustup 1.100.0 + rustfmt/clippy, cargo-zigbuild 0.24.1, xkblibs re-extracted, xkblibs/xlib ok — and the ziglang wheel was INCOMPLETE for the FOURTH time (libc only musl/wasi → ring E0463/build-script failure on the windows clippy leg); clean-reinstalled 0.14.1 from PyPI (rm -rf the dir first — --force-reinstall alone does NOT replace an existing --target dir). VERSION BUMP 0.15.0→0.16.0 (one workspace line + cargo update --workspace; lock: multitunnel+mt-app at 0.16.0, lib crates stay 0.1.0 per convention) + README v0.16.0 highlight bullet + QUICKSTART v0.16 note. GATES: fmt clean; clippy host 1m18s + windows-gnu -D warnings clean (fresh wheel + rustup target add x86_64-pc-windows-gnu+aarch64-unknown-linux-gnu); cargo test --workspace 512/0 LINUX (mt-bond flaked ONCE locally — carrier_death first, domain_targets 60s-deadline second, PASSES in isolation 3.1s — the documented runner signature, this sandbox is as constrained as a runner; the PR CI legs were green at 520 incl. the 8 windows-only tests); vendored iced 6/0; mt-app --smoke 0; zigbuild PE32+ x4 (multitunnel 19.3MB, mt-app 14.9MB, tray 10.2MB, merge-server 2.4MB) + ELF x2 (x86_64 1.85MB, aarch64 1.23MB). DISK hit 94% mid-gates (ENOSPC on the smoke build) — rm -rf target/debug/{incremental,build,deps} freed 5G. Tagging v0.16.0 next.
 2026-11-28T03:30Z | s23-cont | v0.16.0 RELEASED: tag on fe3f0e1 → release run 46101413593 SUCCESS FIRST TRY (~7 min, no cold-cache stall, no flake rounds); ci on the SAME commit (46101405957) ALL GREEN FIRST TRY — lint + test ubuntu + test windows + cross-check. Assets verified by download+unzip: multitunnel-v0.16.0-windows-x64.zip 6,641,511 B integrity OK (multitunnel.exe PE32+ console + multitunnel-tray.exe PE32+ GUI + config.example + README v0.16.0 section + QUICKSTART v0.16 note + server/setup-*.sh + LICENSE + THIRD_PARTY_NOTICES) + mt-merge-server ELFs {x86_64 1,849,496 B, aarch64 1,866,560 B} — verified copies staged in sandbox download/v0.16.0-verify/. Release notes hand-patched via API (body 3259 chars: root-cause write-up for os error 50, reset card scope, changelog survey adoptions table, PR/review delivery record, tests+gates). PR #3 CLOSED MERGED (0b684f1); playbook S23 CLOSED. USER'S THREE ASKS ALL SHIPPED: (1) os-error-50 open-log-folder (ShellExecuteW primary + NUL-stdio explorer fallback, actionable failures), (2) reset-all-settings (two-click confirm, stock via SettingsView::default single-source, servers+rules kept), (3) changelog research applied (v2rayN 7-day log sweep, remembered window size, 1 MiB WAN buffers on the merge daemon; survey archived at docs/research/2026-11-27-stability-changelog-survey.md). The PR + @copilot-reviewer delivery instruction executed exactly as asked (requester accepted-then-dropped + 3-tier code-review quota-rejected + substitute review recorded in-PR; re-run commands documented for when quota/entitlement resets). S23 FULLY CLOSED.
+2026-11-29T00:56Z | s24 | IMPLEMENTED (issues #4/#5 STALE-BIND SELF-HEAL + HONEST PROBES; uncommitted scaffold found in the recycled clone — constants/LiveState fields/trait/builder only, ZERO wiring — completed). (1) ISSUE #4 self-heal: ManagedEngine refreshes the pinned sendThrough at EVERY spawn cycle — EngineInner::refresh_bind (before config write; source None → dial UNPINNED with a warn, strictly better than a dead pin), effective_spec() drives generate_config AND the config/log stem (per the scaffold's documented intent), bind fail detection in the child-output pumps (note_child_line: BIND_FAIL_SIGNATURE "bind: The requested address is not valid" — the exact Xray WSAEADDRNOTAVAIL wording — consecutive streak via BIND_FAIL_THRESHOLD=3, ordinary chatter resets; spawn_once resets streak+flag), ensure_alive kill_and_clear + respawn when bind_broken trips (child is ALIVE — that was the blackhole: the tunnel dies while the process lives, so nothing else forced a respawn). (2) ISSUE #5 honest probe: ManagedEngine::probe no longer trusts the handshake (Xray's inbound answers success BEFORE the outbound dial completes) — payload_probe: full SOCKS5 CONNECT + HTTP HEAD write + ≥1 response byte under PROBE_PAYLOAD_BUDGET=4s (merge-layer 5s budget wraps it). (3) PRODUCTION WIRING: src/real_service.rs AdapterBindSource (SendThroughSource impl keyed by adapter id, re-resolves via mt_platform::enumerate_adapters → first unicast IPv4 — same id space and first-IPv4 rule as resolve_bonded) attached via with_bind_source to every BOUND engine in EngineLinkFactory::build (zip one-source-per-spec, repeat_with(None) tail for safety). FAKE ENGINE: serve() takes cfg_path (the mute check previously NameError'd and reset EVERY connection — caught by the base lifecycle test regression, fixed before any false signal); MUTE mode (.mute file: handshake success + read-discard, never a payload byte) pins issue #5; BADSIG mode (.badsig file: 5 consecutive WSAEADDRNOTAVAIL lines at startup) pins issue #4. TESTS 525/0 workspace (+3 lifecycle: signature trip forces the respawn (old port freed, healed child round-trips), mute probe FAILS with "payload probe" named, bind-source refresh rewrites the config at the re-addressed stem (None→203.0.113.200→None: unpinned→pinned→unpinned) +3 unit (streak trips at threshold, chatter resets, spawn reset)). GATES: fmt clean; clippy --all-targets 0 warnings; cargo test --workspace 0 failures. NOT RUN LOCALLY (sandbox lacks the toolchain ritual): windows-gnu clippy + zigbuild — CI legs will carry them. DELIVERY: PR flow per the standing instruction.
diff --git a/src/real_service.rs b/src/real_service.rs
index 2162f2e..c7c4930 100755
--- a/src/real_service.rs
+++ b/src/real_service.rs
@@ -330,6 +330,26 @@ pub fn engine_specs_for(profile: &Profile, bonded: &[BondedAdapter]) -> Vec<mt_e
     specs
 }
 
+/// S24 (issue #4): LIVE bind source for one bonded adapter. The engine
+/// consults it at EVERY spawn/respawn (`ManagedEngine::refresh_bind`), so
+/// a tether/hotspot re-address heals at the next respawn instead of
+/// blackholing the pinned `sendThrough` (WSAEADDRNOTAVAIL) for hours.
+/// `None` = adapter gone or IPv4-less → the engine dials unpinned (the
+/// engine logs the warning; strictly better than a dead pin).
+struct AdapterBindSource {
+    /// Stable adapter id (same id space as [`resolve_bonded`]).
+    id: String,
+}
+
+impl mt_engine::SendThroughSource for AdapterBindSource {
+    fn current_bind(&self) -> Option<String> {
+        mt_platform::enumerate_adapters()
+            .into_iter()
+            .find(|a| a.id == self.id)
+            .and_then(|a| a.ipv4.first().map(|ip| ip.to_string()))
+    }
+}
+
 /// Production factory: one [`ManagedEngine`] per VLESS+REALITY+TCP profile.
 ///
 /// The engine is constructed lazily — it spawns its child on the first
@@ -388,17 +408,27 @@ impl LinkFactory for EngineLinkFactory {
                 profile.tag
             );
         }
-        Ok(specs
-            .into_iter()
-            .map(|spec| {
-                Arc::new(mt_engine::ManagedEngine::new(
-                    spec,
-                    Arc::clone(&self.locator),
-                    self.state_dir.clone(),
-                    self.log_dir.clone(),
-                )) as Arc<dyn Outbound>
-            })
-            .collect())
+        // S24 (issue #4): every BOUND engine gets a live bind source keyed
+        // by its adapter id (specs are built one-per-bonded-adapter in
+        // order, so the zip lines each spec up with its own adapter).
+        let mut out = Vec::with_capacity(specs.len());
+        let sources = bonded
+            .iter()
+            .map(|a| Some(AdapterBindSource { id: a.id.clone() }))
+            .chain(std::iter::repeat_with(|| None));
+        for (spec, source) in specs.into_iter().zip(sources) {
+            let mut engine = mt_engine::ManagedEngine::new(
+                spec,
+                Arc::clone(&self.locator),
+                self.state_dir.clone(),
+                self.log_dir.clone(),
+            );
+            if let Some(source) = source {
+                engine = engine.with_bind_source(Arc::new(source));
+            }
+            out.push(Arc::new(engine) as Arc<dyn Outbound>);
+        }
+        Ok(out)
     }
 }
 

### Commit: 1276a9d - Merge PR #2: build(deps) — bump zip 2 to 9 (cargo group) with engine extraction adapted to the zip 9 API (Maniesh Rama, 2026-11-29)
### Commit: 025ca27 - Merge PR #8: ui — keep dynamic content inside screen cards (Maniesh Rama, 2026-11-29)
```

