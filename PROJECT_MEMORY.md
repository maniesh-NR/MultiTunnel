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

- **UI foundation (Execution 21, 2026-12-08)**: visual hierarchy is helper-only
  (`theme.rs`: screen_title / section_heading / card_heading / primary_text /
  secondary_text / metadata_text / small_metadata_text / warning_text /
  error_text / success_text / hint_text; 55 inline sites converted, 68 helper
  call sites in total). iced 0.13
  has NO focus traversal, focus ring or accessibility tree - keyboard
  accessibility is NOT claimed; an Escape safety net dismisses the topmost
  overlay one layer per press. `advanced` stays OFF (D35).
## Verification Contracts

Every change closes only after ALL of these (CI runs them too):

1. `cargo fmt --all -- --check` — clean.
2. `cargo clippy --workspace --all-targets -- -D warnings` — clean, host AND
   windows-gnu (use cargo/zig-cc shims in `cargo/`).
3. `cargo test --workspace` - 0 failed (Execution 39 native Windows full rerun:
   593 passed, 0 failed or ignored; historical Foundation baseline: 588).
   The preceding run hit the unresolved `mt-bond` deadline tracked in the
   roadmap. `tests/e2e_real_xray.rs` remains gated by `MT_E2E_XRAY=1`.
4. Vendored iced tests: 6/0 green.
5. `cargo zigbuild --release --target x86_64-pc-windows-gnu --workspace` —
   PE32+ ×4 (multitunnel, tray, mt-app, mt-merge-server) + linux ELF.
6. GUI: `mt-app --smoke` exit 0 AND a real launch smoke (start the binary,
   process stays alive with empty stderr, then terminate) - `--smoke` never
   enters the iced runtime, so layout panics are invisible to it (Execution 21
   lesson: `empty_state` filled a scrollable axis and crashed only on real
   launch). Visual changes verified in the Xvfb rig
   (`scripts/gui_drive.py`, sf=1.0 AND sf=1.5). For S29, retain original
   PNGs from one verified executable, runtime fixture/screen and Settings
   scroll evidence, and full file and decoded RGB hashes. These are state
   captures, not reference-image regression tests. AI-assisted review does
   not replace the owner's visual acceptance.
7. GUI-affecting bugs: reproduce FIRST in the rig, fix, re-verify (no symptom
   patches); user-reported crashes get a regression test.
8. Release: tag `v*` → release.yml; verify assets by download+unzip; record in
   LEDGER.md; push via `./harness/backup.sh <label>`.

## Recent Progress & Git Activity

```diff
### Commit: 8591183 - fix(mt-bond): preserve ordered delivery and terminate failed sessions safely (Execution 53, 2026-12-10)
diff --git a/crates/mt-bond/src/daemon.rs b/crates/mt-bond/src/daemon.rs
index dc04426..5741622 100755
--- a/crates/mt-bond/src/daemon.rs
+++ b/crates/mt-bond/src/daemon.rs
@@ -24,7 +24,7 @@ use tokio::sync::{mpsc, watch};
 use mt_net::{Host, ProxyStream, TargetAddr};
-use crate::endpoint::{Endpoint, Inbound};
+use crate::endpoint::{Endpoint, Inbound, Session}
@@ -165,12 +165,12 @@ async fn handle_conn(bonds: BondTable, mut conn: TcpStream) -> anyhow::Result<()
 async fn bond_pumps(endpoint: Arc<Endpoint>, mut new_sessions: mpsc::UnboundedReceiver<u32>) {
     while let Some(id) = new_sessions.recv().await {
-        let Some(rx) = endpoint.take_inbound(id) else {
+        let Some((session, rx)) = endpoint.take_inbound(id) else {
             continue;
         };
         let ep = Arc::clone(&endpoint);
         tokio::spawn(async move {
-            if let Err(e) = session_pump(ep, id, rx).await {
+            if let Err(e) = session_pump(ep, session, rx).await {
                 tracing::debug!(session = id, error = %e, "bond session pump ended");
             }
         });
@@ -180,24 +180,57 @@ async fn bond_pumps(endpoint: Arc<Endpoint>, mut new_sessions: mpsc::UnboundedRe
 /// One session: wait for OPEN → dial → pump bytes both directions.
 async fn session_pump(
     endpoint: Arc<Endpoint>,
-    id: u32,
+    session: Arc<Session>,
     mut rx: mpsc::UnboundedReceiver<Inbound>,
 ) -> anyhow::Result<()> {
+    let id = session.id;
     // 1. The OPEN (always the first in-order delivery).
-    let target = match rx.recv().await {
+    let first = rx.recv().await;
+    #[cfg(test)]
+    let _ = crate::daemon::ordering_probe::FIRST.try_with(|observer| {
+        if let Some(observer) = observer.take() {
+            let _ = observer.send(match &first {
+                Some(Inbound::Opened(_)) => "OPEN",
+                Some(Inbound::Data(_)) => "DATA",
+                Some(Inbound::Eof(_)) => "EOF",
+                None => "CHANNEL_CLOSED",
+            });
+        }
+    });
+    let target = match first {
         Some(Inbound::Opened(t)) => t,
         Some(Inbound::Eof(reason)) => {
             // Client gave up before the OPEN arrived.
-            if let Some(s) = endpoint.get_session(id) {
-                endpoint.close_session(&s, reason, false).await;
-            }
+            endpoint.close_session(&session, reason, false).await;
+            return Ok(());
+        }
+        Some(Inbound::Data(_)) => {
+            // DATA arrived before OPEN - protocol violation. The session cannot
+            // proceed because we don't have a target to dial. Close the session
+            // and notify the peer so it doesn't wait indefinitely in read_to_end.
+            tracing::warn!(session = id, "DATA arrived before OPEN - closing session");
+            endpoint
+                .close_session(&session, CloseReason::Error, true)
+                .await;
+            return Ok(());
+        }
+        None => {
+            // Channel closed before OPEN arrived - no sender can publish OPEN.
+            // Close the session and notify the peer.
+            tracing::warn!(session = id, "Channel closed before OPEN arrived");
+            endpoint
+                .close_session(&session, CloseReason::Error, true)
+                .await;
             return Ok(());
         }
-        _ => return Ok(()),
     };
-    let session = endpoint
-        .get_session(id)
-        .ok_or_else(|| anyhow::anyhow!("session {id} vanished before dial"))?;
+    if session.closed()
+        || !endpoint
+            .get_session(id)
+            .is_some_and(|s| Arc::ptr_eq(&s, &session))
+    {
+        return Ok(());
+    }
     // 2. Dial the real target.
     let dialed = tokio::time::timeout(crate::endpoint::DIAL_TIMEOUT, dial_target(&target)).await;
     let stream = match dialed {
@@ -221,10 +254,12 @@ async fn session_pump(
     // 3. Upstream pump: inbound (client→server) → target writes. A clean
     //    client write-close half-closes the target write side so the
     //    target can finish its response; other reasons abort.
+    let up_session = Arc::clone(&session);
     let mut up = tokio::spawn(async move {
         while let Some(msg) = rx.recv().await {
             match msg {
                 Inbound::Data(bytes) => {
+                    up_session.account_read(bytes.len());
                     if target_write.write_all(&bytes).await.is_err() {
                         return CloseReason::Error;
                     }
@@ -321,6 +356,414 @@ async fn gc_loop(bonds: BondTable) {
     }
 }

+#[cfg(test)]
+pub(crate) mod ordering_probe {
+    use super::*;
+    use crate::frame::Frame;
+    use std::cell::Cell;
+    use std::time::Duration;
+    use tokio::sync::oneshot;
+
+    pub(crate) struct OpenGate {
+        pub claimed: oneshot::Sender<()>,
+        pub resume: oneshot::Receiver<()>,
+        pub enqueued: oneshot::Sender<bool>,
+    }
+
+    tokio::task_local! {
+        pub(crate) static OPEN_GATE: Cell<Option<OpenGate>>;
+        pub(crate) static DATA_ENQUEUE: Cell<Option<oneshot::Sender<bool>>>;
+        pub(crate) static HALF_CLOSE_ENQUEUE: Cell<Option<oneshot::Sender<bool>>>;
+        pub(crate) static FIRST: Cell<Option<oneshot::Sender<&'static str>>>;
+        /// Reports whether the reorder lock was HELD when the OPEN was published.
+        pub(crate) static PUBLISH_LOCK_HELD: Cell<Option<oneshot::Sender<bool>>>;
+    }
+
+    async fn reader(frame: Frame) -> tokio::io::DuplexStream {
+        let (mut wire, reader) = tokio::io::duplex(1024);
+        wire.write_all(&frame.encode_to_vec()).await.unwrap();
+        reader
+    }
+
+    fn target_addr(address: std::net::SocketAddr, defer_pump: bool) -> TargetAddr {
+        TargetAddr {
+            host: if defer_pump {
+                Host::Ip(address.ip())
+            } else {
+                Host::Domain("localhost".into())
+            },
+            port: address.port(),
+        }
+    }
+
+    async fn send_data(endpoint: &Arc<Endpoint>, bond: u32, session: u32, body: &[u8]) {
+        let data = reader(Frame::session(Kind::Data, bond, session, 1, body.to_vec())).await;
+        endpoint.read_ordering_probe(1, data).await.unwrap();
+    }
+
+    async fn close(endpoint: &Arc<Endpoint>, bond: u32, session: u32) {
+        let close = reader(Frame::session(
+            Kind::Close,
+            bond,
+            session,
+            0,
+            vec![CloseReason::Eof as u8],
+        ))
+        .await;
+        endpoint.read_ordering_probe(0, close).await.unwrap();
+    }
+
+    /// Control A / regressions B and C share ONE schedule-explicit body. The
+    /// only variable is WHERE the accepted OPEN is paused:
+    /// - `gated == false`: the OPEN is processed to completion (control A).
+    /// - `gated == true, defer_pump == true`: the OPEN is accepted but not yet
+    ///   published; the pump has not started; a later DATA frame arrives and
+    ///   must be buffered, not consumed first (regression B).
+    /// - `gated == true, defer_pump == false`: same, but the pump is already
+    ///   waiting on the inbound channel (regression C).
+    ///
+    /// The gate lives BEFORE the insert/publication critical section, so it
+    /// never holds the per-session reorder lock across an await. Publication
+    /// itself is synchronous with insertion, which is exactly the invariant
+    /// under test.
+    async fn ordering_probe(defer_pump: bool, gated: bool) {
+        const BOND: u32 = 4048;
+        const SESSION: u32 = 1;
+        const BODY: &[u8] = b"ordered";
+        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
+        let address = listener.local_addr().unwrap();
+        let endpoint = Endpoint::server(BOND);
+        let (notify, mut notified) = mpsc::unbounded_channel();
+        endpoint.set_session_notifier(notify);
+
+        let open = reader(Frame::session(
+            Kind::Open,
+            BOND,
+            SESSION,
+            0,
+            frame::encode_target(&target_addr(address, defer_pump)),
+        ))
+        .await;
+
+        let (open_task, release, open_result, lock_held) = if gated {
+            let (claimed, gate) = oneshot::channel();
+            let (release, resume) = oneshot::channel();
+            let (enqueued, open_result) = oneshot::channel();
+            let (held_tx, held_rx) = oneshot::channel();
+            let ep = Arc::clone(&endpoint);
+            let handle = tokio::spawn(PUBLISH_LOCK_HELD.scope(
+                Cell::new(Some(held_tx)),
+                OPEN_GATE.scope(
+                    Cell::new(Some(OpenGate {
+                        claimed,
+                        resume,
+                        enqueued,
+                    })),
+                    async move { ep.read_ordering_probe(0, open).await },
+                ),
+            ));
+            gate.await.unwrap();
+            (
+                Some(handle),
+                Some(release),
+                Some(open_result),
+                Some(held_rx),
+            )
+        } else {
+            endpoint.read_ordering_probe(0, open).await.unwrap();
+            (None, None, None, None)
+        };
+
+        assert_eq!(notified.recv().await, Some(SESSION));
+        let (session, rx) = endpoint.take_inbound(SESSION).unwrap();
+
+        let (first_tx, first_rx) = oneshot::channel();
+        let (finished, pump_done) = oneshot::channel();
+        let (waiting, pump_waiting) = oneshot::channel();
+        let (start_pump, wait_to_start) = oneshot::channel();
+        let mut start_pump = Some(start_pump);
+        if !defer_pump {
+            start_pump.take().unwrap().send(()).unwrap();
+        }
+        let ep = Arc::clone(&endpoint);
+        tokio::spawn(FIRST.scope(Cell::new(Some(first_tx)), async move {
+            wait_to_start.await?;
+            let pump = session_pump(ep, session, rx);
+            tokio::pin!(pump);
+            if gated && !defer_pump {
+                // The OPEN reader is paused, no DATA has arrived, and the
+                // pump's first suspension is its actual inbound recv().
+                std::future::poll_fn(|cx| {
+                    use std::future::Future;
+                    assert!(pump.as_mut().poll(cx).is_pending());
+                    std::task::Poll::Ready(())
+                })
+                .await;
+                waiting.send(()).unwrap();
+            }
+            let result = pump.await;
+            let _ = finished.send(());
+            result
+        }));
+
+        if let (Some(handle), Some(release), Some(open_result), Some(lock_held)) =
+            (open_task, release, open_result, lock_held)
+        {
+            // DATA is accepted first: it must wait in the reorder buffer until
+            // the accepted OPEN is published.
+            if !defer_pump {
+                pump_waiting.await.unwrap();
+            }
+            send_data(&endpoint, BOND, SESSION, BODY).await;
+            release.send(()).unwrap();
+            assert!(
+                open_result.await.unwrap(),
+                "the accepted OPEN must be enqueued for the pump"
+            );
+            // Structural guard: the OPEN must be published inside the same
+            // reorder-lock scope as its insert. Publishing after the guard is
+            // released is precisely the defect that lets a concurrent reader
+            // slip a later DATA frame in first.
+            assert!(
+                lock_held.await.unwrap(),
+                "the accepted OPEN must be published while the reorder lock is held"
+            );
+            if let Some(start_pump) = start_pump.take() {
+                start_pump.send(()).unwrap();
+            }
+            handle.await.unwrap().unwrap();
+        } else {
+            send_data(&endpoint, BOND, SESSION, BODY).await;
+        }
+
+        let first = first_rx.await.unwrap();
+        assert_eq!(
+            first, "OPEN",
+            "an accepted OPEN must reach the pump before any DATA, regardless of carrier scheduling"
+        );
+        let (mut stream, _) = listener.accept().await.unwrap();
+        let mut data = [0; BODY.len()];
+        stream.read_exact(&mut data).await.unwrap();
+        assert_eq!(data, BODY);
+        close(&endpoint, BOND, SESSION).await;
+        assert_eq!(
+            stream.read(&mut [0]).await.unwrap(),
+            0,
+            "the target must see EOF after a clean CLOSE"
+        );
+        drop(stream);
+        pump_done.await.unwrap();
+        endpoint.shutdown_handle().send_replace(true);
+    }
+
+    async fn wait_removed(endpoint: &Arc<Endpoint>, session: u32) {
+        tokio::time::timeout(Duration::from_secs(5), async {
+            while endpoint.get_session(session).is_some() {
+                tokio::task::yield_now().await
+            }
+        })
+        .await
+        .expect("session must be reaped after a failed startup");
+    }
+
+    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
+    async fn normal_open_data_order_control() {
+        tokio::time::timeout(Duration::from_secs(5), ordering_probe(false, false))
+            .await
+            .expect("ordering probe safety guard expired");
+    }
+
+    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
+    async fn accepted_open_must_be_published_before_later_data() {
+        tokio::time::timeout(Duration::from_secs(5), ordering_probe(false, true))
+            .await
+            .expect("ordering probe safety guard expired");
+    }
+
+    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
+    async fn queued_open_must_be_first_when_pump_has_not_started() {
+        tokio::time::timeout(Duration::from_secs(5), ordering_probe(true, true))
+            .await
+            .expect("ordering probe safety guard expired");
+    }
+
+    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
+    async fn data_before_open_is_a_terminal_startup_failure() {
+        const BOND: u32 = 4051;
+        const SESSION: u32 = 9;
+        let endpoint = Endpoint::server(BOND);
+        endpoint.create_remote_session_for_test(SESSION);
+        let (session, _) = endpoint.take_inbound(SESSION).unwrap();
+        let (tx, rx) = mpsc::unbounded_channel();
+        tx.send(Inbound::Data(b"premature".to_vec())).unwrap();
+        drop(tx);
+        let result = session_pump(Arc::clone(&endpoint), session, rx).await;
+        assert!(
+            result.is_ok(),
+            "the failure is reported through cleanup, not an Err"
+        );
+        wait_removed(&endpoint, SESSION).await;
+    }
+
+    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
+    async fn closed_channel_before_open_is_a_terminal_startup_failure() {
+        const BOND: u32 = 4052;
+        const SESSION: u32 = 10;
+        let endpoint = Endpoint::server(BOND);
+        endpoint.create_remote_session_for_test(SESSION);
+        let (session, _) = endpoint.take_inbound(SESSION).unwrap();
+        let (tx, rx) = mpsc::unbounded_channel();
+        drop(tx);
+        let result = session_pump(Arc::clone(&endpoint), session, rx).await;
+        assert!(
+            result.is_ok(),
+            "the failure is reported through cleanup, not an Err"
+        );
+        wait_removed(&endpoint, SESSION).await;
+    }
+
+    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
+    async fn a_failed_startup_does_not_block_an_independent_session() {
+        const BOND: u32 = 4053;
+        const BAD: u32 = 1;
+        const GOOD: u32 = 2;
+        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
+        let address = listener.local_addr().unwrap();
+        let endpoint = Endpoint::server(BOND);
+
+        // Session BAD starts with DATA and must be reaped.
+        endpoint.create_remote_session_for_test(BAD).
+        let (bad_session, _) = endpoint.take_inbound(BAD).unwrap();
+        let (bad_tx, bad_rx) = mpsc::unbounded_channel();
+        bad_tx.send(Inbound::Data(b"bad".to_vec())).unwrap();
+        drop(bad_tx);
+        let ep = Arc::clone(&endpoint).
+        let bad = tokio::spawn(async move { session_pump(ep, bad_session, bad_rx).await });
+
+        // Session GOOD runs the normal OPEN → dial → pump path concurrently.
+        let open = reader(Frame::session(
+            Kind::Open,
+            BOND,
+            GOOD,
+            0,
+            frame::encode_target(&TargetAddr {
+                host: Host::Ip(address.ip()),
+                port: address.port(),
+            }),
+        ))
+        .await.
+        endpoint.read_ordering_probe(0, open).await.unwrap().
+        let (good_session, good_rx) = endpoint.take_inbound(GOOD).unwrap().
+        let ep = Arc::clone(&endpoint).
+        let good = tokio::spawn(async move { session_pump(ep, good_session, good_rx).await });
+
+        let (mut stream, _) = listener.accept().await.unwrap().
+        send_data(&endpoint, BOND, GOOD, b"good").await.
+        let mut data = [0; 4].
+        stream.read_exact(&mut data).await.unwrap().
+        assert_eq!(&data, b"good").
+        close(&endpoint, BOND, GOOD).await.
+        assert_eq!(stream.read(&mut [0]).await.unwrap(), 0).
+        drop(stream).
+
+        bad.await.unwrap().unwrap().
+        wait_removed(&endpoint, BAD).await.
+        good.await.unwrap().unwrap().
+        endpoint.shutdown_handle().send_replace(true).
+    }
+
+    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
+    async fn stale_instance_cleanup_preserves_live_replacement() {
+        const BOND: u32 = 4055.
+        const ID: u32 = 12.
+        tokio::time::timeout(Duration::from_secs(5), async {
+            let endpoint = Endpoint::server(BOND).
+            let old = endpoint.create_remote_session_for_test(ID).
+            let (old_owner, old_rx) = endpoint.take_inbound(ID).unwrap().
+
+            // Two terminal paths converge on A before its pump is scheduled.
+            let start = Arc::new(tokio::sync::Barrier::new(2)).
+            let cleanup = |reason| {
+                let ep = Arc::clone(&endpoint).
+                let session = Arc::clone(&old).
+                let start = Arc::clone(&start).
+                tokio::spawn(async move {
+                    start.wait().await.
+                    ep.close_session(&session, reason, false).await.
+                })
+            }.
+            let first = cleanup(CloseReason::Error).
+            let second = cleanup(CloseReason::Refused).
+            first.await.unwrap().
+            second.await.unwrap().
+            assert!(endpoint.get_session(ID).is_none()).
+            assert_eq!(old_rx.len(), 1, "A must receive exactly one terminal event").
+
+            // B has the same numeric ID and has already dialed its target.
+            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap().
+            let target = target_addr(listener.local_addr().unwrap(), true).
+            let open = reader(Frame::session(
+                Kind::Open,
+                BOND,
+                ID,
+                0,
+                frame::encode_target(&target),
+            ))
+            .await.
+            endpoint.read_ordering_probe(0, open).await.unwrap().
+            let replacement = endpoint.get_session(ID).unwrap().
+            assert!(!Arc::ptr_eq(&old, &replacement)).
+            let (owner, rx) = endpoint.take_inbound(ID).unwrap().
+            let pump = tokio::spawn(session_pump(Arc::clone(&endpoint), owner, rx)).
+            let (mut target_stream, _) = listener.accept().await.unwrap().
+
+            // Run the delayed pump with A's actual queued terminal event.
+            session_pump(Arc::clone(&endpoint), old_owner, old_rx)
+                .await
+                .unwrap().
+            assert!(
+                endpoint
+                    .get_session(ID)
+                    .is_some_and(|s| Arc::ptr_eq(&s, &replacement)),
+                "A's delayed pump removed B"
+            ).
+            assert!(!replacement.closed()).
+            send_data(&endpoint, BOND, ID, b"live").await.
+            let mut data = [0; 4].
+            target_stream.read_exact(&mut data).await.unwrap().
+            assert_eq!(&data, b"live").
+            close(&endpoint, BOND, ID).await.
+            assert_eq!(target_stream.read(&mut [0]).await.unwrap(), 0).
+            drop(target_stream).
+            pump.await.unwrap().unwrap().
+            endpoint.shutdown_handle().send_replace(true).
+        })
+        .await
+        .expect("stale-instance test did not finish").
+    }
+
+    /// A malformed OPEN payload cannot ever dial. The session must be reaped
+    /// (and the peer notified) instead of hanging in the pump forever with
+    /// `opened_delivered` already set — the zombie sweep skips those.
+    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
+    async fn malformed_open_is_a_terminal_startup_failure() {
+        const BOND: u32 = 4054.
+        const SESSION: u32 = 11.
+        let endpoint = Endpoint::server(BOND).
+        let open = reader(Frame::session(
+            Kind::Open,
+            BOND,
+            SESSION,
+            0,
+            vec![0xFF], // unknown ATYP
+        ))
+        .await.
+        endpoint.read_ordering_probe(0, open).await.unwrap().
+        wait_removed(&endpoint, SESSION).await.
+        endpoint.shutdown_handle().send_replace(true).
+    }
+}
+
 #[cfg(test)]
 mod tests {
     use super::*;
diff --git a/crates/mt-bond/src/endpoint.rs b/crates/mt-bond/src/endpoint.rs
index 2fa3a65..49b4419 100755
--- a/crates/mt-bond/src/endpoint.rs
+++ b/crates/mt-bond/src/endpoint.rs
@@ -494,6 +494,8 @@ pub(crate) struct Session {
     /// pump takes it when the new-session notifier fires.
     inbound_tx: mpsc::UnboundedSender<Inbound>,
     inbound_rx: Mutex<Option<mpsc::UnboundedReceiver<Inbound>>>,
+    #[cfg(test)]
+    close_rx_after_next_data: AtomicBool,
     /// Bytes queued for the app that the app has not read yet.
     backlog: AtomicUsize,
     /// Server-side: session creation time (pending-open zombie sweep).
@@ -521,6 +523,34 @@ struct AckCoalescer {
     last_sent: u64,
 }

+#[derive(Default)]
+struct SessionRegistry {
+    active: HashMap<u32, Arc<Session>>,
+    // Only final CLOSE tasks inside their bounded delivery window. Reusing
+    // an ID revokes the previous task's permission to enqueue, permanently.
+    pending_close: HashMap<u32, Arc<Session>>,
+}
+
+fn owns(map: &HashMap<u32, Arc<Session>>, session: &Arc<Session>) -> bool {
+    map.get(&session.id)
+        .is_some_and(|owner| Arc::ptr_eq(owner, session))
+}
+
+impl SessionRegistry {
+    fn insert(&mut self, session: &Arc<Session>) {
+        self.pending_close.remove(&session.id);
+        self.active.insert(session.id, Arc::clone(session));
+    }
+
+    fn remove_active(&mut self, session: &Arc<Session>) -> bool {
+        if !owns(&self.active, session) {
+            return false;
+        }
+        self.active.remove(&session.id);
+        true
+    }
+}
+
 impl Session {
     fn new(id: u32) -> Arc<Self> {
         let (tx, rx) = mpsc::unbounded_channel();
@@ -532,6 +562,8 @@ impl Session {
             last_progress: Mutex::new(Instant::now()),
             inbound_tx: tx,
             inbound_rx: Mutex::new(Some(rx)),
+            #[cfg(test)]
+            close_rx_after_next_data: AtomicBool::new(false),
             backlog: AtomicUsize::new(0),
             created: Mutex::new(None),
             ack_coalesce: Mutex::new(AckCoalescer::default()),
@@ -629,7 +661,7 @@ pub(crate) struct Endpoint {
     /// S14: assignment/inbound rate EWMA state (sweeper-written,
     /// pick_carrier-read).
     rates: Mutex<RateState>,
-    sessions: Mutex<HashMap<u32, Arc<Session>>>,
+    sessions: Mutex<SessionRegistry>,
     /// Monotonic LOCAL session id (client side; starts at 1).
     next_session_id: AtomicU32,
     /// Server mode: notifies the daemon pump of newly announced sessions.
@@ -675,7 +707,7 @@ impl Endpoint {
             rr: AtomicU64::new(0),
             carrier_policy,
             rates: Mutex::new(RateState::default()),
-            sessions: Mutex::new(HashMap::new()),
+            sessions: Mutex::new(SessionRegistry::default()),
             next_session_id: AtomicU32::new(1),
             new_session_tx: Mutex::new(None),
             shutdown,
@@ -706,7 +738,7 @@ impl Endpoint {
             rr: AtomicU64::new(0),
             carrier_policy: mt_net::MergePolicy::Balanced,
             rates: Mutex::new(RateState::default()),
-            sessions: Mutex::new(HashMap::new()),
+            sessions: Mutex::new(SessionRegistry::default()),
             next_session_id: AtomicU32::new(1),
             new_session_tx: Mutex::new(None),
             shutdown,
@@ -987,6 +1019,18 @@ impl Endpoint {
             .cloned()
     }


[lines truncated for brevity; see full diff in checkpoint 53]
diff --git a/crates/mt-bond/src/outbound.rs b/crates/mt-bond/src/outbound.rs
index a14e25b..85e7078 100755
--- a/crates/mt-bond/src/outbound.rs
+++ b/crates/mt-bond/src/outbound.rs
@@ -252,7 +252,7 @@ impl BondOutbound {
         budget: Duration,
     ) -> anyhow::Result<BondStream> {
         self.ensure_carriers(budget).await?;
-        let (session, rx) = self.endpoint.open_local_session();
+        let (session, rx) = self.endpoint.open_local_session()?;
         self.endpoint.open_remote(&session, target).await?;
         Ok(BondStream {
             endpoint: Arc::clone(&self.endpoint),
```
diff --git a/harness/memory/LEDGER.md b/harness/memory/LEDGER.md
index 6aba3a7..ea10e84 100755
--- a/harness/memory/LEDGER.md
+++ b/harness/memory/LEDGER.md
@@ -236,3 +236,4 @@
 2026-12-02T07:49Z | s26 | PR #15 MERGED as 8f51e58 (merge-commit convention; head f84249e, base 37bd2d0; branch carried 8 commits: R1-R5 generation-tagged carriers + honest picks + parked-frame recovery, the underflow-ACK fix, the close-path liveness chain (CLOSE retry → death-aware resend → liveness-aware CLOSE_GRACE_TIMEOUT), the stale-writer accounting fix 424c0d2, and the f84249e empty-commit CI retrigger). The run-159 event (this entry records what the empty commit papered over, transparently): run #159 (424c0d2) FAILED windows on `simultaneous_carrier_death_recovers_in_flight_data` at its 90 s outer deadline with every data assertion passing — the 424c0d2 code is byte-identical to the R1-R5 close path and run #160 (f84249e, EMPTY commit, same tree) passed windows 4/4 — the wedge is INTERMITTENT, not a 424c0d2 regression; the residual is NOT root-caused at merge time (documented below). Post-merge main runs: #161 (8f51e58) 4/4 GREEN; #162 (0f96e4f, ROADMAP doc commit) GREEN; #163 (1c03d27, doc-only) FAILED windows `domain_targets` at its 60 s deadline; #164 (1890c88, doc-only, code byte-identical to the green merge implementation) FAILED windows `carrier_death` at its 90 s deadline; #165 (e98e46c) GREEN; #166 (d951159) GREEN. v0.19.0 TAGGED on the merge commit 8f51e58 and RELEASED (2026-12-02T07:55:47Z, release id 465975030, release run #29 id 46836379164 SUCCESS; assets: multitunnel-v0.19.0-windows-x64.zip 6,725,236 B + mt-merge-server ELF x86_64 1,858,176 B + aarch64 1,866,536 B). VERSION MISMATCH (found in the post-release audit): the tagged tree's [workspace.package].version was still 0.18.0 — every previous release bumped the workspace version BEFORE tagging (v0.17.0→cae3f87, v0.18.0→f12e013), v0.19.0 skipped the bump, so every version-bearing surface compiled env!("CARGO_PKG_VERSION")=0.18.0 into the v0.19.0 binaries (titlebar, tray, doctor, `multitunnel version`, update-check user-agent; verified by downloading the zip: multitunnel.exe embeds "MultiTunnel 0.18.0"). Owner decision: v0.19.0 tag/release/assets stay IMMUTABLE; correct via 0.19.1.
 2026-12-05T09:50Z | s26 | S26 CLOSEOUT follow-up: RESIDUAL CI WEDGE ROOT-CAUSED (the audit's D.6 concern CONFIRMED and fixed). The 163/164 "residual intermittent Windows failures" were NOT a platform flake: close_session removed the session from the session map BEFORE spawning flush_then_close, and the ACK handler routes through that map — the coalesced tail ACKs of a healthy close (flushed by the peer's 1 s heartbeat, arriving AFTER the daemon pump observes target EOF and closes) were DROPPED, so the flush waited on an impossible drain and burned the ENTIRE 30 s CLOSE_GRACE_TIMEOUT before sending the CLOSE. Measured pre-fix on d951159: domain_targets and one_dead_link each EXACTLY 30 s locally (echo_roundtrip 1 s — its ≥8-frame bulk ACKs flush by count, dodging the burn); green CI run #166 showed the same 30.1 s/60.2 s burns ON A PASSING RUNNER (ubuntu) and 32 s (windows) — runs #163/#164 were this systematic burn plus runner load crossing the 60 s/90 s outer deadlines. FIX (PR #16, merged as cb5b880): the session stays IN the session map through the flush window (ACKs — and the sweeper's/carrier_died's stranded-frame replay passes — stay reachable for the closing session; a closing session is closed() so inbound DATA still drops and the stall/backlog sweeps no-op on the swap guard) and is reaped at the END of the flush window, where a grace-expired unacked map is also CLEARED (its frames will never be retransmitted); half-close keeps its session (still reading); notify_peer=false paths remove immediately as before. Integration suite: 90.9 s → 10.1 s local (11/11); windows runner suite 38-62 s → 7.7 s. Tests +3: delayed_ack_after_close_still_drains_and_closes (unit; close → delayed tail ACK injected after the close began → CLOSE must ride the carrier ≤5 s; pre-fix it only existed at t+30 s), parked_frame_cap_fails_the_session_instead_of_growing_unbounded (unit), healthy_close_completes_well_inside_the_grace_period (integration; verified to FAIL against d951159 at the 25 s outer deadline). D.7 (the audit's parked-frame memory-growth concern — real: parking bypasses the WRITER_QUEUE backpressure, tokio::io::copy into a dead bond parks unbounded) FIXED in the same PR: PARKED_FRAME_CAP 1024 frames (≈16 MiB at MAX_PAYLOAD, matching REORDER_CAP/APP_BACKLOG_CAP) — the frame that would park over the cap fails the session with a defined CloseReason::Error surfaced to the app's write AND read side (never a silent discard; healthy bonds never park so large transfers cannot trip it). GATES: fmt clean; clippy --workspace --all-targets -D warnings clean; workspace 564/0 (561+3); vendored iced 6/0; mt-app --smoke 0; mt-bond integration 11/11 ×5 (3× serial ~18 s, 2× parallel ~11 s). CI #167 (PR) 4/4 GREEN; post-merge main #168 failed ONE test — simultaneous_carrier_death at its 90 s outer deadline, the EXACT run-#159 signature (the remaining residual; the other 10 tests finished ≤8 s — the burn is gone), code-identical #167 passed it; documented UNRESOLVED below.
 2026-12-05T10:11Z | s26 | RELEASE CORRECTION: PR #17 (release-correction-v0.19.1) bumped [workspace.package] 0.18.0→0.19.1 + the two Cargo.lock workspace entries (mt-app, multitunnel — exactly the v0.18.0 bump convention; no dependency moves). Compiled identity verified post-bump: `multitunnel version` → "multitunnel 0.19.1", CLI banner "MultiTunnel 0.19.1", mt-app embeds 0.19.1 with ZERO 0.18.0 strings, `mt-app --smoke` exit 0. CI #169 (704a0d7) failed UBUNTU on domain_targets at its 60 s deadline — the S19-documented runner flake (wedged 3× since 2026-11-21 on both OS legs, green in sibling runs of the same commit; #167/#168 passed it in ~1 s) — the S19 hard-deadline guards did their job (loud 60 s failure, not an hour hang); the pre-fix systematic D.6 burn is NOT the mechanism anymore (the other 10 tests ran ≤4.4 s). Empty-commit retrigger 7a28b36 (the f84249e precedent — GitHub's rerun-failed-jobs mechanism stays unused per repo convention): CI #170 4/4 GREEN. MERGED as 334017e; main CI #171 4/4 GREEN on the merge commit. v0.19.1 TAGGED on 334017e (annotated) and pushed; release run #30 (id 47508379867) triggered by the tag. RESIDUAL RISK (explicit, NOT eliminated): (1) the simultaneous_death/domain_targets/carrier_death one-test outer-deadline wedges — INTERMITTENT, same-commit sibling runs green, systematic component (D.6 30 s burn) FIXED and verified; the residual needs runner-side tracing (tests initialize no tracing subscriber — nothing observability-wise rides the CI logs today); documented since S19, now narrowed to a rare stall (suspected ping/ACK-flush starvation under runner load — a two-burn close ≈ 60 s matches the signatures) — follow-up: init a tracing subscriber in the integration tests and correlate one wedge. (2) A stall-CLOSE dropped by a blackout that outlives both grace windows leaves a no-gap peer's read hanging until its app gives up (D32 item 4, unchanged by D.6/D.7).
+2026-12-05T12:40Z | s26 | RELEASE VERIFICATION + CLOSEOUT DOCS (fresh sandbox after a recycle mid-session — phantom mode-flip working tree restored via `git restore .`, zero content diffs). Release run #30 (47508379867, v0.19.1 → 334017e) verified SUCCESS both legs; the 3 assets download-verified: multitunnel.exe PE32+ x64 identifies as 0.19.1 (7 strings, e.g. "MultiTunnel 0.19.1 diagnostics") with ZERO 0.18.0 strings, tray PE32+ x64 (no embedded version string, the v0.17.0-verified tray convention), both merge-server ELFs digest-verified against the release API (aarch64 d098830b…, x86_64 7c8d0119…, zip cd42c105…); release notes hand-patched via the API (4708 chars, the v0.18.0 notes format). v0.19.0 re-audited UNCHANGED (tag → 8f51e58, 3 assets, digests match the 2026-12-02 record: zip 903a6154…, x86_64 9e300757…, aarch64 36c21a3b…). This closeout-docs branch (ROADMAP S26 CLOSEOUT section, DECISIONS D33/D34, LEDGER completion, PROJECT_MEMORY compaction to protocol, STATE rewrite, memory-graph D33/D34 nodes + v0.19.1 release node — test_graph.py 18/18) rides as the final docs PR.
diff --git a/harness/memory/STATE.md b/harness/memory/STATE.md
index 637909e..ce2c842 100755
--- a/harness/memory/STATE.md
+++ b/harness/memory/STATE.md
@@ -21,13 +21,21 @@
   said 0.18.0 — the bump-before-tag convention was missed in the S26
   rush; every previous release bumped first: v0.17.0→cae3f87,
   v0.18.0→f12e013).
+- RELEASE VERIFIED (2026-12-05, post-tag audit in a fresh sandbox):
+  run #30 (47508379867, tag v0.19.1 → 334017e) SUCCESS, both legs; 3
+  assets download-verified — multitunnel.exe PE32+ x64 identifies as
+  0.19.1 (7 strings, e.g. "MultiTunnel 0.19.1 diagnostics"), ZERO
+  0.18.0 strings, tray PE32+ x64, both merge-server ELFs
+  digest-verified (aarch64 d098830b…, x86_64 7c8d0119…, zip cd42c105…
+  — match the release API digests); release notes hand-patched via the
+  API (4708 chars, the v0.18.0 notes format). v0.19.0 re-audited
+  UNCHANGED: tag → 8f51e58, 3 assets, digests match the 2026-12-02
+  LEDGER record (zip 903a6154…, x86_64 9e300757…, aarch64 36c21a3b…).

 ## Next actions
-1. Verify release run #30 (the v0.19.1 tag push): both legs green,
-   release published with 3 assets; download-verify the zip (exes must
-   identify as 0.19.1 — "MultiTunnel 0.19.1" strings, PE32+ x64) and
-   the two merge-daemon ELFs; hand-patch release notes via the API;
-   confirm v0.19.0 unchanged.
+1. Merge this docs closeout PR (branch s26-closeout-docs) once all four
+   required CI checks are green; then harness/backup.sh s26-closeout
+   and push; update_memory.py at session close.
 2. Backlog (top): root-cause the RARE residual one-test outer-deadline
    wedge (simultaneous_death #168 windows; domain_targets #169 ubuntu —
    code-identical sibling runs green, the S19-documented flake
@@ -36,18 +44,21 @@
    carry no tracing subscriber — init one (env-gated), catch a wedge on
    a runner, correlate the trace. ~1-in-3 runs on 2026-12-05; costs an
    empty-commit retrigger each time.
-3. Backup ritual (harness/backup.sh s26-closeout) + push after the
-   docs PR merges; update_memory.py at session close.

 ## Watch items (updated)
-- Disk: 9.9G rootfs — target/ debug tree ~6.6G; clean
-  target/debug/incremental before big rebuilds (hit ENOSPC during the
-  version-verify builds; CARGO_INCREMENTAL=0 helps).
-- Sandbox recycles: this session reinstalled rustup 1.100.1 at
-  ~/.cargo (PATH export needed per shell); job logs downloadable via
-  the run-level logs endpoint with the embedded token (the job-level
-  endpoint 401s); background jobs die between tool calls — run long
-  builds in the foreground.
+- ANOTHER sandbox recycle hit after the closeout docs branch was
+  pushed (the release-notes patch + asset download-verify ran in the
+  fresh sandbox): rustup gone again, ~/.cargo and mt_env.sh gone
+  again — reinstall rustup 1.100.1 + the zig 0.14.1 cross toolchain
+  before any local cargo gates; working tree may show phantom mode
+  flips (100644→100755, zero content diff) after a recycle — `git
+  restore .` first, never commit them.
+- Disk: 9.9G rootfs — the fresh sandbox starts at ~1.9G used (target/
+  gone with the recycle); clean target/debug/incremental before big
+  rebuilds (ENOSPC history); CARGO_INCREMENTAL=0 helps.
+- job logs downloadable via the run-level logs endpoint with the
+  embedded token (the job-level endpoint 401s); background jobs die
+  between tool calls — run long builds in the foreground.
 - The CI retrigger convention: empty commit on the branch (GitHub's
   rerun-failed-jobs stays unused — repo rule since S26).
 - rig coordinate discipline unchanged; z-ai CLI quirks unchanged.

### Commit: 54d5bd2 - docs: S26 closeout — D.6/D.7 records (D33/D34), ledger completion, v0.19.1 release tracking, memory refresh (Z User, 2026-12-05)
diff --git a/harness/ROADMAP.md b/harness/ROADMAP.md
index 227938d..ffe2861 100755
--- a/harness/ROADMAP.md
+++ b/harness/ROADMAP.md
@@ -514,3 +514,59 @@ shutdown inside the blackout — pre-fix the CLOSE was never queued and
 the peer hung to the 60 s outer deadline; with the grace windows the
 test passes in ~4.7 s (`close_is_delivered_when_carrier_recovery_
 outlives_the_close_budget`).
+
+S26 CLOSEOUT (2026-12-05, follow-up session): the audit's two residual
+concerns were CONFIRMED against d951159 and fixed (PR #16, merged
+cb5b880; DECISIONS D34):
+
+- **D.6 — close-flush ACK liveness (the residual CI-wedge root
+  cause).** `close_session` removed the session from the session map
+  before spawning the flush, and the ACK handler routes through that
+  map — the healthy close's COALESCED tail ACKs (peer-heartbeat
+  flushed, arriving after the pump's target-EOF close) were dropped,
+  so the flush burned the whole 30 s `CLOSE_GRACE_TIMEOUT` before the
+  CLOSE. Measured pre-fix: every `write → shutdown → read_to_end`
+  test ~30 s on BOTH platforms (green run #166: 30.1 s/60.2 s on
+  ubuntu); runs #163/#164 were that systematic burn plus runner load
+  crossing the outer deadlines — not a platform flake. Fix: closing
+  sessions stay in the map through the flush window (ACKs + the
+  sweeper's replay passes stay reachable; inbound DATA still drops on
+  `closed()`) and are reaped at the END of the flush window, where a
+  grace-expired unacked map is cleared. Healthy closes now drain in
+  ~1 s; the integration suite went 90.9 s → 10.1 s local, 38–62 s →
+  7.7 s on the windows runner.
+- **D.7 — parked-frame cap.** Blackout parking bypassed the
+  `WRITER_QUEUE` backpressure (unbounded buffering for an app that
+  keeps writing into a dead bond). `PARKED_FRAME_CAP` = 1024 frames
+  (≈16 MiB at MAX_PAYLOAD, the receive-side budget): the 1025th parked
+  frame fails the session with a defined `CloseReason::Error` (write
+  and read side both surfaced, CLOSE(Error) to the peer when a carrier
+  returns — never a silent discard; healthy bonds never park).
+
+Tests +3 (delayed-ACK-after-close unit; parked-cap unit;
+healthy-close-in-grace integration — the last verified to FAIL against
+d951159); all six prior S26 regression tests unchanged and green; the
+wire format is unchanged. CI: #167 (PR) 4/4 green; post-merge main
+#168 failed ONE test (simultaneous_death at its 90 s outer deadline —
+the exact run-#159 signature, code-identical #167 green; the other ten
+tests ≤8 s: the burn is gone). The residual rare one-test wedge
+(simultaneous_death #168, domain_targets #169 — S19-documented flake
+pattern) is UNRESOLVED: suspected ping/ACK-flush starvation under
+runner load; the integration tests carry no tracing subscriber, so CI
+logs have no observability. Do NOT claim it is eliminated.
+
+RELEASE TRACKING UPDATE: v0.19.0 (tagged 8f51e58, 2026-12-02) shipped
+with the workspace version still at 0.18.0 — its binaries' titlebar /
+tray / doctor / CLI / update user-agent all identified as 0.18.0
+(previous releases bumped the version before tagging; the convention
+was missed in the S26 rush). Per the owner decision the tag, release
+and assets were left IMMUTABLE and the correction shipped as v0.19.1:
+PR #17 (workspace 0.18.0 → 0.19.1 + the two Cargo.lock entries, the
+exact v0.18.0 bump convention; compiled identity verified:
+`multitunnel version` → 0.19.1, mt-app embeds 0.19.1, zero 0.18.0
+strings) merged as 334017e; main CI #171 4/4 green; v0.19.1 tagged on
+334017e. v0.19.1 therefore carries: S25 + S26 (R1–R5 + stale-writer
+D33) + the D.6/D.7 closeout (D34). The run #169 domain_targets wedge
+(S19-documented flake) was retriggered by the established empty-commit
+ritual (7a28b36 — GitHub's rerun-failed-jobs stays unused per repo
+convention); #170 4/4 green.
diff --git a/harness/memory/DECISIONS.md b/harness/memory/DECISIONS.md
index 2fa8e9b..ca12076 100755
--- a/harness/memory/DECISIONS.md
+++ b/harness/memory/DECISIONS.md
@@ -719,3 +719,91 @@ was not. Root causes, reproduced with socket-boundary instrumentation
    `CLOSE_GRACE_TIMEOUT` (30 s — several full respawn + verify cycles)
    bounds BOTH the flush window and the CLOSE delivery window; a healthy
    close still proceeds immediately. `CLOSE_FLUSH_TIMEOUT` is retired.
+
+## D33 — S26 stale-writer accounting: charge the batch to the carrier object that owns the queue (2026-12-01)
+
+`writer_task()`'s post-batch accounting looked the carrier up by SLOT
+INDEX (`carrier_of(idx)`) after each completed socket write. A respawn
+REPLACES the slot's carrier (death → respawn → attach can all fit
+inside one slow socket write), so a batch finishing after the
+replacement `fetch_sub`'d the old queue's bytes from the REPLACEMENT's
+zeroed `queued` counter (unsigned underflow of `pick_carrier`'s
+backlog input — the scheduler then bypassed the healthy carrier) and
+credited the old bytes to the new carrier's `bytes_up`. Fix (424c0d2):
+`attach_carrier` clones the `Arc<Carrier>` into its own writer task, and
+the accounting lands on the EXACT carrier object whose writer owns the
+queue — a replaced slot's counters are never touched by its
+predecessor's tasks. No other path changed. Regression:
+`stale_writer_accounts_to_its_own_carrier_not_the_replacement` (unit,
+`writer_accounting_tests`): the batch is queued on the old carrier, the
+slot is replaced mid-write, and the old carrier's own `queued` draining
+to zero is the sync point — against the slot-lookup code the deadline
+assert fires (the batch was charged to the replacement) and the
+replacement's counters are proven untouched.
+
+## D34 — S26 closeout: closing sessions stay ACK-reachable through the flush; parked blackout writes are capped (2026-12-05)
+
+The post-audit D.6/D.7 concerns, both CONFIRMED against d951159 and
+fixed in PR #16 (merged cb5b880):
+
+1. **Close-flush ACK liveness (D.6 — the residual CI-wedge root
+   cause).** `close_session` removed the session from the session map
+   BEFORE spawning `flush_then_close`, and the ACK handler routes
+   through that map. A healthy close's tail ACKs are COALESCED (S21 P1:
+   flushed by the peer's 1 s heartbeat), so they arrive AFTER the
+   daemon pump observes the target EOF and removes the session — and
+   are dropped. The flush then waited on an impossible drain and burned
+   the ENTIRE `CLOSE_GRACE_TIMEOUT` (30 s) before sending the CLOSE.
+   Every `write → shutdown → read_to_end` exchange took ~30 s on BOTH
+   platforms (measured pre-fix: domain_targets/one_dead_link at
+   exactly 30 s locally; green CI run #166 showed the same burns
+   30.1 s/60.2 s on ubuntu — runs #163/#164 were this systematic burn
+   plus runner load crossing the 60 s/90 s outer deadlines, NOT a
+   platform flake). Fix: the session stays IN the session map through
+   the flush window — ACKs and the sweeper's/`carrier_died`'s
+   stranded-frame replay passes stay reachable for the closing session
+   (a closing session is `closed()`, so inbound DATA still drops and
+   the stall/backlog sweeps no-op on the swap guard) — and is REAPED at
+   the END of the flush window, where a grace-expired `unacked` map is
+   also CLEARED (those frames will never be retransmitted; the bytes
+   are freed). The half-close variant keeps its session (it is still
+   reading; the daemon's final CLOSE reaps it); the `notify_peer=false`
+   paths remove immediately as before. A healthy close now drains on
+   the peer's next heartbeat ACK (~1 s); the integration suite went
+   90.9 s → 10.1 s local and 38–62 s → 7.7 s on the windows runner.
+2. **Parked-frame cap (D.7).** Parking (S26's blackout write path)
+   bypasses the bounded writer-channel backpressure — `WRITER_QUEUE`
+   only throttles frames actually queued onto a carrier — so an app
+   that keeps writing into a prolonged total blackout parked without
+   bound (`tokio::io::copy` from a fast local source can buffer
+   hundreds of MiB in seconds). `PARKED_FRAME_CAP` (1024 frames ≈
+   16 MiB at `MAX_PAYLOAD` — the same budget as `REORDER_CAP` and
+   `APP_BACKLOG_CAP` on the receiving side): the frame that would park
+   the session's 1025th parked frame FAILS the session with a defined
+   `CloseReason::Error` surfaced to the app's write AND read side (and
+   `CLOSE(Error)` to the peer when a carrier returns) — a defined
+   failure, never a silent discard. A healthy bond never parks (a park
+   needs `pick_carrier() == None`), so a legitimate large transfer
+   cannot trip it; frames parked below the cap keep their
+   recover-on-respawn semantics.
+
+Tests: `delayed_ack_after_close_still_drains_and_closes` (unit — the
+tail ACK injected AFTER the close began must still drain the flush and
+deliver the CLOSE ≤5 s; against the old removal the CLOSE only exists
+at t+30 s), `parked_frame_cap_fails_the_session_instead_of_growing_
+unbounded` (unit), `healthy_close_completes_well_inside_the_grace_
+period` (integration — verified to FAIL against d951159 at the 25 s
+outer deadline, passes ~2 s fixed). All six prior S26 regression tests
+unchanged and green; wire format unchanged (behavior only).
+
+Residual (explicit, unresolved): the rare ONE-TEST outer-deadline
+wedges (simultaneous_death on #168, domain_targets on #169 — both
+code-identical-green in sibling runs) survive: the systematic D.6 burn
+is gone (the other ten tests finish ≤8 s in every run since), but a
+rare stall remains — suspected ping/ACK-flush starvation under runner
+load (a two-burn close ≈60 s matches the signatures); the integration
+tests initialize no tracing subscriber, so CI logs carry no
+observability. Follow-up: init tracing in the tests and correlate one
+wedge. A stall-CLOSE dropped by a blackout outliving both grace
+windows still leaves a no-gap peer's read hanging until its app gives
+up (D32 item 4, unchanged).
diff --git a/harness/memory/LEDGER.md b/harness/memory/LEDGER.md
index 0d119d9..6aba3a7 100755
--- a/harness/memory/LEDGER.md
+++ b/harness/memory/LEDGER.md
@@ -233,3 +233,6 @@
 2026-12-01T10:35Z | s26 | S26 IMPLEMENTED (crates/mt-bond/src/endpoint.rs + tests only, D31): carriers carry a monotonic GENERATION — death reports and unacked-frame tags carry it, carrier_died ignores reports whose generation ≠ the current occupant (a replaced carrier's tasks can never kill its replacement), and a frame is in flight ONLY while its tagged carrier object still occupies the slot AND is usable (in-flight identity across replacements, D31); keepalive pings ride only USABLE carriers (the S11 verify ping already probes unverified ones); pick_carrier RE-SNAPSHOTS torn picks (bounded 4×) — None only when a fresh snapshot is genuinely empty; the sweeper gained step 0, a per-tick stranded-frame recovery pass (generalized from the death handler's replay — parked frames ride the first carrier that verifies after a respawn, both ends); send_bytes returns the generation it queued on so tracked frames tag the carrier that actually owns them. TESTS: +3 (pick-never-None stress; slow_verify_pong_is_not_a_carrier_death; simultaneous_carrier_death_recovers_in_flight_data) — each reproduces its defect against the old code and passes post-fix; all 6 pre-existing mt-bond integration tests untouched and green. GATES: fmt clean; host + windows-gnu clippy (zig 0.14.1 shims, PYTHONPATH pypkgs) -D warnings clean; workspace 558/0 (555 + 3); vendored iced 6/0; mt-app --smoke exit 0; zigbuild release PE32+ ×4 + linux ELF; mt-bond integration green 8 consecutive runs incl. --test-threads=8 on the 2-core host.
 2026-12-01T15:30Z | s26 | FOLLOW-UP (user-directed root-cause hunt) implemented. CI run 46655844863 still failed simultaneous_carrier_death_recovers_in_flight_data on Linux (24,576/524,288; local repros 0 bytes, ~60-80% failure rate, --test-threads=1 AND 8) AFTER the D31 fixes — so the loss was NOT the carrier lifecycle. Socket-boundary instrumentation (WRW/RDR/REPLAY/ACKR/RXDEL traces on both endpoints) caught a deterministic failing interleaving: the CLIENT received echo seqs 1..34 (all buffered at the seq-0 gap) while its spurious cumulative `Ack seq=0` — `expected()==0` underflowed via `saturating_sub(1)` — was the ONLY ack removal in the server's flush window (`ACKR session=1 seq=0 34->33`): the sender deleted the never-delivered seq 0 from its replay map, the gap became permanent, and CLOSE truncated the session. Fix R5 (D32): an empty reorder stream sends NO cumulative ACK (silence is the only honest cumulative ACK for "nothing received in order"); the coalescer never parks the underflow value. Two companion defects fixed in the same hunt (D32): (a) session writes during a total blackout PARK the frame (sentinel tag, Ok returned) instead of erroring the session — a send error made the daemon pump close_session(Eof, notify_peer), orphaning every unacked frame on BOTH ends; (b) flush_then_close is now an ACTIVE retransmission window — close_session removes the session from the map before spawning the flush task, so the sweeper's replay can no longer see it; the flush loop runs the stranded-frame replay on every 25 ms poll until its unacked map drains or the CLOSE_FLUSH_TIMEOUT budget expires. TESTS: +1 deterministic regression (empty_reorder_stream_never_sends_a_spurious_ack — fake carrier peer sends Data seq=1 with no seq 0 ever, pings every sweep; the receiver must record ZERO Ack frames; verified to FAIL against the buggy code with `(1, 0)` recorded and PASS with the fix); the three prior S26 regression tests and all 6 pre-existing integration tests untouched and green. GATES: mt-bond integration: serial --test-threads=1 ×50 (49 pass; 1 unrelated outer-deadline "carriers never recovered" wedge, NO data loss), --test-threads=8 ×3, 16 concurrent processes ×2 — ZERO data-loss failures (pre-fix: ~60-80% loss rate). CI on 449dd68: lint + cross-check + test (ubuntu) GREEN (the Linux data-loss leg is fixed); test (windows) FAILED on the outer 90s deadline with every data-loss assertion passing and the new regression test green — a CLOSE-dropped-at-flush-end liveness hole (fire-and-forget CLOSE; a fully-caught-up peer has no reorder gap so its stall sweeper never fires and read_to_end hangs; rerun blocked by sandbox permissions). Fix v1: the CLOSE send now retries ~3 s in 250 ms steps (commit 3d58ad7, abandoned on shutdown) — CI run 46682340080 turned windows GREEN but ubuntu then wedged `carrier_death_mid_stream_fails_over_without_data_loss` at its outer 90 s deadline (same signature, a different test): the blind retry did not cover a CLOSE queued onto a carrier that died before its writer flushed it, and a fully-caught-up peer has no reorder gap for its stall sweeper to fire on. Fix v2 (death-aware CLOSE delivery, D32 item 4): the flush task tracks the (carrier idx, generation) the CLOSE was queued on and re-sends the CLOSE whenever that carrier no longer occupies its slot usable (pick_carrier each pass, watched for the CLOSE_FLUSH_TIMEOUT budget, abandoned on shutdown; the receiver's close is idempotent so duplicate CLOSEs are harmless). FINAL GATES on v2: fmt clean; host clippy + windows-gnu clippy (zig 0.14.1 shims) -D warnings clean; workspace 559/0; mt-bond integration 9/9; carrier_death_mid_stream ×15 PASS; simultaneous_carrier_death ×10 PASS; git diff --check clean; CI checks ride the push (branch s26-bond-carrier-lifecycle-race).
 2026-12-01T16:20Z | s26 | CLOSE-GRACE fix (D32 item 5) — the wedge ROOT-CAUSED and closed. CI on 20c59d6 (run 46684953967): lint + cross-check + test (windows) GREEN; ubuntu wedged `simultaneous_carrier_death_recovers_in_flight_data` at its outer 90 s deadline with every data assertion passing — the SAME fully-caught-up-peer-never-saw-EOF signature, third test/platform combination (windows 46680065813, ubuntu carrier_death 46682340080, ubuntu simultaneous 46684953967). ROOT CAUSE PROVEN with a deterministic repro: BOTH close-path windows (unacked flush + CLOSE delivery) were hard-boxed at 3 s (`CLOSE_FLUSH_TIMEOUT`); a usable-carrier blackout that outlives the budget — exactly a slow runner's respawn + verify cycle — expired both windows with the CLOSE never queued, and the peer (no reorder gap → stall sweeper never fires) waits for EOF forever. REPRO: new `close_is_delivered_when_carrier_recovery_outlives_the_close_budget` — full round-trip first (both directions fully acked, the no-gap precondition), kill BOTH carrier sockets, gate the respawn dials behind 4.5 s (> the ENTIRE old budget), shutdown INSIDE the blackout, release the gate: pre-fix (fix git-stashed) the test hangs to its 60 s outer deadline — the CI wedge reproduced deterministically; with the fix it passes in ~4.7 s. FIX: one liveness-aware `CLOSE_GRACE_TIMEOUT` (30 s — covers several full respawn + verify cycles: dial budget + VERIFY_PONG_TIMEOUT + sweep) bounds BOTH windows; the CLOSE delivery loop early-returns once the CLOSE sits on a carrier that stayed usable across the 250 ms grace beat (writer flushed it), re-sends on every staleness (in-flight (idx, generation) rule preserved), and the flush window keeps its active replay until the unacked map drains; `CLOSE_FLUSH_TIMEOUT` retired (both windows now grace-bounded); healthy closes still proceed immediately. Residual documented risk unchanged (D32 item 4): a CLOSE lost when the sending bond is PERMANENTLY dead leaves a no-gap peer hanging until its app gives up — bounded now at 30 s of retry. GATES: fmt clean; host clippy + windows-gnu clippy (zig 0.14.1 shims) -D warnings clean; workspace 560/0 (559 + 1); mt-bond integration 10/10; death/close regression trio serial ×8 (24/24); git diff --check clean. CI checks ride the push (branch s26-bond-carrier-lifecycle-race).
+2026-12-02T07:49Z | s26 | PR #15 MERGED as 8f51e58 (merge-commit convention; head f84249e, base 37bd2d0; branch carried 8 commits: R1-R5 generation-tagged carriers + honest picks + parked-frame recovery, the underflow-ACK fix, the close-path liveness chain (CLOSE retry → death-aware resend → liveness-aware CLOSE_GRACE_TIMEOUT), the stale-writer accounting fix 424c0d2, and the f84249e empty-commit CI retrigger). The run-159 event (this entry records what the empty commit papered over, transparently): run #159 (424c0d2) FAILED windows on `simultaneous_carrier_death_recovers_in_flight_data` at its 90 s outer deadline with every data assertion passing — the 424c0d2 code is byte-identical to the R1-R5 close path and run #160 (f84249e, EMPTY commit, same tree) passed windows 4/4 — the wedge is INTERMITTENT, not a 424c0d2 regression; the residual is NOT root-caused at merge time (documented below). Post-merge main runs: #161 (8f51e58) 4/4 GREEN; #162 (0f96e4f, ROADMAP doc commit) GREEN; #163 (1c03d27, doc-only) FAILED windows `domain_targets` at its 60 s deadline; #164 (1890c88, doc-only, code byte-identical to the green merge implementation) FAILED windows `carrier_death` at its 90 s deadline; #165 (e98e46c) GREEN; #166 (d951159) GREEN. v0.19.0 TAGGED on the merge commit 8f51e58 and RELEASED (2026-12-02T07:55:47Z, release id 465975030, release run #29 id 46836379164 SUCCESS; assets: multitunnel-v0.19.0-windows-x64.zip 6,725,236 B + mt-merge-server ELF x86_64 1,858,176 B + aarch64 1,866,536 B). VERSION MISMATCH (found in the post-release audit): the tagged tree's [workspace.package].version was still 0.18.0 — every previous release bumped the workspace version BEFORE tagging (v0.17.0→cae3f87, v0.18.0→f12e013), v0.19.0 skipped the bump, so every version-bearing surface compiled env!("CARGO_PKG_VERSION")=0.18.0 into the v0.19.0 binaries (titlebar, tray, doctor, `multitunnel version`, update-check user-agent; verified by downloading the zip: multitunnel.exe embeds "MultiTunnel 0.18.0"). Owner decision: v0.19.0 tag/release/assets stay IMMUTABLE; correct via 0.19.1.
+2026-12-05T09:50Z | s26 | S26 CLOSEOUT follow-up: RESIDUAL CI WEDGE ROOT-CAUSED (the audit's D.6 concern CONFIRMED and fixed). The 163/164 "residual intermittent Windows failures" were NOT a platform flake: close_session removed the session from the session map BEFORE spawning flush_then_close, and the ACK handler routes through that map — the coalesced tail ACKs of a healthy close (flushed by the peer's 1 s heartbeat, arriving AFTER the daemon pump observes target EOF and closes) were DROPPED, so the flush waited on an impossible drain and burned the ENTIRE 30 s CLOSE_GRACE_TIMEOUT before sending the CLOSE. Measured pre-fix on d951159: domain_targets and one_dead_link each EXACTLY 30 s locally (echo_roundtrip 1 s — its ≥8-frame bulk ACKs flush by count, dodging the burn); green CI run #166 showed the same 30.1 s/60.2 s burns ON A PASSING RUNNER (ubuntu) and 32 s (windows) — runs #163/#164 were this systematic burn plus runner load crossing the 60 s/90 s outer deadlines. FIX (PR #16, merged as cb5b880): the session stays IN the session map through the flush window (ACKs — and the sweeper's/carrier_died's stranded-frame replay passes — stay reachable for the closing session; a closing session is closed() so inbound DATA still drops and the stall/backlog sweeps no-op on the swap guard) and is reaped at the END of the flush window, where a grace-expired unacked map is also CLEARED (its frames will never be retransmitted); half-close keeps its session (still reading); notify_peer=false paths remove immediately as before. Integration suite: 90.9 s → 10.1 s local (11/11); windows runner suite 38-62 s → 7.7 s. Tests +3: delayed_ack_after_close_still_drains_and_closes (unit; close → delayed tail ACK injected after the close began → CLOSE must ride the carrier ≤5 s; pre-fix it only existed at t+30 s), parked_frame_cap_fails_the_session_instead_of_growing_unbounded (unit), healthy_close_completes_well_inside_the_grace_period (integration; verified to FAIL against d951159 at the 25 s outer deadline). D.7 (the audit's parked-frame memory-growth concern — real: parking bypasses the WRITER_QUEUE backpressure, tokio::io::copy into a dead bond parks unbounded) FIXED in the same PR: PARKED_FRAME_CAP 1024 frames (≈16 MiB at MAX_PAYLOAD, matching REORDER_CAP/APP_BACKLOG_CAP) — the frame that would park over the cap fails the session with a defined CloseReason::Error surfaced to the app's write AND read side (never a silent discard; healthy bonds never park so large transfers cannot trip it). GATES: fmt clean; clippy --workspace --all-targets -D warnings clean; workspace 564/0 (561+3); vendored iced 6/0; mt-app --smoke 0; mt-bond integration 11/11 ×5 (3× serial ~18 s, 2× parallel ~11 s). CI #167 (PR) 4/4 GREEN; post-merge main #168 failed ONE test — simultaneous_carrier_death at its 90 s outer deadline, the EXACT run-#159 signature (the remaining residual; the other 10 tests finished ≤8 s — the burn is gone), code-identical #167 passed it; documented UNRESOLVED below.
+2026-12-05T10:11Z | s26 | RELEASE CORRECTION: PR #17 (release-correction-v0.19.1) bumped [workspace.package] 0.18.0→0.19.1 + the two Cargo.lock workspace entries (mt-app, multitunnel — exactly the v0.18.0 bump convention; no dependency moves). Compiled identity verified post-bump: `multitunnel version` → "multitunnel 0.19.1", CLI banner "MultiTunnel 0.19.1", mt-app embeds 0.19.1 with ZERO 0.18.0 strings, `mt-app --smoke` exit 0. CI #169 (704a0d7) failed UBUNTU on domain_targets at its 60 s deadline — the S19-documented runner flake (wedged 3× since 2026-11-21 on both OS legs, green in sibling runs of the same commit; #167/#168 passed it in ~1 s) — the S19 hard-deadline guards did their job (loud 60 s failure, not an hour hang); the pre-fix systematic D.6 burn is NOT the mechanism anymore (the other 10 tests ran ≤4.4 s). Empty-commit retrigger 7a28b36 (the f84249e precedent — GitHub's rerun-failed-jobs mechanism stays unused per repo convention): CI #170 4/4 GREEN. MERGED as 334017e; main CI #171 4/4 GREEN on the merge commit. v0.19.1 TAGGED on 334017e (annotated) and pushed; release run #30 (id 47508379867) triggered by the tag. RESIDUAL RISK (explicit, NOT eliminated): (1) the simultaneous_death/domain_targets/carrier_death one-test outer-deadline wedges — INTERMITTENT, same-commit sibling runs green, systematic component (D.6 30 s burn) FIXED and verified; the residual needs runner-side tracing (tests initialize no tracing subscriber — nothing observability-wise rides the CI logs today); documented since S19, now narrowed to a rare stall (suspected ping/ACK-flush starvation under runner load — a two-burn close ≈ 60 s matches the signatures) — follow-up: init a tracing subscriber in the integration tests and correlate one wedge. (2) A stall-CLOSE dropped by a blackout that outlives both grace windows leaves a no-gap peer's read hanging until its app gives up (D32 item 4, unchanged by D.6/D.7).
diff --git a/harness/memory/STATE.md b/harness/memory/STATE.md
index 3aace5d..637909e 100755
--- a/harness/memory/STATE.md
+++ b/harness/memory/STATE.md
@@ -1,60 +1,59 @@
-# STATE — rewritten at the end of every stage. Last update: S23 (open-log-folder os-error-50 fix + reset-to-defaults + changelog-research pass; PR flow)
+# STATE — rewritten at the end of every stage. Last update: S26 closeout + v0.19.1 release correction (2026-12-05)

 ## Current position
-- Stage: S23 IMPLEMENTED, all local gates green, delivered as the PR
-  `s23-open-folder-reset-perf` requesting @copilot review (the user's
-  explicit delivery instruction this session — NO tag/release until the
-  review lands).
-- The user's three asks shipped on the branch: (1) OPEN LOG FOLDER
-  FIXED FOR REAL — the v0.15.0 explorer.exe spawn hit
-  ERROR_NOT_SUPPORTED (os error 50) because a GUI-subsystem binary
-  passes NULL stdio handles into CreateProcessW; the fix is
-  crates/mt-app/src/shell_open.rs: ShellExecuteW (shell's open-verb
-  path, no handle inheritance) with an explorer.exe fallback that now
-  uses Stdio::null() on all three streams; failures name every
-  mechanism tried + the folder. (2) RESET ALL SETTINGS — a Settings
-  "Reset" card (ErrorText, two-click confirm, scope caption: servers
-  and routing rules untouched; bonded_adapters cleared through
-  set_bonded_adapters([]); mt_service::SettingsView::default() is the
-  single stock source — five diverging literals collapsed; reset note
-  in SettingsSaved). (3) CHANGELOG RESEARCH APPLIED —
-  docs/research/2026-11-27-stability-changelog-survey.md: adopted the
-  v2rayN 7.25.6 7-day stale-log sweep (diagnostics::sweep_old_logs at
-  every RealService::with), the desktop-client remembered window size
-  (window_w/h serde-default, debounced save, restored on load), and
-  1 MiB SO_SNDBUF/SO_RCVBUF on the merge daemon's WAN streams via
-  socket2 (transitive dep, zero new lockfile entries).
-- Gates: fmt; clippy host + windows-gnu -D warnings; workspace tests
-  520/0 (+10 new); vendored iced 6/0; mt-app --smoke 0; zigbuild
-  PE32+ ×3 + ELF ×2; rig sf=1.0 + 1.5 (reset two-click flow verified
-  end-to-end, seed reverted, log-folder honest failure, 0 panics).
+- Stage: S26 CLOSED (PR #15 → 8f51e58) + the one-session closeout
+  complete: residual CI root cause fixed (D.6 close-flush ACK liveness,
+  PR #16 → cb5b880), parked-frame memory growth capped (D.7, same PR),
+  v0.19.0 version mismatch corrected as v0.19.1 (PR #17 → 334017e, tag
+  v0.19.1 on 334017e). Main HEAD 334017e; main CI #171 4/4 green;
+  release run #30 triggered by the tag.
+- v0.19.1 content: everything since v0.18.0 — S25 (b5bf3b0 +
+  183cd55), S26 (R1–R5 + stale-writer D33) + D.6/D.7 closeout (D34).
+  Compiled identity verified pre-tag: `multitunnel version` →
+  "multitunnel 0.19.1", CLI banner 0.19.1, mt-app embeds 0.19.1 with
+  zero 0.18.0 strings, `mt-app --smoke` exit 0.
+- Workspace 564/0; fmt + clippy --workspace -D warnings clean; mt-bond
+  integration 11/11 ×5 (3 serial ~18 s + 2 parallel ~11 s — was
+  90.9 s before D.6: the systematic 30 s close-flush grace burn is
+  GONE, both OS runners now finish the suite in ≤8 s).
+- v0.19.0, its tag, release and assets are UNTOUCHED (owner decision);
+  the mismatch is documented (tag cut from a tree whose manifest still
+  said 0.18.0 — the bump-before-tag convention was missed in the S26
+  rush; every previous release bumped first: v0.17.0→cae3f87,
+  v0.18.0→f12e013).

-## Prior stages (compressed)
 ## Next actions
-1. Tag v0.13.0 → release.yml; watch the run; verify assets by
-   download+unzip (PE32+ in zip, ELFs, README/QUICKSTART carried).
-2. User-side Windows verification: Edit dialog against a real profile
-   (save + reconnect-apply), speed test + offline exit IP against the
-   real server, diagnostics file paste-readiness (turn on, connect,
-   reproduce an issue, paste), kill switch behavior after killing the
-   VM side.
-3. Review PR #1: request Copilot from an entitled machine
-   (`gh pr edit 1 --add-reviewer Copilot`) if the account gains a
-   Copilot seat; otherwise close it after the release.
+1. Verify release run #30 (the v0.19.1 tag push): both legs green,
+   release published with 3 assets; download-verify the zip (exes must
+   identify as 0.19.1 — "MultiTunnel 0.19.1" strings, PE32+ x64) and
+   the two merge-daemon ELFs; hand-patch release notes via the API;
+   confirm v0.19.0 unchanged.
+2. Backlog (top): root-cause the RARE residual one-test outer-deadline
+   wedge (simultaneous_death #168 windows; domain_targets #169 ubuntu —
+   code-identical sibling runs green, the S19-documented flake
+   pattern; NOT the D.6 burn, which is verified gone). Suspected
+   ping/ACK-flush starvation under runner load; the integration tests
+   carry no tracing subscriber — init one (env-gated), catch a wedge on
+   a runner, correlate the trace. ~1-in-3 runs on 2026-12-05; costs an
+   empty-commit retrigger each time.
+3. Backup ritual (harness/backup.sh s26-closeout) + push after the
+   docs PR merges; update_memory.py at session close.
+
+## Watch items (updated)
+- Disk: 9.9G rootfs — target/ debug tree ~6.6G; clean
+  target/debug/incremental before big rebuilds (hit ENOSPC during the
+  version-verify builds; CARGO_INCREMENTAL=0 helps).
+- Sandbox recycles: this session reinstalled rustup 1.100.1 at
+  ~/.cargo (PATH export needed per shell); job logs downloadable via
+  the run-level logs endpoint with the embedded token (the job-level
+  endpoint 401s); background jobs die between tool calls — run long
+  builds in the foreground.
+- The CI retrigger convention: empty commit on the branch (GitHub's
+  rerun-failed-jobs stays unused — repo rule since S26).
+- rig coordinate discipline unchanged; z-ai CLI quirks unchanged.

-## Watch items (unchanged unless noted)
-- Disk: 9.9G rootfs — the release zigbuild + debug trees TOGETHER do not
-  fit; clean /tmp/mt-target/debug before release builds (hit ENOSPC +
-  ld signal 7 twice this stage). Stage release binaries in
-  ../download/v0.13.0-staging/ before wiping target trees.
-- Sandbox recycles cost: registry src/ wiped (rm -rf
-  $CARGO_HOME/registry/src re-extracts), ziglang lib/std wiped
-  (pip reinstall ziglang==0.14.1), zig symlink missing (recreate
-  tools/zig/zig → pypkgs/ziglang/zig), /tmp/xkblibs re-extract +
-  libxkbcommon-x11.so + libxcb-xkb1 symlinks, python-xlib pip install.
-- `z-ai chat --thinking` is BROKEN in the current CLI (instant exit 1)
-  — plain mode works; VLM `z-ai vision` works.
-- rig coordinate discipline: derive control coords from a screenshot of
-  the SAME scroll position before clicking (scroll-then-locate-then-
-  click in separate runs); the app window is 1080x720 — clicks beyond
-  x≈1080 land outside it.
+## Prior stages (compressed)
+S26 (carrier-lifecycle race: R1-R5 + liveness chain, PR #15, D31/D32 +
+D33 stale-writer) → S25 (port exclusions, PRs #13/#14) → S24 (stale-bind
+self-heal, PR #9) → S23 (v0.16.0) → … full history in LEDGER.md and the
+roadmap entries above.
diff --git a/harness/memory/curated/edges.json b/harness/memory/curated/edges.json
index 2251d71..84b7dff 100644
--- a/harness/memory/curated/edges.json
+++ b/harness/memory/curated/edges.json
@@ -72,6 +72,36 @@
       "rel": "decided_in",
       "evidence": "agent-curated"
     },
+    {
+      "src": "decision:D33",
+      "dst": "decision:D31",
+      "rel": "relates_to",
+      "evidence": "D33 fixes writer accounting for the generation-tagged carriers D31 introduced"
+    },
+    {
+      "src": "decision:D33",
+      "dst": "v0.19.1",
+      "rel": "released_in",
+      "evidence": "424c0d2 (PR #15 branch) is an ancestor of the v0.19.1 tag"
+    },
+    {
+      "src": "decision:D34",
+      "dst": "decision:D31",
+      "rel": "relates_to",
+      "evidence": "D34 works on the close path of the D31 generation-tagged carrier lifecycle"
+    },
+    {
+      "src": "decision:D34",
+      "dst": "decision:D32",
+      "rel": "relates_to",
+      "evidence": "D34 item 1 (D.6) root-causes the residual close-path wedge D32 items 4-5 left behind"
+    },
+    {
+      "src": "decision:D34",
+      "dst": "v0.19.1",
+      "rel": "released_in",
+      "evidence": "cb5b880 (PR #16) and 334017e (PR #17) are both ancestors of the v0.19.1 tag"
+    },
     {
       "src": "protocol:memory-graph",
       "dst": "protocol:pstack",
diff --git a/harness/memory/curated/nodes.json b/harness/memory/curated/nodes.json
index df12b95..3c06ec3 100644
--- a/harness/memory/curated/nodes.json
+++ b/harness/memory/curated/nodes.json
@@ -3,7 +3,7 @@
     {
       "id": "bug:freedom-loopback-blackhole",
       "type": "bug",
-      "title": "Xray 26.x freedom loopback blackhole — merge-daemon traffic swallowed at the VM (fixed v0.6.2)",
+      "title": "Xray 26.x freedom loopback blackhole \u2014 merge-daemon traffic swallowed at the VM (fixed v0.6.2)",
       "tags": [
         "fixed"
       ],
@@ -23,7 +23,7 @@
     {
       "id": "bug:reorder-overflow",
       "type": "bug",
-      "title": "Reorder-buffer overflow during saturation shifts — hard session error instead of backpressure (addressed in S14 WIP)",
+      "title": "Reorder-buffer overflow during saturation shifts \u2014 hard session error instead of backpressure (addressed in S14 WIP)",
       "tags": [
         "wip"
       ],
@@ -35,7 +35,7 @@
       ],
       "passages": [
         {
-          "text": "During saturation shifts the reorder buffer could overflow its 4 MiB cap and fail the whole session. S14 WIP: cap raised to 16 MiB and a backpressure path added (ReorderBuffer::would_overflow; the endpoint holds the frame up to REORDER_PAUSE_MAX 5 s — carrier TCP backpressure throttles the sender while the gap drains; soft cap afterwards).",
+          "text": "During saturation shifts the reorder buffer could overflow its 4 MiB cap and fail the whole session. S14 WIP: cap raised to 16 MiB and a backpressure path added (ReorderBuffer::would_overflow; the endpoint holds the frame up to REORDER_PAUSE_MAX 5 s \u2014 carrier TCP backpressure throttles the sender while the gap drains; soft cap afterwards).",
           "kind": "body"
         }
       ]
@@ -43,7 +43,7 @@
     {
       "id": "bug:uneven-traffic-split",
       "type": "bug",
-      "title": "Uneven traffic split under saturation — one adapter maxes out, excess does NOT spill to remaining adapters",
+      "title": "Uneven traffic split under saturation \u2014 one adapter maxes out, excess does NOT spill to remaining adapters",
       "tags": [
         "fix-gated",
         "user-reported"
@@ -56,7 +56,7 @@
       ],
       "passages": [
         {
-          "text": "User-reported (recurring): traffic is not being split evenly; when one adapter reaches its maximum bandwidth range, the rest of the traffic does not split over to the remaining adapters. First addressed by D23/v0.7.0 (balanced pressure + priority ramp-spill) for the per-connection path; the stream-bonding frame scheduler had no saturation signal, so a maxed-out carrier kept receiving frames. S14 fix implemented + gated (peer-reported delivery rates; see task:saturation-aware-split) — awaiting release v0.8.0 and real-setup verification before closing.",
+          "text": "User-reported (recurring): traffic is not being split evenly; when one adapter reaches its maximum bandwidth range, the rest of the traffic does not split over to the remaining adapters. First addressed by D23/v0.7.0 (balanced pressure + priority ramp-spill) for the per-connection path; the stream-bonding frame scheduler had no saturation signal, so a maxed-out carrier kept receiving frames. S14 fix implemented + gated (peer-reported delivery rates; see task:saturation-aware-split) \u2014 awaiting release v0.8.0 and real-setup verification before closing.",
           "kind": "body"
         }
       ]
@@ -64,7 +64,7 @@
     {
       "id": "component:mt-app",
       "type": "component",
-      "title": "mt-app — Material You GUI (iced, vendored D21; status dashboard D19/D24)",
+      "title": "mt-app \u2014 Material You GUI (iced, vendored D21; status dashboard D19/D24)",
       "tags": [
         "crate"
       ],
@@ -76,7 +76,7 @@
       ],
       "passages": [
         {
-          "text": "mt-app: the iced GUI (vendored under vendor/ + [patch.crates-io], D21 — upstream 0.13.0 has 4 patched bugs: damage NaN total-order, clip mapping, fill_text bounds, HiDPI transform order). Status tab: live dashboard (D19), S13/D24 restructure = ONE fixed connection frame (state + toggler + picker in a 296px left column; combined graph in a fixed-240px panel filling the rest) + ONE page scrollable below it. GUI never dies invisibly (D15); bare launch = GUI.",
+          "text": "mt-app: the iced GUI (vendored under vendor/ + [patch.crates-io], D21 \u2014 upstream 0.13.0 has 4 patched bugs: damage NaN total-order, clip mapping, fill_text bounds, HiDPI transform order). Status tab: live dashboard (D19), S13/D24 restructure = ONE fixed connection frame (state + toggler + picker in a 296px left column; combined graph in a fixed-240px panel filling the rest) + ONE page scrollable below it. GUI never dies invisibly (D15); bare launch = GUI.",
           "kind": "body"
         }
       ]
@@ -84,7 +84,7 @@
     {
       "id": "component:mt-bond",
       "type": "component",
-      "title": "mt-bond — stream bonding framing (D17), carrier scheduling, mt-merge-server daemon",
+      "title": "mt-bond \u2014 stream bonding framing (D17), carrier scheduling, mt-merge-server daemon",
       "tags": [
         "crate"
       ],
@@ -104,7 +104,7 @@
     {
       "id": "component:mt-engine",
       "type": "component",
-      "title": "mt-engine — ManagedEngine lifecycle (self-provisioned Xray, D14)",
+      "title": "mt-engine \u2014 ManagedEngine lifecycle (self-provisioned Xray, D14)",
       "tags": [
         "crate"
       ],
@@ -116,7 +116,7 @@
       ],
       "passages": [
         {
-          "text": "mt-engine: ManagedEngine lifecycle — Xray engine self-provisioned (D14), never silent; manages the embedded Xray binaries/config that provide the per-adapter VLESS+REALITY carriers via sendThrough.",
+          "text": "mt-engine: ManagedEngine lifecycle \u2014 Xray engine self-provisioned (D14), never silent; manages the embedded Xray binaries/config that provide the per-adapter VLESS+REALITY carriers via sendThrough.",
           "kind": "body"
         }
       ]
@@ -124,7 +124,7 @@
     {
       "id": "component:mt-links",
       "type": "component",
-      "title": "mt-links — vless:// import + subscriptions (REALITY-only, strict — D10)",
+      "title": "mt-links \u2014 vless:// import + subscriptions (REALITY-only, strict \u2014 D10)",
       "tags": [
         "crate"
       ],
@@ -144,7 +144,7 @@
     {
       "id": "component:mt-m3",
       "type": "component",
-      "title": "mt-m3 — Material You component library (iced, D13)",
+      "title": "mt-m3 \u2014 Material You component library (iced, D13)",
       "tags": [
         "crate"
       ],
@@ -164,7 +164,7 @@
     {
       "id": "component:mt-net",
       "type": "component",
-      "title": "mt-net — proxy servers (SOCKS/HTTP), net-merge, five merge policies",
+      "title": "mt-net \u2014 proxy servers (SOCKS/HTTP), net-merge, five merge policies",
       "tags": [
         "crate"
       ],
@@ -184,7 +184,7 @@
     {
       "id": "component:mt-platform",
       "type": "component",
-      "title": "mt-platform — Win32 adapter FFI (adapter enumeration/bonding)",
+      "title": "mt-platform \u2014 Win32 adapter FFI (adapter enumeration/bonding)",
       "tags": [
         "crate"
       ],
@@ -196,7 +196,7 @@
       ],
       "passages": [
         {
-          "text": "mt-platform: Win32 FFI for network adapter enumeration (GetAdaptersAddresses and friends) — the Windows-side source of the adapter list that bonding and the Adapters tab ordering UI (D23) consume.",
+          "text": "mt-platform: Win32 FFI for network adapter enumeration (GetAdaptersAddresses and friends) \u2014 the Windows-side source of the adapter list that bonding and the Adapters tab ordering UI (D23) consume.",
           "kind": "body"
         }
       ]
@@ -204,7 +204,7 @@
     {
       "id": "component:mt-service",
       "type": "component",
-      "title": "mt-service — service trait + real_service wiring",
+      "title": "mt-service \u2014 service trait + real_service wiring",
       "tags": [
         "crate"
       ],
@@ -221,6 +221,46 @@
         }
       ]
     },
+    {
+      "id": "decision:D33",
+      "type": "decision",
+      "title": "D33 stale-writer accounting: charge the batch to the carrier object that owns the queue",
+      "tags": [
+        "mt-bond"
+      ],
+      "sources": [
+        {
+          "file": "DECISIONS.md D33",
+          "anchor": ""
+        }
+      ],
+      "passages": [
+        {
+          "text": "writer_task() accounted completed writes by SLOT lookup (carrier_of(idx)); a batch finishing after a respawn replaced-slot fetch_sub'd the old queue's bytes from the replacement's zeroed counter (underflow of pick_carrier's backlog input) and credited the old bytes to the new carrier's bytes_up. Fix 424c0d2: attach_carrier clones the Arc<Carrier> into its writer task and accounting lands on the exact object that owns the queue. Regression: stale_writer_accounts_to_its_own_carrier_not_the_replacement.",
+          "kind": "body"
+        }
+      ]
+    },
+    {
+      "id": "decision:D34",
+      "type": "decision",
+      "title": "D34 S26 closeout: closing sessions stay ACK-reachable through the flush; parked blackout writes are capped",
+      "tags": [
+        "mt-bond"
+      ],
+      "sources": [
+        {
+          "file": "DECISIONS.md D34",
+          "anchor": ""
+        }
+      ],
+      "passages": [
+        {
+          "text": "D.6 CONFIRMED: close_session removed the session from the map before spawning flush_then_close, and the ACK handler routes through that map \u2014 the healthy close's coalesced tail ACKs (peer-heartbeat flushed, arriving after the pump's target-EOF close) were dropped, so the flush burned the WHOLE 30s CLOSE_GRACE_TIMEOUT on every write-shutdown-read_to_end exchange (measured 30s per test on both platforms; CI #163/#164 were this burn plus runner load \u2014 the residual 'intermittent Windows failures' root cause). Fix cb5b880: the session stays in the map through the flush window (ACKs and the sweeper's/carrier_died's stranded-frame replay passes stay reachable; inbound DATA still drops on closed()) and is reaped at the END of the flush window, where a grace-expired unacked map is cleared. Half-close keeps its session. D.7 CONFIRMED: blackout parking bypassed WRITER_QUEUE backpressure (unbounded buffering); PARKED_FRAME_CAP=1024 frames (~16MiB at MAX_PAYLOAD) fails the session with a defined CloseReason::Error \u2014 never a silent discard; healthy bonds never park so large transfers cannot trip it. Tests +3 (delayed-ACK-after-close unit; parked-cap unit; healthy-close-in-grace integration, verified to FAIL pre-fix). Integration suite 90.9s->10.1s local, 38-62s->7.7s windows runner. Residual rare one-test wedge (simultaneous_death #168, domain_targets #169 \u2014 code-identical siblings green) UNRESOLVED: suspected ping/ACK-flush starvation under runner load; no tracing subscriber in the integration tests.",
+          "kind": "body"
+        }
+      ]
+    },
     {
       "id": "decision:D29",
       "type": "decision",
@@ -234,7 +274,7 @@
       ],
       "passages": [
         {
-          "text": "Second-connection bug root cause: untracked connection tasks pinned listener-port sockets past the drain; Windows re-bind WSAEADDRINUSE (Linux tolerates re-bind over non-listening sockets — proven by scripts/rebind_probe.rs). Fix: Shared.conns AbortHandles + end-of-drain force-close + AbortPumpsOnDrop (pumps detach on JoinHandle drop) + bind_with_retry 5s. engine_file_stem FNV identity hash separates same-tag profiles (H2); store_mtx serializes profiles.json RMW (H3). source=src/real_service.rs#connect",
+          "text": "Second-connection bug root cause: untracked connection tasks pinned listener-port sockets past the drain; Windows re-bind WSAEADDRINUSE (Linux tolerates re-bind over non-listening sockets \u2014 proven by scripts/rebind_probe.rs). Fix: Shared.conns AbortHandles + end-of-drain force-close + AbortPumpsOnDrop (pumps detach on JoinHandle drop) + bind_with_retry 5s. engine_file_stem FNV identity hash separates same-tag profiles (H2); store_mtx serializes profiles.json RMW (H3). source=src/real_service.rs#connect",
           "kind": "body"
         }
       ]
@@ -257,6 +297,46 @@
         }
       ]
     },
+    {
+      "id": "decision:D31",
+      "type": "decision",
+      "title": "D31 the carrier-lifecycle race: generation-tagged carriers, honest picks, parked-frame recovery",
+      "tags": [
+        "mt-bond"
+      ],
+      "sources": [
+        {
+          "file": "DECISIONS.md D31",
+          "anchor": ""
+        }
+      ],
+      "passages": [
+        {
+          "text": "S26 (PR #15, merged 8f51e58): carriers carry a monotonic GENERATION; death reports and unacked-frame tags carry it (carrier_died ignores reports whose generation != the current occupant); a frame is in flight ONLY while its tagged carrier object still occupies the slot AND is usable; keepalive pings ride only USABLE carriers; pick_carrier RE-SNAPSHOTS torn picks (bounded 4x); the sweeper gained the per-tick stranded-frame recovery pass (parked frames ride the first carrier that verifies after a respawn); send_bytes returns the generation it queued on. Regressions: pick_carrier_never_returns_none_while_a_usable_carrier_exists, slow_verify_pong_is_not_a_carrier_death, simultaneous_carrier_death_recovers_in_flight_data.",
+          "kind": "body"
+        }
+      ]
+    },
+    {
+      "id": "decision:D32",
+      "type": "decision",
+      "title": "D32 the underflow ACK, parked session writes, and the active close-flush window",
+      "tags": [
+        "mt-bond"
+      ],
+      "sources": [
+        {
+          "file": "DECISIONS.md D32",
+          "anchor": ""
+        }
+      ],
+      "passages": [
+        {
+          "text": "S26 follow-up (PR #15): an empty reorder stream sends NO cumulative ACK (expected()==0 underflowed to 0 and lied 'seq 0 received', making the gap permanent \u2014 the silent truncation); session writes during a total blackout PARK the frame (sentinel tag, Ok returned) instead of erroring the session; flush_then_close is an ACTIVE retransmission window (the flush loop replays stranded frames itself); the CLOSE is delivered with the in-flight rule (re-sent whenever its carrier stops occupying the slot usable) and BOTH close windows are liveness-aware under CLOSE_GRACE_TIMEOUT=30s (the old 3s CLOSE_FLUSH_TIMEOUT retired). Regression: empty_reorder_stream_never_sends_a_spurious_ack; close_is_delivered_when_carrier_recovery_outlives_the_close_budget.",
+          "kind": "body"
+        }
+      ]
+    },
     {
       "id": "ledger:s21",
       "type": "ledger",
@@ -278,7 +358,7 @@
     {
       "id": "project:multitunnel",
       "type": "project",
-      "title": "MultiTunnel — Rust rewrite of BondTunnel; zero-dependency all-in-one (v2rayN import + net-merge), Material You GUI",
+      "title": "MultiTunnel \u2014 Rust rewrite of BondTunnel; zero-dependency all-in-one (v2rayN import + net-merge), Material You GUI",
       "tags": [
         "root",
         "hub"
@@ -291,15 +371,15 @@
       ],
       "passages": [
         {
-          "text": "MultiTunnel: Rust rewrite of BondTunnel; zero-dependency all-in-one (v2rayN import + net-merge), Material You GUI. Repo: github.com/maniesh-NR/MultiTunnel. Windows client → local SOCKS/HTTP → ProxyServer → BondOutbound → N carriers (one per bonded NIC, VLESS+REALITY via Xray sendThrough, engine self-provisioned D14) → VM Xray (public 8443) → freedom → mt-merge-server (127.0.0.1:7443) → real target. Reverse symmetric. Auth at the Xray edge.",
+          "text": "MultiTunnel: Rust rewrite of BondTunnel; zero-dependency all-in-one (v2rayN import + net-merge), Material You GUI. Repo: github.com/maniesh-NR/MultiTunnel. Windows client \u2192 local SOCKS/HTTP \u2192 ProxyServer \u2192 BondOutbound \u2192 N carriers (one per bonded NIC, VLESS+REALITY via Xray sendThrough, engine self-provisioned D14) \u2192 VM Xray (public 8443) \u2192 freedom \u2192 mt-merge-server (127.0.0.1:7443) \u2192 real target. Reverse symmetric. Auth at the Xray edge.",
           "kind": "body"
         },
         {
-          "text": "Two bond modes: per-connection (default) and stream bonding (D17 framing, needs the VM merge daemon; carriers verified by PING/PONG before schedulable). Scheduling (D23, v0.7.0): five merge policies in mt-net — round-robin, failover, lowest-latency (EWMA), balanced (stock default), priority (user order; fills #1 until bandwidth plateaus then spills). Stream-mode frame scheduler is policy-aware too. Adapter priority == saved bonded_adapters ORDER; Adapters tab = ordering UI.",
+          "text": "Two bond modes: per-connection (default) and stream bonding (D17 framing, needs the VM merge daemon; carriers verified by PING/PONG before schedulable). Scheduling (D23, v0.7.0): five merge policies in mt-net \u2014 round-robin, failover, lowest-latency (EWMA), balanced (stock default), priority (user order; fills #1 until bandwidth plateaus then spills). Stream-mode frame scheduler is policy-aware too. Adapter priority == saved bonded_adapters ORDER; Adapters tab = ordering UI.",
           "kind": "body"
         },
         {
-          "text": "Hard rules: config schema camelCase + versioned migrations (D8); no secrets in repo (D9) — token lives in ../upload/, backup.sh reads it; fail-open routing (D5); GUI never dies invisibly (D15); vendored iced under vendor/ + [patch.crates-io] (D21); CI timestamps UTC; rustc 1.100.0 + zig 0.14.1 + cargo-zigbuild (D2), windows target x86_64-pc-windows-gnu.",
+          "text": "Hard rules: config schema camelCase + versioned migrations (D8); no secrets in repo (D9) \u2014 token lives in ../upload/, backup.sh reads it; fail-open routing (D5); GUI never dies invisibly (D15); vendored iced under vendor/ + [patch.crates-io] (D21); CI timestamps UTC; rustc 1.100.0 + zig 0.14.1 + cargo-zigbuild (D2), windows target x86_64-pc-windows-gnu.",
           "kind": "body"
         }
       ]
@@ -307,7 +387,7 @@
     {
       "id": "protocol:memory-graph",
       "type": "protocol",
-      "title": "Agentic memory graph + RAG retrieval (S14) — typed nodes/edges store, BM25 + graph expansion, all-agent accessible",
+      "title": "Agentic memory graph + RAG retrieval (S14) \u2014 typed nodes/edges store, BM25 + graph expansion, all-agent accessible",
       "tags": [
         "protocol",
         "s14",
@@ -325,11 +405,11 @@
           "kind": "body"
         },
         {
-          "text": "RAG retrieval (BM25 k1=1.5 b=0.75, title boost 1.5, plus graph-neighborhood expansion with 0.5^hop score decay): query from repo root with `python3 query_memory.py \"<topic>\"` (flags: -k N, --expand HOPS, --json, --prompt). --prompt emits a paste-ready context pack with induced subgraph links — the RAG input for any consuming agent (session start, subagent delegation, or future session).",
+          "text": "RAG retrieval (BM25 k1=1.5 b=0.75, title boost 1.5, plus graph-neighborhood expansion with 0.5^hop score decay): query from repo root with `python3 query_memory.py \"<topic>\"` (flags: -k N, --expand HOPS, --json, --prompt). --prompt emits a paste-ready context pack with induced subgraph links \u2014 the RAG input for any consuming agent (session start, subagent delegation, or future session).",
           "kind": "body"
         },
         {
-          "text": "Agent WRITE path: `python3 harness/memory/write_memory.py --node id=... type=... title=... passage=...` or `--edge src=... dst=... rel=... evidence=...` — appends/updates harness/memory/curated/{nodes,edges}.json (merged last at build, wins on id collision) and rebuilds the store. update_memory.py rebuilds the store on every run. Rebuilds are deterministic (byte-identical while HEAD and sources are unchanged; no wall-clock in the store). Tests: python3 harness/memory/test_graph.py.",
+          "text": "Agent WRITE path: `python3 harness/memory/write_memory.py --node id=... type=... title=... passage=...` or `--edge src=... dst=... rel=... evidence=...` \u2014 appends/updates harness/memory/curated/{nodes,edges}.json (merged last at build, wins on id collision) and rebuilds the store. update_memory.py rebuilds the store on every run. Rebuilds are deterministic (byte-identical while HEAD and sources are unchanged; no wall-clock in the store). Tests: python3 harness/memory/test_graph.py.",
           "kind": "body"
         }
       ]
@@ -337,7 +417,7 @@
     {
       "id": "protocol:pstack",
       "type": "protocol",
-      "title": "pstack — persistent external memory, zero-noise compaction, deep-first investigation, playbook execution",
+      "title": "pstack \u2014 persistent external memory, zero-noise compaction, deep-first investigation, playbook execution",
       "tags": [
         "protocol",
         "durable"
@@ -358,7 +438,7 @@
           "kind": "body"
         },
         {
-          "text": "Never write the exact git-activity section header string anywhere above the section itself — update_memory.py splits on its first occurrence.",
+          "text": "Never write the exact git-activity section header string anywhere above the section itself \u2014 update_memory.py splits on its first occurrence.",
           "kind": "body"
         }
       ]
@@ -366,7 +446,7 @@
     {
       "id": "task:balanced-priority-scheduling",
       "type": "task",
-      "title": "Task C (S12) — balanced/priority scheduling + adapter ordering UI, v0.7.0",
+      "title": "Task C (S12) \u2014 balanced/priority scheduling + adapter ordering UI, v0.7.0",
       "tags": [
         "done",
         "user-request"
@@ -379,7 +459,7 @@
       ],
       "passages": [
         {
-          "text": "Task C: even traffic spreading (v0.7.0, S12, D23) — five merge policies in mt-net (round-robin, failover, lowest-latency EWMA, balanced default, priority with user order), stream-mode frame scheduler made policy-aware, and the Adapters tab ordering UI (selected rows first, #n chips, up/down). Balanced pressure = rate_bps + active_conns x 128 KiB/s reserve.",
+          "text": "Task C: even traffic spreading (v0.7.0, S12, D23) \u2014 five merge policies in mt-net (round-robin, failover, lowest-latency EWMA, balanced default, priority with user order), stream-mode frame scheduler made policy-aware, and the Adapters tab ordering UI (selected rows first, #n chips, up/down). Balanced pressure = rate_bps + active_conns x 128 KiB/s reserve.",
           "kind": "body"
         }
       ]
@@ -387,7 +467,7 @@
     {
       "id": "task:charts-rendering-fix",
       "type": "task",
-      "title": "Task A (S10/S10.1) — rendering fixes + per-adapter graphs, v0.6.0/v0.6.1",
+      "title": "Task A (S10/S10.1) \u2014 rendering fixes + per-adapter graphs, v0.6.0/v0.6.1",
       "tags": [
         "done",
         "user-request"
@@ -400,7 +480,7 @@
       ],
       "passages": [
         {
-          "text": "Task A: fix the broken charts / rendering (user-reported). Shipped as v0.6.0 + v0.6.1 (S10/S10.1): rendering fixes as vendored iced patches (D21) — damage NaN total-order, clip mapping, fill_text bounds, HiDPI transform order — plus per-adapter traffic graphs.",
+          "text": "Task A: fix the broken charts / rendering (user-reported). Shipped as v0.6.0 + v0.6.1 (S10/S10.1): rendering fixes as vendored iced patches (D21) \u2014 damage NaN total-order, clip mapping, fill_text bounds, HiDPI transform order \u2014 plus per-adapter traffic graphs.",
           "kind": "body"
         }
       ]
@@ -408,7 +488,7 @@
     {
       "id": "task:e-ui-logo-titlebar-tray",
       "type": "task",
-      "title": "Task E (UI half) — logo image, Chromium-style blended title bar, close-to-tray toggle, persistent tray icon, quick settings on right-click — PENDING",
+      "title": "Task E (UI half) \u2014 logo image, Chromium-style blended title bar, close-to-tray toggle, persistent tray icon, quick settings on right-click \u2014 PENDING",
       "tags": [
         "pending",
         "user-request"
@@ -439,7 +519,7 @@
       ],
       "passages": [
         {
-          "text": "SHIPPED (S15, D25, v0.9.0): the user's logo drives every identity surface (titlebar emblem + window icon + multi-size tray ICO, generated by scripts/make_logo_assets.py); decorations:false with an in-app Chromium-style titlebar (drag anywhere, double-press maximizes, native window controls replaced); close_to_tray setting (serde-default false) with the pure close_action decision — hide via iced window::run_with_handle (HWND -> ShowWindow) on Windows-with-tray, minimize elsewhere, real exit when off; a persistent raw-win32 in-app tray (tray.rs/tray_win.rs, D4 patterns, TrayCtx created on the tray thread) with left-click reopen and the right-click Quick Settings menu (state-reflecting Connect/Disconnect, Server radio submenu by tag, Open, Exit) built from a pure host-tested QuickEntry model riding the existing Message paths. Rig-verified at sf=1.0 and 1.5; all 8 gates green.",
+          "text": "SHIPPED (S15, D25, v0.9.0): the user's logo drives every identity surface (titlebar emblem + window icon + multi-size tray ICO, generated by scripts/make_logo_assets.py); decorations:false with an in-app Chromium-style titlebar (drag anywhere, double-press maximizes, native window controls replaced); close_to_tray setting (serde-default false) with the pure close_action decision \u2014 hide via iced window::run_with_handle (HWND -> ShowWindow) on Windows-with-tray, minimize elsewhere, real exit when off; a persistent raw-win32 in-app tray (tray.rs/tray_win.rs, D4 patterns, TrayCtx created on the tray thread) with left-click reopen and the right-click Quick Settings menu (state-reflecting Connect/Disconnect, Server radio submenu by tag, Open, Exit) built from a pure host-tested QuickEntry model riding the existing Message paths. Rig-verified at sf=1.0 and 1.5; all 8 gates green.",
           "kind": "body"
         }
       ]
@@ -447,7 +527,7 @@
     {
       "id": "task:memory-graph-rag",
       "type": "task",
-      "title": "Memory graph + RAG (S14 protocol) — agentic memory as a typed data graph, all-agent accessible, BM25 + graph retrieval",
+      "title": "Memory graph + RAG (S14 protocol) \u2014 agentic memory as a typed data graph, all-agent accessible, BM25 + graph retrieval",
       "tags": [
         "done",
         "user-request",
@@ -461,7 +541,7 @@
       ],
       "passages": [
         {
-          "text": "User directive: store agentic memory as data graphs accessible to all agents and use retrieval-augmented generation (RAG). Implemented (S14): harness/memory/store/memory_graph.json — typed nodes (16 whitelisted types) with retrieval passages + typed evidence edges (14 whitelisted relations), ingested from PROJECT_MEMORY.md durable sections, STATE/DECISIONS/LEDGER, agent-reports, consensus, git tags + full log, and curated/ (the agent write path via write_memory.py). Retrieval = BM25 + graph-neighborhood expansion; repo-root CLI query_memory.py (--json / --prompt context packs); deterministic byte-identical rebuilds; python3 harness/memory/test_graph.py green.",
+          "text": "User directive: store agentic memory as data graphs accessible to all agents and use retrieval-augmented generation (RAG). Implemented (S14): harness/memory/store/memory_graph.json \u2014 typed nodes (16 whitelisted types) with retrieval passages + typed evidence edges (14 whitelisted relations), ingested from PROJECT_MEMORY.md durable sections, STATE/DECISIONS/LEDGER, agent-reports, consensus, git tags + full log, and curated/ (the agent write path via write_memory.py). Retrieval = BM25 + graph-neighborhood expansion; repo-root CLI query_memory.py (--json / --prompt context packs); deterministic byte-identical rebuilds; python3 harness/memory/test_graph.py green.",
           "kind": "body"
         }
       ]
@@ -479,7 +559,7 @@
       ],
       "passages": [
         {
-          "text": "S16 (D26) shipped the user's seven asks: (1) GitHub About rewritten + 20 topic tags via API (old description was a stale unrelated-project leftover; token is a fine-grained github_pat_ — the gh[pousr]_ regex misses it); (2) README Attribution section (Xray-core Apache-2.0, iced MIT + vendored patch crates, Material You via material-colors, v2rayN, net-merge, BondTunnel predecessor, own logo artwork, cargo-zigbuild/zig); (3) README banner = assets/banner.png 1280x360 (transparent lockup composited on the logo canvas color) + transparent logo in the identity section; (4) titlebar emblem TRANSPARENT: key_out_background flood-fill (dual local-tol 14 + global-tol 25 gates) + resize_area box filter with premultiplied alpha — bilinear at 20:1 downscale samples 4 of ~400 px and punched holes; ALSO fixed latent S15 top-aligned identity cluster via container align_y(Center); (5) tray icon state-aware: TrayCommand::Icon(Color|Mono), both HICONs live, NIM_MODIFY swap, TaskbarCreated re-adds current style, boots Mono (not-connected); icon_mono.ico = desaturated contrast-normalized [64,216] transparent mark; (6) tray hover tooltip = tooltip_live: live down/up speeds from the Throughput event + session_bytes totals accumulated from link-counter deltas in sample_adapter_rates (counter reset counts full value; wiped on leaving Connected); (7) titlebar RIGHT-CLICK window menu: mouse_area on_right_press + listen_with CursorMoved tracking, iced stack overlay (full-window dismiss mouse_area on_release; child buttons capture first), clamped anchor below the 40px strip, items Always on top (SettingsView.always_on_top serde-default, applied via iced window::change_level AlwaysOnTop — cross-platform, honored at startup from Opened AND SettingsLoaded) / Minimize / Maximize / Close. Gates: 429/0 workspace tests (+8), fmt, clippy host+windows-gnu, zigbuild PE32+ x4 + ELF x2, rig sf=1.0+1.5 (menu at cursor, check glyph persists, outside-click dismiss, D24 scroll invariant, x-exit). v0.10.0 release: first attempt flaked on GitHub runners (mt-bond carrier_death test: windows fail + linux hang) while CI on the same commit passed both OSes and 408 loaded local runs were green — cancelled + re-run (precedent v0.5.1).",
+          "text": "S16 (D26) shipped the user's seven asks: (1) GitHub About rewritten + 20 topic tags via API (old description was a stale unrelated-project leftover; token is a fine-grained github_pat_ \u2014 the gh[pousr]_ regex misses it); (2) README Attribution section (Xray-core Apache-2.0, iced MIT + vendored patch crates, Material You via material-colors, v2rayN, net-merge, BondTunnel predecessor, own logo artwork, cargo-zigbuild/zig); (3) README banner = assets/banner.png 1280x360 (transparent lockup composited on the logo canvas color) + transparent logo in the identity section; (4) titlebar emblem TRANSPARENT: key_out_background flood-fill (dual local-tol 14 + global-tol 25 gates) + resize_area box filter with premultiplied alpha \u2014 bilinear at 20:1 downscale samples 4 of ~400 px and punched holes; ALSO fixed latent S15 top-aligned identity cluster via container align_y(Center); (5) tray icon state-aware: TrayCommand::Icon(Color|Mono), both HICONs live, NIM_MODIFY swap, TaskbarCreated re-adds current style, boots Mono (not-connected); icon_mono.ico = desaturated contrast-normalized [64,216] transparent mark; (6) tray hover tooltip = tooltip_live: live down/up speeds from the Throughput event + session_bytes totals accumulated from link-counter deltas in sample_adapter_rates (counter reset counts full value; wiped on leaving Connected); (7) titlebar RIGHT-CLICK window menu: mouse_area on_right_press + listen_with CursorMoved tracking, iced stack overlay (full-window dismiss mouse_area on_release; child buttons capture first), clamped anchor below the 40px strip, items Always on top (SettingsView.always_on_top serde-default, applied via iced window::change_level AlwaysOnTop \u2014 cross-platform, honored at startup from Opened AND SettingsLoaded) / Minimize / Maximize / Close. Gates: 429/0 workspace tests (+8), fmt, clippy host+windows-gnu, zigbuild PE32+ x4 + ELF x2, rig sf=1.0+1.5 (menu at cursor, check glyph persists, outside-click dismiss, D24 scroll invariant, x-exit). v0.10.0 release: first attempt flaked on GitHub runners (mt-bond carrier_death test: windows fail + linux hang) while CI on the same commit passed both OSes and 408 loaded local runs were green \u2014 cancelled + re-run (precedent v0.5.1).",
           "kind": "body"
         }
       ]
@@ -497,7 +577,7 @@
       ],
       "passages": [
         {
-          "text": "S17 CLOSED (v0.11.0): titlebar shows the release version next to the app name (workspace version inheritance — [workspace.package] + version.workspace, one-line release bumps) and live global down/up rates on the right (self.throughput, the tray tooltip's same 1s sample). Logs screen: scaffold_fixed + dedicated viewport scrollable (id logs-lines), floating top/bottom jump buttons (26px right stand-off — RIG BUG: flush-corner placement sat in the scrollbar grab zone and the rail swallowed clicks), autoscroll toggle default ON (LogLine re-anchors via scrollable::snap_to RelativeOffset y=1.0 gated by autoscroll_logs_now()); mock gained a connect burst + deterministic 2s keepalive. Release ops: cold-cache cancel+rerun (68min leg -> 6min warm retry; rust-cache saves in post-steps even on cancellation) and CI runner-flake round 2 (carrier_death then socks_probe deadline, green on attempt 3).",
+          "text": "S17 CLOSED (v0.11.0): titlebar shows the release version next to the app name (workspace version inheritance \u2014 [workspace.package] + version.workspace, one-line release bumps) and live global down/up rates on the right (self.throughput, the tray tooltip's same 1s sample). Logs screen: scaffold_fixed + dedicated viewport scrollable (id logs-lines), floating top/bottom jump buttons (26px right stand-off \u2014 RIG BUG: flush-corner placement sat in the scrollbar grab zone and the rail swallowed clicks), autoscroll toggle default ON (LogLine re-anchors via scrollable::snap_to RelativeOffset y=1.0 gated by autoscroll_logs_now()); mock gained a connect burst + deterministic 2s keepalive. Release ops: cold-cache cancel+rerun (68min leg -> 6min warm retry; rust-cache saves in post-steps even on cancellation) and CI runner-flake round 2 (carrier_death then socks_probe deadline, green on attempt 3).",
           "kind": "body"
         }
       ]
@@ -525,7 +605,7 @@
     {
       "id": "task:saturation-aware-split",
       "type": "task",
-      "title": "Task E (core) — saturation-aware redistribution: when one adapter hits its bandwidth ceiling, spill traffic to the rest (S14, gated — release pending)",
+      "title": "Task E (core) \u2014 saturation-aware redistribution: when one adapter hits its bandwidth ceiling, spill traffic to the rest (S14, gated \u2014 release pending)",
       "tags": [
         "gated",
         "release-pending",
@@ -540,7 +620,7 @@
       ],
       "passages": [
         {
-          "text": "Task E core: user reported traffic still not split evenly — when one adapter reaches its maximum bandwidth, the remaining traffic does NOT split over to the remaining adapters. v0.7.0's balanced/priority (D23) spread per-connection load but stream-mode saturation spill was missing. S14 fix (started at commit f4a26ca, completed + gated this session): each endpoint measures per-carrier inbound rate and reports it to the peer piggybacked on 1 s PINGs; scheduler keeps EWMA assignment rate per carrier; carrier_score = assign_bps / max(deliver_bps, PROBE_BPS 32 KiB/s); Balanced picks least relative load (capacity-proportional spreading — aggregate = SUM of paths); Priority spills at score >= 1.15 (PRIORITY_SPILL_RATIO); reorder cap 4->16 MiB with a backpressure overflow path (would_overflow + REORDER_PAUSE) instead of failing the session; falls back to S12 least-queued behavior when the peer sends no reports. Gates passed: fmt, workspace clippy -D warnings, 404/0 workspace tests. REMAINING: windows-gnu clippy, zigbuild, release v0.8.0, real-setup verification.",
+          "text": "Task E core: user reported traffic still not split evenly \u2014 when one adapter reaches its maximum bandwidth, the remaining traffic does NOT split over to the remaining adapters. v0.7.0's balanced/priority (D23) spread per-connection load but stream-mode saturation spill was missing. S14 fix (started at commit f4a26ca, completed + gated this session): each endpoint measures per-carrier inbound rate and reports it to the peer piggybacked on 1 s PINGs; scheduler keeps EWMA assignment rate per carrier; carrier_score = assign_bps / max(deliver_bps, PROBE_BPS 32 KiB/s); Balanced picks least relative load (capacity-proportional spreading \u2014 aggregate = SUM of paths); Priority spills at score >= 1.15 (PRIORITY_SPILL_RATIO); reorder cap 4->16 MiB with a backpressure overflow path (would_overflow + REORDER_PAUSE) instead of failing the session; falls back to S12 least-queued behavior when the peer sends no reports. Gates passed: fmt, workspace clippy -D warnings, 404/0 workspace tests. REMAINING: windows-gnu clippy, zigbuild, release v0.8.0, real-setup verification.",
           "kind": "body"
         }
       ]
@@ -548,7 +628,7 @@
     {
       "id": "task:status-page-layout",
       "type": "task",
-      "title": "Task D (S13) — status tab: one connection frame + one page scrollable, graph fills frame, v0.7.1",
+      "title": "Task D (S13) \u2014 status tab: one connection frame + one page scrollable, graph fills frame, v0.7.1",
       "tags": [
         "done",
         "user-request"
@@ -561,7 +641,7 @@
       ],
       "passages": [
         {
-          "text": "Task D (v0.7.1, S13, D24): the wheel scrolls EVERYTHING below the connection frame (exit identity, carrier links, all adapter rows — one page scrollable); toggle/dropdown dead gap removed (stacked in a compact 296px left column); the combined traffic graph fills all remaining frame space (fixed-240px panel, D22 stable-container rule intact). Mock seeds 8 adapters; rig-verified sf=1.0/1.5, 0 panics.",
+          "text": "Task D (v0.7.1, S13, D24): the wheel scrolls EVERYTHING below the connection frame (exit identity, carrier links, all adapter rows \u2014 one page scrollable); toggle/dropdown dead gap removed (stacked in a compact 296px left column); the combined traffic graph fills all remaining frame space (fixed-240px panel, D22 stable-container rule intact). Mock seeds 8 adapters; rig-verified sf=1.0/1.5, 0 panics.",
           "kind": "body"
         }
       ]
@@ -569,7 +649,7 @@
     {
       "id": "task:stream-bonding",
       "type": "task",
-      "title": "Task B (S11) — stream bonding over N carriers, v0.6.2",
+      "title": "Task B (S11) \u2014 stream bonding over N carriers, v0.6.2",
       "tags": [
         "done",
         "user-request"
@@ -582,10 +662,30 @@
       ],
       "passages": [
         {
-          "text": "Task B: stream bonding (v0.6.2, S11) — D17 framing over N REALITY carriers, merge daemon on the VM. Root-caused and fixed the Xray 26.x freedom loopback blackhole (finalRules patch in server/setup-xray-reality.sh) and added PING/PONG carrier verification (a carrier is only schedulable once verified).",
+          "text": "Task B: stream bonding (v0.6.2, S11) \u2014 D17 framing over N REALITY carriers, merge daemon on the VM. Root-caused and fixed the Xray 26.x freedom loopback blackhole (finalRules patch in server/setup-xray-reality.sh) and added PING/PONG carrier verification (a carrier is only schedulable once verified).",
+          "kind": "body"
+        }
+      ]
+    },
+    {
+      "id": "v0.19.1",
+      "type": "release",
+      "title": "v0.19.1 release correction (workspace version identity + S26 closeout)",
+      "tags": [
+        "release"
+      ],
+      "sources": [
+        {
+          "file": "LEDGER.md 2026-12-05T10:11Z",
+          "anchor": ""
+        }
+      ],
+      "passages": [
+        {
+          "text": "Tag v0.19.1 on 334017e (PR #17: workspace 0.18.0->0.19.1 + the two Cargo.lock entries). Corrects v0.19.0's version-identity mismatch (its tag was cut from a tree whose manifest still said 0.18.0, so its binaries identified as 0.18.0; v0.19.0 tag/release/assets left immutable per the owner decision). Carries S25 + S26 (R1-R5, D31/D32/D33) + the D.6/D.7 closeout (D34): D.6 eliminated the systematic 30s close-flush grace burn (close sessions stay ACK-reachable through the flush window), D.7 capped parked blackout writes at 1024 frames with a defined Error. Compiled identity verified: CLI/doctor/mt-app all 0.19.1, zero 0.18.0 strings; workspace 564/0; main CI #171 4/4 green; release run #30 from the tag.",
           "kind": "body"
         }
       ]
     }
   ]
-}
+}
\ No newline at end of file
diff --git a/harness/memory/store/memory_graph.json b/harness/memory/store/memory_graph.json
index f3579ae..04f086e 100644
--- a/harness/memory/store/memory_graph.json
+++ b/harness/memory/store/memory_graph.json
@@ -1,6 +1,6 @@
 {
   "schema_version": 1,
-  "as_of": "fe3f0e1 2026-11-28T03:08:22Z",
+  "as_of": "334017e 2026-12-05T16:41:09+06:30",
   "sources": [
     "PROJECT_MEMORY.md",
     "harness/memory/STATE.md",
@@ -11,8 +11,8 @@
     "git (tags + full log)",
     "harness/memory/curated/"
   ],
-  "node_count": 315,
-  "edge_count": 317,
+  "node_count": 378,
+  "edge_count": 344,
   "nodes": [
     {
       "id": "bug:freedom-loopback-blackhole",
@@ -95,6 +95,54 @@
         }
       ]
     },
+    {
+      "id": "commit:025ca27",
+      "type": "commit",
+      "title": "Merge PR #8: ui — keep dynamic content inside screen cards",
+      "tags": [
+        "2026-11-29"
+      ],
+      "sources": [
+        {
+          "file": "git:log",
+          "anchor": "025ca27"
+        }
+      ],
+      "passages": [
+        {
+          "text": "Merge PR #8: ui — keep dynamic content inside screen cards",
+          "kind": "title"
+        },
+        {
+          "text": "Narrow-window layout pass (880x580 minimum): Status card wraps variable-length values (exit IP verdict, speed results, link counters, per-adapter rates) onto their own full-width lines; Adapters screen keeps action controls together with descriptions and IPv4 addresses in a full-width details area below the toolbar; server edit dialog reconnect note below Save/Cancel; long labels truncated via util::short. CI green on all four required checks; reviewed in full (all hunks examined).",
+          "kind": "body"
+        }
+      ]
+    },
+    {
+      "id": "commit:026e6ef",
+      "type": "commit",
+      "title": "fix: root-cause the mt-bond carrier-lifecycle race (S26) — generation-tagged carriers, honest picks, parked-frame recovery",
+      "tags": [
+        "2026-12-01"
+      ],
+      "sources": [
+        {
+          "file": "git:log",
+          "anchor": "026e6ef"
+        }
+      ],
+      "passages": [
+        {
+          "text": "fix: root-cause the mt-bond carrier-lifecycle race (S26) — generation-tagged carriers, honest picks, parked-frame recovery",
+          "kind": "title"
+        },
+        {
+          "text": "The PROJECT_MEMORY top backlog since S19: carrier_death_mid_stream and echo_roundtrip_1mib failed with 'bond send failed: no live bond carrier' on GitHub runners while another carrier was healthy (8+ documented flake rounds since S11; never reproduced locally). All root causes reproduced deterministically pre-fix, then fixed:",
+          "kind": "body"
+        }
+      ]
+    },
     {
       "id": "commit:02c8759",
       "type": "commit",
@@ -235,6 +283,26 @@
         }
       ]
     },
+    {
+      "id": "commit:07ed0c5",
+      "type": "commit",
+      "title": "backup(s24-close): 2026-11-29T03:49:01Z",
+      "tags": [
+        "2026-11-29"
+      ],
+      "sources": [
+        {
+          "file": "git:log",
+          "anchor": "07ed0c5"
+        }
+      ],
+      "passages": [
+        {
+          "text": "backup(s24-close): 2026-11-29T03:49:01Z",
+          "kind": "title"
+        }
+      ]
+    },
     {
       "id": "commit:07ef5c5",
       "type": "commit",
@@ -299,6 +367,26 @@
         }
       ]
     },
+    {
+      "id": "commit:0f96e4f",
+      "type": "commit",
+      "title": "Update ROADMAP.md: S26 merged, release tracking v0.19.0",
+      "tags": [
+        "2026-12-02"
+      ],
+      "sources": [
+        {
+          "file": "git:log",
+          "anchor": "0f96e4f"
+        }
+      ],
+      "passages": [
+        {
+          "text": "Update ROADMAP.md: S26 merged, release tracking v0.19.0",
+          "kind": "title"
+        }
+      ]
+    },
     {
       "id": "commit:0fb81f0",
       "type": "commit",
@@ -339,6 +427,54 @@
         }
       ]
     },
+    {
+      "id": "commit:11eb40a",
+      "type": "commit",
+      "title": "fix: require a plausible column header before the netsh separator anchors a table",
+      "tags": [
+        "2026-12-01"
+      ],
+      "sources": [
+        {
+          "file": "git:log",
+          "anchor": "11eb40a"
+        }
+      ],
+      "passages": [
+        {
+          "text": "fix: require a plausible column header before the netsh separator anchors a table",
+          "kind": "title"
+        },
+        {
+          "text": "The S25 parser anchored the exclusion table on any dashed separator line alone. A bare '----------' dump — or arbitrary text followed by one — was accepted as a successful scan that found no exclusions, so malformed/truncated netsh output could masquerade as an empty exclusion table (the exact false-safe direction S25 exists to prevent).",
+          "kind": "body"
+        }
+      ]
+    },
+    {
+      "id": "commit:1276a9d",
+      "type": "commit",
+      "title": "Merge PR #2: build(deps) — bump zip 2 to 9 (cargo group) with engine extraction adapted to the zip 9 API",
+      "tags": [
+        "2026-11-29"
+      ],
+      "sources": [
+        {
+          "file": "git:log",
+          "anchor": "1276a9d"
+        }
+      ],
+      "passages": [
+        {
+          "text": "Merge PR #2: build(deps) — bump zip 2 to 9 (cargo group) with engine extraction adapted to the zip 9 API",
+          "kind": "title"
+        },
+        {
+          "text": "Bump zip 2 -> 9 in crates/mt-platform. The 9.x API change (ZipFile::name() now returns ZipResult<Cow<str>> — the entry name is UTF-8-validated) is adapted in engine.rs install_stage: an undecodable entry name maps to PlatformError::BadZip (same failure class as an unreadable archive: nothing extracted, staging swept), the name is owned before the allowlist check. CI green on all four required checks (a433561); review done on the diff + the zip-9.0.5 crate source (name/ZipArchive/by_index/SimpleFileOptions API verified).",
+          "kind": "body"
+        }
+      ]
+    },
     {
       "id": "commit:149b936",
       "type": "commit",
@@ -399,6 +535,50 @@
         }
       ]
     },
+    {
+      "id": "commit:183cd55",
+      "type": "commit",
+      "title": "Merge PR #14: S25 follow-up — require a plausible table header before the netsh separator anchors exclusions",
+      "tags": [
+        "2026-12-01"
+      ],
+      "sources": [
+        {
+          "file": "git:log",
+          "anchor": "183cd55"
+        }
+      ],
+      "passages": [
+        {
+          "text": "Merge PR #14: S25 follow-up — require a plausible table header before the netsh separator anchors exclusions",
+          "kind": "title"
+        },
+        {
+          "text": "A dashed separator alone (or under arbitrary text) no longer vouches for a netsh exclusion table: malformed/truncated output such as a bare dashed line is now an UNKNOWN exclusion state instead of a false successful empty scan. Header recognition is structural (word labels in any script, fixed-width column gaps), so localized netsh output keeps parsing; verified against the live netsh integration test on the Windows CI runner.",
+          "kind": "body"
+        }
+      ]
+    },
+    {
+      "id": "commit:1890c88",
+      "type": "commit",
+      "title": "Update ROADMAP.md: S26 merged, release tracking v0.19.0",
+      "tags": [
+        "2026-12-02"
+      ],
+      "sources": [
+        {
+          "file": "git:log",
+          "anchor": "1890c88"
+        }
+      ],
+      "passages": [
+        {
+          "text": "Update ROADMAP.md: S26 merged, release tracking v0.19.0",
+          "kind": "title"
+        }
+      ]
+    },
     {
       "id": "commit:194eddc",
       "type": "commit",
@@ -439,6 +619,50 @@
         }
       ]
     },
+    {
+      "id": "commit:1ad853f",
+      "type": "commit",
+      "title": "fix: close-flush burned the full 30s grace on every healthy close (S26 follow-up D.6) + parked-frame cap (D.7)",
+      "tags": [
+        "2026-12-05"
+      ],
+      "sources": [
+        {
+          "file": "git:log",
+          "anchor": "1ad853f"
+        }
+      ],
+      "passages": [
+        {
+          "text": "fix: close-flush burned the full 30s grace on every healthy close (S26 follow-up D.6) + parked-frame cap (D.7)",
+          "kind": "title"
+        },
+        {
+          "text": "D.6 — close_session removed the session from the session map BEFORE spawning flush_then_close, and the ACK handler routes through that map: the coalesced tail ACKs of a healthy close (flushed by the peer's 1s heartbeat, so they arrive AFTER the daemon pump observes the target EOF and closes) were dropped, the flush waited on an impossible drain, and the CLOSE only went out after the ENTIRE CLOSE_GRACE_TIMEOUT burned. Measured: every write -> shutdown -> read_to_end integration test took ~30s on both platforms (domain_targets, one_dead_link at exactly 30s in green runs #166) — the residual 60s/90s outer-deadline CI failures were this burn plus runner load, NOT a platform flake. Fix: the session stays in the map through the flush window (ACKs — and the sweeper's / carrier_died's stranded-frame replay passes — stay reachable) and is reaped at the END of the flush window, where a grace-expired unacked map is also cleared (its frames will never be retransmitted). The half-close variant keeps its session (still reading); the no-notify paths remove immediately as before. Integration suite: 90s -> 10s.",
+          "kind": "body"
+        }
+      ]
+    },
+    {
+      "id": "commit:1afb2e3",
+      "type": "commit",
+      "title": "backup(s25-ledger): 2026-12-01T08:12:59Z",
+      "tags": [
+        "2026-12-01"
+      ],
+      "sources": [
+        {
+          "file": "git:log",
+          "anchor": "1afb2e3"
+        }
+      ],
+      "passages": [
+        {
+          "text": "backup(s25-ledger): 2026-12-01T08:12:59Z",
+          "kind": "title"
+        }
+      ]
+    },
     {
       "id": "commit:1b2fe0b",
       "type": "commit",
@@ -459,6 +683,26 @@
         }
       ]
     },
+    {
+      "id": "commit:1c03d27",
+      "type": "commit",
+      "title": "Update ROADMAP.md: S26 merged status",
+      "tags": [
+        "2026-12-02"
+      ],
+      "sources": [
+        {
+          "file": "git:log",
+          "anchor": "1c03d27"
+        }
+      ],
+      "passages": [
+        {
+          "text": "Update ROADMAP.md: S26 merged status",
+          "kind": "title"
+        }
+      ]
+    },
     {
       "id": "commit:1da6de6",
       "type": "commit",
@@ -499,6 +743,30 @@
         }
       ]
     },
+    {
+      "id": "commit:20c59d6",
+      "type": "commit",
+      "title": "fix: death-aware CLOSE delivery — re-send the close-flush CLOSE when its carrier stops being usable (ubuntu CI wedge)",
+      "tags": [
+        "2026-12-01"
+      ],
+      "sources": [
+        {
+          "file": "git:log",
+          "anchor": "20c59d6"
+        }
+      ],
+      "passages": [
+        {
+          "text": "fix: death-aware CLOSE delivery — re-send the close-flush CLOSE when its carrier stops being usable (ubuntu CI wedge)",
+          "kind": "title"
+        },
+        {
+          "text": "Co-authored-by: maniesh-NR <maniesh-NR@users.noreply.github.com>",
+          "kind": "body"
+        }
+      ]
+    },
     {
       "id": "commit:21fd59f",
       "type": "commit",
@@ -599,6 +867,50 @@
         }
       ]
     },
+    {
+      "id": "commit:264684a",
+      "type": "commit",
+      "title": "fix: harden Windows port-exclusion parsing, listener validation, and replacement state",
+      "tags": [
+        "2026-11-30"
+      ],
+      "sources": [
+        {
+          "file": "git:log",
+          "anchor": "264684a"
+        }
+      ],
+      "passages": [
+        {
+          "text": "fix: harden Windows port-exclusion parsing, listener validation, and replacement state",
+          "kind": "title"
+        },
+        {
+          "text": "Co-authored-by: maniesh-NR <maniesh-NR@users.noreply.github.com>",
+          "kind": "body"
+        }
+      ]
+    },
+    {
+      "id": "commit:2690b01",
+      "type": "commit",
+      "title": "backup(s24-release-done): 2026-11-29T09:38:33Z",
+      "tags": [
+        "2026-11-29"
+      ],
+      "sources": [
+        {
+          "file": "git:log",
+          "anchor": "2690b01"
+        }
+      ],
+      "passages": [
+        {
+          "text": "backup(s24-release-done): 2026-11-29T09:38:33Z",
+          "kind": "title"
+        }
+      ]
+    },
     {
       "id": "commit:2b5b38b",
       "type": "commit",
@@ -623,6 +935,54 @@
         }
       ]
     },
+    {
+      "id": "commit:2d8ad0c",
+      "type": "commit",
+      "title": "Merge PR #7: ui — server card details and actions on separate rows",
+      "tags": [
+        "2026-11-29"
+      ],
+      "sources": [
+        {
+          "file": "git:log",
+          "anchor": "2d8ad0c"
+        }
+      ],
+      "passages": [
+        {
+          "text": "Merge PR #7: ui — server card details and actions on separate rows",
+          "kind": "title"
+        },
+        {
+          "text": "Server profile cards: protocol + endpoint moved to a full-width line, action controls (Use/Edit/Test latency/Delete) on their own row — long endpoints no longer squeeze the buttons out of the card at narrower window sizes. CI green on all four required checks; reviewed.",
+          "kind": "body"
+        }
+      ]
+    },
+    {
+      "id": "commit:334017e",
+      "type": "commit",
+      "title": "Merge pull request #17 from maniesh-NR/release-correction-v0.19.1",
+      "tags": [
+        "2026-12-05"
+      ],
+      "sources": [
+        {
+          "file": "git:log",
+          "anchor": "334017e"
+        }
+      ],
+      "passages": [
+        {
+          "text": "Merge pull request #17 from maniesh-NR/release-correction-v0.19.1",
+          "kind": "title"
+        },
+        {
+          "text": "Release correction: bump workspace version to 0.19.1 (v0.19.0 shipped 0.18.0 identity)",
+          "kind": "body"
+        }
+      ]
+    },
     {
       "id": "commit:34b56ba",
       "type": "commit",
@@ -663,6 +1023,26 @@
         }
       ]
     },
+    {
+      "id": "commit:35ca656",
+      "type": "commit",
+      "title": "ui: label connection toggle by state",
+      "tags": [
+        "2026-11-28"
+      ],
+      "sources": [
+        {
+          "file": "git:log",
+          "anchor": "35ca656"
+        }
+      ],
+      "passages": [
+        {
+          "text": "ui: label connection toggle by state",
+          "kind": "title"
+        }
+      ]
+    },
     {
       "id": "commit:3703322",
       "type": "commit",
@@ -683,6 +1063,26 @@
         }
       ]
     },
+    {
+      "id": "commit:37bd2d0",
+      "type": "commit",
+      "title": "backup(s25-header-anchor): 2026-12-01T09:17:09Z",
+      "tags": [
+        "2026-12-01"
+      ],
+      "sources": [
+        {
+          "file": "git:log",
+          "anchor": "37bd2d0"
+        }
+      ],
+      "passages": [
+        {
+          "text": "backup(s25-header-anchor): 2026-12-01T09:17:09Z",
+          "kind": "title"
+        }
+      ]
+    },
     {
       "id": "commit:37d1d99",
       "type": "commit",
@@ -703,6 +1103,30 @@
         }
       ]
     },
+    {
+      "id": "commit:3845ff9",
+      "type": "commit",
+      "title": "fix: review follow-up — separator-anchored exclusion parser, one-Apply-at-a-time, injected netsh pipeline",
+      "tags": [
+        "2026-12-01"
+      ],
+      "sources": [
+        {
+          "file": "git:log",
+          "anchor": "3845ff9"
+        }
+      ],
+      "passages": [
+        {
+          "text": "fix: review follow-up — separator-anchored exclusion parser, one-Apply-at-a-time, injected netsh pipeline",
+          "kind": "title"
+        },
+        {
+          "text": "- port_exclusions: rows only parse BELOW the dashed separator — a bare numeric pair ('5357 5357') is no longer a range when no table anchor appeared, and a stray pair above the separator never vouches for a rowless dump as a 'successful empty scan' (Fix A) - port_exclusions: NetshScan + exclusion_ranges_from_netsh — the netsh attempt (timeout/spawn failure/non-zero exit/stdout+stderr) is injected, so the whole Windows pipeline is unit-tested without Windows: pinned * ranges, multi-range, formatting variants, empty table = Ok([]), empty output/timeout/non-zero/unrecognized/malformed = Err (exclusion state unknown) (Fix C) - real_service: excluded_tcp_port_ranges maps through the injected pipeline; error strings preserved exactly - mt-app: port_replacement_in_flight spans the WHOLE apply (re-scan, validation, occupied-probe, persist until save confirmation) — a second Apply (double-click, other listener, edited value) or a fresh Check is dropped while one resolves, and every terminal path (scan failure, validation rejection, persist failure, saved) releases the guard; Apply/Check buttons disable with 'Applying…' while busy (Fix B) - tests: +10 parser/pipeline (numeric pairs with/without separator, pinned/multi-range, pipeline failure matrix), +2 apply-concurrency",
+          "kind": "body"
+        }
+      ]
+    },
     {
       "id": "commit:3cd1423",
       "type": "commit",
@@ -743,6 +1167,30 @@
         }
       ]
     },
+    {
+      "id": "commit:3d58ad7",
+      "type": "commit",
+      "title": "fix: retry the close-flush CLOSE — a dropped fire-and-forget CLOSE hung a fully-caught-up peer's read (windows CI wedge)",
+      "tags": [
+        "2026-12-01"
+      ],
+      "sources": [
+        {
+          "file": "git:log",
+          "anchor": "3d58ad7"
+        }
+      ],
+      "passages": [
+        {
+          "text": "fix: retry the close-flush CLOSE — a dropped fire-and-forget CLOSE hung a fully-caught-up peer's read (windows CI wedge)",
+          "kind": "title"
+        },
+        {
+          "text": "Co-authored-by: maniesh-NR <maniesh-NR@users.noreply.github.com>",
+          "kind": "body"
+        }
+      ]
+    },
     {
       "id": "commit:3da17ad",
       "type": "commit",
@@ -763,6 +1211,30 @@
         }
       ]
     },
+    {
+      "id": "commit:3e8b831",
+      "type": "commit",
+      "title": "Polish page alignment and server error layout",
+      "tags": [
+        "2026-11-30"
+      ],
+      "sources": [
+        {
+          "file": "git:log",
+          "anchor": "3e8b831"
+        }
+      ],
+      "passages": [
+        {
+          "text": "Polish page alignment and server error layout",
+          "kind": "title"
+        },
+        {
+          "text": "Center readable page content on wide windows and keep latency failures from expanding profile rows beyond their cards.",
+          "kind": "body"
+        }
+      ]
+    },
     {
       "id": "commit:40ee65c",
       "type": "commit",
@@ -783,6 +1255,50 @@
         }
       ]
     },
+    {
+      "id": "commit:424a05f",
+      "type": "commit",
+      "title": "ui: keep dynamic content inside screen cards",
+      "tags": [
+        "2026-11-28"
+      ],
+      "sources": [
+        {
+          "file": "git:log",
+          "anchor": "424a05f"
+        }
+      ],
+      "passages": [
+        {
+          "text": "ui: keep dynamic content inside screen cards",
+          "kind": "title"
+        }
+      ]
+    },
+    {
+      "id": "commit:424c0d2",
+      "type": "commit",
+      "title": "fix: stale-writer accounting charged a dying carrier's batch to its slot's replacement (S26)",
+      "tags": [
+        "2026-12-01"
+      ],
+      "sources": [
+        {
+          "file": "git:log",
+          "anchor": "424c0d2"
+        }
+      ],
+      "passages": [
+        {
+          "text": "fix: stale-writer accounting charged a dying carrier's batch to its slot's replacement (S26)",
+          "kind": "title"
+        },
+        {
+          "text": "writer_task()'s post-batch accounting used carrier_of(idx) — a slot lookup — after each completed write. A batch that finished after the slot was replaced (death → respawn → attach all fit inside one slow socket write) fetch_sub'd the OLD queue's bytes from the REPLACEMENT's zeroed queued counter (unsigned underflow of pick_carrier()'s backlog input) and credited the old bytes to the new carrier's bytes_up.",
+          "kind": "body"
+        }
+      ]
+    },
     {
       "id": "commit:4363e71",
       "type": "commit",
@@ -823,6 +1339,30 @@
         }
       ]
     },
+    {
+      "id": "commit:449dd68",
+      "type": "commit",
+      "title": "fix: the mt-bond underflow ACK (S26 R5) — honest empty-stream ACKs, parked blackout writes, active close-flush replay",
+      "tags": [
+        "2026-12-01"
+      ],
+      "sources": [
+        {
+          "file": "git:log",
+          "anchor": "449dd68"
+        }
+      ],
+      "passages": [
+        {
+          "text": "fix: the mt-bond underflow ACK (S26 R5) — honest empty-stream ACKs, parked blackout writes, active close-flush replay",
+          "kind": "title"
+        },
+        {
+          "text": "Co-authored-by: maniesh-NR <maniesh-NR@users.noreply.github.com>",
+          "kind": "body"
+        }
+      ]
+    },
     {
       "id": "commit:476a7c8",
       "type": "commit",
@@ -904,22 +1444,70 @@
       ]
     },
     {
-      "id": "commit:4923566",
+      "id": "commit:4923566",
+      "type": "commit",
+      "title": "s20: Copilot code-review round (Lite) — 12 findings fixed, v0.13.1 — via POST /repos/.../pulls/1/copilot-code-review the cloud Copilot reviewer finally RAN from this sandbox (max + balanced effort were rejected by the account's remaining quota; Lite succeeded — the documented effort-ladder fallback). The standalone @github/copilot CLI path stays blocked: the fine-grained PAT lacks the \"Copilot Requests\" permission (api.individual.githubcopilot.com 401 \"Personal Access Token does not have Copilot Requests permission\" — authentic server response, network path fine; permission can only be granted by regenerating/editing the PAT in the web UI).",
+      "tags": [
+        "2026-11-22"
+      ],
+      "sources": [
+        {
+          "file": "git:log",
+          "anchor": "4923566"
+        }
+      ],
+      "passages": [
+        {
+          "text": "s20: Copilot code-review round (Lite) — 12 findings fixed, v0.13.1 — via POST /repos/.../pulls/1/copilot-code-review the cloud Copilot reviewer finally RAN from this sandbox (max + balanced effort were rejected by the account's remaining quota; Lite succeeded — the documented effort-ladder fallback). The standalone @github/copilot CLI path stays blocked: the fine-grained PAT lacks the \"Copilot Requests\" permission (api.individual.githubcopilot.com 401 \"Personal Access Token does not have Copilot Requests permission\" — authentic server response, network path fine; permission can only be granted by regenerating/editing the PAT in the web UI).",
+          "kind": "title"
+        }
+      ]
+    },
+    {
+      "id": "commit:4a973b3",
+      "type": "commit",
+      "title": "Merge PR #9: S24 — stale-bind self-heal + honest payload probes (fixes #4, fixes #5)",
+      "tags": [
+        "2026-11-29"
+      ],
+      "sources": [
+        {
+          "file": "git:log",
+          "anchor": "4a973b3"
+        }
+      ],
+      "passages": [
+        {
+          "text": "Merge PR #9: S24 — stale-bind self-heal + honest payload probes (fixes #4, fixes #5)",
+          "kind": "title"
+        },
+        {
+          "text": "S24: stale-bind self-heal + honest payload probes (fixes #4, fixes #5)",
+          "kind": "body"
+        }
+      ]
+    },
+    {
+      "id": "commit:509e79a",
       "type": "commit",
-      "title": "s20: Copilot code-review round (Lite) — 12 findings fixed, v0.13.1 — via POST /repos/.../pulls/1/copilot-code-review the cloud Copilot reviewer finally RAN from this sandbox (max + balanced effort were rejected by the account's remaining quota; Lite succeeded — the documented effort-ladder fallback). The standalone @github/copilot CLI path stays blocked: the fine-grained PAT lacks the \"Copilot Requests\" permission (api.individual.githubcopilot.com 401 \"Personal Access Token does not have Copilot Requests permission\" — authentic server response, network path fine; permission can only be granted by regenerating/editing the PAT in the web UI).",
+      "title": "feat: detect Windows excluded proxy ports",
       "tags": [
-        "2026-11-22"
+        "2026-11-30"
       ],
       "sources": [
         {
           "file": "git:log",
-          "anchor": "4923566"
+          "anchor": "509e79a"
         }
       ],
       "passages": [
         {
-          "text": "s20: Copilot code-review round (Lite) — 12 findings fixed, v0.13.1 — via POST /repos/.../pulls/1/copilot-code-review the cloud Copilot reviewer finally RAN from this sandbox (max + balanced effort were rejected by the account's remaining quota; Lite succeeded — the documented effort-ladder fallback). The standalone @github/copilot CLI path stays blocked: the fine-grained PAT lacks the \"Copilot Requests\" permission (api.individual.githubcopilot.com 401 \"Personal Access Token does not have Copilot Requests permission\" — authentic server response, network path fine; permission can only be granted by regenerating/editing the PAT in the web UI).",
+          "text": "feat: detect Windows excluded proxy ports",
           "kind": "title"
+        },
+        {
+          "text": "Co-authored-by: Copilot App <223556219+Copilot@users.noreply.github.com>",
+          "kind": "body"
         }
       ]
     },
@@ -1063,6 +1651,30 @@
         }
       ]
     },
+    {
+      "id": "commit:5b4f37d",
+      "type": "commit",
+      "title": "engine: S24 stale-bind self-heal + honest payload probes (issues #4/#5)",
+      "tags": [
+        "2026-11-29"
+      ],
+      "sources": [
+        {
+          "file": "git:log",
+          "anchor": "5b4f37d"
+        }
+      ],
+      "passages": [
+        {
+          "text": "engine: S24 stale-bind self-heal + honest payload probes (issues #4/#5)",
+          "kind": "title"
+        },
+        {
+          "text": "- refresh_bind + effective_spec: every spawn regenerates the config from the CURRENT adapter address (SendThroughSource); adapter gone -> dial unpinned instead of a dead pin - child-output pumps trip bind_broken on the WSAEADDRNOTAVAIL signature (3 consecutive lines, chatter resets); ensure_alive forces a respawn even with a live child - the old blackhole window - probe requires payload bytes through the tunnel (HTTP HEAD roundtrip under a 4s budget): a handshake-only probe reported a fully dead engine healthy - real_service: AdapterBindSource (enumerate_adapters, resolve_bonded id space) wired into every bound engine; fake-engine MUTE/BADSIG modes + 6 new tests",
+          "kind": "body"
+        }
+      ]
+    },
     {
       "id": "commit:5ea0b27",
       "type": "commit",
@@ -1103,6 +1715,26 @@
         }
       ]
     },
+    {
+      "id": "commit:61be1db",
+      "type": "commit",
+      "title": "ui: format responsive layouts",
+      "tags": [
+        "2026-11-28"
+      ],
+      "sources": [
+        {
+          "file": "git:log",
+          "anchor": "61be1db"
+        }
+      ],
+      "passages": [
+        {
+          "text": "ui: format responsive layouts",
+          "kind": "title"
+        }
+      ]
+    },
     {
       "id": "commit:634202b",
       "type": "commit",
@@ -1123,6 +1755,30 @@
         }
       ]
     },
+    {
+      "id": "commit:63b197b",
+      "type": "commit",
+      "title": "Merge PR #6: ui — state-aware connection-switch action label",
+      "tags": [
+        "2026-11-29"
+      ],
+      "sources": [
+        {
+          "file": "git:log",
+          "anchor": "63b197b"
+        }
+      ],
+      "passages": [
+        {
+          "text": "Merge PR #6: ui — state-aware connection-switch action label",
+          "kind": "title"
+        },
+        {
+          "text": "Status switch action label now reflects the session state: \"connect\" when idle/failed, \"cancel connection\" while connecting, \"disconnect\" when connected. CI green on all four required checks; reviewed (state mapping matches the existing ConnectToggle routing, which already treats an off-toggle during Connecting as cancel).",
+          "kind": "body"
+        }
+      ]
+    },
     {
       "id": "commit:63cc1f5",
       "type": "commit",
@@ -1223,6 +1879,30 @@
         }
       ]
     },
+    {
+      "id": "commit:68d3702",
+      "type": "commit",
+      "title": "docs: S26 roadmap entry, D31 decision, ledger entries, README recovery note",
+      "tags": [
+        "2026-12-01"
+      ],
+      "sources": [
+        {
+          "file": "git:log",
+          "anchor": "68d3702"
+        }
+      ],
+      "passages": [
+        {
+          "text": "docs: S26 roadmap entry, D31 decision, ledger entries, README recovery note",
+          "kind": "title"
+        },
+        {
+          "text": "- ROADMAP: S26 section (carrier-lifecycle race: root causes R1-R4, fixes, tests, acceptance; status [~] until the stage-close ritual) + a release-tracking note on the S25 section: S25 (b5bf3b0) and its header-validation follow-up (183cd55) merged AFTER the v0.18.0 tag — neither is in a tagged release yet; both ride the next appropriate tagged release together with S26. - DECISIONS: D31 (generation-tagged carriers, honest picks, parked-frame recovery — with the reproduction evidence for each defect). - LEDGER: S26 open + implemented entries with the gates' results. - README: stream-bonding recovery paragraph states the generation discipline + parked-frame recovery (the 'zero bytes' promise now covers the simultaneous-death case).",
+          "kind": "body"
+        }
+      ]
+    },
     {
       "id": "commit:6a4bd7c",
       "type": "commit",
@@ -1383,6 +2063,30 @@
         }
       ]
     },
+    {
+      "id": "commit:704a0d7",
+      "type": "commit",
+      "title": "release: bump workspace version to 0.19.1",
+      "tags": [
+        "2026-12-05"
+      ],
+      "sources": [
+        {
+          "file": "git:log",
+          "anchor": "704a0d7"
+        }
+      ],
+      "passages": [
+        {
+          "text": "release: bump workspace version to 0.19.1",
+          "kind": "title"
+        },
+        {
+          "text": "The v0.19.0 release shipped binaries that identify as 0.18.0: the release tag was cut from the S26 merge commit without the version bump the previous releases performed (v0.17.0 -> cae3f87, v0.18.0 -> f12e013 both bumped the workspace version before tagging). Every version-bearing surface is compile-time env!(\"CARGO_PKG_VERSION\") inherited from [workspace.package].version, so the shipped titlebar, tray tooltip, doctor banner, `multitunnel version` and update-check user agent all reported 0.18.0 inside v0.19.0 assets (verified by downloading the v0.19.0 zip: multitunnel.exe embeds \"MultiTunnel 0.18.0\").",
+          "kind": "body"
+        }
+      ]
+    },
     {
       "id": "commit:7073762",
       "type": "commit",
@@ -1583,6 +2287,30 @@
         }
       ]
     },
+    {
+      "id": "commit:7a28b36",
+      "type": "commit",
+      "title": "ci: retrigger ubuntu job (domain_targets 60s outer deadline — the S19-documented runner flake; windows/lint/cross green on 704a0d7)",
+      "tags": [
+        "2026-12-05"
+      ],
+      "sources": [
+        {
+          "file": "git:log",
+          "anchor": "7a28b36"
+        }
+      ],
+      "passages": [
+        {
+          "text": "ci: retrigger ubuntu job (domain_targets 60s outer deadline — the S19-documented runner flake; windows/lint/cross green on 704a0d7)",
+          "kind": "title"
+        },
+        {
+          "text": "Run #169: 10/11 integration tests passed fast (max 4.4 s — the D.6 close-burn fix holds on the runner), domain_targets wedged its 60 s outer deadline — the exact S19-documented signature (wedged three times since 2026-11-21 on ubuntu AND windows runners, green in sibling runs of the same commit: #167 and #168 both passed it in ~1 s).",
+          "kind": "body"
+        }
+      ]
+    },
     {
       "id": "commit:7f6fbf5",
       "type": "commit",
@@ -1704,25 +2432,49 @@
       ]
     },
     {
-      "id": "commit:8949522",
+      "id": "commit:88321c7",
       "type": "commit",
-      "title": "build(deps): bump zip",
+      "title": "Merge pull request #10 from maniesh-NR/maniesh-nr-ui-boundary-polish",
       "tags": [
-        "2026-11-26"
+        "2026-11-30"
       ],
       "sources": [
         {
           "file": "git:log",
-          "anchor": "8949522"
+          "anchor": "88321c7"
         }
       ],
       "passages": [
         {
-          "text": "build(deps): bump zip",
+          "text": "Merge pull request #10 from maniesh-NR/maniesh-nr-ui-boundary-polish",
           "kind": "title"
         },
         {
-          "text": "Bumps the cargo group with 1 update in the / directory: [zip](https://github.com/zip-rs/zip2).",
+          "text": "Polish page alignment and server error layout",
+          "kind": "body"
+        }
+      ]
+    },
+    {
+      "id": "commit:8f51e58",
+      "type": "commit",
+      "title": "Merge pull request #15 from maniesh-NR/s26-bond-carrier-lifecycle-race",
+      "tags": [
+        "2026-12-02"
+      ],
+      "sources": [
+        {
+          "file": "git:log",
+          "anchor": "8f51e58"
+        }
+      ],
+      "passages": [
+        {
+          "text": "Merge pull request #15 from maniesh-NR/s26-bond-carrier-lifecycle-race",
+          "kind": "title"
+        },
+        {
+          "text": "Merge PR #15: S26 carrier-lifecycle race fixes into main",
           "kind": "body"
         }
       ]
@@ -1747,6 +2499,26 @@
         }
       ]
     },
+    {
+      "id": "commit:9001bf4",
+      "type": "commit",
+      "title": "Merge remote-tracking branch 'origin/main' into pr-11-work Co-authored-by: maniesh-NR <maniesh-NR@users.noreply.github.com>",
+      "tags": [
+        "2026-11-30"
+      ],
+      "sources": [
+        {
+          "file": "git:log",
+          "anchor": "9001bf4"
+        }
+      ],
+      "passages": [
+        {
+          "text": "Merge remote-tracking branch 'origin/main' into pr-11-work Co-authored-by: maniesh-NR <maniesh-NR@users.noreply.github.com>",
+          "kind": "title"
+        }
+      ]
+    },
     {
       "id": "commit:978da2b",
       "type": "commit",
@@ -1767,6 +2539,26 @@
         }
       ]
     },
+    {
+      "id": "commit:9b0a75f",
+      "type": "commit",
+      "title": "backup(s24-pr-open): 2026-11-29T03:36:36Z",
+      "tags": [
+        "2026-11-29"
+      ],
+      "sources": [
+        {
+          "file": "git:log",
+          "anchor": "9b0a75f"
+        }
+      ],
+      "passages": [
+        {
+          "text": "backup(s24-pr-open): 2026-11-29T03:36:36Z",
+          "kind": "title"
+        }
+      ]
+    },
     {
       "id": "commit:9d4111b",
       "type": "commit",
@@ -1827,6 +2619,30 @@
         }
       ]
     },
+    {
+      "id": "commit:a2082d3",
+      "type": "commit",
+      "title": "fix: liveness-aware close grace — both close-path windows were hard-boxed at 3s, so a blackout outliving them dropped the CLOSE and hung a fully-caught-up peer (ubuntu CI wedge, root-caused with a deterministic gated-blackout repro)",
+      "tags": [
+        "2026-12-01"
+      ],
+      "sources": [
+        {
+          "file": "git:log",
+          "anchor": "a2082d3"
+        }
+      ],
+      "passages": [
+        {
+          "text": "fix: liveness-aware close grace — both close-path windows were hard-boxed at 3s, so a blackout outliving them dropped the CLOSE and hung a fully-caught-up peer (ubuntu CI wedge, root-caused with a deterministic gated-blackout repro)",
+          "kind": "title"
+        },
+        {
+          "text": "Co-authored-by: maniesh-NR <maniesh-NR@users.noreply.github.com>",
+          "kind": "body"
+        }
+      ]
+    },
     {
       "id": "commit:a3b9e5f",
       "type": "commit",
@@ -1847,6 +2663,30 @@
         }
       ]
     },
+    {
+      "id": "commit:a433561",
+      "type": "commit",
+      "title": "fix(deps): adapt engine zip extraction to zip 9 — name() now returns Result<Cow<str>, ZipError>",
+      "tags": [
+        "2026-11-28"
+      ],
+      "sources": [
+        {
+          "file": "git:log",
+          "anchor": "a433561"
+        }
+      ],
+      "passages": [
+        {
+          "text": "fix(deps): adapt engine zip extraction to zip 9 — name() now returns Result<Cow<str>, ZipError>",
+          "kind": "title"
+        },
+        {
+          "text": "zip 9.0.5 changed ZipFile::name() from &str to ZipResult<Cow<'_, str>> (the name is validated/decoded). install_stage now maps an undecodable entry name to PlatformError::BadZip (same failure class as an unreadable archive: nothing is extracted, staging is swept) and owns the name before the allowlist check. No behavior change for valid archives.",
+          "kind": "body"
+        }
+      ]
+    },
     {
       "id": "commit:a5ca2f7",
       "type": "commit",
@@ -1991,6 +2831,26 @@
         }
       ]
     },
+    {
+      "id": "commit:b05a237",
+      "type": "commit",
+      "title": "ui: keep server actions visible on narrow windows",
+      "tags": [
+        "2026-11-28"
+      ],
+      "sources": [
+        {
+          "file": "git:log",
+          "anchor": "b05a237"
+        }
+      ],
+      "passages": [
+        {
+          "text": "ui: keep server actions visible on narrow windows",
+          "kind": "title"
+        }
+      ]
+    },
     {
       "id": "commit:b13fb31",
       "type": "commit",
@@ -2031,6 +2891,30 @@
         }
       ]
     },
+    {
+      "id": "commit:b5bf3b0",
+      "type": "commit",
+      "title": "Merge PR #13: S25 — harden Windows TCP port-exclusion detection and listener validation (supersedes #12, fixes the open-PR review findings)",
+      "tags": [
+        "2026-12-01"
+      ],
+      "sources": [
+        {
+          "file": "git:log",
+          "anchor": "b5bf3b0"
+        }
+      ],
+      "passages": [
+        {
+          "text": "Merge PR #13: S25 — harden Windows TCP port-exclusion detection and listener validation (supersedes #12, fixes the open-PR review findings)",
+          "kind": "title"
+        },
+        {
+          "text": "Harden Windows TCP Port Exclusion Detection and Listener Validation",
+          "kind": "body"
+        }
+      ]
+    },
     {
       "id": "commit:b5caf15",
       "type": "commit",
@@ -2046,27 +2930,47 @@
       ],
       "passages": [
         {
-          "text": "backup(s1-implementers): 2026-11-12T15:09:51Z",
+          "text": "backup(s1-implementers): 2026-11-12T15:09:51Z",
+          "kind": "title"
+        }
+      ]
+    },
+    {
+      "id": "commit:b689113",
+      "type": "commit",
+      "title": "backup(s8-hotfix-win-test): 2026-11-18T07:53:34Z",
+      "tags": [
+        "2026-11-18"
+      ],
+      "sources": [
+        {
+          "file": "git:log",
+          "anchor": "b689113"
+        }
+      ],
+      "passages": [
+        {
+          "text": "backup(s8-hotfix-win-test): 2026-11-18T07:53:34Z",
           "kind": "title"
         }
       ]
     },
     {
-      "id": "commit:b689113",
+      "id": "commit:baaf805",
       "type": "commit",
-      "title": "backup(s8-hotfix-win-test): 2026-11-18T07:53:34Z",
+      "title": "backup(s25-close): 2026-12-01T08:06:41Z",
       "tags": [
-        "2026-11-18"
+        "2026-12-01"
       ],
       "sources": [
         {
           "file": "git:log",
-          "anchor": "b689113"
+          "anchor": "baaf805"
         }
       ],
       "passages": [
         {
-          "text": "backup(s8-hotfix-win-test): 2026-11-18T07:53:34Z",
+          "text": "backup(s25-close): 2026-12-01T08:06:41Z",
           "kind": "title"
         }
       ]
@@ -2131,6 +3035,30 @@
         }
       ]
     },
+    {
+      "id": "commit:c2c96ce",
+      "type": "commit",
+      "title": "build(deps): bump the cargo group across 1 directory with 1 update",
+      "tags": [
+        "2026-11-28"
+      ],
+      "sources": [
+        {
+          "file": "git:log",
+          "anchor": "c2c96ce"
+        }
+      ],
+      "passages": [
+        {
+          "text": "build(deps): bump the cargo group across 1 directory with 1 update",
+          "kind": "title"
+        },
+        {
+          "text": "Bumps the cargo group with 1 update in the / directory: [zip](https://github.com/zip-rs/zip2).",
+          "kind": "body"
+        }
+      ]
+    },
     {
       "id": "commit:c308442",
       "type": "commit",
@@ -2191,6 +3119,26 @@
         }
       ]
     },
+    {
+      "id": "commit:c85ba04",
+      "type": "commit",
+      "title": "backup(s23-close-v0.16.0): 2026-11-28T03:18:46Z",
+      "tags": [
+        "2026-11-28"
+      ],
+      "sources": [
+        {
+          "file": "git:log",
+          "anchor": "c85ba04"
+        }
+      ],
+      "passages": [
+        {
+          "text": "backup(s23-close-v0.16.0): 2026-11-28T03:18:46Z",
+          "kind": "title"
+        }
+      ]
+    },
     {
       "id": "commit:c9925fd",
       "type": "commit",
@@ -2211,6 +3159,50 @@
         }
       ]
     },
+    {
+      "id": "commit:cae3f87",
+      "type": "commit",
+      "title": "backup(s24-release-prep): 2026-11-29T09:27:58Z",
+      "tags": [
+        "2026-11-29"
+      ],
+      "sources": [
+        {
+          "file": "git:log",
+          "anchor": "cae3f87"
+        }
+      ],
+      "passages": [
+        {
+          "text": "backup(s24-release-prep): 2026-11-29T09:27:58Z",
+          "kind": "title"
+        }
+      ]
+    },
+    {
+      "id": "commit:cb5b880",
+      "type": "commit",
+      "title": "Merge pull request #16 from maniesh-NR/s26-followup-close-flush-ack-liveness",
+      "tags": [
+        "2026-12-05"
+      ],
+      "sources": [
+        {
+          "file": "git:log",
+          "anchor": "cb5b880"
+        }
+      ],
+      "passages": [
+        {
+          "text": "Merge pull request #16 from maniesh-NR/s26-followup-close-flush-ack-liveness",
+          "kind": "title"
+        },
+        {
+          "text": "S26 follow-up: close-flush ACK liveness (D.6 — the residual CI-wedge root cause) + parked-frame cap (D.7)",
+          "kind": "body"
+        }
+      ]
+    },
     {
       "id": "commit:cbc38ec",
       "type": "commit",
@@ -2391,6 +3383,26 @@
         }
       ]
     },
+    {
+      "id": "commit:d8ad0e8",
+      "type": "commit",
+      "title": "ledger: s24 close entry",
+      "tags": [
+        "2026-11-29"
+      ],
+      "sources": [
+        {
+          "file": "git:log",
+          "anchor": "d8ad0e8"
+        }
+      ],
+      "passages": [
+        {
+          "text": "ledger: s24 close entry",
+          "kind": "title"
+        }
+      ]
+    },
     {
       "id": "commit:d910ee5",
       "type": "commit",
@@ -2411,6 +3423,50 @@
         }
       ]
     },
+    {
+      "id": "commit:d91de42",
+      "type": "commit",
+      "title": "Merge pull request #11 from maniesh-NR/maniesh-nr-tunnel-bonding-review",
+      "tags": [
+        "2026-11-30"
+      ],
+      "sources": [
+        {
+          "file": "git:log",
+          "anchor": "d91de42"
+        }
+      ],
+      "passages": [
+        {
+          "text": "Merge pull request #11 from maniesh-NR/maniesh-nr-tunnel-bonding-review",
+          "kind": "title"
+        },
+        {
+          "text": "Reject truncated bonding OPEN targets safely",
+          "kind": "body"
+        }
+      ]
+    },
+    {
+      "id": "commit:d951159",
+      "type": "commit",
+      "title": "Update ROADMAP.md: change all [~] to [x]",
+      "tags": [
+        "2026-12-02"
+      ],
+      "sources": [
+        {
+          "file": "git:log",
+          "anchor": "d951159"
+        }
+      ],
+      "passages": [
+        {
+          "text": "Update ROADMAP.md: change all [~] to [x]",
+          "kind": "title"
+        }
+      ]
+    },
     {
       "id": "commit:ddd2420",
       "type": "commit",
@@ -2535,6 +3591,26 @@
         }
       ]
     },
+    {
+      "id": "commit:e98e46c",
+      "type": "commit",
+      "title": "Update ROADMAP.md: S26 status [x]",
+      "tags": [
+        "2026-12-02"
+      ],
+      "sources": [
+        {
+          "file": "git:log",
+          "anchor": "e98e46c"
+        }
+      ],
+      "passages": [
+        {
+          "text": "Update ROADMAP.md: S26 status [x]",
+          "kind": "title"
+        }
+      ]
+    },
     {
       "id": "commit:eaaa8c3",
       "type": "commit",
@@ -2575,6 +3651,30 @@
         }
       ]
     },
+    {
+      "id": "commit:f12e013",
+      "type": "commit",
+      "title": "release: bump workspace version to 0.18.0",
+      "tags": [
+        "2026-11-30"
+      ],
+      "sources": [
+        {
+          "file": "git:log",
+          "anchor": "f12e013"
+        }
+      ],
+      "passages": [
+        {
+          "text": "release: bump workspace version to 0.18.0",
+          "kind": "title"
+        },
+        {
+          "text": "Co-authored-by: maniesh-NR <maniesh-NR@users.noreply.github.com>",
+          "kind": "body"
+        }
+      ]
+    },
     {
       "id": "commit:f388402",
       "type": "commit",
@@ -2675,6 +3775,30 @@
         }
       ]
     },
+    {
+      "id": "commit:f84249e",
+      "type": "commit",
+      "title": "ci: retrigger windows job (simultaneous-death 90s outer deadline; ubuntu/lint/cross green on 424c0d2)",
+      "tags": [
+        "2026-12-01"
+      ],
+      "sources": [
+        {
+          "file": "git:log",
+          "anchor": "f84249e"
+        }
+      ],
+      "passages": [
+        {
+          "text": "ci: retrigger windows job (simultaneous-death 90s outer deadline; ubuntu/lint/cross green on 424c0d2)",
+          "kind": "title"
+        },
+        {
+          "text": "Co-authored-by: maniesh-NR <maniesh-NR@users.noreply.github.com>",
+          "kind": "body"
+        }
+      ]
+    },
     {
       "id": "commit:f8cebdc",
       "type": "commit",
@@ -2715,6 +3839,30 @@
         }
       ]
     },
+    {
+      "id": "commit:fbce638",
+      "type": "commit",
+      "title": "fix: reject truncated bonding open targets",
+      "tags": [
+        "2026-11-30"
+      ],
+      "sources": [
+        {
+          "file": "git:log",
+          "anchor": "fbce638"
+        }
+      ],
+      "passages": [
+        {
+          "text": "fix: reject truncated bonding open targets",
+          "kind": "title"
+        },
+        {
+          "text": "Co-authored-by: Copilot App <223556219+Copilot@users.noreply.github.com>",
+          "kind": "body"
+        }
+      ]
+    },
     {
       "id": "commit:fc90e47",
       "type": "commit",
@@ -3808,25 +4956,105 @@
       ],
       "passages": [
         {
-          "text": "One `multitunnel` crate: lib (all logic) + `multitunnel` (console) + `multitunnel-tray` (GUI, windows_subsystem via cfg_attr).",
+          "text": "One `multitunnel` crate: lib (all logic) + `multitunnel` (console) + `multitunnel-tray` (GUI, windows_subsystem via cfg_attr).",
+          "kind": "body"
+        }
+      ]
+    },
+    {
+      "id": "decision:D30",
+      "type": "decision",
+      "title": "D30 QoS fair share + merged Exit&speed panel",
+      "tags": [],
+      "sources": [
+        {
+          "file": "harness/memory/curated/",
+          "anchor": ""
+        }
+      ],
+      "passages": [
+        {
+          "text": "QoS: per-destination groups, 1 s tick refills aggregate/groups only under contention (>=2 groups AND >=2 MiB/s aggregate floor), pump read gate blocks until budget, scheduler ALWAYS attached so the Settings qos_fair toggle flips live (no reconnect). Merged Exit & speed Status panel (view-only merge, D24-safe, both triggers side-by-side). P1 parity: TCP_NODELAY x4 legs, ACK coalescing 8 frames/20ms with CLOSE+PING flush, same-carrier PONG echo (RTT was cross-contaminated), send-path copies 5->3 (encode_session_borrowed, wire-identity test), writev batching (<=16 frames), quarantine last-resort fallback (no sole-link blackout), production prober uses user probe target. source=crates/mt-net/src/qos.rs",
+          "kind": "body"
+        }
+      ]
+    },
+    {
+      "id": "decision:D31",
+      "type": "decision",
+      "title": "D31 the carrier-lifecycle race: generation-tagged carriers, honest picks, parked-frame recovery",
+      "tags": [
+        "mt-bond"
+      ],
+      "sources": [
+        {
+          "file": "DECISIONS.md D31",
+          "anchor": ""
+        }
+      ],
+      "passages": [
+        {
+          "text": "S26 (PR #15, merged 8f51e58): carriers carry a monotonic GENERATION; death reports and unacked-frame tags carry it (carrier_died ignores reports whose generation != the current occupant); a frame is in flight ONLY while its tagged carrier object still occupies the slot AND is usable; keepalive pings ride only USABLE carriers; pick_carrier RE-SNAPSHOTS torn picks (bounded 4x); the sweeper gained the per-tick stranded-frame recovery pass (parked frames ride the first carrier that verifies after a respawn); send_bytes returns the generation it queued on. Regressions: pick_carrier_never_returns_none_while_a_usable_carrier_exists, slow_verify_pong_is_not_a_carrier_death, simultaneous_carrier_death_recovers_in_flight_data.",
+          "kind": "body"
+        }
+      ]
+    },
+    {
+      "id": "decision:D32",
+      "type": "decision",
+      "title": "D32 the underflow ACK, parked session writes, and the active close-flush window",
+      "tags": [
+        "mt-bond"
+      ],
+      "sources": [
+        {
+          "file": "DECISIONS.md D32",
+          "anchor": ""
+        }
+      ],
+      "passages": [
+        {
+          "text": "S26 follow-up (PR #15): an empty reorder stream sends NO cumulative ACK (expected()==0 underflowed to 0 and lied 'seq 0 received', making the gap permanent — the silent truncation); session writes during a total blackout PARK the frame (sentinel tag, Ok returned) instead of erroring the session; flush_then_close is an ACTIVE retransmission window (the flush loop replays stranded frames itself); the CLOSE is delivered with the in-flight rule (re-sent whenever its carrier stops occupying the slot usable) and BOTH close windows are liveness-aware under CLOSE_GRACE_TIMEOUT=30s (the old 3s CLOSE_FLUSH_TIMEOUT retired). Regression: empty_reorder_stream_never_sends_a_spurious_ack; close_is_delivered_when_carrier_recovery_outlives_the_close_budget.",
+          "kind": "body"
+        }
+      ]
+    },
+    {
+      "id": "decision:D33",
+      "type": "decision",
+      "title": "D33 stale-writer accounting: charge the batch to the carrier object that owns the queue",
+      "tags": [
+        "mt-bond"
+      ],
+      "sources": [
+        {
+          "file": "DECISIONS.md D33",
+          "anchor": ""
+        }
+      ],
+      "passages": [
+        {
+          "text": "writer_task() accounted completed writes by SLOT lookup (carrier_of(idx)); a batch finishing after a respawn replaced-slot fetch_sub'd the old queue's bytes from the replacement's zeroed counter (underflow of pick_carrier's backlog input) and credited the old bytes to the new carrier's bytes_up. Fix 424c0d2: attach_carrier clones the Arc<Carrier> into its writer task and accounting lands on the exact object that owns the queue. Regression: stale_writer_accounts_to_its_own_carrier_not_the_replacement.",
           "kind": "body"
         }
       ]
     },
     {
-      "id": "decision:D30",
+      "id": "decision:D34",
       "type": "decision",
-      "title": "D30 QoS fair share + merged Exit&speed panel",
-      "tags": [],
+      "title": "D34 S26 closeout: closing sessions stay ACK-reachable through the flush; parked blackout writes are capped",
+      "tags": [
+        "mt-bond"
+      ],
       "sources": [
         {
-          "file": "harness/memory/curated/",
+          "file": "DECISIONS.md D34",
           "anchor": ""
         }
       ],
       "passages": [
         {
-          "text": "QoS: per-destination groups, 1 s tick refills aggregate/groups only under contention (>=2 groups AND >=2 MiB/s aggregate floor), pump read gate blocks until budget, scheduler ALWAYS attached so the Settings qos_fair toggle flips live (no reconnect). Merged Exit & speed Status panel (view-only merge, D24-safe, both triggers side-by-side). P1 parity: TCP_NODELAY x4 legs, ACK coalescing 8 frames/20ms with CLOSE+PING flush, same-carrier PONG echo (RTT was cross-contaminated), send-path copies 5->3 (encode_session_borrowed, wire-identity test), writev batching (<=16 frames), quarantine last-resort fallback (no sole-link blackout), production prober uses user probe target. source=crates/mt-net/src/qos.rs",
+          "text": "D.6 CONFIRMED: close_session removed the session from the map before spawning flush_then_close, and the ACK handler routes through that map — the healthy close's coalesced tail ACKs (peer-heartbeat flushed, arriving after the pump's target-EOF close) were dropped, so the flush burned the WHOLE 30s CLOSE_GRACE_TIMEOUT on every write-shutdown-read_to_end exchange (measured 30s per test on both platforms; CI #163/#164 were this burn plus runner load — the residual 'intermittent Windows failures' root cause). Fix cb5b880: the session stays in the map through the flush window (ACKs and the sweeper's/carrier_died's stranded-frame replay passes stay reachable; inbound DATA still drops on closed()) and is reaped at the END of the flush window, where a grace-expired unacked map is cleared. Half-close keeps its session. D.7 CONFIRMED: blackout parking bypassed WRITER_QUEUE backpressure (unbounded buffering); PARKED_FRAME_CAP=1024 frames (~16MiB at MAX_PAYLOAD) fails the session with a defined CloseReason::Error — never a silent discard; healthy bonds never park so large transfers cannot trip it. Tests +3 (delayed-ACK-after-close unit; parked-cap unit; healthy-close-in-grace integration, verified to FAIL pre-fix). Integration suite 90.9s->10.1s local, 38-62s->7.7s windows runner. Residual rare one-test wedge (simultaneous_death #168, domain_targets #169 — code-identical siblings green) UNRESOLVED: suspected ping/ACK-flush starvation under runner load; no tracing subscriber in the integration tests.",
           "kind": "body"
         }
       ]
@@ -5474,6 +6702,105 @@
         }
       ]
     },
+    {
+      "id": "ledger:s24",
+      "type": "ledger",
+      "title": "Stage s24 ledger",
+      "tags": [
+        "s24",
+        "append-only"
+      ],
+      "sources": [
+        {
+          "file": "harness/memory/LEDGER.md",
+          "anchor": "s24"
+        }
+      ],
+      "passages": [
+        {
+          "text": "2026-11-29T00:56Z | IMPLEMENTED (issues #4/#5 STALE-BIND SELF-HEAL + HONEST PROBES; uncommitted scaffold found in the recycled clone — constants/LiveState fields/trait/builder only, ZERO wiring — completed). (1) ISSUE #4 self-heal: ManagedEngine refreshes the pinned sendThrough at EVERY spawn cycle — EngineInner::refresh_bind (before config write; source None → dial UNPINNED with a warn, strictly better than a dead pin), effective_spec() drives generate_config AND the config/log stem (per the scaffold's documented intent), bind fail detection in the child-output pumps (note_child_line: BIND_FAIL_SIGNATURE \"bind: The requested address is not valid\" — the exact Xray WSAEADDRNOTAVAIL wording — consecutive streak via BIND_FAIL_THRESHOLD=3, ordinary chatter resets; spawn_once resets streak+flag), ensure_alive kill_and_clear + respawn when bind_broken trips (child is ALIVE — that was the blackhole: the tunnel dies while the process lives, so nothing else forced a respawn). (2) ISSUE #5 honest probe: ManagedEngine::probe no longer trusts the handshake (Xray's inbound answers success BEFORE the outbound dial completes) — payload_probe: full SOCKS5 CONNECT + HTTP HEAD write + ≥1 response byte under PROBE_PAYLOAD_BUDGET=4s (merge-layer 5s budget wraps it).",
+          "kind": "body"
+        },
+        {
+          "text": "2026-11-29T03:50Z | CLOSED. Continuation session after a context exhaustion + sandbox recycle: env rebuilt (rustup 1.100.0 + zig 0.14.1 rediscovered under /tmp/my-project/tools — RUSTUP_HOME=/tmp/my-project/tools/rustup, CARGO_HOME=/tmp/my-project/tools/cargo, target dir /tmp/mt-target; env saved as /home/z/my-project/scripts/mt_env.sh), clone re-synced (was stale at s13/Nov-19 → fetch; found the s24 branch 1 ahead of the then-main). Rebased s24 onto the new main tip 1276a9d (zip 2→9 bump, PR #2) — clean, engine compiles against zip 9.0.5. GATES rerun locally on the rebased head 5b4f37d: fmt clean; clippy --workspace --all-targets -D warnings clean (4m36s cold); cargo test --workspace 518/0 (+6 new lifecycle, all s24_* green; note: 518 not 525 — the pre-recycle 525 count included 3 unit tests in the scaffold that did not survive the final commit, the 6 shipped lifecycle tests did). Pushed (force-with-lease, rebased) + PR #9 opened via REST API (title carries fixes #4, fixes #5). CI on 9b0a75f (memory backup commit): test(windows)/lint/cross-check green first run; test(ubuntu) FAILED once on domain_targets_dial_through_the_daemon — the documented S19 runner flake, 60s deadline, green locally in 3.9s and green in the same run's sibling leg — rerun-failed-jobs (run 46221156650) → second run ALL FOUR GREEN. MERGED PR #9 as 4a973b3; issues #4 and #5 auto-closed (completed). Memory updated (S24 CLOSED entry; post-S23 housekeeping entry records UI PRs #6/#7/#8 + zip9 PR #2); backup s24-close pushed (07ed0c5). NO TAG: S24 is unreleased by design — rides the next tagged release.",
+          "kind": "body"
+        },
+        {
+          "text": "2026-11-29T09:40Z | RELEASED v0.17.0 (release run 46247548516 SUCCESS FIRST TRY, both legs green first try — build-linux-daemon 2m, build-windows ~9m; ci on main (cae3f87, version bump + docs only) green). Release-prep per the S23 ritual: Cargo.toml workspace version 0.16.0→0.17.0 (+Cargo.lock refresh via cargo metadata — exactly the 2 lock entries the v0.16.0 prep produced: multitunnel + mt-app; no hardcoded version strings in first-party code, verified), README v0.17.0 section + QUICKSTART v0.17 note, update_memory, backup(s24-release-prep)=cae3f87, tag v0.17.0 pushed. ASSETS download-verified: multitunnel-v0.17.0-windows-x64.zip 6,673,401 B integrity OK [multitunnel.exe PE32+ x64 14,030,336 B + multitunnel-tray.exe PE32+ x64 2,939,904 B + config.example.json + LICENSE + QUICKSTART.md + README.md + THIRD_PARTY_NOTICES.md + server/setup-xray-reality.sh + server/setup-merge-daemon.sh]; mt-merge-server ELFs {x86_64 1,849,496 B, aarch64 1,866,560 B} correct arch per file(1). Release notes hand-patched via API (release id 462230566): tether-blackhole narrative + self-heal mechanics + honest probe + UI PRs #6/#7/#8 + zip 2→9, tests 518/0. Verified copies archived at /home/z/my-project/download/v0.17.0-verify/ (zip + daemons + unzipped tree). Sandbox note: ANOTHER recycle hit before this segment (scripts/ dir reset to Nov-19 era — mt_env.sh and the Nov-28 analysis scripts lost; /tmp/my-project/tools SURVIVED; /tmp/mt-target build cache lost; the remote URL needed re-tokening for direct pushes).",
+          "kind": "body"
+        }
+      ]
+    },
+    {
+      "id": "ledger:s25",
+      "type": "ledger",
+      "title": "Stage s25 ledger",
+      "tags": [
+        "s25",
+        "append-only"
+      ],
+      "sources": [
+        {
+          "file": "harness/memory/LEDGER.md",
+          "anchor": "s25"
+        }
+      ],
+      "passages": [
+        {
+          "text": "2026-12-01T08:13Z | CLOSED. Open-PR review follow-up implemented and merged. Stacking verified: PR #13's branch contains PR #12's commit (509e79a) — #13 is the complete S25 implementation, so #12 was closed as superseded (comment 7304878194), NOT merged (no duplicate changes). The three outstanding review findings fixed as 3845ff9 (pushed to the PR #13 branch): (A) parser — range rows only parse BELOW the dashed separator; a bare numeric pair (\"5357 5357\") without a table is unrecognized output; a stray pair above the separator never vouches for a rowless dump as an empty scan (+2 regression tests; real-netsh test STILL green on the windows runner, so legit output parses). (B) concurrency — port_replacement_in_flight spans the whole Apply (re-scan, validation, occupied-probe, persist, save confirmation); second Apply (double-click/other listener/edited value) and fresh Check dropped while in flight; every terminal path releases the guard; Apply/Check buttons disable with live labels (+2 tests). (C) coverage — NetshScan::Failed/Ran + exclusion_ranges_from_netsh inject the netsh attempt: timeout, spawn failure, non-zero exit (±stderr), empty output, unrecognized, malformed, pinned * multi-range, formatting variants all unit-tested per platform; real_service maps through the pipeline, error strings byte-preserved (+8 tests).",
+          "kind": "body"
+        },
+        {
+          "text": "2026-12-01T09:16Z | FOLLOW-UP (user-directed narrow fix) closed. Defect: the S25 parser anchored the exclusion table on any dashed separator line ALONE — a bare `----------` dump (or arbitrary text followed by one) was accepted as a successful scan that found no exclusions, i.e. malformed/truncated output could masquerade as an empty exclusion table (the unsafe direction S25 exists to prevent). Fix (src/port_exclusions.rs only, +260/−10 incl. tests): a dashed line now anchors the table only when the most recent text line above it passes is_plausible_header — STRUCTURAL, so localized output keeps working: (1) ≥2 whitespace-separated word tokens, (2) every token contains a Unicode letter (char::is_alphabetic — CJK/Latin/etc. labels qualify; bare numbers, paths, punctuation never do), (3) ≥1 wide column gap (whitespace run holding a tab or spanning 2+ chars — the fixed-width layout netsh renders; single-spaced prose never has it). Candidate mechanics: nearest text line above the separator is the header candidate (title gives way to the column header), numeric stray pairs between header and separator do NOT spoil it (S25 stray-pair regression still passes), the candidate is spent at the separator (no re-anchoring later), a validated anchor holds for the dump, and text below the anchor stays harmless prose (the `* - Administered port exclusions.` footnote). Verified against real netsh output from Windows 10/Server dumps (title, header, 2-group `---------- --------` separator, pinned `*` rows, footnote).",
+          "kind": "body"
+        }
+      ]
+    },
+    {
+      "id": "ledger:s26",
+      "type": "ledger",
+      "title": "Stage s26 ledger",
+      "tags": [
+        "s26",
+        "append-only"
+      ],
+      "sources": [
+        {
+          "file": "harness/memory/LEDGER.md",
+          "anchor": "s26"
+        }
+      ],
+      "passages": [
+        {
+          "text": "2026-12-01T10:05Z | S26 OPENED per the PROJECT_MEMORY top backlog (S19's root-cause lead): the mt-bond carrier-lifecycle race — \"no live bond carrier\" on runners since S11 while another carrier was healthy. Deterministic reproductions built FIRST against current main, all failing as predicted: (R1) a frame-speaking fake daemon answering pings 1.5 s late (slower than one sweep tick) — the respawned carrier NEVER re-verifies (the keepalive ping loop gated on alive() but send_bytes demands usable(), so every tick in the verify window death-reports the healthy carrier; pre-fix the slot thrashes re-dialing forever); (R2) a 100k-pick stress harness under a flag-flipping thread — the old pick_carrier returned None (torn pick: usable-set snapshot, pick, re-read, None when the pick died in between) while the other carrier stayed usable; (R3+R4) both carriers dying mid-stream with unacked frames in flight — 0/524288 bytes recovered: parked frames are never replayed once carriers return (only the 10 s stall-close remained), and instrumentation exposed (R4) STALE DEATH REPORTS: a respawn replaces the slot's carrier, but the old tasks' reports carried only the slot index — arriving after the replacement they killed the FRESH occupant (respawn storm; the runner-only character is slow I/O stretching report processing across replacement boundaries).",
+          "kind": "body"
+        },
+        {
+          "text": "2026-12-01T10:35Z | S26 IMPLEMENTED (crates/mt-bond/src/endpoint.rs + tests only, D31): carriers carry a monotonic GENERATION — death reports and unacked-frame tags carry it, carrier_died ignores reports whose generation ≠ the current occupant (a replaced carrier's tasks can never kill its replacement), and a frame is in flight ONLY while its tagged carrier object still occupies the slot AND is usable (in-flight identity across replacements, D31); keepalive pings ride only USABLE carriers (the S11 verify ping already probes unverified ones); pick_carrier RE-SNAPSHOTS torn picks (bounded 4×) — None only when a fresh snapshot is genuinely empty; the sweeper gained step 0, a per-tick stranded-frame recovery pass (generalized from the death handler's replay — parked frames ride the first carrier that verifies after a respawn, both ends); send_bytes returns the generation it queued on so tracked frames tag the carrier that actually owns them. TESTS: +3 (pick-never-None stress; slow_verify_pong_is_not_a_carrier_death; simultaneous_carrier_death_recovers_in_flight_data) — each reproduces its defect against the old code and passes post-fix; all 6 pre-existing mt-bond integration tests untouched and green. GATES: fmt clean; host + windows-gnu clippy (zig 0.14.1 shims, PYTHONPATH pypkgs) -D warnings clean; workspace 558/0 (555 + 3); vendored iced 6/0; mt-app --smoke exit 0; zigbuild release PE32+ ×4 + linux ELF; mt-bond integration green 8 consecutive runs incl. --test-threads=8 on the 2-core host.",
+          "kind": "body"
+        },
+        {
+          "text": "2026-12-01T15:30Z | FOLLOW-UP (user-directed root-cause hunt) implemented. CI run 46655844863 still failed simultaneous_carrier_death_recovers_in_flight_data on Linux (24,576/524,288; local repros 0 bytes, ~60-80% failure rate, --test-threads=1 AND 8) AFTER the D31 fixes — so the loss was NOT the carrier lifecycle. Socket-boundary instrumentation (WRW/RDR/REPLAY/ACKR/RXDEL traces on both endpoints) caught a deterministic failing interleaving: the CLIENT received echo seqs 1..34 (all buffered at the seq-0 gap) while its spurious cumulative `Ack seq=0` — `expected()==0` underflowed via `saturating_sub(1)` — was the ONLY ack removal in the server's flush window (`ACKR session=1 seq=0 34->33`): the sender deleted the never-delivered seq 0 from its replay map, the gap became permanent, and CLOSE truncated the session. Fix R5 (D32): an empty reorder stream sends NO cumulative ACK (silence is the only honest cumulative ACK for \"nothing received in order\"); the coalescer never parks the underflow value.",
+          "kind": "body"
+        },
+        {
+          "text": "2026-12-01T16:20Z | CLOSE-GRACE fix (D32 item 5) — the wedge ROOT-CAUSED and closed. CI on 20c59d6 (run 46684953967): lint + cross-check + test (windows) GREEN; ubuntu wedged `simultaneous_carrier_death_recovers_in_flight_data` at its outer 90 s deadline with every data assertion passing — the SAME fully-caught-up-peer-never-saw-EOF signature, third test/platform combination (windows 46680065813, ubuntu carrier_death 46682340080, ubuntu simultaneous 46684953967). ROOT CAUSE PROVEN with a deterministic repro: BOTH close-path windows (unacked flush + CLOSE delivery) were hard-boxed at 3 s (`CLOSE_FLUSH_TIMEOUT`); a usable-carrier blackout that outlives the budget — exactly a slow runner's respawn + verify cycle — expired both windows with the CLOSE never queued, and the peer (no reorder gap → stall sweeper never fires) waits for EOF forever. REPRO: new `close_is_delivered_when_carrier_recovery_outlives_the_close_budget` — full round-trip first (both directions fully acked, the no-gap precondition), kill BOTH carrier sockets, gate the respawn dials behind 4.5 s (> the ENTIRE old budget), shutdown INSIDE the blackout, release the gate: pre-fix (fix git-stashed) the test hangs to its 60 s outer deadline — the CI wedge reproduced deterministically; with the fix it passes in ~4.7 s.",
+          "kind": "body"
+        },
+        {
+          "text": "2026-12-02T07:49Z | PR #15 MERGED as 8f51e58 (merge-commit convention; head f84249e, base 37bd2d0; branch carried 8 commits: R1-R5 generation-tagged carriers + honest picks + parked-frame recovery, the underflow-ACK fix, the close-path liveness chain (CLOSE retry → death-aware resend → liveness-aware CLOSE_GRACE_TIMEOUT), the stale-writer accounting fix 424c0d2, and the f84249e empty-commit CI retrigger). The run-159 event (this entry records what the empty commit papered over, transparently): run #159 (424c0d2) FAILED windows on `simultaneous_carrier_death_recovers_in_flight_data` at its 90 s outer deadline with every data assertion passing — the 424c0d2 code is byte-identical to the R1-R5 close path and run #160 (f84249e, EMPTY commit, same tree) passed windows 4/4 — the wedge is INTERMITTENT, not a 424c0d2 regression; the residual is NOT root-caused at merge time (documented below). Post-merge main runs: #161 (8f51e58) 4/4 GREEN; #162 (0f96e4f, ROADMAP doc commit) GREEN; #163 (1c03d27, doc-only) FAILED windows `domain_targets` at its 60 s deadline; #164 (1890c88, doc-only, code byte-identical to the green merge implementation) FAILED windows `carrier_death` at its 90 s deadline; #165 (e98e46c) GREEN; #166 (d951159) GREEN. v0.19.0 TAGGED on the merge commit 8f51e58 and RELEASED (2026-12-02T07:55:47Z, release id 465975030, release run #29 id 46836379164 SUCCESS; assets: multitunnel-v0.19.0-windows-x64.zip 6,725,236 B + mt-merge-server ELF x86_64 1,858,176 B + aarch64 1,866,536 B).",
+          "kind": "body"
+        },
+        {
+          "text": "2026-12-05T09:50Z | S26 CLOSEOUT follow-up: RESIDUAL CI WEDGE ROOT-CAUSED (the audit's D.6 concern CONFIRMED and fixed). The 163/164 \"residual intermittent Windows failures\" were NOT a platform flake: close_session removed the session from the session map BEFORE spawning flush_then_close, and the ACK handler routes through that map — the coalesced tail ACKs of a healthy close (flushed by the peer's 1 s heartbeat, arriving AFTER the daemon pump observes target EOF and closes) were DROPPED, so the flush waited on an impossible drain and burned the ENTIRE 30 s CLOSE_GRACE_TIMEOUT before sending the CLOSE. Measured pre-fix on d951159: domain_targets and one_dead_link each EXACTLY 30 s locally (echo_roundtrip 1 s — its ≥8-frame bulk ACKs flush by count, dodging the burn); green CI run #166 showed the same 30.1 s/60.2 s burns ON A PASSING RUNNER (ubuntu) and 32 s (windows) — runs #163/#164 were this systematic burn plus runner load crossing the 60 s/90 s outer deadlines. FIX (PR #16, merged as cb5b880): the session stays IN the session map through the flush window (ACKs — and the sweeper's/carrier_died's stranded-frame replay passes — stay reachable for the closing session; a closing session is closed() so inbound DATA still drops and the stall/backlog sweeps no-op on the swap guard) and is reaped at the END of the flush window, where a grace-expired unacked map is also CLEARED (its frames will never be retransmitted); half-close keeps its session (still reading); notify_peer=false paths remove immediately as before.",
+          "kind": "body"
+        },
+        {
+          "text": "2026-12-05T10:11Z | RELEASE CORRECTION: PR #17 (release-correction-v0.19.1) bumped [workspace.package] 0.18.0→0.19.1 + the two Cargo.lock workspace entries (mt-app, multitunnel — exactly the v0.18.0 bump convention; no dependency moves). Compiled identity verified post-bump: `multitunnel version` → \"multitunnel 0.19.1\", CLI banner \"MultiTunnel 0.19.1\", mt-app embeds 0.19.1 with ZERO 0.18.0 strings, `mt-app --smoke` exit 0. CI #169 (704a0d7) failed UBUNTU on domain_targets at its 60 s deadline — the S19-documented runner flake (wedged 3× since 2026-11-21 on both OS legs, green in sibling runs of the same commit; #167/#168 passed it in ~1 s) — the S19 hard-deadline guards did their job (loud 60 s failure, not an hour hang); the pre-fix systematic D.6 burn is NOT the mechanism anymore (the other 10 tests ran ≤4.4 s). Empty-commit retrigger 7a28b36 (the f84249e precedent — GitHub's rerun-failed-jobs mechanism stays unused per repo convention): CI #170 4/4 GREEN. MERGED as 334017e; main CI #171 4/4 GREEN on the merge commit. v0.19.1 TAGGED on 334017e (annotated) and pushed; release run #30 (id 47508379867) triggered by the tag.",
+          "kind": "body"
+        }
+      ]
+    },
     {
       "id": "ledger:s3",
       "type": "ledger",
@@ -6154,7 +7481,7 @@
       ],
       "passages": [
         {
-          "text": "- **Stage**: S23 CLOSED — v0.16.0 released and verified (PR #3 merged as 0b684f1, tag v0.16.0 on fe3f0e1, release run 46101413593 SUCCESS first try, ci on the same commit ALL GREEN first try — no flake rounds; assets download-verified: multitunnel-v0.16.0-windows-x64.zip 6,641,511 B integrity OK [multitunnel.exe PE32+ console + multitunnel-tray.exe PE32+ GUI + README v0.16 section + QUICKSTART note + server scripts + LICENSE + THIRD_PARTY_NOTICES + config.example] + mt-merge-server ELFs {x86_64 1,849,496 B, aarch64 1,866,560 B}; release notes hand-patched via API). COPILOT REVIEW FLOW (the user's explicit ask): @copilot reviewer requested via POST /pulls/3/requested_reviewers {\"reviewers\":[\"copilot\"]} (the gh-pr-edit equivalent) — accepted, silently dropped (entitlement); the cloud code-review endpoint then triggered at max/balanced/lite — ALL THREE quota-rejected today (reviews 6088319039/6088442391/ 6088493808; S20 got lite to run — quota resets over days); re-run command documented in the PR. Per the S19/S20 precedent a substitute critical review of every safety-relevant section ran and is recorded in PR #3 (comment 7232494998): ShellExecuteW contract, Default single-source, reset flow, window persistence, tune_wan_stream, sweep_old_logs — no findings. MERGED with all four required checks green.",
+          "text": "- **Stage**: S26 CLOSED + closeout follow-ups (2026-12-05): the carrier-lifecycle race (the S19 top backlog) was root-caused, fixed, merged as PR #15 (8f51e58) and released in v0.19.1; the follow-up session closed the audit residuals — D.6 (close-flush ACK liveness: closing sessions were removed from the session map before the flush, so the healthy close's coalesced tail ACKs were dropped and every `write → shutdown → read_to_end` exchange burned the full 30 s CLOSE_GRACE_TIMEOUT — the ACTUAL mechanism behind the \"residual intermittent Windows CI failures\" #163/#164, measured 30 s per test on BOTH platforms) fixed in PR #16 (cb5b880): closing sessions stay ACK-reachable through the flush window (reaped at its end; half-close keeps its session); D.7 (parked blackout writes bypassed the WRITER_QUEUE backpressure — unbounded buffering) capped at PARKED_FRAME_CAP 1024 frames ≈ 16 MiB with a defined Error failure. Regression tests +3 (delayed-ACK-after-close, parked-cap, healthy- close-in-grace — the last verified to FAIL pre-fix). The v0.19.0 VERSION MISMATCH (tag cut from a tree whose manifest still said 0.18.0; the bump-before-tag convention was missed) corrected per the owner decision — v0.19.0 tag/release/assets left immutable — as v0.19.1 (PR #17 → 334017e, tag on 334017e; compiled identity verified: `multitunnel version` → 0.19.1, mt-app embeds 0.19.1, zero 0.18.0 strings). Workspace tests 564/0.",
           "kind": "body"
         },
         {
@@ -6439,6 +7766,86 @@
         }
       ]
     },
+    {
+      "id": "release:v0.17.0",
+      "type": "release",
+      "title": "Release v0.17.0 (tagged cae3f87)",
+      "tags": [
+        "v0.17.0"
+      ],
+      "sources": [
+        {
+          "file": "git:tags/v0.17.0",
+          "anchor": "cae3f87"
+        }
+      ],
+      "passages": [
+        {
+          "text": "Release v0.17.0: tag points at commit cae3f87.",
+          "kind": "body"
+        }
+      ]
+    },
+    {
+      "id": "release:v0.18.0",
+      "type": "release",
+      "title": "Release v0.18.0 (tagged f12e013)",
+      "tags": [
+        "v0.18.0"
+      ],
+      "sources": [
+        {
+          "file": "git:tags/v0.18.0",
+          "anchor": "f12e013"
+        }
+      ],
+      "passages": [
+        {
+          "text": "Release v0.18.0: tag points at commit f12e013.",
+          "kind": "body"
+        }
+      ]
+    },
+    {
+      "id": "release:v0.19.0",
+      "type": "release",
+      "title": "Release v0.19.0 (tagged 8f51e58)",
+      "tags": [
+        "v0.19.0"
+      ],
+      "sources": [
+        {
+          "file": "git:tags/v0.19.0",
+          "anchor": "8f51e58"
+        }
+      ],
+      "passages": [
+        {
+          "text": "Release v0.19.0: tag points at commit 8f51e58.",
+          "kind": "body"
+        }
+      ]
+    },
+    {
+      "id": "release:v0.19.1",
+      "type": "release",
+      "title": "Release v0.19.1 (tagged 334017e)",
+      "tags": [
+        "v0.19.1"
+      ],
+      "sources": [
+        {
+          "file": "git:tags/v0.19.1",
+          "anchor": "334017e"
+        }
+      ],
+      "passages": [
+        {
+          "text": "Release v0.19.1: tag points at commit 334017e.",
+          "kind": "body"
+        }
+      ]
+    },
     {
       "id": "release:v0.2.0",
       "type": "release",
@@ -8558,7 +9965,7 @@
     {
       "id": "state:current",
       "type": "state",
-      "title": "STATE — current position (last update: S23 (open-log-folder os-error-50 fix + reset-to-defaults + changelog-research pass; PR flow)",
+      "title": "STATE — current position (last update: S26 closeout + v0.19.1 release correction (2026-12-05)",
       "tags": [
         "durable"
       ],
@@ -8570,19 +9977,23 @@
       ],
       "passages": [
         {
-          "text": "# STATE — rewritten at the end of every stage. Last update: S23 (open-log-folder os-error-50 fix + reset-to-defaults + changelog-research pass; PR flow)",
+          "text": "# STATE — rewritten at the end of every stage. Last update: S26 closeout + v0.19.1 release correction (2026-12-05)",
           "kind": "title"
         },
         {
-          "text": "## Current position - Stage: S23 IMPLEMENTED, all local gates green, delivered as the PR `s23-open-folder-reset-perf` requesting @copilot review (the user's explicit delivery instruction this session — NO tag/release until the review lands). - The user's three asks shipped on the branch: (1) OPEN LOG FOLDER FIXED FOR REAL — the v0.15.0 explorer.exe spawn hit ERROR_NOT_SUPPORTED (os error 50) because a GUI-subsystem binary passes NULL stdio handles into CreateProcessW; the fix is crates/mt-app/src/shell_open.rs: ShellExecuteW (shell's open-verb path, no handle inheritance) with an explorer.exe fallback that now uses Stdio::null() on all three streams; failures name every mechanism tried + the folder. (2) RESET ALL SETTINGS — a Settings \"Reset\" card (ErrorText, two-click confirm, scope caption: servers and routing rules untouched; bonded_adapters cleared through set_bonded_adapters([]); mt_service::SettingsView::default() is the single stock source — five diverging literals collapsed; reset note in SettingsSaved). (3) CHANGELOG RESEARCH APPLIED — docs/research/2026-11-27-stability-changelog-survey.md: adopted the v2rayN 7.25.6 7-day stale-log sweep (diagnostics::sweep_old_logs at every RealService::with), the desktop-client remembered window size (window_w/h serde-default, debounced save, restored on load), and 1 MiB SO_SNDBUF/SO_RCVBUF on the merge daemon's WAN streams via socket2 (transitive dep, zero new lockfile entries).",
+          "text": "## Current position - Stage: S26 CLOSED (PR #15 → 8f51e58) + the one-session closeout complete: residual CI root cause fixed (D.6 close-flush ACK liveness, PR #16 → cb5b880), parked-frame memory growth capped (D.7, same PR), v0.19.0 version mismatch corrected as v0.19.1 (PR #17 → 334017e, tag v0.19.1 on 334017e). Main HEAD 334017e; main CI #171 4/4 green; release run #30 triggered by the tag. - v0.19.1 content: everything since v0.18.0 — S25 (b5bf3b0 + 183cd55), S26 (R1–R5 + stale-writer D33) + D.6/D.7 closeout (D34). Compiled identity verified pre-tag: `multitunnel version` → \"multitunnel 0.19.1\", CLI banner 0.19.1, mt-app embeds 0.19.1 with zero 0.18.0 strings, `mt-app --smoke` exit 0. - Workspace 564/0; fmt + clippy --workspace -D warnings clean; mt-bond integration 11/11 ×5 (3 serial ~18 s + 2 parallel ~11 s — was 90.9 s before D.6: the systematic 30 s close-flush grace burn is GONE, both OS runners now finish the suite in ≤8 s). - v0.19.0, its tag, release and assets are UNTOUCHED (owner decision); the mismatch is documented (tag cut from a tree whose manifest still said 0.18.0 — the bump-before-tag convention was missed in the S26 rush; every previous release bumped first: v0.17.0→cae3f87, v0.18.0→f12e013).",
           "kind": "title"
         },
         {
-          "text": "## Prior stages (compressed) ## Next actions 1. Tag v0.13.0 → release.yml; watch the run; verify assets by download+unzip (PE32+ in zip, ELFs, README/QUICKSTART carried). 2. User-side Windows verification: Edit dialog against a real profile (save + reconnect-apply), speed test + offline exit IP against the real server, diagnostics file paste-readiness (turn on, connect, reproduce an issue, paste), kill switch behavior after killing the VM side. 3. Review PR #1: request Copilot from an entitled machine (`gh pr edit 1 --add-reviewer Copilot`) if the account gains a Copilot seat; otherwise close it after the release.",
+          "text": "## Next actions 1. Verify release run #30 (the v0.19.1 tag push): both legs green, release published with 3 assets; download-verify the zip (exes must identify as 0.19.1 — \"MultiTunnel 0.19.1\" strings, PE32+ x64) and the two merge-daemon ELFs; hand-patch release notes via the API; confirm v0.19.0 unchanged. 2. Backlog (top): root-cause the RARE residual one-test outer-deadline wedge (simultaneous_death #168 windows; domain_targets #169 ubuntu — code-identical sibling runs green, the S19-documented flake pattern; NOT the D.6 burn, which is verified gone). Suspected ping/ACK-flush starvation under runner load; the integration tests carry no tracing subscriber — init one (env-gated), catch a wedge on a runner, correlate the trace. ~1-in-3 runs on 2026-12-05; costs an empty-commit retrigger each time. 3. Backup ritual (harness/backup.sh s26-closeout) + push after the docs PR merges; update_memory.py at session close.",
           "kind": "title"
         },
         {
-          "text": "## Watch items (unchanged unless noted) - Disk: 9.9G rootfs — the release zigbuild + debug trees TOGETHER do not fit; clean /tmp/mt-target/debug before release builds (hit ENOSPC + ld signal 7 twice this stage). Stage release binaries in ../download/v0.13.0-staging/ before wiping target trees. - Sandbox recycles cost: registry src/ wiped (rm -rf $CARGO_HOME/registry/src re-extracts), ziglang lib/std wiped (pip reinstall ziglang==0.14.1), zig symlink missing (recreate tools/zig/zig → pypkgs/ziglang/zig), /tmp/xkblibs re-extract + libxkbcommon-x11.so + libxcb-xkb1 symlinks, python-xlib pip install. - `z-ai chat --thinking` is BROKEN in the current CLI (instant exit 1) — plain mode works; VLM `z-ai vision` works. - rig coordinate discipline: derive control coords from a screenshot of the SAME scroll position before clicking (scroll-then-locate-then- click in separate runs); the app window is 1080x720 — clicks beyond x≈1080 land outside it.",
+          "text": "## Watch items (updated) - Disk: 9.9G rootfs — target/ debug tree ~6.6G; clean target/debug/incremental before big rebuilds (hit ENOSPC during the version-verify builds; CARGO_INCREMENTAL=0 helps). - Sandbox recycles: this session reinstalled rustup 1.100.1 at ~/.cargo (PATH export needed per shell); job logs downloadable via the run-level logs endpoint with the embedded token (the job-level endpoint 401s); background jobs die between tool calls — run long builds in the foreground. - The CI retrigger convention: empty commit on the branch (GitHub's rerun-failed-jobs stays unused — repo rule since S26). - rig coordinate discipline unchanged; z-ai CLI quirks unchanged.",
+          "kind": "title"
+        },
+        {
+          "text": "## Prior stages (compressed) S26 (carrier-lifecycle race: R1-R5 + liveness chain, PR #15, D31/D32 + D33 stale-writer) → S25 (port exclusions, PRs #13/#14) → S24 (stale-bind self-heal, PR #9) → S23 (v0.16.0) → … full history in LEDGER.md and the roadmap entries above.",
           "kind": "title"
         }
       ]
@@ -8810,6 +10221,26 @@
           "kind": "body"
         }
       ]
+    },
+    {
+      "id": "v0.19.1",
+      "type": "release",
+      "title": "v0.19.1 release correction (workspace version identity + S26 closeout)",
+      "tags": [
+        "release"
+      ],
+      "sources": [
+        {
+          "file": "LEDGER.md 2026-12-05T10:11Z",
+          "anchor": ""
+        }
+      ],
+      "passages": [
+        {
+          "text": "Tag v0.19.1 on 334017e (PR #17: workspace 0.18.0->0.19.1 + the two Cargo.lock entries). Corrects v0.19.0's version-identity mismatch (its tag was cut from a tree whose manifest still said 0.18.0, so its binaries identified as 0.18.0; v0.19.0 tag/release/assets left immutable per the owner decision). Carries S25 + S26 (R1-R5, D31/D32/D33) + the D.6/D.7 closeout (D34): D.6 eliminated the systematic 30s close-flush grace burn (close sessions stay ACK-reachable through the flush window), D.7 capped parked blackout writes at 1024 frames with a defined Error. Compiled identity verified: CLI/doctor/mt-app all 0.19.1, zero 0.18.0 strings; workspace 564/0; main CI #171 4/4 green; release run #30 from the tag.",
+          "kind": "body"
+        }
+      ]
     }
   ],
   "edges": [
@@ -8867,6 +10298,12 @@
       "rel": "part_of",
       "evidence": "subject stage label (s22)"
     },
+    {
+      "src": "commit:07ed0c5",
+      "dst": "ledger:s24",
+      "rel": "part_of",
+      "evidence": "subject stage label (s24)"
+    },
     {
       "src": "commit:07ef5c5",
       "dst": "ledger:s5",
@@ -8897,6 +10334,12 @@
       "rel": "part_of",
       "evidence": "subject stage label (s21)"
     },
+    {
+      "src": "commit:1afb2e3",
+      "dst": "ledger:s25",
+      "rel": "part_of",
+      "evidence": "subject stage label (s25)"
+    },
     {
       "src": "commit:1b2fe0b",
       "dst": "ledger:s6-wave1",
@@ -8939,6 +10382,12 @@
       "rel": "part_of",
       "evidence": "subject stage label (s17)"
     },
+    {
+      "src": "commit:2690b01",
+      "dst": "ledger:s24",
+      "rel": "part_of",
+      "evidence": "subject stage label (s24)"
+    },
     {
       "src": "commit:3507ff3",
       "dst": "ledger:s11",
@@ -8951,6 +10400,12 @@
       "rel": "part_of",
       "evidence": "subject stage label (ci)"
     },
+    {
+      "src": "commit:37bd2d0",
+      "dst": "ledger:s25",
+      "rel": "part_of",
+      "evidence": "subject stage label (s25)"
+    },
     {
       "src": "commit:37d1d99",
       "dst": "ledger:s9.1",
@@ -9215,6 +10670,12 @@
       "rel": "part_of",
       "evidence": "subject stage label (s23-pr)"
     },
+    {
+      "src": "commit:9b0a75f",
+      "dst": "ledger:s24",
+      "rel": "part_of",
+      "evidence": "subject stage label (s24)"
+    },
     {
       "src": "commit:9d4111b",
       "dst": "ledger:s18",
@@ -9281,6 +10742,12 @@
       "rel": "part_of",
       "evidence": "subject stage label (s8)"
     },
+    {
+      "src": "commit:baaf805",
+      "dst": "ledger:s25",
+      "rel": "part_of",
+      "evidence": "subject stage label (s25)"
+    },
     {
       "src": "commit:c0d8f15",
       "dst": "ledger:s20",
@@ -9305,12 +10772,24 @@
       "rel": "part_of",
       "evidence": "subject stage label (s14)"
     },
+    {
+      "src": "commit:c85ba04",
+      "dst": "ledger:s23",
+      "rel": "part_of",
+      "evidence": "subject stage label (s23)"
+    },
     {
       "src": "commit:c9925fd",
       "dst": "ledger:s4-close",
       "rel": "part_of",
       "evidence": "subject stage label (s4-close)"
     },
+    {
+      "src": "commit:cae3f87",
+      "dst": "ledger:s24",
+      "rel": "part_of",
+      "evidence": "subject stage label (s24)"
+    },
     {
       "src": "commit:cbc38ec",
       "dst": "ledger:s13",
@@ -9671,6 +11150,60 @@
       "rel": "part_of",
       "evidence": "project decision log"
     },
+    {
+      "src": "decision:D31",
+      "dst": "project:multitunnel",
+      "rel": "part_of",
+      "evidence": "project decision log"
+    },
+    {
+      "src": "decision:D32",
+      "dst": "project:multitunnel",
+      "rel": "part_of",
+      "evidence": "project decision log"
+    },
+    {
+      "src": "decision:D33",
+      "dst": "decision:D31",
+      "rel": "relates_to",
+      "evidence": "D33 fixes writer accounting for the generation-tagged carriers D31 introduced"
+    },
+    {
+      "src": "decision:D33",
+      "dst": "project:multitunnel",
+      "rel": "part_of",
+      "evidence": "project decision log"
+    },
+    {
+      "src": "decision:D33",
+      "dst": "v0.19.1",
+      "rel": "released_in",
+      "evidence": "424c0d2 (PR #15 branch) is an ancestor of the v0.19.1 tag"
+    },
+    {
+      "src": "decision:D34",
+      "dst": "decision:D31",
+      "rel": "relates_to",
+      "evidence": "D34 works on the close path of the D31 generation-tagged carrier lifecycle"
+    },
+    {
+      "src": "decision:D34",
+      "dst": "decision:D32",
+      "rel": "relates_to",
+      "evidence": "D34 item 1 (D.6) root-causes the residual close-path wedge D32 items 4-5 left behind"
+    },
+    {
+      "src": "decision:D34",
+      "dst": "project:multitunnel",
+      "rel": "part_of",
+      "evidence": "project decision log"
+    },
+    {
+      "src": "decision:D34",
+      "dst": "v0.19.1",
+      "rel": "released_in",
+      "evidence": "cb5b880 (PR #16) and 334017e (PR #17) are both ancestors of the v0.19.1 tag"
+    },
     {
       "src": "decision:D4",
       "dst": "project:multitunnel",
@@ -10115,6 +11648,42 @@
       "rel": "part_of",
       "evidence": "project ledger"
     },
+    {
+      "src": "ledger:s24",
+      "dst": "project:multitunnel",
+      "rel": "part_of",
+      "evidence": "project ledger"
+    },
+    {
+      "src": "ledger:s24",
+      "dst": "release:v0.16.0",
+      "rel": "released_in",
+      "evidence": "2026-11-29T09:40Z | RELEASED v0.17.0 (release run 46247548516 SUCCESS FIRST TRY, both legs green first try — build-linux-daemon 2m, build-windows ~9m; ci on main (cae3f87, version bump + docs only) green). Release-prep per the S23 ritual: Cargo.toml workspace version 0.16.0→0.17.0 (+Cargo.lock refresh via cargo metadata — exactly the 2 lock entries the v0.16.0 prep produced: multitunnel + mt-app; no hardcoded version strings in first-party code, verified), README v0.17.0 section + QUICKSTART v0.17 note, update_memory, backup(s24-release-prep)=cae3f87, tag v0.17.0 pushed. ASSETS download-verified: multitunnel-v0.17.0-windows-x64.zip 6,673,401 B integrity OK [multitunnel.exe PE32+ x64 14,030,336 B + multitunnel-tray.exe PE32+ x64 2,939,904 B + config.example.json + LICENSE + QUICKSTART.md + README.md + THIRD_PARTY_NOTICES.md + server/setup-xray-reality.sh + server/setup-merge-daemon.sh]; mt-merge-server ELFs {x86_64 1,849,496 B, aarch64 1,866,560 B} correct arch per file(1). Release notes hand-patched via API (release id 462230566): tether-blackhole narrative + self-heal mechanics + honest probe + UI PRs #6/#7/#8 + zip 2→9, tests 518/0. Verified copies archived at /home/z/my-project/download/v0.17.0-verify/ (zip + daemons + unzipped tree). Sandbox note: ANOTHER recycle hit before this segment (scripts/ dir reset to Nov-19 era — mt_env.sh and the Nov-28 analysis scripts lost; /tmp/my-project/tools SURVIVED; /tmp/mt-target build cache lost; the remote URL needed re-tokening for direct pushes)."
+    },
+    {
+      "src": "ledger:s24",
+      "dst": "release:v0.17.0",
+      "rel": "released_in",
+      "evidence": "2026-11-29T09:40Z | RELEASED v0.17.0 (release run 46247548516 SUCCESS FIRST TRY, both legs green first try — build-linux-daemon 2m, build-windows ~9m; ci on main (cae3f87, version bump + docs only) green). Release-prep per the S23 ritual: Cargo.toml workspace version 0.16.0→0.17.0 (+Cargo.lock refresh via cargo metadata — exactly the 2 lock entries the v0.16.0 prep produced: multitunnel + mt-app; no hardcoded version strings in first-party code, verified), README v0.17.0 section + QUICKSTART v0.17 note, update_memory, backup(s24-release-prep)=cae3f87, tag v0.17.0 pushed. ASSETS download-verified: multitunnel-v0.17.0-windows-x64.zip 6,673,401 B integrity OK [multitunnel.exe PE32+ x64 14,030,336 B + multitunnel-tray.exe PE32+ x64 2,939,904 B + config.example.json + LICENSE + QUICKSTART.md + README.md + THIRD_PARTY_NOTICES.md + server/setup-xray-reality.sh + server/setup-merge-daemon.sh]; mt-merge-server ELFs {x86_64 1,849,496 B, aarch64 1,866,560 B} correct arch per file(1). Release notes hand-patched via API (release id 462230566): tether-blackhole narrative + self-heal mechanics + honest probe + UI PRs #6/#7/#8 + zip 2→9, tests 518/0. Verified copies archived at /home/z/my-project/download/v0.17.0-verify/ (zip + daemons + unzipped tree). Sandbox note: ANOTHER recycle hit before this segment (scripts/ dir reset to Nov-19 era — mt_env.sh and the Nov-28 analysis scripts lost; /tmp/my-project/tools SURVIVED; /tmp/mt-target build cache lost; the remote URL needed re-tokening for direct pushes)."
+    },
+    {
+      "src": "ledger:s25",
+      "dst": "project:multitunnel",
+      "rel": "part_of",
+      "evidence": "project ledger"
+    },
+    {
+      "src": "ledger:s26",
+      "dst": "project:multitunnel",
+      "rel": "part_of",
+      "evidence": "project ledger"
+    },
+    {
+      "src": "ledger:s26",
+      "dst": "release:v0.19.0",
+      "rel": "released_in",
+      "evidence": "2026-12-02T07:49Z | PR #15 MERGED as 8f51e58 (merge-commit convention; head f84249e, base 37bd2d0; branch carried 8 commits: R1-R5 generation-tagged carriers + honest picks + parked-frame recovery, the underflow-ACK fix, the close-path liveness chain (CLOSE retry → death-aware resend → liveness-aware CLOSE_GRACE_TIMEOUT), the stale-writer accounting fix 424c0d2, and the f84249e empty-commit CI retrigger). The run-159 event (this entry records what the empty commit papered over, transparently): run #159 (424c0d2) FAILED windows on `simultaneous_carrier_death_recovers_in_flight_data` at its 90 s outer deadline with every data assertion passing — the 424c0d2 code is byte-identical to the R1-R5 close path and run #160 (f84249e, EMPTY commit, same tree) passed windows 4/4 — the wedge is INTERMITTENT, not a 424c0d2 regression; the residual is NOT root-caused at merge time (documented below). Post-merge main runs: #161 (8f51e58) 4/4 GREEN; #162 (0f96e4f, ROADMAP doc commit) GREEN; #163 (1c03d27, doc-only) FAILED windows `domain_targets` at its 60 s deadline; #164 (1890c88, doc-only, code byte-identical to the green merge implementation) FAILED windows `carrier_death` at its 90 s deadline; #165 (e98e46c) GREEN; #166 (d951159) GREEN. v0.19.0 TAGGED on the merge commit 8f51e58 and RELEASED (2026-12-02T07:55:47Z, release id 465975030, release run #29 id 46836379164 SUCCESS; assets: multitunnel-v0.19.0-windows-x64.zip 6,725,236 B + mt-merge-server ELF x86_64 1,858,176 B + aarch64 1,866,536 B)."
+    },
     {
       "src": "ledger:s3",
       "dst": "project:multitunnel",
@@ -10343,6 +11912,30 @@
       "rel": "built_from",
       "evidence": "git tag v0.16.0"
     },
+    {
+      "src": "release:v0.17.0",
+      "dst": "commit:cae3f87",
+      "rel": "built_from",
+      "evidence": "git tag v0.17.0"
+    },
+    {
+      "src": "release:v0.18.0",
+      "dst": "commit:f12e013",
+      "rel": "built_from",
+      "evidence": "git tag v0.18.0"
+    },
+    {
+      "src": "release:v0.19.0",
+      "dst": "commit:8f51e58",
+      "rel": "built_from",
+      "evidence": "git tag v0.19.0"
+    },
+    {
+      "src": "release:v0.19.1",
+      "dst": "commit:334017e",
+      "rel": "built_from",
+      "evidence": "git tag v0.19.1"
+    },
     {
       "src": "release:v0.2.0",
       "dst": "commit:06881a6",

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

( PROJECT_MEMORY.md's own diff is elided here — the durable
  sections above are hand-maintained; see harness/memory/LEDGER.md
  for the full stage history. )
```


## Completion record - Execution 66 (2026-12-12): S26 closed, Foundation integrated

- Foundation PR #20 merged to main as merge commit
  003c9e4f47594687afeab51d7a0d07732cfa0d03; integrated tree
  9496c0e0a4c2901b2e7529d059377f9728740f55, identical to the accepted
  candidate tree (35e42d3). Ancestry of 7aed817 (AsyncWrite remediation)
  and 4009922 (transmission completion) preserved.
- Governance: solo-maintainer policy (D39) - required approving reviews 1->0,
  admins enforced, all other protections retained. Independent technical
  review remains the engineering gate.
- S26 is CLOSED. S29 remains CLOSED. Execution 55's original 17-byte
  experiment remains on record as invalid proof (protocol-listener fixture,
  no responding target); it was superseded by the real-target controls.
- v0.20.0 preparation (version bump + this closure) rides
  release/prepare-v0.20.0; no tag or GitHub release was published in E66
  (RELEASE_AUTHORIZATION remained NO).
