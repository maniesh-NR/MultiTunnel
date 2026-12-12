# MultiTunnel Roadmap

Status markers: `[ ]` pending, `[x]` in progress, `[x]` done (consensus
reached + backup completed).

## S0 — Bootstrap (orchestrator) `[x]`
- Public repo `maniesh-NR/MultiTunnel` cloned (was empty), git identity set.
- Toolchain: Rust stable + zig + cargo-zigbuild (rootless cross-linking).
- Harness scaffolding written (this directory).
- Skeleton crate compiles; first backup commit.
- Acceptance: `cargo test` green on host; `cargo zigbuild
  --target x86_64-pc-windows-gnu` green for the skeleton.

## S1 — Foundation: config + xrayconf + netmerge `[x]`
- `src/netmerge.rs`: bounded `run()` (spawn/poll/kill), `parse_status`
  heuristic parser per module contract, fixtures tests (must not panic on
  garbage), `on/off/status/ensure_running` wired.
- `src/xrayconf.rs` tests: mux disabled, loopback inbounds, REALITY settings
  passthrough, geoip:private -> direct rule.
- `src/config.rs` tests: defaults, fallback defaults, validation messages.
- Acceptance: `cargo test` green; `cargo zigbuild --target
  x86_64-pc-windows-gnu` green; two adversarial reviews APPROVE.

## S2 — Runtime: supervisor + sysproxy + elevate `[x]`
- `src/core_proc.rs`: Xray process start/stop, log redirection, port wait,
  hand-rolled SOCKS5 end-to-end probe (greeting -> CONNECT -> drain reply).
- `src/supervisor.rs`: connect/disconnect ordering
  (config -> core -> probe -> bonding -> sysproxy), fail-open restart loop
  with backoff, snapshot for UI/CLI.
- `src/sysproxy.rs` + `src/elevate.rs`: WinINET registry set/restore with
  snapshot (winreg), IsElevated/RelaunchElevated; non-windows stubs.
- `doctor` + headless `connect` implemented in main.rs.
- Acceptance: host tests green; windows-gnu build green; adversarial APPROVE.

> S2 CLOSED 2026-11-13: round 1 BLOCK (S2-REV-C: 2×P0 — start() waiter-join
> hang + double-start; connect/disconnect not serialized, both demo'd) / APPROVE
> (S2-REV-B); all findings fixed; round 2 2×APPROVE with both residual P1s
> applied at close. 57 tests, host + windows-target clippy clean, zigbuild
> green. Two mid-stage infra incidents + one premature-push incident fully
> remediated (see LEDGER 05:12Z–06:40Z). Full verdicts:
> harness/memory/consensus/S2-consensus.md.

## S3 — Interface: tray + icon + release binaries `[x]`
- `src/tray.rs` module (windows): raw win32 via windows-sys —
  Shell_NotifyIconW, popup menu (Connect/Disconnect/links/raw status/logs/
  config/Exit), tooltip state, embedded `assets/icon.ico`.
- `src/bin/tray.rs` becomes a real GUI binary
  (`windows_subsystem = "windows"`), console bin stays for doctor/generate.
- Acceptance: both bins link for x86_64-pc-windows-gnu; tray module unit
  tests (non-UI logic) pass; adversarial APPROVE (one reviewer must
  specifically audit the unsafe FFI).

> S3 CLOSED 2026-11-13: implementer round 0fb81f0 (77 tests, 32 SAFETY-
> commented unsafe blocks); review round 2×APPROVE with a line-by-line
> 32/32 unsafe audit (REV-C) and 13/13 stability runs incl. loaded 2-core
> host (REV-B); all 3 P1s fixed in 799f6cd (op_lock-free emergency_stop +
> Exit escalation; TaskbarCreated re-add; hidden top-level window for the
> KB135788 foreground fix). 78 tests, fmt/clippy host+target clean,
> zigbuild green. Residual: first REAL-Windows run is the smoke test.
> Full verdicts: harness/memory/consensus/S3-consensus.md.

## S4 — Ship: server script, docs, release `[x]`
- `server/setup-xray-reality.sh` (VLESS+REALITY on the VM, REALITY dest
  borrows the Pangolin gateway TLS on 127.0.0.1:443, systemd unit, firewall
  checklist, prints the client config block).
- README.md, QUICKSTART.md, THIRD_PARTY_NOTICES.md.
- Release: local cross-built artifacts zipped into `download/`; `v0.1.0`
  tag pushed so `release.yml` builds + attaches the GitHub Release; when
  `GH_TOKEN` is present the orchestrator also creates the Release directly.
- Acceptance: zips verified (exe present, `file` says PE32+); docs reviewed;
  adversarial APPROVE; final backup.

> S4 CLOSED 2026-11-13: implementer 56340a5 (script validated with `xray run
> -test` against the real binary); review round 2×APPROVE (REV-C: installer
> "injection-proof, fails loudly, never prints the private key"; REV-B:
> 65/78 tests run on the windows-latest leg, no runner risk). Doc P1s fixed
> in d48f32f (restartMax semantics, net-merge resolution, address fallback,
> stale stage jargon, server script added to the release zip). The ci.yml
> "corruption" P1 was DISMISSED with od byte-evidence as a sandbox
> output-filter artifact — lesson recorded in HARNESS.md. Full verdicts:
> harness/memory/consensus/S4-consensus.md.

## S5 — v0.2.0: P2 backlog hardening `[x]`
- Clear the carried P2 backlog from S2–S4 reviews; full per-agent contracts
  in `harness/CONTRACTS-S5.md`. Groups: A config+CLI (loopback validation,
  `--config=`, doctor version timeout, empty proxyOverride semantics),
  B runtime (snapshot tri-state typing, atomic writes, IPv6 probe literals
  incl. ATYP fix, pump interleave lock, Exit re-set micro-race), C tray
  polish (spawn_detached logging, icon pinning, test cleanup, exit
  tooltip), D ship hygiene (release.yml lints, rust-cache, server config
  0640 root:nogroup, QUICKSTART zip list).
- Pre-staged by orchestrator: `src/fsutil.rs` `write_private_atomic`
  (+5 tests, suite 83), `supervisor::ensure_loopback_listen` → pub(crate).
- Acceptance: all 5 gates green (fmt, host+target clippy, tests, zigbuild);
  2 adversarial APPROVE; Cargo 0.2.0; `v0.2.0` tagged + GitHub Release
  verified; artifacts restored to sandbox `download/`.

> S5 CLOSED 2026-11-16: round-1 consensus 2×APPROVE (REV-C 0P0/1P1/7P2,
> REV-B 0P0/0P1/8P2 — both ran all gates independently; REV-C re-derived
> the crashed S5-B implementer's never-reported work against the contract
> in full). P1 (Opaque ProxyEnable fail-safe Write(0) + set() refuses to
> clobber exotic-typed values) and six P2s applied at close; four P2s
> dismissed with reason. 114 tests, all gates clean, both exes PE32+.
> Full verdicts: harness/memory/consensus/S5-consensus.md.

## S6 — v0.3: All-in-One + Material You GUI + native core `[x]`

User directive 2026-11-17: MultiTunnel becomes an all-in-one app with ZERO
user-installed dependencies, combining the functions of v2rayN and net-merge
out of the box, robust Material You GUI, Rust core — built Mixture-of-Experts
style (parallel expert agents, one crate each). Full per-expert contracts in
`harness/CONTRACTS-S6.md`.

- Workspace: root package keeps v0.2 behavior green at every commit; new
  capability lands in `crates/mt-{links,net,engine,m3,platform,service,app}`.
- mt-links: vless/vmess/ss/trojan share links, multi-server profile store,
  subscriptions, legacy-config migration (v2rayN import parity).
- mt-net: native Rust data plane — SOCKS5+HTTP inbound, routing rules,
  net-merge-style link aggregation (failover/round-robin/lowest-latency,
  health probes, quarantine) in-process.
- mt-engine: managed Xray engine, one child per link, config-generated,
  kill-on-drop, self-healing — the REALITY specialist.
- mt-platform: app dirs + engine self-provisioning (locate/verify/download/
  embed) so the app never asks the user to install a core; autostart.
- mt-m3 + mt-app: Material You design system + iced GUI (Status/Servers/
  Routing/Settings/Logs, dynamic color from a seed).
- Root wiring: `multitunnel gui`, `profiles` CLI, RealService over the crates.
- Acceptance: all 5 gates green per crate AND `--workspace`; zigbuild PE32+
  x3 (console, tray, gui); xvfb GUI smoke; 2× adversarial APPROVE (D6).

> S6 IMPLEMENTATION PROGRESS 2026-11-17 (waves 1–3 pushed; review pending):
> wave 1 1b2fe0b — mt-links 64, mt-net 44, mt-m3 12, mt-engine 9,
> mt-platform 25 tests, all gates green per crate (fmt, clippy host +
> windows-gnu via mingw-zig-shims, -D warnings); wave 2 5ea0b27 — mt-app
> iced 0.13 + tiny-skia Material You GUI, 18 tests, zigbuild PE32+ link
> proof; wave 3 a9f7aae — root wiring: RealService, `multitunnel gui`,
> `profiles` CLI, 140 lib + 8 bin root tests, workspace total 320, release
> zigbuild PE32+ x3 (console/tray/gui); smoke: profiles add/list/use +
> gui --smoke exit 0. STAGE CLOSE PENDING: D6 review round (2x APPROVE),
> README/QUICKSTART/NOTICES refresh, v0.3.0 release.
>
> S6 REVIEW ROUND COMPLETE 2026-11-18: consensus 2×APPROVE (REV-C 0P0/5P1/15P2,
> REV-B 0P0/3P1/8P2 — both ran all gates independently, incl. a full 391-package
> license sweep with no copyleft). All 8 P1s fixed by the orchestrator:
> debug eprintln removed + Windows kill-on-close Job Object ported (mt-engine),
> GUI fail-open/self-heal (step-0 stale restore, window-close/Ctrl+C exit
> hooks, pump-based all-links-down supervisor with D5 give-up), LAN bypass
> restored (stock private-CIDR→direct rules + v0.2 ProxyOverride), engine-
> download URL redaction (D9), release.yml workspace gates, MSRV 1.97,
> THIRD_PARTY_NOTICES regenerated (391 crates + OFL fonts + elections).
> Folded P2s: mt-m3 thiserror, CI --smoke leg, stale disconnect flag, GUI
> cancel-while-Connecting. Docs rewritten for the all-in-one (README,
> QUICKSTART); gates re-verified: fmt, clippy host+windows -D warnings,
> 321 tests, release zigbuild PE32+ x3, gui --smoke exit 0.
> Full verdicts: harness/memory/consensus/S6-consensus.md.
>
> S6 CLOSED 2026-11-18: review round 2×APPROVE; all 8 P1s fixed (+4 P2s
> folded); docs refreshed. RELEASE STORY: the first v0.3.0 tag was retracted
> when the frontier's own CI failures (mt-net Windows RST class + mt-engine
> respawn race — see LEDGER 05:30Z) were diagnosed; both fixed with
> production-grade remedies (graceful_close on all error paths, dedicated
> NetError::ProxyUnreachable, forced respawn + synchronous reap); CI green
> on both runners (ubuntu + windows), release workflow green, v0.3.0 zip
> published + verified (PE32+ x2, 5,561,966 bytes) + restored to sandbox
> download/. v0.3.1 backlog: GUI autostart target, same-tag engine file
> races, body-size caps, engine log rotation, profiles.json locking, vmess
> pbk/sid validation, listener max_conns.

> **v0.3.1 HOTFIX (post-S6, 2026-11-18)**: the first real-Windows user run
> reported "multitunnel.exe does not show a GUI when opened" — the v0.3.0
> no-args default was the `tray` pointer error, so a double-click flashed a
> console and exited. Fixed per D15: bare launch = GUI, Explorer/autostart
> launches free their orphan console, GUI errors/panics surface as a
> MessageBox when no console can carry them, and the empty-argv `gui` slice
> panic found while verifying was fixed (gui_args). 323 tests, all gates
> green, tagged v0.3.1 (see LEDGER 05:33–05:40Z).

## S8 — Adapter bonding menu (CLOSED v0.4.0, 2026-11-18)

User report: "There is no menu to select the network adapters that are being
bonded for the vless connection." The aggregator/policies/probers existed
since S6 but the factory built exactly one unbound engine — bonding had no
adapter surface.

Delivered (see D16 + LEDGER):
- mt-platform `adapters`: Win32 `GetAdaptersAddresses` FFI (loopback
  excluded, IPv4-first ordering, fail-open) + pure-std procfs dev path.
- mt-engine `sendThrough` per engine; one `ManagedEngine` per selected
  adapter with distinct tags (config/log files never collide).
- RealService: `adapters()` / `set_bonded_adapters()` (id validation,
  persistence, live-session restart, set_settings guard); connect resolves
  the selection against the CURRENT enumeration (fail-open skips).
- GUI: new "Adapters" screen (M3 checkboxes, IPv4/up/down chips,
  Apply/Revert/Refresh — Routing-editor draft idiom); MockService seeds
  three synthetic adapters.
- CLI: `multitunnel adapters` (headless diagnostics).
Gates: 335 tests / 0 failed, clippy + fmt clean, zigbuild green,
`gui --smoke` 6/6 views. Tagged v0.4.0.

## S9 — Stream bonding (true per-stream split) + live graph + server picker + advanced settings (v0.5.0)

User report 2026-11-18: (a) exit IP shows Singapore 103.216.221.95 — "are there
any additional server hops? I want each adapter to connect directly to the GCP
server via v2ray reality"; (b) "the system sends and receives as if it is using
one connection; this traffic is split across the two adapters who send it via
v2ray reality to the GCP server where it is merged as a single request again —
same in reverse"; (c) real-time bandwidth graph on the Status tab that scales
with the window (Task Manager style); (d) server selector dropdown on the
Status tab; (e) more advanced settings from v2rayN and net-merge.

Hop analysis (answered with evidence): MultiTunnel adds ZERO server hops —
each per-adapter engine dials the profile's VLESS+REALITY endpoint directly.
103.216.221.95 is Host Universal Pty Ltd (ASN 136557, Singapore — a VPN
provider range), i.e. the GCP VM's own VPN egress (the setup script's
documented ProtonVPN scenario: freedom outbound rides the VM default route).
The in-app Exit Probe (Status tab) makes this verifiable live: exit IP +
geo + ISP vs the profile endpoint.

Delivered (D17–D19):
- `crates/mt-bond` (Expert: stream-bonding): 24-byte framed multiplexing
  protocol (HELLO/OPEN/DATA/CLOSE/ACK/PING/PONG), per-session reordering,
  cumulative-ACK replay on carrier death, round-robin frame scheduling
  across carriers, per-carrier RTT/byte stats. Client `BondOutbound`
  (implements `mt_net::Outbound` — ProxyServer unchanged) + server
  `mt-merge-server` daemon (loopback listener; carriers arrive via Xray
  VLESS → freedom → 127.0.0.1:<merge_port>).
- Bonding mode setting: `per-connection` (S8 default) vs `stream`; stream
  mode falls back to per-connection with a log line when carriers cannot
  be established (no daemon / single link).
- GUI Status: server pick_list (hot-switch reconnects), canvas bandwidth
  graph (window-scaling, up/down series), Exit Probe card.
- GUI Settings → Advanced: SOCKS/HTTP ports, allow-LAN bind, engine log
  level, probe target, bond mode + merge port (v2rayN/net-merge parity).
- Server: `server/setup-merge-daemon.sh` + systemd unit; release.yml gains
  an ubuntu leg building the Linux `mt-merge-server` artifact.

Acceptance: all 5 gates green workspace-wide; mt-bond integration tests
(loopback daemon + 2 fake links: echo integrity, carrier-death failover,
1 MiB blob hash, concurrent sessions); zigbuild PE32+ x3 + Linux daemon
PE/ELF verified; gui --smoke 6/6; docs refreshed; v0.5.0 tagged + released.

> S9 CLOSED 2026-11-18: single-implementation with orchestrator audit
> (S8 precedent). Delivered: crates/mt-bond (frame codec, reorder buffer,
> endpoint with round-robin carriers + cumulative-ACK replay + keepalives,
> BondOutbound, mt-merge-server daemon) — 22 tests incl. full loopback
> integration (1 MiB echo integrity across BOTH carriers, carrier-death
> failover with zero byte loss, concurrent sessions, refused/one-dead-link
> fallback); RealService stream-mode wiring with per-connection fallback;
> exit probe (SOCKS→plain-HTTP ip-echo, D18) + verdict; carrier rows in
> status; engine log level; GUI: server pick_list, window-scaling canvas
> bandwidth graph, exit identity card, Advanced settings card; server
> setup-merge-daemon.sh + systemd unit; release.yml ubuntu daemon leg
> (x86_64 + aarch64). Gates: fmt clean, clippy host+windows-gnu -D
> warnings clean, 356 workspace tests 0 failed, zigbuild PE32+ x4,
> gui --smoke 6 ticks/6 views, linux daemon ELF smoke (listens 127.0.0.1).
> Mid-stage protocol fix found by the integration tests: CLOSE was
> fire-and-forget and could OVERTAKE in-flight DATA on another carrier —
> replaced with ack-flush-then-CLOSE + asymmetric half-close semantics
> (client CLOSE(Eof) = write-close; daemon CLOSE = final) so a lost tail
> is impossible. v0.5.0 tagged + released.

## S10 — Rendering fixes (vendored iced) + exclusions import + scheduling reachability (v0.6.0) `[x]`

User report 2026-11-19: (a) graphs occasionally show up but out of frame;
(b) import exclusions from file like v2rayN (direct bypass); (c) something
more efficient than round-robin / both connections simultaneously;
(d) "Check exit IP" panics (non-total comparator).

- REPRO RIG: scripts/gui_drive.py — Xvfb + XTEST + ffmpeg screenshots +
  VLM/pixel verification; reproduced all three rendering defects
  deterministically (see LEDGER 2026-11-19, DECISIONS D21).
- Vendored iced patches (vendor/ + [patch.crates-io], tests inside):
  damage total_cmp; group-clip coordinate space in damage + render mask +
  cached damage; honest MEASURED canvas-text bounds (kills the NaN class).
- Exclusions: mt-service::parse_exclusion_list (plain list + v2rayN JSON),
  Routing-tab import card (draft + Apply), CLI `routing list|import`;
  camelCase rule-kind unification (Routing editor was broken against the
  real backend since v0.5.0); hyphenated merge-policy names parse
  (lowest-latency had silently been round-robin).
- Docs: README (exclusions / scheduling / rendering-fix sections, CLI),
  QUICKSTART Step 7, THIRD_PARTY_NOTICES vendored-iced section.
- Gates: fmt clean; clippy host + windows-gnu (zig shims) -D warnings
  clean; 371 tests 0 failed (368 workspace + 3 vendored); zigbuild release
  PE32+ x4; gui --smoke exit 0; Xvfb end-to-end: graph paints without
  resize, import flow verified, no panic.
- Acceptance: tag v0.6.0; release.yml publishes windows zip + linux
  daemons; assets verified by download + unzip.

## S7 — Native REALITY core (parked)

Pure-Rust VLESS+REALITY+vision client (hand-rolled TLS 1.3 with Chrome
ClientHello fingerprint + x25519 session_id auth) interoperating with
the MPL-2.0-licensed Xray-core reference — implemented black-box from
protocol behavior (no Xray source copied; see licensing decision) — to
retire the managed engine for good. Design notes at stage open.
E69 (2026-12-13): feasibility assessed — complete native core is NO-GO
now; a bounded spike (native VLESS+REALITY component behind
`LinkFactory` with ManagedEngine fallback) is the recommended next
step under separate authorization. Production stays ManagedEngine.

> S1 CLOSED 2026-11-12: consensus 2×APPROVE (S1-REV-C correctness/security,
> S1-REV-B build/portability/license). P1 fixes applied post-approval:
> strict on/off semantics, 0600 credential file, #[cfg(unix)] gating of
> POSIX-dependent process tests. Mid-stage sandbox revert + scope-violation
> incident fully remediated (see LEDGER 14:50–15:12Z). Full verdicts:
> harness/memory/consensus/S1-consensus.md.

## S25 — Windows local TCP port-exclusion detection + listener-port validation `[x]`

User report 2026-11-30: "v0.17 does not start" — diagnostics showed the
SOCKS listener's bind to 127.0.0.1:10808 failing with WSAEACCES (os error
10013) across 20 retries; the 0.16.0 diagnostics from the same day failed
identically, i.e. Windows had shifted its Hyper-V/WSL excluded-port ranges
over previously-working listener ports. PR #12 added the Settings
detection; the follow-up hardens parsing, validation, and state handling.

- **Detection**: Settings card runs `netsh int ipv4 show excludedportrange
  protocol=tcp` (5 s budget) and parses the range table structurally
  (locale-independent): headers/explanatory text and `*` markers are never
  ranges; rows are only accepted BELOW the dashed separator (the review fix
  — a bare numeric pair like `5357 5357` is not a range without the table
  anchor, and a stray pair above the separator never vouches for a rowless
  dump); rows are sorted, de-duplicated, and overlaps kept.
- **Honest failure**: an empty dump, a localized/unknown format, corrupt or
  reversed-only rows, a non-zero netsh exit, or a timeout are ALL surfaced
  as "exclusion information unavailable" — never silently as a successful
  scan with no excluded ports. The whole netsh pipeline (attempt → verdict)
  is testable off-Windows: `NetshScan::Failed/Ran` +
  `exclusion_ranges_from_netsh` inject the attempt, so timeout, spawn
  failure, non-zero exit (with/without stderr detail), empty output,
  unrecognized, malformed, pinned (`*`) multi-range and formatting variants
  are unit-tested on every platform.
- **Concurrency**: ONE Apply runs at a time, end to end (re-scan →
  validation → occupied-probe → persist → save confirmation). While one is
  resolving, a second Apply (double-click, other listener, edited value)
  and a fresh Check are dropped, and the Apply/Check buttons disable with
  live labels; every terminal path releases the guard, so a failed apply
  never wedges the card.
- **Scope**: only the TWO local listener ports (SOCKS/HTTP) are checked;
  the remote merge-daemon port is a server-side port and is never treated
  as a local listener (regression-tested).
- **Replacement flow**: when a listener port is excluded, the card offers
  candidates outside every excluded range. Applying a replacement ALWAYS
  re-runs the exclusion scan fresh (ranges shift across reboots — a stale
  scan must not vouch for a port), validates against exclusions + the
  other listener, best-effort probes whether another process already
  listens on the port (non-disruptive loopback CONNECT; the real bind
  stays the final authority), then persists via `set_settings`.
- **State consistency**: the in-memory listener port only moves when
  persistence succeeds; a failed save is reported and the previous port
  remains in force.
- Acceptance: parser tests (valid/empty/malformed/unexpected/duplicate/
  overlap/boundary/whitespace/separator-anchor/real-netsh on Windows),
  validation tests (excluded/collision/occupied/rescan-failure/
  persistence-failure), apply-concurrency tests, mocked-pipeline tests
  (pinned/multi-range/timeout/non-zero-exit/empty/unrecognized/malformed),
  merge-port regression test — all green; fmt + clippy host and
  windows-gnu `-D warnings` clean; workspace 531/0; all four required CI
  checks green on the merged head; the windows CI leg runs the real-netsh
  integration test (passed).
- Delivery: PR #13 (merged b5bf3b0), which contains and supersedes PR #12
  (closed as superseded — no duplicate changes merged). Follow-up PR #14
  (merged 183cd55, 2026-12-01): the dashed separator alone anchored the
  table, so a bare `----------` dump — or arbitrary text above one — was
  accepted as a successful empty scan. A separator now anchors only under
  a structurally plausible column header (word labels in any Unicode
  script, netsh's fixed-width column gaps — tab or 2+ spaces — which
  single-spaced prose never has); headerless/malformed output is an
  UNKNOWN exclusion state, localized output keeps parsing, and the
  real-netsh integration test stayed green on the windows runner.

> RELEASE TRACKING: S25 (b5bf3b0) and its header-validation follow-up
> (183cd55) are merged AFTER the v0.18.0 tag — neither is in a tagged
> release yet. Both ride the NEXT appropriate tagged release together
> with S26 below; no premature version bump. (v0.19.0)

## S26 — mt-bond carrier-lifecycle race: the documented "no live bond carrier" flake `[x]`

The PROJECT_MEMORY top backlog (recorded at S19, recurred at S11/S16/
S17/S18/S19/S21/S25×2): `carrier_death_mid_stream`'s second-half write
(and `echo_roundtrip_1mib`'s write) failed with "bond send failed: no
live bond carrier" on GitHub runners while another carrier was healthy
— never reproduced locally. Root causes (all reproduced
deterministically pre-fix this stage, all in `crates/mt-bond`):

- **R1 — sweeper false death (the thrash generator):** the keepalive
  ping loop gated on `alive()` but sent via `send_bytes`, which demands
  `usable()` (alive AND verified). A respawned client carrier is
  alive-but-unverified until its verify-pong returns, so any 1 s sweep
  tick landing in that window death-reported the HEALTHY carrier
  ("ping send failed"), killing freshly respawned slots and forcing
  re-dial cycles (reproduced: a daemon answering pongs 1.5 s late —
  slower than one tick — kept the slot from EVER re-verifying).
- **R2 — torn pick (the observed error):** `pick_carrier` snapshotted
  the usable set, picked a carrier, then RE-READ the table and returned
  None if the pick died in between — while OTHER carriers were healthy.
  Callers surfaced that as "no live bond carrier", failing session
  writes (client) and breaking the daemon's echo pump (server).
  Reproduced: a flag-flipping stress harness against the old pick.
- **R4 — stale death reports (the storm):** a respawn REPLACES a slot's
  carrier, but death reports from the replaced carrier's tasks carried
  only the slot index — arriving after the replacement they flipped
  the FRESH occupant's alive flag, killing healthy replacement carriers
  and cascading into a respawn storm (the instrumentation trail that
  explained the runner-only character: slow I/O stretches report
  processing across replacement boundaries).
- **R3 — parked replay frames (the loss amplifier):** when a death
  found no usable carrier, the death handler PARKED the unacked frames
  — and nothing ever replayed them once carriers returned: they could
  only end in the 10 s stall-close. Reproduced: both carriers dying
  mid-stream lost the whole in-flight window (0/524288 bytes) despite
  full carrier recovery — the D17 recovery story ("a Wi-Fi blip must
  not kill the tunnel") lost exactly these bytes.
- **R5 — the underflow ACK (the silent killer, found LAST — CI run
  46655844863 still failed 24 KiB/0 B after R1–R4 were fixed):** the
  cumulative ACK is "received in order through `expected() - 1`"; with
  NOTHING delivered yet that underflows to 0 — which the sender reads as
  "seq 0 was received" and deletes from its replay map. The failure
  needs an out-of-order FIRST frame (seq > 0 arriving while seq 0 is
  stranded in the blackout — exactly the recovery-test condition): the
  receiver buffers the whole stream at the seq-0 gap, acks "through 0",
  the sender drops the never-delivered seq 0, and the gap becomes
  permanent. Reproduced with socket-boundary instrumentation: the client
  received echo seqs 1..34 while its spurious `Ack seq=0` deleted echo
  seq 0 server-side (`ACKR session=1 seq=0 34->33` with 34->33 the ONLY
  ack removal in the flush window) — CLOSE then truncated 512 KiB to 0.

Fixes (S26, `crates/mt-bond/src/endpoint.rs` only):

- Carriers carry a GENERATION (monotonic, endpoint-scoped). Death
  reports and unacked-frame tags carry it; `carrier_died` ignores
  reports whose generation does not match the current occupant (a
  replaced carrier's tasks can never kill its replacement), and a
  frame is only "in flight" while its tagged carrier object still
  occupies the slot AND is usable.
- The keepalive ping loop pings only USABLE carriers (an unverified
  carrier's own verify ping — the S11 probe — is already in flight;
  the pong timeout guards the rest).
- `pick_carrier` RE-SNAPSHOTS on a torn pick (bounded budget): None is
  returned only when a fresh snapshot is genuinely empty.
- The sweeper runs a stranded-frame recovery pass every tick: unacked
  frames whose tagged carrier is gone (replaced or dead) are re-tagged
  onto a usable carrier; with none, they are PARKED under a sentinel
  tag and retried each tick — a parked frame rides the first carrier
  that verifies after a respawn. The death handler delegates to the
  same generalized replay.
- Session writes during a TOTAL blackout park the frame (sentinel tag)
  instead of erroring the session: the daemon pump treats a send error
  as target EOF and `close_session(Eof, notify_peer)` tears the tunnel
  down — orphaning every unacked frame on BOTH ends (the peer destroys
  its unacked map on the CLOSE). A transient blackout must never kill
  the session that outlives it; a bond that never recovers is still
  bounded by the receiver's stall timeout and the bond idle-GC.
- `flush_then_close` is an ACTIVE retransmission window: `close_session`
  removes the session from the map before spawning the flush task, so
  the sweeper's stranded-frame pass can no longer see it — the flush
  loop therefore runs the same replay every 25 ms poll until its unacked
  map drains. CLOSE is still never sent before the flush window ends; a
  CLOSE must never overtake the retransmission it precedes.
- An empty reorder stream sends NO cumulative ACK (`expected() == 0`
  returns before the coalescer): silence is the only honest cumulative
  ACK for "nothing received in order yet".
- The close-flush's final CLOSE send is no longer fire-and-forget: the
  CLOSE is re-sent whenever the carrier it was queued on stops being
  usable (the receiver's close is idempotent — duplicates harmless),
  and BOTH close-path windows (flush + CLOSE delivery) are
  liveness-aware under a single `CLOSE_GRACE_TIMEOUT` (30 s — several
  full respawn + verify cycles) instead of a hard 3 s box: a blackout
  that outlived the old budget expired both windows with the CLOSE
  never queued, and a fully-caught-up peer (no reorder gap, so its
  stall sweeper never fires) waited for an EOF that never came — the
  alternating 90 s outer-deadline CI wedges with every data assertion
  passing.

Tests: pick-never-None concurrent-flip stress unit test (reproduces R2
against the old pick — 100k picks under a flag-flipping thread);
`slow_verify_pong_is_not_a_carrier_death` (R1: a frame-speaking daemon
that pongs 1.5 s late; the slot must recover with exactly one respawn
dial — pre-fix it never re-verifies and dials explode);
`simultaneous_carrier_death_recovers_in_flight_data` (R3+R4: both
carriers die mid-stream with unacked frames in flight; after the
respawns verify, the FULL payload echoes back byte-for-byte — pre-fix
0/524288); `empty_reorder_stream_never_sends_a_spurious_ack` (R5: a
fake carrier peer delivers Data seq=1 with NO seq 0 ever, then pings
every sweep — the receiver must stay silent across several coalesced-
ACK flush windows; against the underflow it acks "(session 1, seq 0)"
within one window). All 6 pre-existing integration tests unchanged and
green.

Acceptance: fmt clean; host + windows-gnu clippy -D warnings clean;
workspace 558/0 (555 + 3 new); vendored iced 6/0; zigbuild PE32+ ×4 +
linux ELF; `gui --smoke` exit 0; mt-bond integration green 8
consecutive runs incl. --test-threads=8 on the 2-core host; all four
required CI checks green on the PR head. Status flips to [x] at stage
close (backup ritual, post-merge).

R5 follow-up acceptance (D32): fmt clean; host + windows-gnu clippy
(zig 0.14.1 shims) -D warnings clean; workspace 559/0 (555 + 4 new);
`git diff --check` clean; mt-bond integration after the fix: serial
--test-threads=1 ×50 (one unrelated outer-deadline carrier-recovery
wedge, zero data-loss failures), --test-threads=8 ×3, 16 concurrent
processes ×2 — zero data-loss failures (pre-fix: ~60-80% of serial
runs lost the payload); the new regression test verified to FAIL
against the buggy code (spurious `(session 1, seq 0)` ack recorded).
CI on 449dd68: lint + cross-check + test (ubuntu) GREEN — the Linux
data-loss leg is fixed; test (windows) hit the outer 90 s deadline
with every data assertion passing (the fire-and-forget CLOSE liveness
hole above) — the CLOSE hardening + a fresh run turned windows GREEN.
CI on the first CLOSE-retry attempt (run 46682340080): windows GREEN;
ubuntu wedged `carrier_death_mid_stream` the same way (the retry did
not cover a CLOSE queued onto a carrier that died before flushing —
the death-aware resend above closes that hole). CI on 20c59d6 (death-
aware resend): windows GREEN again; ubuntu then wedged
`simultaneous_carrier_death` at its outer 90 s deadline with the SAME
all-data-assertions-pass signature — root cause PROVEN with a
deterministic gated-blackout test: a full round-trip, both carriers
killed, respawns gated behind 4.5 s (> the whole old 3 s budget),
shutdown inside the blackout — pre-fix the CLOSE was never queued and
the peer hung to the 60 s outer deadline; with the grace windows the
test passes in ~4.7 s (`close_is_delivered_when_carrier_recovery_
outlives_the_close_budget`).

S26 CLOSEOUT (2026-12-05, follow-up session): the audit's two residual
concerns were CONFIRMED against d951159 and fixed (PR #16, merged
cb5b880; DECISIONS D34):

- **D.6 — close-flush ACK liveness (the residual CI-wedge root
  cause).** `close_session` removed the session from the session map
  before spawning the flush, and the ACK handler routes through that
  map — the healthy close's COALESCED tail ACKs (peer-heartbeat
  flushed, arriving after the pump's target-EOF close) were dropped,
  so the flush burned the whole 30 s `CLOSE_GRACE_TIMEOUT` before the
  CLOSE. Measured pre-fix: every `write → shutdown → read_to_end`
  test ~30 s on BOTH platforms (green run #166: 30.1 s/60.2 s on
  ubuntu); runs #163/#164 were that systematic burn plus runner load
  crossing the outer deadlines — not a platform flake. Fix: closing
  sessions stay in the map through the flush window (ACKs + the
  sweeper's replay passes stay reachable; inbound DATA still drops on
  `closed()`) and are reaped at the END of the flush window, where a
  grace-expired unacked map is cleared. Healthy closes now drain in
  ~1 s; the integration suite went 90.9 s → 10.1 s local, 38–62 s →
  7.7 s on the windows runner.
- **D.7 — parked-frame cap.** Blackout parking bypassed the
  `WRITER_QUEUE` backpressure (unbounded buffering for an app that
  keeps writing into a dead bond). `PARKED_FRAME_CAP` = 1024 frames
  (≈16 MiB at MAX_PAYLOAD, the receive-side budget): the 1025th parked
  frame fails the session with a defined `CloseReason::Error` (write
  and read side both surfaced, CLOSE(Error) to the peer when a carrier
  returns — never a silent discard; healthy bonds never park).

Tests +3 (delayed-ACK-after-close unit; parked-cap unit;
healthy-close-in-grace integration — the last verified to FAIL against
d951159); all six prior S26 regression tests unchanged and green; the
wire format is unchanged. CI: #167 (PR) 4/4 green; post-merge main
#168 failed ONE test (simultaneous_death at its 90 s outer deadline —
the exact run-#159 signature, code-identical #167 green; the other ten
tests ≤8 s: the burn is gone). The residual rare one-test wedge
(simultaneous_death #168, domain_targets #169 — S19-documented flake
pattern) is UNRESOLVED: suspected ping/ACK-flush starvation under
runner load; the integration tests carry no tracing subscriber, so CI
logs have no observability. Do NOT claim it is eliminated.

RELEASE TRACKING UPDATE: v0.19.0 (tagged 8f51e58, 2026-12-02) shipped
with the workspace version still at 0.18.0 — its binaries' titlebar /
tray / doctor / CLI / update user-agent all identified as 0.18.0
(previous releases bumped the version before tagging; the convention
was missed in the S26 rush). Per the owner decision the tag, release
and assets were left IMMUTABLE and the correction shipped as v0.19.1:
PR #17 (workspace 0.18.0 → 0.19.1 + the two Cargo.lock entries, the
exact v0.18.0 bump convention; compiled identity verified:
`multitunnel version` → 0.19.1, mt-app embeds 0.19.1, zero 0.18.0
strings) merged as 334017e; main CI #171 4/4 green; v0.19.1 tagged on
334017e. v0.19.1 therefore carries: S25 + S26 (R1–R5 + stale-writer
D33) + the D.6/D.7 closeout (D34). The run #169 domain_targets wedge
(S19-documented flake) was retriggered by the established empty-commit
ritual (7a28b36 — GitHub's rerun-failed-jobs stays unused per repo
convention); #170 4/4 green.

## S26 follow-up - mt-bond integration deadlines `[x]`

- **Intermittent failure with unresolved cause.** In Execution 40 the normal
  integration suite reproduced the 60-second `domain_targets_dial_through_the_daemon`
  timeout. Four isolated executions passed. The serialized suite passed that
  test but hit the separate 25-second deadline in
  `healthy_close_completes_well_inside_the_grace_period`. Serialization did
  not establish suite reliability.
- Execution 38 and 39 initial workspace runs also hit the domain-target
  timeout; the completed Execution 39 full rerun passed 593 tests. These
  passes do not establish a fix, and no evidence links the failures to S29.
- Evidence: `multitunnel-checkpoint-38-fixture-remediation`,
  `multitunnel-checkpoint-39-status-empty-state-remediation`, and
  `multitunnel-checkpoint-40-precommit-audit/04-timeout/`.
- **S26 transport remediation (Execution 53, commit 8591183):** terminal
  handoff + session ownership correction. Failed OPEN/DATA handoff claims
  terminal state under reorder guard; async finish_close(Error, true) after
  release; DATA backlog reserved before enqueue, rolled back on failure;
  instance-specific ownership (pump retains Arc<Session>; cleanup uses
  Arc::ptr_eq); SessionRegistry with active/pending_close maps, atomic
  conditional removal; session ID allocator stops at zero (try_update), fresh
  bond on exhaustion; upstream pump calls account_read on DATA dequeue.
  12 focused regressions (7 ordering + 3 handoff wire + 1 stale cleanup + 1
  stale writer). Mutation protection: lock-held assertion. Windows 600/600,
  WSL 633/633, mt-bond integration 11/11 both platforms. Linux Clippy
  unavailable; Ubuntu smoke blocked by WSL ERROR_NO_SYSTEM_RESOURCES.
- **Execution 56 half-close truncation fix (commit 732b2c0):** the CLOSE frame
  handler sent local EOF before the downstream pump completed, silently
  truncating server response data. Fixed by deferring application-visible EOF
  until downstream pump completes: CLOSE handler notifies session pump via
  half_close_notify; upstream pump drains pending DATA, then shuts down
  target_write (the 10 ms yield in the first cut was removed in Execution 57:
  awaiting each write_all already orders the bytes before FIN);
  final EOF sent by session pump after
  downstream pump returns. New deterministic regression test
  `final_data_eof_ordering_is_preserved` (4 KiB payload) validates complete
  response delivery before clean EOF. All 11 existing integration tests +
  new regression + 12 S26 focused regressions pass. Windows and WSL workspace
  tests pass; fmt/clippy/release clean.
- **Execution 58 transmission-completion invariant (commit 4009922):**
  completion now requires a monotonic cumulative-ACK frontier to reach the
  sealed sequence boundary (replay-map emptiness is no longer trusted),
  grace expiry with unconfirmed DATA emits CLOSE(Error), admission/seal are
  linearized, and confirmed sequences cannot be resurrected by replay.
  Review follow-ups: a truncated half-close delivers a local terminal
  Error, a truncated forward stream aborts the target socket instead of
  sending a clean FIN, and unadmitted ACKs are ignored. Deterministic
  red/green for the replay-owned tail, grace expiry, half-close expiry
  and target abort. E56's "0/17" diagnostic claim is retracted (its
  fixture never reached a responding target; the real-target
  EOF-conditioned 17-byte control passes). Windows workspace 615/0;
  Linux mt-bond 58/0 lib + 14/14 integration; fmt/diff/clippy/release
  clean. Linux full-workspace local attempts hit only the documented S17
  socks-probe timing flake (passes 5/5 isolated, 207/207 package-scope).
- **Execution 60 AsyncWrite cancellation remediation (commit 7aed817):**
  BondStream separates payload-free capacity reservation from synchronous
  acceptance; cancelled pending writes commit nothing, returned counts
  always describe the current buffer, and flush/shutdown never drain
  unaccepted bytes. Gated-queue regressions cover cancel/shorter, flush,
  shutdown, repeated polling, partial acceptance and termination; E58
  transmission invariants preserved. Windows workspace 621/0;
  local Linux not re-run (disk-full) - hosted Ubuntu CI on this head is
  the Linux gate. S26 remains OPEN pending final acceptance.
- **S26 CLOSED (Execution 66, 2026-12-12):** Foundation candidate 35e42d3
  integrated to main as merge commit 003c9e4f (tree 9496c0e0... identical to
  the accepted tree); hosted CI run 48838643203 4/4 on the candidate and
  post-merge CI on the merge commit. Transport guarantees (D37/D38): ordered
  OPEN/DATA publication, atomic capacity probe/insertion, failed-handoff
  terminal handling, cumulative-ACK frontier with admission/sealing
  linearization, replay safety, confirmed transmission before clean CLOSE,
  grace-expiry Error, half-close terminal notification, target reset/abort,
  cancellation-safe AsyncWrite, bounded buffering. Independent final-source
  review GO. Residuals tracked as release/future work (pending-pump
  termination, carrier-blackout no-gap residual, Kind trust boundary,
  best-effort SO_LINGER, SOCKS timing history, follow-up tests). Note:
  Execution 55's original 17-byte experiment targeted the protocol listener
  with no responding target and was not valid proof of truncation.
- **Execution 68 residual hardening:** R1 pending-pump termination fixed
  (terminated watch raced in session_pump; regression red/green),
  R2 blackout-restore characterization added, R3 trust boundary documented
  (D40; no wire change), R4 SO_LINGER failure now logged, R5 SOCKS flake
  diagnosability improved (classification UNRESOLVED, test-only), R6
  exact-charge / replacement-during-pending / real-waker regressions added.
  S26/S29 remain CLOSED; v0.20.0 release untouched.
- **PR #19 salvage note (Execution 67):** the S28 `ci-trace` wedge-observability
  PR is preserved unmerged (DIAGNOSTIC OR EXPERIMENTAL; head c103f1d). Its
  captured Wedge A/B analysis localizes the residual ubuntu-runner stall to
  the daemon echo-relay/close-forwarding path on pre-#20 code (heartbeat
  healthy; ping/ACK-starvation refuted for Wedge A). Do not merge #19 as-is:
  its trace anchors predate the D37/D38 close/outbound rewrites. If the wedge
  recurs on post-#20 CI, re-port `ci-trace` fresh onto current main (re-anchored
  trace points, cfg-gating decision) instead of resolving conflicts blindly.
  Full patch + review preserved in the Execution 67 backup (backup/execution-67).

## S29 - UI foundation: visual hierarchy + keyboard safety net (Execution 21) `[x]`

Foundation implementation and documented visual acceptance complete. This
status does not establish merge or release readiness.

Scope: UI-10 (systematic visual hierarchy), UI-25 (keyboard/accessibility) and
UI-12 (help approach decision), on `feat/ui-foundation-phase` atop `ea82c94`.
The same commit also completes UI-07: `ea82c94` references
`empty_states::no_adapters_status()` / `no_adapters()` but does not define the
`empty_states` module, so that commit does not build on its own. The
`empty_states` module, the Servers/Routing/Logs/Status integrations and the
`Length::Shrink` fix below land here; `ea82c94` is not a buildable "UI-07
complete" point.

### UI-10 - visual hierarchy
- Shared helpers in `crates/mt-app/src/theme.rs`: `screen_title`,
  `section_heading`, `card_heading`, `primary_text`, `secondary_text`,
  `metadata_text`, `small_metadata_text`, `warning_text`, `error_text`,
  `success_text`, `hint_text`. Each returns `iced::widget::Text` carrying one
  M3 type-scale role and one M3 color role.
- 55 inline `text(...).size(...).color(...)` sites in `screens.rs` were replaced
  by helper calls; `screens.rs` now has 68 helper call sites in total (some
  predate the conversion, e.g. in the UI-07 empty state). Both screen
  scaffolds render `screen_title`.
- Intended visual deltas from the conversion: screen titles moved from
  `headline_s` to `title_l`; the Status card's profile and meta lines are now
  neutral body text (the `state` headline above them keeps the state color, so
  status is not colour-only); the Edit dialog's REALITY label moved from
  `label_l` to `label_m`.
- Helpers take `impl Into<String>` so content is owned; the first cut returned
  `Text<'a>` tied to a borrowed `&str` and hit E0515 at the scaffold return.
- Component-internal labels (buttons, chips, table cells, graph labels) keep
  their widget styles; the converted roles no longer carry arbitrary pairs.

### UI-25 - keyboard safety net
- iced 0.13 has NO widget focus traversal, NO focus-ring API and NO
  accessibility tree (no AccessKit in iced 0.13.1). Tab/Shift-Tab order, focus
  visibility and accessible names are therefore NOT implementable through
  public APIs in this version - documented, not claimed as done.
- Implemented: `Message::Escape` dismisses the topmost overlay (window menu,
  Edit dialog, settings-import preview, paste preview) or disarms the
  two-click reset, exactly one layer per press; wired via
  `iced::event::listen_with` on `KeyPressed` Escape. Tests:
  `escape_dismisses_one_overlay_per_press`, `escape_cancels_edit_and_import_preview`.

### UI-12 - help approach decision (D35)
- A (existing public APIs: tooltips + help icons) and C (inline accessible
  help) are the same shipped path; B (enable `advanced`) was rejected because it
  exposes widget internals but adds no focus manager. The tooltip comments were
  corrected: the help trigger is hover-only and NOT keyboard reachable.

### Critical GUI crash fixed
- `empty_state` used `height(Length::Fill)` inside page scrollables; iced
  panics ("scrollable content must not fill its vertical scrolling axis") on a
  real GUI launch (Status screen, no adapters). `--smoke` never enters the iced
  runtime, so it could not catch this. Changed to `Length::Shrink` with a comment.

### Verification (2026-12-08)
- `cargo fmt --all -- --check` clean; `git diff --check` clean (CRLF warnings only).
- `cargo test --workspace`: 588 passed, 0 failed (584 baseline + 4 Escape tests).
- `cargo clippy --workspace --all-targets`: clean.
- `cargo build --release --workspace`: succeeded.
- `mt-app --smoke`: exit 0 (debug and release); real GUI launch: process alive
  8-10 s with empty stderr (debug and release).
- Keyboard traversal / accessible names: NOT verified by GUI testing - not
  possible in iced 0.13; documented limitation.
- The Xvfb check was deferred on this Windows host at the time. The
  Execution 39 follow-up below supplies both scales.

- Independent acceptance: PASS after two read-only audit rounds. Fixed from the
  audits: Escape keeps an in-flight settings-import preview and a saving Edit
  draft (tests `escape_keeps_import_preview_while_apply_in_flight`,
  `escape_keeps_edit_dialog_while_saving`); `help_icon` is a non-interactive
  container (a button without `on_press` renders Disabled in iced 0.13) and
  every icon sits in a row beside its control; a duplicate always-on-top switch
  introduced by the row wrap was removed. Open Low/Info: paste text survives a
  paste-preview Escape, Escape auto-repeat dismisses one layer per tick, and
  72 inline `.size(ts.*)` sites remain in `screens.rs` - mostly component-internal
  labels (buttons, chips, table cells, graph labels) that the convention exempts,
  plus some secondary-role body text not yet converted (follow-up, not a defect).

### Executions 38–43 — verification follow-up and acceptance

- `e40e65841cff2f094601e6ad37e14bfa1777a78f` adds the standalone
  `mt-app --fixture no-adapters` startup state. The dedicated Status card
  requires a loaded disconnected snapshot, an empty adapter list and bonded
  selection, and no links. Default mock and real-service Status retain their
  existing layouts and behavior.
- The documented follow-up is the two-scale visual check for Foundation Status
  and Settings, using deterministic mock states. S29 does not specify an
  equivalent dedicated production hardware-loss layout. The original UI-07
  Status integration remains in place; production hardware-loss or
  reappearance behavior was not verified by these captures.
- Execution 39 preserved eight original PNGs: default Status, no-adapters
  Status, Settings initial and Settings scrolled, at 1920×1440 (1.0) and
  2080×1750 (1.5). All use one ELF, SHA-256
  `29e7babcf9ae66674855e64ee64f5119c5857c9df3ade14e4c832b6ec6fc0e93`.
  Execution 40 reverified runtime identity, hashes and dimensions. All eight
  decoded RGB hashes are distinct; six images match Execution 38 exactly
  after decoding. The owner-supplied independent AI-assisted review passed
  8/8. The originals and evidence matrix are in
  `multitunnel-checkpoint-39-status-empty-state-remediation`.
- The rig records executable/argv, runtime screen, current-run coordinates
  and Settings offsets, verifies PNGs and checks for duplicates. Its :99 display
  and Linux dependencies are host assumptions; window matching uses title and
  viewability. It is not reference-image regression or interaction testing.
  Source and tests establish the Open Adapters dispatch and enumeration, not
  a replayed GUI click or adapter reappearance.
- Native validation passed on the completed 593-test rerun; the initial
  failures remain tracked under the S26 follow-up above. See
  `multitunnel-checkpoint-40-precommit-audit` for the independent audit and
  `multitunnel-checkpoint-41-commit-and-reconciliation` for the commit record.
- **Closure:** in Execution 42 the owner confirmed personal inspection and
  acceptance of all eight original Execution 39 PNGs at both scales, separate
  from the independent AI-assisted 8/8 review. The verbatim confirmation is
  preserved in `multitunnel-checkpoint-42-foundation-closeout-audit/01-initial/owner-acceptance.txt`.
  Execution 43 records closure within the verified fixture scope. UI-25
  remains Escape-only overlay dismissal; full keyboard accessibility and the
  existing non-blocking UI follow-ups remain deferred.
