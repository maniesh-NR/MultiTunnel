# S7 Licensing Verification and Design Gate — Execution 69 (Track C)

Read-only assessment. No repository files edited, no builds run, no dependency
changes, no remote writes (except this report). Evidence base:
`C:\Users\Maniesh\MultiTunnel` current main `f3e4f6f6b531b74bb390da694f71eaccd11d6820`
(all `file:line` below verified against that commit via `git show`/`git grep`),
compared against the E68 branch tree `35e42d3`; E68 report
`multitunnel-checkpoint-68-residual-hardening\04-roadmap\S7-FEASIBILITY-AND-BACKLOG.md`
re-verified, not repeated on trust; upstream license fetched this execution from
`https://raw.githubusercontent.com/XTLS/Xray-core/main/LICENSE`.
This is general licensing information for planning, not legal advice.

## Verdict box

- **License (verified): Xray-core is MPL-2.0.** Upstream `LICENSE` fetched
  2026-12-12 is the full Mozilla Public License 2.0 text (Exhibit A source
  notice). In-repo `THIRD_PARTY_NOTICES.md:298` and `LICENSE:24` are correct;
  `README.md:795` "(Apache-2.0)" and `harness/ROADMAP.md:293`
  "MIT-licensed xray-core reference" are wrong (corrected text in §1.5).
- **Exact version downloaded/distributed: there is none pinned.** Client,
  server installer, and manual paths all resolve upstream `releases/latest`
  at runtime (§1.1). Any statement implying a fixed tag/commit/hash for the
  shipped product is unsupported by the code.
- **S7: GO for a separately authorized, bounded design+spike (Option B)** —
  native `Outbound` behind the existing `LinkFactory` seam with ManagedEngine
  fallback — subject to the five preconditions in §2.10. **NO-GO for Option C**
  (complete native core / retiring the engine). **DEFER (automatic downgrade)
  if** crypto review staffing or a pinned two-version interop rig cannot be
  provided. Production default-on remains out of scope until the spike
  acceptance criteria in §2.10 are met and separately reviewed.

---

## Part 1 — Licensing verification

### 1.1 Exact Xray-core version/tag/commit MultiTunnel downloads or distributes

**Answer: no version is pinned anywhere in the product paths.** Every
automated path resolves "latest" from `XTLS/Xray-core` at runtime:

| Path | Mechanism (main `f3e4f6f`) | Pin? |
|---|---|---|
| Client engine self-provisioning (`mt-platform`) | `XRAY_RELEASES_LATEST = "https://api.github.com/repos/XTLS/Xray-core/releases/latest"` (`crates/mt-platform/src/update.rs:29-30`); `latest_xray_release()` picks the OS asset from that response (`update.rs:67`); asset names `Xray-windows-64.zip` / `Xray-linux-x86_64.zip` (`update.rs:83-87`). `ensure_impl` calls it at `crates/mt-platform/src/engine.rs:285` (URL override via `$MULTITUNNEL_ENGINE_URL` at `:281-284` is the only alternative, and it is operator-supplied, not a pin). Resolution order documented at `engine.rs:10-16`, implemented `locate_impl` at `:222`. | **None — latest at download time** |
| Server installer | `server/setup-xray-reality.sh:172-174` (`API_LATEST`, `REDIRECT_LATEST`, `DL_BASE`); tag resolved via API with `releases/latest` redirect fallback (`:271-285`), then `ZIP_URL="$DL_BASE/$TAG/Xray-linux-64.zip"` (`:290`). Header/`README.md:133-134` say so explicitly ("never a hardcoded version"). | **None — latest at install time** |
| Manual/legacy placement | User drops `xray.exe` next to the app (`QUICKSTART.md:319-320`); legacy v0.2 path spawns whatever binary `bin` config names (`src/core_proc.rs:117-119,176`). Version is whatever the user placed. | **None — user-chosen** |
| e2e rig (test only) | `tests/e2e_real_xray.rs:19,107-117`: binary from `XRAY_BIN` / `MULTITUNNEL_ENGINE` / `/tmp/mtrepro/xray`, whatever the operator provides. Fixture tags in unit tests (`v25.8.29` at `update.rs:147`, `v9.9.9` at `:169-176`) are test vectors, not product pins. Historical mentions (`v26.11.9` validation in S4 records, "Xray 26.x" notes) are records of past manual validation, not code pins. | **None — operator-chosen** |
| Embedded engine (hypothetical build) | `MT_EMBED_ENGINE=<zip>` at build time + `embedded` feature (`crates/mt-platform/build.rs:3-7,22-24`; `engine.rs:275-278` prefers embedded bytes in `ensure()`). The version would be whatever zip the builder chose — still not pinned in-tree (no zip, hash, or tag is committed; `vendor/` contains only the iced patches, verified via `ls-tree`). | **None in-tree — builder-chosen** |

Distribution in shipped artifacts: the official release workflow builds with
plain `cargo build --release` (`.github/workflows/release.yml:30`) — no
`embedded` feature, no `MT_EMBED_ENGINE` — and packages only the MultiTunnel
binaries + docs + server scripts (`release.yml:38-57`). **No Xray bits ship
in the official release zips**, matching `THIRD_PARTY_NOTICES.md:294`
("Components fetched at runtime (NOT redistributed in the zips)").

Two further verification facts the lead should note:

- **The client download is not verified against any upstream-published
  digest.** `install_zip` (`crates/mt-platform/src/engine.rs:335`) extracts
  behind a basename allowlist (`:385`, `install_stage`) and then *writes its
  own* `SHA256SUMS` of the extracted files (`:428`, `write_sums`). Later
  cache checks (`verify_engine_dir`, mismatch handling at `:246-264`) compare
  against that self-generated file — post-install tamper evidence, not
  authenticity against XTLS. Default behavior on mismatch is accept-with-warn;
  refusal requires `MULTITUNNEL_ENGINE_STRICT=1` (`:256-262`). The server
  script likewise checks only zip integrity (`unzip -t`,
  `server/setup-xray-reality.sh:297`) plus an `xray version` smoke test.
- **No Xray source is in the repo.** `ls-tree` shows no `.go` files and no
  Xray-core tree; `grep session_id|ClientHello` over `*.rs` finds only
  mt-bond's unrelated session counter. Zero ported code exists today — the
  ROADMAP's "ported from" is aspirational, which matters for §1.4.

### 1.2 Actual license: MPL-2.0

Authoritative evidence, in order:

1. **Upstream (fetched this execution):** `https://raw.githubusercontent.com/XTLS/Xray-core/main/LICENSE`
   returns the complete MPL-2.0 text — "Mozilla Public License Version 2.0",
   §§1–10, Exhibit A ("This Source Code Form is subject to the terms of the
   Mozilla Public License, v. 2.0"). No Exhibit B
   "Incompatible With Secondary Licenses" notice is attached in that file
   (Exhibit B appears only as the license's own template text).
2. **In-repo, correct:** `THIRD_PARTY_NOTICES.md:298` (Xray-core | MPL-2.0),
   `LICENSE:24` ("Xray-core (MPL-2.0)").
3. **In-repo, wrong:** `README.md:795` "(Apache-2.0)"; `harness/ROADMAP.md:293`
   "MIT-licensed xray-core reference". Both are contradicted by (1) and (2).
   The Apache-2.0 error entered via S16/D26 and was faithfully recorded in
   historical logs (`PROJECT_MEMORY.md:1891-1892`) — those are history, see §1.5.

Caveat inherent to the unpinned download (§1.1): the fetched text is upstream
`main` today. MPL-2.0 is what every in-repo record (current notices and the
S2-era agent reports) has consistently shown for released Xray-core, but
because MultiTunnel captures no per-download license text or tag, a future
pinning change must re-verify the LICENSE of the exact tag it pins/embeds.

### 1.3 Obligations by scenario (MPL-2.0 section references)

MPL-2.0 is a file-level (weak) copyleft license. Obligations trigger on
*distribution*, and only for *Covered Software* (§1.4: source form bearing
the notice, its Executable Form, and Modifications). The four scenarios the
lead asked to distinguish:

| Scenario | MPL posture | What it requires |
|---|---|---|
| **A. Invoking an external executable (current default)** — MultiTunnel spawns an unmodified upstream `xray` child, generates JSON config, talks loopback SOCKS (`crates/mt-engine/src/lib.rs:121-184`, `engine.rs:1091` `impl Outbound for ManagedEngine` via SOCKS hop). MultiTunnel's binaries contain no Xray code (release.yml:30 plain build). | MultiTunnel's own code is not Covered Software; merely using/launching a separate program does not make the launcher MPL-covered. Upstream remains the distributor of its release. `THIRD_PARTY_NOTICES.md:304-306`'s position ("downloading at user request is not redistribution… no obligations on this project's own source distribution") is sound *for the shipped artifacts as built today*. | Keep accurate notices (fix §1.5): name MPL-2.0, link upstream source/license so recipients can obtain them. Do not present Xray as MIT/Apache (current README/ROADMAP errors create misrepresentation risk even here). No source-disclosure duty for MultiTunnel's code. |
| **B. Bundling/redistributing the executable** — shipping `xray.exe`/zip inside a MultiTunnel release, including via the existing `embedded` feature path (`engine.rs:275-278`, `build.rs:22-24`). | **This is distribution of Executable Form of Covered Software (§1.6, §3.2) — obligations flip on.** | §3.2(a): make the same Covered Software available in Source Code Form under MPL, and inform recipients how to obtain it by reasonable means in a timely manner (≤ cost of distribution) — practically: pin the exact tag, include/link MPL text + that tag's source. §3.2(b): executable may be under different terms only if recipients' source rights are not limited. §3.4: preserve all notices. §3.3 (Larger Work) permits the combined product under MultiTunnel's own terms *provided* Covered Software compliance — separate-file bundling (a distinct `xray.exe`) keeps the covered part isolated, but does not waive §3.2. Notices text must stop saying "NOT redistributed" for such artifacts. |
| **C. Modifying Xray and redistributing the modified binary** | Modifications (§1.10) are Covered Software. | §3.1: modified source must be distributed under MPL with license notice/how-to-obtain; §3.2: executable distribution requires source availability of the modifications. Modified files cannot be relicensed MIT-only. Track per-file provenance. |
| **D. Reusing source in a native component (S7 port)** — copying/translating Go code into Rust. | Any new file *containing* Covered Software is a Modification (§1.10(b)) → those files are MPL-covered. MPL is file-level: only covered files (and their modifications) must be source-available under MPL; the rest of MultiTunnel may remain MIT as a Larger Work (§3.3), provided the separation is real (covered files segregated). | If this path is chosen: publish the native component's covered files under MPL-2.0 on distribution, preserve notices, add patent-notice care (§2.1(b) grant, §5.2 termination on patent litigation). `THIRD_PARTY_NOTICES.md:16-17` ("No GPL/AGPL/MPL component is linked into any binary") becomes false and must be revised — a deliberate lead decision, not an accident. **No obligations arise from private, undistributed experimentation** — MPL duties trigger on distribution — but provenance records must exist before any distribution decision. |

Permissive-library dependencies (e.g. `ring`, `rustls`) are Orthogonal:
using them as libraries is fine under either D-path below.

### 1.4 Clean-room: risk strategy, not an MPL requirement

**MPL-2.0 does not require, mention, or reward "clean-room" process.** It
regulates distribution of covered code. Clean-room is an *evidentiary risk
strategy* for scenario D: implement from protocol behavior (RFC 8446 TLS 1.3,
observable wire behavior against stock Xray, interop fixtures) with a
documented information barrier — spec/observation written by people who then
do not copy Xray source; implementers work from the spec; provenance recorded
in commits/decisions. Its value: if the Rust code contains no copied
translation of Xray expression, the files are not Modifications, and the
component can stay MIT with the rest of the project. Its limits: it does not
retroactively bless reading Go REALITY source and "translating" it (that is
exactly the copying pattern it exists to avoid), it adds process cost, and
the stock-rustls limitation recorded at `harness/memory/DECISIONS.md` D11
("stock rustls cannot do the REALITY ClientHello auth; a faithful port needs
a custom TLS 1.3 stack") means the custom parts are precisely where a
reviewer would look for copied structure.

The lead therefore has **two lawful paths for any native component**, to be
chosen and recorded *before* implementation (D0, §2.10):

- **Path 1 — Black-box/clean-room (recommended for the spike):** no Xray
  source consulted during implementation; behavior spec derived from
  RFC 8446 + black-box interop observation + the existing rig. Component
  stays MIT; notices keep "no MPL linked" (with the §1.5 conditional fix).
  Provenance log is a spike deliverable.
- **Path 2 — MPL-accepted port:** implementation may consult/translate Xray
  code, and the resulting covered files are accepted as MPL-2.0
  (source-published on distribution), segregated from the MIT codebase.
  Simpler process, but revises the project's public licensing posture and
  `THIRD_PARTY_NOTICES.md:16-17`.

Either path is compliant; drifting between them mid-implementation is not.

### 1.5 Exact wrong lines and corrected text (docs-only; lead to apply)

Operative documents only. Historical records (`PROJECT_MEMORY.md:1891-1892`,
`harness/memory/**` agent reports, `memory_graph.json` duplicates) correctly
record that the Apache-2.0 claim *shipped* in S16 — do **not** rewrite
history; add an erratum entry to `harness/memory/DECISIONS.md` instead.

| # | Location (main `f3e4f6f`) | Current text | Problem | Corrected text for lead |
|---|---|---|---|---|
| 1 | `harness/ROADMAP.md:291-294` (error at `:293`) | "Pure-Rust VLESS+REALITY+vision client (hand-rolled TLS 1.3 with Chrome ClientHello fingerprint + x25519 session_id auth, ported from the MIT-licensed xray-core reference) to retire the managed engine for good." | Xray-core is MPL-2.0, not MIT. "Ported from" also prematurely implies the Path-2 (translation) route — see §1.4. | "Pure-Rust VLESS+REALITY+vision client (hand-rolled TLS 1.3 with Chrome ClientHello fingerprint + x25519 session_id auth) interoperating with the MPL-2.0-licensed Xray-core reference — implemented black-box from protocol behavior (no Xray source copied; see licensing decision) — to retire the managed engine for good." (If Path 2 is chosen instead, replace the em-dash clause with: "— covered files accepted under MPL-2.0 and published accordingly, per licensing decision.") |
| 2 | `README.md:795-797` | "- **[Xray-core](https://github.com/XTLS/Xray-core)** (Apache-2.0) — the VLESS + REALITY tunnel engine, fetched and SHA256-verified at runtime (never redistributed inside the release archives)." | Wrong license; "SHA256-verified" implies upstream-digest verification that the code does not perform (§1.1). | "- **[Xray-core](https://github.com/XTLS/Xray-core)** (MPL-2.0) — the VLESS + REALITY tunnel engine, fetched at runtime from official XTLS releases (latest release at download time; extracted behind an allowlist and hashed into a local SHA256SUMS for later cache checks — not verified against an upstream-published digest; never redistributed inside the release archives)." |
| 3 | `THIRD_PARTY_NOTICES.md:301-306` | "Since v0.3 MultiTunnel can download the Xray-core engine itself on first connect (user-triggered, from the official XTLS GitHub releases, verified against the published SHA256SUMS when present — see DECISIONS D14). Downloading at user request is not redistribution: no Xray bits ship in the release zips, and MPL-2.0 imposes no obligations on this project's own source distribution." | "verified against the published SHA256SUMS when present" is false vs code (`engine.rs:335,385,428`); the no-obligations sentence needs the embedded-build condition (§1.3 B). The license entry itself (`:298`) is correct — keep it. | "Since v0.3 MultiTunnel can download the Xray-core engine itself on first connect (user-triggered, from the official XTLS GitHub releases — see DECISIONS D14). The archive is extracted behind a basename allowlist; MultiTunnel then records SHA256 hashes of the extracted files in a local SHA256SUMS and checks the cache against them on later runs (accept-with-warn by default; `MULTITUNNEL_ENGINE_STRICT=1` refuses mismatches). This is local tamper-evidence, not verification against an upstream-published digest. In the shipped release builds no Xray bits are included — the engine is fetched from XTLS at user request, and MPL-2.0 imposes no obligations on this project's own source distribution. (A hypothetical build embedding an engine zip via `MT_EMBED_ENGINE` would redistribute Xray-core and trigger MPL-2.0 §3.2 source-availability duties for that artifact; such a build must pin the exact upstream tag and ship its license/source notice.)" |
| 4 | `QUICKSTART.md:23-24` | "Nothing else to install: the Xray engine is downloaded and verified by the app itself on first connect, and link bonding runs in-process." | Same misleading "verified" (local self-consistency only, §1.1). | "Nothing else to install: the Xray engine is downloaded by the app itself on first connect (latest official XTLS release; the cache is hash-checked locally thereafter), and link bonding runs in-process." |
| 5 | `LICENSE:23-25` and `THIRD_PARTY_NOTICES.md:16-17,294` | "Xray-core (MPL-2.0) and net-merge (MIT) run as separate processes and are not redistributed here." / "No GPL/AGPL/MPL component is linked into any binary." / heading "NOT redistributed in the zips" | **Correct for official release builds** (release.yml:30 plain build) — no change to the license name. Onlyneeds a conditional qualifier so a future embedded/native-MPL build cannot silently falsify them. | Append to `LICENSE:25` sentence: " (Official release builds—as built by `.github/workflows/release.yml`—embed no engine; a build embedding an engine zip or reusing Xray source would be licensed/noticed accordingly.)" Mirror a one-line version in `THIRD_PARTY_NOTICES.md` at `:17` and `:294`. |

No other operative doc was found misstating the Xray license: `DECISIONS.md`
D14 (`:88`-area) correctly describes resolution order without naming a wrong
license, and D11 correctly scopes the native-port problem.

---

## Part 2 — S7 design gate

### 2.1 Verification of E68 conclusions against current main

E68 was written against `35e42d3`. Between `35e42d3` and main `f3e4f6f`
(PR #23 merge), `git diff --stat` over the S7-relevant set
(`src/real_service.rs`, `crates/mt-engine`, `crates/mt-platform`,
`tests/e2e_real_xray.rs`, `README.md`, `THIRD_PARTY_NOTICES.md`) shows
**zero changes**; the only S7-adjacent deltas are `src/core_proc.rs` (test
assertion text only, E68 R5) and `harness/ROADMAP.md` S26 closeout notes.
E68's S7 findings therefore carry to main verbatim. Spot re-verification
(main line numbers):

| E68 claim | Status on `f3e4f6f` |
|---|---|
| Single production seam `EngineLinkFactory` → one `ManagedEngine` per adapter, injected as `mt_net::Outbound`; `temp_link_for` reuses it | **Confirmed.** `src/real_service.rs:358` struct, `:390` `impl LinkFactory`, `:233` trait (`build -> Vec<Arc<dyn Outbound>>`); `temp_link_for` at `:2938` calls `core.factory.build(...)`. Seam targets: `crates/mt-net/src/lib.rs:45` `trait Outbound` (`name/connect/probe`). |
| Accepted subset exactly VLESS×REALITY×TCP, flow absent/`xtls-rprx-vision`; everything else rejected pre-engine | **Confirmed.** `endpoint_from_profile` `src/real_service.rs:438` (+`ENGINE_FLOW` `:159`); profile model at `crates/mt-links/src/lib.rs:148,170,180`. |
| Config generation is the whole protocol surface; vision hardcoded, mux off, `sendThrough` pin | **Confirmed.** `crates/mt-engine/src/lib.rs:55` `VlessRealityEndpoint` (no flow field), `:121` `generate_config`, `:143` vision pinned, `:162` mux disabled. |
| `ManagedEngine` lifecycle: lazy spawn, 0600 config, respawn budget, honest payload probe, S24 bind re-resolution | **Confirmed.** `crates/mt-engine/src/engine.rs:255,322,511,570,1091,1159` (`ensure_alive/spawn_cycle/spawn_once/impl Outbound/payload_probe` — payload probe requires response bytes, handshake-only success rejected). |
| EngineLocator: env → exe-dir → SHA256SUMS cache → embedded → latest download; server script likewise latest | **Confirmed** (§1.1 table). One sharpening E68 understated: "SHA256SUMS-verified cache" verifies against MultiTunnel's *own* post-install sums, accept-by-default (`engine.rs:246-264,428`) — see corrected docs §1.5 #2/#3. |
| No direct crypto/TLS dep in data-plane crates; `ring/rustls/sha2/chacha20` transitive in lock | **Confirmed with versions:** `Cargo.lock` has `ring 0.17.14`, `rustls 0.23.46`, `sha2 0.10.9`, `chacha20 0.10.2`, `zeroize 1.9.1`, `subtle 2.6.1`, `rand 0.10.4` (all via reqwest/rustls trees). `hkdf`, `aes-gcm`, `x25519-dalek` are **absent** from the lock — `ring` already provides X25519/HKDF/AEAD/SHA-256 primitives, so a spike needs no new crate for primitives unless D0 chooses RustCrypto instead (then: new deps, separate authorization, notices regen). `mt-engine`/`mt-net`/`mt-bond` Cargo.tomls confirm tokio/serde/tracing only (`mt-bond` adds `socket2 0.6` at `crates/mt-bond/Cargo.toml:25`). |
| Legacy v0.2 path is a second engine user (`xrayconf`+`supervisor`+`core_proc`) | **Confirmed live:** `src/main.rs:167` (`xrayconf::render`), `:559` (`Supervisor::new`); `src/core_proc.rs:117-119` spawns `xray run -c`. |
| License discrepancy MIT vs Apache-2.0 vs MPL-2.0 | **Confirmed, still present on main** (§1.2, §1.5). |
| No fuzz/bench harness in repo | **Confirmed:** no `fuzz/`, benches, or criterion anywhere in `ls-tree`; the only Xray rig is the env-gated `tests/e2e_real_xray.rs` (`MT_E2E_XRAY=1`, `:18-31,329,478`, real-dest requirement `:24-29`). Spike must bring its own harness (§2.6–2.7). |

### 2.2 Options compared

| Option | Description | Benefit | Effort/Risk | Verdict |
|---|---|---|---|---|
| **A. Continue ManagedEngine** | Status quo production: per-adapter Xray child + loopback SOCKS hop. | Zero new risk; proven interop (unpinned latest is also its drift risk). | Lowest effort. Retains download/cache/verify machinery, child-process failure classes, config files containing UUID. | **Remains production default during and after the spike.** Fallback path in all cases. |
| **B. Bounded native component behind `LinkFactory` + fallback** | One native `Outbound` for the exact engine-supported subset (§2.3), capability-gated per profile, engine fallback, kill-switch. | Removes per-link child process/download for the common case; UUID never touches disk config; testable behind existing seam with no daemon/server coordination. | Medium effort, concentrated risk (REALITY auth + TLS stack + vision semantics). Reversible. | **RECOMMENDED — design/spike only (§2.10).** |
| **C. Complete native core** | Retire ManagedEngine; implement full profile surface (vmess/ss/trojan, TLS, ws/grpc/httpupgrade, all fingerprints/flows) + legacy path. | "Single binary" end-state. | Very high: unbounded protocol surface the parser accepts but users' servers may not use; moving unpinned server target; legacy-CLI disposition; MPL provenance at scale. No measured user pain justifies it (E68: top backlog item is engine-independent). | **NO-GO.** Revisit only after B passes gates *and* profile telemetry shows demand beyond the bounded subset. |
| **D. Defer** | Park S7 indefinitely; no design work. | Zero spend. | Forecloses the strategic benefit; licensing doc errors (§1.5) still need fixing regardless — that part is not optional under any option. | **Fallback disposition** if B's preconditions (§2.10) cannot be staffed. Not recommended as the whole answer because D0 is cheap and settles licensing/crate/interop questions definitively. |

### 2.3 Recommended design (Option B) — boundary and scope

**Exact component boundary.** A new spike-only component implementing
`mt_net::Outbound` (`crates/mt-net/src/lib.rs:45`), selected inside the
existing factory seam and nowhere else:

- **New code:** `crates/mt-reality/` (working name; D0 may instead place a
  module inside `mt-engine` — decision recorded in D0, but the *boundary*
  below is fixed either way). Public surface: one struct,
  `NativeRealityOutbound::new(endpoint, bind_source)` mirroring
  `ManagedEngine::new(spec, locator, state_dir, log_dir)`
  (`engine.rs:259`) minus locator/dirs — no child process, no config file,
  no log file. It consumes the existing `VlessRealityEndpoint`
  (`crates/mt-engine/src/lib.rs:55`) and `SendThroughSource` (`:97-115`)
  types; dependency direction `mt-reality → mt-engine (types), mt-net`;
  `mt-engine` does not depend back.
- **Wiring (only touch point):** `EngineLinkFactory::build`
  (`src/real_service.rs:390-432`). Per profile: capability check (§2.3
  matrix) → native per bonded adapter (bind source attached exactly as
  today, `:416-431`); otherwise → `ManagedEngine` unchanged. `temp_link_for`
  (`:2938`, exit-IP/speed probes) inherits the same routing automatically.
- **Kill-switch/fallback:** spike stage = env `MULTITUNNEL_NATIVE_REALITY`
  (unset/0 = engine-only, the default; `1` = native-eligible profiles go
  native). A `SettingsView` field is a *later* production stage (serde-default
  discipline), not spike scope. Runtime fallback: if native build/probe
  fails during connect setup, rebuild that carrier via ManagedEngine **once**,
  log tag + class only (D9: no credential values), and pin the session to
  engine — no flap loop, no mid-session transparent swap.
- **Explicit non-boundaries:** no changes to `mt-bond` framing/caps
  (`crates/mt-bond/src/frame.rs:38` `MAX_PAYLOAD` untouched), mt-net traits,
  the merge daemon, server scripts, or the legacy v0.2 path
  (`core_proc`/`xrayconf`/`supervisor` stay on the external binary
  indefinitely in this scope; deleting legacy is a separate decision).

**Protocol scope (capability matrix — anything outside → ManagedEngine,
never an error, never a partial native attempt):**

| Dimension | Native-eligible | Else |
|---|---|---|
| Protocol/security/transport | VLESS × REALITY × TCP (`endpoint_from_profile` subset, `real_service.rs:438`) | Engine path (or existing polite error for non-convertible profiles — unchanged) |
| Flow | absent or `xtls-rprx-vision` (`ENGINE_FLOW`, `:159`) | Engine |
| Fingerprint | `chrome` only | Engine |
| `spider_x` | `None`→`"/"` or `"/"` | Engine |
| `short_id` | ≤16 hex chars, decodes cleanly | Engine |
| `public_key` | 43-char base64url → 32 bytes | Engine |
| `sni` | non-empty, = dest host | Engine |

**Per-carrier behavior to implement (spike):** (1) bound TCP connect to
`address:port` from the adapter's *current* IPv4 (re-resolved per connect via
`SendThroughSource`, S24 parity; `socket2`-bound std socket →
`tokio::TcpStream::from_std`; IPv4-bind semantics matched, unbound = OS-chosen);
(2) TLS 1.3 client handshake in REALITY mode — Chrome-ordered ClientHello
(ciphers/extensions/GREASE/key_share/ALPN), ephemeral X25519 via `ring`,
`session_id` auth embedding (auth material encrypted to `pbk`, `sid` check,
timestamp — exact construction pinned in the D0 behavior spec from
black-box observation, *not* transcribed from Go source under Path 1);
(3) server-flight parse + transcript/HKDF key schedule, borrowed-cert
tolerance without PKI verification but with honest failure (an
unauthenticated/fallback-to-dest flight must fail the connect, never present
as tunneled); (4) VLESS request encoding (version/UUID/flow-addon/TCP cmd/
target in domain/IPv4/IPv6 forms per `TargetAddr`); (5) record layer +
vision treatment as an explicit, measured D0 decision — naive
encrypt-everything vs TLS-in-TLS direct splice — with padding policy stated;
(6) `Outbound` parity: `connect` + payload-honest `probe` (real bytes through
the tunnel, mirroring `payload_probe` at `engine.rs:1159`), cancellation-safe
handshake (drop = socket teardown, no leaked state), bounded buffers
(single-record caps, no unbounded queues — the parked-cap lesson),
EOF/half-close mapping (`close_notify` vs FIN) pinned by tests, `TCP_NODELAY`.

### 2.4 Interop test plan vs stock Xray

- **Pinned fixtures (spike-local, recorded in the harness):** two stock Xray
  server builds — latest stable at spike start + one prior minor — each
  recorded by exact tag and binary SHA256, invoked via the existing rig
  conventions (`XRAY_BIN`, `tests/e2e_real_xray.rs:107-117`). Floating
  "latest" is forbidden inside spike tests (it is the product's current
  drift risk; the spike exists to remove guesswork, and §1.1 shows the
  product itself never pins).
- **Server fixture:** stock Xray server, VLESS+REALITY inbound → freedom →
  loopback echo / `mt_bond::serve`, mirroring `e2e_real_xray.rs:329,478`
  topology; **real dest required** (`www.bing.com:443` per `:24-29` — a
  synthetic `openssl s_server` dest invalidates every REALITY handshake).
  Test-only credentials (`TEST_*` loopback keys in the rig) — never real
  profile material in fixtures.
- **Cases:** correct `pbk/sid` → payload integrity (1 B, 16 KiB, 1 MiB,
  fragmented writes, 4 concurrent streams); wrong `pbk` → honest failure;
  wrong/expired `sid` → honest failure (never "connected to dest"); truncated/
  garbage server flight → parse failure, no panic; target forms (domain,
  IPv4, IPv6); adapter re-address heal (S24 parity via bind probe);
  probe honesty against a dead server; bonding over 2 native carriers in
  both per-connection and stream modes (reuse rig shapes); idle/large-transfer
  vision behavior.
- **Routing tests:** every matrix row outside §2.3 → ManagedEngine selected
  (factory unit tests, `FakeFactory` pattern at `real_service.rs:3165`).

### 2.5 Security/crypto review requirements (gating)

- **Primitives only, no hand-rolled field arithmetic:** `ring 0.17.14`
  (already locked) for X25519/HKDF-SHA256/ChaCha20-Poly1305-or-AES-GCM/SHA-256
  and `SystemRandom` ephemerals; `subtle 2.6.1` (locked) for constant-time
  `sid`/auth compares; `zeroize 1.9.1` (locked) for ephemeral/session keys.
  Choosing RustCrypto crates instead = new direct deps → separate
  authorization + `THIRD_PARTY_NOTICES.md` regeneration + MSRV-1.97 audit
  (`Cargo.toml:13`). Stock `rustls` config is **not** sufficient (DECISIONS
  D11) — the spike hand-drives the handshake around audited primitives; it
  does not fork rustls without a D0 decision.
- **Reviewer sign-off checklist (before any default-on; spike needs a named
  reviewer identified at D0):** auth-bypass confusion (fallback-to-dest must
  fail honestly); ClientHello fidelity (deviation = anti-probing regression,
  not cosmetics); `session_id` timestamp/replay window; cipher-suite
  acceptance (TLS 1.3 only, no downgrade); record/handshake size caps +
  allocation bounds vs hostile server flights; secret lifecycle (zeroize
  points, no `Debug`/logging of UUID/`pbk`/keys — D9 pattern, length-only
  errors); parser panic-freedom on adversarial input (see fuzzing).
- External crypto review is required before production default-on; the spike
  (loopback, test creds, off-by-default) requires the checklist review, not
  an external audit.

### 2.6 Fuzzing plan

No fuzz infrastructure exists in-repo today (verified §2.1) — the spike adds
dev-only harnesses (separate authorization; not production deps):

- **Targets:** (a) server handshake-flight parser, (b) TLS record-header /
  decrypt path inputs, (c) VLESS response-header parser. ClientHello
  construction is output-side — covered by golden/property asserts, not fuzz.
- **Tooling:** `cargo-fuzz`/libFuzzer if the toolchain is available on the
  rig; otherwise deterministic-seed mutation tests in the normal suite with
  the limitation recorded (Windows libFuzzer support is the known risk —
  D0 must confirm the rig OS, expected Linux).
- **Corpus discipline:** seeds only from synthetic test-cred flights
  generated in-rig; never commit captured real-server/user material.
  Spike exit run: ≥10 min/target, zero crashes/hangs/OOM-aborts; any finding
  = fix + regression corpus entry before exit.

### 2.7 Perf baseline method and gates

No bench harness exists (§2.1); spike measures with a gated rig script
(sameshape as `e2e_real_xray.rs`, loopback + ≥1 WAN path):

- **Method:** pinned server binary (§2.4) held constant; A/B interleaved
  (ManagedEngine vs native, order alternated), ≥5 reps, warmup discarded,
  medians reported. Metrics: single-carrier throughput (1 MiB/16 MiB),
  handshake latency (connect→first payload byte), small-request latency
  through bond, CPU per delivered bit, RSS delta per carrier, concurrency
  1/4/16. CPU: rig process-time accounting on Linux (parent+child for engine
  arm) with Windows smoke-only.
- **Proposed gates (D0 ratifies exact numbers before coding):** throughput
  median ≥ engine −5%; CPU/bit ≤ engine +10%; handshake p50 ≤ engine +25%;
  memory/carrier < engine (no child process — expected win, must still be
  measured); zero correctness regressions (§2.4). Any miss = **DEFER**
  production path (spike branch may remain off-by-default only if the lead
  explicitly accepts it) — not a tuning footnote. Go Xray's vision fast path
  is the bar; a correct-but-naive record layer losing on CPU/bit is a
  plausible outcome the gate exists to catch.

### 2.8 Windows/Linux compatibility

- Primary target Windows (GUI client); Linux rig for server + CPU numbers.
  Bound-connect via `socket2` + `from_std` is cross-platform; spike scope is
  IPv4 bind (current `SendThroughSource` returns IPv4 strings) with unbound
  dual-stack explicitly documented as untested-in-spike.
- No child process ⇒ Job Object/kill-on-drop machinery (`core_proc.rs`,
  `engine.rs` Windows arms) is bypassed, not ported — lifecycle simplifies.
- Constraints D0 must verify: MSRV `rust-version = "1.97"` (`Cargo.toml:13`)
  for chosen crates; `ring` builds under the windows-gnu zig cross path
  (stage gate `cargo check --target x86_64-pc-windows-gnu`); no new
  platform deps in `mt-net`/`mt-bond` (component lives in its own crate).

### 2.9 Migration / rollback

- **Data:** none. Profiles/settings/store formats untouched in spike scope
  (env kill-switch only); no server change; no daemon coordination
  (carriers are byte streams — `mt-bond` above the seam is unaffected,
  including post-E68 hardening: S7-relevant code is unchanged since
  `35e42d3`, §2.1).
- **Rollback:** unset the env switch (or revert the factory branch) →
  ManagedEngine, byte-identical behavior to today. Spike code ships
  off-by-default or not at all; there is no migration to unwind.
- **Legacy path:** untouched indefinitely (§2.3 non-boundaries). "Retire the
  managed engine for good" (ROADMAP S7) additionally requires a legacy-path
  decision (delete vs keep) — out of spike scope, tracked as follow-up.

### 2.10 Explicit recommendation and spike acceptance criteria

**Recommendation: GO — Option B bounded spike, design-first, under separate
authorization.** Production remains Option A throughout. This GO covers, in
order: **D0 design** (no implementation) → **prototype spike** behind the
env kill-switch → gate review. It does **not** authorize default-on,
SettingsView plumbing, legacy-path changes, or new direct dependencies
beyond the dev-only fuzz harness (each needs its own decision).

**Preconditions (all five before prototype code; missing any ⇒ DEFER):**

1. §1.5 doc corrections applied (ROADMAP/README/THIRD_PARTY/QUICKSTART/LICENSE
   qualifier) + erratum recorded in `DECISIONS.md`.
2. Provenance path chosen and recorded (Path 1 black-box recommended, §1.4)
   with implementation rules (who may consult Xray source, when).
3. Capability matrix (§2.3) + vision treatment + EOF mapping pinned in a D0
   behavior spec derived from observation.
4. Crypto crate choice settled from in-lock candidates (§2.5) with MSRV/
   windows-gnu audit; any new dep separately authorized.
5. Pinned two-version interop rig (§2.4) + perf gates (§2.7) staffed,
   including a named security reviewer (§2.5).

**Spike exit acceptance criteria (all required for a production discussion):**

- Interop: §2.4 cases pass on both pinned server versions, per-connection
  and stream-bonded; wrong-`pbk`/`sid` fail honestly.
- Routing/fallback: matrix-external profiles use ManagedEngine; kill-switch
  off = engine-only; one-shot session fallback works, no flap.
- Parity: payload-honest probe; S24 re-address heal; mt-bond integration
  suite green over native carriers; EOF/half-close/cancellation tests added.
- Security: D9 no-secret tests, constant-time compares, zeroization points,
  fuzz targets clean (§2.6 budget), checklist review signed (§2.5).
- Perf: §2.7 gates met on loopback + WAN, numbers recorded in the spike
  report (not just "pass").
- Hygiene: fmt/clippy host + windows-gnu clean, workspace tests green,
  notices updated iff deps changed, provenance log reviewed.

**Disposition triggers:** any acceptance miss → **DESIGN-REVISION** (fix and
re-gate) or **DEFER** (perf/security miss) at lead's call; an interop failure
mode that cannot distinguish auth failure from dest-fallback → **NO-GO**
(never ship a native path that can silently "connect" to the dest).
Option C remains **NO-GO** regardless of spike outcome (§2.2).

---

## Appendix — evidence index (main `f3e4f6f`)

- Download/latest: `crates/mt-platform/src/update.rs:29-30,67,83-87`;
  `crates/mt-platform/src/engine.rs:10-16,222,246-264,270-285,335,385,428`;
  `server/setup-xray-reality.sh:172-174,271-297`; `README.md:133-134`;
  `.github/workflows/release.yml:30,38-57`; `crates/mt-platform/build.rs:3-7,22-24`;
  `crates/mt-platform/Cargo.toml:28` (`embedded = []`, non-default).
- License: upstream `LICENSE` fetched 2026-12-12 (MPL-2.0, Exhibit A);
  `THIRD_PARTY_NOTICES.md:16-17,294-310`; `LICENSE:23-25`;
  wrong: `README.md:795-797`, `harness/ROADMAP.md:291-294`,
  `QUICKSTART.md:23-24`; historical: `PROJECT_MEMORY.md:1891-1892`.
- Seam/scope: `src/real_service.rs:159,233,358,390,438,2938`;
  `crates/mt-engine/src/lib.rs:55,97-115,121,143,162`;
  `crates/mt-engine/src/engine.rs:255,322,511,570,1091,1159`;
  `crates/mt-net/src/lib.rs:45`; `crates/mt-links/src/lib.rs:148,170,180`;
  `crates/mt-bond/src/frame.rs:38`;
  legacy: `src/main.rs:167,559`, `src/core_proc.rs:117-119`.
- Deps/MSRV: `Cargo.lock` (`ring 0.17.14`, `rustls 0.23.46`, `sha2 0.10.9`,
  `chacha20 0.10.2`, `zeroize 1.9.1`, `subtle 2.6.1`); `Cargo.toml:13`;
  `crates/mt-bond/Cargo.toml:25`; `harness/memory/DECISIONS.md` D11/D14.
- Rig: `tests/e2e_real_xray.rs:18-31,107-124,329,478`.

*Method: `git grep`/`git show` against `f3e4f6f` in
`C:\Users\Maniesh\MultiTunnel`; diff `35e42d3..f3e4f6f` over the S7 set;
upstream LICENSE via webfetch. No builds, tests, edits, or remote writes.*
