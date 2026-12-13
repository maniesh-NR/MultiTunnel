# DECISIONS — immutable once written; append new ones at the end

## D1 — Rust instead of Go (user directive, 2026-11-12)
The Go prototype is superseded. All production code is Rust. Design contracts
(mux off, loopback inbounds, ordering, fail-open) carry over unchanged.

## D2 — Cross-compilation via zig + cargo-zigbuild
No root in the sandbox (sudo needs a password) → apt gcc-mingw-w64 impossible.
Chosen: zig 0.17.x as linker driver via cargo-zigbuild, target
x86_64-pc-windows-gnu, toolchains rooted under /home/z/my-project/tools/.
CI (release.yml) builds MSVC natively on windows-latest for official
releases; local zigbuild is the sandbox fallback and cross-check.
REINSTALL RECIPE (used twice already — keep for next recycle):
  1. curl rustup-init from static.rust-lang.org (direct binary, NOT curl|sh),
     run with RUSTUP_HOME=/home/z/my-project/tools/rustup
     CARGO_HOME=/home/z/my-project/tools/cargo -y --profile minimal
     --default-toolchain stable --no-modify-path
  2. rustup target add x86_64-pc-windows-gnu
  3. zig tarball from ziglang.org/download/index.json (pick newest stable,
     key containing 'linux' and 'x86_64') → extract to tools/zig
  4. cargo install -q cargo-zigbuild
  5. write tools/env.sh exporting RUSTUP_HOME, CARGO_HOME, PATH(+zig)

## D3 — Single crate, two bin targets
One `multitunnel` crate: lib (all logic) + `multitunnel` (console) +
`multitunnel-tray` (GUI, windows_subsystem via cfg_attr).

## D4 — Tray via raw win32 (windows-sys), not the tray-icon crate
Dependency risk under cross-compile (tray-icon pulls the muda/menu stack) is
higher than ~200 lines of well-understood FFI (Shell_NotifyIconW + popup
menu). Feature-gated windows-sys only.

## D5 — Fail-open proxy policy
If the core dies and restarts are exhausted, the system proxy is RESTORED
(cleared) so normal browsing keeps working. True fail-close is out of scope
for v0.1 and documented as such.

## D6 — Consensus protocol
Two distinct-lens adversarial reviewers must both APPROVE before a stage
closes; BLOCK → fix → re-review, max 3 rounds, then recorded orchestrator
arbitration. Verdicts land in harness/memory/consensus/.

## D7 — GitHub-first resilience (updated after the first incident)
Sandbox snapshots can lag: the first VM reboot rolled back recent writes.
Therefore backups must PUSH as early as possible, not only at stage ends:
commit+push immediately after each implementer round and each review round.
Local commits remain the fallback when no credentials exist.

## D8 — JSON config schema is camelCase and stable
Matches the docs exactly. serde rename_all = "camelCase". Defaults prefill
the known VM IP (35.208.99.240); every credential comes from the server
script output.

## D9 — No secrets in the repo
config.json is gitignored; only config.example.json (empty credentials) is
committed. The GitHub token lives in upload/ (outside the repo), is read
one-shot by backup.sh, never printed, and push logs are scrubbed of it.

## D11 — All-in-One pivot (user directive, 2026-11-17)
v0.3 north star: one app, zero user-installed dependencies, v2rayN +
net-merge functions out of the box, Material You GUI, Rust core. The user
never manually installs an Xray core or net-merge: the engine is located,
verified, downloaded (or embedded at build time) by mt-platform; link
spreading moves in-process into mt-net. The managed Xray engine remains
the REALITY specialist until S7's native port (stock rustls cannot do the
REALITY ClientHello auth; a faithful port needs a custom TLS 1.3 stack —
tracked, not rushed).

## D12 — S6 execution: Mixture of Experts + strangler workspace (2026-11-17)
Stage S6 runs as parallel expert agents, one crate each (mt-links, mt-net,
mt-engine, mt-m3, mt-platform; then mt-app), contracts frozen in
harness/CONTRACTS-S6.md; the orchestrator owns the workspace root, wiring
and integration. The root package keeps v0.2 behavior green at EVERY
commit (branch protection requires green CI on main pushes) — new code
lands beside it in crates/, migration of root modules happens gradually.

## D13 — GUI: iced + mt-m3 Material You system (2026-11-17)
iced 0.13 (MIT, pure Rust, no system webview — keeps the zero-dependency
promise) with a hand-built Material Design 3 token system (mt-m3: dynamic
color from a seed, light/dark, type scale, shape, state layers). The
existing raw-win32 tray stays (D4) as the always-running companion; the
iced window app (mt-app) is the full v2rayN-class GUI. Prefer the
tiny-skia renderer for cross-compile robustness.

## D14 — Engine self-provisioning, never silent (2026-11-17)
Engine resolution order: $MULTITUNNEL_ENGINE → exe-dir/engine →
config-dir/engine (sha256-verified against SHA256SUMS; strict mode refuses
mismatch) → build-time embedded zip (MT_EMBED_ENGINE) → explicit
user-triggered download (GitHub latest, URL overridable). `locate()` never
downloads; only `ensure()` may, and the GUI/CLI surfaces it.

## D10 — vless:// importer is REALITY-only and strict (2026-11-17)
MultiTunnel generates exactly one protocol shape (xrayconf: VLESS/TCP/
REALITY/xtls-rprx-vision, chrome fp, spiderX /). `multitunnel import`
therefore accepts only links it can faithfully represent: security=reality,
type=tcp, flow absent or xtls-rprx-vision; uuid 8-4-4-4-12 hex; pbk exactly
43 unpadded base64url chars; sid empty or 1-16 hex. Unknown query params are
ignored (other clients append extras such as headerType, path, alpn,
allowInsecure). No percent-decoding of stored fields (uuid/host/port/sni/
pbk/sid never carry escapes; the remark fragment is display-only, not
stored). Error messages never echo uuid/pbk values (D9). config.json is
patched as RAW JSON — only the server block is replaced — so user-customized
ports/paths/behavior survive and relative paths are not re-rooted by a
resolve() round-trip. Writes go through write_private (fsutil atomic,
S5). Missing config → template first, then patch. (Feature built on a
stale-tree session and salvaged onto the frontier after the 7th rollback.)

## D15 — Bare launch = GUI; a GUI app never dies invisibly (2026-11-18)
User report on the v0.3.0 release: "multitunnel.exe does not show a GUI
when opened. There does not appear to be any launch activity." Root cause:
the no-args default was the `tray` command, which only printed a pointer to
the separate multitunnel-tray.exe and exited 1 — a console-subsystem
double-click flashes a console for a fraction of a second. The build was
never broken; the product's front door was. v0.3.1 rules:
1. Bare launch defaults to `gui` (`command_from`, regression-tested).
2. Windows console policy (`console_mode`): a console-subsystem GUI launch
   detaches its console via FreeConsole ONLY when the process is the sole
   console user (GetConsoleProcessList == 1 — Explorer double-click,
   autostart Run key, `start`); a terminal launch shares the console and
   keeps it. Call failures conservatively read as "shared" — never detach a
   console we might share. Side effect: the parked C-P2-10 autostart
   concern is largely resolved (autostarted console exe now opens the GUI
   with no lingering console).
3. Never-die-invisibly: GUI launch errors surface as a MessageBoxW when no
   shared console exists (`alert_error`), and a panic hook
   (`install_panic_dialog_hook`) shows panics the same way in flash-death
   processes. stderr remains the primary channel whenever a console
   survives the process.
4. `gui_args()`: the `gui` dispatch arm must accept an EMPTY argv tail —
   `&cmd_args[1..]` panicked on the bare launch (a hidden precondition the
   v0.3.0 `tray` default masked). Caught only by running the host binary
   bare: unit tests and `gui --smoke` never exercise empty-argv dispatch.
   LESSON: after changing a dispatch default, run the binary with no args
   on the host before shipping.

## D16 — Adapter bonding via per-adapter engines + Xray `sendThrough` (S8, 2026-11-18)
User report: "There is no menu to select the network adapters that are
being bonded for the vless connection." Root cause: the merge aggregator,
policies and probers existed, but `EngineLinkFactory` built exactly ONE
unbound engine — bonding had no adapter surface at all. S8 rules:
1. Enumeration lives in mt-platform (`adapters` module): Windows
   `GetAdaptersAddresses` FFI (windows-sys, AF_INET, loopback excluded,
   buffer-retry, 16 MiB cap, fail-open to an empty vec); non-Windows is a
   pure-std /proc+/sys dev path (IPv4 attribution documented-limited).
   `NetAdapter.id` = the stable machine id (Windows ANSI AdapterName GUID
   / Linux ifname) — settings persist IDS, never display names.
2. Binding model: ONE `ManagedEngine` per selected adapter, its Xray config
   carrying `"sendThrough": <adapter IPv4>` (top-level outbound field;
   Windows source-address binding selects the egress interface). Engine
   tags embed the adapter name (`"profile [Wi-Fi]"`, deduplicated) so
   config/log files never collide; each engine keeps its own ephemeral
   loopback SOCKS port. Mux stays OFF — the aggregator spreads individual
   TCP connections across the per-adapter links (net-merge model).
3. Selection is id-validated (`set_bonded_adapters` rejects unknown ids),
   persisted in `settings.json` (`SettingsView.bonded_adapters`,
   `#[serde(default)]` so v0.3 files load), and applied on the NEXT
   connect; a live session is restarted immediately on Apply. Unknown ids
   or IPv4-less adapters at connect time are SKIPPED with a warning
   (fail-open — an unplugged USB modem must not black-hole the tunnel).
4. `set_settings` never writes `bonded_adapters` (the Adapters screen owns
   that field; a stale GUI settings copy must not clobber a fresh
   selection).
5. Empty selection = v0.3 behavior (single unbound link, OS routing table
   decides). GUI: new "Adapters" screen (checkbox rows + IPv4/up chips,
   Apply/Revert/Refresh — the Routing-editor draft idiom); CLI:
   `multitunnel adapters` prints the same view for headless diagnosis.
## D17 — Stream bonding protocol (S9, 2026-11-18): mt-bond framing over N REALITY carriers
User want: one logical connection, bytes split across the bonded adapters,
re-merged at the server; reverse symmetric. Design:
1. TRANSPORT: each adapter keeps its per-adapter engine (D16); a CARRIER is
   one long-lived connection dialed through one engine whose VLESS target is
   `127.0.0.1:<merge_port>` ON THE SERVER — server Xray (freedom) pipes it to
   the `mt-merge-server` daemon. REALITY/vision unchanged per carrier.
2. FRAMING: fixed 24-byte little-endian header (magic 0x4D54, version 1,
   kind, bond_id u32, session u32, seq u64, len u32) + payload; kinds
   HELLO/OPEN/DATA/CLOSE/ACK/PING/PONG; DATA ≤ 16 KiB. Carriers are plain
   byte streams — framing is end-to-end between client bond engine and the
   daemon, invisible to Xray.
3. RELIABILITY: per-session cumulative ACKs; sender keeps unacked frames;
   carrier death (write err / EOF / pong timeout) replays unacked frames on
   live carriers; receiver reorders (drop dupes, buffer gaps, stall-close at
   10 s). Backpressure is TCP-native: bounded demux channels → reader blocks
   → carrier socket buffers fill → sender stalls (no windowing protocol).
4. SCHEDULING: round-robin across live carriers (predictable even split —
   exactly what the user asked); per-carrier PING RTT EWMA powers health +
   the Status rows; weighted scheduling is future work.
5. FALLBACK: `bond_mode=stream` with <2 usable carriers → per-connection
   mode + LogLine (never black-hole).
6. DAEMON: loopback-only (127.0.0.1) — authentication is REALITY+UUID at
   the Xray edge; no extra secret in v0.5, documented.

## D18 — Exit probe: plain HTTP inside the tunnel (S9, 2026-11-18)
`exit_probe()` rides the LIVE session: SOCKS CONNECT (through the local
listener) to `ip-api.com:80` + hand-rolled HTTP/1.1 GET, parse
{query,country,city,isp,as}. Plain HTTP is deliberate: the client→server leg
is REALITY-encrypted, and the last hop carries only the echo payload — no
TLS stack enters the tree (zero-dep rule). The Status card compares the
measured exit against the profile endpoint and calls out mismatches (the
GCP-VM-VPN-egress case: exit ISP ≠ Google → server-side egress explanation,
NOT a hidden MultiTunnel hop).

## D19 — Status tab becomes a live dashboard (S9, 2026-11-18)
1. Bandwidth graph = iced canvas, 120 s ring of (up_bps, down_bps) 1 s
   samples from ProxyEvent::Tick; Fill-sized (grows with the window, Task
   Manager style); auto-scaled axes; theme-aware; down=primary, up=tertiary.
2. Server picker = pick_list over profile tags; changing it while connected
   = set_active + automatic reconnect.
3. Status screen leaves the global scrollable (fixed state card + graph
   Fill + links scrollable) so the graph can scale with the window.

## D20 — v0.5.1: visibility fixes driven by the first real two-adapter run (S9.1, 2026-11-18)

User report on v0.5.0 with Ethernet+Wi-Fi ticked: (1) all traffic rode
Ethernet only; (2) the Status graph never appeared; (3) wanted one
combined color-coded graph + per-interface graphs under an arrow.

1. GRAPH COORDINATES: iced 0.13's Canvas draws through
   `renderer.with_translation(bounds.x, bounds.y)` — a Program's frame is
   in LOCAL space. v0.5.0's RateGraph computed every point from
   `bounds.x/y`, double-offsetting the plot outside the card (invisible,
   "graph does not load"). Fix: draw into `Rectangle::new(ORIGIN,
   bounds.size())`; regression test pins points inside the local rect for
   a realistically-offset widget rect. Unit tests never caught it because
   they used origin bounds. LESSON: a canvas program's helpers should
   never see widget-space coordinates at all.
2. MERGE POLICY DEFAULT: v0.5.0 shipped `merge_policy = "failover"`, and
   Failover always picks the FIRST healthy link — with Ethernet enumerated
   first, Wi-Fi stayed idle until Ethernet died. Users read that as broken
   bonding (it is failover semantics). v0.5.1: default round-robin
   (connections alternate), unknown-string fallback also round-robin, and
   a `settings_version` field (default 0 = v0.5.0 file) migrates the STOCK
   failover value to round-robin on load (best-effort persist). An
   explicit failover on a version>=1 file is respected verbatim — the
   migration is once, ever.
3. CARRIER VISIBILITY: ensure_carriers now returns a CarrierReport
   {live, lines} — one human line per link ("live" / "down (reason)") —
   and connect_flow emits them as ServiceEvent::LogLine so the GUI log
   shows per-carrier verdicts; <all-live emits a WARN with the share
   semantics. Skipped bonded adapters (absent / no IPv4 at connect) also
   LogLine (were tracing-only). Dead carriers were INVISIBLE in v0.5.0 —
   the exact conditions that produced "only Ethernet".
4. PER-INTERFACE GRAPHS: the Adapters tab rows get an arrow (▸/▾ text
   button — no icon font in a zero-dep build) expanding a mini RateGraph
   (110 px fixed, same two color-coded series as the combined graph; the
   legend lives only on the Status graph). Data: the GUI samples each
   StatusSnapshot (1 s) — links/carriers report CUMULATIVE wire bytes
   under engine tags `"<profile> [<adapter>]"`; `link_matches_adapter`
   matches the bracketed adapter name (rsplit on " [", accepts the `#n`
   dedup suffix, unbound links match nothing), deltas become bytes/s
   samples per adapter id (saturating on counter resets, vanished links
   dropped from the delta base, zero samples appended to unbonded rows —
   a flat line is the honest "this NIC carries nothing" signal).
   Combined graph gained an in-canvas legend (color swatch + down/up).

## D21 — S10: rendering fixes as vendored iced patches + exclusions import

User report: graphs occasionally out of frame / not loading; exclusions
import like v2rayN; better-than-round-robin scheduling; "Check exit IP"
panics on a non-total comparator.

1. VENDORED ICED PATCHES over an iced upgrade: iced_graphics and
   iced_tiny_skia are at their TERMINAL 0.13.0 releases (no 0.13.x patch
   line exists), and 0.14/1.0 is a breaking migration. The three defects
   (local-vs-absolute clip space in damage + render mask; INFINITY marker
   bounds on canvas text → NaN damage; non-total sort comparator) are
   fixed as minimal vendored patches under vendor/ with
   [patch.crates-io], inline comments, per-patch READMEs and regression
   tests inside the vendored crates (`cargo test -p iced_graphics -p
   iced_tiny_skia`). LESSON: before upgrading iced wholesale, diff the
   canvas/damage paths — these fixes must be re-based or dropped
   deliberately when the dependency moves.
2. CANVAS TEXT BOUNDS are now MEASURED (one no-wrap cosmic-text layout
   per label per frame, ~µs) instead of INFINITY markers. The anchor
   stays the alignment position and the size is the measured line — both
   consumers (visible_bounds for damage, draw_cached for rendering)
   apply the same alignment arithmetic to the same rectangle. A first
   attempt that reused the frame clip as conservative bounds BROKE the
   draw anchor (draw_cached re-anchors via `..bounds`), pushing the
   right-aligned rate label to the window edge — caught by the Xvfb rig
   and fixed by measuring instead.
3. EXCLUSIONS SEMANTICS: every plain-list entry imports as action
   `direct`; v2rayN JSON keeps its own outbound tags where they map
   (direct/freedom, proxy, block/blackhole). `full:` domains WIDEN to
   domainSuffix (no exact matcher exists; widening is the safe direction
   for a bypass list) — documented in the UI hint, README and parser
   docs. geosite:/geoip:/regexp: skip with per-entry reasons (zero-dep
   build carries no geo databases). Imports join the GUI DRAFT (Apply
   activates); the CLI variant (`routing import`) persists immediately —
   power users read diffs, GUI users get an undo.
4. GUI/backend vocabulary unified on the REAL service's camelCase rule
   kinds ("domainSuffix"/"domainKeyword"/"ipCidr"/"any") — the kebab-case
   pick-list had made every real-backend save fail and loaded rules
   render blank kinds since v0.5.0 (invisible in smoke tests because
   MockService is permissive). Same class of bug: hyphenated merge-policy
   names now parse; "lowest-latency" had silently meant round-robin.
5. SCHEDULING: no new policy — lowest-latency (EWMA) already existed in
   mt-net; the work was making it reachable and explaining the trade.
   "Both connections at once" = stream bonding (needs mt-merge-server on
   the VM, D17/D18); the Advanced card now says exactly that.

## D23 — S11: even byte spreading (Balanced) + adapter priority order (Priority), v0.7.0

User report: with 3+ bonded adapters, one carries most traffic, the
second less, the third rarely any. Root cause: round-robin evens
CONNECTION COUNT, not BYTES — a single fat flow dominates its adapter.
(D22 was the S10.1 HiDPI fix — recorded in the ledger, no separate
section here.)

1. BALANCED (new stock default) is load-aware spreading: each new
   connection goes to the link with the least live pressure
   (`rate_bps + active_conns × 128 KiB/s`). The per-connection reserve
   exists specifically so a burst of connections inside one 1 s counter
   tick spreads instead of stacking on the one link whose byte counters
   have not ticked yet. Ties rotate via the shared cursor, so an idle
   table degrades to exactly round-robin. Settings migration v2 moves
   the stock round-robin to balanced ONCE (D20 precedent: a version<2
   file carrying the stock value is indistinguishable from an explicit
   choice; an explicit re-choice persists).
2. SATURATION IS A PLATEAU, NOT A LEVEL. The learned capacity rises to
   meet any new rate, so "rate ≈ capacity" is true during a ramp too —
   a naive threshold would mark a link saturated on its first fat flow.
   Priority therefore requires the capacity to have STOPPED rising
   (≥2%/tick resets the streak; the rate EWMA damps jitter below that)
   for 3+ ticks AND rate ≥ 0.85×capacity AND capacity ≥ 256 KiB/s.
   Consequences: a still-climbing link is never saturated (priority
   keeps feeding #1 while it ramps); a pinned link saturates within
   seconds of plateauing; when demand drops below the band the link
   un-saturates immediately (priority returns traffic to #1 long before
   the capacity decays).
3. PRIORITY ORDER = the bonded_adapters LIST ORDER (ids persisted in
   order since S8; links and stream carriers are built in that order,
   so link index IS priority). No new settings field — the Adapters tab
   became the ordering UI: selected rows render first with #n chips and
   ↑/↓ buttons; ticking an adapter appends at the END (lowest priority).
   All-saturated fallback = least relative load (unknown capacity ranks
   as most-headroom).
4. STREAM MODE uses WRITER-QUEUE BACKPRESSURE as the saturation signal
   (no capacity estimation needed — TCP already measured it): carriers
   track queued bytes (send_bytes +, writer_task −); Balanced picks the
   least-queued carrier (capacity-proportional: fast NICs drain quicker
   and take more frames), Priority fills carriers in order until one
   exceeds 512 KiB queued (≈8 max frames — healthy carriers hover near
   zero, bottlenecked ones grow without bound). The daemon keeps
   round-robin; priority is a client-side concern.
5. HONESTY about what per-connection Balanced can do: it places NEW
   connections; an already-running fat flow stays on its adapter. Byte
   evenness at the FLOW level is stream mode's job (per-connection
   balanced + stream balanced now compose).

## D24 — S13: Status tab = one connection frame + one page scrollable (2026-11-19)

User report (v0.7.0): the Status scrollbars only scrolled the adapter
list, so long adapter lists were effectively unusable; wide dead
horizontal gap between the connect switch and the server dropdown; the
combined graph should use that free space.

1. STRUCTURE: ONE fixed connection frame at the top — tunnel state
   text, the connect toggler and the server pick_list STACKED in a
   fixed-width left column (STATUS_FRAME_LEFT_WIDTH 296) — and the
   combined bandwidth graph in a fixed-height panel (STATUS_GRAPH_HEIGHT
   240, D22's stable-container rule intact) that Fill-scales into ALL
   remaining frame width. Below the frame: ONE page scrollable owning
   everything (exit card + the Links/Adapters card). The wheel therefore
   scrolls the whole page; the frame never moves.
2. WHY the graph may Fill WIDTH inside the frame but keep FIXED height:
   nothing that can grow lives in the frame any more (the exit-probe
   result, links and adapter rows all scroll below) — the D22 reflow
   triggers are gone by construction.
3. MOCK FIDELITY: seed_adapters now carries EIGHT adapters (the 3-NIC
   bond + Bluetooth, vEthernet (WSL), Tailscale, Loopback, VirtualBox —
   a realistic Windows enumeration); only the 3 wired ones are bonded.
   This is what exposed the stale test idiom: the toggle test's apply
   step used to send ALL row ids to set_bonded_adapters (the real
   AdaptersApply filters to selected rows; the all-bonded 3-seed made
   the two indistinguishable). Test now mirrors production.
4. RIG PROOF (pixel-verified): frame anchors byte-stable across scrolls
   at sf=1.0 AND sf=1.5; all 8 adapter rows render in priority order and
   the last row is visible at max scroll; per-adapter expansion, the
   exit-probe verdict card and the resize round-trip all still work;
   0 panics.

## D25 — S15: in-app tray + Chromium-style title bar + the user's logo (2026-11-20)

User asks (task E UI half): use the attached image as the logo; title bar
blends with the window like Chromium; toggleable close-to-tray; a
persistent tray icon while the app is open or minimized; Quick Settings
on tray right-click.

1. LOGO PIPELINE (assets, all runtime — no exe resource embedding):
   `scripts/make_logo_assets.py` (stdlib-only; deterministic) decodes the
   user's PNG (zlib + unfilter, no image crate) and emits:
   `assets/logo.png` (verbatim source, ~197 KB), `assets/logo_24.rgba`
   (titlebar emblem, 24x24), `assets/logo_64.rgba` (window icon 64x64 —
   iced `window::Settings::icon` via `Icon::from_rgba`), and regenerates
   `assets/icon.ico` (BMP-format entries 16/32/48 = emblem crop, 256 =
   full lockup — small sizes use the emblem so the mark stays legible;
   the legacy `src/tray.rs` ICO parser and the new mt-app tray both
   consume it). The window/taskbar icon is set at RUNTIME (Settings::icon
   + WM_SETICON) — Explorer's .exe file icon stays default (a resource
   object would need windres/llvm-rc, neither cross-compiles in the
   sandbox; D4-style hand-rolled COFF .rsrc deferred until asked).
2. TITLE BAR: `decorations: false` + an in-app strip ABOVE the nav rail
   (emblem + "MultiTunnel" + drag area + – □ × buttons) on the SAME
   surface color as the page (the Chromium blend). Drag = `window::drag`
   on press; double-click-to-maximize = time-based (450 ms) second-press
   detect (mouse_area has no double-click in iced 0.13.4); maximize glyph
   state via `window::get_maximized`; min/max/close via window Tasks.
3. CLOSE-TO-TRAY: `exit_on_close_request: false` ALWAYS (the app owns
   both paths); `close_to_tray: bool` settings field (serde default
   false — version-free migration, D8/D20 precedent). CloseRequested
   with close_to_tray: Windows + tray alive → hide via
   `window::run_with_handle` (HWND → ShowWindow SW_HIDE); non-Windows →
   minimize + log line (honest fallback; a hidden window with NO tray on
   Linux would be unreachable). Without close_to_tray → `window::close`.
   iced 0.13 has NO hide Action — RunWithHandle is the escape hatch (no
   vendored patch needed).
4. IN-APP TRAY (mt-app/src/tray.rs, cfg(windows), raw Win32 per D4 —
   the S3 patterns reused: hidden top-level STATIC window subclassed via
   GWLP_WNDPROC (NOT message-only — TaskbarCreated must reach it),
   Shell_NotifyIconW, TrackPopupMenuEx with TPM_RETURNCMD +
   SetForegroundWindow, icon from the embedded ICO, TaskbarCreated
   re-add): dedicated thread + 50 ms WM_TIMER command poll; commands
   (tooltip/model/shutdown) via std mpsc IN, events via tokio mpsc OUT
   (bridged into iced by the existing EVENTS_SUB_ID-style stream
   subscription). Left click = open window; right click = menu; the
   tray spawns in App::init (both mock and real backends — run_app is
   shared with `multitunnel gui`), tears down (NIM_DELETE + bounded
   join) on every real exit path. Non-Windows: stub (None) — the Linux
   GUI keeps working, covered by the rig; the win32 half is covered by
   windows clippy + zigbuild + the S3-proven FFI shapes.
5. QUICK SETTINGS MENU = the tray right-click menu, built FRESH from a
   pure, host-tested model (menu_model: Vec of items with id/label/
   checked/disabled + submenu): Connect/Disconnect (state-reflecting),
   Server → radio list of profiles, Open MultiTunnel, Exit. Selections
   ride TrayEvent → existing Message paths (ConnectToggle/SetActive) —
   no new service calls. Tooltip: "MultiTunnel — <state> [<profile>]",
   refreshed on tick only when changed.

## D28 — S18: tray tooltip/icon rework, color wheel + theme modes, literature-driven scheduler refinements (2026-11-21)

User asks: (1) tray hover = name+version / total volume / current speeds,
three lines; (2) tray+taskbar icons with CLEAR backgrounds and a larger
mark; (3) a color wheel in Settings for custom accent colors; (4) system /
light / dark mode selection; (5) explore bonding performance from
prominent scientific papers; (6) explore UI improvements from comparable
apps' changelogs.

1. TOOLTIP = 3 lines with CRLF separators (the Win32 tooltip control
   breaks lines on \r\n — the SpeedFan/qBittorrent multi-line tray
   precedent): line 1 `MultiTunnel v<CARGO_PKG_VERSION>`, line 2
   `Total ↓x ↑y`, line 3 `↓x/s ↑y/s` (the S16 single-line form is gone;
   not-connected states are 2 lines: name+version / state word). Worst
   case ≈70 UTF-16 units — safely inside the 128-unit NIF_TIP budget,
   pinned by tests.
2. ICON ASSETS (make_logo_assets.py): all RUNTIME icons — icon.ico
   (16/32/48 emblem + 256 lockup), icon_mono.ico, logo_64.rgba (the
   window/taskbar icon) and logo_24.rgba (titlebar emblem) — now share
   ONE treatment: flood-fill keyed-out TRANSPARENT background,
   `contrast_boost` (hue-preserving luminance remap onto [56,240],
   percentile-normalized like desaturate but per-channel scaled so hue
   and chroma survive) and a tighter margin (0.08 → 0.04, the glyph
   fills ~8% more of the tile). Rationale: the old connected icon was a
   nearly-white opaque tile (92% of pixels >200 luminance —
   indistinguishable from a blank square); the emblem itself carries
   dark strokes (16% below 110), which the boost deepens for light
   taskbars while the pastel body still pops on dark ones. Verified by
   pixel stats (33% opaque, corners alpha 0, dark-stroke bands) and the
   rig (titlebar emblem lum spread 114 on light / 212 on dark).
3. COLOR WHEEL = precomputed 256×256 HSV disc asset
   (make_color_wheel.py; hue = clockwise angle from 12 o'clock,
   saturation = radius, V=1) shown at 176 logical px via
   image::Handle; hit-testing + marker placement are the INVERSE pair
   `wheel_seed_at`/`wheel_marker_position` in theme.rs (unit-tested
   roundtrip, cardinal hues pinned). Interaction: mouse_area
   on_press/on_move(Point)/on_release; press picks the color under the
   cursor (the move that got the cursor there recorded the position),
   drag re-derives the theme LIVE (no disk I/O), release persists via
   the shared save_settings path; a global left-release listener
   (listen_with, same subscription as the S16 cursor tracking) ends a
   drag released OUTSIDE the wheel. The marker is a canvas overlay
   (seed disc + white halo + on-surface ring). Presets + numeric seed
   field stay.
4. THEME MODES = `SettingsView::theme_mode: String` ("system"|"light"|
   "dark", serde default "") + `dark_mode: bool` KEPT as the
   forward-compat shadow (written at the effective state on every save,
   so a v0.11 binary reading a v0.12 file still lands on the appearance
   the user sees; an absent theme_mode parses from the legacy bool —
   D8 version-free migration, pinned by tests). System resolution:
   `MT_THEME_SYSTEM_DARK` env override (the rig seam) → Windows
   AppsUseLightTheme registry (windows-sys Win32_System_Registry — same
   crate, one feature) → gsettings color-scheme → GTK3 settings.ini →
   GTK_THEME suffix → light. Re-polled every 5 ticks while in System
   mode (a flip logs + re-themes live). The Settings UI replaces the
   dark toggler with System/Light/Dark segmented buttons (selected =
   filled) + a caption showing what System currently resolves to.
5. SCHEDULER (papers → code, docs/research/2026-11-21-bonding-
   performance-survey.md): (a) BLEST (Ferlin et al., IFIP Networking
   2016) — among carriers TIED at the min relative-load score, one
   whose queue drains slower than 250 ms at its reported rate is
   skipped (HoL avoidance at the merge daemon's reorder buffer). The
   guard ONLY narrows the tied set: the score leader always stays
   eligible, because queue depth alone is not a saturation signal (the
   S14 lesson — the deep-queue-but-headroom carrier in the S14 test
   must keep winning; a naive BLEST filter would have regressed it and
   DID fail its first test run). (b) ECF (Lim et al. 2017) —
   LowestLatency with delivery reports = earliest completion
   (rtt + 1000·queued/deliver): a 20 ms carrier with a 500 ms backlog
   loses to an empty 60 ms one; without reports the S11 sampled-RTT
   behavior stands. Roadmap (redundant mode, FEC parity, reinjection,
   wVegas-style delay signal) documented with mechanisms in the survey.
6. UI SURVEY (docs/research/2026-11-21-ui-changelog-survey.md): Clash
   Verge Rev / v2rayN / FlClash / Hiddify / Speedify changelogs mapped
   to shipped vs proposed (next: per-link live status badges, exit-IP
   auto-refresh, empty states).

## D29 — S21: P0 reconnect fix — tracked force-close at drain end + bind retry (2026-11-24)

User report: "The connection works for some time, but it stops working
when a second connection is added. The application must be restart for it
to work again."

1. ROOT CAUSE (H1): connection tasks spawned per accepted proxy
   connection were UNTRACKED; a shutdown drained for 3 s and returned
   WITH LIVE CONNECTIONS. Each lingering socket pins the listener port's
   local endpoint; the next connect re-binds 10808/10809. Linux tolerates
   a listen re-bind over non-listening sockets (proven with a standalone
   std probe — scripts/rebind_probe.rs); WINDOWS does NOT
   (WSAEADDRINUSE), so every picker switch after a busy session landed
   Failed and only process death (RST) freed the ports. Reproduced
   first: the regression test fails pre-fix (EOF never arrives) and
   passes post-fix (bug-first contract).
2. FIX: track every connection task's AbortHandle in `Shared.conns`
   (pruned at 4096 pushes; aborting finished tasks is a no-op), and at
   the END of the drain grace FORCE-CLOSE whatever wait_idle could not
   reap. Listeners re-bind after a `bind_with_retry` (5 s budget / 250 ms
   interval; BIND_WAIT 2→8 s) absorbing the kernel teardown race.
3. PUMP DETACHMENT: `tunnel` spawns two pump tasks; aborting the outer
   connection task merely DROPS their JoinHandles (detach), leaving the
   socket halves open — the EOF assertion caught it. `AbortPumpsOnDrop`
   aborts the pumps whenever the tunnel future dies (normal completion
   too: no-op).
4. H2 (same report family): engine config/log filenames keyed by tag
   alone collided across profiles sharing a `#fragment` — a temp
   probe/speed-test engine REWROTE the live engine's config and its next
   respawn dialed the wrong server into DEGRADED while the GUI showed
   Connected. `engine_file_stem` appends a deterministic FNV-1a hash of
   the full endpoint identity (same profile → same file across
   reconnects; different profiles → different files). Wire files gain a
   hash suffix; only mt-engine's lifecycle-test helper had to follow.
5. H3: profiles.json load→mutate→save cycles are now serialized by
   `Core::store_mtx` (GUI iced tasks run concurrently; the CLI can race
   the GUI; shared per-PID temp name collided on Windows).

## D30 — S21: QoS fair share by destination + live toggle; merged Status panel (2026-11-24)

User asks (verbatim): "Include a QoS toggle that can be turned on to
prevent a single application from dominating all the bandwidth." / "Have
the 'check exit ip' and 'speed test' in the same UI block, as there is a
lot of blank space in their individual blocks."

1. GROUPING: local flows all originate from 127.0.0.1 ephemeral ports —
   per-PROCESS attribution is impossible at the proxy layer. Flows group
   by TARGET (`host:port`): one site/app = one group regardless of how
   many connections it opens (a download manager spreading over many
   servers counts as several groups — documented in the Settings copy).
2. SHAPING: the existing 1 s ticker measures aggregate up+down and
   refills per-group token buckets at `aggregate/groups` ONLY under real
   contention (≥2 active groups AND aggregate ≥ 2 MiB/s floor). Pumps
   acquire a `PUMP_BUF`-sized budget before each read (20 ms retry until
   the next refill). One group alone / idle tunnels are UNLIMITED — no
   throughput tax without contention.
3. LIVE TOGGLE: the scheduler is ALWAYS attached at connect (initialized
   from settings), so `set_settings` flips an AtomicBool — NO reconnect
   (unlike diagnostics/kill-switch, nothing in the data plane changes).
   Disabling unblocks waiters and clears the table (tested).
4. MERGED PANEL: exit-IP + speed-test share ONE Status card (shared
   header, both triggers side-by-side Fill-width, result rows stacked
   with label prefixes "exit"/"speed"); all messages/state unchanged
   (pure view merge inside the D24 page scrollable).
5. P1 PARITY (same batch): TCP_NODELAY on all four carrier legs; ACK
   coalescing (8 frames / 20 ms, CLOSE+PING flush, cumulative semantics
   unchanged); PONG echoes on the receiving carrier (RTT was
   cross-contaminated); send-path copies 5→3 per frame (single-pass
   encoder, wire-identity test); carrier writer batches ≤16 frames per
   write_vectored; quarantine last-resort fallback (a probe can no
   longer blackhole the only link); production prober uses the
   user-configured probe target.

## D31 — S26: the carrier-lifecycle race (generation-tagged carriers, honest picks, parked-frame recovery)

The PROJECT_MEMORY top backlog since S19, reproduced 8+ times on GitHub
runners as `carrier_death_mid_stream` / `echo_roundtrip_1mib` failing with
"bond send failed: no live bond carrier" while another carrier was healthy.
Root causes found by reproducing all of them deterministically pre-fix:

1. **False keepalive deaths (R1).** The sweeper's keepalive ping loop gated
   on `alive()` but sent via `send_bytes`, which demands `usable()` (alive
   AND verified). A respawned carrier is alive-but-unverified until its
   verify-pong returns; a sweep tick landing in that window
   death-reported the HEALTHY carrier, killing the fresh slot and
   forcing another dial cycle. Fix: the keepalive loop pings only
   USABLE carriers (an unverified carrier's verify ping is already the
   probe; PONG_TIMEOUT guards the rest).
2. **Torn picks (R2).** `pick_carrier` snapshot the usable set, picked a
   carrier, re-read the table, and returned None when the pick died in
   between — surfacing "no live bond carrier" to session writes while
   other carriers were healthy. Fix: a torn pick RE-SNAPSHOTS (bounded
   4×); None only when a fresh snapshot is genuinely empty.
3. **Stale death reports (R4, the storm).** A respawn REPLACES a slot's
   carrier; death reports from the replaced carrier's tasks carried
   only the slot index, so a report processed after the replacement
   flipped the FRESH occupant's alive flag — killing healthy
   replacements, each kill spawning another respawn and more stale
   reports (the runner character: slow I/O stretches report processing
   across replacement boundaries; a fast host never sees it). Fix:
   every carrier carries a monotonic GENERATION; reports and
   unacked-frame tags carry it; `carrier_died` ignores reports whose
   generation does not match the current occupant.
4. **Unrecoverable parked frames (R3).** A death with no usable carrier
   parked the session's unacked frames — and NOTHING replayed them once
   carriers returned; they could only end in the 10 s stall-close
   (both carriers dying mid-stream lost the whole in-flight window,
   0/524288 bytes, despite full recovery). Fix: the sweeper's per-tick
   stranded-frame pass replays every unacked frame whose tagged carrier
   (by generation) no longer occupies its slot usable; with no carrier
   it parks under a sentinel tag and retries each tick — a parked frame
   rides the first carrier that verifies after a respawn. The death
   handler delegates to the same generalized replay.

In-flight identity is now precise: a frame is in flight ONLY while its
tagged carrier object still occupies the slot AND is usable — slot
index alone could never say that across a replacement (a frame queued
into the dying carrier gen G is stranded the moment gen G+1 attaches,
even if the bytes were mid-write in G's writer).

Regression tests: pick-never-None concurrent-flip stress (R2 — fails
against the old pick), slow-pong daemon (R1 — pre-fix the slot never
re-verifies and dials explode), simultaneous both-carrier death with
in-flight data (R3+R4 — pre-fix 0/524288, post-fix full byte-for-byte
recovery).

## D32 — S26 follow-up: the underflow ACK, parked session writes, and the active close-flush window

CI run 46655844863 still failed `simultaneous_carrier_death_recovers_in_
flight_data` on Linux (24,576/524,288 bytes; earlier local runs 0 bytes)
AFTER the D31 fixes — the carrier lifecycle was honest, the BOOKKEEPING
was not. Root causes, reproduced with socket-boundary instrumentation
(writer/reader/replay/ACK traces on both endpoints):

1. **The underflow ACK (R5, the data-loss mechanism).** The cumulative
   ACK is "received in order through `expected() - 1`"; with nothing
   delivered yet, `0u64.saturating_sub(1)` yields 0 — a lie ("seq 0 was
   received"). The sender's ACK handler deletes seq 0 from its replay
   map although the receiver never saw it. The failure needs an
   out-of-order FIRST frame (seq > 0 while seq 0 is stranded in the
   blackout — exactly the recovery-test condition): the receiver then
   holds the ENTIRE stream at the seq-0 gap while the sender believes
   seq 0 acked; the gap is unrecoverable and the session ends in
   truncation (the 24 KiB CI variant is the same defect with a partially
   drained prefix). Evidence: the client received echo seqs 1..34 while
   its spurious `Ack seq=0` was the only ack removal in the server's
   flush window (`ACKR session=1 seq=0 34->33`). Fix: an empty reorder
   stream (`expected() == 0`) sends NO cumulative ACK — silence is the
   only honest cumulative ACK for "nothing received in order yet"; the
   coalescer never parks the underflow value. Regression test:
   `empty_reorder_stream_never_sends_a_spurious_ack` (deterministic:
   fake peer sends Data seq=1 with no seq 0, pings every sweep; the
   receiver must record ZERO Ack frames — against the bug it acks
   `(session 1, seq 0)` within one flush window).
2. **Session writes errored the session during a total blackout.**
   `send_tracked_slice` returned "no live bond carrier" when no carrier
   was usable; the daemon pump treats a send error as target EOF and
   `close_session(Eof, notify_peer)` tears the tunnel down — orphaning
   every unacked frame on BOTH ends (the peer destroys its unacked map
   on the CLOSE). A transient blackout must not kill the session that
   outlives it. Fix: with no usable carrier (or every pick stale) the
   frame is PARKED under the sentinel tag and `Ok` is returned — the
   replay map keeps ownership; the sweeper (and the close-flush window)
   retransmits it once any carrier verifies. A bond that never recovers
   is still bounded by the receiver's stall timeout and the bond idle-GC.
3. **The close-flush window waited on an impossible drain.**
   `close_session` removes the session from the map BEFORE spawning
   `flush_then_close`, so the sweeper's stranded-frame pass (and
   carrier_died's replay) can no longer reach that session's parked or
   stranded frames — the flush loop just timed out and sent
   `CLOSE(Eof)`, which the peer reads as a clean EOF: silent truncation
   of everything still unacked. Fix: `flush_then_close` runs the same
   stranded-frame replay on every 25 ms poll inside its window (the
   session's replay map stays fully usable via the Arc), so unacked
   frames are actively retransmitted until acked or the grace budget
   expires. CLOSE still never overtakes the retransmission it precedes.
4. **The CLOSE was fire-and-forget (the wedged-read liveness hole).**
   The final `let _ = schedule_bytes(close)` dropped the CLOSE when
   every carrier was momentarily unusable at flush end (a respawning
   bond on a slow runner). The peer that already received the full echo
   has NO reorder gap, so its stall sweeper never fires and its
   `read_to_end` waits for an EOF that never comes — the windows
   runner's 90 s outer-deadline wedge (CI run 46680065813; all data
   assertions passed there, the session just never ended), and again on
   ubuntu for `carrier_death_mid_stream` (run 46682340080 — same
   signature, a different test). Fix: the CLOSE is delivered with the
   in-flight rule inside the flush task — it is re-sent whenever the
   carrier it was queued on no longer occupies its slot usable (the
   receiver's close is idempotent, duplicates are harmless), watched for
   the same budget as the flush; respawn verification
   (PONG_TIMEOUT + the sweep) resolves inside it. A truly dead bond
   still ends by the receiver's stall timeout (gapped streams).
5. **Both close-path windows were hard-boxed at 3 s (the surviving
   wedge).** CI on the death-aware resend (20c59d6) turned windows GREEN
   but ubuntu wedged `simultaneous_carrier_death` at its outer 90 s
   deadline with the SAME all-data-assertions-pass signature (run
   46684953967). Root cause PROVEN with a deterministic gated-blackout
   test (`close_is_delivered_when_carrier_recovery_outlives_the_close_
   budget`): full round-trip, both carriers killed, respawns gated
   behind 4.5 s (> the whole old budget), shutdown INSIDE the blackout —
   pre-fix both the flush window and the CLOSE window expired with the
   CLOSE never queued (no EOF, peer hung to its 60 s outer deadline);
   with the fix the test passes in ~4.7 s. Fix: one liveness-aware
   `CLOSE_GRACE_TIMEOUT` (30 s — several full respawn + verify cycles)
   bounds BOTH the flush window and the CLOSE delivery window; a healthy
   close still proceeds immediately. `CLOSE_FLUSH_TIMEOUT` is retired.

## D33 — S26 stale-writer accounting: charge the batch to the carrier object that owns the queue (2026-12-01)

`writer_task()`'s post-batch accounting looked the carrier up by SLOT
INDEX (`carrier_of(idx)`) after each completed socket write. A respawn
REPLACES the slot's carrier (death → respawn → attach can all fit
inside one slow socket write), so a batch finishing after the
replacement `fetch_sub`'d the old queue's bytes from the REPLACEMENT's
zeroed `queued` counter (unsigned underflow of `pick_carrier`'s
backlog input — the scheduler then bypassed the healthy carrier) and
credited the old bytes to the new carrier's `bytes_up`. Fix (424c0d2):
`attach_carrier` clones the `Arc<Carrier>` into its own writer task, and
the accounting lands on the EXACT carrier object whose writer owns the
queue — a replaced slot's counters are never touched by its
predecessor's tasks. No other path changed. Regression:
`stale_writer_accounts_to_its_own_carrier_not_the_replacement` (unit,
`writer_accounting_tests`): the batch is queued on the old carrier, the
slot is replaced mid-write, and the old carrier's own `queued` draining
to zero is the sync point — against the slot-lookup code the deadline
assert fires (the batch was charged to the replacement) and the
replacement's counters are proven untouched.

## D34 — S26 closeout: closing sessions stay ACK-reachable through the flush; parked blackout writes are capped (2026-12-05)

The post-audit D.6/D.7 concerns, both CONFIRMED against d951159 and
fixed in PR #16 (merged cb5b880):

1. **Close-flush ACK liveness (D.6 — the residual CI-wedge root
   cause).** `close_session` removed the session from the session map
   BEFORE spawning `flush_then_close`, and the ACK handler routes
   through that map. A healthy close's tail ACKs are COALESCED (S21 P1:
   flushed by the peer's 1 s heartbeat), so they arrive AFTER the
   daemon pump observes the target EOF and removes the session — and
   are dropped. The flush then waited on an impossible drain and burned
   the ENTIRE `CLOSE_GRACE_TIMEOUT` (30 s) before sending the CLOSE.
   Every `write → shutdown → read_to_end` exchange took ~30 s on BOTH
   platforms (measured pre-fix: domain_targets/one_dead_link at
   exactly 30 s locally; green CI run #166 showed the same burns
   30.1 s/60.2 s on ubuntu — runs #163/#164 were this systematic burn
   plus runner load crossing the 60 s/90 s outer deadlines, NOT a
   platform flake). Fix: the session stays IN the session map through
   the flush window — ACKs and the sweeper's/`carrier_died`'s
   stranded-frame replay passes stay reachable for the closing session
   (a closing session is `closed()`, so inbound DATA still drops and
   the stall/backlog sweeps no-op on the swap guard) — and is REAPED at
   the END of the flush window, where a grace-expired `unacked` map is
   also CLEARED (those frames will never be retransmitted; the bytes
   are freed). The half-close variant keeps its session (it is still
   reading; the daemon's final CLOSE reaps it); the `notify_peer=false`
   paths remove immediately as before. A healthy close now drains on
   the peer's next heartbeat ACK (~1 s); the integration suite went
   90.9 s → 10.1 s local and 38–62 s → 7.7 s on the windows runner.
2. **Parked-frame cap (D.7).** Parking (S26's blackout write path)
   bypasses the bounded writer-channel backpressure — `WRITER_QUEUE`
   only throttles frames actually queued onto a carrier — so an app
   that keeps writing into a prolonged total blackout parked without
   bound (`tokio::io::copy` from a fast local source can buffer
   hundreds of MiB in seconds). `PARKED_FRAME_CAP` (1024 frames ≈
   16 MiB at `MAX_PAYLOAD` — the same budget as `REORDER_CAP` and
   `APP_BACKLOG_CAP` on the receiving side): the frame that would park
   the session's 1025th parked frame FAILS the session with a defined
   `CloseReason::Error` surfaced to the app's write AND read side (and
   `CLOSE(Error)` to the peer when a carrier returns) — a defined
   failure, never a silent discard. A healthy bond never parks (a park
   needs `pick_carrier() == None`), so a legitimate large transfer
   cannot trip it; frames parked below the cap keep their
   recover-on-respawn semantics.

Tests: `delayed_ack_after_close_still_drains_and_closes` (unit — the
tail ACK injected AFTER the close began must still drain the flush and
deliver the CLOSE ≤5 s; against the old removal the CLOSE only exists
at t+30 s), `parked_frame_cap_fails_the_session_instead_of_growing_
unbounded` (unit), `healthy_close_completes_well_inside_the_grace_
period` (integration — verified to FAIL against d951159 at the 25 s
outer deadline, passes ~2 s fixed). All six prior S26 regression tests
unchanged and green; wire format unchanged (behavior only).

Residual (explicit, unresolved): the rare ONE-TEST outer-deadline
wedges (simultaneous_death on #168, domain_targets on #169 — both
code-identical-green in sibling runs) survive: the systematic D.6 burn
is gone (the other ten tests finish ≤8 s in every run since), but a
rare stall remains — suspected ping/ACK-flush starvation under runner
load (a two-burn close ≈60 s matches the signatures); the integration
tests initialize no tracing subscriber, so CI logs carry no
observability. Follow-up: init tracing in the tests and correlate one
wedge. A stall-CLOSE dropped by a blackout outliving both grace
windows still leaves a no-gap peer's read hanging until its app gives
up (D32 item 4, unchanged).

## D35 - Execution 21: UI-10 hierarchy helpers, UI-25 keyboard limits, UI-12 help approach (2026-12-08)

1. UI-10: text roles are expressed ONLY through the `theme.rs` helpers
   (`screen_title`, `section_heading`, `card_heading`, `primary_text`,
   `secondary_text`, `metadata_text`, `small_metadata_text`, `warning_text`,
   `error_text`, `success_text`, `hint_text`). Each helper binds exactly one M3
   type-scale role and one M3 color role. Screens must not reintroduce inline
   `text(...).size(...).color(...)` pairs for these roles; component-internal
   labels (button/chip/table/graph text) keep their widget-level styles.
2. UI-25: iced 0.13 has no focus traversal, no focus-ring API and no
   accessibility tree. Full keyboard accessibility is NOT claimed. The app
   ships an Escape safety net (topmost overlay dismissal, one layer per press)
   because every dismiss affordance was mouse-only. Tab order, focus visibility
   and accessible names remain open until a framework upgrade (iced >= 0.14
   AccessKit) or an `advanced` custom-widget layer; the latter was evaluated
   and rejected for this execution (no focus manager even with `advanced`).
3. UI-12: approach C (existing public-API tooltip + visible inline captions)
   is the shipped decision. Enabling `advanced` (approach B) adds widget
   internals but no accessibility or focus benefit, so it stays OFF. Tooltip
   copy must state it is hover-only.
4. GUI verification contract addition: `mt-app --smoke` exercises model/update/
   view construction but NEVER the iced runtime, so layout panics (scroll-axis
   fill) are invisible to it. Every GUI-affecting change also needs a real
   launch smoke: start the binary, confirm the process stays alive with empty
   stderr, then terminate.
5. The empty-state crash (height Fill inside a page scrollable) is the
   precedent for rule 4: fixed by making `empty_state` content-sized
   (`Length::Shrink`); empty states live inside scrollables by design.6. Acceptance outcome (Execution 21): PASS after two audit rounds. Rule
   added: an iced 0.13 utton without on_press renders Status::Disabled,
   so non-interactive affordances (help icons) must be containers, and every
   help icon sits in a 
ow! beside the control it explains. Row-wrapping
   existing controls must be diffed for duplicates (the always-on-top switch
   was briefly rendered twice).
7. Foundation baseline: the Execution 22 commit, not `ea82c94`. `ea82c94`
   references `empty_states::*` without defining the module and does not build
   on its own; a stage is only "complete" once the tree builds and passes the
   full gate. Low-severity findings are deferred, not patched, when the fix adds
   a new failure mode (Escape auto-repeat: a key-release latch can stick).

### D35 follow-up — S29 fixture and acceptance (Executions 38–41)

- Use `mt-app --fixture no-adapters` with the standalone in-memory mock so
  capture setup does not touch physical adapters, real-service state or
  persistent user configuration. Show the dedicated Status card only for
  the fixture with a loaded disconnected snapshot, zero adapter rows and
  bonded IDs, and zero links. Production Status retains the earlier UI-07
  integration and normal connection controls.
- Require a real iced launch and capture the eight original Status/Settings
  states from one verified executable at both scales. Runtime diagnostics,
  decoded pixels and AI-assisted visual review are distinct forms of
  evidence. These screenshots are not reference-image regression tests or
  proof of button interaction or hardware reappearance. Record owner
  acceptance of the originals separately before closing S29.
- UI-25 is still one-overlay-per-Escape dismissal. iced 0.13 lacks focus
  traversal, a focus-ring API and an accessibility tree; the visual review
  does not establish full keyboard accessibility.

### D36 — S26 transport remediation: terminal handoff + session ownership (Execution 53, 2026-12-10)

Two adoption blockers from Execution 51, both resolved:

**Blocker A — failed handoff can advance ACK and leak backlog.**
Original `session_inbound` published OPEN/DATA, then released the reorder guard,
then computed the cumulative ACK from `expected - 1`. Failed sends were ignored,
backlog charged before enqueue, and the failed batch could ACK frames the pump
never received. Correction (Execution 52):
- `handoff_failed` flag set under the reorder guard on decode error or send
  failure.
- `closed` claimed atomically under the guard; async `finish_close(Error, true)`
  executes after guard release.
- DATA backlog reserved (`fetch_add`) before `send`; on `Err` the exact bytes
  are `fetch_sub` rolled back; successful prefix preserved.
- Failed batch stops the drain loop; `expected` advanced for the whole batch
  but session irrevocably marked `closed` before another reader can ACK that
  frontier.
- Three wire regressions observe peer `CLOSE(Error)` + `PONG` with no ACK
  covering the failed sequence.

**Blocker B — cleanup could act on a replacement session.**
Pump retained numeric ID + receiver; after await, looked up current session by
ID. If ID was reused, cleanup could close the replacement. Correction:
- `SessionRegistry` with `active` and `pending_close` maps under one mutex.
- `owns(map, &Arc<Session>)` via `Arc::ptr_eq` on the current map entry.
- Pump retains original `Arc<Session>` before awaiting; `remove_active`
  returns `true` only if the map entry still points to that instance.
- `flush_then_close` checks ownership before queuing terminal CLOSE.
- Allocator exhaustion: `next_session_id.try_update` returns `Err` at zero;
  `open_local_session` surfaces "session IDs exhausted; a fresh bond is
  required". No tombstone registry needed.
- Upstream pump calls `account_read(bytes.len())` on each DATA dequeue.

12 focused regressions (7 original ordering + 3 handoff wire + 1 stale cleanup
+ 1 stale writer). Mutation protection: `PUBLISH_LOCK_HELD` assertion catches
publication-outside-lock regression. Windows 600/600, WSL 633/633, mt-bond
integration 11/11 both platforms. S26 follow-up remains OPEN pending hosted CI;
S29 CLOSED.

## D36 — S26 half-close truncation: defer application-visible EOF until downstream pump completes (Execution 56, 2026-12-11)

Execution 55 discovered a deterministic half-close truncation defect: the
CLOSE frame handler (endpoint.rs:1112-1133) sent local EOF to the client
before the downstream pump completed, silently truncating server response
data. Regression test `final_data_eof_ordering_is_preserved` (4 KiB payload)
exposed 0/4096 bytes received vs 4096 expected.

**Root cause:** The half-close branch of the CLOSE handler executed
`s.inbound_tx.send(Inbound::Eof(CloseReason::Eof))` immediately upon
receiving the client's CLOSE(Eof), before the downstream pump (target reads
→ DATA frames) could finish sending the server's response. The client's
BondStream received clean EOF and `read_to_end` returned 0 bytes.

**Correction:**
- `Session.half_close_notify: Notify` added to signal the session pump
  that the peer half-closed.
- CLOSE handler half-close branch: `s.half_close_notify.notify_one()`
  instead of sending local EOF; the session pump shuts down its target
  write side, waits for the downstream pump to complete, then calls
  `close_session(Eof, true)` to send the FINAL CLOSE frame.
- Upstream pump watches `half_close_notify`, drains any pending DATA from
  the channel, yields 10 ms (`tokio::time::sleep(10 ms)`) to allow the
  target task to read the data, then shuts down `target_write` and returns
  `CloseReason::Eof`.
- The session pump's `tokio::select!` waits for both pumps; when upstream
  returns Eof, it waits for downstream to finish, then calls
  `close_session(Eof, true)` which sends the final CLOSE frame to the
  client. The client receives clean EOF only after the complete response.

**Regression test:** `final_data_eof_ordering_is_preserved` (4 KiB payload,
same as healthy_close) exercises the exact production half-close path.
Three forced-schedule invocations pass deterministically.

**Files changed:**
- `endpoint.rs`: +20/-2 (Session.half_close_notify, CLOSE handler defers EOF)
- `daemon.rs`: +87/-6 (upstream pump watches Notify, drains channel, yields)
- `integration.rs`: +73 (deterministic regression test, 4 KiB payload)

All 11 existing integration tests + new regression + 12 S26 focused regressions pass.
Windows and WSL workspace tests pass; fmt/clippy/release clean.

S26 follow-up remains OPEN pending exact-candidate hosted CI; S29 CLOSED.

## D37 - S26/Execution 58: transmission completion is the confirmed cumulative frontier, not replay-map emptiness (2026-12-11)

**Problem.** `flush_then_close` decided that the final boundary was delivered
by observing an empty replay map. `replay_stranded` removes a frame from that
map while retransmitting it, so a concurrent flush could observe the transient
emptiness and send a clean `CLOSE(Eof)` for a tail the peer never confirmed.
Grace expiry forwarded the original reason, so a truncated transfer also ended
in a clean EOF; ACKs retired map entries without a monotonic authoritative
frontier. Independent review then found two end-to-end gaps: a truncated
HALF-close left the peer reaping silently (no local terminal event, so the app
read could hang), and the daemon turned the forward side's truncation into a
clean FIN at the target.

**Decision.** The completion obligation is the SEQUENCE BOUNDARY:
- `Session.acked_seq` is an exclusive, monotonic confirmed frontier:
  `acknowledge(seq) = fetch_max(seq + 1)` after rejecting `seq >= admitted`.
  ACK handling retires only entries at or above the new frontier;
  retransmission ownership can never change what is confirmed, and a
  corrupt/hostile high ACK cannot confirm unadmitted data.
- `Session.admission` (`Mutex<Option<u64>>`) linearizes `admit_seq` with the
  one-time `seal_boundary`. `close_session` seals while holding the close
  claim; `half_close_session` seals before spawning its flush; `open_remote`
  admits seq 0. A write either receives a sequence before the boundary (and
  is part of the obligation) or fails admission - it cannot vanish after the
  boundary was captured.
- `flush_then_close` completes only when `confirmed_through() >= boundary`.
  An expired window turns the peer-visible reason into `CloseReason::Error`,
  reaps the correct instance, and never emits a clean EOF for unconfirmed
  DATA. Local `Inbound::Eof` publication is unchanged for a full close (it
  reports the local read direction, not transmission completion).
- A HALF-close that expires unconfirmed claims the instance and delivers a
  local `Inbound::Eof(Error)` through the real inbound channel in addition to
  the peer CLOSE: the peer treats `CLOSE(Error)` as a full close and sends
  nothing back, so an expiry without the local event would leave
  `BondStream::poll_read` waiting forever.
- `track_unconfirmed` checks confirmation INSIDE the replay-map lock, so an
  ACK racing an insert is either observed by the check or retires the entry
  in its own locked section; an already-confirmed sequence cannot be
  resurrected by replay, park, or a resumed send.
- Outbound `AsyncWrite`: a parked write stores `(byte_count, future)`; the
  resumed `poll_write` returns that count without submitting the buffer
  again, and `poll_flush`/`poll_shutdown` drain the parked write before
  sealing (shutdown returns Pending/Err, never a false Ready).
- A truncated/aborted forward stream must not reach the target as a clean
  end-of-request: the pump arms SO_LINGER=0 and suppresses tokio's Drop-time
  FIN (`OwnedWriteHalf::forget`) so the eventual close is RST. Only
  `CloseReason::Eof` performs a normal `shutdown()`.

**Why not map-based completion plus a flag?** Any completion predicate
derived from mutable retransmission state remains vulnerable to the
remove/reinsert window. The ACK frontier is independent of that state and
also gives expired windows a truthful reason.

**Tests.** Four deterministic regressions use only production paths: a
test-only gate pauses `replay_stranded` between remove and reinsert (a real
stranded tail is owned by the replay pass; no CLOSE may be delivered until a
real cumulative ACK, then `CLOSE(Eof)` and reap); a paused-clock test drives
the real 30 s grace with unconfirmed DATA and requires `CLOSE(Error)` plus
reap; the same clock drives a truncated half-close and requires the local
terminal `Inbound::Eof(Error)`; and a real server pump over loopback requires
the target to observe an abort after a partial request. All four fail with
the pre-fix predicates restored and pass 3/3 on the final source. Two
outbound state-machine tests and two real-pump half-close notification tests
replace the dead constant-false `HALF_CLOSE_ENQUEUE` probe.

**Residuals.** A hostile peer can lie in an ACK; rejecting unadmitted
sequences bounds the damage but no ACK-based scheme can detect a peer that
falsely acknowledges data it dropped (protocol trust boundary, unchanged). A
permanently dead bond still bounds the peer's wait at CLOSE_GRACE_TIMEOUT and
now reports Error. A cancelled write after admission but before insertion
leaves a gap that can only resolve to terminal Error at expiry, never clean
EOF. A fully blacked-out bond with a caught-up peer retains the documented
D.32/D.7 no-gap residual.

## D38 - S26/Execution 60: AsyncWrite acceptance is atomic at the Ready poll; Pending only waits for capacity (2026-12-12)

**Problem.** BondStream::poll_write copied the caller prefix, started
send_data (which admitted a sequence and tracked the frame), and parked
(n, future) when the bounded carrier queue was full. Returning Pending
after admission violated the AsyncWrite contract: a cancelled write still
transmitted, the next poll_write returned the parked buffer count for a
different (possibly shorter) buffer, and flush/shutdown drained the parked
send - committing bytes the caller had cancelled.

**Decision.** Waiting and acceptance are distinct phases
(Endpoint::poll_accept_frame):
- Pending means only a payload-independent OwnedPermit reservation is
  outstanding (PendingCapacity): no payload copied, no sequence
  allocated, no obligation created. Cancelling the caller future commits
  nothing; the next poll evaluates its own buffer.
- Acceptance happens entirely inside the poll returning Ready(Ok(n)):
  admit under the admission lock, track in the replay map, charge carrier
  queued/ssigned, synchronously permit-send (or park synchronously
  when no carrier is usable). Exactly the current prefix, exactly once.
- poll_flush/poll_shutdown discard an unused reservation; they never
  accept bytes. Previously accepted bytes are already endpoint-owned and
  survive flush/shutdown/half-close exactly as before (E58 boundary/ACK
  completion unchanged).
- A reservation whose carrier dies errors and is re-picked (bounded retry
  inside the poll, then synchronous park); the accepting poll never
  returns Pending without a registered reserve waker.
- A write pending across session termination returns an error, never
  silent success-without-admission.

**Why not discard/retry the parked send?** The old parked state had already
consumed a sequence and created an obligation; discarding it would open a
permanent gap. Preventing admission-before-acceptance removes the invalid
intermediate state instead of disposing of it.

**Tests.** Six gated-queue outbound regressions drive the real bounded
WRITER_QUEUE behind a gated carrier writer (cancel-then-shorter with wire
payload/sequence-contiguity asserts, cancel-then-flush, cancel-then-
shutdown, repeated polling, partial prefix, termination-while-pending) and
two endpoint tests pin slot counter charging and reservation recovery on
carrier-channel closure. Both original E59 diagnostics fail on ba32ba9 with
these tests and pass 3/3 on the final source.

**Residuals unchanged.** A falsely-ACKing peer remains a trust-boundary
residual; a reservation pinned to a live-but-blocked carrier waits like the
pre-existing tracked-send backpressure did; closed-session send_data
(daemon path) legacy Ok semantics are untouched.

## D39 - Solo-maintainer governance: no mandatory GitHub approving reviews; admins enforced (Execution 66, 2026-12-12)

**Context.** Executions 61-65 were blocked solely because classic branch
protection on `main` required one approving review while the repository has
a single collaborator - the PR author, who cannot approve their own PR.
Copilot review requests produced no job on this repository.

**Decision (owner-authorized, permanent).** Set
`required_approving_review_count` from 1 to 0 and enable `enforce_admins`,
retaining mandatory pull requests, strict up-to-date, and all four required
CI contexts (`test (ubuntu-latest)`, `test (windows-latest)`, `lint`,
`cross-check`). Force pushes and deletions remain disallowed; signatures
remain not required. Verified by before/after API comparison - no other
setting changed. This is a permanent solo-maintainer configuration, not a
one-off bypass: administrator enforcement is ON, so even admins follow the
remaining rules.

**Consequence.** GitHub approval is no longer a merge gate here, but
independent technical review remains a project engineering requirement for
material changes; it is satisfied by process (separate reviewer agents /
checkpoints), not by the GitHub review flag. If a second maintainer joins,
revisit the count.

## D40 - Frame-Kind trust boundary and transport invariant map (Execution 68, 2026-12-12)

**Trust model (as deployed).** The bond data path runs over carriers
established through the authenticated tunnel edge: client carriers must
prove liveness (HELLO + verify PING/PONG, S11) before they are schedulable,
and the daemon merge listener is deployed on loopback behind the
REALITY/VLESS edge. Within that boundary, frame dispatch trusts the wire
`Kind` directly (`endpoint.rs` handle_frame): OPEN is documented
client-to-server only (`frame.rs`) but direction is not enforced in
dispatch, and any peer able to write carrier frames for an admitted session
can send valid-Kind Open/Data/Ack/Close frames.

**What is validated today.** Unknown kind bytes are rejected at decode
(`frame.rs` `Kind::from_u8` -> None -> decode error). Cumulative ACKs for
unadmitted sequences are ignored and the frontier is monotonic (D37),
which bounds - but cannot detect - a lying peer that falsely ACKs admitted
data it dropped. Session-instance ownership (Arc::ptr_eq), reorder capacity,
backlog caps and the parked-frame cap bound resource damage from a faulty
peer.

**Decision.** No wire or dispatch change in E68: enforcing per-kind
direction/state rules is a protocol decision requiring a coordinated
client+daemon update and is deferred as future hardening. The supported
deployment assumption (loopback merge port behind the authenticated edge)
is now recorded here explicitly; deployments exposing the merge port to
untrusted actors are outside the supported trust model.

**Invariant -> regression map (current protection).**
- Ordered OPEN/DATA publication: ordering_probe suite + integration.
- Admission/sealing linearization: close_flush_tests (E58) + slot tests.
- Cumulative ACK frontier / unadmitted-ACK rejection: endpoint ACK tests.
- Replay safety / no resurrection: replay-owned-tail test (E58).
- Confirmed CLOSE / grace-expiry Error: grace-expiry + blackout-restore (E68).
- Half-close terminal notification: half-close expiry + daemon notify tests.
- Target reset/abort: truncated-forward reset + established-target reset.
- Cancellation-safe AsyncWrite: gated-queue suite (E60) + real-waker (E68).
- Bounded buffering: parked-frame cap test + WRITER_QUEUE bounds.
- Pump termination on session close: E68 R1 termination races.

## D41 - Xray-core licensing erratum: MPL-2.0; runtime downloads are not upstream-digest-verified (Execution 69, 2026-12-13)

**Erratum.** `README.md` (S16) claimed Xray-core is Apache-2.0 and
"SHA256-verified at runtime"; `harness/ROADMAP.md` called the xray-core
reference "MIT-licensed". Both are wrong. Verified against upstream
(`XTLS/Xray-core` `main/LICENSE`): Xray-core is **MPL-2.0**. No Xray
version is pinned anywhere in this repo: the engine locator and the
server installer both resolve the latest upstream release at download
time, and neither verifies the download against an upstream-published
digest. What the code does perform is local tamper-evidence: after
extraction (behind a basename allowlist) it records SHA256 hashes of
the extracted files in a local `SHA256SUMS` and checks the cache
against those self-generated sums on later runs (accept-with-warn by
default; `MULTITUNNEL_ENGINE_STRICT=1` refuses mismatches). Operative
docs (`README.md`, `THIRD_PARTY_NOTICES.md`, `QUICKSTART.md`, `LICENSE`,
`ROADMAP.md` S7) were corrected in E69 to say exactly this. Historical
records that document the Apache-2.0 claim shipping in S16
(`PROJECT_MEMORY.md`, agent reports) are intentionally NOT rewritten;
this entry is the erratum.

**Consequences.**
- Official release builds embed no Xray bits (`.github/workflows/release.yml`
  plain build): invoking an unmodified upstream `xray` child process
  does not make MultiTunnel's own code MPL-covered, and no
  source-disclosure duty attaches to this project's source. A future
  build embedding an engine zip (`MT_EMBED_ENGINE`) or reusing Xray
  source WOULD redistribute MPL-2.0 covered software for that artifact
  (MPL §3.2 source-availability, license preservation, no-further-
  restrictions) and must pin the exact upstream tag and ship its
  license/source notice.
- Clean-room/black-box implementation of the VLESS+REALITY protocol is
  a risk strategy for any future native component, not an MPL
  requirement. S7 remains parked; the E69-recommended next step is a
  bounded, separately authorized spike behind `LinkFactory` with
  ManagedEngine fallback (complete native core: NO-GO now).

## D42 — Tunnel compression: feasibility disposition (E70)

**Context.** Owner amendment to Execution 70 (2026-12-13) replaced the
lead-authored S7-spike framing with a compression feasibility study:
comprehensive user control (master toggle default OFF, independent
auto/manual algorithm and strength, algorithm descriptions, sliders),
incompressible bypass, negotiation honesty, telemetry, persistence —
with production implementation remaining unauthorized. Feasibility
evidence: `docs/research/2026-12-13-compression-feasibility.md` plus
the E70 backup/checkpoint package (169-row benchmark CSV + harness).

**Decision.** CONDITIONAL GO for a future, separately authorized
limited implementation: stream-bonding mode only (per-connection mode
has no MultiTunnel endpoint to negotiate with); codecs **Zstandard**
(primary) and **LZ4 frame** (speed niche) only; approved strength
ceilings Zstandard 13 / LZ4 frame 9 (stronger settings measured worse
end-to-end; 100% slider ≠ codec maximum); mandatory per-block
incompressible bypass (not side-channel protection); master/algorithm/
mode/strength changes reconnect-required, adaptation only inside the
negotiated envelope; replay re-sends identical encoded blocks
(compress once at admission). REJECTED for v1 on measured grounds:
Brotli (CPU collapse above q9, tied with Zstandard at best), LZ4-HC
(worst incompressible overhead +1,030 B/256 KiB, level-0 aliasing),
Snappy (weakest ratio, redundant), DEFLATE (dominated by Zstandard),
LZMA2 (1 KiB payloads +67.5% vs raw at 1.5 Mbps; archival profile).
Default remains OFF with the GUI security warning as designed; decoder
output/window caps and CPU bounds from the E70 security disposition
are binding entry requirements, alongside Rust-side re-benchmarking
and decoder fuzzing. The deferred S7 bounded spike remains a separate
later gate.

**Consequences.** No code, wire, version or dependency changes in E70.
The owner requirements (master toggle, independent controls,
descriptions, bypass, negotiation, telemetry with no replay
double-counting, backward-compatible persistence defaulting OFF)
carry forward into every subsequent compression execution. Open owner
decisions recorded: placement scope confirmation, reconnect behavior
on setting change, global vs per-profile persistence, final
security-warning wording.

## D43 - Native compression prototype: revised operating cap + LZ4 binding decision (Execution 71, 2026-12-13)

**Context.** E71 executed the authorized experimental-only native
prototyping under D42: a standalone Rust prototype crate (checkpoint +
`backup/execution-71`; NOT a workspace member, zero production
code/wire/dependency/version changes) exercising negotiation, framing,
bypass, decoder caps, replay, config and telemetry, plus native
benchmarks at real mt-bond DATA-block sizes (`MAX_PAYLOAD` = 16 KiB;
128-row CSV; E70 Python results treated as priors, not substitutes).
Evidence: `docs/research/2026-12-13-native-compression-prototype.md`
plus the E71 backup/checkpoint package. Independent Track E
security/transport review: GO-WITH-FIXES; its 3 P1s were closed in the
prototype and re-verified (23/23 tests, fmt + clippy clean).

**Decision.** CONDITIONAL GO stands (unchanged from D42) for a future
separately authorized limited implementation, with two revisions to
E70 assumptions: (1) **Zstandard operating cap 10** at ≤16 KiB blocks
replaces the E70 ceiling 13 as the slider top band (native: level 7 is
the slow-link optimum at 16 KiB, 10 ties, 13 already loses end-to-end
at 3.3 ms/block text; @100 Mbps level 13 measures +171% vs raw). The
envelope (≥50 Mbps → fastest only; CPU step-downs; ≥85% stored-only;
NaN fail-closed) is validated as mandatory and must bind at encode
time, not advise. (2) **LZ4 binding is an open owner/gate decision**:
pure-Rust `lz4_flex` block framing measured excellently as a single
effort point (581 MB/s, 27 µs/block @16 KiB) but has NO level ladder,
so the D42 LZ4 0–9 ladder requires C frame bindings; the prototype
maps the LZ4 slider to minimum-net-saving bypass aggressiveness.
Decoder requirements now proven in prototype (carry forward verbatim):
negotiation-gated decode (unnegotiated codec rejected), zstd
`WindowLogMax` ceiling (32 KiB), internal output-cap clamp, LZ4
declared-size pre-validation, compress-once with replay resending the
STORED encoded block. Remaining activation gates: decoder fuzzing,
in-situ mt-bond pump validation (AsyncWrite cancellation / sequence
admission / cumulative ACK / confirmed CLOSE under compression), and
owner decisions Q1 placement / Q2 reconnect behavior / Q7 warning
wording. S7 reconciliation (read-only): design complete, bounded spike
unexecuted and separately authorizable; compression is edge-agnostic
and does not depend on Native REALITY in either direction.

**Consequences.** No production integration in E71. Prototype source,
results, review and the ready-to-paste Execution 72 gate prompt live
in checkpoint-71 + `backup/execution-71` only. PR #19 remains the sole
open PR, preserved unmerged; v0.20.0 untouched; S26/S29 remain CLOSED.

## D44 - Production adaptive tunnel compression shipped, default OFF (Execution 72, 2026-12-13)

**Context.** E72 executed the D42/D43 limited implementation under
explicit owner authorization (production wire extension, Zstandard +
LZ4 Frame C-binding dependencies, configuration, GUI, telemetry,
adaptive implementation, security validation/decoder fuzzing,
controlled local testing, PR integration, GitHub backup, roadmap
update authorized; per-connection compression, Native REALITY
implementation, production deadline changes, version update, release,
live remote deployment, branch-protection modification NOT
authorized). Owner decisions Q1-Q8 adopted (stream-bonding only;
persist-without-auto-reconnect with pending indicator + explicit
Reconnect now and master-OFF explained safe reconnect; global
settings v1 additive serde; Automatic/Zstandard/LZ4 Frame; 1-second
status polling with dedicated compression card; default OFF with
security warning; normalized 0-100 slider with zstd ceiling 10 and
LZ4 ceiling 9, top band never the codec maximum). Evidence:
`docs/research/2026-12-13-production-compression.md` plus the sealed
E72 checkpoint + `backup/execution-72`. PR #27 (head `3b57f1b`)
passed required CI 4/4 (including windows and cross legs with the
vendored C codecs compiling) and merged expected-head as `af6064e`;
post-merge main CI success. Track E independent review:
merge-with-fixes, no P0; its P1 (legacy-echo timeout unreachable)
and cheap P2s were fixed before merge.

**Decision.** Stream-bonding compression is production code, default
OFF on both ends. Activation requires BOTH explicit client opt-in
AND server-operator permission (`mt-merge-server --compression`,
default off); absent either side, traffic is byte-identical legacy
(one end old software also stays safe: peers below E72 see legacy
framing only). No 24-byte header or VERSION change: negotiation
rides trailing PING/PONG bytes ("MTC1" extension), the codec is a
1-byte payload-local discriminator inside `Kind::Data`, and OPEN
carries an "MTB1" bind tag checked against the installed negotiation
(codec AND level). Codecs: `zstd =0.13.6` with legacy-format decode
OFF (operating cap 10, decoder window ceiling 32 KiB, single-frame +
full-consumption) and `lz4 =1.28.1` (vendored C 1.10.0; operating
cap 9, frame checksums on, BD/content-size pre-check before the C
decoder). Transport invariants preserved: encode exactly once at
admission (OPEN and replay never re-encode; replay resends stored
bytes), decode post-insert/pre-ACK under the reorder guard,
malformed compressed DATA = session Error close (never a false ACK,
never a clean CLOSE for unconfirmed data), backlog charged on
decoded bytes, per-session negotiated snapshot immutable for the
session lifetime, cancellation-safe AsyncWrite (E60) and confirmed-
transmission CLOSE (E58) untouched. Adaptive mode is sender-local
(EWMA encode-latency stepping inside negotiated ceilings); manual
mode never adapts. Slider ladders validated on the production encode
path and kept: zstd 0-24->1, 25-44->3, 45-64->7, 65-100->10; LZ4
0-24->1, 25-44->2, 45-64->4, 65-84->7, 85-100->9. The eligible-
workload restriction is enforceable form only: both endpoint
operators opt in for their own tunnel ("trusted workloads" only);
bypass/stored fallbacks are CPU/robustness mechanisms, explicitly
NOT side-channel protection, and the GUI warning says so.

**Consequences.** No version change, tag, release, or live
deployment in E72; the feature rides the next tagged release.
`release.yml` aarch64 leg gained `CC_`/`AR_aarch64_unknown_linux_gnu`
for the vendored C codecs; `THIRD_PARTY_NOTICES.md` gained the five
new crates plus vendored-C BSD-2 notes (full regeneration deferred:
the file predates ~79 other lockfile entries, pre-existing).
Accepted non-blocking follow-ups: in-situ on-wire corrupt-DATA e2e
test, OPEN bind-mismatch / mixed-session / replay-counter
integration tests, daemon-side compression telemetry surface
(client-Endpoint-local counters only in v1), rate/CPU envelope
wiring (documented inert; sender-local latency adaptation is the
operative mechanism), master-OFF gate keyed on persisted settings
(GUI pending-reconnect backstop keeps the UI honest). S26/S29 remain
CLOSED; S7 remains parked (design complete, spike unexecuted,
separately authorizable; compression is independent of Native
REALITY in either direction); PR #19 remains the sole open PR,
preserved unmerged; v0.20.0 untouched; stash untouched.

## D45 - Compression hardening validated; envelope rate on wire, daemon telemetry, live master-OFF gate (Execution 73, 2026-12-13)

**Context.** E72 shipped negotiated stream-bonding compression
(default OFF). E73 hardened it in place: in-situ MITM transport
tests, daemon-side telemetry, and two corrections discovered
against the E72 claims.

**Decision.** Keep the E72 wire shape (MTC1/MTB1, 24-byte header,
VERSION 1) with one additive change: `Offer.rate_bps` (aggregate
inbound goodput summed across carriers) is serialized into the
offer ext body bytes 8..16; parsers prefer the ext value and fall
back to the per-carrier report field for pre-fix clients, and old
parsers ignore the trailing bytes — mixed-version pairs converge
with no EXT_VER bump. The verify ping carries no offer; the first
offer rides the first sweeper ping. Rate 0 remains documented
unknown-rate handling (slow band), goodput is never presented as
capacity, and CPU is still not fabricated at negotiation
(sender-local latency stepping is the operative bound). Daemon
telemetry is operator-env opt-in (`MT_COMPRESSION_STATS_SECS`),
aggregate-only, stderr-only. The master-OFF immediate-reconnect
gate keys off the LIVE bond snapshot, never persisted settings.
`mt-merge-server` handles SIGTERM as well as SIGINT on Unix so
systemd stops run the graceful path (final stats line + teardown).

**Consequences.** No version/tag/release/production change in E73:
the production VM binary remains the pre-compression build
(verified by byte scan) until an owner-authorized upgrade +
REALITY-path validation. Accepted follow-ups: gating the
pre-existing UP:/DOWN: log spam, first-offer rate-0 suppression
decision, focused reproduction of the intermittent carrier-kill
stall family (S19; E73 observed it only under harsher-than-faithful
mechanisms). S26/S29 CLOSED; S7 parked; PR #19 preserved; v0.20.0
and stash untouched.
