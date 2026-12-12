# MultiTunnel QUICKSTART — the 10-minute path

You will end up with: a VLESS+REALITY endpoint on your VM, and the
all-in-one Material You app on your PC that imports your `vless://` link,
supervises the tunnel, bonds your links in-process, and manages the system
proxy. Do the steps in order; nothing before step 3 touches your Windows
machine's network settings.

## Step 0 — get the MultiTunnel binaries

Download the latest `multitunnel-<version>-windows-x64.zip` from the
[Releases](https://github.com/maniesh-NR/MultiTunnel/releases) page (or build
it yourself — see the README) and extract it into a folder you keep, e.g.
`C:\Tools\MultiTunnel`. Extracting yields a folder named `multitunnel-vX.Y.Z`
(with the release version, e.g. `multitunnel-v0.3.0`), so "extract into
`C:\Tools\MultiTunnel`" produces `C:\Tools\MultiTunnel\multitunnel-vX.Y.Z` —
work inside that folder; everything else in this guide happens relative to
it. Its full contents: `multitunnel.exe`, `multitunnel-tray.exe`,
`config.example.json`, `README.md`, `QUICKSTART.md`, `LICENSE`,
`THIRD_PARTY_NOTICES.md`, and `server/setup-xray-reality.sh` (the server
installer script used in step 1).

Nothing else to install: the Xray engine is downloaded by the app itself
on first connect (latest official XTLS release; the cache is
hash-checked locally thereafter), and link bonding runs in-process.

## Step 1 — run the server script on the VM (about 3 minutes)

SSH to your Ubuntu/Debian VM, copy `server/setup-xray-reality.sh` there (or
fetch the repo), and run it as root with the domain of the gateway that
already runs on the VM:

```sh
sudo DOMAIN=your-gateway.example.org bash setup-xray-reality.sh
```

The script installs the latest Xray-core, generates the credentials, writes
the hardened systemd unit, and starts the endpoint. When it finishes:

1. Do the printed **firewall checklist** — both layers must allow your port
   (default 8443) inbound:
   - the GCP firewall rule (exact `gcloud` command printed by the script; the
     port has been closed externally until now), and
   - on the VM: `iptables -I INPUT -p tcp --dport 8443 -j ACCEPT && netfilter-persistent save`
     (check the existing rules with `iptables -L INPUT -n` first — the exact
     commands are in the script output).
2. **Copy the `vless://` share link** the script prints at the end — you
   will paste it in step 3. (It also prints the legacy `"server": { ... }`
   block; that is only needed for the legacy path in the appendix.)

Sanity check on the VM: `systemctl status xray` should show active (running).

## Step 2 — start the app

Double-click `multitunnel.exe`. Since v0.3.1 the bare launch IS the app: the
Material You window opens, and the throwaway console Windows allocates for a
double-clicked console binary is freed automatically (a console may flash for
a split second first — cosmetic). Prefer a terminal? `multitunnel gui` does
the same and keeps the console for log output; no administrator rights are
needed for the usual per-user system-proxy writes (expect the SmartScreen
"unknown publisher" warning for the unsigned binary either way).

> v0.3.0 note: in the first release the bare launch defaulted to a `tray`
> pointer that printed one line and exited — a double-click looked like
> "nothing happens". v0.3.1 made the GUI the default, and any start failure
> without a usable console now shows a MessageBox instead of dying silently.

> v0.9: the window now draws its OWN title bar (Chromium-style, blended
> into the page — no native chrome). The window/taskbar icon, the title
> bar and the tray icon all carry your logo. A tray icon lives in the
> notification area whenever the app runs: left-click it to reopen the
> window, right-click it for Quick Settings (connect/disconnect, server
> switch, exit). Want the ✕ button to hide into the tray instead of
> quitting? Turn ON "keep running in the tray when closed" under
> Settings → Window & tray (off by default — closing really closes).
>
> v0.10: the tray icon is state-aware — the colored logo while connected,
> a monochrome version while not — and hovering it shows the live
> download/upload speeds plus the session totals. Right-clicking the
> title bar opens a window menu with "Always on top" (also under
> Settings → Window & tray), Minimize, Maximize/Restore and Close.
>
> v0.11: the title bar carries the release version next to the app name
> and the live global download/upload speeds on its right side, and the
> Logs screen gained floating jump-to-top/bottom buttons plus an
> Auto-scroll toggle (on by default — it keeps the newest line in view).

> v0.12: the tray tooltip is now three lines (app name + version, session
> totals, live speeds), the tray/taskbar icons are transparent with a
> bigger mark, and Settings gained a full accent COLOR WHEEL plus a
> System / Light / Dark appearance mode (System follows the OS).
>
> v0.13: servers can be EDITED after the fact (Servers → Edit: name,
> remark, address, port, UUID and the REALITY fields), the exit-IP check
> and a new Speed test work even while DISCONNECTED (they spawn a
> temporary probe tunnel through the active server), Settings gained a
> KILL SWITCH (fail-closed: if the tunnel dies on its own, the system
> proxy blocks traffic instead of silently going direct) and a
> DIAGNOSTICS mode that writes one paste-ready support log file
> (connection lifecycle + engine output, credentials redacted).
>
> v0.14: adding a second server and switching to it while connected no
> longer kills the tunnel until restart (lingering proxy connections are
> force-closed at shutdown and busy listener binds retry briefly);
> throughput/stability parity work (TCP_NODELAY on every carrier leg,
> coalesced ACKs, batched carrier writes, honest per-carrier RTTs, no
> more probe blackouts on the only link); Settings → Network gained a
> **QoS FAIR SHARE** toggle — when two sites race for a loaded tunnel,
> each gets an equal share instead of one download hogging everything
> (flips live, no reconnect); the Status tab's exit-IP and speed-test
> cards merged into one compact **Exit & speed** panel.
>
> v0.15: the Exit & speed panel splits into two columns — exit-IP
> outputs on the LEFT, speed-test outputs on the RIGHT; after a download
> test concludes a **Test upload speed** button appears (result in the
> right column); every link shows **which adapter it goes through**
> (`via <adapter>`); Settings → Diagnostics' **Open log folder** works
> whether the mode is on or off (and a diagnostics toggle persisted ON
> writes again after a restart); the app icon fills its tile — the
> glyph grew ~24% in the tray.
>
> v0.16: the **Open log folder** button works on real Windows again —
> the old spawn hit os error 50 (a GUI-subsystem binary's null handles
> inherited by explorer.exe); it now opens via ShellExecuteW and any
> failure says exactly what was tried. Settings has a **Reset all
> settings to defaults** card (two-click confirm; servers and routing
> rules are kept). Also: stale log files are swept after 7 days at
> startup, the window size is remembered across restarts, and the merge
> daemon's WAN sockets use 1 MiB buffers for high-bandwidth carriers.
>
> v0.17: **bonded links self-heal** — when a tether or Wi-Fi adapter
> re-addresses, the engine regenerates its config from the adapter's
> current address (no more minutes of dials pinned to the old address
> while the link looks alive), and three bind failures in the engine's
> output force an instant respawn. The **link health probe now pushes
> real payload through the tunnel** — a dead data path flips the link
> red within one probe cycle instead of showing green. UI: the
> connection button labels the action it will perform, server cards
> keep actions on their own row, and content stays inside its card on
> narrow windows.
>
> v0.13.1 (Copilot code-review round): kill-switch hardening — the
> black-hole port is owned BEFORE the proxy points at it, the proxy
> hand-off is serialized with disconnect, a failed restore keeps the
> block and retries, and a stale ownership flag can no longer disable a
> pre-existing proxy; diagnostics now redact URL credentials, reconnect
> a live session when enabled (so engines log at debug) and revert the
> toggle if the log file cannot be created; exit-IP/speed probes only
> ride a live session that belongs to the selected server and offline
> probes use the top-priority bonded adapter; the Edit dialog rejects
> port 0 and invalid REALITY fields.

**SMOKE TEST — this is the first time the GUI binary runs on real Windows.**
The development sandbox is Linux; the window has been cross-compiled and
unit-tested, never displayed. Do not walk away after launching it — verify
each point below before calling it working:

1. The Material You window opens (Connect dashboard, Servers, Routing,
   Settings screens in the left rail).
2. The theme renders with the baseline purple seed; Settings → theme seed
   and dark mode change it live.
3. Closing the window exits the app cleanly (no lingering
   `multitunnel`/`xray` processes in Task Manager).

## Step 3 — import your server and connect (about 1 minute)

1. Open the **Servers** screen, paste the `vless://` link from step 1 into
   the import field — a preview shows the protocol/endpoint before you
   add it — and add it. (CLI equivalent: `multitunnel profiles add
   "vless://…"` then `multitunnel profiles use <tag>`.)
2. Flip the **connect switch** on the dashboard. First connect downloads
   the engine (progress in the log pane), then brings the tunnel up:
   state flips to `Connected`, the link health line appears, and browsing
   goes through the tunnel (system proxy set to `127.0.0.1:10809`).
3. Browse to any site to confirm; on the **Routing** screen note the stock
   rules — private/LAN CIDRs go direct, so local devices keep working.
4. Flip the switch off — the state returns to `Disconnected` and the
   system proxy is cleared (Settings > Network > Proxy if you want to see
   it).

If anything fails, the dashboard log pane (and `multitunnel profiles list`
from a terminal) is the first stop for clues.

## Step 4 (optional) — multi-server profiles and bonding

- Add as many `vless://` links as you like on the Servers screen and switch
  the active profile with one click — or with the server dropdown on the
  Status tab (switching while connected reconnects automatically).
  Latency tests run per profile from the Servers screen.
- The data plane bonds multiple links in-process (merge policy in
  Settings: **balanced by default** — every new connection goes to the
  adapter carrying the least traffic RIGHT NOW, so a big download stops
  hogging one NIC and the spread evens out by BYTES; `priority` fills
  the adapters in the order you set on the Adapters tab — #1 takes
  everything until its bandwidth saturates, then the overflow spills to
  #2, and so on; `round-robin` alternates by connection count;
  `failover` keeps everything on the first healthy adapter;
  `lowest-latency` picks the lowest-RTT adapter per connection). Since
  v0.8 saturation is measured DIRECTLY — each carrier's 1 s PING
  reports the bytes/s that path actually delivered, and scheduling
  compares offered vs delivered — so when one adapter hits its maximum
  bandwidth the excess traffic moves to the remaining adapters within
  seconds (and comes back when the bottleneck clears). The
  legacy external net-merge tool is no longer needed; see the appendix
  if you used it with v0.2.
- Every adapter row on the Adapters tab has an arrow (▸) that expands a
  live per-interface traffic graph — and since v0.6.1 the same graphs
  live on the Status tab: press an ADAPTER'S NAME on the page below the
  connection frame to expand its chart (since v0.7.1 that page scrolls
  as ONE — the wheel moves the exit card, the carrier rows and every
  adapter together, and the combined graph fills the free space inside
  the connection frame itself). The same two color-coded lines as the
  Status graph (down = primary, up = tertiary), so you can SEE which NIC
  carries what. The ORDER of the ticked adapters (reorder with ↑/↓) is
  the adapter priority used by the `priority` policy. Upgrading from
  v0.6.x? The stock merge policy migrates to balanced automatically
  (Settings shows it; pick `round-robin` there if you want the old
  behavior).

## Step 5 (optional) — stream bonding: one connection, split across adapters

Per-connection spreading (Step 4) sends each TCP connection down ONE
adapter. Stream bonding (v0.5) goes further — exactly what the net-merge
promise means at stream granularity: the system sends and receives as if
it used one connection, the BYTES of every connection are split across
the bonded adapters, and the server merges them into single requests
again. Reverse traffic is split the same way back.

1. On the VM, install the merge daemon (one command, downloads the
   release binary and registers a systemd service):
   `sudo ./server/setup-merge-daemon.sh`
   (it listens on 127.0.0.1:7443 — loopback only, never exposed).
2. On the VM, make sure the Xray server ALLOWS dialing that loopback
   port: `sudo ./server/setup-xray-reality.sh` (idempotent — an existing
   install is patched in place with the freedom `finalRules` allow,
   credentials untouched). Required since Xray 26.x: the freedom
   outbound blackholes loopback targets dialed from VLESS by default,
   and without the allow every stream-bonding carrier silently dies
   while per-connection keeps working.
3. In MultiTunnel: Settings -> Advanced -> bonding mode = "stream"
   (leave the merge port at 7443 unless you changed it on the VM — it
   must match the daemon AND the Xray finalRules allow).
4. Adapters tab: tick the adapters to bond, Apply, connect.

The Status tab then shows one row per bonded adapter (carrier) with live
RTT and byte counters, and the log names each carrier's verdict at connect
(`INFO  carrier <name>: live` / `WARN … down (<reason>)`) — a dead adapter
is never silent. Since v0.6.2 a carrier is only reported live after it
PROVED the round trip with a PING/PONG through the merge daemon (Xray's
SOCKS listener answers "connected" before the upstream exists — a
dialed-but-unproven carrier would otherwise silently swallow bytes). If
no carrier proves itself, MultiTunnel logs `stream bonding unavailable`
(with the likely fix) and falls back to per-connection spreading — the
tunnel never goes down because of a daemon problem. A carrier that dies
mid-stream (Wi-Fi drop) is replayed on the surviving carriers: no bytes
are lost.

## Step 6 — verify your exit (the Status tab's Exit identity card)

"Check exit IP" answers the classic "which server am I actually exiting
through?" question in one click: it rides the live tunnel and shows the
exit IP, its country/city/ISP, and a verdict.

- `single hop — the exit IS your server` — the exit matches your profile's
  endpoint. There are no hidden hops: MultiTunnel adds none, ever.
- `extra egress hop` — the exit differs from your server. This is NOT a
  MultiTunnel hop: it means the server's OWN outbound egress goes through
  something else (typically a VPN on the VM, e.g. ProtonVPN — see the
  appendix below). If the exit ISP is not what you expect, check the VM.

The bandwidth graph above it plots the last two minutes of combined
inbound/outbound throughput, one sample per second, with a color-coded
legend (down = primary, up = tertiary) and current rates at the top
right; it lives in a fixed-height card that scales with the window
width (Task Manager style), so the exit result and the graph can never
collide — and since v0.6.1 it renders correctly on HiDPI displays
(125%/150% Windows scaling) too.

## Step 7 (optional) — exclusions: let selected traffic bypass the tunnel

The Routing tab is the rule table (first match wins, actions proxy /
direct / reject). To import a bypass list like in v2rayN:

1. Put your exclusions in a text file — one domain, IP or CIDR per line,
   `#` comments allowed:

       # corporate + local stuff rides the direct connection
       example.com
       .corp.example.org
       10.20.0.0/16
       192.168.50.7

   A v2rayN routing-rules JSON (`{"routing":{"rules":[...]}}`) works too.

2. Routing tab -> "import exclusions" -> type the file path -> Import.
   The entries join the draft as `direct` rules; press **Apply**.

3. Matched traffic now connects directly (no tunnel); everything else
   keeps riding the bonded tunnel. A live session picks the rules up on
   the next reconnect. CLI equivalent:
   `multitunnel routing import C:\path\to\list.txt`.

Which adapter carries which connection is the merge policy's job
(Settings -> Network): `balanced` (default) sends each new connection to
the least-loaded adapter, and `priority` fills the Adapters-tab order —
#1 until its bandwidth saturates, then #2. Since v0.8 both policies are
capacity-aware: each carrier's measured delivery rate (reported on the
1 s PINGs) decides when a path is full, so excess traffic spills to the
remaining adapters within seconds. To split ONE connection
across both adapters at the same time, use bonding mode `stream`
(Step 5).

## Appendix — the legacy v0.2 path (config.json + tray)

The v0.2 commands still work and are documented in the README. The short
version:

1. `copy config.example.json config.json`, paste the `"server"` block from
   the server script over the existing one (all six values), save.
2. Put `xray.exe` (from the official Xray-core Windows zip) at
   `bin\xray.exe` with `geoip.dat`/`geosite.dat`, or run `multitunnel
   import "vless://…"` to fill the server fields from the share link.
3. `multitunnel doctor` from an elevated terminal — every line should read
   `[ ok ]` (a `[warn]` on elevation only means the terminal is not
   elevated; a net-merge failure only matters if you use external
   net-merge bonding — install it from
   https://github.com/net-merge/net-merge next to `multitunnel.exe` and
   start `net-merge tray` once, or set `"netMerge": { "enable": false }`).
4. `multitunnel-tray.exe` is the notification-area app; `multitunnel
   connect` is the headless equivalent (Ctrl+C detaches with the system
   proxy still set — the next connect self-heals it).

## ProtonVPN on the VM (no action needed)

If the VM's own internet egress is routed through ProtonVPN, nothing changes
for the tunnel: your client connects to the VM's external IP on port 8443,
and xray's `freedom` outbound simply follows the VM's default routing — into
the VPN, if that is where it points. Server-side VPN rotation (or the VPN
being down entirely) is invisible to the client: the tunnel endpoint does
not move, and the client never notices.

## Where to go next

- README.md — architecture, design rationale, full config and CLI reference.
- The dashboard log pane and `multitunnel doctor` are the first stops
  whenever something misbehaves.
- Server side: `systemctl status xray` / `journalctl -u xray -f` on the VM.
