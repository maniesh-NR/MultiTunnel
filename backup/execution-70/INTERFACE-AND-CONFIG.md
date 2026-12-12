# Execution 70 — Compression: Interface, Configuration & Telemetry Design

Status: DESIGN STUDY ONLY. Production implementation is unauthorized
(E70 amendment: `COMPRESSION_PRODUCTION_IMPLEMENTATION_AUTHORIZATION = NO`,
no wire-protocol change, no new production dependencies). This document
specifies how a future, separately authorized implementation would fit the
existing MultiTunnel conventions, so the feasibility verdict can be judged
against a concrete, implementable interface — not a mock-up.

All file/line references are to the E69 baseline tree
(`C:\Users\Maniesh\multitunnel-69-reliability`, main `ddd2894`, v0.20.0).

---

## 0. Ground rules inherited from the existing codebase

These are not negotiable in the design below; they are the patterns every
new setting in E69/S21/S19 followed:

1. **Settings live in `SettingsView`** (`crates/mt-service/src/lib.rs:757`),
   serialized to `settings.json` via `SettingsFile`
   (`src/real_service.rs:620`). Every field added after v0.3 carries
   `#[serde(default)]` or `#[serde(default = "fn")]` so old files load
   unchanged — the **D8 version-free migration** (see the comments on
   `close_to_tray` `:810`, `kill_switch` `:822`, `qos_fair` `:849`, and the
   E69 fields `engine_log_max_bytes` `:866`, `engine_log_retained` `:871`,
   `listener_max_conns` `:876`).
2. **`Default for SettingsView` must equal the serde defaults exactly**
   (`lib.rs:991-1032`, pinned by the test
   `settings_defaults_match_serde_defaults`). A field whose
   `Default` value differs from what an absent key parses to will fail
   that test and silently change behavior on upgrade.
3. **Stringly-typed enums, parsed by the service.** `merge_policy`,
   `bond_mode`, `log_level`, `theme_mode` are `String` fields with a
   fixed whitelist; `RealService::set_settings` rejects unknown values
   (`real_service.rs:2120-2133` precedent: unknown log level / bond mode /
   merge policy → `Err`). The GUI owns display labels; the service owns
   validation. Compression follows the same split.
4. **GUI saves are immediate and unconditional.** Every settings control
   in `crates/mt-app/src/app.rs` mutates `app.settings` and calls
   `save_settings(self.settings.clone())` (`app.rs:1341`), which runs
   `svc.set_settings(s)` as a Task and reports via `SettingsSaved`.
   There is no Apply button on the Settings screen (the Adapters screen
   draft/Apply idiom is the exception, because adapter selection is
   restart-affecting and machine-specific). Numeric fields go through
   `advanced_port_field` (`app.rs:1279`) / `advanced_number_field`
   (`app.rs:1307`, E69): parse-apply-save, invalid input reported in the
   settings status line and **not** persisted, downstream values clamped
   again at apply time (E69 review P2-7: retained ≤16, listener cap
   ≤100_000, `app.rs:2256,2266`).
5. **Live vs reconnect behavior is decided in `set_settings`, per field.**
   Precedents, in order of increasing invasiveness:
   - *Live flip, no reconnect* — `qos_fair` (D30 §3): the scheduler is
     always attached at session build with an atomic enabled flag;
     `set_settings` flips it on the attached session
     (`real_service.rs:2255-2276`) and only logs. Nothing in the data
     plane changes shape.
   - *Reconnect if connected* — data-plane fields (`dataplane_changed`,
     `real_service.rs:2156-2161`): ports, `allow_lan`, `bond_mode`,
     `merge_port`, `merge_policy`. `set_settings` disconnects and
     reconnects after persist (`:2244-2254`), with a LogLine naming the
     reason.
   - *Session-build only* — `listener_max_conns` (E69): read once in
     `connect_flow` and handed to the builder
     (`ProxyServer::with_max_conns`, `real_service.rs:1213`,
     `crates/mt-net/src/server.rs:251`). Changing it persists but does
     not disturb a live session; it applies next connect. The GUI offers
     no "applies on reconnect" note today — §3 below proposes one,
     because compression cannot afford that silence.
6. **Session build reads settings fresh from disk** at the top of
   `connect_flow` (`real_service.rs:1061`), refreshes shared cells
   (engine log level/rotation `:1065-1078`), builds links via the
   factory, optionally builds the stream-bond candidate
   (`BondOutbound::with_policy` + `ensure_carriers`, `:1164-1204`, with
   honest per-carrier LogLines and per-connection fallback), then builds
   `ProxyServer` with builder methods (`:1208-1220`). A compression
   implementation slots into exactly this sequence (§6).
7. **GUI rows are small local functions** inside the screen function:
   `port_field`/`number_field` (`screens.rs:2477,2500`) are `Row`s with a
   fixed 210 px label, an optional `help_icon`, and a 110 px input.
   Toggler rows are `row![toggler(...).label(...).size(28.0)
   .on_toggle(...).style(t3::switch(s)), help_icon(...)]` with a
   following body-sized explanatory `text(...)` (see `qos_fair` at
   `screens.rs:2406-2433`, `allow_lan` at `:2716-2730`). Pick-list rows
   are `text(label 210px) + help_icon + pick_list(...).width(190)
   .padding(6).style(t3::pick_list_style(s)).menu_style(t3::menu_style(s))`
   (`bond_mode_row` `:2646-2666`, `log_level_row` `:2667-2686`).
   Section cards are `column![section_heading(app, "..."), ...].spacing(10)`
   inside the Settings page scrollable; `Reset` card uses a two-click
   arm (`ResetSettingsPressed`, `app.rs:1860-1900`) and
   `SettingsView::default()` as the single stock source.

---

## 1. Settings → Advanced → Tunnel Performance → Tunnel Compression

### 1.1 Placement

The owner requirement is Settings → Advanced → **Tunnel Performance** →
**Tunnel Compression**. In the current GUI the Advanced card is one
`column!` headed `section_heading(app, "Advanced")`
(`screens.rs:2687-2805`) inside the Settings page. The design inserts a
new sub-section **inside that card, after the E69 reliability rows**
(`number_field` rows for engine-log caps and listener cap,
`screens.rs:2713-2715`) and before the `allow_lan` toggler row:

- a `card_heading(app, "Tunnel Performance")` divider (title_s role,
  `theme.rs:759`) to satisfy the named hierarchy without restructuring
  the page — Settings currently has exactly two heading levels
  (`section_heading` per card, `card_heading` unused on this screen);
- immediately under it, the compression block headed
  `card_heading(app, "Tunnel Compression")`, built as its own local
  `let compression_card = column![...]` in the same style as
  `port_exclusion_card` (`screens.rs:2521`), then pushed into the
  Advanced column. Keeping it a separate local keeps the diff reviewable
  and lets the block be conditionally assembled (§1.3).

No new screen, no new navigation entry. The block is part of the
existing Settings scrollable; nothing growable-with-Fill is introduced
(D22 stable-container rule, D24).

### 1.2 Row-by-row layout (top to bottom)

**Row 1 — Master toggle (default OFF).**
`row![toggler(app.settings.compression_enabled).label("compress tunnel traffic").size(28.0).on_toggle(Message::CompressionToggled).style(t3::switch(s)), help_icon("...", app)]`
— verbatim the `qos_fair`/`allow_lan` idiom (`screens.rs:2407-2411`,
`:2717-2721`). New `Message::CompressionToggled(bool)` in `app.rs`,
handled exactly like `QosToggled` (`app.rs:2417-2420`): set the field,
`save_settings`. The settings field is named `compression_enabled`
(§7) — "enabled" matches `qos_fair`'s bare-bool style while staying
unambiguous next to the mode/algorithm fields.

**Explainer paragraph** under the toggle, body_s / `on_surface_variant`
(the `qos_fair` caption style, `screens.rs:2422-2433`):

> off (default): tunnel traffic is sent exactly as today — no
> compression, no negotiation, nothing changes on the wire. on: the
> client offers compression to the server at connect time and both
> sides must agree before any compressed byte is sent (see the status
> lines below). Compression only ever applies where both ends are
> MultiTunnel endpoints that negotiated it; everywhere else traffic
> stays uncompressed and the negotiated-state line says so.

**Row 2 — Mode selector.** A `pick_list` row in the `bond_mode_row`
idiom: fixed 210 px label `"strength mode"`, `help_icon`, pick list over
`COMPRESSION_MODES = ["automatic", "manual"]` with display labels
**Automatic / Adaptive** and **Manual**. Proposed constants in `app.rs`
next to `BOND_MODES`/`LOG_LEVELS`, values `"automatic"` / `"manual"`
following `bond_mode`'s stored-string convention. Message:
`CompressionModePicked(String)`, handled like `BondModePicked`
(`app.rs:2281-2284`). Caption under the row:

> automatic (default): the endpoints pick algorithm and strength per
> connection from measured effectiveness, payload size and CPU
> headroom, inside benchmark-approved bounds. manual: you pick the
> algorithm and strength below; the negotiated result is shown — the
> server may still refuse or substitute (see below).

**Row 3 — Algorithm selector (Manual mode only; §1.3 for Automatic).**
Same pick-list idiom, label `"algorithm"`, options
`COMPRESSION_ALGORITHMS` = `["automatic", "lz4", "lz4hc", "zstd",
"snappy", "deflate", "brotli", "lzma2"]`, display labels
**Automatic, LZ4, LZ4 HC, Zstandard, Snappy, DEFLATE, Brotli,
LZMA/LZMA2** — each non-Automatic entry suffixed
`" (candidate)"` in the *description panel* (§1.4), not in the pick
list itself (pick-list width is fixed at 190 px in this idiom; the
candidate marking belongs to the descriptive text, exactly as the
bond-mode caption carries its prerequisites). Message:
`CompressionAlgorithmPicked(String)`.

Critical honesty constraint (owner req. 3): the pick list may only ever
contain codecs that are **benchmark-approved for production** in a
future implementation. Until E70's benchmark gate approves a codec, the
production pick list contains only `automatic` … — but this is a design
document, so the full candidate list is specified here and the
implementation gate (§9, open decisions) decides which entries ship.
The GUI must never present a codec as available that the negotiated
endpoint cannot decode (§6).

**Row 4 — Strength slider + numeric twin (Manual mode only).**
`row![text("strength") 210px, help_icon(...), slider(0.0..=100.0, value, Message::CompressionStrengthChanged).step(1.0).width(Fixed(220)), text_input("50", &value.to_string()).on_input(Message::CompressionStrengthTextChanged).width(Fixed(60)), text(band_label)]`
plus the Fastest/Balanced/Strongest captions. Full slider design in §2.
The numeric twin reuses the `advanced_number_field` discipline
(parse-apply-save, empty = default 50, clamp 0..=100 at apply time,
invalid input → settings status line, not persisted).

**Row 5 — Algorithm description panel.** A tonal sub-card
(`container(...).style(t3::card(s, s.surface_container_low))`, the
`port_exclusion_card` container style) under Rows 3–4, content in §1.4.
Always visible when the master toggle is ON (it is the primary
education surface); when OFF it collapses to one `hint_text` line
"turn compression on to compare codecs" (§1.3).

**Row 6 — Expandable comparison table.** A text-button row
`m3_button(if open {"▾ compare codecs"} else {"▸ compare codecs"}, true, ButtonKind::Text, Message::CompressionCompareToggled, app)`
— the ▸/▾ disclosure idiom is D20's per-adapter expansion precedent
(no icon font in a zero-dep build). The required state bit
(`app.compression_compare_open: bool`, default `false`) lives on `App`
next to the other ephemeral UI state; it is **not** persisted (pure
view state, like `reset_armed`). Expanded table design in §1.5.

**Row 7 — Requested vs negotiated readouts.** Two `metadata_text` +
value rows, always rendered (they are the honest-state surface):

- `requested: <mode> / <algorithm> / <strength>%` — derived purely from
  `app.settings` (local, no service call).
- `negotiated: <effective algorithm + strength | uncompressed (legacy) | not connected>` — from a new `CompressionStatus` block in
  `StatusSnapshot` (§8), refreshed on the existing 1 s status poll
  (`refresh_status`, `app.rs:1419`). When disconnected:
  "negotiated: — (not connected)".

**Row 8 — Server-compatibility indicator.** One line, colored by
verdict using existing text helpers: `success_text` (primary) when the
peer advertised compression support, `warning_text` (tertiary, the
D35-approved warning role) when it did not, `hint_text` when unknown /
not connected. Copy examples in §6.3. No new colors.

**Row 9 — Reconnect-required indicator.** Visible only when the
requested state differs from the negotiated state *because of a change
made while connected* (§3): `warning_text` "applies on next reconnect —
disconnect and reconnect to renegotiate" + a `m3_button("Reconnect now",
..., ButtonKind::Outlined, Message::CompressionReconnectNow, app)` that
rides the existing connect toggle path (the same disconnect→connect
sequence `set_settings` uses for data-plane changes,
`real_service.rs:2252-2253`; the GUI-side equivalent is
`Message::ConnectToggle` — reuse it, do not invent a second restart
path).

**Row 10 — Security warning.** `warning_text(app, "...")` (tertiary,
`theme.rs:809`), always visible while the master toggle is ON, draft
wording in §1.6.

**Row 11 — Restore-defaults behavior.** No new button. The existing
Reset card (`SettingsView::default()` via `ResetSettingsPressed`,
`app.rs:1867-1900`) automatically restores the compression fields too,
because `Default` carries compression OFF (§7) — provided the Reset
caption is extended by one clause ("…compression off…"), the same edit
any new defaulted field requires. There is deliberately **no**
per-feature "reset compression" button: the project has exactly one
reset surface, and a second one would diverge from it.

### 1.3 Subordinate-control deactivation when OFF — the iced 0.13 problem

Owner req. 1: *OFF = subordinate controls visually deactivated, prefs
preserved.* The existing code has **no precedent for deactivating a
composite group**, and iced 0.13's widgets are uneven here (verified
against the vendored/crates.io `iced_widget 0.13.4` source):

| Widget | Disabled API in iced 0.13.4 | Evidence |
|---|---|---|
| `toggler` | yes — omit `on_toggle` | `toggler.rs:147-160` (`on_toggle_maybe`) |
| `text_input` | yes — `on_input_maybe(None)` | `text_input.rs:184-201` |
| `button` | yes — omit `on_press` renders `Status::Disabled` | project precedent D35 §6 (`theme.rs:705-708` comment) |
| `pick_list` | **none** — `on_select` is mandatory, no `on_select_maybe` | `pick_list.rs:190-212` |
| `slider` | **none** — `on_change` is a mandatory `Box<dyn Fn>`; no disabled state | `slider.rs:84-145` |
| `radio` | none — `on_click` mandatory | `radio.rs:139,172-184` |

So the two most important subordinate controls (mode pick list,
algorithm pick list, strength slider) **cannot be disabled in place**.
Two candidate idioms:

(a) *No-op callbacks + dimmed style.* Build the real widgets with
closures that return a dummy message the `update()` ignores while OFF.
Rejected: a `pick_list` with a no-op `on_select` still opens its menu —
the user can open it, pick, and watch nothing happen. That is worse
than honest absence, and it teaches users the control is broken.

(b) **Render non-interactive placeholder rows when OFF (chosen).**
When `compression_enabled == false`, Rows 2–4 render as plain
`row![text(label).color(disabled_color), metadata_text(app, current_value)]`
— i.e. the `port_field` label geometry with the value as greyed text
instead of an input. `disabled_color` reuses the existing M3
approximation already in `theme.rs`: `state_layer(s.surface,
s.on_surface, StateLayer::Pressed)` (the `disabled_container` helper,
`theme.rs:183-185`) — the same blend M3 disabled buttons use here.
The stored preferences stay visible (satisfying "prefs preserved" and
making OFF→ON lossless and observable), nothing is clickable, and the
layout is stable (rows never jump when toggled — the D22
stable-container rule).

Defense in depth: the `update()` arms for `CompressionModePicked`,
`CompressionAlgorithmPicked`, `CompressionStrengthChanged` additionally
early-return `Task::none()` when `!app.settings.compression_enabled`,
so a stale/queued message can never mutate prefs while OFF (the same
stance as the `reset_armed` guard discipline, `app.rs:1350-1352`).

When ON but in Automatic *mode*, Row 3 (algorithm) and Row 4 (strength)
are likewise replaced by their placeholder rows showing
`"automatic"` / `"automatic (was 50%)"` — the stored manual prefs remain
visible and untouched, which is exactly owner req. 5's *"four
independent auto/manual combinations"* with no destructive coupling
between the mode switch and the stored manual values.

`help_icon` stays enabled in all states (it is a hover container, not a
button — `theme.rs:702-712`); in the OFF state its tooltip is the
normal text. Tooltip copy must state it is hover-only (D35 §3).

### 1.4 Algorithm description panel contents

One shared panel component, content selected by the current algorithm
pick (or, in Automatic mode, by the *negotiated* algorithm once
connected, falling back to "Automatic" copy). Static copy lives in
`mt-app` next to `BOND_MODES` (a `&[(&str, &str, &str)]` table of
value/label/description, mirroring `MERGE_POLICIES`), because — like
`merge_policy` labels — descriptions are presentation, not service
state. Fields per codec (owner req. 4), qualitative now, with an
explicit measured-data slot:

1. **One-line potential summary** — e.g. LZ4: "Fast, modest ratios —
   good enough when every byte saved is cheaper than the CPU spent."
2. **Compression speed / decompression speed** — qualitative band
   (Very fast / Fast / Moderate / Slow) + `measured: —` placeholder.
3. **CPU cost, memory cost** — qualitative band + placeholder.
4. **Latency profile** — per-block only (this design compresses
   independently-decodable blocks, §4), so: "adds ≈ one block pass;
   no cross-block buffering" + placeholder for p50/p95 added delay.
5. **Strength range** — the normalized→codec table bounds (§2), e.g.
   "levels 1–9 (default 6); UI exposes levels 1–7 only".
6. **Recommended workloads** — text search, logs, HTML/API JSON,
   binaries; and **not recommended**: already-compressed media,
   encrypted blobs, random data (bypass handles these, §5).
7. **Limitations** — dictionary/window behavior per block, worst-case
   expansion bound, decompression bomb surface (output cap, §4.3).
8. **Live-traffic suitability** — Suitable / Conditional / Avoid for
   interactive use, with the reason tied to strength ceiling (§2).
9. **Measured MultiTunnel data** — a single line, rendered from a
   compile-time table filled by E70 benchmarks:
   `measured (E70, 16 KiB blocks, <workload>): ratio ×0.62 · comp 410 MB/s · decomp 1.1 GB/s · +0.4 ms p50`.
   Until benchmarks land it renders
   `measured: not yet measured on MultiTunnel — figures above are qualitative`.
   **Never** fill this line with upstream README numbers (owner req. 4:
   *never misrepresent upstream benchmarks as measured*).

Candidate marking: codecs not yet benchmark-approved carry a final line
`status: candidate — pending E70 benchmark approval; not offered to
peers until approved` in `hint_text`. Approved codecs drop the line.

### 1.5 Expandable comparison table

A `column!` of rows when expanded, one row per candidate codec, columns:
`Algorithm | Compressionspeed | Decompression speed | Ratio potential | CPU | Memory | Best for | Live traffic`.
This is a text-row table (the project has no table widget; the Routing
screen's rule rows, `screens.rs:1742-1761`, are the nearest precedent —
label + pick_list per row). Implementation: header row of
`metadata_text` cells at fixed widths (longest cell drives the widths,
e.g. 110 px algorithm / 90 px speeds), then one row per codec with
`small_metadata_text` cells, all widths `Length::Fixed` so the table
does not reflow the Settings column. The currently picked algorithm's
row is rendered with `primary_text` (the selected-row emphasis the
Adapters screen uses for bonded rows). A footnote line:
`qualitative bands pending E70 measured data — see per-algorithm panel`.

### 1.6 Security warning — draft wording (owner req. 8)

Rendered with `warning_text` while ON; also folded into the master
toggle's `help_icon` tooltip. Draft (final copy is an implementation
task, wording decisions flagged in §9):

> Compression warning: compressing traffic can reveal information
> through the *length* and *compressibility* of what you send — an
> observer who can influence or guess parts of your traffic may infer
> the rest from how well it compresses. Encrypted or already-compressed
> traffic (most HTTPS, media, archives) gains little or nothing here;
> the incompressible-data bypass sends it uncompressed and is a
> performance feature only — it is **not** side-channel protection.
> Leave compression off for traffic where adaptive attackers matter.

`help_icon` version (shorter): "Compression can leak length/
compressibility side channels; the incompressible bypass is not
side-channel protection. Encrypted traffic usually gains nothing."

---

## 2. Strength slider mapping design

### 2.1 Widget choice (iced 0.13.4, verified)

An iced `slider` exists (`iced_widget::slider`, `slider.rs`) — it is
**not** vendored-patched (only `iced_graphics`/`iced_tiny_skia` are,
D21), and `mt-app` does not enable iced's `advanced` feature
(`crates/mt-app/Cargo.toml:15-18`: `tokio`, `tiny-skia`, `canvas`,
`image-without-codecs`), so only the public `slider(...)` constructor
and `.step()/.shift_step()/.on_release()/.style()` API is available —
which is all this design needs.

Keyboard reality (D35/UI-25 applies in full): the 0.13.4 slider has **no
focus and no Tab traversal**. Its keyboard support is hover-gated —
`ArrowUp`/`ArrowDown` adjust by `step` only while the cursor is over
the widget (`slider.rs:387-401`), plus `Shift` for the coarse step
(`shift_step`, `slider.rs:266-271`) and Ctrl+Cmd/Ctrl-click reset to
`.default()` (`slider.rs:338-341,147-153`). The design therefore
treats the slider as a mouse/hover-pointer control and ships the
paired numeric `text_input` (§1.2 Row 4) as the typed/keyboard path.
Full keyboard accessibility is **not claimed** (D35 §2) — Tab order,
focus rings and accessible names remain absent until an iced ≥0.14 /
AccessKit upgrade. This limitation must be stated in the GUI help text,
not discovered by users.

Save discipline: `slider` fires `on_change` continuously while
dragging. Persisting on every tick would hammer `set_settings`
(which rewrites `settings.json` and re-validates). Use the widget's
own split: `on_change` updates only the *draft* (`app.settings` field
+ status-line `nn%` readout, no Task), `on_release(Message::
CompressionStrengthCommitted)` performs the single `save_settings`.
The numeric twin uses the `advanced_number_field` parse-apply-save on
each input message (empty = 50, the stored default; parse failure →
status line, no save). Both write the same normalized `u8 0..=100`.

### 2.2 Normalized 0–100 % → per-codec parameter tables

The stored value is always the normalized percentage
(`compression_strength: u8`, default 50). Mapping to codec levels is a
pure function in the (future) compression module, applied identically
by client compressor and — for negotiation — capped by the server (§6).
Tables below are **proposals bounded by benchmark approval**: E70
benchmarks (owner req. 11: full strength ranges, non-monotonicity
allowed) fill the `→` columns; the GUI never exposes a level the
benchmark gate has not approved, and **100 % never means the codec's
absolute maximum** — the top of each table is the approved ceiling
(typically well below the codec's extreme levels, whose CPU/latency
costs are disproportionate). Nonlinearity is allowed and expected:
breakpoints cluster where ratio actually moves.

Labels: `0–24 Fastest · 25–74 Balanced · 75–100 Strongest`, rendered
beside the numeric value (`50% — Balanced`). The labels describe the
*band*, the number the exact position.

| Codec | Param | 0% (Fastest) | breakpoints → codec level | 100% (Strongest, approved ceiling) |
|---|---|---|---|---|
| LZ4 (frame/block API) | acceleration / level | acceleration=1 (fastest) | 0–49: acceleration 2→1; 50–100: LZ4 HC levels 3,5,7,9 | LZ4 HC 9 (codec max 12 — **not** exposed) |
| LZ4 HC only | level 1–12 | 1 | 0–24→1, 25–49→3, 50–69→5, 70–89→7, 90–100→9 | 9 (12 reserved) |
| Zstandard | level −7…22 | 1 (23–22k MB/s deskew) | 0→1, 25→3, 50→7, 75→13, 90→16 | 19 (22 deliberately excluded: minutes-scale worst cases) |
| Snappy | (no levels) | — | single operating point; slider maps to *sampling effort* only (§5) — strength has no codec effect; panel says so | same |
| DEFLATE (zlib-ng/miniz) | level 0–9 | 1 | 0–24→1, 25–49→3, 50–74→6, 75–89→8, 90–100→9 | 9 (0 = stored is **not** a strength; it is OFF-equivalent and unreachable from the slider) |
| Brotli | quality 0–11 | 2 | 0–19→2, 20–39→3, 40–59→5, 60–79→7, 80–100→9 | 9 (10–11 excluded: multi-second MB-scale encodes) |
| LZMA2 (xz) | preset 0–9 (+`\|e` flag) | 1 | 0–24→1, 25–49→3, 50–74→6, 75–89→7, 90–100→9 (no `e` extreme flag) | 9 **without** `e` (≈ preset 9e real cost) |

Rules:

- **Lowest manual strength ≠ OFF.** 0 % in Manual mode still negotiates
  compression with the fastest approved level. OFF is only the master
  toggle (and the per-block bypass, §5, which is invisible to the
  peer's negotiated state). The descenders in the manual panel state
  this explicitly.
- Monotonicity is **not** assumed: E70 benchmarks may show ratio
  non-monotonic in level on real workloads; the breakpoint table is
  chosen from measured ratio/CPU/latency, and a level that measures
  worse than its neighbor on the approval corpus is skipped even if
  the codec offers it.
- Snappy (and any future level-less codec) is the documented exception:
  the slider remains visible (four-combination independence, owner
  req. 5) but its panel line reads "Snappy has no strength levels —
  this control affects sampling effort only." Hiding the slider for
  Snappy would silently couple algorithm choice to strength storage.

---

## 3. Effective-state timing: immediate vs session-boundary vs reconnect

### 3.1 The rule

> **Decoding requirements never change mid-session.** Whatever algorithm
> and parameters a peer may send is fixed by negotiation at
> connection/session establishment (§4, §6) and cannot change until
> the next establishment. Anything that would change *what the
> receiver must be able to decode* is reconnect-required. Anything
> that only changes *sender-side effort within the already-negotiated
> envelope* may be immediate.

This is the compression analogue of D30's QoS reasoning ("nothing in
the data plane changes") — except compression *does* change the data
plane's encoding, so most controls land on the reconnect side.

### 3.2 Per-control decision

| Control | Timing | Justification |
|---|---|---|
| Master toggle OFF→ON | **Reconnect-required** if connected (there is no negotiated state to apply to; the peer must be asked). If disconnected: applies at next connect, no indicator. | Turning compression on mid-session would require the peer to start decoding compressed blocks it never agreed to. |
| Master toggle ON→OFF | **Reconnect-required** if connected **and** negotiated ≠ uncompressed. | Existing in-flight/replay-map frames are compressed (§4.2); the receiver must keep decoding them until they drain. The safe, simple rule (mirroring `dataplane_changed` in `set_settings`, `real_service.rs:2156`): any change to a negotiated-visible field while connected triggers the standard disconnect→connect with a LogLine. Optimization (drain-then-switch per session) is explicitly rejected for v1: §4.2's replay invariants make it the highest-risk variant for the least benefit — a reconnect is ~seconds, a decode surprise is silent corruption. |
| Algorithm (Automatic→Manual pick, or manual pick change) | **Reconnect-required whenever it would change the negotiated algorithm.** In Automatic mode the pick is inert (negotiation decides) — but the stored pick still only takes effect at the next *mode-relevant* establishment, so the same indicator logic applies (§3.3). | Algorithm identity is the core of the negotiated envelope (§4.1). |
| Mode (Automatic ↔ Manual) | **Reconnect-required.** Switching to Automatic while connected must not let the sender start adapting algorithm/strength beyond the negotiated point; switching to Manual must not let it adopt the manual pick mid-session. | Mode governs who chooses the envelope; changing the chooser mid-session is an envelope change. |
| Strength (Manual slider) | **Reconnect-required** (negotiated strength is part of the envelope the peer budgeted CPU for). | A peer that negotiated "≤ level 3" and receives level 19 frames has had its CPU/latency budget violated — a decompression-DoS surface (§4.3). Strength *within* the negotiated codec is still decoder-visible effort, so it rides the same rule. |
| Incompressible bypass (§5), sampling, adaptive strength *within* negotiated bounds (Automatic mode) | **Immediate** — no reconnect, no negotiation. | The receiver already handles raw/stored blocks (they are the legacy encoding); bypass decisions are per-block sender-local and produce bytes decodable under every negotiated state including uncompressed. This is the only immediate class, and it is exactly the QoS-shaped one: an atomic flag/counters flip with no data-plane shape change. |

Implementation shape (mirrors the existing `set_settings` diffs): in
`RealService::set_settings`, compute
`compression_changed = file.settings.compression_* != settings.compression_*`
for the four fields, OR it into the existing `dataplane_changed`
condition (`real_service.rs:2156-2161`) — **but** only when the session
is actually negotiated-compressed or the turn-on case applies;
simplest correct v1: any compression-field change while `Connected`
reconnects, with LogLine `"tunnel compression settings changed —
reconnecting to renegotiate"`. The GUI-side indicator (Row 9, §1.2)
shows *before* the save completes its reconnect, i.e. the indicator is
the GUI's own requested≠negotiated diff (§3.3), so it renders even
during the brief window where the service is mid-restart. If the
service reconnects automatically (data-plane precedent), the indicator
clears itself when the new `CompressionStatus` arrives. The manual
"Reconnect now" button exists for the case where the user changed
prefs while connected and the service (future variant) chose
session-boundary semantics instead — see open decisions (§9). Default
v1 semantics: **service auto-reconnects like `dataplane_changed`**;
button present but normally already-satisfied. (Flagged for owner
confirmation, §9-Q2.)

### 3.3 Requested vs negotiated in the GUI

Three distinct values, never conflated (owner req. 1):

- **Requested** — `app.settings` fields (local draft = persisted
  value; this app has no unapplied settings draft outside Adapters).
- **Negotiated** — `CompressionStatus` from `StatusSnapshot` (§8):
  `{ state: Off|Negotiating|Active|Unsupported, algorithm, strength,
  direction_up, direction_down }` for the *current* session.
- **Mismatch** — derived in `screens.rs` view code only:
  `requested_effective != negotiated_effective` → Row 9 indicator +
  Row 8 verdict degrade to `warning_text`. The view never writes this
  back into settings; it is pure display derivation, like the theme
  mode caption (`screens.rs:2292-2299`).

Edge: while `Connecting`, negotiated renders
`"negotiating…"` (`hint_text`); the service must never report
`Active` before the peer's acceptance is processed (§6) — the status
field is written only by the negotiation completion path, not by
`connect_flow` optimism.

---

## 4. Algorithm switching granularity & replay interaction

### 4.1 Granularity decision

**Negotiate per connection/session (chosen default).** One algorithm +
one maximum strength per direction per *bond* (stream mode) or per
*link connection* (if a future per-connection placement is ever
authorized, §6.1) — fixed at establishment, immutable until the next
establishment. Rationale:

- The mt-bond frame header (`crates/mt-bond/src/frame.rs:8-17`, 24-byte
  fixed header: magic, version, kind, bond_id, session, seq, length)
  has **no codec field today**, and `VERSION = 1` is frozen for this
  execution (no wire change authorized). A negotiated-session design
  needs zero header change: codec identity lives in the negotiation
  exchange (§6.2), not per frame.
- Per-session negotiation composes with D31/D33 carrier generations:
  a respawned carrier inherits the bond's negotiated envelope; nothing
  per-carrier can diverge.
- Switch cost is a reconnect the user already understands (Row 9);
  switch risk is zero mid-session decode surprises (§3.1).

**Per-DATA-block multi-codec (rejected for v1; specified here only as
the gate any future variant must pass).** If per-block codec selection
were ever allowed, the framing requirement is non-negotiable:
every DATA block carries its codec id *in the block* (a payload-local
prefix byte before codec bytes — payload-local because the frozen
24-byte header cannot grow without a version bump), each block is
**independently decodable** (no cross-block dictionary/window state
unless an explicit per-session dictionary negotiation exists), and raw
(stored) is codec id `0` — the same byte the bypass uses (§5). Any
design where the receiver must *infer* the codec from session state is
rejected: inference is exactly what breaks under replay, reorder
(D17 reorder buffer) and carrier death (D31).

### 4.2 Replay interaction (the load-bearing constraint)

Stream bonding's reliability core (D17, D31–D38): the sender tracks
unacked frames keyed by seq in `Session.unacked`
(`endpoint.rs:526-532`), storing **encoded bytes**;
`replay_stranded` (`endpoint.rs:2344+`) retransmits those stored bytes
verbatim on a replacement carrier; the confirmed frontier is
`acked_seq`/`admission` (D37), and acceptance is atomic at the Ready
poll (D38). Compression must slot **below** admission, exactly once:

1. **Compress once, at first admission.** The send path
   (`send_data` splits into ≤`MAX_PAYLOAD` = 16 KiB logical chunks,
   `endpoint.rs:1763-1774`; `send_tracked_slice`, `:1625`) compresses
   each logical ≤16 KiB chunk *once* and stores the resulting encoded
   DATA payload in the replay map. From that instant the frame is
   opaque bytes — seq, admission, ACK processing, `replay_stranded`,
   parked-frame caps (D34) all operate on compressed bytes and are
   **unchanged**.
2. **Never re-compress on replay.** Replaying stored bytes verbatim is
   the only correct behavior: re-compressing would (a) burn CPU on the
   recovery path precisely when carriers are dying, (b) risk emitting
   different bytes for a seq the peer may already hold (the receiver
   drops dupes by seq, D17 — but a *different* encoding of the same
   seq arriving first would still decode fine only because blocks are
   independent; relying on that subtlety for zero benefit is refused),
   and (c) double-count telemetry (§8.3).
3. **Decompression is a pure function of one DATA block**, applied
   once, after reorder delivery to the application pump — never on
   the carrier-reader path, never on a duplicate (dupes are dropped
   by seq before decompression, D17). Idempotent-per-block: feeding
   the same decoded block bytes twice yields the same output; the
   design stores no decoder stream state between blocks (no
   `Decompress` object spanning blocks), which is what makes
   independent-block framing (§4.1) true in code, not just on paper.
4. **Stored/raw blocks are first-class**: a bypassed block (§5) is a
   DATA payload indistinguishable in kind from compressed ones at the
   framing layer; only its payload-local codec byte (or, in the
   negotiated-session design with a single codec, a 1-byte
   raw/compressed discriminator — see §6.2 note) tells the receiver
   which path to take. The receiver's decode branch must handle raw
   under *every* negotiated state, including a peer that negotiated
   compression and then bypasses every block.

### 4.3 Decoder safety bounds (must accompany any codec)

- **Output cap per block**: decompressed size ≤ `MAX_PAYLOAD` (16 KiB)
  logical chunk that produced it; a header/payload claiming more is a
  protocol error → session `CloseReason::Error`, never an allocation
  attempt. (Client↔daemon trust is D40's loopback-behind-REALITY
  boundary, but a codec decoder fed hostile lengths is still the
  classic zip-bomb; the cap makes it structurally impossible.)
- **Input cap**: compressed payload ≤ `MAX_PAYLOAD` by framing
  already (`frame.rs:227-231` rejects larger).
- **CPU budget**: decompression runs on the same bounded pump tasks;
  a block whose decode exceeds the negotiated strength's budget is
  still just decoded (correctness first) but counted in telemetry
  (§8) — strength ceilings (§2.2) are the primary control, not a
  runtime abort.

---

## 5. Incompressible bypass design

Bypass = emit the block stored/raw under the negotiated framing
(§4.2.4) instead of compressing it. It exists in **all** modes
(Automatic and Manual, every codec — a Manual user at 100 % still gets
bypass; Manual chooses the codec/strength for blocks that *are*
compressed, it does not force expansion). It is a performance feature
only; the security warning (§1.6) states it is **not** side-channel
protection — an observer still sees the raw length of bypassed blocks,
which is precisely the legacy behavior.

### 5.1 When to emit raw (per block, sender-local, per direction)

A block (logical chunk ≤16 KiB, §4.2) is emitted raw when **any** of:

1. **Too small to win**: logical length < `MIN_COMPRESS_PAYLOAD`
   (proposed 256 B; below this, codec header + discriminator byte +
   framing overhead cannot pay). Benchmarks may tune; the constant
   lives in the compression module, not in settings (owner req. does
   not ask for user control here, and a user knob would invite
   foot-guns; telemetry shows the resulting bypass count so the
   decision is auditable).
2. **No net saving**: `compressed_len + codec_overhead +
   protocol_overhead ≥ logical_len − MIN_NET_SAVINGS`, where
   `MIN_NET_SAVINGS` proposed = max(8 B, 2 % of logical). *Protocol
   overhead* is accounted honestly: the DATA frame header is paid
   either way (24 B, `frame.rs:35`) so it cancels — but the payload-
   local discriminator/codec byte (1 B, §6.2) and any codec frame
   header (e.g. Zstandard frame header ~14–18 B, LZ4 block header 4 B)
   do **not** cancel and are charged to the compressed candidate.
   A block compressed to exactly logical size is a loss, and the
   comparison must see it as one.
3. **Known-incompressible run** (sampling rule, §5.2): the direction's
   recent-effectiveness estimator says compression is not paying on
   this stream, so blocks are not even attempted.
4. **CPU-aware bypass**: when a cheap CPU-headroom signal (process
   CPU time over the last window, or encode-time EWMA vs a budget —
   implementation detail for the study's benchmark phase) says encoding
   this block would exceed the negotiated strength's time budget, emit
   raw and count it. This is the guard that keeps a 1–2 Mbps link
   (§8 workloads) from becoming input-buffer-bound on a weak CPU.

The attempt order is: size gate → (sampling gate) → compress →
net-savings gate → emit compressed or raw. Every raw emission bumps
the per-direction bypass counter (§8) with its reason class
(small / no-saving / sampled / cpu) — aggregate-only counters would
hide a pathological sampling lock-out.

### 5.2 Sampling strategy & reevaluation bounds

Compressing every block to *learn* it does not compress wastes the CPU
bypass exists to save. Per direction (upload/download independently —
owner req. 6), a bounded estimator:

- **Probe cadence**: while in bypass-by-sampling, attempt compression
  on 1 block in every 32 (≈3 %), plus the first block after any
  256 KiB of bypassed volume, whichever comes first. Probe results
  feed the effectiveness estimator (ratio EWMA over attempted blocks,
  weighted by bytes).
- **Enter sampled-bypass** when the estimator's byte-weighted ratio
  over the last ≥64 attempted blocks (or ≥1 MiB attempted) is
  ≥ 0.98 (saves ≤2 %). **Exit** when a probe measures ≥ 5 % saving on
  a block ≥1 KiB (hysteresis: exit threshold strictly better than
  enter threshold, so a borderline stream does not flap per-block).
- **Reevaluation bound**: even a long fully-bypassed stream
  re-probes at least once per 5 s of active transfer per direction —
  a stream can change character (a download finishing its compressed
  member and starting a text log) and must be re-offered compression
  promptly. Idle directions cost nothing (no blocks, no probes).
- The estimator's state is sender-local memory only: never
  negotiated, never persisted, reset at every (re)negotiation. Two
  peers therefore cannot disagree about bypass — the receiver handles
  both encodings unconditionally (§4.2.4).

### 5.3 What bypass is not

Stated in GUI copy (§1.6), in code comments at the bypass decision
point, and here: bypass does not hide lengths (raw blocks reveal exact
logical sizes), does not hide compressibility (the *choice* to bypass
is itself observable — a covert channel of exactly the class the
warning describes), and does not protect against compression-oracle
attacks on blocks that *are* compressed. Its sole purpose is avoiding
negative-value CPU work and expansion on incompressible data.

---

## 6. Negotiation, fallback, and placement

### 6.1 Placement: where compression can legally live (the hard constraint)

Compression changes bytes on a leg of the path. It is only possible
where **both ends of that leg are MultiTunnel components**:

- **Stream bonding mode (works by design).** Client `BondOutbound`
  endpoint ↔ server `mt-merge-server` daemon, both MultiTunnel, DATA
  frames between them (`frame.rs`). Compressing DATA payloads there
  (§4) is true tunnel compression: bytes saved are carrier bytes
  saved, decompression happens before delivery to the target server.
- **Per-connection mode (no placement exists today).** Traffic flows
  local app → `ProxyServer` pump → Xray engine SOCKS → VLESS/REALITY →
  server Xray → freedom outbound → target. There is no MultiTunnel
  component at the server end of any per-connection flow; compressing
  client-side would deliver compressed garbage to Xray, and the server
  Xray cannot decompress. A per-connection placement would require a
  new server-side component spliced between Xray's freedom outbound
  and every target — a different feature with its own server-install
  and trust story.

**Design consequence (non-negotiable):** negotiated `Active` state is
only ever reported when the session actually runs over the
stream-bond endpoint pair. In per-connection mode, or against a server
whose daemon does not advertise compression, the honest negotiated
state is `uncompressed (legacy)` with the Row-8 indicator saying why
(§6.3). The GUI must never show "compressing" for traffic that is not
compressed — the D20 visibility lesson (silent carrier death read as
"only Ethernet") applies verbatim: silent non-compression would be
read as broken compression. **Open decision for the owner** (§9-Q1):
is per-connection placement in scope for a future execution (new
server component), or is compression explicitly a stream-mode
feature? This design assumes the latter until told otherwise.

### 6.2 Negotiation sketch (compatible with D40/D41, zero frozen-header change)

Trust model respected (D40): the merge listener is loopback behind the
REALITY/VLESS edge; carriers prove liveness via HELLO + verify
PING/PONG (S11) before scheduling. Compression negotiation rides that
same authenticated establishment — it introduces no new unauthenticated
surface and no new secret.

Mechanism: extend the existing bond-level control exchange. HELLO
(`Kind::Hello`, payload = carrier display name today, `frame.rs:46`)
already happens per carrier before scheduling; the *capability*
exchange is bond-scoped and happens once per bond establishment
(between `ensure_carriers` success and the first OPEN), as two new
bond-level control payloads carried in the existing frame format
(session 0, new payload shape under the frozen header — payload
extensions under an unchanged header are how PING/PONG already work,
`frame.rs:23-24`; the *header* VERSION stays 1, no wire-structure
change to existing kinds):

- **Client offer** (piggybacked on first HELLO or a dedicated
  bond-control frame immediately after): protocol tag `MT-COMP/1`,
  requested mode (automatic/manual), algorithm preference set
  (client's approved list, ordered), manual algorithm (if manual),
  manual strength % (if manual), client's approved-strength ceiling
  per algorithm.
- **Server answer**: `accept` + chosen algorithm + chosen strength
  (the **minimum** of client-requested and server-cap per algorithm —
  mutual caps only, owner req. 7) per direction (directions negotiated
  independently: upload and download may settle differently, which the
  telemetry split in §8 assumes), or `decline` (+ reason class:
  unsupported-version / no-common-algorithm / server-disabled).
- **Commit point**: the negotiated envelope is installed exactly
  once, atomically with the bond becoming schedulable (the same
  moment D31's generation-tagged carriers become usable). Frames sent
  before the commit are uncompressed; frames after are raw-or-
  compressed under the envelope (§4.2.4: the receiver must handle raw
  always). There is no moment where the sender compresses without a
  committed envelope — that is the "never send unsupported compressed
  frames" rule (owner req. 7) made structural.
- **Per-connection mode / old daemon**: no offer is sent (no bond
  endpoint pair exists, §6.1) or the offer is unanswered/declined →
  session proceeds legacy-uncompressed, status = `Unsupported` or
  `Off` as applicable. An old daemon that drops unknown bond-control
  payloads behaves exactly as today (today's daemon, today's client).

One payload byte per DATA block (raw/compressed discriminator +
codec id if per-block ever allowed, §4.1) is a *payload* prefix — the
only per-block cost, charged to compressed candidates in §5.1 rule 2
and to raw blocks identically (so bypass accounting stays symmetric).
In the v1 negotiated-session design the byte is `0 = raw,
1 = compressed-under-negotiated-envelope` — the header stays frozen.

### 6.3 Fallback & honest status copy

Draft Row-8 strings (implementation copy, semantics fixed here):

- Connected + Active: `server supports compression — {algo} @{strength}% negotiated (↑/↓)`.
- Connected + Unsupported (no common algorithm): `server does not offer a shared compression algorithm — traffic is uncompressed (legacy)`.
- Connected + Unsupported (per-connection mode): `compression needs stream bonding mode with a compression-capable server — currently uncompressed (legacy)`.
- Connected + declined `server-disabled`: `server has compression turned off — traffic is uncompressed (legacy)`.
- Disconnected: hidden (Row 7 shows `—`).

Every fallback is **legacy uncompressed, never an error**: an
unsupported server must not fail the connection for an optional
feature (the D17 §5 "never black-hole" precedent — stream bonding
itself falls back to per-connection the same way,
`real_service.rs:1191-1204`).

### 6.4 Manual prefs when the server lacks support: persist (recommended)

Recommendation: **keep the user's requested prefs persisted verbatim**
(master ON, manual algorithm, strength), report negotiated =
uncompressed, and let the Row-9 mismatch indicator persist as a
standing explanation. Rationale:

1. Servers change: a user may switch profiles (server picker,
   D19 §2 — switching while connected already reconnects) to one whose
   daemon *does* support the requested codec. Auto-clearing prefs on
   first refusal would silently downgrade the user's intent on the
   next server.
2. The failure is informational, not configurational: the prefs are
   well-formed; the *peer* is lacking. The codebase precedent is
   `bond_mode = stream` against a server without the daemon: the
   setting stays `stream`, each connect falls back with a LogLine
   (`real_service.rs:1193-1201`) — prefs are never rewritten by a
   failed establishment.
3. The standing mismatch indicator (§3.3) carries the honesty load;
   silent preference mutation would destroy the audit trail the
   requested-vs-negotiated distinction exists to provide.

The one exception: a *codec the server advertises as removed/never-
existed* (unknown id) is still just "no common algorithm" — same
persist-and-report path. Unknown *stored* algorithm strings (hand-
edited settings.json) are rejected at `set_settings` validation
(§7.3), like unknown merge policies today.

---

## 7. Configuration persistence

### 7.1 Proposed `SettingsView` fields

Following the E69 block at the end of `SettingsView` (`lib.rs:862-877`),
same doc-comment style (execution tag, semantics, migration note):

```rust
/// E70 (design): tunnel compression master switch. OFF (default) =
/// fully uncompressed legacy behavior; subordinate prefs below are
/// preserved but inert. Absent in older files → false (D8).
#[serde(default)]
pub compression_enabled: bool,
/// E70 (design): "automatic" | "manual". Absent → automatic.
#[serde(default = "default_compression_mode")]
pub compression_mode: String,
/// E70 (design): manual-mode algorithm preference:
/// "automatic" | "lz4" | "lz4hc" | "zstd" | "snappy" | "deflate"
/// | "brotli" | "lzma2". Absent → "automatic".
#[serde(default = "default_compression_algorithm")]
pub compression_algorithm: String,
/// E70 (design): normalized manual strength 0..=100 (band labels
/// Fastest/Balanced/Strongest derive from it). Absent → 50.
#[serde(default = "default_compression_strength")]
pub compression_strength: u8,
```

with `fn default_compression_mode() -> String { "automatic".into() }`,
algorithm `"automatic"`, strength `50`. `Default for SettingsView`
gains the four lines with the same expressions (the
`settings_defaults_match_serde_defaults` invariant, §0 rule 2). Types
mirror existing precedent: bools bare (`qos_fair`), enums as validated
`String`s (`bond_mode`, `log_level`), strength as `u8` (displayed and
validated 0–100; serde will happily parse 0–255 from a hand-edited
file, so `set_settings` clamps/rejects >100 exactly as the GUI clamps
E69 values at apply time — propose **reject** in the service
(unknown-value precedent) and clamp in the GUI slider path).

### 7.2 Global vs per-profile: recommendation — global (v1)

Recommendation: **global settings only** (the four fields above, no
per-profile storage). Rationale:

- Every comparable field is global: `bond_mode`, `merge_port`,
  `merge_policy`, `qos_fair` are all global today, including
  `bond_mode` — which, like compression, only takes effect against a
  capable server and falls back honestly. Compression is the same
  shape of preference; inventing a per-profile scoping system for it
  alone would be the project's first.
- Per-profile storage means touching `profiles.json`
  (`ProfileStore`, mt-links) and `ProfileView`/`ProfileDetails`
  (`lib.rs:644-651,1167-1194`) — the credential-bearing store. The
  settings export deliberately excludes profiles
  (`settings_io.rs:44-51`); per-profile compression would complicate
  import/export semantics (exported prefs would silently not carry
  the compression choice) for a benefit no requirement asserts.
- Negotiation already adapts per server (§6): a global request against
  two servers legitimately yields different negotiated states, and
  Row 7/8 report that. Per-profile *requests* would mostly duplicate
  what negotiation + standing mismatch reporting already express.

Costs accepted: switching servers applies one compression request
everywhere (mitigated by honest per-connection reporting, §6.3). If a
future execution wants per-profile scoping, the migration path is the
stored-string precedent — add optional fields to the profile store
with the same serde-default discipline. **Open decision** (§9-Q3).

### 7.3 Validation & migration

- **Existing `settings.json` (pre-E70)**: loads with compression OFF,
  mode automatic, algorithm automatic, strength 50 — by construction
  (all four fields absent → serde defaults → `Default` equality).
  No `settings_version` bump needed: D8 version-free migration is the
  established mechanism for purely additive fields (E69's three fields
  needed none; the version counter exists for *value* migrations like
  D20/D23's stock-policy rewrites, which this is not).
- **`set_settings` validation** (next to `real_service.rs:2120-2133`):
  reject unknown `compression_mode` / `compression_algorithm` strings
  and `compression_strength > 100` with user-facing errors naming the
  field, exactly like unknown merge policy. This makes hand-edited or
  future-version files fail loudly at save, never silently mis-route.
- **Settings import/export** (`settings_io.rs`): the four fields are
  ordinary portable preferences — they ride the existing
  included-fields mechanism automatically (export enumerates object
  keys, `settings_io.rs:102-111`; import validates against the same
  allow-lists the live service uses, §7.3's whitelist must be mirrored
  in the import validator the same way `BOND_MODES`/`LOG_LEVELS` are).
  No `EXCLUDED_FIELDS` entry: compression prefs are not
  machine-specific (unlike `bonded_adapters`).
- **Reset-to-defaults**: `SettingsView::default()` covers the fields
  (§1.2 Row 11); the Reset caption gains one clause.

---

## 8. Telemetry design

### 8.1 Where it surfaces

- **Service contract**: a new `CompressionStatus` struct in
  `mt-service`, carried (a) inside `StatusSnapshot` as
  `#[serde(default)] pub compression: CompressionStatus` — additive,
  mock-compatible (the mock fills `Off`), same discipline as
  `LinkStatus::adapter_name` (`lib.rs:49-50`); and (b) as the source
  for §3.3's negotiated state. Snapshot cadence is the existing 1 s
  status poll — no new subscription, no new event variant needed for
  v1 (a `ServiceEvent::CompressionChanged` push may be added later if
  negotiation-complete latency matters; flagged §9-Q5).
- **GUI**: a new **"Tunnel compression" card on the Status screen**,
  inside the ONE page scrollable (D24), directly below the merged
  "Exit & speed" panel (`screens.rs:679-902`) and above the
  Links/Adapters card. Card anatomy copies that panel's idiom:
  `section_heading(app, "Tunnel compression")`, an explainer
  `secondary_text`, then two columns (`UPLOAD ↑` / `DOWNLOAD ↓`,
  mirroring the S22 exit/speed two-column split, `screens.rs:700-703`)
  of label/value rows built from `metadata_text` + `primary_text` /
  `chip(...)` (the link-row chip idiom, `screens.rs:947-962`).
  When compression is negotiated-off or unsupported, the card collapses
  to the §6.3 one-liner + hint to Settings — no wall of zeros.
- **Not** the tray tooltip (D28's 3-line budget is spent), not Logs
  (LogLines get negotiation/fallback events only, §6.3 precedent).

### 8.2 Counters (per direction: upload ↑ and download ↓ independently)

All `u64` cumulative since session establishment (reset at every
(re)negotiation — counters describe the *current* negotiated session,
like `LinkStatus.bytes_up/down` describe the current link;
cross-session aggregation is explicitly out of v1 scope). Owner req. 9
list, mapped to concrete fields:

```rust
pub struct CompressionDirectionStats {
    pub algorithm: String,        // negotiated id, "" when off
    pub strength_pct: u8,         // negotiated normalized strength
    pub original_bytes: u64,      // logical bytes admitted (§8.3)
    pub encoded_bytes: u64,       // DATA payload bytes on the wire leg
    pub metadata_bytes: u64,      // codec headers + discriminator (§5.1)
    pub bypassed_blocks: u64,     // all reasons
    pub bypass_small: u64,        // §5.1 rule 1
    pub bypass_no_saving: u64,    // rule 2
    pub bypass_sampled: u64,      // rule 3
    pub bypass_cpu: u64,          // rule 4
    pub compress_ns: u64,         // cumulative encode time
    pub decompress_ns: u64,       // cumulative decode time (receiver side)
    pub compressed_blocks: u64,
    pub raw_blocks: u64,
}
```

Derived in the view (never stored, so they can never drift from the
counters): `bytes_saved = original − encoded − metadata` (saturating;
can be negative on a bypass-heavy stream — display signed, honestly),
`ratio = (encoded + metadata) / original`, `savings % = 100 × saved /
original`, `goodput` = logical bytes / session seconds (the app-perceived
rate), `physical carrier throughput` = encoded+metadata per second —
which must **reconcile** with the existing `LinkStatus.bytes_up/down`
carrier counters (`endpoint.rs:2661-2662`): the compression card's
physical line is a *logical-layer accounting* of the same carrier
bytes minus bond framing (24 B/frame). The card shows both numbers
with that one-line explanation; any divergence beyond framing bytes is
a bug the telemetry exists to catch, and the feasibility criteria
(§9) include a reconciliation check.

- `current algorithm/strength` — from negotiated state, per direction.
- `processing time` — `compress_ns`/`decompress_ns` are wall-clock
  around the codec call only (not queueing); "CPU overhead where
  measurable" (owner req. 9) is reported as ns-per-MB derived from
  these, plus process-CPU% only if the existing process-stats surface
  already exposes it — it does not today, so v1 ships ns/MB and flags
  process-CPU% as future work rather than bolting on a new sampler.
- Formatting reuses `util::fmt_bytes` / `util::fmt_bps`
  (`screens.rs:949,627` precedent).

### 8.3 Anti-double-counting rules (replay & retransmission)

The reliability layer retransmits; telemetry must count **logical
admission once** and physical attempts separately, or every carrier
death inflates "savings":

1. `original_bytes` increments **once per logical block at first
   admission** (the same atomic point as D38 acceptance) — never on
   replay, park-resume, or carrier re-pick.
2. `encoded_bytes` / `metadata_bytes` increment **once per logical
   block at compression time** (stored alongside the replay-map entry,
   §4.2.1) — replayed bytes are already counted; retransmission does
   not re-count them. A separate `wire_bytes_incl_retransmit` may be
   derived from the carrier counters, but is never mixed into savings.
3. `bytes_saved` / ratio are **logical-layer** figures (what the app
   handed us vs what one transmission cost). The card labels them
   exactly that: *"logical savings — retransmissions ride on top;
   see per-link totals for physical bytes."* Logical savings must
   never be presented as physical capacity freed (owner req. 9)
   because on a lossy/carrier-churning bond the physical saving can
   be zero or negative while the logical figure looks healthy.
4. Receiver-side `decompress_ns` increments once per *delivered*
   block (after dedup, §4.2.3) — duplicate arrivals dropped by seq
   never reach the codec and never count.
5. Counter reset rules: full reset at (re)negotiation; bypass-reason
   sub-counters reset with the parent. No persistence across restarts:
   telemetry is session truth, not a statistics ledger (a future
   persisted-aggregates feature would need its own design and its own
   double-count audit).

### 8.4 Slow-link framing (1–2 Mbps scenarios)

Extension: the Status graph (D19 `RateGraph`) plots physical carrier
rates. On a 1–2 Mbps link the compression card's *goodput* line is the
honest headline ("your app sees X Mbps; the carrier carries Y Mbps"),
and §8.2's two lines make the saving visible at exactly the link
speeds where the feature earns its keep. No graph changes needed for
v1; a goodput-vs-physical overlay series is a flagged follow-up
(§9-Q6), not a v1 requirement.

---

## 9. Iced 0.13 limits summary, open decisions, and feasibility inputs

### 9.1 What iced 0.13.4 cannot do here (verified, §1.3/§2.1)

1. No disabled state for `pick_list`, `slider`, `radio` → placeholder-
   row idiom (§1.3b) is required; budget for it in the implementation.
2. No focus traversal / focus rings / accessibility tree (D35 §2) →
   slider keyboard support is hover-only (`slider.rs:387-401`); the
   numeric strength twin is the keyboard path; full keyboard
   operability is **not claimed**.
3. `help_icon` tooltips are hover-only (`theme.rs:700-712`) — every
   tooltip-only fact (notably the §1.6 warning's full text) must also
   exist as visible `warning_text`/`text`.
4. No table widget → §1.5's fixed-width text rows.
5. `advanced` feature off (D35 §3) → only the public widget constructors
   above; no widget-internals workarounds.

None of these block the design; all are absorbed by existing project
idioms. The one real cost is §1.3b's placeholder rendering.

### 9.2 Open decisions needing owner input

- **Q1 (blocking for scope)**: compression in stream-bonding mode only
  (§6.1), or is a per-connection server component in scope for a later
  execution? This design supports stream-only honestly; per-connection
  needs its own server-component design + trust review (D40 boundary).
- **Q2**: auto-reconnect on compression-field change while connected
  (recommended, `dataplane_changed` precedent, §3.2) vs. deferred-to-
  next-connect with the Row-9 indicator standing? Affects whether the
  "Reconnect now" button is primary or vestigial.
- **Q3**: global-only prefs (§7.2, recommended) vs. per-profile scoping
  in v1.
- **Q4**: candidate codec shortlist for the benchmark gate — all seven
  (LZ4, LZ4 HC, Zstandard, Snappy, DEFLATE, Brotli, LZMA/LZMA2) through
  full-strength-range benchmarks, or a subset first? (Dependency
  licenses per codec are a separate gate this document does not
  prejudge; the pick list in §1.2 shows the full candidate set *for
  design completeness* — production exposes only approved entries.)
- **Q5**: `CompressionStatus` via 1 s snapshot poll only (v1 here), or
  also a push event on negotiation completion?
- **Q6**: goodput overlay on the Status graph in v1, or card-only
  (§8.4)?
- **Q7**: security-warning wording (§1.6 draft) — owner/legal review of
  the exact side-channel language before any implementation ships it.
- **Q8**: strength ceilings in §2.2 are placeholders pending E70
  benchmark approval (owner req. 11), including the
  "100 % ≠ codec max" ceilings (LZ4 HC 9/12, Zstd 19/22, Brotli 9/11).

### 9.3 What the benchmark phase must return to close feasibility

Per owner req. 11/12, this interface design becomes implementable
when E70 benchmarks supply: per-codec strength→ratio/throughput/CPU/
memory/latency tables on MultiTunnel-realistic blocks (≤16 KiB,
streaming pump behavior, 1–2 Mbps + faster links, encrypted/
incompressible corpora); the approved level set per codec (→ §2.2
columns); adaptive-mode estimator thresholds (§5.2 entry/exit) tuned
on measured streams; and a go/no-go on each candidate codec. Until
then every number in §2/§5 is a labeled proposal, every codec is a
candidate, and — by the E70 amendment — nothing in this document is
production code.

---

*End of INTERFACE-AND-CONFIG.md — Execution 70 feasibility design study.
No production code, wire format, or settings file was changed by this
study.*




