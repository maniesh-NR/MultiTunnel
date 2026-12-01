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

- **Stage**: S24 CLOSED — stale-bind self-heal + honest payload
  probes, from the 2026-11-28 [Ethernet 4] log diagnosis. Two issues
  opened (#4 stale SendThroughSource pin: tether re-address →
  WSAEADDRNOTAVAIL dial storm, ~7 min, 1109 bind failures in log
  3d35aa8d; respawn replayed stale config 93e0290c. #5 per-link probe
  reported ok=true while the probed engine had 0% successful dials —
  handshake liveness ≠ data path). Fix merged as PR #9 (merge commit
  4a973b3, issues #4/#5 auto-closed):
  refresh_bind/effective_spec regenerate the config from the CURRENT
  adapter address at every spawn (adapter gone → unpinned dial, not a
  dead pin); child-output pumps trip bind_broken on the WSAEADDRNOTAVAIL
  signature (3 consecutive lines, chatter resets); ensure_alive forces
  respawn even with a live child (the blackhole window); probe now
  demands payload bytes through the tunnel (HTTP HEAD roundtrip, 4 s
  budget); real_service wires AdapterBindSource into every bound
  engine. 6 new lifecycle tests (fake_engine MUTE/BADSIG modes).
  Gates: fmt, clippy host -D warnings, workspace 518/0 local; CI all
  four required checks green (ubuntu leg flaked ONCE on the documented
  domain_targets runner flake — rerun-failed-jobs ritual, second run
  green). RELEASED as v0.17.0 (see below). USER-SIDE VERIFY: run the
  tether, let it re-address (or toggle USB), watch the link self-heal
  in the Status graph instead of blackholing; a dead data path should
  now flip the link health within one probe cycle.
- **Release**: v0.17.0 SHIPPED & VERIFIED (2026-11-29T09:40Z, tag on
  cae3f87, release id 462230566, run 46247548516 SUCCESS first try
  both legs; ci on main green same-commit). Ships everything since
  v0.16.0: S24 self-heal + honest probes (PR #9), UI PRs #6/#7/#8,
  zip 2→9 (PR #2). Assets download-verified: windows zip 6,673,401 B
  integrity OK (multitunnel.exe + tray PE32+ x64 + 7 files), merge
  daemons x86_64 1,849,496 B / aarch64 1,866,560 B; verified copies
  in /home/z/my-project/download/v0.17.0-verify/; release notes
  hand-patched via API. Note: another sandbox recycle hit before
  release prep (scripts/ reset to Nov-19 era — mt_env.sh lost,
  recreated; /tmp/my-project/tools survived; /tmp/mt-target cache
  lost; remote URL re-tokened).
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
### Commit: b5bf3b0 - Merge PR #13: S25 — harden Windows TCP port-exclusion detection and listener validation (supersedes #12, fixes the open-PR review findings) (Maniesh Rama, 2026-12-01)
### Commit: 3845ff9 - fix: review follow-up — separator-anchored exclusion parser, one-Apply-at-a-time, injected netsh pipeline (Z User, 2026-12-01)
diff --git a/crates/mt-app/src/app.rs b/crates/mt-app/src/app.rs
index 32c3883..692d387 100755
--- a/crates/mt-app/src/app.rs
+++ b/crates/mt-app/src/app.rs
@@ -680,6 +680,14 @@ pub struct App {
     pub excluded_tcp_port_ranges: Option<Result<Vec<TcpPortRange>, String>>,
     /// A Windows TCP exclusion scan is currently running.
     pub checking_tcp_port_ranges: bool,
+    /// A replacement-port Apply is in flight END TO END (its re-scan,
+    /// validation, occupied-probe and persistence — until the save
+    /// confirmation or a terminal failure). While set, a second Apply
+    /// (double-click, the other listener, an edited value) and a fresh
+    /// Check are dropped: two concurrent persists would race their
+    /// settings snapshots and could land them out of order. The disabled
+    /// Apply/Check buttons make the drop visible instead of silent.
+    pub port_replacement_in_flight: bool,
     /// Replacement port text for each local listener.
     pub socks_port_replacement: String,
     pub http_port_replacement: String,
@@ -836,6 +844,7 @@ impl App {
             settings_status: None,
             excluded_tcp_port_ranges: None,
             checking_tcp_port_ranges: false,
+            port_replacement_in_flight: false,
             socks_port_replacement: String::new(),
             http_port_replacement: String::new(),
             socks_port_combo: iced::widget::combo_box::State::new(Vec::new()),
@@ -1686,6 +1695,9 @@ impl App {
                 }
             },
             Message::PortReplacementSaved(kind, port, result) => {
+                // The whole Apply operation is over (persisted or failed) —
+                // a new Apply/Check may start.
+                self.port_replacement_in_flight = false;
                 let label = match kind {
                     LocalPortKind::Socks => "SOCKS",
                     LocalPortKind::Http => "HTTP",
@@ -1711,7 +1723,7 @@ impl App {
                 }
             }
             Message::CheckExcludedTcpPorts => {
-                if self.checking_tcp_port_ranges {
+                if self.checking_tcp_port_ranges || self.port_replacement_in_flight {
                     return iced::Task::none();
                 }
                 self.checking_tcp_port_ranges = true;
@@ -1747,10 +1759,15 @@ impl App {
                 // Never trust the cached scan: exclusion ranges shift across
                 // reboots, so EVERY apply re-runs the scan first. A failure
                 // here must NOT fall through to saving the replacement.
-                if self.checking_tcp_port_ranges {
+                // One Apply runs at a time, END TO END: a second Apply (or a
+                // Check) while this one is still between its re-scan and the
+                // save confirmation is dropped — two concurrent persists
+                // would race their settings snapshots.
+                if self.checking_tcp_port_ranges || self.port_replacement_in_flight {
                     return iced::Task::none();
                 }
                 self.checking_tcp_port_ranges = true;
+                self.port_replacement_in_flight = true;
                 self.port_exclusion_status =
                     Some("Re-checking Windows TCP port exclusions…".into());
                 let svc = Arc::clone(&self.service);
@@ -1776,6 +1793,7 @@ impl App {
                         self.port_exclusion_status = Some(format!(
                             "Could not re-check exclusions — {label} port NOT changed: {error}"
                         ));
+                        self.port_replacement_in_flight = false;
                         return iced::Task::none();
                     }
                 };
@@ -1795,6 +1813,7 @@ impl App {
                     Ok(port) => port,
                     Err(message) => {
                         self.port_exclusion_status = Some(message);
+                        self.port_replacement_in_flight = false;
                         return iced::Task::none();
                     }
                 };
@@ -3163,6 +3182,142 @@ mod tests {
             .is_some_and(|status| status.contains("checked")));
     }
 
+    /// One Apply at a time, END TO END: while an Apply is between its
+    /// re-scan and the save confirmation, a second Apply (double-click,
+    /// other listener, edited value) and a fresh Check are dropped —
+    /// no second scan is started and no state is mutated. A Check is
+    /// also dropped while the persist phase runs (not just the scan).
+    #[test]
+    fn concurrent_apply_and_check_are_ignored_while_an_apply_is_in_flight() {
+        let service = Arc::new(crate::mock::MockService::new());
+        let mut app = App::new(service, Flags::default());
+        app.socks_port_replacement = "8080".into();
+
+        // First Apply: scan phase starts; the produced task is dropped
+        // (the mock scan never completes in this synchronous test).
+        drop(app.update(Message::ApplyPortReplacement(LocalPortKind::Socks)));
+        assert!(app.checking_tcp_port_ranges);
+        assert!(app.port_replacement_in_flight);
+        assert!(app
+            .port_exclusion_status
+            .as_deref()
+            .is_some_and(|s| s.contains("Re-checking")));
+        drop(crate::screens::settings(&app)); // in-flight render is safe
+
+        // Second Apply (same listener, edited value): dropped.
+        drop(app.update(Message::PortReplacementChanged(
+            LocalPortKind::Socks,
+            "9090".into(),
+        )));
+        drop(app.update(Message::ApplyPortReplacement(LocalPortKind::Socks)));
+        assert!(app.checking_tcp_port_ranges);
+        assert!(app.port_replacement_in_flight);
+        assert!(app
+            .port_exclusion_status
+            .as_deref()
+            .is_some_and(|s| s.contains("Re-checking")));
+
+        // Apply for the OTHER listener: also dropped.
+        drop(app.update(Message::ApplyPortReplacement(LocalPortKind::Http)));
+        assert!(app.port_replacement_in_flight);
+
+        // A fresh Check while the Apply is resolving: dropped too.
+        drop(app.update(Message::CheckExcludedTcpPorts));
+        assert!(app.checking_tcp_port_ranges);
+        assert!(app
+            .port_exclusion_status
+            .as_deref()
+            .is_some_and(|s| s.contains("Re-checking")));
+
+        // The in-flight Apply resolves: validation reads the CURRENT draft
+        // ("9090"), the persist task is dropped at the persist phase…
+        drop(app.update(Message::PortReplacementValidated(
+            LocalPortKind::Socks,
+            Ok(vec![TcpPortRange {
+                start: 10808,
+                end: 10808,
+            }]),
+        )));
+        assert!(!app.checking_tcp_port_ranges); // scan phase over
+        assert!(app.port_replacement_in_flight); // …but the op is not
+        assert!(app
+            .port_exclusion_status
+            .as_deref()
+            .is_some_and(|s| s.contains("saving")));
+
+        // …so a Check and an Apply are STILL dropped during the persist.
+        drop(app.update(Message::CheckExcludedTcpPorts));
+        drop(app.update(Message::ApplyPortReplacement(LocalPortKind::Socks)));
+        assert!(app.port_replacement_in_flight);
+        drop(crate::screens::settings(&app)); // saving render is safe
+
+        // The save confirmation ends the operation: the port moves and a
+        // new Apply/Check becomes possible again.
+        drop(app.update(Message::PortReplacementSaved(
+            LocalPortKind::Socks,
+            9090,
+            Ok(()),
+        )));
+        assert!(!app.port_replacement_in_flight);
+        assert!(!app.checking_tcp_port_ranges);
+        assert_eq!(app.settings.socks_port, 9090);
+
+        drop(app.update(Message::CheckExcludedTcpPorts));
+        assert!(app.checking_tcp_port_ranges);
+        assert!(app
+            .port_exclusion_status
+            .as_deref()
+            .is_some_and(|s| s.contains("Checking")));
+    }
+
+    /// Every TERMINAL failure of an Apply clears the in-flight guard, so a
+    /// failed apply never wedges the card: the user can immediately retry.
+    #[test]
+    fn failed_apply_terminal_paths_release_the_in_flight_guard() {
+        // (a) the re-scan itself failed.
+        let service = Arc::new(crate::mock::MockService::new());
+        let mut app = App::new(service, Flags::default());
+        app.port_replacement_in_flight = true;
+        drop(app.update(Message::PortReplacementValidated(
+            LocalPortKind::Socks,
+            Err("netsh TCP port-exclusion check timed out".to_string()),
+        )));
+        assert!(!app.port_replacement_in_flight);
+
+        // (b) the fresh scan succeeded but validation rejected the value.
+        let mut app = App::new(Arc::new(crate::mock::MockService::new()), Flags::default());
+        app.port_replacement_in_flight = true;
+        drop(app.update(Message::PortReplacementValidated(
+            LocalPortKind::Socks,
+            Ok(vec![TcpPortRange {
+                start: 10808,
+                end: 10808,
+            }]),
+        )));
+        assert!(!app.port_replacement_in_flight); // validation rejected the value
+
+        // (c) the persist step failed.
+        let mut app = App::new(Arc::new(crate::mock::MockService::new()), Flags::default());
+        app.port_replacement_in_flight = true;
+        drop(app.update(Message::PortReplacementSaved(
+            LocalPortKind::Socks,
+            8080,
+            Err("settings file is not writable".to_string()),
+        )));
+        assert!(!app.port_replacement_in_flight);
+
+        // After any of them, a new Apply actually starts.
+        let mut app = App::new(Arc::new(crate::mock::MockService::new()), Flags::default());
+        app.port_replacement_in_flight = true;
+        drop(app.update(Message::PortReplacementSaved(
+            LocalPortKind::Socks,
+            8080,
+            Err("x".to_string()),
+        )));
+        drop(app.update(Message::ApplyPortReplacement(LocalPortKind::Socks)));
+        assert!(app.port_replacement_in_flight);
+    }
+
     /// `--smoke` flag parsing.
     #[test]
     fn smoke_flag_parse() {
diff --git a/crates/mt-app/src/screens.rs b/crates/mt-app/src/screens.rs
index 0f4e602..fd3fc5f 100755
--- a/crates/mt-app/src/screens.rs
+++ b/crates/mt-app/src/screens.rs
@@ -2281,10 +2281,12 @@ pub fn settings(app: &App) -> Element<'_> {
             m3_button(
                 if app.checking_tcp_port_ranges {
                     "Checking…"
+                } else if app.port_replacement_in_flight {
+                    "Applying…"
                 } else {
                     "Check reserved ports"
                 },
-                !app.checking_tcp_port_ranges,
+                !app.checking_tcp_port_ranges && !app.port_replacement_in_flight,
                 ButtonKind::Outlined,
                 Message::CheckExcludedTcpPorts,
                 app
@@ -2375,8 +2377,14 @@ pub fn settings(app: &App) -> Element<'_> {
                             .width(Length::Fixed(210.0)),
                         options,
                         m3_button(
-                            "Apply",
-                            !input.trim().is_empty(),
+                            if app.checking_tcp_port_ranges || app.port_replacement_in_flight {
+                                "Applying…"
+                            } else {
+                                "Apply"
+                            },
+                            !input.trim().is_empty()
+                                && !app.checking_tcp_port_ranges
+                                && !app.port_replacement_in_flight,
                             ButtonKind::Filled,
                             Message::ApplyPortReplacement(kind),
                             app,
diff --git a/src/port_exclusions.rs b/src/port_exclusions.rs
index 0ffe6da..c535cf5 100644
--- a/src/port_exclusions.rs
+++ b/src/port_exclusions.rs
@@ -27,12 +27,18 @@ pub enum ExclusionParse {
 ///
 /// - header/explanatory text (lines containing non-numeric words) is never a
 ///   port range;
-/// - a dashed separator line anchors the table shape — a separator with no
-///   valid rows means a successful scan that found no exclusions;
-/// - numeric-only lines that are not a valid `start end` pair (a single
-///   number, three or more, values beyond u16, or start > end) are corrupt
-///   rows: they never become ranges, and if NO valid row exists they make
-///   the whole dump unrecognized;
+/// - the dashed separator line is the REQUIRED table anchor: rows are only
+///   accepted BELOW it. Numeric lines above it are not netsh structure
+///   (real headers are text), so a bare numeric pair never becomes a range
+///   on its own — `"5357 5357"` without a table is unrecognized output, and
+///   a numeric pair sitting above the separator does not vouch for an
+///   otherwise-rowless dump either;
+/// - a separator with no valid rows below it means a successful scan that
+///   found no exclusions;
+/// - numeric-only lines below the separator that are not a valid
+///   `start end` pair (a single number, three or more, values beyond u16,
+///   or start > end) are corrupt rows: they never become ranges, and if NO
+///   valid row exists they make the whole dump unrecognized;
 /// - rows are sorted, exact duplicates are dropped, and overlapping rows are
 ///   both kept (containment checks remain correct for overlaps);
 /// - empty output is unrecognized, not an empty scan.
@@ -65,6 +71,14 @@ pub fn parse_excluded_tcp_port_ranges(output: &str) -> ExclusionParse {
         if has_text {
             continue;
         }
+        // Rows are only meaningful BELOW the dashed separator that anchors
+        // the table. A numeric-only line above it is not netsh structure —
+        // netsh headers are text — so it never becomes a range, and (like a
+        // corrupt row) it must not vouch for an otherwise-rowless dump.
+        if !saw_separator {
+            saw_corrupt_row = true;
+            continue;
+        }
         let parsed: Option<(u16, u16)> = if digits.len() == 2 {
             match (digits[0].parse::<u16>(), digits[1].parse::<u16>()) {
                 (Ok(start), Ok(end)) if start <= end => Some((start, end)),
@@ -90,6 +104,63 @@ pub fn parse_excluded_tcp_port_ranges(output: &str) -> ExclusionParse {
     }
 }
 
+/// One executed `netsh int ipv4 show excludedportrange protocol=tcp`
+/// attempt — the execution result is INJECTED, so the whole Windows
+/// pipeline (run failure / non-zero exit / output parsing) is testable
+/// without Windows or a real netsh.
+#[derive(Debug, Clone, PartialEq, Eq)]
+pub enum NetshScan {
+    /// netsh ran to completion: exit success flag, the rendered exit
+    /// status (for the error message), stdout and stderr.
+    Ran {
+        success: bool,
+        status: String,
+        stdout: String,
+        stderr: String,
+    },
+    /// netsh never produced output at all (spawn failure, timeout) — the
+    /// message says which.
+    Failed(String),
+}
+
+/// Map one executed netsh attempt to exclusion ranges.
+///
+/// Distinct, user-facing verdicts:
+/// - `Ok(ranges)` — netsh exited 0 AND the output was recognized as an
+///   exclusion table (possibly an EMPTY one: no exclusions right now);
+/// - `Err` — the exclusion state is UNKNOWN: the run failed, netsh exited
+///   non-zero, or the output was not a recognized table. A failed scan is
+///   never surfaced as "no ports are excluded".
+pub fn exclusion_ranges_from_netsh(scan: NetshScan) -> Result<Vec<TcpPortRange>, String> {
+    match scan {
+        NetshScan::Failed(why) => Err(why),
+        NetshScan::Ran {
+            success: false,
+            status,
+            stderr,
+            ..
+        } => {
+            let detail = stderr.trim();
+            Err(if detail.is_empty() {
+                format!("netsh TCP port-exclusion check failed with {status}")
+            } else {
+                format!("netsh TCP port-exclusion check failed: {detail}")
+            })
+        }
+        NetshScan::Ran {
+            success: true,
+            stdout,
+            ..
+        } => match parse_excluded_tcp_port_ranges(&stdout) {
+            ExclusionParse::Ranges(ranges) => Ok(ranges),
+            ExclusionParse::Unrecognized => Err(
+                "netsh output was not recognized as a TCP port-exclusion table — exclusion state is UNKNOWN"
+                    .to_string(),
+            ),
+        },
+    }
+}
+
 #[cfg(test)]
 mod tests {
     use super::*;
@@ -234,6 +305,52 @@ Start Port    End Port
         );
     }
 
+    /// The defect this pins: a bare numeric pair is NOT a range when the
+    /// table separator never appeared. `5357 5357` must not be read as an
+    /// exclusion (and therefore as a "successful" scan) on its own.
+    #[test]
+    fn numeric_pairs_without_a_separator_are_not_ranges() {
+        assert_eq!(
+            parse_excluded_tcp_port_ranges("5357 5357\n"),
+            ExclusionParse::Unrecognized
+        );
+        assert_eq!(
+            parse_excluded_tcp_port_ranges("5357 5357\n     50000       50010\n"),
+            ExclusionParse::Unrecognized
+        );
+        assert_eq!(
+            parse_excluded_tcp_port_ranges("5357 5357  *\n"),
+            ExclusionParse::Unrecognized
+        );
+    }
+
+    /// A numeric pair ABOVE the separator is not a table row either: only
+    /// rows below the anchor count, and a stray pair must not vouch for an
+    /// otherwise-rowless dump as a "successful empty scan".
+    #[test]
+    fn numeric_pairs_above_the_separator_are_not_ranges() {
+        // Real header text, a stray numeric pair, then a real table row:
+        // only the row below the separator is accepted.
+        let output = "\
+Protocol tcp Port Exclusion Ranges
+Start Port    End Port
+      5357        5357
+----------    --------
+     50000       50010     *
+";
+        assert_eq!(
+            parse_excluded_tcp_port_ranges(output),
+            ExclusionParse::Ranges(vec![range(50000, 50010)])
+        );
+
+        // A stray pair above the separator with NO valid row below it is
+        // unrecognized — never a successful empty scan.
+        assert_eq!(
+            parse_excluded_tcp_port_ranges("      5357        5357\n----------\n"),
+            ExclusionParse::Unrecognized
+        );
+    }
+
     /// Real `netsh` output on an actual Windows machine: the parse must be
     /// recognized either way and must never depend on WHICH ranges this
     /// machine currently excludes. `show` needs no elevation.
@@ -252,4 +369,139 @@ Start Port    End Port
             }
         }
     }
+
+    // ------------------------------------------------------------------
+    // netsh pipeline (injected attempts — run on every platform, no
+    // Windows or real netsh required)
+    // ------------------------------------------------------------------
+
+    fn ran(stdout: &str) -> NetshScan {
+        NetshScan::Ran {
+            success: true,
+            status: "exit code: 0".to_string(),
+            stdout: stdout.to_string(),
+            stderr: String::new(),
+        }
+    }
+
+    /// A successful exit with a real, pinned (`*`) multi-range table maps
+    /// to the sorted ranges — one entry per range, `*` markers ignored.
+    #[test]
+    fn netsh_pipeline_maps_pinned_and_multiple_ranges() {
+        let output = "\
+Protocol tcp Port Exclusion Ranges
+Start Port    End Port
+----------    --------
+      5357        5357     *
+     50000       50010
+     49152       49400     *
+";
+        assert_eq!(
+            exclusion_ranges_from_netsh(ran(output)),
+            Ok(vec![
+                range(5357, 5357),
+                range(49152, 49400),
+                range(50000, 50010)
+            ])
+        );
+    }
+
+    /// Unexpected but legitimate formatting (tabs, CRLF, extra spacing)
+    /// still parses through the pipeline.
+    #[test]
+    fn netsh_pipeline_accepts_formatting_variations() {
+        let output = "\r\nProtocol tcp Port Exclusion Ranges\r\nStart Port    End Port\r\n----------    --------\r\n\t2869\t\t2869\t*\r\n   50000   50010\r\n";
+        assert_eq!(
+            exclusion_ranges_from_netsh(ran(output)),
+            Ok(vec![range(2869, 2869), range(50000, 50010)])
+        );
+    }
+
+    /// A successful exit over an EMPTY table is a scan that found no
+    /// exclusions — Ok(vec![]) — distinct from every failure below.
+    #[test]
+    fn netsh_pipeline_distinguishes_no_exclusions_from_failures() {
+        assert_eq!(
+            exclusion_ranges_from_netsh(ran(
+                "Protocol tcp Port Exclusion Ranges\nStart Port    End Port\n----------    --------\n"
+            )),
+            Ok(Vec::new())
+        );
+    }
+
+    /// Empty command output on a successful exit is an UNKNOWN state —
+    /// never "no exclusions".
+    #[test]
+    fn netsh_pipeline_empty_output_is_unknown_not_empty() {
+        assert!(exclusion_ranges_from_netsh(ran(""))
+            .unwrap_err()
+            .contains("not recognized"));
+        assert!(exclusion_ranges_from_netsh(ran("   \n\r\n"))
+            .unwrap_err()
+            .contains("not recognized"));
+    }
+
+    /// A never-completed run (timeout / spawn failure) is a plain error
+    /// carrying the injected reason.
+    #[test]
+    fn netsh_pipeline_timeout_and_spawn_failure_are_errors() {
+        assert_eq!(
+            exclusion_ranges_from_netsh(NetshScan::Failed(
+                "netsh TCP port-exclusion check timed out".to_string()
+            )),
+            Err("netsh TCP port-exclusion check timed out".to_string())
+        );
+        let spawn = exclusion_ranges_from_netsh(NetshScan::Failed(
+            "could not run netsh TCP port-exclusion check: program not found".to_string(),
+        ));
+        assert!(spawn.unwrap_err().contains("program not found"));
+    }
+
+    /// A non-zero exit status is a failed scan whether or not netsh
+    /// printed a reason — the exclusion state cannot be trusted.
+    #[test]
+    fn netsh_pipeline_nonzero_exit_is_an_error() {
+        let no_detail = exclusion_ranges_from_netsh(NetshScan::Ran {
+            success: false,
+            status: "exit code: 1".to_string(),
+            stdout: String::new(),
+            stderr: String::new(),
+        });
+        assert!(no_detail.unwrap_err().contains("failed with exit code: 1"));
+
+        let with_detail = exclusion_ranges_from_netsh(NetshScan::Ran {
+            success: false,
+            status: "exit code: 1".to_string(),
+            stdout: String::new(),
+            stderr: "The parameter is incorrect.\n".to_string(),
+        });
+        assert!(with_detail
+            .unwrap_err()
+            .contains("The parameter is incorrect."));
+    }
+
+    /// Unrecognized successful output (a future or localized shape) and
+    /// malformed output (corrupt rows only) are both UNKNOWN states.
+    #[test]
+    fn netsh_pipeline_unrecognized_and_malformed_output_are_errors() {
+        assert!(
+            exclusion_ranges_from_netsh(ran("The command completed successfully.\n"))
+                .unwrap_err()
+                .contains("not recognized")
+        );
+        assert!(exclusion_ranges_from_netsh(ran(
+            "Start Port    End Port\n----------    --------\n10 9\n70000 70001\n"
+        ))
+        .unwrap_err()
+        .contains("not recognized"));
+    }
+
+    /// A bare numeric pair on a successful exit never reaches the UI as
+    /// a "successful scan that excludes 5357" — end to end.
+    #[test]
+    fn netsh_pipeline_rejects_ranges_without_a_table() {
+        assert!(exclusion_ranges_from_netsh(ran("5357 5357\n"))
+            .unwrap_err()
+            .contains("not recognized"));
+    }
 }
diff --git a/src/real_service.rs b/src/real_service.rs
index 07017b5..2c10134 100755
--- a/src/real_service.rs
+++ b/src/real_service.rs
@@ -1991,35 +1991,33 @@ impl MtService for RealService {
     async fn excluded_tcp_port_ranges(&self) -> Result<Vec<mt_service::TcpPortRange>, String> {
         #[cfg(windows)]
         {
-            let output = tokio::time::timeout(
+            // One executed netsh attempt, mapped by the platform-independent
+            // pipeline (`exclusion_ranges_from_netsh`) — the attempt shape is
+            // injected there, so every failure mode (timeout, spawn failure,
+            // non-zero exit, unrecognized output) is unit-tested without
+            // Windows; only the execution itself is Windows-specific.
+            let attempt = match tokio::time::timeout(
                 Duration::from_secs(5),
                 tokio::process::Command::new("netsh")
                     .args(["int", "ipv4", "show", "excludedportrange", "protocol=tcp"])
                     .output(),
             )
             .await
-            .map_err(|_| "netsh TCP port-exclusion check timed out".to_string())?
-            .map_err(|e| format!("could not run netsh TCP port-exclusion check: {e}"))?;
-            if !output.status.success() {
-                let detail = String::from_utf8_lossy(&output.stderr).trim().to_string();
-                return Err(if detail.is_empty() {
-                    format!(
-                        "netsh TCP port-exclusion check failed with {}",
-                        output.status
-                    )
-                } else {
-                    format!("netsh TCP port-exclusion check failed: {detail}")
-                });
-            }
-            match crate::port_exclusions::parse_excluded_tcp_port_ranges(
-                &String::from_utf8_lossy(&output.stdout),
-            ) {
-                crate::port_exclusions::ExclusionParse::Ranges(ranges) => Ok(ranges),
-                crate::port_exclusions::ExclusionParse::Unrecognized => Err(
-                    "netsh output was not recognized as a TCP port-exclusion table — exclusion state is UNKNOWN"
-                        .to_string(),
+            {
+                Err(_) => crate::port_exclusions::NetshScan::Failed(
+                    "netsh TCP port-exclusion check timed out".to_string(),
                 ),
-            }
+                Ok(Err(e)) => crate::port_exclusions::NetshScan::Failed(format!(
+                    "could not run netsh TCP port-exclusion check: {e}"
+                )),
+                Ok(Ok(output)) => crate::port_exclusions::NetshScan::Ran {
+                    success: output.status.success(),
+                    status: output.status.to_string(),
+                    stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
+                    stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
+                },
+            };
+            crate::port_exclusions::exclusion_ranges_from_netsh(attempt)
         }
         #[cfg(not(windows))]
         {

### Commit: 264684a - fix: harden Windows port-exclusion parsing, listener validation, and replacement state (Vibe Nuage Agent, 2026-11-30)
diff --git a/Cargo.toml b/Cargo.toml
index b3fbaed..e229347 100755
--- a/Cargo.toml
+++ b/Cargo.toml
@@ -38,7 +38,7 @@ serde_json = "1"
 regex = "1"
 
 # --- S6 wave 3: all-in-one wiring (GUI + data plane + engine + platform) ---
-tokio = { version = "1", features = ["rt-multi-thread", "macros", "sync", "time", "process", "signal"] }
+tokio = { version = "1", features = ["rt-multi-thread", "macros", "sync", "time", "process", "signal", "net"] }
 async-trait = "0.1"
 anyhow = "1"
 tracing = "0.1"
diff --git a/README.md b/README.md
index dd5a5c6..287de13 100755
--- a/README.md
+++ b/README.md
@@ -306,6 +306,40 @@ bonding mode to `stream` (Advanced): the bytes of every connection are
 split across all ticked adapters and re-merged by `mt-merge-server` on
 the tunnel server — see "Stream bonding (v0.5)" above.
 
+## Windows TCP port exclusions — when the proxy port cannot bind
+
+Windows reserves ("excludes") TCP port ranges for Hyper-V, WSL and other
+NAT machinery — and those ranges SHIFT across reboots. A listener port that
+worked yesterday can start failing today with error 10013 (WSAEACCES,
+"access forbidden"), which looks exactly like "MultiTunnel does not start":
+the tunnel itself is fine, the local proxy listener simply cannot bind.
+
+MultiTunnel checks its **two local listener ports only** — SOCKS and HTTP
+(Settings → Advanced) — against the machine's actual exclusion table
+(`netsh int ipv4 show excludedportrange protocol=tcp`). The remote
+merge-daemon port lives on the tunnel SERVER, where Windows exclusions do
+not apply, and is never part of this check.
+
+- **Scan failed** (timeout, non-zero netsh exit, unrecognized output): the
+  Settings card says exclusion information is UNAVAILABLE. It never
+  reports "no exclusions" without a successful parse.
+- **Blocked port**: pick a replacement from the suggested candidates (or
+  type one). Applying re-checks the exclusion table fresh, verifies the
+  other listener does not use the port, probes whether something already
+  listens on it, then saves. If any step fails — including the save — the
+  old port stays in force and the card says why.
+- **Resolution outside MultiTunnel**: a reboot usually reshuffles the
+  excluded ranges; `netsh int ipv4 show excludedportrange protocol=tcp`
+  shows them; admins can pin a permanent exclusion for a chosen port with
+  `netsh int ipv4 add excludedportrange protocol=tcp startport=N
+  numberofports=1` (run once AFTER a boot where the range is free).
+- A "free" verdict is a moment-in-time probe: whichever process binds the
+  port first wins, and MultiTunnel's real listener bind remains the final
+  authority.
+
+This is Windows-specific: on other platforms the Settings card simply
+reports that exclusion checks are unavailable there.
+
 ## App identity & tray (v0.9–v0.12) — logo, blended title bar, close-to-tray
 
 The window itself became a first-class part of the app (all of it in the
diff --git a/crates/mt-app/src/app.rs b/crates/mt-app/src/app.rs
index 3b98de9..32c3883 100755
--- a/crates/mt-app/src/app.rs
+++ b/crates/mt-app/src/app.rs
@@ -317,8 +317,11 @@ pub enum Message {
     PortReplacementChanged(LocalPortKind, String),
     /// Apply a replacement to the selected local listener.
     ApplyPortReplacement(LocalPortKind),
-    /// Applying a local-listener replacement finished.
-    PortReplacementSaved(LocalPortKind, Result<(), String>),
+    /// The fresh pre-apply exclusion re-scan finished.
+    PortReplacementValidated(LocalPortKind, Result<Vec<TcpPortRange>, String>),
+    /// Applying a local-listener replacement finished (with the port that
+    /// was attempted — the in-memory setting only moves on Ok).
+    PortReplacementSaved(LocalPortKind, u16, Result<(), String>),
     /// Logs level filter picked.
     LogFilterPicked(String),
     /// Clear the log buffer.
@@ -570,6 +573,65 @@ fn port_replacement_options(ranges: &[TcpPortRange], occupied: u16) -> Vec<Strin
         .collect()
 }
 
+/// Static validation of a replacement listener port against a FRESH
+/// exclusion scan and the OTHER local listener. Pure — every branch is
+/// unit-tested. The remote merge-daemon port is deliberately NOT consulted
+/// here: Windows exclusions only affect ports bound on the local machine.
+fn validate_replacement_port(
+    ranges: &[TcpPortRange],
+    kind: LocalPortKind,
+    raw: &str,
+    current: u16,
+    other: u16,
+) -> Result<u16, String> {
+    let label = match kind {
+        LocalPortKind::Socks => "SOCKS",
+        LocalPortKind::Http => "HTTP",
+    };
+    if current == 0 || !ranges.iter().any(|range| range.contains(current)) {
+        return Err(format!("{label} port is no longer reported as excluded."));
+    }
+    let Ok(port) = raw.trim().parse::<u16>() else {
+        return Err(format!("{label}: enter a port number from 1 to 65535."));
+    };
+    if port == 0 {
+        return Err(format!("{label}: port 0 cannot replace an excluded port."));
+    }
+    if ranges.iter().any(|range| range.contains(port)) {
+        return Err(format!("Port {port} is also excluded by Windows."));
+    }
+    if port == other {
+        return Err(format!(
+            "Port {port} is already used by the other local listener."
+        ));
+    }
+    Ok(port)
+}
+
+/// Occupied-probe + persistence for one validated replacement port
+/// (`settings` is the current draft — the replacement is written HERE, so
+/// an Err leaves the caller's in-memory settings untouched). The occupied
+/// probe is a moment-in-time hint; the real listener bind remains the
+/// final authority and reports its own failure if the race is lost.
+async fn persist_replacement_port(
+    svc: Arc<dyn MtService>,
+    kind: LocalPortKind,
+    mut settings: SettingsView,
+    port: u16,
+) -> Result<u16, String> {
+    if svc.listener_port_occupied(port).await {
+        return Err(format!(
+            "Port {port} appears to be in use by another process — pick another."
+        ));
+    }
+    match kind {
+        LocalPortKind::Socks => settings.socks_port = port,
+        LocalPortKind::Http => settings.http_port = port,
+    }
+    svc.set_settings(settings).await?;
+    Ok(port)
+}
+
 /// The GUI view model.
 pub struct App {
     /// The service backend (mock in standalone builds; real in wave 3).
@@ -1052,60 +1114,14 @@ impl App {
         }
     }
 
-    fn apply_port_replacement(&mut self, kind: LocalPortKind) -> iced::Task<Message> {
-        let Some(Ok(ranges)) = self.excluded_tcp_port_ranges.as_ref() else {
-            self.port_exclusion_status =
-                Some("Check excluded TCP ports before applying a replacement.".to_string());
-            return iced::Task::none();
-        };
-        let (raw, current, other, label) = match kind {
-            LocalPortKind::Socks => (
-                self.socks_port_replacement.trim(),
-                self.settings.socks_port,
-                self.settings.http_port,
-                "SOCKS",
-            ),
-            LocalPortKind::Http => (
-                self.http_port_replacement.trim(),
-                self.settings.http_port,
-                self.settings.socks_port,
-                "HTTP",
-            ),
-        };
-        if current == 0 || !ranges.iter().any(|range| range.contains(current)) {
-            self.port_exclusion_status =
-                Some(format!("{label} port is no longer reported as excluded."));
-            return iced::Task::none();
-        }
-        let Ok(port) = raw.parse::<u16>() else {
-            self.port_exclusion_status =
-                Some(format!("{label}: enter a port number from 1 to 65535."));
-            return iced::Task::none();
-        };
-        if port == 0 {
-            self.port_exclusion_status =
-                Some(format!("{label}: port 0 cannot replace an excluded port."));
-            return iced::Task::none();
-        }
-        if ranges.iter().any(|range| range.contains(port)) {
-            self.port_exclusion_status = Some(format!("Port {port} is also excluded by Windows."));
-            return iced::Task::none();
-        }
-        if port == other {
-            self.port_exclusion_status = Some(format!(
-                "Port {port} is already used by the other local listener."
-            ));
-            return iced::Task::none();
-        }
-        match kind {
-            LocalPortKind::Socks => self.settings.socks_port = port,
-            LocalPortKind::Http => self.settings.http_port = port,
-        }
-        self.port_exclusion_status =
-            Some(format!("{label} port changed to {port}; saving settings…"));
-        self.save_settings_with(self.settings.clone(), move |result| {
-            Message::PortReplacementSaved(kind, result)
-        })
+    /// Adopt a fresh exclusion scan into GUI state and refresh the
+    /// replacement suggestion dropdowns from it.
+    fn adopt_exclusion_scan(&mut self, ranges: Vec<TcpPortRange>) {
+        let socks = port_replacement_options(&ranges, self.settings.http_port);
+        let http = port_replacement_options(&ranges, self.settings.socks_port);
+        self.socks_port_combo = iced::widget::combo_box::State::new(socks);
+        self.http_port_combo = iced::widget::combo_box::State::new(http);
+        self.excluded_tcp_port_ranges = Some(Ok(ranges));
     }
 
     fn save_settings(&mut self, s: SettingsView) -> iced::Task<Message> {
@@ -1669,24 +1685,27 @@ impl App {
                     self.settings_status = Some(format!("save failed: {e}"));
                 }
             },
-            Message::PortReplacementSaved(kind, result) => {
+            Message::PortReplacementSaved(kind, port, result) => {
                 let label = match kind {
                     LocalPortKind::Socks => "SOCKS",
                     LocalPortKind::Http => "HTTP",
                 };
                 match result {
                     Ok(()) => {
-                        let port = match kind {
-                            LocalPortKind::Socks => self.settings.socks_port,
-                            LocalPortKind::Http => self.settings.http_port,
-                        };
+                        match kind {
+                            LocalPortKind::Socks => self.settings.socks_port = port,
+                            LocalPortKind::Http => self.settings.http_port = port,
+                        }
                         self.port_exclusion_status =
                             Some(format!("{label} listener port saved as {port}."));
                         self.settings_status = Some("settings saved".to_string());
                     }
                     Err(error) => {
+                        // The in-memory draft never carried the replacement
+                        // (it is only written on success) — state stays
+                        // consistent with what is actually persisted.
                         self.port_exclusion_status =
-                            Some(format!("{label} listener port save failed: {error}"));
+                            Some(format!("{label} port NOT changed to {port}: {error}"));
                         self.settings_status = Some(format!("save failed: {error}"));
                     }
                 }
@@ -1705,30 +1724,89 @@ impl App {
             }
             Message::ExcludedTcpPortsChecked(result) => {
                 self.checking_tcp_port_ranges = false;
-                match &result {
+                match result {
                     Ok(ranges) => {
-                        let socks = port_replacement_options(ranges, self.settings.http_port);
-                        let http = port_replacement_options(ranges, self.settings.socks_port);
-                        self.socks_port_combo = iced::widget::combo_box::State::new(socks);
-                        self.http_port_combo = iced::widget::combo_box::State::new(http);
+                        self.adopt_exclusion_scan(ranges);
                         self.socks_port_replacement.clear();
                         self.http_port_replacement.clear();
                         self.port_exclusion_status =
                             Some("Windows TCP port-exclusion ranges checked.".into());
                     }
                     Err(error) => {
+                        self.excluded_tcp_port_ranges = Some(Err(error.clone()));
                         self.port_exclusion_status =
                             Some(format!("Could not check excluded TCP ports: {error}"));
                     }
                 }
-                self.excluded_tcp_port_ranges = Some(result);
             }
             Message::PortReplacementChanged(kind, value) => match kind {
                 LocalPortKind::Socks => self.socks_port_replacement = value,
                 LocalPortKind::Http => self.http_port_replacement = value,
             },
             Message::ApplyPortReplacement(kind) => {
-                return self.apply_port_replacement(kind);
+                // Never trust the cached scan: exclusion ranges shift across
+                // reboots, so EVERY apply re-runs the scan first. A failure
+                // here must NOT fall through to saving the replacement.
+                if self.checking_tcp_port_ranges {
+                    return iced::Task::none();
+                }
+                self.checking_tcp_port_ranges = true;
+                self.port_exclusion_status =
+                    Some("Re-checking Windows TCP port exclusions…".into());
+                let svc = Arc::clone(&self.service);
+                return iced::Task::perform(
+                    async move { svc.excluded_tcp_port_ranges().await },
+                    move |result| Message::PortReplacementValidated(kind, result),
+                );
+            }
+            Message::PortReplacementValidated(kind, result) => {
+                self.checking_tcp_port_ranges = false;
+                let label = match kind {
+                    LocalPortKind::Socks => "SOCKS",
+                    LocalPortKind::Http => "HTTP",
+                };
+                let ranges = match result {
+                    Ok(ranges) => {
+                        let ranges_copy = ranges.clone();
+                        self.adopt_exclusion_scan(ranges);
+                        ranges_copy
+                    }
+                    Err(error) => {
+                        self.excluded_tcp_port_ranges = Some(Err(error.clone()));
+                        self.port_exclusion_status = Some(format!(
+                            "Could not re-check exclusions — {label} port NOT changed: {error}"
+                        ));
+                        return iced::Task::none();
+                    }
+                };
+                let (raw, current, other) = match kind {
+                    LocalPortKind::Socks => (
+                        self.socks_port_replacement.clone(),
+                        self.settings.socks_port,
+                        self.settings.http_port,
+                    ),
+                    LocalPortKind::Http => (
+                        self.http_port_replacement.clone(),
+                        self.settings.http_port,
+                        self.settings.socks_port,
+                    ),
+                };
+                let port = match validate_replacement_port(&ranges, kind, &raw, current, other) {
+                    Ok(port) => port,
+                    Err(message) => {
+                        self.port_exclusion_status = Some(message);
+                        return iced::Task::none();
+                    }
+                };
+                let svc = Arc::clone(&self.service);
+                let settings = self.settings.clone();
+                self.port_exclusion_status = Some(format!(
+                    "{label} port → {port}: checking availability, saving…"
+                ));
+                return iced::Task::perform(
+                    persist_replacement_port(svc, kind, settings, port),
+                    move |result| Message::PortReplacementSaved(kind, port, result.map(|_| ())),
+                );
             }
             Message::LogFilterPicked(l) => self.log_filter = LogFilter::from_label(&l),
             Message::LogsCleared => self.logs.clear(),
@@ -2831,36 +2909,258 @@ mod tests {
         assert!(suggestions.contains(&"8081".to_string()));
     }
 
+    /// The pure pre-apply validator: exclusions, the other listener, and
+    /// input sanity. The remote merge-daemon port is NEVER consulted.
     #[test]
     fn port_replacement_rejects_exclusions_and_listener_collisions() {
-        let service = Arc::new(crate::mock::MockService::new());
-        let mut app = App::new(service, Flags::default());
-        drop(
-            app.update(Message::ExcludedTcpPortsChecked(Ok(vec![TcpPortRange {
+        let excluded = [TcpPortRange {
+            start: 10808,
+            end: 10809,
+        }];
+        assert_eq!(
+            validate_replacement_port(&excluded, LocalPortKind::Socks, "10808", 10808, 10809),
+            Err("Port 10808 is also excluded by Windows.".to_string())
+        );
+        assert_eq!(
+            validate_replacement_port(&excluded, LocalPortKind::Socks, "10809", 10808, 10809),
+            Err("Port 10809 is also excluded by Windows.".to_string())
+        );
+        assert_eq!(
+            validate_replacement_port(&excluded, LocalPortKind::Socks, "10809", 10808, 10809),
+            Err("Port 10809 is also excluded by Windows.".to_string())
+        );
+        assert_eq!(
+            validate_replacement_port(&excluded, LocalPortKind::Socks, "0", 10808, 10809),
+            Err("SOCKS: port 0 cannot replace an excluded port.".to_string())
+        );
+        assert_eq!(
+            validate_replacement_port(&excluded, LocalPortKind::Socks, "abc", 10808, 10809),
+            Err("SOCKS: enter a port number from 1 to 65535.".to_string())
+        );
+        assert_eq!(
+            validate_replacement_port(&excluded, LocalPortKind::Socks, "70000", 10808, 10809),
+            Err("SOCKS: enter a port number from 1 to 65535.".to_string())
+        );
+        assert_eq!(
+            validate_replacement_port(&excluded, LocalPortKind::Socks, "8080", 10808, 8080),
+            Err("Port 8080 is already used by the other local listener.".to_string())
+        );
+        // Current port no longer excluded (ranges shifted since the scan).
+        assert_eq!(
+            validate_replacement_port(&[], LocalPortKind::Socks, "8080", 10808, 10809),
+            Err("SOCKS port is no longer reported as excluded.".to_string())
+        );
+        assert_eq!(
+            validate_replacement_port(&excluded, LocalPortKind::Socks, " 8080 ", 10808, 10809),
+            Ok(8080)
+        );
+    }
+
+    /// Regression lock: the merge-daemon port is a REMOTE server port —
+    /// Windows exclusions do not apply to it and it must never block a
+    /// local listener replacement (nor be suggested/checked itself).
+    #[test]
+    fn replacement_validation_ignores_the_merge_daemon_port() {
+        let merge_port: u16 = 13935;
+        let excluded = [
+            TcpPortRange {
+                start: merge_port,
+                end: merge_port,
+            },
+            TcpPortRange {
                 start: 10808,
                 end: 10808,
-            }]))),
+            },
+        ];
+        // SOCKS (10808, excluded) → free local port: fine even though the
+        // merge-daemon port sits in an excluded range too.
+        assert_eq!(
+            validate_replacement_port(&excluded, LocalPortKind::Socks, "8080", 10808, 10809),
+            Ok(8080)
         );
+        // The candidate list is built from LOCAL listener needs only.
+        let options = port_replacement_options(&excluded, 10809);
+        assert!(options.contains(&"8080".to_string()));
+    }
+
+    /// A replacement that became EXCLUDED after the Settings screen opened
+    /// is rejected against the fresh scan, which is adopted into GUI state.
+    #[test]
+    fn apply_revalidates_against_a_fresh_scan_and_rejects_newly_excluded_ports() {
+        let service = Arc::new(crate::mock::MockService::new());
+        let mut app = App::new(service, Flags::default());
+        drop(app.update(Message::ExcludedTcpPortsChecked(Ok(Vec::new()))));
         drop(crate::screens::settings(&app));
-        app.socks_port_replacement = "10808".into();
-        drop(app.update(Message::ApplyPortReplacement(LocalPortKind::Socks)));
+        app.socks_port_replacement = "8080".into();
+        // Fresh scan still reports 10808 excluded AND has now swallowed
+        // 8080 as well (Windows shifted its ranges after the first scan).
+        drop(app.update(Message::PortReplacementValidated(
+            LocalPortKind::Socks,
+            Ok(vec![
+                TcpPortRange {
+                    start: 10808,
+                    end: 10808,
+                },
+                TcpPortRange {
+                    start: 8080,
+                    end: 8081,
+                },
+            ]),
+        )));
         assert_eq!(app.settings.socks_port, 10808);
         assert!(app
             .port_exclusion_status
             .as_deref()
             .is_some_and(|status| status.contains("also excluded")));
+        // The fresh scan was adopted, so the UI reflects it.
+        assert!(app.excluded_tcp_port_ranges.as_ref().is_some_and(
+            |scan| matches!(scan, Ok(ranges) if ranges.iter().any(|r| r.contains(8080)))
+        ));
+    }
 
-        app.socks_port_replacement = app.settings.http_port.to_string();
-        drop(app.update(Message::ApplyPortReplacement(LocalPortKind::Socks)));
+    /// A failed fresh re-scan must never fall through to saving the
+    /// replacement — exclusion state stays "unknown", port unchanged.
+    #[test]
+    fn apply_with_failed_rescan_does_not_save() {
+        let service = Arc::new(crate::mock::MockService::new());
+        let mut app = App::new(service, Flags::default());
+        app.socks_port_replacement = "8080".into();
+        drop(app.update(Message::PortReplacementValidated(
+            LocalPortKind::Socks,
+            Err("netsh TCP port-exclusion check timed out".to_string()),
+        )));
         assert_eq!(app.settings.socks_port, 10808);
         assert!(app
             .port_exclusion_status
             .as_deref()
-            .is_some_and(|status| status.contains("other local listener")));
+            .is_some_and(|status| status.contains("NOT changed")));
+        assert!(app
+            .excluded_tcp_port_ranges
+            .as_ref()
+            .is_some_and(|scan| scan.is_err()));
+    }
 
-        app.socks_port_replacement = "8080".into();
-        drop(app.update(Message::ApplyPortReplacement(LocalPortKind::Socks)));
+    /// Occupied-port probe + persistence: free port saves, occupied port
+    /// fails BEFORE set_settings, and the previous setting stays persisted.
+    #[tokio::test]
+    async fn replacement_persistence_probes_occupied_ports() {
+        let service = Arc::new(crate::mock::MockService::new());
+        let mut settings = service.settings().await;
+        settings.socks_port = 10808;
+        assert_eq!(
+            persist_replacement_port(
+                Arc::clone(&service) as Arc<dyn MtService>,
+                LocalPortKind::Socks,
+                settings.clone(),
+                8080
+            )
+            .await,
+            Ok(8080)
+        );
+        assert_eq!(service.settings().await.socks_port, 8080);
+
+        service.set_occupied_ports(vec![9090]).await;
+        assert!(service.listener_port_occupied(9090).await);
+        assert!(!service.listener_port_occupied(8081).await);
+        assert!(persist_replacement_port(
+            Arc::clone(&service) as Arc<dyn MtService>,
+            LocalPortKind::Socks,
+            settings,
+            9090
+        )
+        .await
+        .unwrap_err()
+        .contains("in use by another process"));
+        // The occupied port was never persisted.
+        assert_eq!(service.settings().await.socks_port, 8080);
+    }
+
+    /// Persistence failure: the async helper errors AND the persisted
+    /// settings keep the previous port; the GUI message leaves the in-memory
+    /// draft untouched (it only ever moves on success).
+    #[tokio::test]
+    async fn replacement_persistence_failure_keeps_the_previous_port() {
+        let service = Arc::new(crate::mock::MockService::new());
+        service
+            .set_settings_save_error(Some("settings file is not writable".to_string()))
+            .await;
+        let mut settings = service.settings().await;
+        settings.socks_port = 10808;
+        let error = persist_replacement_port(
+            Arc::clone(&service) as Arc<dyn MtService>,
+            LocalPortKind::Socks,
+            settings.clone(),
+            8080,
+        )
+        .await
+        .unwrap_err();
+        assert!(error.contains("not writable"));
+        assert_eq!(service.settings().await.socks_port, 10808);
+
+        // GUI completion path: Err keeps the draft on the previous port.
+        let mut app = App::new(service, Flags::default());
+        app.settings.socks_port = 10808;
+        drop(app.update(Message::PortReplacementSaved(
+            LocalPortKind::Socks,
+            8080,
+            Err("settings file is not writable".to_string()),
+        )));
+        assert_eq!(app.settings.socks_port, 10808);
+        assert!(app
+            .port_exclusion_status
+            .as_deref()
+            .is_some_and(|status| status.contains("NOT changed")));
+
+        // Ok path moves the draft to the applied port.
+        drop(app.update(Message::PortReplacementSaved(
+            LocalPortKind::Socks,
+            8080,
+            Ok(()),
+        )));
         assert_eq!(app.settings.socks_port, 8080);
+        assert!(app
+            .port_exclusion_status
+            .as_deref()
+            .is_some_and(|status| status.contains("saved as 8080")));
+    }
+
+    /// A failed exclusion scan is surfaced as UNAVAILABLE — never as a
+    /// successful empty list — both in state and in the rendered card.
+    #[test]
+    fn failed_exclusion_scan_is_distinct_from_no_exclusions() {
+        let service = Arc::new(crate::mock::MockService::new());
+        let mut app = App::new(service, Flags::default());
+        drop(app.update(Message::ExcludedTcpPortsChecked(Err(
+            "netsh TCP port-exclusion check timed out".to_string(),
+        ))));
+        assert!(app
+            .excluded_tcp_port_ranges
+            .as_ref()
+            .is_some_and(|s| s.is_err()));
+        assert!(app
+            .port_exclusion_status
+            .as_deref()
+            .is_some_and(|status| status.contains("Could not check")));
+        drop(crate::screens::settings(&app));
+    }
+
+    /// Mock-driven end-to-end: a fresh manual scan with actual ranges flows
+    /// into the combos and the rendered Settings card.
+    #[test]
+    fn manual_scan_with_ranges_adopts_state_and_renders() {
+        let service = Arc::new(crate::mock::MockService::new());
+        let mut app = App::new(service, Flags::default());
+        drop(
+            app.update(Message::ExcludedTcpPortsChecked(Ok(vec![TcpPortRange {
+                start: 10808,
+                end: 10809,
+            }]))),
+        );
+        drop(crate::screens::settings(&app));
+        assert!(app
+            .port_exclusion_status
+            .as_deref()
+            .is_some_and(|status| status.contains("checked")));
     }
 
     /// `--smoke` flag parsing.
diff --git a/crates/mt-app/src/mock.rs b/crates/mt-app/src/mock.rs
index f17d79d..0f301bb 100755
--- a/crates/mt-app/src/mock.rs
+++ b/crates/mt-app/src/mock.rs
@@ -60,6 +60,15 @@ struct Inner {
     /// Synthetic adapters (S7) — ids the mock accepts in
     /// `set_bonded_adapters`.
     adapters: Vec<mt_service::AdapterView>,
+    /// Ports the occupied-probe reports as listening (test knob).
+    occupied_ports: Vec<u16>,
+    /// When set, `set_settings` fails with this message (test knob for the
+    /// GUI's persistence-failure paths).
+    settings_save_error: Option<String>,
+    /// Excluded ranges `excluded_tcp_port_ranges` reports (test knob).
+    excluded_ports: Vec<mt_service::TcpPortRange>,
+    /// When set, `excluded_tcp_port_ranges` fails with this message.
+    exclusion_scan_error: Option<String>,
 }
 
 /// The mock backend. Cheap to clone; holds the broadcast hub.
@@ -104,6 +113,10 @@ impl MockService {
             gen: 0,
             rng: 0x853c_49e6_748f_ea9b,
             adapters: seed_adapters(),
+            occupied_ports: Vec::new(),
+            settings_save_error: None,
+            excluded_ports: Vec::new(),
+            exclusion_scan_error: None,
         };
         let svc = Self {
             inner: Arc::new(Mutex::new(inner)),
@@ -113,6 +126,27 @@ impl MockService {
         svc
     }
 
+    /// Test knob: ports the occupied-probe reports as listening.
+    pub async fn set_occupied_ports(&self, ports: Vec<u16>) {
+        self.inner.lock().await.occupied_ports = ports;
+    }
+
+    /// Test knob: make `set_settings` fail until cleared (None).
+    pub async fn set_settings_save_error(&self, error: Option<String>) {
+        self.inner.lock().await.settings_save_error = error;
+    }
+
+    /// Test knob: what the exclusion scan reports.
+    pub async fn set_exclusion_scan(
+        &self,
+        ranges: Vec<mt_service::TcpPortRange>,
+        error: Option<String>,
+    ) {
+        let mut g = self.inner.lock().await;
+        g.excluded_ports = ranges;
+        g.exclusion_scan_error = error;
+    }
+
     /// Push a log line into the ring and the event stream.
     fn log(&self, level: &str, msg: &str) {
         let line = format!("{level:<5} mock: {msg}");
@@ -636,6 +670,9 @@ impl MtService for MockService {
 
     async fn set_settings(&self, settings: SettingsView) -> Result<(), String> {
         let mut g = self.inner.lock().await;
+        if let Some(error) = &g.settings_save_error {
+            return Err(error.clone());
+        }
         g.settings = settings.clone();
         drop(g);
         self.log(
@@ -649,7 +686,16 @@ impl MtService for MockService {
     }
 
     async fn excluded_tcp_port_ranges(&self) -> Result<Vec<mt_service::TcpPortRange>, String> {
-        Ok(Vec::new())
+        let g = self.inner.lock().await;
+        match &g.exclusion_scan_error {
+            Some(error) => Err(error.clone()),
+            None => Ok(g.excluded_ports.clone()),
+        }
+    }
+
+    async fn listener_port_occupied(&self, port: u16) -> bool {
+        let g = self.inner.lock().await;
+        g.occupied_ports.contains(&port)
     }
 
     async fn adapters(&self) -> Vec<mt_service::AdapterView> {
diff --git a/crates/mt-app/src/screens.rs b/crates/mt-app/src/screens.rs
index 935f19f..0f4e602 100755
--- a/crates/mt-app/src/screens.rs
+++ b/crates/mt-app/src/screens.rs
@@ -2293,7 +2293,7 @@ pub fn settings(app: &App) -> Element<'_> {
         .spacing(10)
         .align_y(iced::Alignment::Center),
         text(app.port_exclusion_status.as_deref().unwrap_or(
-            "Checks the local Windows SOCKS and HTTP listener ports against TCP ranges reserved by Windows.",
+            "Checks the local Windows SOCKS and HTTP listener ports against TCP ranges reserved by Windows. Applying a replacement re-checks exclusions, the other listener, and whether something already listens on the port before saving.",
         ))
         .size(ts.body_s.size)
         .color(s.on_surface_variant),
diff --git a/crates/mt-service/src/lib.rs b/crates/mt-service/src/lib.rs
index 1facad4..1a3440e 100755
--- a/crates/mt-service/src/lib.rs
+++ b/crates/mt-service/src/lib.rs
@@ -446,9 +446,19 @@ pub trait MtService: Send + Sync {
 
     /// Read TCP port ranges excluded by the local OS. Unsupported platforms
     /// and command failures are reported so the UI can distinguish them from
-    /// a successful scan with no excluded ports.
+    /// a successful scan with no excluded ports. An unrecognized netsh dump
+    /// is an Err too — never silently an empty list.
     async fn excluded_tcp_port_ranges(&self) -> Result<Vec<TcpPortRange>, String>;
 
+    /// Best-effort answer to "does something already LISTEN on this loopback
+    /// port right now?". A CONNECT probe — it never binds, so it cannot
+    /// disturb an existing listener (MultiTunnel's own included). Inherently
+    /// racy and one-sided: a port that probes free can be bound by another
+    /// process a moment later, and UDP-only or non-loopback occupants are
+    /// invisible — the actual listener bind stays the FINAL authority.
+    /// Never errors; on any probe failure the port simply "looks free".
+    async fn listener_port_occupied(&self, port: u16) -> bool;
+
     /// Enumerate the machine's network adapters with their current
     /// bonding selection (never errors — enumeration fails open to an
     /// empty list, like the rest of the contract's read paths).
diff --git a/harness/ROADMAP.md b/harness/ROADMAP.md
index 6f2348e..5955203 100755
--- a/harness/ROADMAP.md
+++ b/harness/ROADMAP.md
@@ -299,3 +299,39 @@ Design notes at stage open.
 > POSIX-dependent process tests. Mid-stage sandbox revert + scope-violation
 > incident fully remediated (see LEDGER 14:50–15:12Z). Full verdicts:
 > harness/memory/consensus/S1-consensus.md.
+
+## S25 — Windows local TCP port-exclusion detection + listener-port validation `[~]`
+
+User report 2026-11-30: "v0.17 does not start" — diagnostics showed the
+SOCKS listener's bind to 127.0.0.1:10808 failing with WSAEACCES (os error
+10013) across 20 retries; the 0.16.0 diagnostics from the same day failed
+identically, i.e. Windows had shifted its Hyper-V/WSL excluded-port ranges
+over previously-working listener ports. PR #12 added the Settings
+detection; the follow-up hardens parsing, validation, and state handling.
+
+- **Detection**: Settings card runs `netsh int ipv4 show excludedportrange
+  protocol=tcp` (5 s budget) and parses the range table structurally
+  (locale-independent): headers/explanatory text and `*` markers are never
+  ranges; rows are sorted, de-duplicated, and overlaps kept.
+- **Honest failure**: an empty dump, a localized/unknown format, corrupt or
+  reversed-only rows, a non-zero netsh exit, or a timeout are ALL surfaced
+  as "exclusion information unavailable" — never silently as a successful
+  scan with no excluded ports.
+- **Scope**: only the TWO local listener ports (SOCKS/HTTP) are checked;
+  the remote merge-daemon port is a server-side port and is never treated
+  as a local listener (regression-tested).
+- **Replacement flow**: when a listener port is excluded, the card offers
+  candidates outside every excluded range. Applying a replacement ALWAYS
+  re-runs the exclusion scan fresh (ranges shift across reboots — a stale
+  scan must not vouch for a port), validates against exclusions + the
+  other listener, best-effort probes whether another process already
+  listens on the port (non-disruptive loopback CONNECT; the real bind
+  stays the final authority), then persists via `set_settings`.
+- **State consistency**: the in-memory listener port only moves when
+  persistence succeeds; a failed save is reported and the previous port
+  remains in force.
+- Acceptance: parser tests (valid/empty/malformed/unexpected/duplicate/
+  overlap/boundary/whitespace/real-netsh on Windows), validation tests
+  (excluded/collision/occupied/rescan-failure/persistence-failure), merge-
+  port regression test; fmt + clippy `-D warnings` + `cargo check
+  --workspace` green; windows CI runs the real-netsh integration test.
diff --git a/src/port_exclusions.rs b/src/port_exclusions.rs
index 2efbea9..0ffe6da 100644
--- a/src/port_exclusions.rs
+++ b/src/port_exclusions.rs
@@ -2,31 +2,102 @@
 
 use mt_service::TcpPortRange;
 
-/// Parse the numeric start/end columns from `netsh` output.
+/// What a `netsh int ipv4 show excludedportrange` dump contained.
 ///
-/// Header text and optional `*` markers are ignored; malformed or reversed
-/// ranges are discarded rather than treated as valid exclusions.
-pub fn parse_excluded_tcp_port_ranges(output: &str) -> Vec<TcpPortRange> {
-    let mut ranges: Vec<_> = output
-        .lines()
-        .filter_map(|line| {
-            let mut ports = line
-                .split_whitespace()
-                .filter_map(|word| word.parse::<u16>().ok());
-            let start = ports.next()?;
-            let end = ports.next()?;
-            (start <= end).then_some(TcpPortRange { start, end })
-        })
-        .collect();
-    ranges.sort_by_key(|range| (range.start, range.end));
-    ranges.dedup();
-    ranges
+/// The distinction matters: an unrecognized dump (empty output, a localized
+/// or future netsh format, nothing but invalid rows) must NEVER be read as
+/// "no ports are excluded".
+#[derive(Debug, Clone, PartialEq, Eq)]
+pub enum ExclusionParse {
+    /// The output was recognized as a netsh excluded-port-range table. The
+    /// vector is sorted and de-duplicated; it is empty when Windows currently
+    /// excludes no TCP ports.
+    Ranges(Vec<TcpPortRange>),
+    /// The output could not be recognized as a netsh excluded-port-range
+    /// table. Treat exclusion information as UNAVAILABLE, not as empty.
+    Unrecognized,
+}
+
+/// Parse the range rows out of `netsh` excluded-port-range output.
+///
+/// netsh shapes this output independently of locale: a `Start/End` column
+/// header, a dashed separator line, then zero or more rows of exactly two
+/// numbers (an optional trailing `*` marks a range another process pinned).
+/// The parser is therefore structural, not textual:
+///
+/// - header/explanatory text (lines containing non-numeric words) is never a
+///   port range;
+/// - a dashed separator line anchors the table shape — a separator with no
+///   valid rows means a successful scan that found no exclusions;
+/// - numeric-only lines that are not a valid `start end` pair (a single
+///   number, three or more, values beyond u16, or start > end) are corrupt
+///   rows: they never become ranges, and if NO valid row exists they make
+///   the whole dump unrecognized;
+/// - rows are sorted, exact duplicates are dropped, and overlapping rows are
+///   both kept (containment checks remain correct for overlaps);
+/// - empty output is unrecognized, not an empty scan.
+pub fn parse_excluded_tcp_port_ranges(output: &str) -> ExclusionParse {
+    let mut rows: Vec<TcpPortRange> = Vec::new();
+    let mut saw_separator = false;
+    let mut saw_corrupt_row = false;
+
+    for line in output.lines() {
+        let line = line.trim();
+        if line.is_empty() {
+            continue;
+        }
+        if line.chars().all(|c| c == '-' || c.is_ascii_whitespace()) {
+            saw_separator = true;
+            continue;
+        }
+        let mut digits: Vec<&str> = Vec::new();
+        let mut has_text = false;
+        for token in line.split_whitespace() {
+            if token == "*" {
+                continue;
+            }
+            if !token.is_empty() && token.chars().all(|c| c.is_ascii_digit()) {
+                digits.push(token);
+            } else {
+                has_text = true;
+            }
+        }
+        if has_text {
+            continue;
+        }
+        let parsed: Option<(u16, u16)> = if digits.len() == 2 {
+            match (digits[0].parse::<u16>(), digits[1].parse::<u16>()) {
+                (Ok(start), Ok(end)) if start <= end => Some((start, end)),
+                _ => None,
+            }
+        } else {
+            None
+        };
+        match parsed {
+            Some((start, end)) => rows.push(TcpPortRange { start, end }),
+            None => saw_corrupt_row = true,
+        }
+    }
+
+    if !rows.is_empty() {
+        rows.sort_by_key(|range| (range.start, range.end));
+        rows.dedup();
+        ExclusionParse::Ranges(rows)
+    } else if saw_separator && !saw_corrupt_row {
+        ExclusionParse::Ranges(Vec::new())
+    } else {
+        ExclusionParse::Unrecognized
+    }
 }
 
 #[cfg(test)]
 mod tests {
     use super::*;
 
+    fn range(start: u16, end: u16) -> TcpPortRange {
+        TcpPortRange { start, end }
+    }
+
     #[test]
     fn parses_and_normalizes_netsh_port_ranges() {
         let output = "\
@@ -40,22 +111,145 @@ Start Port    End Port
 
         assert_eq!(
             parse_excluded_tcp_port_ranges(output),
-            vec![
-                TcpPortRange {
-                    start: 5357,
-                    end: 5357
-                },
-                TcpPortRange {
-                    start: 50000,
-                    end: 50010
-                }
-            ]
+            ExclusionParse::Ranges(vec![range(5357, 5357), range(50000, 50010)])
+        );
+    }
+
+    #[test]
+    fn no_excluded_ranges_is_a_successful_empty_scan() {
+        let output = "\
+Protocol tcp Port Exclusion Ranges
+Start Port    End Port
+----------    --------
+";
+        assert_eq!(
+            parse_excluded_tcp_port_ranges(output),
+            ExclusionParse::Ranges(Vec::new())
+        );
+    }
+
+    #[test]
+    fn malformed_lines_are_skipped_but_valid_rows_survive() {
+        let output = "\
+Protocol tcp Port Exclusion Ranges
+Start Port    End Port
+----------    --------
+abc 10
+      5357        5357
+10 9
+70000 70001
+   2869  2869   *
+";
+        assert_eq!(
+            parse_excluded_tcp_port_ranges(output),
+            ExclusionParse::Ranges(vec![range(2869, 2869), range(5357, 5357)])
+        );
+    }
+
+    #[test]
+    fn invalid_rows_without_valid_ones_are_unrecognized() {
+        let output = "\
+Protocol tcp Port Exclusion Ranges
+Start Port    End Port
+----------    --------
+10 9
+70000 70001
+";
+        assert_eq!(
+            parse_excluded_tcp_port_ranges(output),
+            ExclusionParse::Unrecognized
+        );
+    }
+
+    #[test]
+    fn empty_output_is_unrecognized() {
+        assert_eq!(
+            parse_excluded_tcp_port_ranges(""),
+            ExclusionParse::Unrecognized
+        );
+        assert_eq!(
+            parse_excluded_tcp_port_ranges("   \n\t\n"),
+            ExclusionParse::Unrecognized
+        );
+    }
+
+    #[test]
+    fn unexpected_output_format_is_unrecognized() {
+        assert_eq!(
+            parse_excluded_tcp_port_ranges("The command completed successfully.\n"),
+            ExclusionParse::Unrecognized
+        );
+        assert_eq!(
+            parse_excluded_tcp_port_ranges("Start Port    End Port\n"),
+            ExclusionParse::Unrecognized
+        );
+    }
+
+    #[test]
+    fn duplicates_are_removed_and_overlaps_are_both_kept() {
+        let output = "\
+----------
+     50000       50010
+     50000       50010
+     50000       50059
+     40000       40100
+     40000       40100
+";
+        assert_eq!(
+            parse_excluded_tcp_port_ranges(output),
+            ExclusionParse::Ranges(vec![
+                range(40000, 40100),
+                range(50000, 50010),
+                range(50000, 50059),
+            ])
+        );
+    }
+
+    #[test]
+    fn whitespace_and_marker_variations_parse() {
+        let output = "\r\n\tStart\tPort\tEnd\tPort\r\n----------    --------\r\n\t5357\t5357\t*\r\n  2869   2869\r\n";
+        assert_eq!(
+            parse_excluded_tcp_port_ranges(output),
+            ExclusionParse::Ranges(vec![range(2869, 2869), range(5357, 5357)])
+        );
+    }
+
+    #[test]
+    fn range_boundaries_are_inclusive() {
+        let scan = ExclusionParse::Ranges(vec![range(50000, 50010)]);
+        let ExclusionParse::Ranges(ranges) = scan else {
+            panic!("expected ranges");
+        };
+        assert!(ranges[0].contains(50000));
+        assert!(ranges[0].contains(50010));
+        assert!(!ranges[0].contains(49999));
+        assert!(!ranges[0].contains(50011));
+    }
+
+    #[test]
+    fn a_single_number_is_never_a_range() {
+        assert_eq!(
+            parse_excluded_tcp_port_ranges("----------\n5357\n"),
+            ExclusionParse::Unrecognized
         );
     }
 
+    /// Real `netsh` output on an actual Windows machine: the parse must be
+    /// recognized either way and must never depend on WHICH ranges this
+    /// machine currently excludes. `show` needs no elevation.
+    #[cfg(windows)]
     #[test]
-    fn ignores_malformed_and_reversed_ranges() {
-        let output = "Start Port End Port\nabc 10\n10 9\n70000 70001\n";
-        assert!(parse_excluded_tcp_port_ranges(output).is_empty());
+    fn real_netsh_output_parses_or_is_honestly_unrecognized() {
+        let output = std::process::Command::new("netsh")
+            .args(["int", "ipv4", "show", "excludedportrange", "protocol=tcp"])
+            .output()
+            .expect("netsh exists on Windows");
+        assert!(output.status.success(), "netsh exited: {}", output.status);
+        match parse_excluded_tcp_port_ranges(&String::from_utf8_lossy(&output.stdout)) {
+            ExclusionParse::Ranges(_) => {}
+            ExclusionParse::Unrecognized => {
+                panic!("live netsh output was not recognized — parser shape drifted")
+            }
+        }
     }
 }
diff --git a/src/real_service.rs b/src/real_service.rs
index ecfaf2e..07017b5 100755
--- a/src/real_service.rs
+++ b/src/real_service.rs
@@ -2011,9 +2011,15 @@ impl MtService for RealService {
                     format!("netsh TCP port-exclusion check failed: {detail}")
                 });
             }
-            Ok(crate::port_exclusions::parse_excluded_tcp_port_ranges(
+            match crate::port_exclusions::parse_excluded_tcp_port_ranges(
                 &String::from_utf8_lossy(&output.stdout),
-            ))
+            ) {
+                crate::port_exclusions::ExclusionParse::Ranges(ranges) => Ok(ranges),
+                crate::port_exclusions::ExclusionParse::Unrecognized => Err(
+                    "netsh output was not recognized as a TCP port-exclusion table — exclusion state is UNKNOWN"
+                        .to_string(),
+                ),
+            }
         }
         #[cfg(not(windows))]
         {
@@ -2021,6 +2027,25 @@ impl MtService for RealService {
         }
     }
 
+    async fn listener_port_occupied(&self, port: u16) -> bool {
+        // Best-effort CONNECT probe against the loopback: a completed TCP
+        // connect proves SOMETHING accepts connections on that port, while
+        // any failure (refused, filtered, timeout) just means "probably
+        // free". It never binds, so it cannot disturb an existing listener
+        // (MultiTunnel's own included). The real listener bind in the data
+        // path stays the final authority — a port that probes free can be
+        // bound by another process a moment later.
+        if port == 0 {
+            return false;
+        }
+        let probe = tokio::time::timeout(
+            Duration::from_millis(500),
+            tokio::net::TcpStream::connect(("127.0.0.1", port)),
+        )
+        .await;
+        matches!(probe, Ok(Ok(_)))
+    }
+
     async fn set_settings(&self, settings: SettingsView) -> Result<(), String> {
         let mut file = SettingsFile::load(&self.core.paths.settings_file());
         let autostart_changed = file.settings.autostart != settings.autostart;
```

