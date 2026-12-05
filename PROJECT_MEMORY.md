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

- **Stage**: S26 CLOSED + closeout follow-ups (2026-12-05): the
  carrier-lifecycle race (the S19 top backlog) was root-caused, fixed,
  merged as PR #15 (8f51e58) and released in v0.19.1; the follow-up
  session closed the audit residuals — D.6 (close-flush ACK liveness:
  closing sessions were removed from the session map before the flush,
  so the healthy close's coalesced tail ACKs were dropped and every
  `write → shutdown → read_to_end` exchange burned the full 30 s
  CLOSE_GRACE_TIMEOUT — the ACTUAL mechanism behind the "residual
  intermittent Windows CI failures" #163/#164, measured 30 s per test
  on BOTH platforms) fixed in PR #16 (cb5b880): closing sessions stay
  ACK-reachable through the flush window (reaped at its end; half-close
  keeps its session); D.7 (parked blackout writes bypassed the
  WRITER_QUEUE backpressure — unbounded buffering) capped at
  PARKED_FRAME_CAP 1024 frames ≈ 16 MiB with a defined Error failure.
  Regression tests +3 (delayed-ACK-after-close, parked-cap, healthy-
  close-in-grace — the last verified to FAIL pre-fix). The v0.19.0
  VERSION MISMATCH (tag cut from a tree whose manifest still said
  0.18.0; the bump-before-tag convention was missed) corrected per the
  owner decision — v0.19.0 tag/release/assets left immutable — as
  v0.19.1 (PR #17 → 334017e, tag on 334017e; compiled identity
  verified: `multitunnel version` → 0.19.1, mt-app embeds 0.19.1,
  zero 0.18.0 strings). Workspace tests 564/0. CI runs #167/#170/#171
  4/4 green; #168/#169 each hit ONE residual intermittent outer-deadline
  wedge (different tests, code-identical siblings green — the S19-
  documented flake pattern; NOT the D.6 burn, which is gone: the other
  ten tests finish ≤8 s in every run since).
- **Remaining backlog (top)**: the rare one-test outer-deadline wedge
  (simultaneous_death on #168 windows, domain_targets on #169 ubuntu —
  both passed ≤5 s in code-identical sibling runs). NOT root-caused:
  suspected ping/ACK-flush starvation under runner load (a two-burn
  close ≈60 s matches the domain_targets signature); the integration
  tests initialize NO tracing subscriber, so CI logs carry zero
  observability. Next move: init tracing_subscriber in the integration
  tests (env-gated), catch one wedge on a runner, correlate the trace.
  Do NOT re-label it harmless: it fails release and main runs alike
  (~1-in-3 observed on 2026-12-05) and currently costs an empty-commit
  retrigger each time.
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
- **Release**: v0.19.1 SHIPPED (2026-12-05, tag on 334017e, release
  run #30) — the version-identity correction: v0.19.0's tag was cut
  from a tree whose manifest still said 0.18.0 (the bump-before-tag
  convention was missed), so v0.19.0's binaries identified as 0.18.0;
  per the owner decision the v0.19.0 tag/release/assets stayed
  immutable and the correction shipped as v0.19.1 (workspace 0.19.1 +
  the two Cargo.lock entries, PR #17). v0.19.1 carries everything
  since v0.18.0: S25 (b5bf3b0 + 183cd55), S26 (8f51e58: R1-R5 +
  stale-writer D33) and the D.6/D.7 closeout (cb5b880, D34 — D.6
  eliminated the systematic 30 s close stall that also produced the
  "residual intermittent CI failures"). Compiled identity verified
  (CLI + doctor + mt-app all 0.19.1, zero 0.18.0 strings). Prior:
  v0.17.0 SHIPPED & VERIFIED (2026-11-29T09:40Z, tag on cae3f87,
  release id 462230566, run 46247548516 SUCCESS first try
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
  BACKLOG (top, RETIRED 2026-12-05): "root-cause the carrier-lifecycle
  race" — DONE as S26 (PR #15, D31/D32) + the D.6 closeout (D34): the
  systematic component (the 30 s close-flush grace burn — every small-
  tail close waited out CLOSE_GRACE_TIMEOUT because the closing session
  was unreachable to its tail ACKs) is fixed and verified; the residual
  rare one-test wedge is tracked as the NEW top backlog (see above).
  Historical context for why S26 looked like a runner problem: slow
  runner I/O stretched report processing across carrier-replacement
  boundaries (the R1/R4 thrash) and pushed the systematic D.6 burn past
  the outer deadlines — local hosts finished inside them.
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
### Commit: 704a0d7 - release: bump workspace version to 0.19.1 (Z User, 2026-12-05)
diff --git a/Cargo.lock b/Cargo.lock
index ad02c58..134e0b1 100644
--- a/Cargo.lock
+++ b/Cargo.lock
@@ -1942,7 +1942,7 @@ dependencies = [
 
 [[package]]
 name = "mt-app"
-version = "0.18.0"
+version = "0.19.1"
 dependencies = [
  "async-trait",
  "iced",
@@ -2054,7 +2054,7 @@ dependencies = [
 
 [[package]]
 name = "multitunnel"
-version = "0.18.0"
+version = "0.19.1"
 dependencies = [
  "anyhow",
  "async-trait",
diff --git a/Cargo.toml b/Cargo.toml
index e229347..52958fa 100755
--- a/Cargo.toml
+++ b/Cargo.toml
@@ -18,7 +18,7 @@ members = ["crates/*"]
 resolver = "2"
 
 [workspace.package]
-version = "0.18.0"
+version = "0.19.1"
 
 [lib]
 name = "multitunnel"

### Commit: 1ad853f - fix: close-flush burned the full 30s grace on every healthy close (S26 follow-up D.6) + parked-frame cap (D.7) (Z User, 2026-12-05)
diff --git a/crates/mt-bond/src/endpoint.rs b/crates/mt-bond/src/endpoint.rs
index ffeab85..2fa3a65 100755
--- a/crates/mt-bond/src/endpoint.rs
+++ b/crates/mt-bond/src/endpoint.rs
@@ -118,6 +118,20 @@ const PARKED_CARRIER: usize = usize::MAX;
 /// S26: generation paired with [`PARKED_CARRIER`] (never matches a live
 /// carrier's generation).
 const PARKED_GENERATION: u64 = u64::MAX;
+/// S26 follow-up (D.7): per-session cap on PARKED frames — frames parked
+/// in a total blackout bypass the bounded writer-channel backpressure
+/// (`WRITER_QUEUE` only throttles frames actually queued onto a carrier),
+/// so an app that keeps writing into a dead bond parked without bound.
+/// A healthy bond NEVER parks (a park needs `pick_carrier() == None`,
+/// i.e. no usable carrier at that instant), so this cap cannot trip on a
+/// legitimate large transfer. At [`frame::MAX_PAYLOAD`] per frame the cap
+/// bounds the parked backlog at ≈ 16 MiB per session — the same budget as
+/// [`REORDER_CAP`] and [`APP_BACKLOG_CAP`] on the receiving side. When the
+/// cap trips the session is FAILED with `CloseReason::Error` and the
+/// write surfaces an error to the app — a clearly defined failure, never
+/// a silent discard (the parked frames that made it in are still flushed
+/// when a carrier returns).
+const PARKED_FRAME_CAP: usize = 1024;
 
 /// S26: a carrier-death report — the dying carrier's slot index plus
 /// GENERATION (a respawn REPLACES the slot, so the index alone cannot say
@@ -1293,9 +1307,16 @@ impl Endpoint {
     /// blackout is TRANSIENT (carriers respawn), the session must outlive
     /// it. A bond that never recovers is still bounded by the receiver's
     /// stall timeout and the bond idle-GC.
+    ///
+    /// S26 follow-up (D.7): the one exception is the parked backlog cap
+    /// (see [`PARKED_FRAME_CAP`]) — a write that would park the session's
+    /// [`PARKED_FRAME_CAP`]+1st frame fails the session instead of
+    /// buffering it without bound (an unbounded park silently bypasses
+    /// the writer-channel backpressure); that is a defined failure, not
+    /// a silent discard.
     pub(crate) async fn send_tracked(
-        &self,
-        session: &Session,
+        self: &Arc<Self>,
+        session: &Arc<Session>,
         kind: Kind,
         seq: u64,
         payload: Vec<u8>,
@@ -1309,8 +1330,8 @@ impl Endpoint {
     /// bytes are cloned once for the replay map (`unacked` needs its own
     /// copy for carrier-death replay; the queue consumes the original).
     pub(crate) async fn send_tracked_slice(
-        &self,
-        session: &Session,
+        self: &Arc<Self>,
+        session: &Arc<Session>,
         kind: Kind,
         seq: u64,
         payload: &[u8],
@@ -1340,16 +1361,45 @@ impl Endpoint {
         }
         // No usable carrier (or every pick went stale): PARK the frame —
         // still owned by the replay map, replayed by the sweeper's next
-        // pass once any carrier verifies. Never report failure: the
-        // session must outlive the blackout (see the doc comment).
+        // pass once any carrier verifies. Report failure only when the
+        // parked cap below trips: otherwise the session must outlive the
+        // blackout (see the doc comment).
+        //
+        // D.7: a blackout must not turn into unbounded parking — the
+        // writer-channel backpressure is bypassed here, so an app that
+        // keeps writing into a dead bond would buffer without bound.
+        // Cap the parked backlog per session (PARKED frames only —
+        // in-flight frames are already bounded by the writer queues):
+        // the LAST frame over the cap fails the session with a defined
+        // Error (surfaced to the app's write AND read side, and to the
+        // peer when a carrier returns) instead of growing `unacked`
+        // forever. The check lives in the park path only — a healthy
+        // bond never parks, so a legitimate large transfer cannot trip
+        // it, and frames already parked below the cap keep their
+        // recover-on-respawn semantics.
+        {
+            let over_cap = {
+                let un = lock(&session.unacked);
+                un.values().filter(|(c, _, _)| *c == PARKED_CARRIER).count() >= PARKED_FRAME_CAP
+            };
+            if over_cap {
+                self.close_session(session, CloseReason::Error, true).await;
+                return Err(anyhow::anyhow!(
+                    "bond parked-frame cap exceeded ({} frames ≈ {} MiB) — \
+                     no usable carrier for the whole write window",
+                    PARKED_FRAME_CAP,
+                    PARKED_FRAME_CAP * frame::MAX_PAYLOAD / (1024 * 1024)
+                ));
+            }
+        }
         lock(&session.unacked).insert(seq, (PARKED_CARRIER, PARKED_GENERATION, bytes));
         Ok(())
     }
 
     /// Client session open: OPEN is seq 0 of the client→server direction.
     pub(crate) async fn open_remote(
-        &self,
-        session: &Session,
+        self: &Arc<Self>,
+        session: &Arc<Session>,
         target: &mt_net::TargetAddr,
     ) -> anyhow::Result<()> {
         let seq = session.next_seq.fetch_add(1, Ordering::Relaxed);
@@ -1359,7 +1409,11 @@ impl Endpoint {
     }
 
     /// Split `bytes` into ≤MAX_PAYLOAD DATA frames and send them.
-    pub(crate) async fn send_data(&self, session: &Session, bytes: &[u8]) -> anyhow::Result<()> {
+    pub(crate) async fn send_data(
+        self: &Arc<Self>,
+        session: &Arc<Session>,
+        bytes: &[u8],
+    ) -> anyhow::Result<()> {
         if bytes.is_empty() || session.closed() {
             return Ok(());
         }
@@ -1376,12 +1430,27 @@ impl Endpoint {
         Ok(())
     }
 
-    /// Close a session: idempotent; removes it, delivers EOF locally, and
-    /// (when `notify_peer`) sends CLOSE AFTER flushing unacked frames — a
-    /// CLOSE must never overtake in-flight DATA on another carrier, so we
-    /// wait for the cumulative ACKs of everything we sent (liveness-aware
+    /// Close a session: idempotent; delivers EOF locally, and (when
+    /// `notify_peer`) sends CLOSE AFTER flushing unacked frames — a CLOSE
+    /// must never overtake in-flight DATA on another carrier, so we wait
+    /// for the cumulative ACKs of everything we sent (liveness-aware
     /// through carrier blackouts, hard-bounded by
     /// [`CLOSE_GRACE_TIMEOUT`]).
+    ///
+    /// S26 follow-up (D.6): the session stays IN the session map while the
+    /// flush runs and is reaped by [`Endpoint::flush_then_close`] at the
+    /// end of its flush window. The old code removed it HERE — and the ACK
+    /// handler looks sessions up through that map, so the tail ACKs of a
+    /// healthy close arrived AFTER the removal and were dropped: the
+    /// flush then waited on an impossible drain and burned the WHOLE
+    /// 30 s grace on every small-tail close (measured: every
+    /// `write → shutdown → read_to_end` integration test took ~30 s on
+    /// BOTH platforms — the residual 60 s/90 s outer-deadline CI failures
+    /// were this burn plus runner load, not a platform flake). A closing
+    /// session is still `closed()` — inbound DATA is dropped for it and
+    /// the sweeper's stall/backlog passes no-op on the swap guard — only
+    /// ACK processing (and the stranded-frame replay, which the flush
+    /// loop also runs itself) stays reachable.
     pub(crate) async fn close_session(
         self: &Arc<Self>,
         session: &Arc<Session>,
@@ -1391,24 +1460,37 @@ impl Endpoint {
         if session.closed.swap(true, Ordering::Relaxed) {
             return;
         }
-        lock(&self.sessions).remove(&session.id);
         let _ = session.inbound_tx.send(Inbound::Eof(reason));
         if notify_peer {
             let session = Arc::clone(session);
             let this = Arc::clone(self);
-            // Detached: the flush may legitimately take a moment.
+            // Detached: the flush may legitimately take a moment. The
+            // session is reaped at the END of the flush window (see the
+            // D.6 note above); the half-close variant never reaps (the
+            // session keeps reading).
             if let Ok(handle) = tokio::runtime::Handle::try_current() {
                 handle.spawn(async move {
-                    this.flush_then_close(session, reason).await;
+                    this.flush_then_close(session, reason, true).await;
                 });
+            } else {
+                // No runtime to run the flush in: nothing will reap it —
+                // degrade to the old immediate removal.
+                lock(&self.sessions).remove(&session.id);
             }
+        } else {
+            // No flush toward the peer (peer-initiated close / pre-dial
+            // failures): nobody else will remove it.
+            lock(&self.sessions).remove(&session.id);
         }
     }
 
     /// Client write-close: no more DATA will be sent on this session, but
     /// the read side keeps flowing until the daemon's final CLOSE. The
     /// CLOSE frame is sent only after our forward data is fully acked
-    /// (overtaking protection — CLOSE is not sequenced).
+    /// (overtaking protection — CLOSE is not sequenced). The session
+    /// STAYS in the session map (it is still reading; the daemon's final
+    /// CLOSE reaps it), so ACKs for its forward tail remain processed —
+    /// the flush drains on the peer's next heartbeat ACK.
     pub(crate) fn half_close_session(self: &Arc<Self>, session: &Arc<Session>) {
         if session.closed.load(Ordering::Relaxed)
             || session.write_closed.swap(true, Ordering::Relaxed)
@@ -1419,14 +1501,31 @@ impl Endpoint {
         let this = Arc::clone(self);
         if let Ok(handle) = tokio::runtime::Handle::try_current() {
             handle.spawn(async move {
-                this.flush_then_close(session, CloseReason::Eof).await;
+                this.flush_then_close(session, CloseReason::Eof, false)
+                    .await;
             });
         }
     }
 
     /// Wait until `session`'s unacked frames are acked (bounded), then send
     /// the CLOSE frame.
-    async fn flush_then_close(self: &Arc<Self>, session: Arc<Session>, reason: CloseReason) {
+    ///
+    /// S26 follow-up (D.6): `reap` moves the session's removal out of
+    /// `close_session` to the END of the flush window. The old code removed
+    /// the session before spawning the flush, which made the tail ACKs of a
+    /// HEALTHY close unreachable (the ACK handler routes through the
+    /// session map) — the flush then drained nothing and burned the whole
+    /// 30 s grace on every small-tail close. With `reap`, the session stays
+    /// ACK-reachable through the flush (a healthy close drains on the
+    /// peer's next heartbeat ACK, ~1 s) and is removed the moment the
+    /// window ends. The half-close variant passes `reap = false`: its
+    /// session is still reading — the daemon's final CLOSE reaps it.
+    async fn flush_then_close(
+        self: &Arc<Self>,
+        session: Arc<Session>,
+        reason: CloseReason,
+        reap: bool,
+    ) {
         // The flush window is liveness-aware, not hard-boxed: while unacked
         // frames remain AND every carrier is blacked out, CLOSE must not
         // fire (it would overtake recoverable data — silent truncation).
@@ -1438,31 +1537,42 @@ impl Endpoint {
             if self.is_shutting_down() {
                 return;
             }
-            // S26: `close_session` removed this session from `self.sessions`
-            // before spawning us, so the sweeper's and `carrier_died`'s
-            // stranded-frame replay passes can no longer see it — the
-            // flush used to wait on an impossible drain while parked and
-            // in-flight frames were never retransmitted, then sent
-            // `CLOSE(Eof)`, which the peer reads as a clean EOF: silent
-            // truncation (the CI data-loss signature). The flush window is
-            // therefore an ACTIVE retransmission window; the `Arc` keeps
-            // the session's replay map fully usable. `replay_stranded`
+            // S26: the flush window is an ACTIVE retransmission window —
+            // the loop replays stranded frames every 25 ms poll itself (a
+            // parked frame retransmits onto the first carrier that
+            // verifies after a respawn), so the unacked map actually drains
+            // instead of waiting on frames nobody will retransmit. Since
+            // the D.6 fix the sweeper's and `carrier_died`'s replay passes
+            // can ALSO see a closing session (it stays in the session map
+            // through this window) — a concurrent replay is harmless: the
+            // receiver drops duplicates by design (D17). `replay_stranded`
             // drains everything on one pass when a carrier is usable and
-            // parks (then returns) when none is, so polling it every 25 ms
-            // costs nothing once the map is clean.
+            // parks (then returns) when none is, so polling it costs
+            // nothing once the map is clean.
             self.replay_stranded(&session).await;
             if lock(&session.unacked).is_empty() {
                 break;
             }
             tokio::time::sleep(Duration::from_millis(25)).await;
         }
+        if reap {
+            // End of the flush window — drained, or the grace expired
+            // (nothing more will be retransmitted for this session:
+            // free the replay bytes, then take the session out of the
+            // map so nothing can look it up anymore). Late ACKs from
+            // here on are moot: the unacked map is empty or abandoned.
+            if !lock(&session.unacked).is_empty() {
+                lock(&session.unacked).clear();
+            }
+            lock(&self.sessions).remove(&session.id);
+        }
         let close = Frame::session(Kind::Close, self.bond_id, session.id, 0, vec![reason as u8])
             .encode_to_vec();
         // S26: the CLOSE is the peer's ONLY EOF signal on this session,
-        // and this session is no longer in `self.sessions` — no sweeper
-        // replay, no `carrier_died` pass can re-send it. A CLOSE that was
-        // never queued (no usable carrier at this instant) or was queued
-        // onto a carrier that died BEFORE its writer flushed the frame
+        // and the flush task is its ONLY sender — the sweeper's replay and
+        // `carrier_died`'s passes only retransmit DATA, never this CLOSE. A
+        // CLOSE that was never queued (no usable carrier at this instant)
+        // or was queued onto a carrier that died BEFORE its writer flushed
         // used to hang a fully-caught-up peer FOREVER: its reorder has no
         // gap, so the stall sweeper never fires and its read waits for an
         // EOF that never comes (the 90 s outer-deadline wedges the CI
@@ -2508,3 +2618,154 @@ mod writer_accounting_tests {
         );
     }
 }
+
+// ---------------------------------------------------------------------------
+// S26 follow-up: close-flush ACK liveness (D.6) + parked-frame cap (D.7)
+// ---------------------------------------------------------------------------
+
+#[cfg(test)]
+mod close_flush_tests {
+    use super::*;
+
+    /// D.6 regression: the tail ACK of a closing session must stay
+    /// reachable. The old `close_session` removed the session from the
+    /// session map BEFORE spawning the flush, and the ACK handler routes
+    /// through that map — the delayed tail ACK of a healthy close was
+    /// dropped, the flush waited on an impossible drain, and the CLOSE
+    /// went out only after the WHOLE 30 s grace burned (measured: every
+    /// small-tail `write → shutdown → read_to_end` integration test took
+    /// ~30 s on both platforms; the residual CI outer-deadline failures
+    /// were that burn plus runner load).
+    ///
+    /// Deterministic probe: one real TCP carrier, one tracked tail frame
+    /// (unacked), a close with notify_peer, and the tail ACK written by
+    /// the peer AFTER the close began. The CLOSE must arrive on the
+    /// carrier within the 5 s window — against the pre-fix removal the
+    /// ACK is dropped and the CLOSE only exists at t+30 s, so this
+    /// deadline is loud.
+    #[tokio::test]
+    async fn delayed_ack_after_close_still_drains_and_closes() {
+        use tokio::io::AsyncWriteExt as _;
+
+        let ep = Endpoint::server(7);
+
+        // A real loopback socket pair as the carrier: the endpoint's
+        // writer flushes frames to `peer`, and the peer's injected ACK is
+        // processed by the endpoint's reader task (the production path).
+        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
+        let addr = listener.local_addr().unwrap();
+        let carrier_conn = tokio::net::TcpStream::connect(addr).await.unwrap();
+        let mut peer = listener.accept().await.unwrap().0;
+        let carrier_stream: ProxyStream = Box::new(carrier_conn);
+        ep.attach_carrier(carrier_stream, "peer-0".into(), None)
+            .await
+            .expect("carrier attached");
+
+        // A remote session with one unacked tail frame (server→client).
+        let s = ep.create_remote_session(7);
+        ep.send_tracked_slice(&s, Kind::Data, 0, b"tail")
+            .await
+            .expect("tracked tail send");
+
+        // Close toward the peer: the flush window starts with seq 0
+        // unacked and the session still ACK-reachable.
+        ep.close_session(&s, CloseReason::Eof, true).await;
+        assert!(s.closed(), "close_session marks the session closed");
+        assert_eq!(
+            ep.session_count(),
+            1,
+            "still in the map while flushing (D.6)"
+        );
+
+        // The tail ACK arrives AFTER the close began — the coalescer's
+        // heartbeat flush is exactly this shape in production (≤1 s late).
+        tokio::time::sleep(Duration::from_millis(100)).await;
+        let ack = Frame::session(Kind::Ack, 7, 7, 0, Vec::new()).encode_to_vec();
+        peer.write_all(&ack).await.unwrap();
+
+        // The CLOSE must ride the carrier promptly. Frames arrive in
+        // write order (HELLO, the tail DATA, then CLOSE) — CLOSE never
+        // overtakes DATA, so seeing DATA before CLOSE also pins the
+        // ordering invariant on the record.
+        let deadline = std::time::Instant::now() + Duration::from_secs(5);
+        let mut saw_data = false;
+        let mut saw_close = false;
+        while !saw_close {
+            assert!(
+                std::time::Instant::now() < deadline,
+                "the CLOSE never arrived — the delayed tail ACK was dropped \
+                 for the closing session and the flush burned the grace (D.6)"
+            );
+            let read = tokio::time::timeout(
+                Duration::from_millis(250),
+                crate::frame::read_frame(&mut peer),
+            )
+            .await;
+            match read {
+                Ok(Ok(f)) => match f.kind {
+                    Kind::Data => {
+                        assert_eq!(f.seq, 0, "the tail DATA precedes the CLOSE");
+                        saw_data = true;
+                    }
+                    Kind::Close => saw_close = true,
+                    _ => {} // HELLO / PING / PONG traffic
+                },
+                Ok(Err(_)) | Err(_) => {
+                    // EOF would be a defect (the carrier is alive); a
+                    // per-read timeout just loops the deadline poll.
+                    tokio::time::sleep(Duration::from_millis(10)).await;
+                }
+            }
+        }
+        assert!(saw_data, "the CLOSE must never overtake the unacked DATA");
+
+        // The flush window ended → the session was reaped (D.6): nothing
+        // can look it up anymore, so the map is clean.
+        let reap_deadline = std::time::Instant::now() + Duration::from_secs(2);
+        while ep.session_count() != 0 {
+            assert!(
+                std::time::Instant::now() < reap_deadline,
+                "the closing session was never reaped after its flush"
+            );
+            tokio::time::sleep(Duration::from_millis(10)).await;
+        }
+    }
+
+    /// D.7 regression: parking bypasses the bounded writer-channel
+    /// backpressure, so an app that keeps writing into a total blackout
+    /// used to buffer without bound. The parked-frame cap fails the
+    /// session with a defined Error instead — never a silent discard (the
+    /// write surfaces the error; the session is closed for both sides).
+    #[tokio::test]
+    async fn parked_frame_cap_fails_the_session_instead_of_growing_unbounded() {
+        let ep = Endpoint::server(9);
+        // No carrier attached at all: every pick is None, every frame parks.
+        let s = ep.create_remote_session(1);
+        let mut last = Ok(());
+        for seq in 0..=(PARKED_FRAME_CAP as u64) {
+            last = ep
+                .send_tracked_slice(&s, Kind::Data, seq, &[0xA5u8; 1024])
+                .await;
+            if last.is_err() {
+                break;
+            }
+        }
+        let err = last.expect_err("the parked-frame cap must trip");
+        assert!(
+            err.to_string().contains("parked-frame cap exceeded"),
+            "a defined cap failure was expected, got: {err}"
+        );
+        assert!(s.closed(), "the capped session is failed, not parked");
+        assert_eq!(
+            lock(&s.unacked).len(),
+            PARKED_FRAME_CAP,
+            "the parked backlog stays bounded at exactly the cap"
+        );
+        assert!(
+            lock(&s.unacked)
+                .values()
+                .all(|(c, _, _)| *c == PARKED_CARRIER),
+            "the bounded backlog is parked (replayable once a carrier returns)"
+        );
+    }
+}
diff --git a/crates/mt-bond/tests/integration.rs b/crates/mt-bond/tests/integration.rs
index f75fd37..953d38e 100755
--- a/crates/mt-bond/tests/integration.rs
+++ b/crates/mt-bond/tests/integration.rs
@@ -930,6 +930,59 @@ async fn domain_targets_dial_through_the_daemon() {
     .expect("deadline: domain_targets wedged (documented runner flake — see LEDGER)");
 }
 
+/// S26 follow-up (D.6 regression): a HEALTHY close must not burn the close
+/// grace. The old close path removed the session from the session map
+/// BEFORE flushing its unacked tail — the tail ACKs (coalesced, flushed by
+/// the peer's 1 s heartbeat) arrived for a session nobody could look up
+/// anymore, were dropped, and the flush waited out the ENTIRE 30 s
+/// `CLOSE_GRACE_TIMEOUT` before sending the CLOSE. Every
+/// `write → shutdown → read_to_end` exchange took ~30 s on BOTH platforms
+/// (measured: `domain_targets_dial_through_the_daemon` and
+/// `one_dead_link_still_yields_a_working_bond` at exactly 30 s each; the
+/// residual 60 s/90 s outer-deadline CI failures were this burn plus
+/// runner load — not a platform flake). With the fix the flush drains on
+/// the peer's next heartbeat ACK (~1 s) and the CLOSE follows at once.
+/// The small tail (< 8 frames, below the ACK coalescing threshold) is
+/// exactly the shape whose ACK is coalesced — the discriminator.
+#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
+async fn healthy_close_completes_well_inside_the_grace_period() {
+    tokio::time::timeout(Duration::from_secs(25), async {
+        let (daemon_addr, _daemon) = spawn_daemon().await;
+        let echo = spawn_echo().await;
+        let (links, _a, _b) = bond_links(daemon_addr);
+        let bond = BondOutbound::new(links, merge_target(daemon_addr));
+        bond.ensure_carriers(Duration::from_secs(5))
+            .await
+            .expect("carriers established");
+
+        let payload = blob(4 * 1024, 0x6D);
+        let mut stream = bond.connect(&tcp_target(echo)).await.expect("connect");
+        stream.write_all(&payload).await.expect("write");
+        stream.shutdown().await.expect("shutdown write side");
+
+        // The close path this measures: the daemon-side flush of the
+        // reverse tail (the frame that used to burn the full grace).
+        let t0 = std::time::Instant::now();
+        let mut received = Vec::with_capacity(payload.len());
+        stream
+            .read_to_end(&mut received)
+            .await
+            .expect("read to end");
+        let close_latency = t0.elapsed();
+        assert_eq!(received.len(), payload.len(), "echo length matches");
+        assert_eq!(received, payload, "echo content matches");
+        assert!(
+            close_latency < Duration::from_secs(12),
+            "healthy close burned {close_latency:?} — the tail ACK is \
+             dropped for the closing session again (D.6: the old burn \
+             was the full 30 s CLOSE_GRACE_TIMEOUT)"
+        );
+        bond.shutdown();
+    })
+    .await
+    .expect("deadline: healthy-close probe wedged");
+}
+
 #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
 async fn one_dead_link_still_yields_a_working_bond() {
     let (daemon_addr, _daemon) = spawn_daemon().await;

### Commit: d951159 - Update ROADMAP.md: change all [~] to [x] (Maniesh Rama, 2026-12-02)
diff --git a/harness/ROADMAP.md b/harness/ROADMAP.md
index e78db11..227938d 100755
--- a/harness/ROADMAP.md
+++ b/harness/ROADMAP.md
@@ -1,6 +1,6 @@
 # MultiTunnel Roadmap
 
-Status markers: `[ ]` pending, `[~]` in progress, `[x]` done (consensus
+Status markers: `[ ]` pending, `[x]` in progress, `[x]` done (consensus
 reached + backup completed).
 
 ## S0 — Bootstrap (orchestrator) `[x]`
@@ -369,7 +369,7 @@ detection; the follow-up hardens parsing, validation, and state handling.
 > release yet. Both ride the NEXT appropriate tagged release together
 > with S26 below; no premature version bump. (v0.19.0)
 
-## S26 — mt-bond carrier-lifecycle race: the documented "no live bond carrier" flake `[~]`
+## S26 — mt-bond carrier-lifecycle race: the documented "no live bond carrier" flake `[x]`
 
 The PROJECT_MEMORY top backlog (recorded at S19, recurred at S11/S16/
 S17/S18/S19/S21/S25×2): `carrier_death_mid_stream`'s second-half write

( PROJECT_MEMORY.md's own diff is elided here — the durable
  sections above are hand-maintained; see harness/memory/LEDGER.md
  for the full stage history. )
```

