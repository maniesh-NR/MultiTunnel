//! `RealService` — the production [`mt_service::MtService`] backend (wave 3).
//!
//! # CONTRACT
//!
//! Implements the frozen UI contract [`mt_service::MtService`] EXACTLY
//! (`crates/mt-service/src/lib.rs`): every method, every payload shape; all
//! error strings are user-facing and NEVER contain credential values
//! (uuid/password/pbk) — mt-links' parse errors are already redacted and are
//! passed through verbatim. The GUI (`mt_app::run_app`) talks to this through
//! `Arc<dyn MtService>`. v0.2 CLI behavior (supervisor, connect/doctor/import/
//! generate/tray) is untouched and stays green.
//!
//! # IMPLEMENTATION NOTES (wave-3 "pick one and document it" decisions)
//!
//! 1. **Paths**: profiles live at `<config_dir>/profiles.json`, settings at
//!    `<config_dir>/settings.json`, engine state/logs under the mt-platform
//!    `state_dir()`/`log_dir()`. `RealService::new()` resolves them through
//!    `mt_platform` (env overrides honored); tests use
//!    [`RealService::with`] to inject scratch dirs instead of mutating env.
//! 2. **Local ports**: read from settings.json (`socks_port`/`http_port`,
//!    defaults 10808/10809 — the v2rayN convention this app inherits). Port
//!    `0` means "ephemeral loopback bind" (tests use it; a real system-proxy
//!    write with port 0 would be pointless, and `system_proxy` is simply
//!    skipped when the bind is ephemeral).
//! 3. **Data plane**: one active profile → one link (v0.3 wire-up). The
//!    [`ProxyServer`] owns SOCKS5+HTTP inbounds, the [`Router`] and link
//!    spreading; `Action::Direct` traffic is served by the server's internal
//!    direct outbound, so no extra link is built here. Aggregation with a
//!    single engine link is a hot spare waiting for future multi-profile
//!    support (the router/aggregator code paths are identical).
//! 4. **Engine isolation**: spawning Xray is kept OUT of RealService's test
//!    surface behind the [`LinkFactory`] trait. Production uses
//!    [`EngineLinkFactory`] (locator + [`ManagedEngine`], lazily spawned on
//!    first probe/connect — binary resolution/download is the engine's job);
//!    tests inject a loopback fake. Kill-on-drop is preserved: dropping the
//!    session drops the last `Arc<dyn Outbound>` to the engine, which kills
//!    the child.
//! 5. **Endpoint conversion** ([`endpoint_from_profile`]): only
//!    `Vless` × `Reality` × `Transport::Tcp` is wired for v0.3; everything
//!    else is REJECTED with a polite, credential-free message (never a
//!    silent skip — the user must see why a profile cannot drive the engine).
//!    `flow` must be `xtls-rprx-vision` or unset (the engine config pins
//!    vision; see mt-engine's module docs for why mux/flow are frozen).
//! 6. **State machine** (`Disconnected|Connecting|Connected|Failed`, mirrored
//!    to the GUI through `StateChanged` events): `connect()` — no-op unless
//!    `Disconnected`/`Failed`; sets `Connecting`, builds links, starts the
//!    server, probes the link; `Connected` on the first successful probe,
//!    `Failed` on exhaustion (factory error, bind failure, probe error or
//!    timeout — the server is torn down again before `Failed` is reported).
//!    `disconnect()` stops the server (shutdown watch + sender drop), waits
//!    for the tasks, restores the system proxy and reports `Disconnected`.
//!    Disconnect during `Connecting` sets a request flag the in-flight
//!    connect honors right after its probe. `connect()`/`disconnect()` must
//!    be called from within a tokio runtime (the GUI's iced runtime provides
//!    one; this library never creates its own — global rule 7).
//! 7. **Probe target**: settings `probe_target` (`host:port`, default
//!    `connectivitycheck.gstatic.com:80`). The probe is a full round trip
//!    through the link, so it touches the network by design; tests point it
//!    at loopback.
//! 8. **System proxy**: legacy `crate::sysproxy` (WinINET, snapshot +
//!    restore, no-op on non-Windows) is applied AFTER `Connected`, driven by
//!    `SettingsView.system_proxy`, non-fatal (failure is logged, the tunnel
//!    stays up). The proxy address is the HTTP listener; the override is the
//!    v0.2 full LAN-bypass default (`crate::config::default_proxy_override()`,
//!    S6-REV-C P1-4). `connect_flow` begins with a best-effort stale-snapshot
//!    self-heal (v0.2 connect step 0 / D5). When disabled (or the bind is
//!    ephemeral) nothing is written — no registry touch, no snapshot file.
//! 9. **StatusSnapshot**: state from the state machine; `active_profile` is
//!    the active profile's tag; `up_since` is a UTC timestamp formatted by
//!    [`fmt_utc`] (dependency-free civil-from-days, no chrono); `restarts`
//!    counts successful connect cycles of this service instance (engine
//!    respawns are internal to ManagedEngine and not surfaced); `links` come
//!    from the live aggregator snapshot merged with byte counters accrued
//!    from `ConnClosed` events. Empty link list while disconnected.
//! 10. **Events**: a `ServiceEvent` broadcast re-publishes mapped
//!     `ProxyEvent`s (pump task: `LinkHealth→LinkUpdated`, `Tick→Throughput`,
//!     `Conn*→LogLine`) plus state changes. Buffer 256; slow GUI receivers
//!     lag (drop-oldest) by tokio broadcast semantics — never block the pump.
//! 11. **Id-or-tag lookup**: `set_active_profile`/`remove_profile`/
//!     `test_latency` accept the profile id OR its tag (the CLI speaks tags,
//!     the GUI speaks ids; one lookup path, documented here).
//! 12. **Settings application**: `set_settings` persists first, then applies
//!     the autostart flag through `mt_platform::autostart_*` with the
//!     current executable; an autostart failure is reported as `Err` but the
//!     setting stays persisted (honest UI, no hidden retries). The merge
//!     policy string is mapped leniently (unknown → `Failover` + warn).
//! 13. **Locks**: all shared mutable state sits behind poison-tolerant
//!     `std::sync` locks (see [`lock`]) and is NEVER held across an `.await`;
//!     the session mutex only guards insert/remove of the whole session.
//! 14. **CLI**: `profiles` (see [`crate::profiles`]) and `gui` reuse this
//!     module's paths/settings shapes so the CLI, GUI and service agree on
//!     one on-disk format.
//! 15. **Adapter bonding (S7)**: `SettingsView::bonded_adapters` holds
//!     adapter ids; at connect time they are resolved against the CURRENT
//!     machine enumeration ([`resolve_bonded`]) and the engine factory
//!     builds ONE `ManagedEngine` PER bonded adapter (`sendThrough` binds
//!     its outgoing socket to that adapter's IPv4 — Windows source-address
//!     binding selects the egress interface), each with a distinct tag
//!     (`"profile [adapter]"`) so config/log files never collide. The
//!     aggregator + merge policy then spread individual TCP connections
//!     across the per-adapter links — the net-merge bonding model, mux-off
//!     contract preserved. Unknown ids or IPv4-less adapters are skipped
//!     with a warning (fail-open: a USB modem unplugged between selection
//!     and connect must not black-hole the tunnel); empty selection = one
//!     unbound link, the OS routing table decides (v0.3 behavior).
//!     `set_bonded_adapters` validates ids, persists, and RESTARTS a live
//!     session so the new link set takes effect immediately. `set_settings`
//!     NEVER writes `bonded_adapters` (the Adapters screen owns that field
//!     via `set_bonded_adapters`; a stale GUI settings copy must not
//!     clobber a fresh selection).

use std::collections::HashMap;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, RwLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use mt_bond::compression::{BondCompression, CodecKind, CompressionRequest};
use mt_bond::BondOutbound;
use mt_links::{parse_share_link, Profile, ProfileStore, Protocol, Security, Transport};
use mt_net::{
    Action, Host, MergePolicy, Outbound, ProxyEvent, ProxyServer, Router, Rule, RuleMatcher,
    TargetAddr,
};
use mt_platform::NetAdapter;
use mt_service::{
    adapter_of_link_name, AdapterView, CompressionDirectionStats, CompressionState,
    CompressionStatus, ExitInfo, LinkStatus, MtService, ProfileDetails, ProfileView, RecoveryPhase,
    RecoveryStatus, RuleView, ServiceEvent, ServiceState, SettingsView, SpeedTestInfo,
    StatusSnapshot,
};
use tokio::sync::broadcast;

use crate::Error;

/// E92 test-only seam: a global adapter-inventory override for isolated
/// recovery tests. Production builds compile this out. Set via
/// set_test_adapter_inventory before constructing a rig; read via
/// current_enumeration. Serialized by the rig lock in tests.
#[cfg(test)]
static TEST_ADAPTER_INVENTORY: std::sync::Mutex<Option<Vec<NetAdapter>>> =
    std::sync::Mutex::new(None);

#[cfg(test)]
fn set_test_adapter_inventory(inventory: Vec<NetAdapter>) {
    *lock(&TEST_ADAPTER_INVENTORY) = Some(inventory);
}

#[cfg(test)]
fn current_enumeration() -> Vec<NetAdapter> {
    lock(&TEST_ADAPTER_INVENTORY)
        .clone()
        .unwrap_or_else(mt_platform::enumerate_adapters)
}

#[cfg(not(test))]
fn current_enumeration() -> Vec<NetAdapter> {
    mt_platform::enumerate_adapters()
}

/// E92 test-only: global engine policy override applied by EngineLinkFactory::build.
#[cfg(test)]
static TEST_ENGINE_POLICY: std::sync::Mutex<Option<mt_engine::EnginePolicy>> =
    std::sync::Mutex::new(None);

#[cfg(test)]
fn set_test_engine_policy(policy: mt_engine::EnginePolicy) {
    *lock(&TEST_ENGINE_POLICY) = Some(policy);
}

#[cfg(test)]
fn current_test_engine_policy() -> Option<mt_engine::EnginePolicy> {
    *lock(&TEST_ENGINE_POLICY)
}

/// E92 test-only: global engine observation collector used by EngineLinkFactory::build.
#[cfg(test)]
static TEST_ENGINE_EVENTS: std::sync::Mutex<Option<Arc<Mutex<Vec<mt_engine::EngineObservation>>>>> =
    std::sync::Mutex::new(None);

#[cfg(test)]
fn set_test_engine_events(collector: Arc<Mutex<Vec<mt_engine::EngineObservation>>>) {
    *lock(&TEST_ENGINE_EVENTS) = Some(collector);
}

#[cfg(test)]
fn current_test_engine_events() -> Option<Arc<Mutex<Vec<mt_engine::EngineObservation>>>> {
    lock(&TEST_ENGINE_EVENTS).clone()
}

/// E92 test-only: global engine command override (program+args) used by
/// EngineLinkFactory::build via with_command. Production builds compile
/// this out and use the locator-derived command.
#[cfg(test)]
static TEST_ENGINE_COMMAND: std::sync::Mutex<Option<mt_engine::EngineCommand>> =
    std::sync::Mutex::new(None);

#[cfg(test)]
fn set_test_engine_command(cmd: mt_engine::EngineCommand) {
    *lock(&TEST_ENGINE_COMMAND) = Some(cmd);
}

#[cfg(test)]
fn current_test_engine_command() -> Option<mt_engine::EngineCommand> {
    lock(&TEST_ENGINE_COMMAND).clone()
}

/// Default local SOCKS5 listen port (v2rayN convention).
pub const DEFAULT_SOCKS_PORT: u16 = 10808;
/// Default local HTTP proxy listen port.
pub const DEFAULT_HTTP_PORT: u16 = 10809;
/// Default full-round-trip probe target (`host:port`).
pub const DEFAULT_PROBE_TARGET: &str = "connectivitycheck.gstatic.com:80";
/// Budget for the connect-time link probe (covers a first-run engine
/// download; the engine downloads only via `locator.ensure()`).
const CONNECT_PROBE_BUDGET: Duration = Duration::from_secs(15);
/// How long `connect` waits for the server listeners to bind.
const BIND_WAIT: Duration = Duration::from_secs(8);
// S21: BIND_WAIT covers the server's own bind-retry budget
// (mt-net BIND_RETRY_BUDGET, 5 s) plus polling margin — a reconnect that
// races lingering-socket teardown waits, it does not fail.
/// Bind-wait poll slice.
const BIND_POLL: Duration = Duration::from_millis(10);
const NO_SELECTED_ADAPTER: &str = "No selected adapter has usable IPv4";
/// `ServiceEvent` broadcast buffer (slow GUI receivers lag, never block).
const EVENT_BUFFER: usize = 256;
/// S23 (v2rayN 7.25.6 parity): stale-log retention — files in the log
/// dir older than this are pruned at service construction.
const LOG_RETENTION_SECS: u64 = 7 * 24 * 3600;
/// S23: the newest N log files always survive the sweep (an active
/// diagnostics burst never loses its newest material).
const LOG_SWEEP_KEEP_NEWEST: usize = 40;
/// The flow the engine pins (mt-engine hardcodes vision in its config).
const ENGINE_FLOW: &str = "xtls-rprx-vision";
/// S19: overall budget for one exit-IP probe (unchanged; the temp-tunnel
/// variant also pays engine spawn inside this budget).
const EXIT_PROBE_BUDGET: Duration = Duration::from_secs(12);
/// S19: exit probe body cap (the identity document is tiny).
const EXIT_PROBE_MAX_BYTES: u64 = 64 * 1024;
/// S19: overall budget for one speed test (transfer time only; the
/// temp-tunnel setup also pays inside this window when offline).
const SPEED_TEST_BUDGET: Duration = Duration::from_secs(30);
/// S19: stop reading after this many bytes even if the server has more.
const SPEED_TEST_MAX_BYTES: u64 = 64 * 1024 * 1024;
/// S19: per-read stall limit inside a speed test — a server that trickles
/// slower than this yields the partial measurement instead of hanging.
const SPEED_TEST_STALL: Duration = Duration::from_secs(5);
/// S20 (Copilot round 2): the response-head buffer in a speed test is
/// capped INDEPENDENTLY of the 64 MiB payload limit — until `\r\n\r\n`
/// is found nothing counts toward `total`, so an endpoint streaming a
/// header-less byte flood would otherwise grow the buffer for the whole
/// 30 s budget. A legitimate HTTP head never approaches 64 KiB.
const SPEED_TEST_MAX_HEAD: usize = 64 * 1024;
/// S22: the upload payload size — one fixed POST body pushed through
/// the tunnel (mirrors the download default's 25 MB).
const SPEED_TEST_UPLOAD_BYTES: u64 = 25 * 1024 * 1024;
/// S19: the kill switch's black-hole proxy target — a loopback port
/// nothing legitimately listens on (discard). With the system proxy
/// pointed here, WinINET consumers get instant connection-refused
/// instead of silently going DIRECT after a spontaneous tunnel death
/// (fail-closed). Reuses `sysproxy::set` so the ORIGINAL pre-tunnel
/// snapshot stays intact for the eventual restore. While engaged the
/// app also BINDS the port (see [`spawn_blackhole`]) so a local process
/// cannot pre-bind it and turn the black hole into its own proxy.
const KILL_SWITCH_LOOPBACK: &str = "127.0.0.1:0";

/// Filesystem locations the service works with (injected in tests).
#[derive(Debug, Clone)]
pub struct ServicePaths {
    pub config_dir: PathBuf,
    pub state_dir: PathBuf,
    pub log_dir: PathBuf,
}

impl ServicePaths {
    /// Platform-resolved paths (mt-platform, env overrides honored).
    pub fn from_platform() -> Self {
        Self {
            config_dir: mt_platform::config_dir(),
            state_dir: mt_platform::state_dir(),
            log_dir: mt_platform::log_dir(),
        }
    }

    fn profiles_file(&self) -> PathBuf {
        self.config_dir.join("profiles.json")
    }

    fn settings_file(&self) -> PathBuf {
        self.config_dir.join("settings.json")
    }
}

/// Builds the outbound links for one profile.
///
/// The seam that keeps the Xray engine out of RealService's test surface:
/// production ([`EngineLinkFactory`]) resolves the locator and constructs a
/// [`ManagedEngine`] per link; tests inject fakes. `bonded` is the resolved
/// adapter selection (S7): empty → one unbound link; one entry per bonded
/// adapter otherwise. `Err` messages must be credential-free (they become
/// UI error strings).
#[async_trait::async_trait]
pub trait LinkFactory: Send + Sync {
    async fn build(
        &self,
        profile: &Profile,
        bonded: &[BondedAdapter],
    ) -> anyhow::Result<Vec<Arc<dyn Outbound>>>;
}

/// One selected adapter resolved to an engine bind address (S7). Built by
/// [`resolve_bonded`] at connect time; consumed by [`EngineLinkFactory`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BondedAdapter {
    /// Stable adapter id (as enumerated — Windows GUID / Linux ifname).
    pub id: String,
    /// Friendly name for engine tags and logs ("Wi-Fi").
    pub name: String,
    /// The local IPv4 the engine's `sendThrough` binds to.
    pub bind_ip: String,
}

/// Resolve persisted bonded-adapter ids against `adapters` (pure — the
/// caller passes the CURRENT enumeration so tests can inject fixtures).
/// Fail-open per id: unknown ids, IPv4-less adapters, and APIPA-only adapters
/// (E76 Incident A — cannot bind a usable source) are skipped with a warning;
/// the remaining adapters keep their settings-file order, duplicates collapse.
/// Valid private IPv4 is never rejected (only APIPA for binding).
pub fn resolve_bonded(ids: &[String], adapters: &[NetAdapter]) -> Vec<BondedAdapter> {
    let mut out: Vec<BondedAdapter> = Vec::new();
    for id in ids {
        if out.iter().any(|b| &b.id == id) {
            continue;
        }
        let Some(adapter) = adapters.iter().find(|a| &a.id == id) else {
            tracing::warn!("bonded adapter {id:?} is not present on this machine; skipping");
            continue;
        };
        // E76 Incident A: bind the FIRST NON-APIPA IPv4 (NetAdapter::bind_ip).
        // `ipv4.first()` would be APIPA for an APIPA-only adapter (DHCP failure),
        // which makes Xray fail with `bind: The requested address is not valid
        // in its context` (169.254.20.53:0 -> GCP:443). APIPA-only adapters are
        // skipped (they cannot reach the internet bound to APIPA); valid private
        // RFC1918 IPv4 remains a bindable source. Never unpin silently.
        let Some(ip) = adapter.bind_ip() else {
            if adapter.ipv4.is_empty() {
                tracing::warn!(
                    "bonded adapter {:?} has no IPv4 address (down or IPv6-only); skipping",
                    adapter.name
                );
            } else {
                tracing::warn!(
                    "bonded adapter {:?} has only APIPA (169.254.x.x, DHCP failure); \
                     skipping — cannot bind a usable source",
                    adapter.name
                );
            }
            continue;
        };
        out.push(BondedAdapter {
            id: adapter.id.clone(),
            name: adapter.name.clone(),
            bind_ip: ip.to_string(),
        });
    }
    out
}

/// Engine specs for one profile + resolved bonded adapters (pure; the
/// testable seam behind [`EngineLinkFactory`]). Empty `bonded` → exactly
/// one UNBOUND spec (v0.3 behavior). Otherwise one spec per adapter, tag
/// `"<profile-tag> [<name>]"` (deduplicated — two adapters may share a
/// friendly name), `send_through` = the adapter's bind IPv4.
pub fn engine_specs_for(profile: &Profile, bonded: &[BondedAdapter]) -> Vec<mt_engine::EngineSpec> {
    let Ok(endpoint) = endpoint_from_profile(profile) else {
        // Conversion errors are the factory's job to report (it re-runs
        // `endpoint_from_profile`); specs_for only runs on convertible
        // profiles in practice.
        return Vec::new();
    };
    if bonded.is_empty() {
        return vec![mt_engine::EngineSpec {
            tag: profile.tag.clone(),
            endpoint,
            send_through: None,
            log_level: None,
        }];
    }
    let mut used_names: Vec<String> = Vec::new();
    let mut specs = Vec::with_capacity(bonded.len());
    for a in bonded {
        let mut name = a.name.clone();
        if name.trim().is_empty() {
            name = a.id.clone();
        }
        // Distinct adapters can share a friendly name (two "Ethernet");
        // engine tag → config/log filename, so it MUST be unique.
        if used_names.contains(&name) {
            let mut n = 2;
            while used_names.contains(&format!("{name} #{n}")) {
                n += 1;
            }
            name = format!("{name} #{n}");
        }
        used_names.push(name.clone());
        specs.push(mt_engine::EngineSpec {
            tag: format!("{} [{}]", profile.tag, name),
            endpoint: endpoint.clone(),
            send_through: Some(a.bind_ip.clone()),
            log_level: None,
        });
    }
    specs
}

/// S24 (issue #4): LIVE bind source for one bonded adapter. The engine
/// consults it at EVERY spawn/respawn (`ManagedEngine::refresh_bind`), so
/// a tether/hotspot re-address heals at the next respawn instead of
/// blackholing the pinned `sendThrough` (WSAEADDRNOTAVAIL) for hours.
/// `None` = adapter gone or IPv4-less → the engine dials unpinned (the
/// engine defers the respawn rather than dialing unpinned.
struct AdapterBindSource {
    /// Stable adapter id (same id space as [`resolve_bonded`]).
    id: String,
}

impl mt_engine::SendThroughSource for AdapterBindSource {
    fn current_bind(&self) -> Option<String> {
        let adapters = current_enumeration();
        let a = adapters.iter().find(|a| a.id == self.id)?;
        let ip = a.bind_ip()?;
        // E94 (Phase E): an ambiguous bind IPv4 (another adapter holds the
        // same address) must never be bound. Return None so the engine
        // defers (NO_ADDRESS) instead of binding an ambiguous source or
        // silently substituting another interface. When the ambiguity
        // clears, the per-spawn re-resolve binds the pinned replacement.
        if adapters
            .iter()
            .any(|b| b.id != self.id && b.ipv4.contains(&ip))
        {
            return None;
        }
        Some(ip.to_string())
    }
}

/// Production factory: one [`ManagedEngine`] per VLESS+REALITY+TCP profile.
///
/// The engine is constructed lazily — it spawns its child on the first
/// probe/connect, resolving the binary through the locator (`ensure()` may
/// download; that happens inside the probe budget, not at GUI startup).
pub struct EngineLinkFactory {
    locator: Arc<dyn mt_engine::EngineLocator>,
    state_dir: PathBuf,
    log_dir: PathBuf,
    /// S9: the engine `loglevel` from Advanced settings, SHARED with the
    /// service Core (which refreshes it from settings.json at every
    /// connect; production new() passes the same cell into both).
    log_level: Arc<RwLock<Option<String>>>,
    /// E69: engine-log rotation caps `(max_bytes, retained)` from
    /// settings, SHARED with the service Core the same way (refreshed
    /// at every connect; `0` bytes selects the engine default).
    log_rotation: Arc<RwLock<(u64, usize)>>,
}

impl EngineLinkFactory {
    pub fn new(
        locator: Arc<dyn mt_engine::EngineLocator>,
        state_dir: PathBuf,
        log_dir: PathBuf,
    ) -> Self {
        Self {
            locator,
            state_dir,
            log_dir,
            log_level: Arc::new(RwLock::new(None)),
            log_rotation: Arc::new(RwLock::new((0, 3))),
        }
    }

    /// Share the log-level cell with the service Core (production wiring).
    pub fn shared_log_level(mut self, cell: Arc<RwLock<Option<String>>>) -> Self {
        self.log_level = cell;
        self
    }

    /// E69: share the log-rotation cell with the service Core
    /// (production wiring, same pattern as [`Self::shared_log_level`]).
    pub fn shared_log_rotation(mut self, cell: Arc<RwLock<(u64, usize)>>) -> Self {
        self.log_rotation = cell;
        self
    }
}

#[async_trait::async_trait]
impl LinkFactory for EngineLinkFactory {
    async fn build(
        &self,
        profile: &Profile,
        bonded: &[BondedAdapter],
    ) -> anyhow::Result<Vec<Arc<dyn Outbound>>> {
        // Conversion first: a non-convertible profile is a user-facing
        // error (module note 5), not an empty link list.
        endpoint_from_profile(profile).map_err(anyhow::Error::msg)?;
        let mut specs = engine_specs_for(profile, bonded);
        // S9: apply the Advanced-settings log level to every engine spec.
        let level = wlock(&self.log_level).clone();
        for spec in &mut specs {
            spec.log_level = level.clone();
        }
        if specs.is_empty() {
            anyhow::bail!(
                "profile {:?}: no engine specs (endpoint conversion failed)",
                profile.tag
            );
        }
        // S24 (issue #4): every BOUND engine gets a live bind source keyed
        // by its adapter id (specs are built one-per-bonded-adapter in
        // order, so the zip lines each spec up with its own adapter).
        let mut out = Vec::with_capacity(specs.len());
        let sources = bonded
            .iter()
            .map(|a| Some(AdapterBindSource { id: a.id.clone() }))
            .chain(std::iter::repeat_with(|| None));
        for (spec, source) in specs.into_iter().zip(sources) {
            let mut engine = mt_engine::ManagedEngine::new(
                spec,
                Arc::clone(&self.locator),
                self.state_dir.clone(),
                self.log_dir.clone(),
            );
            #[cfg(test)]
            if let Some(policy) = current_test_engine_policy() {
                engine = engine.with_policy(policy);
            }
            #[cfg(test)]
            if let Some(cmd) = current_test_engine_command() {
                engine = engine.with_command(cmd);
            }
            if let Some(source) = source {
                engine = engine.with_bind_source(Arc::new(source));
            }
            // E90 (Phase G): production lifecycle-event consumer. The E89
            // sink existed but no production code registered one, so engine
            // lifecycle was unobservable outside the engine log file. This
            // handler forwards REDACTED lifecycle transitions (tag, port,
            // pid, attempt, typed reason — never destinations or credential
            // material) to tracing. It captures nothing mutable and takes
            // no locks, so it cannot block or deadlock engine management
            // (emits also never run under the engine state lock).
            engine = engine.with_lifecycle_handler(Arc::new({
                #[cfg(test)]
                let test_events = current_test_engine_events();
                #[cfg(not(test))]
                let _test_events: Option<
                    Arc<Mutex<Vec<mt_engine::EngineObservation>>>,
                > = None;
                move |observation: mt_engine::EngineObservation| {
                    #[cfg(test)]
                    if let Some(collector) = &test_events {
                        if let Ok(mut vec) = collector.lock() {
                            vec.push(observation.clone());
                        }
                    }
                    use mt_engine::EngineEvent::*;
                    let ev = observation.event;
                    match ev {
                        StartRequested { tag, attempt, cold } => tracing::info!(
                            target: "mt_engine::lifecycle",
                            tag,
                            attempt,
                            cold,
                            "engine start requested"
                        ),
                        ProcessCreated { tag, pid } => tracing::info!(
                            target: "mt_engine::lifecycle",
                            tag,
                            pid,
                            "engine process created"
                        ),
                        JobAssigned { tag } => tracing::debug!(
                            target: "mt_engine::lifecycle",
                            tag,
                            "engine assigned to kill-on-close job"
                        ),
                        Started { tag, port } => tracing::info!(
                            target: "mt_engine::lifecycle",
                            tag,
                            port,
                            "engine started (listener ready, child verified)"
                        ),
                        StartFailed {
                            tag,
                            attempt,
                            reason,
                        } => tracing::warn!(
                            target: "mt_engine::lifecycle",
                            tag,
                            attempt,
                            reason = ?reason,
                            "engine start failed"
                        ),
                        Stopped { tag, manual } => tracing::info!(
                            target: "mt_engine::lifecycle",
                            tag,
                            manual,
                            "engine stopped"
                        ),
                        Degraded { tag, attempts } => tracing::warn!(
                            target: "mt_engine::lifecycle",
                            tag,
                            attempts,
                            "engine degraded (respawn budget exhausted)"
                        ),
                        BindBroken { tag } => tracing::warn!(
                            target: "mt_engine::lifecycle",
                            tag,
                            "engine bind broken; forcing respawn with re-resolved address"
                        ),
                    }
                }
            }));
            // E104 Phase F (M4): activate the existing generation-scoped supervised
            // payload probe for every engine built by this factory. The prober
            // is internal (the engine's own SOCKS payload round trip), so there
            // is no circular dependency and no per-connection round trip; the
            // gate admits application dials only after the current generation
            // verifies, and resets/degrades boundedly otherwise. Production
            // default remains as coded; this wires the previously inert path.
            engine = engine.with_supervised_probes();
            // E69: engine-log rotation caps from settings (refreshed
            // into the shared cell at every connect).
            let (log_max_bytes, log_retained) = *wlock(&self.log_rotation);
            engine = engine.with_log_rotation(log_max_bytes, log_retained);
            out.push(Arc::new(engine) as Arc<dyn Outbound>);
        }
        Ok(out)
    }
}

/// Convert an mt-links profile into the engine endpoint the v0.3 wire-up
/// supports: `Vless` × `Reality` × `Transport::Tcp` only. Errors are polite,
/// credential-free and name the offending capability (never its values).
pub fn endpoint_from_profile(profile: &Profile) -> Result<mt_engine::VlessRealityEndpoint, Error> {
    if profile.protocol != Protocol::Vless {
        return Err(Error(format!(
            "profile {:?}: protocol '{}' cannot drive the built-in engine (v0.3 wires VLESS); \
             pick a vless profile",
            profile.tag,
            protocol_name(profile.protocol)
        )));
    }
    let Security::Reality {
        sni,
        fingerprint,
        public_key,
        short_id,
        spider_x,
    } = &profile.security
    else {
        return Err(Error(format!(
            "profile {:?}: security '{}' is not wired yet (v0.3 wires REALITY only); \
             re-import a security=reality link",
            profile.tag,
            security_name(&profile.security)
        )));
    };
    if !matches!(profile.transport, Transport::Tcp) {
        return Err(Error(format!(
            "profile {:?}: transport '{}' is not wired yet (v0.3 wires plain TCP only); \
             re-import a type=tcp link",
            profile.tag,
            transport_name(&profile.transport)
        )));
    }
    if let Some(flow) = &profile.flow {
        if flow != ENGINE_FLOW {
            return Err(Error(format!(
                "profile {:?}: the engine pins flow '{ENGINE_FLOW}', the profile requests \
                 a different flow; remove the flow parameter or use a vision server",
                profile.tag
            )));
        }
    }
    Ok(mt_engine::VlessRealityEndpoint {
        address: profile.address.clone(),
        port: profile.port,
        uuid: profile.identity.clone(),
        sni: sni.clone(),
        public_key: public_key.clone(),
        short_id: short_id.clone(),
        fingerprint: fingerprint.clone(),
        spider_x: Some(spider_x.clone().unwrap_or_else(|| "/".to_string())),
    })
}

fn protocol_name(p: Protocol) -> &'static str {
    match p {
        Protocol::Vless => "vless",
        Protocol::Vmess => "vmess",
        Protocol::Trojan => "trojan",
        Protocol::Shadowsocks => "shadowsocks",
    }
}

fn security_name(s: &Security) -> &'static str {
    match s {
        Security::None => "none",
        Security::Tls { .. } => "tls",
        Security::Reality { .. } => "reality",
    }
}

fn transport_name(t: &Transport) -> &'static str {
    match t {
        Transport::Tcp => "tcp",
        Transport::Ws { .. } => "ws",
        Transport::Grpc { .. } => "grpc",
        Transport::HttpUpgrade { .. } => "httpupgrade",
    }
}

/// Lenient `merge_policy` string → policy. Unknown values fall back to
/// `RoundRobin` with a warning — a fail-open default keeps the tunnel up
/// (the D20 rationale). The GUI sends the canonical lowercase hyphenated
/// names (its pick-list), which are accepted verbatim; the un-hyphenated
/// mt-net serde names are accepted too. S11 adds `balanced` (live
/// byte-load spreading — the v0.7.0 default) and `priority` (user
/// adapter order with saturation spill).
pub fn merge_policy_from_str(s: &str) -> MergePolicy {
    match s {
        "roundrobin" | "round-robin" => MergePolicy::RoundRobin,
        "lowestlatency" | "lowest-latency" => MergePolicy::LowestLatency,
        "failover" => MergePolicy::Failover,
        "balanced" => MergePolicy::Balanced,
        "priority" | "priority-order" | "waterfall" => MergePolicy::Priority,
        other => {
            tracing::warn!("unknown merge policy {other:?}; using round-robin");
            MergePolicy::RoundRobin
        }
    }
}

/// Does `s` name a KNOWN merge policy (any accepted spelling)? Used by
/// `set_settings` so a typo'd policy fails loud instead of silently
/// degrading to the fallback.
pub fn is_known_merge_policy(s: &str) -> bool {
    matches!(
        s,
        "roundrobin"
            | "round-robin"
            | "lowestlatency"
            | "lowest-latency"
            | "failover"
            | "balanced"
            | "priority"
            | "priority-order"
            | "waterfall"
    )
}

/// `RuleView` (GUI) → `mt_net::Rule` (data plane). Errors are UI strings.
fn rule_from_view(v: &RuleView) -> Result<Rule, String> {
    let matcher = match v.kind.as_str() {
        "domainSuffix" => RuleMatcher::DomainSuffix {
            suffix: v.value.clone(),
        },
        "domainKeyword" => RuleMatcher::DomainKeyword {
            keyword: v.value.clone(),
        },
        "ipCidr" => RuleMatcher::IpCidr {
            cidr: v.value.clone(),
        },
        "any" => RuleMatcher::Any,
        other => return Err(format!("unknown rule kind {other:?}")),
    };
    let action = match v.action.as_str() {
        "proxy" => Action::Proxy,
        "direct" => Action::Direct,
        "reject" => Action::Reject,
        other => return Err(format!("unknown rule action {other:?}")),
    };
    Ok(Rule { matcher, action })
}

fn rule_to_view(r: &Rule) -> RuleView {
    let (kind, value) = match &r.matcher {
        RuleMatcher::DomainSuffix { suffix } => ("domainSuffix", suffix.clone()),
        RuleMatcher::DomainKeyword { keyword } => ("domainKeyword", keyword.clone()),
        RuleMatcher::IpCidr { cidr } => ("ipCidr", cidr.clone()),
        RuleMatcher::Any => ("any", String::new()),
    };
    let action = match r.action {
        Action::Proxy => "proxy",
        Action::Direct => "direct",
        Action::Reject => "reject",
    };
    RuleView {
        kind: kind.to_string(),
        value,
        action: action.to_string(),
    }
}

/// On-disk settings document (settings.json; no credentials inside).
/// `socks_port`/`http_port` are the local listeners, `probe_target` is
/// `host:port`. Serialized with mt-net's rule shapes verbatim.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub(crate) struct SettingsFile {
    pub settings: SettingsView,
    pub rules: Vec<Rule>,
    pub socks_port: u16,
    pub http_port: u16,
    pub probe_target: String,
    /// Schema version for stock-default migrations. Absent (v0.5.0 and
    /// older) deserializes as 0 and is migrated on load.
    #[serde(default)]
    pub settings_version: u32,
    #[serde(skip)]
    proxy_policy_known: bool,
}

impl Default for SettingsFile {
    fn default() -> Self {
        Self {
            // S23: the stock view is the single source of truth
            // (mt-service `Default for SettingsView`) — every field this
            // literal used to spell out is now defined there once.
            settings: SettingsView::default(),
            // Stock rules = the LAN/private bypass (S6-REV-C P1-4): a fresh
            // settings.json must carry private-CIDR → direct rules, mirroring
            // v0.2's `geoip:private → direct` invariant, so router admin
            // pages / printers / NAS never ride the tunnel.
            rules: default_lan_rules(),
            socks_port: DEFAULT_SOCKS_PORT,
            http_port: DEFAULT_HTTP_PORT,
            probe_target: DEFAULT_PROBE_TARGET.to_string(),
            settings_version: SETTINGS_VERSION,
            proxy_policy_known: true,
        }
    }
}

/// Current settings schema version (D20 = 1: stock failover →
/// round-robin; D23 = 2: stock round-robin → balanced).
const SETTINGS_VERSION: u32 = 2;

impl SettingsFile {
    fn load(path: &Path) -> Self {
        let result = match std::fs::read_to_string(path) {
            Ok(raw) => serde_json::from_str::<SettingsFile>(&raw)
                .map(|mut file| {
                    file.proxy_policy_known = true;
                    file
                })
                .map_err(|e| e.to_string()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self {
                proxy_policy_known: false,
                ..Self::default()
            }),
            Err(e) => Err(e.to_string()),
        };
        let mut file = match result {
            Ok(file) => file,
            Err(e) => {
                tracing::warn!("settings.json unreadable ({e}); automatic reconnection disabled");
                let mut file = Self::default();
                file.settings.auto_reconnect.enabled = false;
                file.settings.auto_reconnect.max_attempts = 0;
                file.proxy_policy_known = false;
                return file;
            }
        };
        // S9 migration: v0.4 persisted socks/http/probe at the TOP LEVEL
        // (the view did not carry them). Top-level wins on load — it is
        // what v0.4 actually used at runtime, INCLUDING port 0 ("ephemeral
        // bind", the test/embedder mode) — then both copies agree.
        file.settings.socks_port = file.socks_port;
        file.settings.http_port = file.http_port;
        if !file.probe_target.trim().is_empty() {
            file.settings.probe_target = file.probe_target.clone();
        }
        // D20 migration (v0.5.0 → v0.5.1): v0.5.0 wrote the then-stock
        // "failover" merge policy, which sends EVERY connection down the
        // first healthy adapter — a second ticked adapter stayed idle and
        // users read that as broken bonding. Migrate the STOCK value to
        // the new default; an explicit re-choice persists version >= 1.
        //
        // D23 migration (v0.6.x → v0.7.0): the same one-time move for
        // "round-robin" → "balanced". v0.5.1..v0.6.1 shipped round-robin
        // as the STOCK default, so a version<2 file carrying it is
        // indistinguishable from an explicit choice — following the D20
        // precedent, the stock value migrates once; an explicit
        // re-choice of round-robin persists (version 2) verbatim.
        let migrated = file.settings_version < SETTINGS_VERSION;
        if migrated {
            if file.settings_version < 1 && file.settings.merge_policy == "failover" {
                file.settings.merge_policy = "round-robin".to_string();
                tracing::info!("settings migration: stock merge policy failover → round-robin");
            }
            if file.settings_version < 2 && file.settings.merge_policy == "round-robin" {
                file.settings.merge_policy = "balanced".to_string();
                tracing::info!("settings migration: stock merge policy round-robin → balanced");
            }
            file.settings_version = SETTINGS_VERSION;
            // Best-effort persist so the Settings screen shows the
            // migrated value even before the next explicit save.
            if let Err(e) = file.save(path) {
                tracing::warn!("could not persist settings migration: {e}");
            }
        }
        file
    }

    /// Persist the view's advanced fields into the legacy top-level slots
    /// too (v0.4 CLI paths read those; one file, two views, same truth).
    fn sync_legacy(&mut self) {
        self.socks_port = self.settings.socks_port;
        self.http_port = self.settings.http_port;
        self.probe_target = self.settings.probe_target.clone();
    }

    fn save(&self, path: &Path) -> Result<(), Error> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| Error(format!("create {}: {e}", parent.display())))?;
        }
        let blob = serde_json::to_string_pretty(self)
            .map_err(|e| Error(format!("serialize settings: {e}")))?;
        crate::fsutil::write_private_atomic(path, &(blob + "\n"))
            .map_err(|e| Error(format!("write {}: {e}", path.display())))
    }
}

/// Poison-tolerant std Mutex lock (global rule 5).
fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Poison-tolerant std RwLock write lock (the state cell is tiny; reads take
/// the write lock too, which keeps transitions atomic).
fn wlock<T>(m: &RwLock<T>) -> std::sync::RwLockWriteGuard<'_, T> {
    m.write().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Supervision cadence (S6-REV-C P1-3c): the event pump doubles as the
/// session supervisor. Every [`SUPERVISE_INTERVAL`] the link health is
/// checked; if EVERY link is down for [`SUPERVISE_STRIKES`] consecutive
/// checks (after [`SUPERVISE_GRACE`]), the D5 fail-open give-up fires:
/// system proxy restored, State::Failed, session stopped — the v0.2
/// supervisor semantics for restart exhaustion.
/// E94 (Phase F): production keeps conservative timing; the acceptance
/// harness injects an accelerated cadence via Core::test_supervise so
/// production is never tuned to the 12 s harness deadline.
const SUPERVISE_INTERVAL: Duration = Duration::from_secs(5);
/// Grace after session start before all-down strikes count (lets the
/// probers establish a first health picture; health starts optimistic).
/// E93: shortened from 15 s so the kill-switch/recovery can engage inside
/// the 12 s recovery budget once every link is blackholed (the old 15 s
/// grace + 3×5 s strikes gated the blocker to ~30 s, past the budget).
const SUPERVISE_GRACE: Duration = Duration::from_secs(15);
/// Consecutive all-down checks before the give-up fires. E93: 2 (was 3)
/// at the 2 s interval so the protected blocker engages promptly; the
/// brief all-down windows in c08/c09 (< ~4 s, self-resolving before the
/// second strike) must still avoid a false give-up.
const SUPERVISE_STRIKES: u32 = 3;

/// Stock routing rules: private/LAN CIDRs → Direct (S6-REV-C P1-4 — the
/// v0.2 `geoip:private → direct` invariant). Applied when settings.json
/// carries NO rules (an empty list means "stock"); a user-defined rule
/// list is respected verbatim.
fn default_lan_rules() -> Vec<Rule> {
    [
        "127.0.0.0/8",
        "::1/128",
        "10.0.0.0/8",
        "172.16.0.0/12",
        "192.168.0.0/16",
        "169.254.0.0/16",
        "fe80::/10",
        "fc00::/7",
    ]
    .iter()
    .map(|cidr| Rule {
        matcher: RuleMatcher::IpCidr {
            cidr: (*cidr).to_string(),
        },
        action: Action::Direct,
    })
    .collect()
}

/// One live connect session (server + its tasks + lifecycle signals).
struct Session {
    server: Arc<ProxyServer>,
    /// S20 (Copilot round 2): the profile this session was BUILT from —
    /// the active profile can be switched without reconnecting, and the
    /// exit probe / speed test must only ride the live listeners when
    /// they actually belong to the target profile (otherwise the old
    /// tunnel's exit gets reported against the new profile's endpoint).
    profile_id: String,
    profile_tag: String,
    generation: u64,
    /// S9: present when stream bonding engaged — the per-carrier status
    /// surface AND the owner of the per-adapter engines.
    bond: Option<Arc<BondOutbound>>,
    shutdown: tokio::sync::watch::Sender<bool>,
    run_handle: tokio::task::JoinHandle<anyhow::Result<()>>,
    pump_handle: tokio::task::JoinHandle<()>,
    started_at: SystemTime,
}

#[derive(Default)]
struct ProxyAccess {
    #[cfg(test)]
    endpoint: Mutex<Option<String>>,
    #[cfg(test)]
    reject_set: AtomicBool,
    #[cfg(test)]
    snapshot_exists: AtomicBool,
    /// E94: test-only ownership mutation log. The E92 simplification replaced
    /// the operation log with endpoint/blocked observations, so the protected
    /// scenario assertions on `set:` / `set-rejected:` / `restore` could never
    /// hold (unwrap-None / timeout). Record the real ownership mutations.
    #[cfg(test)]
    mutations: Mutex<Vec<String>>,
}

impl ProxyAccess {
    #[cfg(test)]
    fn snapshot_path(state_dir: &Path) -> std::path::PathBuf {
        state_dir.join("sysproxy.json")
    }

    fn has_snapshot(&self, state_dir: &Path) -> bool {
        #[cfg(all(windows, not(test)))]
        return crate::sysproxy::has_snapshot(state_dir);
        #[cfg(test)]
        {
            // A snapshot exists if we recorded one OR a file is present (the
            // stale-snapshot scenarios pre-write the file).
            self.snapshot_exists.load(Ordering::SeqCst) || Self::snapshot_path(state_dir).exists()
        }
        #[cfg(all(not(windows), not(test)))]
        {
            let _ = state_dir;
            false
        }
    }

    fn set(&self, endpoint: &str, overrides: &str, state_dir: &Path) -> crate::error::Result<()> {
        #[cfg(not(test))]
        return crate::sysproxy::set(endpoint, overrides, state_dir);
        #[cfg(test)]
        {
            let _ = overrides;
            if self.reject_set.load(Ordering::SeqCst) {
                lock(&self.mutations).push(format!("set-rejected:{endpoint}"));
                return Err(crate::err!("injected proxy write failure"));
            }
            // Keep-first snapshot: the first time we take ownership, capture
            // the PRE-EXISTING endpoint exactly like sysproxy::set does. A
            // prior owner's snapshot is never overwritten.
            if !self.has_snapshot(state_dir) {
                let prior = lock(&self.endpoint).clone();
                // E96 (Phase E): stamp versioned ownership metadata on the
                // keep-first snapshot (same shape as production sysproxy).
                let owner = serde_json::json!({
                    "schema": 1,
                    "install_id": Self::test_install_id(state_dir),
                    "pid": std::process::id(),
                    "instance": Self::process_instance()
                });
                let snap = match prior {
                    Some(p) => serde_json::json!({
                        "proxyEnable": {"kind":"Value","value":1},
                        "proxyServer": {"kind":"Value","value":p},
                        "proxyOverride": {"kind":"Absent"},
                        "autoConfigURL": {"kind":"Absent"},
                        "mtOwner": owner.clone()
                    }),
                    None => serde_json::json!({
                        "proxyEnable": {"kind":"Value","value":0},
                        "proxyServer": {"kind":"Absent"},
                        "proxyOverride": {"kind":"Absent"},
                        "autoConfigURL": {"kind":"Absent"},
                        "mtOwner": owner
                    }),
                };
                let _ = std::fs::create_dir_all(state_dir);
                let _ = std::fs::write(Self::snapshot_path(state_dir), snap.to_string());
                self.snapshot_exists.store(true, Ordering::SeqCst);
            }
            *lock(&self.endpoint) = Some(endpoint.into());
            lock(&self.mutations).push(format!("set:{endpoint}"));
            Ok(())
        }
    }

    fn restore(&self, state_dir: &Path) -> crate::error::Result<()> {
        #[cfg(not(test))]
        return crate::sysproxy::restore(state_dir);
        #[cfg(test)]
        {
            // Faithful restore: re-apply the keep-first snapshot (enabled →
            // its proxyServer; disabled/missing/corrupt → none). Consume it so
            // repeated recovery cannot accumulate snapshots.
            let path = Self::snapshot_path(state_dir);
            let restored = std::fs::read_to_string(&path)
                .ok()
                .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok())
                .and_then(|v| {
                    let enabled = v
                        .get("proxyEnable")
                        .and_then(|e| e.get("value"))
                        .and_then(|x| x.as_u64())
                        .unwrap_or(0);
                    if enabled == 1 {
                        v.get("proxyServer")
                            .and_then(|e| e.get("value"))
                            .and_then(|x| x.as_str())
                            .map(str::to_string)
                    } else {
                        None
                    }
                });
            *lock(&self.endpoint) = restored;
            let _ = std::fs::remove_file(&path);
            self.snapshot_exists.store(false, Ordering::SeqCst);
            lock(&self.mutations).push("restore".into());
            Ok(())
        }
    }

    #[cfg(test)]
    fn mutations(&self) -> Vec<String> {
        lock(&self.mutations).clone()
    }

    #[cfg(test)]
    fn test_install_id(state_dir: &Path) -> String {
        let path = state_dir.join("install-id");
        if let Ok(s) = std::fs::read_to_string(&path) {
            let t = s.trim();
            if !t.is_empty() {
                return t.to_string();
            }
        }
        let id = format!("mt-test-{:x}", std::process::id());
        let _ = std::fs::create_dir_all(state_dir);
        let _ = std::fs::write(&path, &id);
        id
    }

    #[cfg(test)]
    fn process_instance() -> String {
        static ID: std::sync::OnceLock<String> = std::sync::OnceLock::new();
        ID.get_or_init(|| {
            format!(
                "{:x}-{:x}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_nanos())
                    .unwrap_or(0)
            )
        })
        .clone()
    }

    /// E96 (Phase E): adopt a verified prior MultiTunnel-owned snapshot.
    /// Ownership requires schema 1 and a matching installation id; legacy /
    /// indeterminate snapshots are left untouched (false). On adoption the
    /// original configuration is restored and the snapshot is consumed.
    /// E99 (M-1): peek-only ownership check - does a verified prior
    /// MultiTunnel-owned snapshot exist? Never restores or consumes it.
    /// Adoption is deferred to publication so a connect that fails early
    /// keeps both the snapshot and the stale (fail-closed) endpoint.
    fn has_verified_owned_snapshot(&self, state_dir: &Path) -> bool {
        #[cfg(all(windows, not(test)))]
        return crate::sysproxy::has_verified_owned_snapshot(state_dir);
        #[cfg(test)]
        {
            let path = Self::snapshot_path(state_dir);
            let Ok(body) = std::fs::read_to_string(&path) else {
                return false;
            };
            let Ok(v) = serde_json::from_str::<serde_json::Value>(&body) else {
                return false;
            };
            let install = Self::test_install_id(state_dir);
            v.get("mtOwner").is_some_and(|o| {
                o.get("schema").and_then(|x| x.as_u64()) == Some(1)
                    && o.get("install_id").and_then(|x| x.as_str()) == Some(install.as_str())
            })
        }
        #[cfg(all(not(windows), not(test)))]
        {
            let _ = state_dir;
            false
        }
    }

    fn adopt_owned_snapshot(&self, state_dir: &Path) -> bool {
        #[cfg(all(windows, not(test)))]
        return crate::sysproxy::adopt_owned_snapshot(state_dir);
        #[cfg(test)]
        {
            let path = Self::snapshot_path(state_dir);
            let Ok(body) = std::fs::read_to_string(&path) else {
                return false;
            };
            let Ok(v) = serde_json::from_str::<serde_json::Value>(&body) else {
                return false;
            };
            let install = Self::test_install_id(state_dir);
            let owner_ok = v.get("mtOwner").is_some_and(|o| {
                o.get("schema").and_then(|x| x.as_u64()) == Some(1)
                    && o.get("install_id").and_then(|x| x.as_str()) == Some(install.as_str())
            });
            if !owner_ok {
                return false;
            }
            let enabled = v
                .get("proxyEnable")
                .and_then(|e| e.get("value"))
                .and_then(|x| x.as_u64())
                .unwrap_or(0);
            let restored = if enabled == 1 {
                v.get("proxyServer")
                    .and_then(|e| e.get("value"))
                    .and_then(|x| x.as_str())
                    .map(str::to_string)
            } else {
                None
            };
            *lock(&self.endpoint) = restored;
            let _ = std::fs::remove_file(&path);
            self.snapshot_exists.store(false, Ordering::SeqCst);
            lock(&self.mutations).push("restore".into());
            true
        }
        #[cfg(all(not(windows), not(test)))]
        {
            let _ = state_dir;
            false
        }
    }
}

impl Session {
    async fn stop(self) {
        let _ = self.shutdown.send(true);
        if let Some(bond) = &self.bond {
            bond.shutdown_and_join().await;
        }
        drop(self.shutdown);
        let _ = self.run_handle.await;
        let _ = self.pump_handle.await;
    }
}

#[derive(Default)]
struct Recovery {
    generation: u64,
    status: RecoveryStatus,
    failed_at: Option<tokio::time::Instant>,
    deadline: Option<tokio::time::Instant>,
    immediate: bool,
    worker_active: bool,
}

impl Recovery {
    fn snapshot(&self) -> RecoveryStatus {
        let mut status = self.status.clone();
        status.generation = self.generation;
        status.retry_in_seconds = self.deadline.map(|deadline| {
            let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
            remaining.as_secs() + u64::from(remaining.subsec_nanos() != 0)
        });
        status
    }
}

/// Shared service state. Every field is either atomic or behind a
/// poison-tolerant std lock; no lock is ever held across an await.
struct Core {
    activity: Arc<Mutex<mt_service::activity::History>>,
    paths: ServicePaths,
    factory: Arc<dyn LinkFactory>,
    /// S9: engine loglevel cell shared with the production factory
    /// (dummy cell when a test factory is injected).
    engine_log_level: Arc<RwLock<Option<String>>>,
    /// E69: engine-log rotation cell `(max_bytes, retained)` shared
    /// with the production factory (dummy cell when a test factory is
    /// injected).
    engine_log_rotation: Arc<RwLock<(u64, usize)>>,
    state: RwLock<ServiceState>,
    events: broadcast::Sender<ServiceEvent>,
    session: Mutex<Option<Session>>,
    lifecycle: tokio::sync::Mutex<()>,
    recovery: Mutex<Recovery>,
    recovery_changed: tokio::sync::watch::Sender<()>,
    /// E96 (Phase G): number of live recovery worker tasks. `cancel_recovery`
    /// waits for this to reach zero so cancellation also means in-flight
    /// probes have been dropped and their terminal events delivered.
    recovery_workers: AtomicUsize,
    recovery_workers_idle: tokio::sync::Notify,
    /// Per-link `(up, down)` byte totals accrued from `ConnClosed` events.
    bytes: Mutex<HashMap<String, (u64, u64)>>,
    /// E99 (L4): last probe health per link, so byte-accounting events
    /// (`ConnClosed`) cannot repaint a down link as healthy.
    last_health: Mutex<HashMap<String, mt_net::LinkHealth>>,
    sysproxy_set: AtomicBool,
    proxy_blocked: AtomicBool,
    proxy: ProxyAccess,
    /// S20 (Copilot round 2): serializes every system-proxy hand-off
    /// (give_up's kill-switch engage, both disconnect restore paths, the
    /// kill-switch toggle-off escape hatch, connect step-0 self-heal and
    /// the connect-time arming) so a `give_up` racing an explicit
    /// disconnect can never re-install the black-hole AFTER the disconnect
    /// already restored the user's proxy. Std lock, never held across an
    /// await (the black-hole BIND is hoisted out, see `give_up`).
    proxy_mtx: Mutex<()>,
    /// S21 P0 fix (H3): serializes every profiles.json read-modify-write
    /// (import/remove/set_active/update). The GUI runs iced message tasks
    /// concurrently and the CLI can race the GUI process; without this
    /// lock two interleaved load→mutate→save cycles could lose an update
    /// (or collide on the shared per-PID temp name).
    store_mtx: Mutex<()>,
    /// S19 (review fix): the kill switch's black-hole listener — while
    /// engaged we own the loopback listener so a local process
    /// cannot pre-bind it and turn the black hole into its own proxy.
    /// Accept loop drops every connection; the watch sender stops it.
    blackhole: Mutex<Option<tokio::sync::watch::Sender<bool>>>,
    /// Serializes every settings.json read-modify-write. Profiles already
    /// have `store_mtx`; settings/rules/adapter writes need the same
    /// protection from lost whole-file updates and same-PID temp-file
    /// collisions. The lock is never held across an `.await`.
    settings_mtx: Mutex<()>,
    /// Monotonic invocation revision for FULL SettingsView replacements.
    /// The mutex alone cannot stop an older GUI snapshot from acquiring
    /// the lock after a newer one and overwriting it. Only the newest
    /// full replacement may publish; rules/adapter field updates still
    /// merge under `settings_mtx` and are never dropped by this check.
    settings_revision: AtomicU64,
    disconnect_requested: AtomicBool,
    restarts: AtomicU32,
    status_sequence: AtomicU64,
    /// E96 (Phase E): a verified prior MultiTunnel-owned snapshot was adopted
    /// (the user's original proxy was restored); skip the handoff for this
    /// connect so the restored configuration is not clobbered.
    adopted_stale: AtomicBool,
    /// E94 (Phase F): test-only accelerated supervisor cadence
    /// `(interval, grace, strikes)`; production uses the conservative consts.
    #[cfg(test)]
    test_supervise: Mutex<Option<(Duration, Duration, u32)>>,
    #[cfg(test)]
    test_probe_interval: Mutex<Option<Duration>>,
}

/// Decrements the live recovery-worker count when a worker task exits (or
/// is dropped before first poll) and wakes any shutdown/cancel waiter.
struct WorkerGuard(Arc<Core>);

impl Drop for WorkerGuard {
    fn drop(&mut self) {
        if self.0.recovery_workers.fetch_sub(1, Ordering::AcqRel) == 1 {
            self.0.recovery_workers_idle.notify_waiters();
        }
    }
}

impl Core {
    fn recover_proxy_snapshot(&self, settings: &SettingsFile) {
        let _guard = lock(&self.proxy_mtx);
        if !self.sysproxy_set.load(Ordering::SeqCst)
            && self.proxy.has_snapshot(&self.paths.state_dir)
        {
            // E96 (Phase E) + E99 (M-1): a verified prior MultiTunnel-owned
            // snapshot is pending adoption. Adoption (restore + consume) is
            // deferred to publication under the proxy lock, right before
            // the working-proxy handoff: a connect that fails before
            // publication keeps the snapshot intact and the previous
            // (fail-closed) endpoint in place.
            if self
                .proxy
                .has_verified_owned_snapshot(&self.paths.state_dir)
            {
                self.adopted_stale.store(true, Ordering::SeqCst);
                self.emit(ServiceEvent::LogLine(
                    "proxy snapshot verified: adoption deferred to handoff".into(),
                ));
                return;
            }
            // Legacy / indeterminate snapshot: keep the existing safe
            // behaviour (never overwrite it; protected mode owns it; the
            // fail-open policy restores it before listeners are ready).
            self.sysproxy_set.store(true, Ordering::SeqCst);
            self.proxy_blocked.store(true, Ordering::SeqCst);
            // Only a known fail-open policy permits restoring a prior
            // process's snapshot before the listeners are ready.
            if settings.proxy_policy_known && !settings.settings.kill_switch {
                self.restore_owned_proxy();
            }
        }
    }

    fn live_socks_for(&self, profile: &Profile) -> Option<SocketAddr> {
        let session = lock(&self.session);
        session
            .as_ref()
            .filter(|s| s.profile_id == profile.id && self.get_state() == ServiceState::Connected)
            .and_then(|s| s.server.socks_local_addr())
    }

    async fn wait_for_cancellation(&self, generation: u64) {
        let mut changes = self.recovery_changed.subscribe();
        while lock(&self.recovery).generation == generation {
            if changes.changed().await.is_err() {
                return;
            }
        }
    }

    /// Caller holds proxy_mtx; retain protection if restore fails.
    fn restore_owned_proxy(&self) {
        if !self.sysproxy_set.load(Ordering::SeqCst) {
            return;
        }
        match self.proxy.restore(&self.paths.state_dir) {
            Ok(()) => {
                self.sysproxy_set.store(false, Ordering::SeqCst);
                self.proxy_blocked.store(false, Ordering::SeqCst);
                stop_blackhole(self);
                self.emit(ServiceEvent::LogLine("system proxy restored".into()));
            }
            Err(e) => self.emit(ServiceEvent::LogLine(format!(
                "system proxy restore failed: {e}"
            ))),
        }
    }

    /// Caller holds proxy_mtx. A recovered listener is not a successful
    /// recovery while the proxy we own still points at the block target.
    fn handoff_proxy(
        &self,
        latest: &SettingsFile,
        fixed_listeners: bool,
        http_addr: Option<SocketAddr>,
    ) -> Result<(), String> {
        let owned = self.sysproxy_set.load(Ordering::SeqCst);
        if !latest.proxy_policy_known {
            return if owned {
                Err("could not read proxy settings; keeping owned proxy protection".into())
            } else {
                Ok(())
            };
        }
        if !latest.settings.system_proxy {
            self.restore_owned_proxy();
            return if self.sysproxy_set.load(Ordering::SeqCst) {
                Err("could not release owned system-proxy protection".into())
            } else {
                Ok(())
            };
        }
        if let Some(http_addr) = http_addr.filter(|_| fixed_listeners) {
            let endpoint = SocketAddr::from(([127, 0, 0, 1], http_addr.port()));
            self.proxy
                .set(
                    &endpoint.to_string(),
                    &crate::config::default_proxy_override(),
                    &self.paths.state_dir,
                )
                .map_err(|e| format!("system proxy handoff failed: {e}"))?;
            self.sysproxy_set.store(true, Ordering::SeqCst);
            self.proxy_blocked.store(false, Ordering::SeqCst);
            stop_blackhole(self);
            self.emit(ServiceEvent::LogLine("system proxy set".into()));
        } else if owned {
            return Err(
                "cannot replace owned system-proxy protection with ephemeral listeners".into(),
            );
        }
        Ok(())
    }

    /// E96 (Phase G): wait until every spawned recovery worker has exited.
    /// Callers bump the recovery generation first so workers observe the
    /// cancellation and drop their in-flight probes synchronously.
    async fn wait_recovery_workers_idle(&self) {
        loop {
            let notified = self.recovery_workers_idle.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            if self.recovery_workers.load(Ordering::Acquire) == 0 {
                return;
            }
            notified.await;
        }
    }

    fn reset_recovery(&self) {
        // E99 (M1): an adoption decision must never leak into a later
        // connect attempt.
        self.adopted_stale.store(false, Ordering::SeqCst);
        let mut recovery = lock(&self.recovery);
        *recovery = Recovery {
            generation: recovery.generation.wrapping_add(1),
            ..Recovery::default()
        };
        self.recovery_changed.send_replace(());
    }

    fn cancel_pending_recovery(&self, expected: Option<u64>) {
        let mut recovery = lock(&self.recovery);
        // E99 (M2): a live worker counts as active only while a retry is
        // actually pending (Waiting/Retrying). In the protected-to-rebuild
        // handoff window `worker_active` is cleared before
        // `schedule_recovery` re-arms it, so a cancel there must still land;
        // but a finishing-success worker (phase already Idle) must never
        // bump the generation out from under its healthy session pump.
        let active = recovery.worker_active
            || (self.recovery_workers.load(Ordering::Acquire) > 0
                && matches!(
                    recovery.status.phase,
                    RecoveryPhase::Waiting | RecoveryPhase::Retrying
                ));
        if active && expected.is_none_or(|generation| generation == recovery.generation) {
            *recovery = Recovery {
                generation: recovery.generation.wrapping_add(1),
                ..Recovery::default()
            };
            self.recovery_changed.send_replace(());
        }
    }

    fn set_state(&self, s: ServiceState) {
        *wlock(&self.state) = s;
        let _ = self.events.send(ServiceEvent::StateChanged(s));
    }

    fn get_state(&self) -> ServiceState {
        *wlock(&self.state)
    }

    fn emit(&self, ev: ServiceEvent) {
        // S19: every GUI-visible line doubles into the diagnostics file
        // (no-op when the mode is off).
        if let ServiceEvent::LogLine(line) = &ev {
            crate::diagnostics::line("GUI", line);
        }
        let _ = self.events.send(ev);
    }

    /// Strict store load: a corrupt profiles.json must NEVER be silently
    /// discarded (the next save would wipe the user's profiles).
    fn load_store(&self) -> Result<ProfileStore, Error> {
        ProfileStore::load(&self.paths.profiles_file())
            .map_err(|e| Error(format!("load profiles.json: {e}")))
    }

    /// Lossy load for infallible read paths (status/profiles views): a
    /// corrupt file degrades to an empty view with a warning, never a panic
    /// and never a write.
    fn load_store_lossy(&self) -> ProfileStore {
        self.load_store().unwrap_or_else(|e| {
            tracing::warn!("{e}");
            ProfileStore::default()
        })
    }

    fn save_store(&self, store: &ProfileStore) -> Result<(), Error> {
        if let Some(parent) = self.paths.config_dir.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| Error(format!("create {}: {e}", parent.display())))?;
        }
        std::fs::create_dir_all(&self.paths.config_dir)
            .map_err(|e| Error(format!("create {}: {e}", self.paths.config_dir.display())))?;
        store
            .save(&self.paths.profiles_file())
            .map_err(|e| Error(format!("save profiles: {e}")))
    }
}

/// E77 Workstream A (fixes Kilo CRITICAL: "completed probes after a slow
/// earlier link are discarded on timeout"). Probes every link concurrently
/// and collects results in COMPLETION order via a `JoinSet`, writing each
/// link's verdict to its own slot as it finishes — a hung early link can no
/// longer discard later completed successes. One overall deadline bounds the
/// collection; on expiry, outstanding tasks are ABORTED (cancelled, not
/// detached) so they cannot retain engine ownership. A panicking probe
/// leaves that link's slot unhealthy (false) and never corrupts the mask.
/// Bounded and deterministic; no long real-network waits.
/// E94 (Phase E): per-link connect-probe verdict. `Dormant` is a link whose
/// bind source is deliberately deferred (e.g. ambiguous IPv4) — it must be
/// retained as a down slot, not dropped like a genuinely dead link.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum LinkProbe {
    Healthy,
    Dormant,
    Dead,
}

async fn probe_links_verdicts(
    links: &[Arc<dyn Outbound>],
    target: &TargetAddr,
    budget: std::time::Duration,
) -> Vec<LinkProbe> {
    use std::sync::atomic::{AtomicU8, Ordering as AtomicOrdering};
    use tokio::task::JoinSet;

    // Per-link verdict slot (0 dead, 1 healthy, 2 dormant), written by its
    // own task on completion — order-independent.
    let flags: Arc<Vec<AtomicU8>> = Arc::new(links.iter().map(|_| AtomicU8::new(0)).collect());
    let mut set: JoinSet<()> = JoinSet::new();
    for (i, l) in links.iter().enumerate() {
        let l = Arc::clone(l);
        let t = target.clone();
        let flag = Arc::clone(&flags);
        set.spawn(async move {
            let code = match l.probe(&t).await {
                Ok(_) => 1u8,
                Err(e) if e.to_string().contains("Selected adapter unavailable") => 2u8,
                Err(_) => 0u8,
            };
            flag[i].store(code, AtomicOrdering::SeqCst);
        });
    }
    let collect = async { while set.join_next().await.is_some() {} };
    let _ = tokio::time::timeout(budget, collect).await;
    set.abort_all();
    while set.join_next().await.is_some() {}
    flags
        .iter()
        .map(|f| match f.load(AtomicOrdering::SeqCst) {
            1 => LinkProbe::Healthy,
            2 => LinkProbe::Dormant,
            _ => LinkProbe::Dead,
        })
        .collect()
}

#[cfg(test)]
async fn probe_links_mask(
    links: &[Arc<dyn Outbound>],
    target: &TargetAddr,
    budget: std::time::Duration,
) -> Vec<bool> {
    probe_links_verdicts(links, target, budget)
        .await
        .into_iter()
        .map(|v| v == LinkProbe::Healthy)
        .collect()
}

/// E76 Incident B: pure degraded-mode decision (deterministic tests).
#[derive(Debug, PartialEq)]
enum LinkPlan {
    /// Stream bond healthy end-to-end — use it.
    Bond,
    /// Per-connection mode with this per-link health mask (some false = dead,
    /// but >=1 healthy → degraded, still connected via per-connection fallback).
    PerConnection(Vec<bool>),
    /// No healthy path → fail the connect.
    Fail,
}

fn plan_links(stream: bool, bond_ok: bool, raw_health: &[bool]) -> LinkPlan {
    let any_healthy = raw_health.iter().any(|h| *h);
    if stream {
        if bond_ok {
            LinkPlan::Bond
        } else if any_healthy {
            LinkPlan::PerConnection(raw_health.to_vec())
        } else {
            LinkPlan::Fail
        }
    } else if any_healthy {
        LinkPlan::PerConnection(raw_health.to_vec())
    } else {
        LinkPlan::Fail
    }
}

/// The production [`MtService`]: ProfileStore + ProxyServer + ManagedEngine
/// + mt-platform + legacy sysproxy, glued per the module docs.
#[derive(Clone)]
pub struct RealService {
    core: Arc<Core>,
}

impl RealService {
    /// E94 (Phase F): test-only accelerated cadence for the supervisor and
    /// the background payload prober. Production never calls this.
    #[cfg(test)]
    pub(crate) fn set_test_cadence(
        &self,
        interval: Duration,
        grace: Duration,
        strikes: u32,
        probe_interval: Duration,
    ) {
        *lock(&self.core.test_supervise) = Some((interval, grace, strikes));
        *lock(&self.core.test_probe_interval) = Some(probe_interval);
    }

    async fn choose_profile(&self, id: &str, restart_live: bool) -> Result<(), String> {
        let snapshot = self.core.load_store_lossy();
        if find_profile(&snapshot, id)
            .is_some_and(|p| snapshot.active.as_deref() != Some(p.id.as_str()))
        {
            self.core.cancel_pending_recovery(None);
        }
        let _lifecycle = self.core.lifecycle.lock().await;
        let target = {
            let _store = lock(&self.core.store_mtx);
            let mut store = self.core.load_store().map_err(|e| e.to_string())?;
            let target = find_profile(&store, id)
                .ok_or_else(|| format!("no profile matches {id:?}"))?
                .id
                .clone();
            if store.active.as_deref() != Some(target.as_str()) {
                store.set_active(Some(&target));
                self.core.save_store(&store).map_err(|e| e.to_string())?;
                self.core.reset_recovery();
            }
            target
        };
        let live_profile_differs = lock(&self.core.session)
            .as_ref()
            .is_some_and(|session| session.profile_id != target);
        if restart_live && self.core.get_state() == ServiceState::Connected && live_profile_differs
        {
            self.rebuild_locked().await;
        }
        Ok(())
    }

    /// Caller holds lifecycle.
    async fn rebuild_locked(&self) {
        self.core.reset_recovery();
        let generation = lock(&self.core.recovery).generation;
        self.core
            .disconnect_requested
            .store(false, Ordering::SeqCst);
        self.core.set_state(ServiceState::Connecting);
        let session = lock(&self.core.session).take();
        if let Some(session) = session {
            session.stop().await;
        }
        self.connect_flow(None, generation).await;
    }

    /// Production constructor: platform paths + engine-backed links.
    pub fn new() -> Self {
        let paths = ServicePaths::from_platform();
        let cell: Arc<RwLock<Option<String>>> = Arc::new(RwLock::new(None));
        let rotation_cell: Arc<RwLock<(u64, usize)>> = Arc::new(RwLock::new((0, 3)));
        let factory: Arc<dyn LinkFactory> = Arc::new(
            EngineLinkFactory::new(
                Arc::new(mt_platform::DefaultEngineLocator::new()),
                paths.state_dir.clone(),
                paths.log_dir.clone(),
            )
            .shared_log_level(Arc::clone(&cell))
            .shared_log_rotation(Arc::clone(&rotation_cell)),
        );
        let mut svc = Self::with(paths, factory);
        let core = Arc::get_mut(&mut svc.core).expect("RealService::new owns the only Arc");
        core.engine_log_level = cell;
        core.engine_log_rotation = rotation_cell;
        svc
    }

    /// Injected paths + link factory (tests, embedders).
    pub fn with(paths: ServicePaths, factory: Arc<dyn LinkFactory>) -> Self {
        let (events, _) = broadcast::channel(EVENT_BUFFER);
        let svc = Self {
            core: Arc::new(Core {
                activity: Default::default(),
                paths,
                factory,
                engine_log_level: Arc::new(RwLock::new(None)),
                engine_log_rotation: Arc::new(RwLock::new((0, 3))),
                state: RwLock::new(ServiceState::Disconnected),
                events,
                session: Mutex::new(None),
                lifecycle: tokio::sync::Mutex::new(()),
                recovery: Mutex::new(Recovery::default()),
                recovery_changed: tokio::sync::watch::channel(()).0,
                recovery_workers: AtomicUsize::new(0),
                recovery_workers_idle: tokio::sync::Notify::new(),
                bytes: Mutex::new(HashMap::new()),
                last_health: Mutex::new(HashMap::new()),
                sysproxy_set: AtomicBool::new(false),
                proxy_blocked: AtomicBool::new(false),
                proxy: ProxyAccess::default(),
                proxy_mtx: Mutex::new(()),
                store_mtx: Mutex::new(()),
                blackhole: Mutex::new(None),
                settings_mtx: Mutex::new(()),
                settings_revision: AtomicU64::new(0),
                disconnect_requested: AtomicBool::new(false),
                restarts: AtomicU32::new(0),
                status_sequence: AtomicU64::new(0),
                adopted_stale: AtomicBool::new(false),
                #[cfg(test)]
                test_supervise: Mutex::new(None),
                #[cfg(test)]
                test_probe_interval: Mutex::new(None),
            }),
        };
        // S22: a diagnostics toggle persisted ON must actually write —
        // re-enable the sink AT CONSTRUCTION. Previously the sink only
        // ever started on an off→on transition inside one process
        // lifetime, so after a restart the Settings toggle showed ON
        // while no file was written and "Open log folder" reported the
        // mode off. A failed enable keeps the persisted flag (the next
        // settings save retries through the off→on diff) and logs loudly.
        {
            let settings = SettingsFile::load(&svc.core.paths.settings_file());
            if settings.settings.diagnostics {
                let header = svc.build_diag_header(&settings.settings);
                match crate::diagnostics::enable(&svc.core.paths.log_dir, &header) {
                    Ok(p) => {
                        svc.core.emit(ServiceEvent::LogLine(format!(
                            "INFO  diagnostics mode ON (restored) — writing {}",
                            p.display()
                        )));
                    }
                    Err(e) => {
                        tracing::warn!("restoring diagnostics mode failed: {e}");
                        svc.core.emit(ServiceEvent::LogLine(format!(
                            "ERROR diagnostics mode could not start (persisted on): {e}"
                        )));
                    }
                }
            }
        }
        // S23 (v2rayN 7.25.6 parity): stale-log hygiene at every service
        // construction — files older than 7 days are pruned, the newest
        // 40 always survive, and the file the (possibly just restored)
        // diagnostics sink is writing is never touched. Best-effort: a
        // failed sweep is logged and forgotten (never fatal).
        {
            let pruned = crate::diagnostics::sweep_old_logs(
                &svc.core.paths.log_dir,
                SystemTime::now(),
                std::time::Duration::from_secs(LOG_RETENTION_SECS),
                LOG_SWEEP_KEEP_NEWEST,
                crate::diagnostics::path().as_deref(),
            );
            if !pruned.is_empty() {
                svc.core.emit(ServiceEvent::LogLine(format!(
                    "INFO  log cleanup: removed {} stale file(s) older than {} days",
                    pruned.len(),
                    LOG_RETENTION_SECS / (24 * 3600)
                )));
            }
        }
        svc
    }

    /// The bound local listeners of the live session, `(socks, http)`.
    /// Diagnostics hook (CLI/tests); the GUI sees state through the trait.
    pub fn session_addrs(&self) -> (Option<SocketAddr>, Option<SocketAddr>) {
        if self.core.get_state() != ServiceState::Connected {
            return (None, None);
        }
        let guard = lock(&self.core.session);
        match guard.as_ref() {
            Some(s) => (s.server.socks_local_addr(), s.server.http_local_addr()),
            None => (None, None),
        }
    }

    /// Transition into `Connecting` (no-op otherwise); returns whether this
    /// caller owns the connect attempt. A stale `disconnect_requested` flag
    /// from a previous cycle is cleared HERE (S6-REV-C P2-1): a disconnect
    /// landing between the post-probe check and session installation must
    /// not abort the NEXT connect.
    fn begin_connect(&self) -> bool {
        let mut st = wlock(&self.core.state);
        if !matches!(*st, ServiceState::Disconnected | ServiceState::Failed) {
            return false;
        }
        self.core
            .disconnect_requested
            .store(false, Ordering::SeqCst);
        *st = ServiceState::Connecting;
        drop(st);
        self.core
            .emit(ServiceEvent::StateChanged(ServiceState::Connecting));
        true
    }

    /// Shared connect-failure landing: log, emit a LogLine, mark Failed.
    /// Build links + server, probe, and finish the state transition.
    async fn connect_flow(&self, expected_profile: Option<&str>, generation: u64) {
        let fail = |reason: String| {
            let mut recovery = lock(&self.core.recovery);
            if recovery.generation == generation {
                tracing::warn!("connect failed: {reason}");
                self.core
                    .emit(ServiceEvent::LogLine(format!("connect failed: {reason}")));
                recovery.status.last_failure = Some(reason);
            }
            self.core.set_state(ServiceState::Failed);
        };
        let settings = SettingsFile::load(&self.core.paths.settings_file());
        // Heal a previous process's stale snapshot. During an in-process
        // rebuild, preserve owned kill-switch state until listeners are ready.
        self.core.recover_proxy_snapshot(&settings);

        // S9: refresh the engine log level BEFORE links are built.
        // S19: diagnostics mode forces `debug` for the session (the whole
        // point is capturing enough signal for a support conversation).
        if crate::diagnostics::is_on() {
            *wlock(&self.core.engine_log_level) = Some("debug".to_string());
            self.core.emit(ServiceEvent::LogLine(
                "INFO  diagnostics: engine log level forced to debug for this session".into(),
            ));
        } else {
            *wlock(&self.core.engine_log_level) = Some(settings.settings.log_level.clone());
        }
        // E69: refresh the engine-log rotation caps BEFORE links are
        // built (same shared-cell pattern as the log level above).
        *wlock(&self.core.engine_log_rotation) = (
            settings.settings.engine_log_max_bytes,
            settings.settings.engine_log_retained as usize,
        );
        let store = match self.core.load_store() {
            Ok(s) => s,
            Err(e) => {
                fail(e.to_string());
                return;
            }
        };

        let profile = store
            .active
            .as_deref()
            .and_then(|id| store.profiles.iter().find(|p| p.id == id))
            .cloned();
        let Some(profile) = profile else {
            fail("no active profile — import one first".into());
            return;
        };
        if expected_profile.is_some_and(|id| id != profile.id) {
            fail("active profile changed".into());
            return;
        }

        let bonded = resolve_bonded(&settings.settings.bonded_adapters, &current_enumeration());
        if bonded.is_empty() && !settings.settings.bonded_adapters.is_empty() {
            fail(NO_SELECTED_ADAPTER.into());
            return;
        }
        // D20 visibility: a ticked adapter that resolve_bonded SKIPPED
        // (absent at connect time, or no IPv4) was silent tracing-only —
        // the user ticks two adapters, gets one link, and reads the idle
        // second NIC as broken bonding. Say it in the GUI log instead.
        for id in &settings.settings.bonded_adapters {
            if !bonded.iter().any(|a| &a.id == id) {
                self.core.emit(ServiceEvent::LogLine(format!(
                    "WARN  bonded adapter {id:?} skipped (not present or no IPv4) — \
                     check the Adapters tab"
                )));
            }
        }
        let built = tokio::select! {
            biased;
            _ = self.core.wait_for_cancellation(generation) => {
                fail("connection cancelled".into());
                return;
            }
            result = tokio::time::timeout(
                CONNECT_PROBE_BUDGET,
                self.core.factory.build(&profile, &bonded),
            ) => result,
        };
        let raw_links = match built {
            Ok(Ok(l)) if !l.is_empty() => l,
            Ok(Ok(_)) => {
                fail("link factory produced no links".into());
                return;
            }
            Ok(Err(e)) => {
                fail(e.to_string());
                return;
            }
            Err(_) => {
                fail("building links exceeded its deadline".into());
                return;
            }
        };

        let policy = merge_policy_from_str(&settings.settings.merge_policy);
        // S21 P1: the background probers get the SAME user-configured probe
        // target as the connect-time probe (previously hardcoded 1.1.1.1:443
        // — a target the tunnel server may block or rate-limit, feeding
        // false quarantines). Parsed before the server is built so the
        // builder receives it.
        let probe_target = parse_probe_target(&settings.probe_target)
            .unwrap_or_else(|| parse_probe_target(DEFAULT_PROBE_TARGET).expect("constant parses"));
        // E94 (Phase F): production uses the conservative mt-net default
        // (10 s); tests inject an accelerated interval.
        let effective_probe_interval = {
            #[cfg(test)]
            {
                (*lock(&self.core.test_probe_interval)).unwrap_or(Duration::from_secs(10))
            }
            #[cfg(not(test))]
            {
                Duration::from_secs(10)
            }
        };
        // Empty rule list = stock rules (LAN/private bypass, S6-REV-C P1-4);
        // a user-defined list is respected verbatim.
        let rules = if settings.rules.is_empty() {
            default_lan_rules()
        } else {
            settings.rules.clone()
        };
        let router = Router::new(rules);
        // S9 (v2rayN parity): allow-LAN swaps the listener bind address.
        let bind_ip: [u8; 4] = if settings.settings.allow_lan {
            [0, 0, 0, 0]
        } else {
            [127, 0, 0, 1]
        };
        let socks = SocketAddr::from((bind_ip, settings.settings.socks_port));
        let http = SocketAddr::from((bind_ip, settings.settings.http_port));

        // S9 stream bonding (D17) candidate — built now but NOT committed to
        // the session until its end-to-end probe passes (see the probe/decide
        // below; E76 Incident B). The raw links stay available for the
        // per-connection fallback. E72: the persisted compression request
        // rides the bond (default OFF = byte-identical legacy; negotiation
        // still requires the server operator's permission).
        let stream_mode = settings.settings.bond_mode == "stream" && !raw_links.is_empty();
        let merge_target = TargetAddr {
            host: Host::Ip("127.0.0.1".parse().expect("loopback parses")),
            port: settings.settings.merge_port,
        };
        let bond_candidate: Option<Arc<BondOutbound>> = if stream_mode {
            let candidate = BondOutbound::with_policy_and_compression(
                raw_links.clone(),
                merge_target,
                policy,
                compression_request(&settings.settings),
            );
            let result = tokio::select! {
                biased;
                _ = self.core.wait_for_cancellation(generation) => {
                    candidate.shutdown_and_join().await;
                    fail("connection cancelled".into());
                    return;
                }
                result = candidate.ensure_carriers(CONNECT_PROBE_BUDGET) => result,
            };
            match result {
                Ok(report) => {
                    // D20: per-carrier verdicts in the GUI log — a dead
                    // carrier (e.g. a WiFi engine dial failure) must be
                    // VISIBLE, not just a tracing line in a file.
                    for line in &report.lines {
                        self.core
                            .emit(ServiceEvent::LogLine(format!("INFO  carrier {line}")));
                    }
                    if report.live < raw_links.len() {
                        self.core.emit(ServiceEvent::LogLine(format!(
                            "WARN  stream bonding active with {}/{} carriers — bytes \
                             ride the live adapter(s); the dead one keeps respawning",
                            report.live,
                            raw_links.len()
                        )));
                    } else {
                        self.core.emit(ServiceEvent::LogLine(format!(
                            "INFO  stream bonding active — {} carriers, frames spread by the \
                             '{}' merge policy across them",
                            report.live, settings.settings.merge_policy
                        )));
                    }
                    // E95 (Phase E): supervise the individual engines behind
                    // the single virtual bond link so a payload-blackholed
                    // carrier is excluded from scheduling (forwarding health)
                    // without respawning a healthy process.
                    candidate.supervise_links(probe_target.clone(), effective_probe_interval);
                    Some(candidate)
                }
                Err(e) => {
                    candidate.shutdown_and_join().await;
                    // Never black-hole (D17 §5): per-connection mode.
                    self.core.emit(ServiceEvent::LogLine(format!(
                        "WARN  stream bonding unavailable ({e}) — per-connection \
                         spreading instead. Likely causes: mt-merge-server not \
                         running on the tunnel server, or the server's Xray \
                         freedom policy blocks the merge port (Xray 26.x blackholes \
                         loopback targets from VLESS by default). Fix on the VM: \
                         sudo bash server/setup-xray-reality.sh (idempotently patches \
                         the Xray finalRules allow) + sudo bash server/setup-merge-daemon.sh"
                    )));
                    None
                }
            }
        } else {
            None
        };
        // E76 Incident B: probe EVERY link concurrently (bounded budget)
        // BEFORE binding the local listeners, then decide the transport
        // topology with the pure planner. The old code probed only
        // links.first() and aborted the whole connect when that one link
        // was dead — even with healthy adapters. Now: >=1 healthy link
        // connects (stream bond when available and usable, else
        // per-connection over the healthy subset); only when EVERY link
        // fails do we abort — and because the probe runs before the
        // server is built, that abort leaves no listeners bound
        // (Incident C partial-init rollback). The old post-install
        // first-link probe is redundant: this is the same engine-level
        // probe, already covering every selected link.
        let verdicts = tokio::select! {
            biased;
            _ = self.core.wait_for_cancellation(generation) => {
                if let Some(candidate) = &bond_candidate {
                    candidate.shutdown_and_join().await;
                }
                fail("connection cancelled".into());
                return;
            }
            verdicts = probe_links_verdicts(&raw_links, &probe_target, CONNECT_PROBE_BUDGET) => verdicts,
        };
        let health: Vec<bool> = verdicts.iter().map(|v| *v == LinkProbe::Healthy).collect();
        let bond_ok = bond_candidate.is_some();
        let plan = plan_links(stream_mode, bond_ok, &health);
        let (links, bond): (Vec<Arc<dyn Outbound>>, Option<Arc<BondOutbound>>) = match plan {
            LinkPlan::Bond => {
                let bond = bond_candidate.expect("Bond plan requires a bond candidate");
                let links: Vec<Arc<dyn Outbound>> = vec![bond.clone() as Arc<dyn Outbound>];
                (links, Some(bond))
            }
            LinkPlan::PerConnection(mask) => {
                // E94 (Phase E): retain healthy AND dormant links (dormant =
                // deferred bind source, e.g. ambiguous IPv4) as down slots;
                // only genuinely dead links are dropped.
                let kept: Vec<Arc<dyn Outbound>> = raw_links
                    .iter()
                    .enumerate()
                    .filter(|(i, _)| mask[*i] || verdicts[*i] == LinkProbe::Dormant)
                    .map(|(_, l)| Arc::clone(l))
                    .collect();
                let dead = verdicts.iter().filter(|v| **v == LinkProbe::Dead).count();
                if dead > 0 {
                    self.core.emit(ServiceEvent::LogLine(format!(
                        "WARN  degraded connect: {dead}/{} link(s) failed the probe — \
                         per-connection spreading over the {} healthy link(s)",
                        raw_links.len(),
                        kept.len()
                    )));
                }
                (kept, None)
            }
            LinkPlan::Fail => {
                let detail = raw_links
                    .iter()
                    .enumerate()
                    .map(|(i, _)| format!("link {i}: probe failed"))
                    .collect::<Vec<_>>()
                    .join("; ");
                fail(format!(
                    "all {} links failed the connectivity probe ({detail}) — \
                         refusing to start a black-hole connection",
                    raw_links.len()
                ));
                return;
            }
        };

        let server = Arc::new(
            ProxyServer::new(socks, http, links.clone(), router, policy)
                .with_activity(crate::activity::sink(
                    self.core.activity.clone(),
                    generation.wrapping_add(1),
                    crate::activity::label("Profile", &profile.id),
                    links
                        .iter()
                        .map(|link| {
                            if bond.is_some() {
                                return Some(Arc::<str>::from("Bonded set"));
                            }
                            let tag = link
                                .name()
                                .strip_prefix(&profile.tag)?
                                .strip_prefix(" [")?
                                .strip_suffix(']')?;
                            let mut matches = bonded.iter().filter(|a| a.name == tag);
                            let first = matches.next()?;
                            matches
                                .next()
                                .is_none()
                                .then(|| crate::activity::label("Adapter", &first.id))
                        })
                        .collect(),
                ))
                .with_probe_target(probe_target.clone())
                // E93: payload-probe health must beat the recovery budget.
                // The previous 10 s default plus the probe budget left the
                // muted-link flip marginal against the 12 s acceptance
                // window; 2 s keeps detection well inside it while the
                // probe is a tiny HEAD round trip (not per-app-data).
                // E94 (Phase F): production uses the conservative mt-net
                // default (10 s); tests inject an accelerated interval.
                .with_probe_interval(effective_probe_interval)
                // E69: per-listener connection cap from settings
                // (0 = unlimited, the historical behavior).
                .with_max_conns(settings.settings.listener_max_conns)
                // S21 (feature o): the fair-share scheduler is ALWAYS
                // attached (initialized from settings) so the Settings
                // toggle can flip it live without rebuilding the session.
                .with_qos(Arc::new(mt_net::QosScheduler::new(
                    settings.settings.qos_fair,
                ))),
        );
        let proxy_events = server.subscribe();

        let (shutdown_tx, shutdown_rx) = tokio::sync::watch::channel(false);
        let run_handle = tokio::spawn(Arc::clone(&server).run(shutdown_rx.clone()));
        // Wait for the listeners to bind (run binds at startup; a bind
        // failure ends the run task).
        let deadline = Instant::now() + BIND_WAIT;
        loop {
            if run_handle.is_finished() {
                let reason = match run_handle.await {
                    Ok(Err(e)) => format!("proxy server failed to start: {e}"),
                    Ok(Ok(())) => "proxy server exited immediately".to_string(),
                    Err(e) => format!("proxy server task panicked: {e}"),
                };
                let _ = shutdown_tx.send(true);
                drop(shutdown_tx);
                if let Some(bond) = &bond {
                    bond.shutdown_and_join().await;
                }
                fail(reason);
                return;
            }
            if server.socks_local_addr().is_some() || Instant::now() >= deadline {
                break;
            }
            tokio::time::sleep(BIND_POLL).await;
        }

        let Some(proxy_addr) = server.socks_local_addr() else {
            let _ = shutdown_tx.send(true);
            drop(shutdown_tx);
            let _ = run_handle.await;
            if let Some(bond) = &bond {
                bond.shutdown_and_join().await;
            }
            fail("proxy listeners did not bind in time".into());
            return;
        };

        let rejection = 'publication: {
            // A retry either commits under the same gate as cancellation,
            // or tears down its startup resources before releasing lifecycle.
            let _settings = lock(&self.core.settings_mtx);
            let mut recovery = lock(&self.core.recovery);
            if recovery.generation == generation
                && !self.core.disconnect_requested.load(Ordering::SeqCst)
            {
                let latest = SettingsFile::load(&self.core.paths.settings_file());
                let _proxy = lock(&self.core.proxy_mtx);
                // E99 (H1+M-1): a verified stale snapshot is adopted HERE,
                // under the publication lock, immediately before the
                // working-proxy handoff. Both backends snapshot keep-first,
                // so the handoff re-captures the adopted original exactly
                // once and a later disconnect still restores it. If adoption
                // itself fails, refuse to publish (snapshot intact for the
                // next attempt) instead of clobbering it with a keep-first
                // capture of the stale endpoint.
                if self.core.adopted_stale.swap(false, Ordering::SeqCst)
                    && !self
                        .core
                        .proxy
                        .adopt_owned_snapshot(&self.core.paths.state_dir)
                {
                    break 'publication "verified snapshot adoption failed; keeping prior snapshot"
                        .to_string();
                }
                if let Err(reason) = self.core.handoff_proxy(
                    &latest,
                    settings.socks_port != 0 && settings.http_port != 0,
                    server.http_local_addr(),
                ) {
                    break 'publication reason;
                }

                let session_generation = generation.wrapping_add(1);
                recovery.generation = session_generation;
                let pump_handle = tokio::spawn(pump(
                    Arc::clone(&self.core),
                    Arc::clone(&server),
                    proxy_events,
                    shutdown_tx.clone(),
                    shutdown_rx,
                    (profile.id.clone(), session_generation),
                ));
                let mut slot = lock(&self.core.session);
                debug_assert!(slot.is_none(), "previous session must be joined first");
                *slot = Some(Session {
                    server,
                    profile_id: profile.id,
                    profile_tag: profile.tag,
                    generation: session_generation,
                    bond,
                    shutdown: shutdown_tx,
                    run_handle,
                    pump_handle,
                    started_at: SystemTime::now(),
                });
                self.core.bytes_reset();
                self.core.restarts.fetch_add(1, Ordering::SeqCst);
                recovery.status.phase = RecoveryPhase::Idle;
                recovery.status.last_failure = None;
                recovery.worker_active = false;
                self.core.set_state(ServiceState::Connected);
                self.core.emit(ServiceEvent::LogLine(format!(
                    "connected via {:?} - socks {proxy_addr}",
                    links.first().map(|l| l.name()).unwrap_or("?")
                )));
                return;
            }
            "connection cancelled".into()
        };
        if let Some(bond) = &bond {
            bond.shutdown_and_join().await;
        }
        let _ = shutdown_tx.send(true);
        let _ = run_handle.await;
        fail(rejection);
    }

    fn schedule_recovery(core: Arc<Core>, profile_id: String, generation: u64) {
        {
            let mut recovery = lock(&core.recovery);
            if recovery.generation != generation {
                return;
            }
            if recovery.worker_active {
                return;
            }
            recovery.worker_active = true;
            // E99 (L1): count the worker while holding the recovery lock so
            // an idle-wait can never observe zero before the spawn.
            core.recovery_workers.fetch_add(1, Ordering::AcqRel);
            recovery.status.last_failure = Some("All tunnel links are down".into());
            recovery.failed_at = Some(tokio::time::Instant::now());
        }
        let guard_core = Arc::clone(&core);
        // E99 (L-3): construct the guard OUTSIDE the future so dropping an
        // unpolled task still decrements the worker count.
        let guard = WorkerGuard(guard_core);
        let service = Self { core };
        // Type erase the worker at the spawn boundary: a successful
        // recovery installs a new health pump which may report another loss.
        let worker: std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send>> =
            Box::pin(async move {
                let _worker = guard;
                service.recover(profile_id, generation).await;
            });
        tokio::spawn(worker);
    }

    async fn recover(&self, profile_id: String, generation: u64) {
        let mut changed = self.core.recovery_changed.subscribe();
        loop {
            if lock(&self.core.recovery).generation != generation {
                return;
            }
            let _lifecycle = self.core.lifecycle.lock().await;
            if lock(&self.core.recovery).generation != generation {
                return;
            }
            let retired = {
                let mut slot = lock(&self.core.session);
                if self.core.get_state() == ServiceState::Failed
                    && slot.as_ref().is_some_and(|s| s.generation == generation)
                {
                    slot.take()
                } else {
                    None
                }
            };
            if let Some(retired) = retired {
                retired.stop().await;
            }
            let settings = SettingsFile::load(&self.core.paths.settings_file())
                .settings
                .auto_reconnect;
            let store = self.core.load_store_lossy();
            let profile = store
                .profiles
                .iter()
                .find(|profile| profile.id == profile_id);
            let deadline = {
                let mut recovery = lock(&self.core.recovery);
                if recovery.generation != generation {
                    return;
                }
                recovery.deadline = None;
                if store.active.as_deref() != Some(profile_id.as_str()) {
                    recovery.worker_active = false;
                    recovery.status.phase = RecoveryPhase::Idle;
                    return;
                }
                if settings.validate().is_err()
                    || !profile.is_some_and(|p| endpoint_from_profile(p).is_ok())
                {
                    recovery.worker_active = false;
                    recovery.status.phase = RecoveryPhase::InvalidConfiguration;
                    return;
                }
                if !settings.enabled {
                    recovery.worker_active = false;
                    recovery.status.phase = RecoveryPhase::Idle;
                    return;
                }
                recovery.status.limit = (!settings.unlimited).then_some(settings.max_attempts);
                if recovery
                    .status
                    .limit
                    .is_some_and(|limit| recovery.status.attempts >= u64::from(limit))
                {
                    recovery.worker_active = false;
                    recovery.status.phase = RecoveryPhase::Exhausted;
                    return;
                }
                let now = tokio::time::Instant::now();
                let deadline = if recovery.immediate {
                    now
                } else {
                    recovery.failed_at.unwrap_or(now)
                        + Duration::from_secs(u64::from(settings.interval_seconds))
                };
                if deadline > now {
                    recovery.status.phase = RecoveryPhase::Waiting;
                    recovery.deadline = Some(deadline);
                    Some(deadline)
                } else {
                    recovery.immediate = false;
                    recovery.status.phase = RecoveryPhase::Retrying;
                    recovery.status.attempts = recovery.status.attempts.saturating_add(1);
                    None
                }
            };
            if let Some(deadline) = deadline {
                drop(_lifecycle);
                tokio::select! {
                    biased;
                    _ = changed.changed() => {}
                    _ = tokio::time::sleep_until(deadline) => {}
                }
                continue;
            }
            if !self.begin_connect() {
                // E99 (L2): never leak `worker_active` on this terminal path.
                let mut recovery = lock(&self.core.recovery);
                if recovery.generation == generation {
                    recovery.worker_active = false;
                    recovery.status.phase = RecoveryPhase::Idle;
                }
                return;
            }
            self.connect_flow(Some(&profile_id), generation).await;
            let mut recovery = lock(&self.core.recovery);
            if recovery.generation != generation {
                return;
            }
            if self.core.get_state() == ServiceState::Connected {
                recovery.status.phase = RecoveryPhase::Idle;
                recovery.status.last_failure = None;
                return;
            }
            recovery.failed_at = Some(tokio::time::Instant::now());
        }
    }
}

impl Default for RealService {
    fn default() -> Self {
        Self::new()
    }
}

/// Map one `ProxyEvent` stream into `ServiceEvent`s until shutdown, and
/// SUPERVISE the session (S6-REV-C P1-3c): every [`SUPERVISE_INTERVAL`] the
/// link health is checked; ALL links down for [`SUPERVISE_STRIKES`]
/// consecutive checks (after [`SUPERVISE_GRACE`]) fires the D5 fail-open
/// give-up — system proxy restored, `State::Failed`, session stopped (the
/// v0.2 supervisor semantics for restart exhaustion, which the engine's own
/// respawn budget exhaustion cannot express on its own).
async fn pump(
    core: Arc<Core>,
    server: Arc<ProxyServer>,
    mut events: broadcast::Receiver<ProxyEvent>,
    shutdown_tx: tokio::sync::watch::Sender<bool>,
    mut shutdown: tokio::sync::watch::Receiver<bool>,
    (profile_id, generation): (String, u64),
) {
    let started = tokio::time::Instant::now();
    #[cfg(test)]
    let (interval, grace, strikes_limit) = (*lock(&core.test_supervise)).unwrap_or((
        SUPERVISE_INTERVAL,
        SUPERVISE_GRACE,
        SUPERVISE_STRIKES,
    ));
    #[cfg(not(test))]
    let (interval, grace, strikes_limit) = (SUPERVISE_INTERVAL, SUPERVISE_GRACE, SUPERVISE_STRIKES);
    let mut next_check = started + interval;
    let mut strikes = 0u32;
    let mut healthy_since = started;
    loop {
        let ev = tokio::select! {
            biased;
            changed = shutdown.changed() => {
                if changed.is_err() || *shutdown.borrow() {
                    // Final drain, then stop (senders live inside the server
                    // we are about to drop — never wait on channel closure).
                    while let Ok(ev) = events.try_recv() {
                        handle_proxy_event(&core, ev).await;
                    }
                    break;
                }
                continue;
            }
            // sleep_until (not sleep) + biased order: a steady event stream
            // can never starve the health check — once the deadline passes
            // this branch is immediately ready and polled before `recv`.
            _ = tokio::time::sleep_until(next_check) => {
                next_check = tokio::time::Instant::now() + interval;
                if started.elapsed() >= grace {
                    let health = server.health_snapshot().await;
                    if !health.is_empty() && health.iter().all(|(_, h)| !h.ok) {
                        strikes += 1;
                        tracing::warn!(
                            "supervisor: all links down ({strikes}/{strikes_limit} checks)"
                        );
                        let kill_switch =
                            SettingsFile::load(&core.paths.settings_file()).settings.kill_switch;
                        if kill_switch {
                            // E96 (Phase B): engage protection WITHOUT
                            // abandoning the session; recover the existing
                            // engines on the same instances, falling back to
                            // a full rebuild only when they cannot recover.
                            if !core.proxy_blocked.load(Ordering::SeqCst) {
                                engage_protection(&core).await;
                                // E96: protection is active and forwarding is
                                // not restored yet — do not report Connected
                                // until a verified handoff succeeds.
                                core.set_state(ServiceState::Failed);
                                let spawned = {
                                    let mut r = lock(&core.recovery);
                                    if r.generation == generation && !r.worker_active {
                                        r.worker_active = true;
                                        // E99 (L1): count under the lock.
                                        core.recovery_workers.fetch_add(1, Ordering::AcqRel);
                                        r.status.last_failure =
                                            Some("All tunnel links are down".into());
                                        r.failed_at = Some(tokio::time::Instant::now());
                                        r.status.phase = RecoveryPhase::Waiting;
                                        true
                                    } else {
                                        false
                                    }
                                };
                                if spawned {
                                    let c = Arc::clone(&core);
                                    let pid = profile_id.clone();
                                    // E99 (L-3): guard outside the future.
                                    let guard = WorkerGuard(Arc::clone(&c));
                                    tokio::spawn(async move {
                                        let _worker = guard;
                                        recover_protected(c, pid, generation).await;
                                    });
                                }
                            }
                            strikes = 0;
                            healthy_since = tokio::time::Instant::now();
                            continue;
                        }
                        if strikes >= strikes_limit {
                            give_up(&core, &shutdown_tx).await;
                            RealService::schedule_recovery(Arc::clone(&core), profile_id, generation);
                            break;
                        }
                        healthy_since = tokio::time::Instant::now();
                    } else {
                        strikes = 0;
                        if healthy_since.elapsed() >= Duration::from_secs(60) {
                            let mut recovery = lock(&core.recovery);
                            if recovery.generation == generation {
                                recovery.status.attempts = 0;
                            }
                        }
                    }
                }
                continue;
            }
            ev = events.recv() => match ev {
                Ok(ev) => ev,
                Err(broadcast::error::RecvError::Lagged(n)) => {
                    tracing::warn!("proxy event pump lagged; {n} events dropped");
                    continue;
                }
                Err(broadcast::error::RecvError::Closed) => break,
            },
        };
        handle_proxy_event(&core, ev).await;
    }
}

/// S19 (review fix): bind + OWN the black-hole port while the kill
/// switch is engaged. The accept loop drops every connection the moment
/// it lands — nothing legible ever flows. A bind failure is non-fatal:
/// the unbound port still refuses connections (dead-port semantics, still
/// fail-closed); only the local pre-bind guarantee is lost. On Windows an
/// unprivileged process may bind port 9; dev hosts without that right
/// simply take the fallback.
///
/// S20 (Copilot round 2): split into [`bind_blackhole`] (the async bind,
/// hoisted OUT of the proxy lock) and [`engage_blackhole`] (the sync
/// accept-loop install) so `give_up` can bind FIRST and only point the
/// system proxy at the port once ownership is proven — the old order
/// (set-then-bind) left a window where a local process could own port 9
/// and receive the black-holed traffic.
async fn bind_blackhole() -> Option<tokio::net::TcpListener> {
    match tokio::net::TcpListener::bind(KILL_SWITCH_LOOPBACK).await {
        Ok(l) => Some(l),
        Err(e) => {
            tracing::warn!("kill switch: could not bind a loopback blocking listener: {e}");
            None
        }
    }
}

/// S20 (Copilot round 2): install the accept loop for an ALREADY-BOUND
/// listener and record it in [`Core::blackhole`]. Sync by design — called
/// with the proxy lock held (the bind was done beforehand).
fn engage_blackhole(core: &Core, listener: tokio::net::TcpListener) -> tokio::task::JoinHandle<()> {
    let (tx, mut rx) = tokio::sync::watch::channel(false);
    let task = tokio::spawn(async move {
        loop {
            tokio::select! {
                biased;
                changed = rx.changed() => {
                    if changed.is_err() || *rx.borrow() {
                        break;
                    }
                }
                accepted = listener.accept() => {
                    if accepted.is_err() {
                        break;
                    }
                    // The accepted socket drops here BY DESIGN — the
                    // connection is swallowed, never read, never answered.
                }
            }
        }
    });
    *lock(&core.blackhole) = Some(tx);
    task
}

/// S19 (review fix): stop the black-hole listener (every proxy-restore
/// path: explicit disconnect, the kill-switch toggle-off escape hatch,
/// and the connect step-0 self-heal).
fn stop_blackhole(core: &Core) {
    if let Some(tx) = lock(&core.blackhole).take() {
        let _ = tx.send(true);
    }
}

/// D5 fail-open give-up (v0.2 supervisor semantics for restart exhaustion):
/// retire the session, mark `Failed`, and stop the server. The system
/// proxy hand-off depends on the S19 kill switch:
///
/// - **kill switch OFF** (the pre-S19 D5 behavior): the system proxy is
///   RESTORED — the user's browsing keeps working, traffic silently goes
///   direct (fail-open by design).
/// - **kill switch ON**: the proxy is re-pointed at
///   an owned loopback listener that discards connections. WinINET
///   consumers then FAIL instead of leaking outside the tunnel
///   (fail-closed). The original pre-tunnel snapshot stays on disk
///   (keep-first), so a later connect's step-0 self-heal or an explicit
///   disconnect still restores the true pre-tunnel state. Apps that use
///   the SOCKS/HTTP listeners directly are fail-closed either way: the
///   listeners die with the session and proxied connections were already
///   refused when all links were down.
///
/// S20 (Copilot round 2) hardening:
/// - the black-hole port is BOUND FIRST — `sysproxy::set` only runs once
///   ownership is proven, so a local process that owns port 9 can never
///   receive the black-holed traffic (the stale proxy entry keeps
///   blocking instead, which is still fail-closed);
/// - the whole hand-off runs under [`Core::proxy_mtx`], so an explicit
///   `disconnect()` can no longer restore the user's proxy in the window
///   between `give_up`'s flag read and its registry write (which used to
///   re-install the black-hole AFTER the disconnect had returned).
///
/// Best-effort throughout — the app never dies invisibly (D15).
/// E96 (Phase B): engage kill-switch protection WITHOUT abandoning the
/// session. The existing engines/listeners stay alive for recovery; only the
/// system proxy is pointed at an owned blackhole. Idempotent while blocked.
async fn engage_protection(core: &Core) {
    if core.proxy_blocked.load(Ordering::SeqCst) {
        return;
    }
    let listener = bind_blackhole().await;
    let _guard = lock(&core.proxy_mtx);
    if !core.sysproxy_set.load(Ordering::SeqCst) {
        return;
    }
    let settings = SettingsFile::load(&core.paths.settings_file());
    let kill_switch = !settings.proxy_policy_known || settings.settings.kill_switch;
    if !kill_switch {
        return;
    }
    let override_list = crate::config::default_proxy_override();
    if let Some((listener, addr)) = listener.and_then(|l| l.local_addr().ok().map(|a| (l, a))) {
        match core
            .proxy
            .set(&addr.to_string(), &override_list, &core.paths.state_dir)
        {
            Ok(()) => {
                // L8 (E103): claim blocked only AFTER the owned blackhole is
                // installed in the registry (was set before proxy.set).
                core.proxy_blocked.store(true, Ordering::SeqCst);
                drop(engage_blackhole(core, listener));
                core.emit(ServiceEvent::LogLine(
                    "KILL SWITCH engaged: traffic protected while recovering the existing session"
                        .into(),
                ));
            }
            Err(e) => {
                drop(listener);
                core.emit(ServiceEvent::LogLine(format!(
                    "KILL SWITCH: could not engage the black-hole proxy ({e}) — the stale proxy entry keeps blocking traffic (fail-closed)"
                )));
            }
        }
    } else {
        core.emit(ServiceEvent::LogLine(
            "KILL SWITCH: could not own the black-hole port — the stale proxy entry keeps blocking traffic (fail-closed; nothing is routed to a foreign listener)".into(),
        ));
    }
}

/// E96 (Phase B): abandon the session to the rebuild worker while KEEPING
/// the already-engaged protection (the owned blackhole stays pointed at).
async fn abandon_to_rebuild(core: &Core, shutdown: &tokio::sync::watch::Sender<bool>) {
    let _ = shutdown.send(true);
    core.emit(ServiceEvent::LogLine(
        "all tunnel links down — rebuilding session".into(),
    ));
    core.set_state(ServiceState::Failed);
}

/// E96 (Phase B): probe every existing link concurrently with a bounded
/// per-link timeout; returns `(all_ok, any_degraded)`. E96 (Phase G): polls
/// the probe futures INLINE (no detached JoinSet tasks) so cancellation
/// drops each `ManagedEngine::probe` future synchronously in this task,
/// recording and delivering its terminal event before the worker exits.
async fn probe_existing_links(links: &[Arc<dyn Outbound>], target: &TargetAddr) -> (bool, bool) {
    use std::future::Future;
    use std::task::{Context, Poll};
    if links.is_empty() {
        return (false, false);
    }
    type ProbeFuture<'a> = std::pin::Pin<Box<dyn Future<Output = (bool, bool)> + Send + 'a>>;
    let mut probes: Vec<(ProbeFuture<'_>, Option<(bool, bool)>)> = links
        .iter()
        .map(|l| {
            let l = Arc::clone(l);
            let t = target.clone();
            let probe: ProbeFuture<'_> = Box::pin(async move {
                match tokio::time::timeout(Duration::from_secs(5), l.probe(&t)).await {
                    Ok(Ok(_)) => (true, false),
                    Ok(Err(e)) => (false, e.to_string().contains("degraded")),
                    Err(_) => (false, false),
                }
            });
            (probe, None)
        })
        .collect();
    let mut remaining = probes.len();
    std::future::poll_fn(|cx: &mut Context<'_>| {
        for (probe, result) in probes.iter_mut() {
            if result.is_some() {
                continue;
            }
            if let Poll::Ready(value) = probe.as_mut().poll(cx) {
                *result = Some(value);
                remaining -= 1;
            }
        }
        if remaining == 0 {
            Poll::Ready(())
        } else {
            Poll::Pending
        }
    })
    .await;
    let mut all_ok = true;
    let mut degraded = false;
    for (_, result) in probes {
        let (ok, deg) = result.expect("all probes completed");
        if !ok {
            all_ok = false;
        }
        degraded |= deg;
    }
    (all_ok, degraded)
}

/// E96 (Phase B): protected recovery of the EXISTING session.
/// Stage 1/3: controlled re-verify (same ManagedEngine instances) + payload
/// probe; Stage 4: fall back to a full-session rebuild only when the
/// existing resources cannot recover (degraded / bounded attempts).
async fn recover_protected(core: Arc<Core>, profile_id: String, generation: u64) {
    let mut changed = core.recovery_changed.subscribe();
    let mut attempt_no: u32 = 0;
    loop {
        {
            let r = lock(&core.recovery);
            if r.generation != generation {
                return;
            }
        }
        let (server, http_addr, shutdown_tx) = {
            let slot = lock(&core.session);
            match slot.as_ref().filter(|s| s.generation == generation) {
                Some(s) => (
                    Arc::clone(&s.server),
                    s.server.http_local_addr(),
                    s.shutdown.clone(),
                ),
                None => {
                    let mut r = lock(&core.recovery);
                    if r.generation == generation {
                        r.worker_active = false;
                    }
                    RealService::schedule_recovery(Arc::clone(&core), profile_id, generation);
                    return;
                }
            }
        };
        let settings = SettingsFile::load(&core.paths.settings_file());
        let probe_target = parse_probe_target(&settings.probe_target)
            .unwrap_or_else(|| parse_probe_target(DEFAULT_PROBE_TARGET).expect("constant parses"));
        let interval_secs = u64::from(settings.settings.auto_reconnect.interval_seconds.max(1));
        // E99 (M3+M-2): the persisted automatic-reconnect policy governs
        // protected recovery too. Disabled/exhausted must NOT park a live
        // zombie session: fall through to the stage-4 rebuild hand-off so
        // `recover()` retires the session and parks in Idle/Exhausted with
        // the owned blackhole still engaged.
        let policy_done: Option<RecoveryPhase> = {
            let mut r = lock(&core.recovery);
            if r.generation != generation {
                return;
            }
            let ar = &settings.settings.auto_reconnect;
            r.status.limit = (!ar.unlimited).then_some(ar.max_attempts);
            if !ar.unlimited && ar.max_attempts == 0 {
                Some(RecoveryPhase::InvalidConfiguration)
            } else if !ar.enabled {
                Some(RecoveryPhase::Idle)
            } else if r
                .status
                .limit
                .is_some_and(|limit| r.status.attempts >= u64::from(limit))
            {
                Some(RecoveryPhase::Exhausted)
            } else {
                None
            }
        };
        if let Some(phase) = policy_done {
            {
                let mut r = lock(&core.recovery);
                if r.generation == generation {
                    r.status.phase = phase;
                    r.worker_active = false;
                }
            }
            abandon_to_rebuild(&core, &shutdown_tx).await;
            RealService::schedule_recovery(core, profile_id, generation);
            return;
        }
        // Wait the retry interval (or proceed immediately on Retry Now / cancel).
        let deadline = {
            let mut r = lock(&core.recovery);
            if r.generation != generation {
                return;
            }
            let now = tokio::time::Instant::now();
            if r.immediate {
                r.immediate = false;
                now
            } else {
                r.status.phase = RecoveryPhase::Waiting;
                r.deadline = Some(now + Duration::from_secs(interval_secs));
                now + Duration::from_secs(interval_secs)
            }
        };
        if deadline > tokio::time::Instant::now() {
            tokio::select! {
                biased;
                _ = changed.changed() => { continue; }
                _ = tokio::time::sleep_until(deadline) => {}
            }
        }
        {
            let mut r = lock(&core.recovery);
            if r.generation != generation {
                return;
            }
            r.status.attempts = r.status.attempts.saturating_add(1);
            r.status.phase = RecoveryPhase::Retrying;
            r.deadline = None;
        }
        attempt_no += 1;
        let links = server.links();
        // Stage 3: controlled re-verify of the affected engines on the SAME
        // ManagedEngine instances (retire the child; the probe respawns).
        if attempt_no <= 2 {
            for l in &links {
                l.request_reverify();
            }
        }
        let (all_ok, degraded) = tokio::select! {
            biased;
            _ = changed.changed() => { continue; }
            res = probe_existing_links(&links, &probe_target) => res,
        };
        // Cancellation/generation change may have arrived with the probe
        // result; never hand off or rebuild for a superseded recovery.
        if lock(&core.recovery).generation != generation {
            return;
        }
        if all_ok {
            let handoff = {
                let _proxy = lock(&core.proxy_mtx);
                let latest = SettingsFile::load(&core.paths.settings_file());
                core.handoff_proxy(
                    &latest,
                    latest.settings.socks_port != 0 && latest.settings.http_port != 0,
                    http_addr,
                )
            };
            match handoff {
                Ok(()) => {
                    {
                        let mut r = lock(&core.recovery);
                        if r.generation == generation {
                            r.status.phase = RecoveryPhase::Idle;
                            r.status.last_failure = None;
                            r.status.attempts = 0;
                            r.worker_active = false;
                        }
                    }
                    core.set_state(ServiceState::Connected);
                    return;
                }
                Err(reason) => {
                    core.emit(ServiceEvent::LogLine(format!(
                        "recovery handoff failed: {reason} — keeping protection"
                    )));
                    continue;
                }
            }
        }
        // Stage 4: existing resources cannot recover (degraded engine or
        // bounded attempts exhausted) → full-session rebuild; protection is
        // preserved (the already-owned blackhole stays pointed at).
        if degraded || attempt_no >= 2 {
            {
                let mut r = lock(&core.recovery);
                if r.generation == generation {
                    r.worker_active = false;
                }
            }
            abandon_to_rebuild(&core, &shutdown_tx).await;
            RealService::schedule_recovery(core, profile_id, generation);
            return;
        }
    }
}

async fn give_up(core: &Core, shutdown: &tokio::sync::watch::Sender<bool>) {
    tracing::warn!("supervisor: all tunnel links exhausted — giving up");
    // Bind BEFORE any registry write (and outside the proxy lock — the
    // bind awaits). Ownership is proven up front; the listener is dropped
    // unused whenever the decisions below do not engage the kill switch.
    let listener = bind_blackhole().await;
    {
        let _guard = lock(&core.proxy_mtx);
        if core.sysproxy_set.load(Ordering::SeqCst) {
            let settings = SettingsFile::load(&core.paths.settings_file());
            let kill_switch = !settings.proxy_policy_known || settings.settings.kill_switch;
            if kill_switch {
                // Keep sysproxy_set TRUE: we still own the proxy state (the
                // black hole IS ours); the next explicit disconnect or
                // connect self-heal restores it.
                let override_list = crate::config::default_proxy_override();
                if let Some((listener, addr)) = listener
                    .and_then(|listener| listener.local_addr().ok().map(|addr| (listener, addr)))
                {
                    match core
                        .proxy
                        .set(&addr.to_string(), &override_list, &core.paths.state_dir)
                    {
                        Ok(()) => {
                            // L8 (E103): claim blocked only after the owned
                            // blackhole is installed in the registry.
                            core.proxy_blocked.store(true, Ordering::SeqCst);
                            // Review fix: OWN the port so a local process
                            // cannot pre-bind it and turn the black hole
                            // into a proxy of its own (the accept loop
                            // swallows connections).
                            drop(engage_blackhole(core, listener));
                            core.emit(ServiceEvent::LogLine(
                                "KILL SWITCH engaged: the tunnel died on its own — system-proxy \
                                 traffic is blocked. Connect again \
                                 to resume, or toggle the kill switch off in Settings."
                                    .into(),
                            ));
                        }
                        Err(e) => {
                            // The registry still points at OUR dead local
                            // listener — still fail-closed, just less tidy.
                            // The freshly-bound listener is useless now
                            // (nothing points at port 9): release it.
                            drop(listener);
                            core.emit(ServiceEvent::LogLine(format!(
                                "KILL SWITCH: could not engage the black-hole proxy ({e}) — the stale \
                                 proxy entry keeps blocking traffic (fail-closed)"
                            )));
                        }
                    }
                } else {
                    // S20 (Copilot round 2): port 9 is owned by someone else
                    // (or unbindable) — do NOT point the system proxy at
                    // it; the stale entry keeps refusing (fail-closed).
                    core.emit(ServiceEvent::LogLine(
                        "KILL SWITCH: could not own the black-hole port — the stale proxy entry \
                         keeps blocking traffic (fail-closed; nothing is routed to a foreign \
                         listener)"
                            .into(),
                    ));
                }
            } else {
                core.restore_owned_proxy();
            }
        }
    }
    // Keep the handles for the lifecycle owner to join before rebuilding.
    let _ = shutdown.send(true);
    core.emit(ServiceEvent::LogLine(
        "all tunnel links down — disconnected".into(),
    ));
    core.set_state(ServiceState::Failed);
}

async fn handle_proxy_event(core: &Core, ev: ProxyEvent) {
    match ev {
        ProxyEvent::Started => core.emit(ServiceEvent::LogLine("proxy server started".into())),
        ProxyEvent::Stopped => core.emit(ServiceEvent::LogLine("proxy server stopped".into())),
        ProxyEvent::ConnOpened { .. } => {
            core.emit(ServiceEvent::LogLine("Connection opened".into()))
        }
        ProxyEvent::ConnClosed {
            link,
            up,
            down,
            dur_ms,
        } => {
            core.bytes_add(&link, up, down);
            core.emit(ServiceEvent::LogLine(format!(
                "done {link}: +{up}B -{down}B in {dur_ms}ms"
            )));
            core.emit(ServiceEvent::LinkUpdated(link_status_of(
                core,
                &link,
                None,
                current_link_hint(core, &link),
            )));
        }
        ProxyEvent::LinkHealth { link, health } => {
            lock(&core.last_health).insert(link.clone(), health.clone());
            core.emit(ServiceEvent::LinkUpdated(link_status_of(
                core,
                &link,
                Some(&health),
                current_link_hint(core, &link),
            )));
        }
        ProxyEvent::Tick { up_bps, down_bps } => {
            core.emit(ServiceEvent::Throughput { up_bps, down_bps })
        }
    }
}

/// E103 (L3): authoritative recovery hint for ONE link from the current
/// session's live outbounds (bond carriers when bonded, else the proxy
/// aggregator). Used by the incremental `LinkUpdated` event path; the status
/// path passes its freshly-read snapshot directly.
fn current_link_hint(core: &Core, link: &str) -> Option<String> {
    let sess = lock(&core.session);
    let s = sess.as_ref()?;
    if let Some(bond) = &s.bond {
        let hints = bond.recovery_hints();
        let cars = bond.carrier_snapshot();
        cars.iter()
            .position(|c| c.name == link)
            .and_then(|i| hints.get(i).cloned().flatten())
    } else {
        s.server
            .recovery_hints()
            .into_iter()
            .find(|(n, _)| n == link)
            .and_then(|(_, h)| h)
    }
}

fn link_status_of(
    core: &Core,
    link: &str,
    health: Option<&mt_net::LinkHealth>,
    hint: Option<String>,
) -> LinkStatus {
    let (up, down) = core.bytes_of(link);
    let (ok, latency_ms, ewma_ms, quarantined) = match health {
        Some(h) => (
            h.ok,
            h.latency
                .map(|d| d.as_millis().min(u128::from(u32::MAX)) as u32),
            (h.ewma_ms > 0.0).then_some(h.ewma_ms),
            h.quarantined_until
                .is_some_and(|until| until > Instant::now()),
        ),
        // E99 (L4): no fresh probe in this event (byte accounting) - reuse
        // the last probe verdict instead of repainting the link healthy.
        None => match lock(&core.last_health).get(link) {
            Some(h) => (
                h.ok,
                h.latency
                    .map(|d| d.as_millis().min(u128::from(u32::MAX)) as u32),
                (h.ewma_ms > 0.0).then_some(h.ewma_ms),
                h.quarantined_until
                    .is_some_and(|until| until > Instant::now()),
            ),
            None => (true, None, None, false),
        },
    };
    LinkStatus {
        name: link.to_string(),
        adapter_name: adapter_of_link_name(link),
        ok,
        latency_ms,
        ewma_ms,
        quarantined,
        bytes_up: up,
        bytes_down: down,
        hint,
    }
}

/// E72: derive the mt-bond compression request from persisted settings.
/// Manual mode pins the slider-mapped ceiling via the mt-bond offer
/// builder (the same ladders `mt_service::manual_compression_level`
/// mirrors for GUI pending-reconnect derivation); automatic mode lets
/// each sender adapt locally under the negotiated envelope. Unknown
/// stored strings (hand-edited files) fail safe: algorithm automatic,
/// mode automatic — validation in `set_settings` keeps them out of the
/// normal path.
fn compression_request(settings: &SettingsView) -> CompressionRequest {
    CompressionRequest {
        enabled: settings.compression_enabled,
        pref: match settings.compression_algorithm.as_str() {
            "zstd" => Some(CodecKind::Zstd),
            "lz4" => Some(CodecKind::Lz4),
            _ => None,
        },
        adaptive: settings.compression_mode != "manual",
        slider: settings.compression_strength.min(100),
    }
}

fn direction_stats_of(
    s: &mt_bond::compression::DirectionStatsSnapshot,
) -> CompressionDirectionStats {
    CompressionDirectionStats {
        original_bytes: s.original_bytes,
        encoded_bytes: s.encoded_bytes,
        metadata_bytes: s.metadata_bytes,
        blocks: s.blocks,
        compressed_blocks: s.compressed_blocks,
        stored_blocks: s.stored_blocks,
        bypass_too_small: s.bypass_too_small,
        bypass_incompressible: s.bypass_incompressible,
        bypass_cpu: s.bypass_cpu,
        comp_us: s.comp_us,
        decomp_us: s.decomp_us,
    }
}

/// E72: map the client bond's compression snapshot onto the GUI status
/// contract. Counters are client-Endpoint-local (upload = client send,
/// download = client receive). Per-connection mode has no bond here and
/// reports honest `Off`.
fn compression_status_of(snapshot: mt_bond::compression::CompressionSnapshot) -> CompressionStatus {
    let (state, codec, level, adaptive, reason) = match snapshot.state {
        BondCompression::NotOffered => (CompressionState::Off, None, None, false, None),
        BondCompression::Pending => (CompressionState::Pending, None, None, false, None),
        BondCompression::Negotiated(n) => {
            let dir = if n.up.codec.is_some() { n.up } else { n.down };
            (
                CompressionState::Active,
                dir.codec.map(|k| k.name().to_string()),
                dir.codec.map(|_| dir.max_level),
                n.adaptive,
                None,
            )
        }
        BondCompression::Unsupported(r) => {
            (CompressionState::Unsupported, None, None, false, Some(r))
        }
    };
    CompressionStatus {
        state,
        codec,
        level,
        adaptive,
        reason,
        upload: direction_stats_of(&snapshot.send),
        download: direction_stats_of(&snapshot.recv),
    }
}

/// E73 Track C: master-OFF live-disable decision, keyed on the LIVE
/// bond snapshot rather than persisted settings. Turning compression
/// OFF while a stream bond is Negotiated (compressed traffic may be
/// flowing — in EITHER direction: the snapshot is bond-level, not
/// per-sender) or still Pending (an offer is in flight that could
/// install a second later) needs the immediate safe reconnect so the
/// GUI can never show effective OFF over compressed traffic.
/// NotOffered / Unsupported / no live bond = nothing compressed can
/// be flowing, so the persisted OFF alone is honest and no transfer
/// is interrupted. Stored algorithm/strength preferences are kept.
fn compression_live_disable_needed(
    new_enabled: bool,
    new_bond_mode: &str,
    live_state: Option<BondCompression>,
) -> bool {
    !new_enabled
        && new_bond_mode == "stream"
        && matches!(
            live_state,
            Some(BondCompression::Negotiated(_) | BondCompression::Pending)
        )
}

impl Core {
    fn bytes_add(&self, link: &str, up: u64, down: u64) {
        let mut map = lock(&self.bytes);
        let e = map.entry(link.to_string()).or_default();
        e.0 = e.0.saturating_add(up);
        e.1 = e.1.saturating_add(down);
    }

    fn bytes_of(&self, link: &str) -> (u64, u64) {
        *lock(&self.bytes).get(link).unwrap_or(&(0, 0))
    }

    fn bytes_reset(&self) {
        lock(&self.bytes).clear();
    }
}

/// Parse a plain-HTTP probe URL into `(host, port, path)` (D18). Only
/// `http://` URLs are accepted — by design (no TLS stack in the tree).
pub fn parse_http_url(url: &str) -> Option<(String, u16, String)> {
    let rest = url.strip_prefix("http://")?;
    let (authority, path) = match rest.find('/') {
        Some(i) => (&rest[..i], rest[i..].to_string()),
        None => (rest, "/".to_string()),
    };
    if authority.is_empty() {
        return None;
    }
    let (host, port) = match authority.rsplit_once(':') {
        // Beware IPv6 literals — this simple parser rejects them (the
        // stock probe URL is a domain; power users can edit settings).
        Some((h, p)) => (h, p.parse().ok()?),
        None => (authority, 80),
    };
    if host.is_empty() || host.contains('[') {
        return None;
    }
    Some((host.to_string(), port, path))
}

/// S20 (Copilot round 2): a support-file-safe rendering of a
/// user-configurable URL — scheme + host + port + path ONLY. Userinfo
/// (`http://user:pass@host/`), query strings (`?token=...`) and
/// fragments are stripped: those slots routinely carry API keys in
/// custom probe/speed endpoints, and the diagnostics file is designed
/// to be pasted into a chat verbatim. An unparseable URL renders as a
/// fixed placeholder (never echoed — the raw value may embed a secret).
fn redact_url(url: &str) -> String {
    match parse_http_url(url) {
        Some((host, port, path)) => {
            // parse_http_url leaves userinfo attached to the host
            // ("user:pass@host") — strip everything up to the last '@'.
            let host = match host.rsplit_once('@') {
                Some((_, h)) => h.to_string(),
                None => host,
            };
            // Path only up to the query ('?' — parse_http_url keeps it in
            // the path) and the fragment ('#').
            let path = path.split(['?', '#']).next().unwrap_or("/").to_string();
            format!("http://{host}:{port}{path}")
        }
        None => "<redacted (invalid URL)>".to_string(),
    }
}

/// `host:port` → [`TargetAddr`] (IP literals become [`Host::Ip`]; brackets
/// for IPv6 are unwrapped by the v0.2 parser we reuse).
pub fn parse_probe_target(spec: &str) -> Option<TargetAddr> {
    let (host, port) = crate::supervisor::parse_probe_target(spec)?;
    let host = match host.parse() {
        Ok(ip) => Host::Ip(ip),
        Err(_) => Host::Domain(host),
    };
    Some(TargetAddr { host, port })
}

/// Dependency-free UTC formatting (`civil_from_days`, Hinnant 2016) for
/// `StatusSnapshot::up_since` — no chrono/time dependency in the root crate.
pub fn fmt_utc(t: SystemTime) -> String {
    let secs = t
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let (hh, mm, ss) = (rem / 3_600, (rem % 3_600) / 60, rem % 60);
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!("{y:04}-{m:02}-{d:02} {hh:02}:{mm:02}:{ss:02} UTC")
}

#[async_trait::async_trait]
impl MtService for RealService {
    fn activity(&self, version: u64) -> Option<mt_service::activity::Snapshot> {
        let current = lock(&self.core.session).as_ref().map(|s| s.generation);
        let mut history = lock(&self.core.activity);
        history.set_current(current);
        history.snapshot(version)
    }
    fn clear_activity(&self) {
        lock(&self.core.activity).clear();
    }
    async fn status(&self) -> StatusSnapshot {
        let sequence = self.core.status_sequence.fetch_add(1, Ordering::Relaxed);
        let (state, mut recovery) = {
            let recovery = lock(&self.core.recovery);
            (self.core.get_state(), recovery.snapshot())
        };
        recovery.system_proxy_blocked = self.core.proxy_blocked.load(Ordering::SeqCst);
        let store = self.core.load_store_lossy();
        let mut active_profile = store.active.as_deref().and_then(|id| {
            store
                .profiles
                .iter()
                .find(|p| p.id == id)
                .map(|p| p.tag.clone())
        });
        let (up_since, server, bond) = {
            let guard = lock(&self.core.session);
            match guard.as_ref().filter(|_| state == ServiceState::Connected) {
                Some(s) => {
                    active_profile = Some(s.profile_tag.clone());
                    (
                        Some(fmt_utc(s.started_at)),
                        Some(Arc::clone(&s.server)),
                        s.bond.clone(),
                    )
                }
                None => (None, None, None),
            }
        }; // guard dropped before the await below (never hold a std lock
           // across .await — real_service decision #13)
           // E72: compression telemetry is a cheap lock-free snapshot of
           // the live bond (client-Endpoint-local counters). Per-
           // connection mode (no bond) reports honest Off.
        let compression = bond
            .as_ref()
            .map(|b| compression_status_of(b.compression_snapshot()))
            .unwrap_or_default();
        // Stream mode: the Status rows are the BOND CARRIERS (one per
        // bonded adapter, with wire byte counters + ping RTT). Per-
        // connection mode keeps the aggregator's health table.
        // E93: refresh link display names from the live inventory. Engine tags
        // are built at connect time, so a later adapter rename would stay
        // stale in the status without a restart. Pairing by index is guarded
        // by equal cardinality so transient rebuilds cannot mislabel a link.
        let settings = self.settings().await;
        let current_names: Vec<String> =
            resolve_bonded(&settings.bonded_adapters, &current_enumeration())
                .into_iter()
                .map(|a| a.name)
                .collect();
        let mut links = if let Some(bond) = bond {
            let hints = bond.recovery_hints();
            bond.carrier_snapshot()
                .into_iter()
                .enumerate()
                .map(|(i, c)| LinkStatus {
                    adapter_name: adapter_of_link_name(&c.name),
                    name: c.name,
                    ok: c.alive,
                    latency_ms: c.rtt_ms,
                    ewma_ms: c.rtt_ms.map(|r| r as f32),
                    quarantined: !c.alive,
                    bytes_up: c.bytes_up,
                    bytes_down: c.bytes_down,
                    hint: hints.get(i).cloned().flatten(),
                })
                .collect()
        } else {
            match server {
                Some(server) => {
                    let hints: HashMap<String, Option<String>> =
                        server.recovery_hints().into_iter().collect();
                    server
                        .health_snapshot()
                        .await
                        .iter()
                        .map(|(name, h)| {
                            let hint = hints.get(name).cloned().flatten();
                            link_status_of(&self.core, name, Some(h), hint)
                        })
                        .collect()
                }
                None => Vec::new(),
            }
        };
        // E93: apply the live display-name refresh (rename without restart).
        if links.len() == current_names.len() {
            for (link, name) in links.iter_mut().zip(current_names.iter()) {
                if link.adapter_name.as_deref() != Some(name.as_str()) {
                    link.adapter_name = Some(name.clone());
                }
            }
        }
        StatusSnapshot {
            sequence,
            state,
            active_profile,
            up_since,
            restarts: self.core.restarts.load(Ordering::SeqCst),
            links,
            compression,
            recovery,
        }
    }

    async fn connect(&self) {
        let _lifecycle = self.core.lifecycle.lock().await;
        if !self.begin_connect() {
            tracing::info!("connect ignored: state is {:?}", self.core.get_state());
            return;
        }
        self.core.reset_recovery();
        let generation = lock(&self.core.recovery).generation;
        let previous = lock(&self.core.session).take();
        if let Some(previous) = previous {
            previous.stop().await;
        }
        self.connect_flow(None, generation).await;
    }

    async fn disconnect(&self) {
        self.core.reset_recovery();
        {
            let state = wlock(&self.core.state);
            if *state == ServiceState::Connecting {
                self.core.disconnect_requested.store(true, Ordering::SeqCst);
            }
        }
        // E96 (Phase G): cancel and await in-flight recovery workers BEFORE
        // taking the lifecycle lock (a worker may be waiting for it), so all
        // probe start futures are dropped and their terminal events delivered
        // before the session is torn down and status is observed.
        self.core.wait_recovery_workers_idle().await;
        let _lifecycle = self.core.lifecycle.lock().await;
        self.core.reset_recovery();
        self.core.wait_recovery_workers_idle().await;
        let session = lock(&self.core.session).take();
        if let Some(session) = session {
            session.stop().await;
        }
        // Release owned proxy state even when no session is installed.
        {
            let _guard = lock(&self.core.proxy_mtx);
            self.core.restore_owned_proxy();
        }
        self.core.bytes_reset();
        self.core.set_state(ServiceState::Disconnected);
        self.core.emit(ServiceEvent::LogLine("disconnected".into()));
    }

    /// E72 (Q2): explicit restart so persisted settings that do NOT
    /// auto-reconnect (compression request changes) take effect on a
    /// live tunnel. A failed session can also be rebuilt in place.
    async fn reconnect(&self) -> Result<(), String> {
        let _lifecycle = self.core.lifecycle.lock().await;
        if !matches!(
            self.core.get_state(),
            ServiceState::Connected | ServiceState::Failed
        ) {
            tracing::info!("reconnect ignored: state is {:?}", self.core.get_state());
            return Ok(());
        }
        self.core.emit(ServiceEvent::LogLine(
            "reconnecting to apply settings".into(),
        ));
        self.rebuild_locked().await;
        Ok(())
    }

    async fn retry_now(&self, generation: u64) {
        let mut recovery = lock(&self.core.recovery);
        if recovery.generation == generation && recovery.status.phase == RecoveryPhase::Waiting {
            recovery.immediate = true;
            self.core.recovery_changed.send_replace(());
        }
    }

    async fn cancel_recovery(&self, generation: u64) {
        self.core.cancel_pending_recovery(Some(generation));
        // E96 (Phase G): cancellation is complete only after every worker
        // dropped its in-flight probes (recording terminal lifecycle events).
        self.core.wait_recovery_workers_idle().await;
    }

    async fn profiles(&self) -> Vec<ProfileView> {
        let store = self.core.load_store_lossy();
        store
            .profiles
            .iter()
            .map(|p| ProfileView {
                active: store.active.as_deref() == Some(p.id.as_str()),
                id: p.id.clone(),
                tag: p.tag.clone(),
                protocol: protocol_name(p.protocol).to_string(),
                endpoint: format!("{}:{}", p.address, p.port),
                remark: p.remark.clone(),
            })
            .collect()
    }

    async fn import_link(&self, link: &str) -> Result<ProfileView, String> {
        let profile = parse_share_link(link).map_err(|e| e.to_string())?;
        let _lifecycle = self.core.lifecycle.lock().await;
        // S21 P0 fix (H3): the load→upsert→save cycle is serialized with
        // the other store mutations (lock never held across an await —
        // the whole section below is synchronous filesystem work).
        let _store_guard = lock(&self.core.store_mtx);
        let mut store = self.core.load_store().map_err(|e| e.to_string())?;
        let id = store.upsert(profile.clone());
        self.core.save_store(&store).map_err(|e| e.to_string())?;
        drop(_store_guard);
        Ok(ProfileView {
            active: store.active.as_deref() == Some(id.as_str()),
            id,
            tag: profile.tag.clone(),
            protocol: protocol_name(profile.protocol).to_string(),
            endpoint: format!("{}:{}", profile.address, profile.port),
            remark: profile.remark.clone(),
        })
    }

    async fn remove_profile(&self, id: &str) -> Result<(), String> {
        let store = self.core.load_store_lossy();
        if find_profile(&store, id).is_some_and(|p| store.active.as_deref() == Some(p.id.as_str()))
        {
            self.core.cancel_pending_recovery(None);
        }
        let _lifecycle = self.core.lifecycle.lock().await;
        let _store_guard = lock(&self.core.store_mtx); // S21 H3 serialization
        let mut store = self.core.load_store().map_err(|e| e.to_string())?;
        let target = find_profile(&store, id)
            .ok_or_else(|| format!("no profile matches {id:?}"))?
            .id
            .clone();
        let was_active = store.active.as_deref() == Some(target.as_str());
        if store.remove(&target) {
            self.core.save_store(&store).map_err(|e| e.to_string())?;
            if was_active {
                self.core.reset_recovery();
            }
            Ok(())
        } else {
            Err(format!("no profile matches {id:?}"))
        }
    }

    async fn set_active_profile(&self, id: &str) -> Result<(), String> {
        self.choose_profile(id, false).await
    }

    async fn switch_profile(&self, id: &str) -> Result<(), String> {
        self.choose_profile(id, true).await
    }

    async fn test_latency(&self, id: &str) -> Result<u32, String> {
        let store = self.core.load_store().map_err(|e| e.to_string())?;
        let profile = find_profile(&store, id)
            .ok_or_else(|| format!("no profile matches {id:?}"))?
            .clone();
        let settings = SettingsFile::load(&self.core.paths.settings_file());
        // E69 review P2-5: refresh the shared engine cells from the
        // settings just loaded, so a probe BEFORE any connect in this
        // process uses the saved caps/level instead of the factory's
        // initial (0, 3)/None (same staleness class as the log level).
        *wlock(&self.core.engine_log_level) = Some(settings.settings.log_level.clone());
        *wlock(&self.core.engine_log_rotation) = (
            settings.settings.engine_log_max_bytes,
            settings.settings.engine_log_retained as usize,
        );
        let bonded = resolve_bonded(&settings.settings.bonded_adapters, &current_enumeration());
        if bonded.is_empty() && !settings.settings.bonded_adapters.is_empty() {
            return Err(NO_SELECTED_ADAPTER.into());
        }
        let links = self
            .core
            .factory
            .build(&profile, &bonded)
            .await
            .map_err(|e| e.to_string())?;
        // S20 (Copilot round 2): the FIRST link is the top-priority
        // adapter (engine_specs_for preserves the user's order) — pop()
        // used to probe through the lowest-priority one.
        let Some(link) = links.first().cloned() else {
            return Err("link factory produced no links".to_string());
        };
        let target = parse_probe_target(&settings.probe_target)
            .unwrap_or_else(|| parse_probe_target(DEFAULT_PROBE_TARGET).expect("constant parses"));
        let started = Instant::now();
        let probe = tokio::time::timeout(CONNECT_PROBE_BUDGET, link.probe(&target)).await;
        match probe {
            Ok(Ok(_)) => Ok(started.elapsed().as_millis().min(u128::from(u32::MAX)) as u32),
            Ok(Err(e)) => Err(format!("latency probe failed: {e}")),
            Err(_) => Err("latency probe timed out".to_string()),
        }
    }

    async fn routing_rules(&self) -> Vec<RuleView> {
        SettingsFile::load(&self.core.paths.settings_file())
            .rules
            .iter()
            .map(rule_to_view)
            .collect()
    }

    async fn set_routing_rules(&self, rules: Vec<RuleView>) -> Result<(), String> {
        let mut converted = Vec::with_capacity(rules.len());
        for v in &rules {
            converted.push(rule_from_view(v)?);
        }
        let _settings_guard = lock(&self.core.settings_mtx);
        let mut file = SettingsFile::load(&self.core.paths.settings_file());
        file.rules = converted;
        file.save(&self.core.paths.settings_file())
            .map_err(|e| e.to_string())
    }

    async fn settings(&self) -> SettingsView {
        SettingsFile::load(&self.core.paths.settings_file()).settings
    }

    async fn excluded_tcp_port_ranges(&self) -> Result<Vec<mt_service::TcpPortRange>, String> {
        #[cfg(windows)]
        {
            // One executed netsh attempt, mapped by the platform-independent
            // pipeline (`exclusion_ranges_from_netsh`) — the attempt shape is
            // injected there, so every failure mode (timeout, spawn failure,
            // non-zero exit, unrecognized output) is unit-tested without
            // Windows; only the execution itself is Windows-specific.
            let attempt = match tokio::time::timeout(
                Duration::from_secs(5),
                tokio::process::Command::new("netsh")
                    .args(["int", "ipv4", "show", "excludedportrange", "protocol=tcp"])
                    .output(),
            )
            .await
            {
                Err(_) => crate::port_exclusions::NetshScan::Failed(
                    "netsh TCP port-exclusion check timed out".to_string(),
                ),
                Ok(Err(e)) => crate::port_exclusions::NetshScan::Failed(format!(
                    "could not run netsh TCP port-exclusion check: {e}"
                )),
                Ok(Ok(output)) => crate::port_exclusions::NetshScan::Ran {
                    success: output.status.success(),
                    status: output.status.to_string(),
                    stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
                    stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
                },
            };
            crate::port_exclusions::exclusion_ranges_from_netsh(attempt)
        }
        #[cfg(not(windows))]
        {
            Err("TCP port-exclusion checks are available on Windows only".to_string())
        }
    }

    async fn listener_port_occupied(&self, port: u16) -> bool {
        // Best-effort CONNECT probe against the loopback: a completed TCP
        // connect proves SOMETHING accepts connections on that port, while
        // any failure (refused, filtered, timeout) just means "probably
        // free". It never binds, so it cannot disturb an existing listener
        // (MultiTunnel's own included). The real listener bind in the data
        // path stays the final authority — a port that probes free can be
        // bound by another process a moment later.
        if port == 0 {
            return false;
        }
        let probe = tokio::time::timeout(
            Duration::from_millis(500),
            tokio::net::TcpStream::connect(("127.0.0.1", port)),
        )
        .await;
        matches!(probe, Ok(Ok(_)))
    }

    async fn set_settings(&self, settings: SettingsView) -> Result<(), String> {
        let revision = self.core.settings_revision.fetch_add(1, Ordering::SeqCst) + 1;
        let _settings_guard = lock(&self.core.settings_mtx);
        // A newer full replacement was invoked while this caller waited.
        // Publishing this older snapshot would undo the newer intent.
        if revision != self.core.settings_revision.load(Ordering::SeqCst) {
            return Ok(());
        }
        let mut file = SettingsFile::load(&self.core.paths.settings_file());
        if file.settings.auto_reconnect != settings.auto_reconnect {
            settings.auto_reconnect.validate().map_err(str::to_string)?;
        }
        let autostart_changed = file.settings.autostart != settings.autostart;
        // Validate the S9 advanced knobs BEFORE persisting (fail loud, no
        // partial writes). Port 0 = "ephemeral" is legal on BOTH listeners
        // (the documented test/embedder mode — system proxy is simply
        // skipped then); two equal NONZERO ports would collide.
        if settings.socks_port != 0 && settings.socks_port == settings.http_port {
            return Err("SOCKS and HTTP ports must differ".to_string());
        }
        if !matches!(
            settings.log_level.as_str(),
            "error" | "warning" | "info" | "debug"
        ) {
            return Err(format!("unknown log level {:?}", settings.log_level));
        }
        if !matches!(settings.bond_mode.as_str(), "per-connection" | "stream") {
            return Err(format!("unknown bond mode {:?}", settings.bond_mode));
        }
        // E72: compression knobs validate like the other enums (fail
        // loud, no partial writes); the slider is a normalized 0–100.
        if !matches!(settings.compression_mode.as_str(), "automatic" | "manual") {
            return Err(format!(
                "unknown compression mode {:?}",
                settings.compression_mode
            ));
        }
        if !matches!(
            settings.compression_algorithm.as_str(),
            "automatic" | "zstd" | "lz4"
        ) {
            return Err(format!(
                "unknown compression algorithm {:?}",
                settings.compression_algorithm
            ));
        }
        if settings.compression_strength > 100 {
            return Err(format!(
                "compression strength must be 0–100 ({})",
                settings.compression_strength
            ));
        }
        if !is_known_merge_policy(&settings.merge_policy) {
            return Err(format!(
                "unknown merge policy {:?} — pick one from the Settings screen",
                settings.merge_policy
            ));
        }
        if parse_http_url(&settings.exit_probe_url).is_none() {
            return Err(format!(
                "exit probe URL must be plain http:// ({:?})",
                settings.exit_probe_url
            ));
        }
        // S19: the speed-test URL lives under the same plain-HTTP rule.
        if parse_http_url(&settings.speed_test_url).is_none() {
            return Err(format!(
                "speed test URL must be plain http:// ({:?})",
                settings.speed_test_url
            ));
        }
        if settings.probe_target.split(':').count() != 2 {
            return Err(format!(
                "probe target must be host:port ({:?})",
                settings.probe_target
            ));
        }
        // These change the LIVE data plane — remember for the restart below
        // (S11: the merge policy too — it drives per-connection spreading
        // AND the stream-bond carrier scheduler now).
        let dataplane_changed = file.settings.socks_port != settings.socks_port
            || file.settings.http_port != settings.http_port
            || file.settings.allow_lan != settings.allow_lan
            || file.settings.bond_mode != settings.bond_mode
            || file.settings.merge_port != settings.merge_port
            || file.settings.merge_policy != settings.merge_policy;
        // E72 (Q2): compression request changes persist WITHOUT
        // auto-reconnect (the GUI shows a pending-reconnect indicator +
        // "Reconnect now") — except turning the master switch OFF on a
        // live stream bond, which reconnects immediately so the UI can
        // never claim OFF while compressed traffic is still flowing.
        // E73 Track C: the gate keys off the LIVE bond snapshot (not
        // the previously persisted flag): if compression was saved ON
        // while disconnected and never negotiated, no reconnect is
        // needed; if it negotiated after the last save, the live state
        // still catches it. Short lock; the snapshot is taken under it
        // (leaf-level locks, no await held).
        let live_comp_state = lock(&self.core.session)
            .as_ref()
            .and_then(|s| s.bond.clone())
            .map(|b| b.compression_snapshot().state);
        let compression_disabled_live = compression_live_disable_needed(
            settings.compression_enabled,
            &settings.bond_mode,
            live_comp_state,
        );
        // Module note 15: `bonded_adapters` belongs to the Adapters screen
        // (`set_bonded_adapters`); a possibly-stale GUI settings copy must
        // never clobber a fresh selection — persist the server-side value.
        // S19: remember the diagnostics + kill-switch transitions to act
        // on them AFTER the (successful) persist below.
        let diagnostics_changed = file.settings.diagnostics != settings.diagnostics;
        let kill_switch_disabled = file.settings.kill_switch && !settings.kill_switch;
        // S21 (feature o): the QoS fair-share scheduler flips LIVE on the
        // attached session — no reconnect (nothing in the data plane
        // changes; the scheduler's enabled flag is atomic).
        let qos_changed = file.settings.qos_fair != settings.qos_fair;
        let recovery_changed = file.settings.auto_reconnect != settings.auto_reconnect;
        // S20 (Copilot round 2): the engines only pick up the debug log
        // level at SPAWN time, so enabling diagnostics while CONNECTED
        // must reconnect — otherwise the file silently misses the engine
        // debug output the UI promises.
        let diag_enabled_live = !file.settings.diagnostics
            && settings.diagnostics
            && self.core.get_state() == ServiceState::Connected;
        // S20: only set when the sink actually started (a failed + reverted
        // enable must NOT trigger the live reconnect below).
        let mut diag_started = false;
        let mut settings = settings;
        settings.bonded_adapters = file.settings.bonded_adapters.clone();
        file.settings = settings.clone();
        file.sync_legacy();
        file.save(&self.core.paths.settings_file())
            .map_err(|e| e.to_string())?;
        if recovery_changed {
            if !settings.auto_reconnect.enabled {
                self.core.cancel_pending_recovery(None);
            }
            self.core.recovery_changed.send_replace(());
        }
        // S19: diagnostics mode transitions (only after a successful save —
        // a rejected settings change never touches the log file).
        if diagnostics_changed {
            if settings.diagnostics {
                let header = self.build_diag_header(&settings);
                match crate::diagnostics::enable(&self.core.paths.log_dir, &header) {
                    Ok(p) => {
                        diag_started = true;
                        self.core.emit(ServiceEvent::LogLine(format!(
                            "INFO  diagnostics mode ON — writing {}",
                            p.display()
                        )));
                    }
                    Err(e) => {
                        // S20 (Copilot round 2): the toggle must not stay
                        // persisted-ON with no sink behind it (the UI
                        // would show the mode enabled while nothing is
                        // written, and a later settings save would skip
                        // the enable because the diff vanished). Revert
                        // the persisted flag and say so.
                        file.settings.diagnostics = false;
                        file.sync_legacy();
                        if let Err(save_err) = file.save(&self.core.paths.settings_file()) {
                            tracing::warn!("reverting the diagnostics toggle failed: {save_err}");
                        }
                        self.core.emit(ServiceEvent::LogLine(format!(
                            "ERROR diagnostics mode could not start: {e} — the toggle was \
                             reverted; fix the cause and enable it again"
                        )));
                        return Err(format!(
                            "diagnostics mode could not start: {e}; the toggle was reverted"
                        ));
                    }
                }
            } else if let Some(p) = crate::diagnostics::disable() {
                self.core.emit(ServiceEvent::LogLine(format!(
                    "INFO  diagnostics mode OFF — file kept at {}",
                    p.display()
                )));
            }
        }
        // File mutations are complete; never hold the std mutex across the
        // disconnect/connect awaits below. A newer replacement may have
        // arrived while the file phase ran — leave all runtime side
        // effects to that newest caller as well.
        let settings_is_current = revision == self.core.settings_revision.load(Ordering::SeqCst);
        drop(_settings_guard);
        if !settings_is_current {
            return Ok(());
        }
        // Reconnect when the LIVE data plane changed, or when diagnostics
        // was enabled on a live session (S20: the engines re-read their
        // log level only at spawn — see diag_enabled_live above). Both
        // AFTER the diagnostics transition so connect_flow sees the new
        // sink state.
        if (dataplane_changed || compression_disabled_live || (diag_enabled_live && diag_started))
            && self.core.get_state() == ServiceState::Connected
        {
            self.core.emit(ServiceEvent::LogLine(if dataplane_changed {
                "data-plane settings changed — reconnecting".into()
            } else if compression_disabled_live {
                "compression OFF — reconnecting so compression stops safely".into()
            } else {
                "diagnostics on — reconnecting so the engines log at debug".into()
            }));
            self.disconnect().await;
            self.connect().await;
        }
        // S21 (feature o): live QoS flip — applies to the attached session
        // immediately (the pump gate re-checks the flag per read) and to
        // every future session through settings.json.
        if qos_changed {
            let sched = lock(&self.core.session)
                .as_ref()
                .and_then(|s| s.server.qos());
            match sched {
                Some(q) => {
                    q.set_enabled(settings.qos_fair);
                    self.core.emit(ServiceEvent::LogLine(if settings.qos_fair {
                        "INFO  QoS fair share ON — no single site/application can hog the bandwidth anymore".into()
                    } else {
                        "INFO  QoS fair share OFF".into()
                    }));
                }
                None => {
                    // No live session: the flag persists; the next connect
                    // attaches a scheduler initialized from settings.json.
                }
            }
        }
        // S19: turning the kill switch off is an explicit escape hatch for
        // an engaged black-hole (the give_up path keeps the proxy blocked
        // while the switch stays on). S20 (Copilot round 2): under the
        // proxy lock, restore-first — ownership and the listener are only
        // released on a successful restore, so a failed escape hatch can
        // be retried instead of stranding a black-holed proxy with no
        // owner.
        if kill_switch_disabled && self.core.get_state() != ServiceState::Connected {
            let _guard = lock(&self.core.proxy_mtx);
            self.core.restore_owned_proxy();
        }
        if autostart_changed {
            let exe = std::env::current_exe()
                .map_err(|e| Error(format!("resolve executable: {e}")))
                .map_err(|e| e.to_string())?;
            if settings.autostart {
                mt_platform::autostart_enable(&exe).map_err(|e| e.to_string())?;
            } else {
                mt_platform::autostart_disable().map_err(|e| e.to_string())?;
            }
        }
        Ok(())
    }

    async fn adapters(&self) -> Vec<AdapterView> {
        let selected = SettingsFile::load(&self.core.paths.settings_file())
            .settings
            .bonded_adapters;
        current_enumeration()
            .into_iter()
            .map(|a| AdapterView {
                selected: selected.contains(&a.id),
                id: a.id,
                name: a.name,
                description: a.description,
                ipv4: a.ipv4.iter().map(|ip| ip.to_string()).collect(),
                ipv6: a.ipv6.iter().map(|ip| ip.to_string()).collect(),
                up: a.up,
                status_known: a.status_known,
                if_type: a.if_type,
            })
            .collect()
    }

    async fn set_bonded_adapters(&self, ids: Vec<String>) -> Result<(), String> {
        // Validate against the CURRENT enumeration: a typo'd or vanished
        // id is a hard error naming the id (the GUI refreshes its list from
        // the same source, so this only fires on races).
        let known = current_enumeration();
        for id in &ids {
            if !known.iter().any(|a| &a.id == id) {
                return Err(format!(
                    "unknown adapter {id:?} — refresh the adapter list and pick again"
                ));
            }
        }
        // Dedupe preserving first-seen order.
        let mut deduped: Vec<String> = Vec::with_capacity(ids.len());
        for id in ids {
            if !deduped.contains(&id) {
                deduped.push(id);
            }
        }
        let _settings_guard = lock(&self.core.settings_mtx);
        let mut file = SettingsFile::load(&self.core.paths.settings_file());
        file.settings.bonded_adapters = deduped;
        file.save(&self.core.paths.settings_file())
            .map_err(|e| e.to_string())?;
        drop(_settings_guard);
        // A live session rides the OLD link set — restart so the new
        // selection takes effect immediately (module note 15). Connecting
        // sessions finish first (their links are already fixed); the next
        // manual connect picks the selection up.
        match self.core.get_state() {
            ServiceState::Connected => {
                self.core.emit(ServiceEvent::LogLine(
                    "bonded adapters changed — reconnecting".into(),
                ));
                self.reconnect().await?;
            }
            ServiceState::Connecting => {
                self.core.emit(ServiceEvent::LogLine(
                    "bonded adapters changed — applies after the pending connect".into(),
                ));
            }
            _ => {}
        }
        Ok(())
    }

    async fn exit_probe(&self) -> Result<ExitInfo, String> {
        // 1. Prefer the LIVE session (the whole point is the tunnel's
        //    egress as the internet sees it, D18). S19: with no live
        //    session, fall back to a TEMPORARY probe tunnel through the
        //    active profile — same exit identity, works while the app is
        //    disconnected, no session left behind.
        //    S20 (Copilot round 2): the live listeners only count when the
        //    session was BUILT from this profile — the active profile can
        //    be switched without reconnecting, and the old tunnel's exit
        //    must never be reported against the new profile's endpoint.
        let store = self.core.load_store_lossy();
        let Some(profile) = store
            .active
            .as_deref()
            .and_then(|id| store.profiles.iter().find(|p| p.id == id))
            .cloned()
        else {
            return Err("no active profile — pick a server first".to_string());
        };
        let socks_addr = self.core.live_socks_for(&profile);
        let settings = SettingsFile::load(&self.core.paths.settings_file());
        let url = settings.settings.exit_probe_url;
        let (host, port, path) =
            parse_http_url(&url).ok_or_else(|| format!("invalid exit probe URL {url:?}"))?;
        // 2. Plain HTTP/1.1 GET through the tunnel (no TLS stack —
        //    zero-dep rule; the client→server leg is REALITY-encrypted
        //    and the payload is only an IP echo).
        let target = TargetAddr {
            host: if let Ok(ip) = host.parse() {
                Host::Ip(ip)
            } else {
                Host::Domain(host.clone())
            },
            port,
        };
        let probe = async {
            let body = if let Some(socks) = socks_addr {
                let outbound = mt_net::Socks5Outbound::new(socks);
                let mut stream = outbound.connect(&target).await?;
                http_get(&mut stream, &host, &path, EXIT_PROBE_MAX_BYTES).await?
            } else {
                let link = temp_link_for(&self.core, &profile)
                    .await
                    .map_err(anyhow::Error::msg)?;
                let mut stream = link.connect(&target).await?;
                http_get(&mut stream, &host, &path, EXIT_PROBE_MAX_BYTES).await?
            };
            Ok::<Vec<u8>, anyhow::Error>(body)
        };
        let body = tokio::time::timeout(EXIT_PROBE_BUDGET, probe)
            .await
            .map_err(|_| "exit probe timed out".to_string())?
            .map_err(|e| format!("exit probe failed: {e}"))?;
        // 3. Parse the identity document.
        let exit = parse_exit_info(&body)?;
        // 4. Direct-exit verdict: the exit IP should BE the profile server.
        //    A domain profile is resolved locally for the comparison.
        let server_endpoint = format!("{}:{}", profile.address, profile.port);
        let direct = exit.exit_ip == profile.address
            || std::net::ToSocketAddrs::to_socket_addrs(&server_endpoint)
                .map(|addrs| {
                    addrs
                        .map(|a| a.ip().to_string())
                        .any(|ip| ip == exit.exit_ip)
                })
                .unwrap_or(false);
        Ok(ExitInfo {
            exit_ip: exit.exit_ip,
            country: exit.country,
            city: exit.city,
            isp: exit.isp,
            asn: exit.asn,
            server_endpoint,
            direct_exit: direct,
            via_temp_tunnel: socks_addr.is_none(),
        })
    }

    async fn speed_test(&self, id: Option<String>) -> Result<SpeedTestInfo, String> {
        // 1. Resolve the target profile: explicit id (or tag), else the
        //    active one.
        let store = self.core.load_store().map_err(|e| e.to_string())?;
        let profile = match id {
            Some(id) => find_profile(&store, &id)
                .cloned()
                .ok_or_else(|| format!("no profile matches {id:?}"))?,
            None => store
                .active
                .as_deref()
                .and_then(|a| store.profiles.iter().find(|p| p.id == a))
                .cloned()
                .ok_or_else(|| "no active profile — pick a server first".to_string())?,
        };
        let settings = SettingsFile::load(&self.core.paths.settings_file());
        let url = settings.settings.speed_test_url;
        let (host, port, path) =
            parse_http_url(&url).ok_or_else(|| format!("invalid speed test URL {url:?}"))?;
        let target = TargetAddr {
            host: if let Ok(ip) = host.parse() {
                Host::Ip(ip)
            } else {
                Host::Domain(host.clone())
            },
            port,
        };
        // 2. The LIVE session only counts when it was BUILT from the
        //    target profile (S20, Copilot round 2 — the active profile can
        //    be switched without reconnecting, so matching on "is the
        //    target the active one" is not enough); otherwise a temporary
        //    tunnel through the target profile.
        let live_socks = self.core.live_socks_for(&profile);
        let via_temp = live_socks.is_none();
        let connect = async {
            Ok::<_, anyhow::Error>(if let Some(socks) = live_socks {
                let outbound = mt_net::Socks5Outbound::new(socks);
                outbound.connect(&target).await?
            } else {
                let link = temp_link_for(&self.core, &profile)
                    .await
                    .map_err(anyhow::Error::msg)?;
                link.connect(&target).await?
            })
        };
        // 3. Download: the clock starts AFTER the connect (tunnel setup —
        //    possibly an engine spawn — must not pollute the rate).
        let connect = tokio::time::timeout(SPEED_TEST_BUDGET, connect)
            .await
            .map_err(|_| "speed test: tunnel setup timed out".to_string())?
            .map_err(|e| format!("speed test: connect failed: {e}"))?;
        let mut stream = connect;
        // The request itself is outside the measurement window too (it is
        // one small write; servers answer after it lands).
        {
            use tokio::io::AsyncWriteExt as _;
            let req = format!(
                "GET {path} HTTP/1.1\r\nHost: {host}\r\nUser-Agent: MultiTunnel/{}\r\nAccept: */*\r\nConnection: close\r\n\r\n",
                env!("CARGO_PKG_VERSION")
            );
            stream
                .write_all(req.as_bytes())
                .await
                .map_err(|e| format!("speed test: request failed: {e}"))?;
        }
        use tokio::io::AsyncReadExt as _;
        let started = Instant::now();
        let mut head = Vec::new();
        let mut total: u64 = 0;
        let mut chunk = vec![0u8; 64 * 1024];
        let mut first = true;
        loop {
            if total >= SPEED_TEST_MAX_BYTES || started.elapsed() >= SPEED_TEST_BUDGET {
                break;
            }
            let read = tokio::time::timeout(SPEED_TEST_STALL, stream.read(&mut chunk)).await;
            let n = match read {
                Ok(Ok(0)) => break,
                Ok(Ok(n)) => n,
                Ok(Err(e)) => {
                    if total > 0 {
                        break; // partial measurement stands
                    }
                    return Err(format!("speed test: read failed: {e}"));
                }
                Err(_) => break, // stall: keep what we have
            };
            // The response head (up to the blank line) is not payload —
            // peel it off the first read(s).
            if first && n > 0 {
                head.extend_from_slice(&chunk[..n]);
                if let Some(split) = find_head_end(&head) {
                    // Body bytes = everything past the head end in the
                    // WHOLE head buffer (the split may sit mid-buffer
                    // when the head straddled reads).
                    total += head.len() as u64 - split as u64;
                    first = false;
                } else if head.len() > SPEED_TEST_MAX_HEAD {
                    // S20 (Copilot round 2): still inside the head past
                    // 64 KiB — no legitimate HTTP head is this big. Cap
                    // INDEPENDENTLY of the payload limit: until the
                    // terminator is found nothing counts toward `total`,
                    // so a header-less byte flood would otherwise grow
                    // this buffer for the whole 30 s budget.
                    return Err(format!(
                        "speed test: malformed response (no header end within {} KiB)",
                        SPEED_TEST_MAX_HEAD / 1024
                    ));
                }
                // Still inside the head (a slow server dribbling headers):
                // keep buffering, nothing counts yet.
            } else {
                total += n as u64;
            }
        }
        if first && !head.is_empty() {
            // The server closed before a complete head — nothing measured.
            return Err("speed test: no usable response (connection closed early)".into());
        }
        if total == 0 {
            return Err("speed test: no data received".into());
        }
        // Reject obvious HTTP errors (a captive portal answering 302/407
        // would otherwise measure as "throughput").
        let head_text = String::from_utf8_lossy(&head);
        if let Some(status) = head_text.lines().next() {
            let code = status.split_whitespace().nth(1).unwrap_or("");
            if let Ok(code) = code.parse::<u16>() {
                if code >= 400 {
                    return Err(format!("speed test: server answered {code} ({status})"));
                }
            }
        }
        let seconds = started.elapsed().as_secs_f64().max(0.001);
        let mbps = total as f64 * 8.0 / seconds / 1_000_000.0;
        Ok(SpeedTestInfo {
            mbps,
            mbytes: total as f64 / (1024.0 * 1024.0),
            seconds,
            profile_tag: profile.tag.clone(),
            via_temp_tunnel: via_temp,
        })
    }

    /// S22: the UPLOAD half of the speed test — POST a fixed-size payload
    /// through the tunnel and report the send rate. Same profile/tunnel
    /// selection and caps as `speed_test`; the clock starts AFTER the
    /// connect (tunnel setup must not pollute the rate), the request head
    /// is outside the measurement window, and a budget/stall-truncated
    /// run stands as a partial measurement exactly like the download side.
    async fn speed_test_upload(&self, id: Option<String>) -> Result<SpeedTestInfo, String> {
        // 1. Resolve the target profile: explicit id (or tag), else the
        //    active one.
        let store = self.core.load_store().map_err(|e| e.to_string())?;
        let profile = match id {
            Some(id) => find_profile(&store, &id)
                .cloned()
                .ok_or_else(|| format!("no profile matches {id:?}"))?,
            None => store
                .active
                .as_deref()
                .and_then(|a| store.profiles.iter().find(|p| p.id == a))
                .cloned()
                .ok_or_else(|| "no active profile — pick a server first".to_string())?,
        };
        let settings = SettingsFile::load(&self.core.paths.settings_file());
        let url = settings.settings.speed_test_upload_url;
        let (host, port, path) =
            parse_http_url(&url).ok_or_else(|| format!("invalid upload test URL {url:?}"))?;
        let target = TargetAddr {
            host: if let Ok(ip) = host.parse() {
                Host::Ip(ip)
            } else {
                Host::Domain(host.clone())
            },
            port,
        };
        // 2. Live session only when BUILT from the target profile (the
        //    S20 rule the download side carries); otherwise a temporary
        //    tunnel through the target profile.
        let live_socks = self.core.live_socks_for(&profile);
        let via_temp = live_socks.is_none();
        let connect = async {
            Ok::<_, anyhow::Error>(if let Some(socks) = live_socks {
                let outbound = mt_net::Socks5Outbound::new(socks);
                outbound.connect(&target).await?
            } else {
                let link = temp_link_for(&self.core, &profile)
                    .await
                    .map_err(anyhow::Error::msg)?;
                link.connect(&target).await?
            })
        };
        let connect = tokio::time::timeout(SPEED_TEST_BUDGET, connect)
            .await
            .map_err(|_| "upload speed test: tunnel setup timed out".to_string())?
            .map_err(|e| format!("upload speed test: connect failed: {e}"))?;
        let mut stream = connect;
        // The request head (with the announced Content-Length) is outside
        // the measurement window too.
        {
            use tokio::io::AsyncWriteExt as _;
            let req = format!(
                "POST {path} HTTP/1.1\r\nHost: {host}\r\nUser-Agent: MultiTunnel/{}\r\nAccept: */*\r\nContent-Type: application/octet-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                env!("CARGO_PKG_VERSION"),
                SPEED_TEST_UPLOAD_BYTES
            );
            stream
                .write_all(req.as_bytes())
                .await
                .map_err(|e| format!("upload speed test: request failed: {e}"))?;
        }
        use tokio::io::AsyncWriteExt as _;
        let started = Instant::now();
        let chunk = vec![b'x'; 64 * 1024];
        let mut total: u64 = 0;
        let mut budget_hit = false;
        while total < SPEED_TEST_UPLOAD_BYTES {
            if started.elapsed() >= SPEED_TEST_BUDGET {
                budget_hit = true;
                break;
            }
            let left = (SPEED_TEST_UPLOAD_BYTES - total) as usize;
            let n = left.min(chunk.len());
            let write = tokio::time::timeout(SPEED_TEST_STALL, stream.write_all(&chunk[..n])).await;
            match write {
                Ok(Ok(())) => total += n as u64,
                Ok(Err(e)) => {
                    if total > 0 {
                        break; // partial measurement stands
                    }
                    return Err(format!("upload speed test: write failed: {e}"));
                }
                Err(_) => break, // stall: keep what we have
            }
        }
        if total == 0 {
            return Err("upload speed test: no data sent".into());
        }
        // When the payload completed cleanly we can afford the status
        // guard (a captive portal answering 302/407 must not measure as
        // "throughput"). A budget/stall-truncated run stands as a partial
        // measurement — the server may never answer a truncated body.
        if !budget_hit && total >= SPEED_TEST_UPLOAD_BYTES {
            use tokio::io::AsyncReadExt as _;
            let mut head = Vec::new();
            let mut buf = vec![0u8; 4096];
            loop {
                match tokio::time::timeout(SPEED_TEST_STALL, stream.read(&mut buf)).await {
                    Ok(Ok(0)) | Err(_) => break,
                    Ok(Ok(n)) => {
                        head.extend_from_slice(&buf[..n]);
                        if find_head_end(&head).is_some() {
                            break;
                        }
                        if head.len() > SPEED_TEST_MAX_HEAD {
                            return Err(format!(
                                "upload speed test: malformed response (no header end within {} KiB)",
                                SPEED_TEST_MAX_HEAD / 1024
                            ));
                        }
                    }
                    Ok(Err(e)) => {
                        return Err(format!("upload speed test: read failed: {e}"));
                    }
                }
            }
            let head_text = String::from_utf8_lossy(&head);
            if let Some(status) = head_text.lines().next() {
                let code = status.split_whitespace().nth(1).unwrap_or("");
                if let Ok(code) = code.parse::<u16>() {
                    if code >= 400 {
                        return Err(format!(
                            "upload speed test: server answered {code} ({status})"
                        ));
                    }
                }
            }
        }
        let seconds = started.elapsed().as_secs_f64().max(0.001);
        let mbps = total as f64 * 8.0 / seconds / 1_000_000.0;
        Ok(SpeedTestInfo {
            mbps,
            mbytes: total as f64 / (1024.0 * 1024.0),
            seconds,
            profile_tag: profile.tag.clone(),
            via_temp_tunnel: via_temp,
        })
    }

    async fn profile_details(&self, id: &str) -> Result<ProfileDetails, String> {
        let store = self.core.load_store().map_err(|e| e.to_string())?;
        let p = find_profile(&store, id).ok_or_else(|| format!("no profile matches {id:?}"))?;
        Ok(details_of(p))
    }

    async fn update_profile(&self, id: &str, edit: ProfileDetails) -> Result<ProfileView, String> {
        let _lifecycle = self.core.lifecycle.lock().await;
        let _store_guard = lock(&self.core.store_mtx); // S21 H3 serialization
        let mut store = self.core.load_store().map_err(|e| e.to_string())?;
        let target = find_profile(&store, id)
            .ok_or_else(|| format!("no profile matches {id:?}"))?
            .id
            .clone();
        let original = store
            .profiles
            .iter()
            .find(|p| p.id == target)
            .cloned()
            .expect("find_profile just matched");
        // Apply the edits (trim; validate the primitives the engine will
        // need — a save that would break the profile fails loud here).
        let mut updated = original.clone();
        let tag = edit.tag.trim().to_string();
        if tag.is_empty() {
            return Err("name cannot be empty".to_string());
        }
        updated.tag = tag;
        updated.remark = edit.remark.trim().to_string();
        let address = edit.address.trim().to_string();
        if address.is_empty() {
            return Err("server address cannot be empty".to_string());
        }
        updated.address = address;
        updated.port = edit
            .port
            .trim()
            .parse::<u16>()
            .map_err(|_| format!("port must be a number 1-65535 ({:?})", edit.port))?;
        // S20 (Copilot round 2): u16::parse happily accepts 0, but a
        // server port of 0 is meaningless (imported links reject it; the
        // engine would only fail later at connect time).
        if updated.port == 0 {
            return Err(format!(
                "port 0 is not a valid server port ({:?}) — use 1-65535",
                edit.port
            ));
        }
        let identity = edit.identity.trim().to_string();
        if identity.is_empty() {
            return Err("identity (UUID/password) cannot be empty".to_string());
        }
        updated.identity = identity;
        // Security-layer fields only apply to a REALITY profile (the dialog
        // hides them otherwise; stale values never overwrite the store).
        if let Security::Reality {
            sni,
            fingerprint,
            public_key,
            short_id,
            spider_x,
        } = &mut updated.security
        {
            *sni = edit.sni.trim().to_string();
            *fingerprint = edit.fingerprint.trim().to_string();
            *public_key = edit.public_key.trim().to_string();
            *short_id = edit.short_id.trim().to_string();
            let spider = edit.spider_x.trim().to_string();
            *spider_x = (!spider.is_empty()).then_some(spider);
        }
        // Capability regression check: if the ORIGINAL could drive the
        // engine, the edited one must still be able to (fail loud BEFORE
        // the save; a profile that never could connect may be edited
        // freely — its inability predates the edit). S20 (Copilot round
        // 2): for convertible profiles the edited REALITY material gets
        // the SAME structural validation the link parser enforces — an
        // empty SNI, a wrong-length/non-base64url public key or an
        // invalid short ID must not silently reach the Xray config.
        if endpoint_from_profile(&original).is_ok() {
            endpoint_from_profile(&updated).map_err(|e| e.to_string())?;
            if let Security::Reality {
                sni,
                fingerprint: _,
                public_key,
                short_id,
                spider_x: _,
            } = &updated.security
            {
                if sni.is_empty() {
                    return Err("sni cannot be empty (the REALITY serverName)".to_string());
                }
                if public_key.len() != 43 || !public_key.bytes().all(crate::vless::is_base64url) {
                    return Err(format!(
                        "public key must be 43 unpadded base64url characters \
                         (a 32-byte X25519 key); got {}",
                        public_key.len()
                    ));
                }
                if short_id.len() > 16 || !short_id.bytes().all(|c| c.is_ascii_hexdigit()) {
                    return Err(format!(
                        "short id must be empty or 1-16 hex characters; got {}",
                        short_id.len()
                    ));
                }
            }
        }
        if !store.update(&target, updated.clone()) {
            return Err(format!("no profile matches {id:?}"));
        }
        self.core.save_store(&store).map_err(|e| e.to_string())?;
        let active = store.active.as_deref() == Some(target.as_str());
        if active && self.core.get_state() == ServiceState::Connected {
            self.core.emit(ServiceEvent::LogLine(
                "INFO  the active server was edited — reconnect to apply".into(),
            ));
        }
        Ok(view_of(&updated, active))
    }

    async fn diagnostics_path(&self) -> Option<String> {
        crate::diagnostics::path().map(|p| p.display().to_string())
    }

    async fn log_dir(&self) -> String {
        self.core.paths.log_dir.display().to_string()
    }

    fn events(&self) -> broadcast::Receiver<ServiceEvent> {
        self.core.events.subscribe()
    }
}

/// S19: find the end of the HTTP response head (`\r\n\r\n`), returning the
/// byte offset where the BODY starts (i.e. the index just past the blank
/// line). `None` while the head is incomplete.
fn find_head_end(buf: &[u8]) -> Option<usize> {
    buf.windows(4).position(|w| w == b"\r\n\r\n").map(|i| i + 4)
}

/// S19: plain HTTP/1.1 GET over an established stream, capped: reads to
/// EOF or `max_bytes` (whichever first). Shared by the exit probe (live +
/// temp-tunnel variants) — the speed test keeps its own loop because it
/// needs byte/time accounting the probe does not.
async fn http_get(
    stream: &mut mt_net::ProxyStream,
    host: &str,
    path: &str,
    max_bytes: u64,
) -> anyhow::Result<Vec<u8>> {
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
    let req = format!(
        "GET {path} HTTP/1.1\r\nHost: {host}\r\nUser-Agent: MultiTunnel/{}\r\nAccept: */*\r\nConnection: close\r\n\r\n",
        env!("CARGO_PKG_VERSION")
    );
    stream.write_all(req.as_bytes()).await?;
    let mut buf = Vec::new();
    let mut chunk = vec![0u8; 16 * 1024];
    loop {
        if buf.len() as u64 >= max_bytes {
            break;
        }
        let n = stream.read(&mut chunk).await?;
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&chunk[..n]);
    }
    Ok(buf)
}

/// The parsed exit-identity document (the ip-api.com JSON shape).
struct ExitDoc {
    exit_ip: String,
    country: String,
    city: String,
    isp: String,
    asn: String,
}

/// S19: body → [`ExitDoc`] (shared by the live and temp-tunnel probe
/// paths; factored out of the old inline parsing).
fn parse_exit_info(body: &[u8]) -> Result<ExitDoc, String> {
    let text = String::from_utf8_lossy(body);
    let payload = text
        .split_once("\r\n\r\n")
        .map(|(_, b)| b)
        .unwrap_or(text.as_ref());
    let json: serde_json::Value = serde_json::from_str(payload.trim_start_matches('\u{feff}'))
        .map_err(|e| format!("exit probe response not JSON: {e}"))?;
    let field = |k: &str| {
        json.get(k)
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string()
    };
    let exit_ip = field("query");
    if exit_ip.is_empty() {
        return Err("exit probe response carried no IP".to_string());
    }
    Ok(ExitDoc {
        exit_ip,
        country: field("country"),
        city: field("city"),
        isp: field("isp"),
        asn: field("as"),
    })
}

/// S19: build a one-shot link for `profile` (offline probes: exit-IP,
/// speed test). Mirrors `test_latency`'s factory use — engines spawn
/// lazily and die with the returned Arcs. With several bonded adapters
/// the FIRST link (the top-priority adapter) carries the probe — S20
/// (Copilot round 2): `engine_specs_for` preserves the user's priority
/// order, and `pop()` used to silently select the LAST (lowest-priority)
/// link instead.
async fn temp_link_for(core: &Core, profile: &Profile) -> Result<Arc<dyn Outbound>, String> {
    let settings = SettingsFile::load(&core.paths.settings_file());
    let bonded = resolve_bonded(&settings.settings.bonded_adapters, &current_enumeration());
    if bonded.is_empty() && !settings.settings.bonded_adapters.is_empty() {
        return Err(NO_SELECTED_ADAPTER.into());
    }
    let links = core
        .factory
        .build(profile, &bonded)
        .await
        .map_err(|e| e.to_string())?;
    links
        .into_iter()
        .next()
        .ok_or_else(|| "link factory produced no links".to_string())
}

/// S19: [`Profile`] → the Edit dialog's material (credential fields
/// included by necessity; the dialog is the only consumer).
fn details_of(p: &Profile) -> ProfileDetails {
    let (security, sni, fingerprint, public_key, short_id, spider_x) = match &p.security {
        Security::Reality {
            sni,
            fingerprint,
            public_key,
            short_id,
            spider_x,
        } => (
            "reality",
            sni.clone(),
            fingerprint.clone(),
            public_key.clone(),
            short_id.clone(),
            spider_x.clone().unwrap_or_default(),
        ),
        Security::Tls { sni, .. } => (
            "tls",
            sni.clone().unwrap_or_default(),
            String::new(),
            String::new(),
            String::new(),
            String::new(),
        ),
        Security::None => (
            "none",
            String::new(),
            String::new(),
            String::new(),
            String::new(),
            String::new(),
        ),
    };
    ProfileDetails {
        id: p.id.clone(),
        tag: p.tag.clone(),
        remark: p.remark.clone(),
        protocol: protocol_name(p.protocol).to_string(),
        address: p.address.clone(),
        port: p.port.to_string(),
        identity: p.identity.clone(),
        security: security.to_string(),
        sni,
        fingerprint,
        public_key,
        short_id,
        spider_x,
    }
}

/// S19: [`Profile`] → the GUI list row (single mapping for profiles(),
/// import_link() and update_profile()).
fn view_of(p: &Profile, active: bool) -> ProfileView {
    ProfileView {
        active,
        id: p.id.clone(),
        tag: p.tag.clone(),
        protocol: protocol_name(p.protocol).to_string(),
        endpoint: format!("{}:{}", p.address, p.port),
        remark: p.remark.clone(),
    }
}

impl RealService {
    /// S19: the redacted diagnostics header — everything a support
    /// conversation needs, nothing it must not (D9: no uuid, no password,
    /// no public key values).
    fn build_diag_header(&self, settings: &SettingsView) -> String {
        let mut out = String::new();
        out.push_str(&format!(
            "MultiTunnel {} diagnostics — {} ({} {})\n",
            env!("CARGO_PKG_VERSION"),
            fmt_utc(SystemTime::now()),
            std::env::consts::OS,
            std::env::consts::ARCH
        ));
        out.push_str("=== settings (no credentials live here) ===\n");
        out.push_str(&format!(
            "merge_policy={} bond_mode={} socks_port={} http_port={} allow_lan={} \
             system_proxy={} kill_switch={} log_level={}\n",
            settings.merge_policy,
            settings.bond_mode,
            settings.socks_port,
            settings.http_port,
            settings.allow_lan,
            settings.system_proxy,
            settings.kill_switch,
            settings.log_level
        ));
        out.push_str(&format!(
            "probe_target={} exit_probe_url={} speed_test_url={} speed_test_upload_url={}\n",
            settings.probe_target,
            redact_url(&settings.exit_probe_url),
            redact_url(&settings.speed_test_url),
            redact_url(&settings.speed_test_upload_url)
        ));
        let store = self.core.load_store_lossy();
        out.push_str("=== profiles (endpoints only — ids/secrets redacted) ===\n");
        for p in &store.profiles {
            let active = if store.active.as_deref() == Some(p.id.as_str()) {
                " [active]"
            } else {
                ""
            };
            out.push_str(&format!(
                "{} {}/{}:{}{}\n",
                p.tag,
                protocol_name(p.protocol),
                p.address,
                p.port,
                active
            ));
        }
        out.push_str("=== bonded adapters ===\n");
        out.push_str(&format!("{:?}\n", settings.bonded_adapters));
        out.push_str("=== events (GUI log lines + tracing/engine output) ===");
        out
    }
}

/// Find a profile by id first, then by tag (decision #11).
fn find_profile<'a>(store: &'a ProfileStore, id_or_tag: &str) -> Option<&'a Profile> {
    store
        .profiles
        .iter()
        .find(|p| p.id == id_or_tag)
        .or_else(|| store.profiles.iter().find(|p| p.tag == id_or_tag))
}

// ---------------------------------------------------------------------------
// Tests: the state machine against the REAL crates with a FAKE link. No
// engine binary is ever spawned (the LinkFactory seam keeps ManagedEngine out
// of this surface); all networking stays on 127.0.0.1 ephemeral ports.
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use mt_net::{Socks5Outbound, TargetAddr};
    use std::net::SocketAddr;

    /// Synthetic REALITY vector from harness/CONTRACTS-S6.md (D9-safe).
    const VLESS_REALITY: &str = "vless://aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee@203.0.113.10:443?security=reality&sni=tunnel.example.org&fp=chrome&pbk=0123456789_-ABCDEFGHIJKLMNOPQRSTUVWXYZabcde&sid=0123abcd&type=tcp&flow=xtls-rprx-vision#synthetic-reality";

    fn scratch(label: &str) -> ServicePaths {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let base =
            std::env::temp_dir().join(format!("mt-w3-{label}-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(&base).expect("scratch dir");
        ServicePaths {
            config_dir: base.join("config"),
            state_dir: base.join("state"),
            log_dir: base.join("logs"),
        }
    }

    /// A loopback echo server: every byte received is sent back.
    async fn spawn_echo() -> SocketAddr {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind echo");
        let addr = listener.local_addr().expect("echo addr");
        tokio::spawn(async move {
            loop {
                let Ok((stream, _)) = listener.accept().await else {
                    break;
                };
                tokio::spawn(async move {
                    let (mut r, mut w) = stream.into_split();
                    let _ = tokio::io::copy(&mut r, &mut w).await;
                });
            }
        });
        addr
    }

    /// Fake link: always dials the loopback echo server (regardless of the
    /// requested target — this is a data-plane smoke, not routing fidelity).
    struct FakeLink {
        name: &'static str,
        echo: SocketAddr,
    }

    #[async_trait::async_trait]
    impl Outbound for FakeLink {
        fn name(&self) -> &str {
            self.name
        }
        async fn connect(&self, _target: &TargetAddr) -> anyhow::Result<mt_net::ProxyStream> {
            let s = tokio::net::TcpStream::connect(self.echo).await?;
            Ok(Box::new(s))
        }
        async fn probe(&self, _target: &TargetAddr) -> anyhow::Result<Duration> {
            let started = Instant::now();
            tokio::net::TcpStream::connect(self.echo).await?;
            Ok(started.elapsed())
        }
    }

    struct FakeFactory {
        echo: SocketAddr,
        fail: bool,
    }

    #[async_trait::async_trait]
    impl LinkFactory for FakeFactory {
        async fn build(
            &self,
            _profile: &Profile,
            bonded: &[BondedAdapter],
        ) -> anyhow::Result<Vec<Arc<dyn Outbound>>> {
            if self.fail {
                anyhow::bail!("no engine available (synthetic factory failure)");
            }
            // Bonding fidelity: one fake link per bonded adapter, named
            // like the real factory would (empty selection → one link).
            if bonded.is_empty() {
                return Ok(vec![Arc::new(FakeLink {
                    name: "fake-0",
                    echo: self.echo,
                })]);
            }
            Ok(bonded
                .iter()
                .map(|a| {
                    Arc::new(FakeLinkNamed {
                        name: format!("fake [{}]", a.name),
                        echo: self.echo,
                    }) as Arc<dyn Outbound>
                })
                .collect())
        }
    }

    /// E103 (L3) regression fake: a working link that carries a fixed,
    /// non-sensitive recovery hint via the Outbound trait, so the status
    /// hint-mapping can be asserted deterministically (baseline returned None).
    struct HintedLink {
        name: String,
        echo: SocketAddr,
        hint: &'static str,
    }

    #[async_trait::async_trait]
    impl Outbound for HintedLink {
        fn name(&self) -> &str {
            &self.name
        }
        fn recovery_hint(&self) -> Option<&'static str> {
            Some(self.hint)
        }
        async fn connect(&self, _target: &TargetAddr) -> anyhow::Result<mt_net::ProxyStream> {
            let s = tokio::net::TcpStream::connect(self.echo).await?;
            Ok(Box::new(s))
        }
        async fn probe(&self, _target: &TargetAddr) -> anyhow::Result<Duration> {
            let started = Instant::now();
            tokio::net::TcpStream::connect(self.echo).await?;
            Ok(started.elapsed())
        }
    }

    struct HintedFactory {
        echo: SocketAddr,
        hint: &'static str,
    }

    #[async_trait::async_trait]
    impl LinkFactory for HintedFactory {
        async fn build(
            &self,
            _profile: &Profile,
            bonded: &[BondedAdapter],
        ) -> anyhow::Result<Vec<Arc<dyn Outbound>>> {
            if bonded.is_empty() {
                return Ok(vec![Arc::new(HintedLink {
                    name: "hint-link".to_string(),
                    echo: self.echo,
                    hint: self.hint,
                })]);
            }
            Ok(bonded
                .iter()
                .enumerate()
                .map(|(i, a)| {
                    Arc::new(HintedLink {
                        name: format!("hint-link-{i}-[{}]", a.name),
                        echo: self.echo,
                        hint: self.hint,
                    }) as Arc<dyn Outbound>
                })
                .collect())
        }
    }

    struct RecoveryFactory {
        online: Arc<AtomicBool>,
        calls: Mutex<Vec<tokio::time::Instant>>,
    }

    struct RecoveryLink(Arc<AtomicBool>);

    #[async_trait::async_trait]
    impl Outbound for RecoveryLink {
        fn name(&self) -> &str {
            "simulated connectivity"
        }

        async fn connect(&self, _: &TargetAddr) -> anyhow::Result<mt_net::ProxyStream> {
            anyhow::bail!("fixture supports only health probes")
        }

        async fn probe(&self, _: &TargetAddr) -> anyhow::Result<Duration> {
            anyhow::ensure!(self.0.load(Ordering::SeqCst), "fixture offline");
            Ok(Duration::from_millis(1))
        }
    }

    #[async_trait::async_trait]
    impl LinkFactory for RecoveryFactory {
        async fn build(
            &self,
            _: &Profile,
            _: &[BondedAdapter],
        ) -> anyhow::Result<Vec<Arc<dyn Outbound>>> {
            lock(&self.calls).push(tokio::time::Instant::now());
            tokio::time::sleep(Duration::from_secs(2)).await;
            Ok(vec![Arc::new(RecoveryLink(Arc::clone(&self.online)))])
        }
    }

    async fn recovery_fixture(
        name: &str,
        max_attempts: u16,
        unlimited: bool,
    ) -> (RealService, Arc<RecoveryFactory>, String) {
        let paths = scratch(name);
        write_settings(&paths, 9, false);
        let factory = Arc::new(RecoveryFactory {
            online: Arc::new(AtomicBool::new(true)),
            calls: Mutex::new(Vec::new()),
        });
        let svc = RealService::with(paths, factory.clone());
        let profile = svc.import_link(VLESS_REALITY).await.expect("import");
        svc.set_active_profile(&profile.id).await.expect("select");
        let mut settings = svc.settings().await;
        settings.auto_reconnect.max_attempts = max_attempts;
        settings.auto_reconnect.unlimited = unlimited;
        svc.set_settings(settings).await.expect("save");
        (svc, factory, profile.id)
    }

    async fn wait_phase(svc: &RealService, phase: RecoveryPhase) -> RecoveryStatus {
        tokio::time::timeout(Duration::from_secs(120), async {
            loop {
                let status = svc.status().await.recovery;
                if status.phase == phase {
                    return status;
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        })
        .await
        .expect("recovery phase reached")
    }

    #[tokio::test(start_paused = true)]
    async fn recovery_fixed_delay_counts_completed_failure_time_and_exhausts() {
        let (svc, factory, profile_id) = recovery_fixture("retry-fixed", 3, false).await;
        factory.online.store(false, Ordering::SeqCst);
        svc.core.set_state(ServiceState::Failed);
        let generation = lock(&svc.core.recovery).generation;
        RealService::schedule_recovery(Arc::clone(&svc.core), profile_id.clone(), generation);
        RealService::schedule_recovery(Arc::clone(&svc.core), profile_id.clone(), generation);
        assert_eq!(wait_phase(&svc, RecoveryPhase::Waiting).await.attempts, 0);
        let done = wait_phase(&svc, RecoveryPhase::Exhausted).await;
        assert_eq!((done.attempts, done.limit), (3, Some(3)));
        let calls = lock(&factory.calls);
        assert_eq!(calls.len(), 3);
        for pair in calls.windows(2) {
            assert!(pair[1] - pair[0] >= Duration::from_secs(17));
            assert!(pair[1] - pair[0] < Duration::from_secs(18));
        }
        assert_eq!(
            svc.core.load_store_lossy().active.as_deref(),
            Some(profile_id.as_str())
        );
    }

    #[tokio::test(start_paused = true)]
    async fn recovery_retry_now_and_cancel_in_flight_preserve_proxy_and_profile() {
        let (svc, factory, profile_id) = recovery_fixture("retry-cancel", 1, true).await;
        let mut settings = svc.settings().await;
        settings.kill_switch = true;
        svc.set_settings(settings).await.expect("save kill switch");
        svc.core.sysproxy_set.store(true, Ordering::SeqCst);
        let (stop, _) = tokio::sync::watch::channel(false);
        give_up(&svc.core, &stop).await;
        let blocked = lock(&svc.core.proxy.endpoint)
            .clone()
            .expect("blocking proxy");
        let generation = lock(&svc.core.recovery).generation;
        RealService::schedule_recovery(Arc::clone(&svc.core), profile_id.clone(), generation);
        let waiting = wait_phase(&svc, RecoveryPhase::Waiting).await;
        assert_eq!(waiting.limit, None);
        let started = tokio::time::Instant::now();
        svc.retry_now(waiting.generation).await;
        wait_phase(&svc, RecoveryPhase::Retrying).await;
        assert!(started.elapsed() < Duration::from_secs(2));
        svc.cancel_recovery(waiting.generation).await;
        {
            let _lifecycle = svc.core.lifecycle.lock().await;
            assert!(svc.session_addrs().0.is_none());
            assert_eq!(svc.core.get_state(), ServiceState::Failed);
        }
        assert_eq!(lock(&factory.calls).len(), 1);
        assert_eq!(
            lock(&svc.core.proxy.endpoint).as_deref(),
            Some(blocked.as_str())
        );
        assert_eq!(
            svc.core.load_store_lossy().active.as_deref(),
            Some(profile_id.as_str())
        );
        svc.disconnect().await;
        assert!(lock(&svc.core.proxy.endpoint).is_none());
    }

    #[tokio::test]
    async fn unreadable_proxy_policy_and_failed_handoff_keep_owned_protection() {
        let (svc, _, _) = recovery_fixture("proxy-failed-handoff", 1, false).await;
        let path = svc.core.paths.settings_file();
        let mut file = SettingsFile::load(&path);
        file.settings.system_proxy = true;
        file.settings.kill_switch = true;
        file.save(&path).expect("valid settings");
        std::fs::write(&path, "{invalid").expect("corrupt fixture");
        svc.core.proxy.snapshot_exists.store(true, Ordering::SeqCst);
        *lock(&svc.core.proxy.endpoint) = Some("previous blocking endpoint".into());
        let unreadable = SettingsFile::load(&path);
        svc.core.recover_proxy_snapshot(&unreadable);
        assert_eq!(
            lock(&svc.core.proxy.endpoint).as_deref(),
            Some("previous blocking endpoint")
        );
        assert!(svc.core.sysproxy_set.load(Ordering::SeqCst));
        let (stop, _) = tokio::sync::watch::channel(false);
        give_up(&svc.core, &stop).await;
        let blocked = lock(&svc.core.proxy.endpoint)
            .clone()
            .expect("blocking endpoint");
        assert!(svc.status().await.recovery.system_proxy_blocked);
        let listener = "127.0.0.1:11555".parse().unwrap();
        assert!(svc
            .core
            .handoff_proxy(&SettingsFile::load(&path), true, Some(listener))
            .is_err());
        file.save(&path).expect("repair settings");
        svc.core.proxy.reject_set.store(true, Ordering::SeqCst);
        assert!(svc.core.handoff_proxy(&file, true, Some(listener)).is_err());
        assert_eq!(
            lock(&svc.core.proxy.endpoint).as_deref(),
            Some(blocked.as_str())
        );
        assert!(svc.status().await.recovery.system_proxy_blocked);
        svc.core.proxy.reject_set.store(false, Ordering::SeqCst);
        svc.core
            .handoff_proxy(&file, true, Some(listener))
            .expect("successful handoff");
        assert!(!svc.status().await.recovery.system_proxy_blocked);
        svc.disconnect().await;
    }

    #[tokio::test(start_paused = true)]
    async fn recovery_rebuilds_same_profile_after_simulated_long_sessions() {
        let (svc, factory, profile_id) = recovery_fixture("retry-endurance", 1, false).await;
        svc.connect().await;
        assert_eq!(svc.core.get_state(), ServiceState::Connected);
        let start = tokio::time::Instant::now();
        for (index, hours) in [12, 15, 24, 48, 72].into_iter().enumerate() {
            let checkpoint = start + Duration::from_secs(hours * 3600);
            tokio::time::advance(checkpoint - tokio::time::Instant::now()).await;
            tokio::time::sleep(Duration::from_secs(6)).await;
            factory.online.store(false, Ordering::SeqCst);
            let waiting = wait_phase(&svc, RecoveryPhase::Waiting).await;
            assert_eq!(
                waiting.attempts, 0,
                "stable session replenishes budget at {hours}h"
            );
            assert!(
                lock(&svc.core.session).is_none(),
                "failed session is already joined"
            );
            factory.online.store(true, Ordering::SeqCst);
            svc.retry_now(waiting.generation).await;
            wait_phase(&svc, RecoveryPhase::Idle).await;
            assert_eq!(svc.core.get_state(), ServiceState::Connected);
            assert_eq!(svc.status().await.restarts, (index + 2) as u32);
            assert_eq!(
                svc.core.load_store_lossy().active.as_deref(),
                Some(profile_id.as_str())
            );
        }
        svc.disconnect().await;
    }

    #[tokio::test(start_paused = true)]
    async fn recovery_profile_switch_cancels_wait_and_ignores_obsolete_controls() {
        let (svc, factory, old_profile) = recovery_fixture("retry-profile", 3, false).await;
        let url = VLESS_REALITY.replace("203.0.113.10", "203.0.113.11");
        let new_profile = svc.import_link(&url).await.expect("second profile").id;
        assert_ne!(new_profile, old_profile);
        svc.core.set_state(ServiceState::Failed);
        let generation = lock(&svc.core.recovery).generation;
        RealService::schedule_recovery(Arc::clone(&svc.core), old_profile, generation);
        let old = wait_phase(&svc, RecoveryPhase::Waiting).await;
        svc.set_active_profile(&new_profile).await.expect("switch");
        svc.retry_now(old.generation).await;
        tokio::time::sleep(Duration::from_secs(20)).await;
        assert!(lock(&factory.calls).is_empty());
        assert_eq!(svc.status().await.recovery.phase, RecoveryPhase::Idle);
        svc.connect().await;
        let active = lock(&svc.core.session)
            .as_ref()
            .expect("session")
            .profile_id
            .clone();
        assert_eq!(active, new_profile);
        svc.disconnect().await;
    }

    #[tokio::test]
    async fn unavailable_selected_adapter_never_starts_an_unpinned_engine() {
        let (svc, factory, _) = recovery_fixture("adapter-absent", 3, false).await;
        let path = svc.core.paths.settings_file();
        let mut file = SettingsFile::load(&path);
        file.settings.bonded_adapters = vec!["unavailable-test-adapter".into()];
        file.save(&path).expect("fixture settings");
        svc.connect().await;
        let status = svc.status().await;
        assert_eq!(status.state, ServiceState::Failed);
        assert_eq!(
            status.recovery.last_failure.as_deref(),
            Some(NO_SELECTED_ADAPTER)
        );
        assert!(lock(&factory.calls).is_empty());
        assert!(svc.session_addrs().0.is_none());
    }

    /// FakeLink variant with an owned name (bonded links are named after
    /// adapters, which are runtime strings).
    struct FakeLinkNamed {
        name: String,
        echo: SocketAddr,
    }

    #[async_trait::async_trait]
    impl Outbound for FakeLinkNamed {
        fn name(&self) -> &str {
            &self.name
        }
        async fn connect(&self, _target: &TargetAddr) -> anyhow::Result<mt_net::ProxyStream> {
            let s = tokio::net::TcpStream::connect(self.echo).await?;
            Ok(Box::new(s))
        }
        async fn probe(&self, _target: &TargetAddr) -> anyhow::Result<Duration> {
            let started = Instant::now();
            tokio::net::TcpStream::connect(self.echo).await?;
            Ok(started.elapsed())
        }
    }

    /// E76 Incident B: synthetic link factory with a configurable health
    /// pattern. Alive links dial the loopback echo/exit server; dead links
    /// dial a closed port (probe/connect refused). Always returns 3 links
    /// so the degraded / all-dead paths are deterministic. (Test fake —
    /// ignores the real bonded-adapter count.)
    struct PatternFactory {
        echo: SocketAddr,
        dead: SocketAddr,
        alive: [bool; 3],
    }

    #[async_trait::async_trait]
    impl LinkFactory for PatternFactory {
        async fn build(
            &self,
            _profile: &Profile,
            _bonded: &[BondedAdapter],
        ) -> anyhow::Result<Vec<Arc<dyn Outbound>>> {
            Ok((0..3)
                .map(|i| {
                    let echo = if self.alive[i] { self.echo } else { self.dead };
                    Arc::new(FakeLink {
                        name: Box::leak(format!("fake-{i}").into_boxed_str()),
                        echo,
                    }) as Arc<dyn Outbound>
                })
                .collect())
        }
    }

    /// A closed loopback port: connections are refused (the dead link's
    /// dial target). The listener is dropped immediately after binding so
    /// nothing accepts — unlike an accept-and-drop listener, which would
    /// still complete the TCP handshake and look healthy.
    fn closed_port() -> SocketAddr {
        let l = std::net::TcpListener::bind("127.0.0.1:0").expect("bind dead probe");
        let addr = l.local_addr().expect("dead addr");
        drop(l);
        addr
    }

    /// settings.json with ephemeral local ports and a loopback probe target.
    /// `settings_version` is CURRENT so the fixture's explicit "failover"
    /// is respected verbatim (the D20 migration only touches version-0
    /// files — exactly the v0.5.0 stock default case).
    fn write_settings(paths: &ServicePaths, echo_port: u16, system_proxy: bool) {
        let file = SettingsFile {
            settings: {
                // v0.5-era file shape: NO theme_mode key (the S18 legacy
                // migration tests build on files like this one) — the
                // stock view with exactly that field blanked.
                SettingsView {
                    theme_mode: String::new(),
                    system_proxy,
                    merge_policy: "failover".to_string(),
                    ..SettingsView::default()
                }
            },
            rules: Vec::new(),
            socks_port: 0,
            http_port: 0,
            probe_target: format!("127.0.0.1:{echo_port}"),
            settings_version: SETTINGS_VERSION,
            proxy_policy_known: true,
        };
        std::fs::create_dir_all(&paths.config_dir).expect("config dir");
        file.save(&paths.settings_file()).expect("save settings");
    }

    /// A fake exit-echo HTTP server (D18): answers any GET with a fixed
    /// JSON identity document and closes.
    async fn spawn_exit_echo(query_ip: &'static str) -> SocketAddr {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind exit echo");
        let addr = listener.local_addr().expect("exit addr");
        tokio::spawn(async move {
            loop {
                let Ok((mut stream, _)) = listener.accept().await else {
                    break;
                };
                tokio::spawn(async move {
                    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
                    let mut buf = vec![0u8; 2048];
                    let _ = stream.read(&mut buf).await; // drain the request head
                    let body = format!(
                        "{{\"query\":\"{query_ip}\",\"country\":\"Testland\",\"city\":\"Mock City\",\"isp\":\"Example Telecom\",\"as\":\"AS64512 Example Telecom\"}}"
                    );
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        body.len(),
                        body
                    );
                    let _ = stream.write_all(resp.as_bytes()).await;
                });
            }
        });
        addr
    }

    /// A local merge daemon for stream-mode tests (real mt-bond daemon on
    /// loopback; the guard keeps it alive for the test body).
    async fn spawn_merge_daemon() -> (SocketAddr, tokio::sync::watch::Sender<bool>) {
        let probe = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind daemon probe");
        let addr = probe.local_addr().expect("daemon addr");
        drop(probe);
        let (tx, rx) = tokio::sync::watch::channel(false);
        tokio::spawn(mt_bond::daemon::serve(addr, rx));
        for _ in 0..100 {
            if tokio::net::TcpStream::connect(addr).await.is_ok() {
                return (addr, tx);
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        panic!("merge daemon listener never came up");
    }

    #[test]
    fn parse_http_url_accepts_and_rejects() {
        assert_eq!(
            parse_http_url("http://ip-api.com/json"),
            Some(("ip-api.com".to_string(), 80, "/json".to_string()))
        );
        assert_eq!(
            parse_http_url("http://example.org:8080"),
            Some(("example.org".to_string(), 8080, "/".to_string()))
        );
        assert_eq!(
            parse_http_url("http://example.org:8080/a/b?x=1"),
            Some(("example.org".to_string(), 8080, "/a/b?x=1".to_string()))
        );
        assert_eq!(
            parse_http_url("https://ip-api.com/json"),
            None,
            "TLS is out of scope"
        );
        assert_eq!(parse_http_url("ip-api.com/json"), None, "scheme required");
        assert_eq!(parse_http_url("http://"), None);
        assert_eq!(parse_http_url("http://host:notaport/"), None);
    }

    #[tokio::test]
    async fn exit_probe_reports_identity_and_verdict() {
        // The exit-echo server doubles as the fake link's dial target, so
        // the probe rides the whole path: local SOCKS → link → exit.
        let exit = spawn_exit_echo("127.0.0.1").await;
        let paths = scratch("exitprobe");
        write_settings(&paths, exit.port(), false);
        let mut file = SettingsFile::load(&paths.settings_file());
        file.settings.exit_probe_url = format!("http://127.0.0.1:{}/json", exit.port());
        file.save(&paths.settings_file()).expect("save settings");
        let svc = RealService::with(
            paths,
            Arc::new(FakeFactory {
                echo: exit,
                fail: false,
            }),
        );
        let view = svc.import_link(VLESS_REALITY).await.expect("import");
        svc.set_active_profile(&view.tag).await.expect("set active");

        // S19: DISCONNECTED, the probe now works through a temporary
        // probe tunnel (the user's ask) instead of erroring.
        let offline = svc.exit_probe().await.expect("offline probe");
        assert_eq!(offline.exit_ip, "127.0.0.1");
        assert!(offline.via_temp_tunnel, "no live session → temp tunnel");

        svc.connect().await;
        assert_eq!(svc.status().await.state, ServiceState::Connected);

        // The synthetic profile points at 203.0.113.10 — the exit
        // (127.0.0.1) differs → extra-hop verdict.
        let info = svc.exit_probe().await.expect("probe");
        assert_eq!(info.exit_ip, "127.0.0.1");
        assert_eq!(info.country, "Testland");
        assert_eq!(info.city, "Mock City");
        assert_eq!(info.isp, "Example Telecom");
        assert!(info.asn.contains("AS64512"));
        assert_eq!(info.server_endpoint, "203.0.113.10:443");
        assert!(!info.via_temp_tunnel, "live session in use");
        assert!(
            !info.direct_exit,
            "203.0.113.10 profile must NOT match a 127.0.0.1 exit"
        );
        svc.disconnect().await;
    }

    #[tokio::test]
    async fn exit_probe_without_active_profile_errors() {
        let exit = spawn_exit_echo("127.0.0.1").await;
        let paths = scratch("exitnoactive");
        write_settings(&paths, exit.port(), false);
        let svc = RealService::with(
            paths,
            Arc::new(FakeFactory {
                echo: exit,
                fail: false,
            }),
        );
        // Profile exists but is NOT active.
        let view = svc.import_link(VLESS_REALITY).await.expect("import");
        assert_eq!(
            svc.exit_probe().await.unwrap_err(),
            "no active profile — pick a server first"
        );
        // Sanity: activating makes it work again (temp tunnel).
        svc.set_active_profile(&view.tag).await.expect("set active");
        assert!(svc.exit_probe().await.is_ok());
    }

    #[tokio::test]
    async fn exit_probe_direct_exit_matches_loopback_profile() {
        let exit = spawn_exit_echo("127.0.0.1").await;
        let paths = scratch("exitdirect");
        write_settings(&paths, exit.port(), false);
        let mut file = SettingsFile::load(&paths.settings_file());
        file.settings.exit_probe_url = format!("http://127.0.0.1:{}/json", exit.port());
        file.save(&paths.settings_file()).expect("save settings");
        let svc = RealService::with(
            paths,
            Arc::new(FakeFactory {
                echo: exit,
                fail: false,
            }),
        );
        // A profile whose server IS 127.0.0.1 → direct verdict.
        let local_link = VLESS_REALITY.replace("@203.0.113.10:", "@127.0.0.1:");
        let view = svc.import_link(&local_link).await.expect("import");
        svc.set_active_profile(&view.tag).await.expect("set active");
        svc.connect().await;
        let info = svc.exit_probe().await.expect("probe");
        assert!(
            info.direct_exit,
            "the loopback profile matches the loopback exit"
        );
        assert_eq!(info.server_endpoint, "127.0.0.1:443");
        svc.disconnect().await;
    }

    /// S19: an HTTP server serving a fixed-size body for speed tests.
    async fn spawn_speed_server(mib: usize) -> SocketAddr {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind speed server");
        let addr = listener.local_addr().expect("speed addr");
        let body = vec![b'x'; mib * 1024 * 1024];
        tokio::spawn(async move {
            loop {
                let Ok((mut stream, _)) = listener.accept().await else {
                    break;
                };
                let body = body.clone();
                tokio::spawn(async move {
                    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
                    let mut buf = vec![0u8; 2048];
                    let _ = stream.read(&mut buf).await; // drain the request head
                    let head = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        body.len()
                    );
                    let _ = stream.write_all(head.as_bytes()).await;
                    let _ = stream.write_all(&body).await;
                });
            }
        });
        addr
    }

    /// S22: an HTTP server that DRAINS an upload body and answers with a
    /// fixed status (200 = happy path, 403 = the rejection path).
    async fn spawn_upload_server(status: u16) -> SocketAddr {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind upload server");
        let addr = listener.local_addr().expect("upload addr");
        tokio::spawn(async move {
            loop {
                let Ok((mut stream, _)) = listener.accept().await else {
                    break;
                };
                tokio::spawn(async move {
                    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
                    // Peel the request head, learn the body length, drain
                    // the announced body, then answer.
                    let mut head = Vec::new();
                    let mut buf = vec![0u8; 8192];
                    let body_len;
                    let mut drained;
                    loop {
                        let n = match stream.read(&mut buf).await {
                            Ok(0) | Err(_) => return,
                            Ok(n) => n,
                        };
                        head.extend_from_slice(&buf[..n]);
                        if let Some(split) = find_head_end(&head) {
                            let text = String::from_utf8_lossy(&head[..split]);
                            body_len = text
                                .lines()
                                .find_map(|l| {
                                    let (k, v) = l.split_once(':')?;
                                    if k.trim().eq_ignore_ascii_case("content-length") {
                                        v.trim().parse().ok()
                                    } else {
                                        None
                                    }
                                })
                                .unwrap_or(0);
                            drained = head.len() - split;
                            break;
                        }
                    }
                    while drained < body_len {
                        match stream.read(&mut buf).await {
                            Ok(0) | Err(_) => break,
                            Ok(n) => drained += n,
                        }
                    }
                    let head = format!(
                        "HTTP/1.1 {status} S22\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                    );
                    let _ = stream.write_all(head.as_bytes()).await;
                });
            }
        });
        addr
    }

    #[tokio::test]
    async fn speed_test_measures_through_temp_tunnel_when_disconnected() {
        let server = spawn_speed_server(2).await; // 2 MiB on loopback
        let paths = scratch("speedtest");
        write_settings(&paths, server.port(), false);
        let mut file = SettingsFile::load(&paths.settings_file());
        file.settings.speed_test_url = format!("http://127.0.0.1:{}/down", server.port());
        file.save(&paths.settings_file()).expect("save settings");
        let svc = RealService::with(
            paths,
            Arc::new(FakeFactory {
                echo: server,
                fail: false,
            }),
        );
        let view = svc.import_link(VLESS_REALITY).await.expect("import");
        svc.set_active_profile(&view.tag).await.expect("set active");

        // Disconnected → temporary probe tunnel; the clock starts after
        // the connect, so the measured rate is the loopback body push.
        let info = svc.speed_test(None).await.expect("speed test");
        assert!(info.via_temp_tunnel);
        assert_eq!(info.profile_tag, view.tag);
        assert!((info.mbytes - 2.0).abs() < 0.05, "body ~2 MiB: {info:?}");
        assert!(info.seconds > 0.0);
        assert!(info.mbps > 1.0, "loopback must beat 1 Mbps: {info:?}");

        // No active profile at all → a clear error.
        svc.remove_profile(&view.id).await.expect("remove");
        assert_eq!(
            svc.speed_test(None).await.unwrap_err(),
            "no active profile — pick a server first"
        );

        // A bad URL is rejected before any dialing.
        let mut file = SettingsFile::load(&svc.core.paths.settings_file());
        file.settings.speed_test_url = "https://no-tls.example/".to_string();
        file.save(&svc.core.paths.settings_file()).expect("save");
        let view2 = svc.import_link(VLESS_REALITY).await.expect("re-import");
        svc.set_active_profile(&view2.tag).await.expect("active");
        let err = svc.speed_test(None).await.unwrap_err();
        assert!(err.contains("invalid speed test URL"), "{err}");
    }

    /// S22: the upload test mirrors the download's offline path — a
    /// temporary probe tunnel, clock after the connect, the full payload
    /// pushed through.
    #[tokio::test]
    async fn speed_test_upload_measures_through_temp_tunnel_when_disconnected() {
        let server = spawn_upload_server(200).await;
        let paths = scratch("uploadtest");
        write_settings(&paths, server.port(), false);
        let mut file = SettingsFile::load(&paths.settings_file());
        file.settings.speed_test_upload_url = format!("http://127.0.0.1:{}/up", server.port());
        file.save(&paths.settings_file()).expect("save settings");
        let svc = RealService::with(
            paths,
            Arc::new(FakeFactory {
                echo: server,
                fail: false,
            }),
        );
        let view = svc.import_link(VLESS_REALITY).await.expect("import");
        svc.set_active_profile(&view.tag).await.expect("set active");

        let info = svc.speed_test_upload(None).await.expect("upload test");
        assert!(info.via_temp_tunnel);
        assert_eq!(info.profile_tag, view.tag);
        assert!(info.seconds > 0.0);
        assert!(
            (info.mbytes - 25.0).abs() < 2.0,
            "payload ~25 MiB: {info:?}"
        );
        assert!(info.mbps > 10.0, "loopback must beat 10 Mbps: {info:?}");
    }

    /// S22: a 4xx answer must fail the test, never measure as throughput.
    #[tokio::test]
    async fn speed_test_upload_rejects_server_errors() {
        let server = spawn_upload_server(403).await;
        let paths = scratch("upload403");
        write_settings(&paths, server.port(), false);
        let mut file = SettingsFile::load(&paths.settings_file());
        file.settings.speed_test_upload_url = format!("http://127.0.0.1:{}/up", server.port());
        file.save(&paths.settings_file()).expect("save settings");
        let svc = RealService::with(
            paths,
            Arc::new(FakeFactory {
                echo: server,
                fail: false,
            }),
        );
        let view = svc.import_link(VLESS_REALITY).await.expect("import");
        svc.set_active_profile(&view.tag).await.expect("set active");

        let err = svc.speed_test_upload(None).await.unwrap_err();
        assert!(err.contains("403"), "{err}");
    }

    /// S22: the log dir is always resolvable (not diagnostics-gated) and
    /// IS the `logs` dir under the config dir.
    #[tokio::test]
    async fn log_dir_is_always_resolvable() {
        let echo = spawn_echo().await;
        let paths = scratch("logdir");
        let svc = RealService::with(paths.clone(), Arc::new(FakeFactory { echo, fail: false }));
        let dir = svc.log_dir().await;
        assert_eq!(dir, paths.log_dir.display().to_string());
        assert!(paths.log_dir.ends_with("logs"), "{dir}");
    }

    /// S23 (v2rayN 7.25.6 parity): service construction prunes stale
    /// log files (7-day retention) while fresh ones survive. The sweep
    /// keeps the newest 40 files unconditionally, so the fixture needs
    /// MORE than 40 files for anything to become eligible.
    #[tokio::test]
    async fn s23_construction_sweeps_stale_logs() {
        use std::fs::FileTimes;
        let echo = spawn_echo().await;
        let paths = scratch("sweep");
        std::fs::create_dir_all(&paths.log_dir).expect("log dir");
        let stale_mtime =
            std::time::SystemTime::now() - std::time::Duration::from_secs(9 * 24 * 3600);
        let pin = |p: &std::path::Path| {
            std::fs::File::options()
                .write(true)
                .open(p)
                .expect("open")
                .set_times(FileTimes::new().set_modified(stale_mtime))
                .expect("mtime");
        };
        // 46 nine-day-old files (all eligible, only the oldest 6 exceed
        // the newest-40 cap) + 2 fresh files.
        for i in 0..46 {
            let p = paths.log_dir.join(format!("engine-stale-{i:03}.log"));
            std::fs::write(&p, b"x").expect("write");
            pin(&p);
        }
        for i in 0..2 {
            std::fs::write(paths.log_dir.join(format!("fresh-{i}.log")), b"x").expect("write");
        }

        let _svc = RealService::with(paths, Arc::new(FakeFactory { echo, fail: false }));
        // Count what survived directly from the log dir.
        let log_dir = std::path::PathBuf::from(_svc.log_dir().await);
        let survived: Vec<String> = std::fs::read_dir(&log_dir)
            .expect("log dir readable")
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(survived.len(), 40, "48 files − 8 beyond the newest-40 cap");
        assert!(
            survived.iter().any(|n| n.starts_with("fresh-")),
            "fresh kept"
        );
        // All 46 stale files share ONE pinned mtime (9 days old); the
        // newest-40 cap counts the 2 fresh files too, so 38 stale files
        // survive and 8 are swept.
        let stale_left = survived.iter().filter(|n| n.contains("stale")).count();
        assert_eq!(stale_left, 38, "38 stale + 2 fresh = the kept 40");
    }

    /// S22: a diagnostics toggle persisted ON writes again after a
    /// restart — the sink starts AT CONSTRUCTION, not only on an off→on
    /// transition (the old gap made the Settings toggle lie and the
    /// "Open log folder" button refuse after every restart).
    #[tokio::test]
    async fn diagnostics_persisted_on_starts_at_construction() {
        let echo = spawn_echo().await;
        let paths = scratch("diagrestart");
        write_settings(&paths, echo.port(), false);
        let mut file = SettingsFile::load(&paths.settings_file());
        file.settings.diagnostics = true;
        file.save(&paths.settings_file()).expect("save");
        let svc = RealService::with(paths, Arc::new(FakeFactory { echo, fail: false }));
        let p = svc
            .diagnostics_path()
            .await
            .expect("sink restored at startup");
        assert!(std::path::Path::new(&p).exists(), "{p:?}");
        let _ = crate::diagnostics::disable();
    }

    #[tokio::test]
    async fn speed_test_rides_live_session_for_active_profile() {
        let server = spawn_speed_server(1).await;
        let echo = spawn_echo().await;
        let paths = scratch("speedlive");
        // Probe target = echo (so connect() succeeds); speed URL = server.
        write_settings(&paths, echo.port(), false);
        let mut file = SettingsFile::load(&paths.settings_file());
        file.settings.speed_test_url = format!("http://127.0.0.1:{}/down", server.port());
        file.save(&paths.settings_file()).expect("save settings");
        let svc = RealService::with(
            paths,
            Arc::new(FakeFactory {
                echo: server,
                fail: false,
            }),
        );
        let view = svc.import_link(VLESS_REALITY).await.expect("import");
        svc.set_active_profile(&view.tag).await.expect("set active");
        svc.connect().await;
        assert_eq!(svc.status().await.state, ServiceState::Connected);
        let info = svc.speed_test(None).await.expect("speed test");
        assert!(!info.via_temp_tunnel, "active profile + live session");
        assert!((info.mbytes - 1.0).abs() < 0.05, "1 MiB body: {info:?}");
        svc.disconnect().await;
    }

    /// E103 (L3) REGRESSION (non-bonded path): a link whose outbound carries a
    /// recovery hint must surface it in status().links[].hint from authoritative
    /// engine state. On the E102 baseline this FAILED (link_status_of hardcoded
    /// hint: None and recovery_hint was never called); passes with the L3 fix.
    #[tokio::test]
    async fn l3_status_surfaces_engine_hint_non_bonded() {
        const HINT: &str = "L3_TEST_HINT_NONBONDED";
        let echo = spawn_echo().await;
        let paths = scratch("l3-nonbonded");
        write_settings(&paths, echo.port(), false);
        let svc = RealService::with(paths, Arc::new(HintedFactory { echo, hint: HINT }));
        let view = svc.import_link(VLESS_REALITY).await.expect("import");
        svc.set_active_profile(&view.tag).await.expect("set active");
        svc.connect().await;
        let st = svc.status().await;
        assert_eq!(st.state, ServiceState::Connected, "expected connected");
        let link = st
            .links
            .iter()
            .find(|l| l.name == "hint-link")
            .expect("hint-link present in non-bonded status");
        assert_eq!(
            link.hint.as_deref(),
            Some(HINT),
            "non-bonded status must surface the engine recovery hint, got {:?}",
            link.hint
        );
        svc.disconnect().await;
    }

    /// E103 (L3) REGRESSION (bonded path): bond carriers surface engine hints.
    /// Skips when fewer than two usable adapters are present (portable guard).
    #[tokio::test]
    async fn l3_status_surfaces_engine_hint_bonded() {
        const HINT: &str = "L3_TEST_HINT_BONDED";
        let enumeration = current_enumeration();
        let adapters: Vec<_> = enumeration
            .iter()
            .filter(|a| a.bind_ip().is_some())
            .collect();
        if adapters.len() < 2 {
            eprintln!(
                "skip l3 bonded regression: need >=2 bonded adapters, found {}",
                adapters.len()
            );
            return;
        }
        let echo = spawn_echo().await;
        let paths = scratch("l3-bonded");
        write_settings(&paths, echo.port(), false);
        let ids: Vec<String> = adapters.iter().take(2).map(|a| a.id.clone()).collect();
        let svc = RealService::with(paths, Arc::new(HintedFactory { echo, hint: HINT }));
        svc.set_bonded_adapters(ids)
            .await
            .expect("set bonded adapters");
        let view = svc.import_link(VLESS_REALITY).await.expect("import");
        svc.set_active_profile(&view.tag).await.expect("set active");
        svc.connect().await;
        let st = svc.status().await;
        assert_eq!(
            st.state,
            ServiceState::Connected,
            "expected connected bonded"
        );
        assert!(
            st.links.iter().all(|l| l.hint.as_deref() == Some(HINT)),
            "bonded carriers must surface engine hints: {:?}",
            st.links
                .iter()
                .map(|l| (l.name.clone(), l.hint.clone()))
                .collect::<Vec<_>>()
        );
        svc.disconnect().await;
    }

    /// E103 (L3) accessor coverage: BondOutbound::recovery_hints is idx-aligned
    /// with carriers and reads each link's authoritative hint (bonded path).
    #[test]
    fn l3_bond_recovery_hints_idx_aligned() {
        let echo: SocketAddr = "127.0.0.1:9".parse().unwrap();
        let bond = mt_bond::BondOutbound::new(
            vec![
                Arc::new(HintedLink {
                    name: "a".into(),
                    echo,
                    hint: "B0",
                }),
                Arc::new(HintedLink {
                    name: "b".into(),
                    echo,
                    hint: "B1",
                }),
            ],
            mt_net::TargetAddr {
                host: mt_net::Host::Ip("127.0.0.1".parse().unwrap()),
                port: 1,
            },
        );
        assert_eq!(
            bond.recovery_hints(),
            vec![Some("B0".to_string()), Some("B1".to_string())]
        );
    }

    #[tokio::test]
    async fn update_profile_edits_fields_and_keeps_id_and_active() {
        let exit = spawn_exit_echo("127.0.0.1").await;
        let paths = scratch("editprofile");
        write_settings(&paths, exit.port(), false);
        let svc = RealService::with(
            paths,
            Arc::new(FakeFactory {
                echo: exit,
                fail: false,
            }),
        );
        let view = svc.import_link(VLESS_REALITY).await.expect("import");
        svc.set_active_profile(&view.tag).await.expect("set active");

        let mut details = svc.profile_details(&view.id).await.expect("details");
        assert_eq!(details.protocol, "vless");
        assert_eq!(details.security, "reality");
        assert_eq!(details.port, "443");
        assert_eq!(details.sni, "tunnel.example.org");
        details.tag = "renamed server".into();
        details.remark = "my remark".into();
        details.port = "8443".into();
        details.sni = "new.example.org".into();
        let updated = svc.update_profile(&view.id, details).await.expect("save");
        assert_eq!(updated.tag, "renamed server");
        assert_eq!(updated.endpoint, "203.0.113.10:8443");
        assert!(updated.active, "the edited profile stays active");

        // The store reloads with the same id, the edit and the active mark.
        let store = svc.core.load_store().expect("reload");
        assert_eq!(store.profiles.len(), 1);
        assert_eq!(store.profiles[0].id, view.id);
        assert_eq!(store.profiles[0].tag, "renamed server");
        assert_eq!(store.profiles[0].port, 8443);
        assert_eq!(store.active.as_deref(), Some(view.id.as_str()));
        let Security::Reality { sni, .. } = &store.profiles[0].security else {
            panic!("still reality");
        };
        assert_eq!(sni, "new.example.org");

        // Unknown id → clear error.
        assert!(svc.profile_details("nope").await.is_err());
        assert!(svc
            .update_profile("nope", svc.profile_details(&view.id).await.unwrap())
            .await
            .is_err());
    }

    #[tokio::test]
    async fn update_profile_rejects_invalid_edits() {
        let exit = spawn_exit_echo("127.0.0.1").await;
        let paths = scratch("editinvalid");
        write_settings(&paths, exit.port(), false);
        let svc = RealService::with(
            paths,
            Arc::new(FakeFactory {
                echo: exit,
                fail: false,
            }),
        );
        let view = svc.import_link(VLESS_REALITY).await.expect("import");
        svc.set_active_profile(&view.tag).await.expect("set active");

        let bad = |tag: &str, port: &str, identity: &str| ProfileDetails {
            id: view.id.clone(),
            tag: tag.to_string(),
            remark: String::new(),
            protocol: "vless".to_string(),
            address: "203.0.113.10".to_string(),
            port: port.to_string(),
            identity: identity.to_string(),
            security: "reality".to_string(),
            sni: "tunnel.example.org".to_string(),
            fingerprint: "chrome".to_string(),
            public_key: "k".to_string(),
            short_id: "0123abcd".to_string(),
            spider_x: String::new(),
        };
        assert!(svc
            .update_profile(&view.id, bad("", "443", "u"))
            .await
            .unwrap_err()
            .contains("name"));
        assert!(svc
            .update_profile(&view.id, bad("t", "not-a-port", "u"))
            .await
            .unwrap_err()
            .contains("port"));
        assert!(svc
            .update_profile(&view.id, bad("t", "443", "  "))
            .await
            .unwrap_err()
            .contains("identity"));
        // Nothing was saved.
        let store = svc.core.load_store().expect("reload");
        assert_eq!(store.profiles[0].tag, view.tag, "store untouched");
    }

    /// E72: compression settings validate like the other enums (fail
    /// loud, nothing persisted on error), the settings→bond request
    /// derivation is exact, the status mapping is honest, and an
    /// explicit reconnect while disconnected is a harmless no-op.
    #[tokio::test]
    async fn e72_compression_validation_derivation_and_status_mapping() {
        // Pure derivation: algorithm/mode/strength → bond request.
        let mut s = SettingsView::default();
        assert_eq!(
            compression_request(&s),
            CompressionRequest::OFF,
            "stock settings request no compression"
        );
        s.compression_enabled = true;
        s.compression_mode = "manual".to_string();
        s.compression_algorithm = "lz4".to_string();
        s.compression_strength = 80;
        let req = compression_request(&s);
        assert!(req.enabled);
        assert_eq!(req.pref, Some(CodecKind::Lz4));
        assert!(!req.adaptive);
        assert_eq!(req.slider, 80);
        s.compression_algorithm = "automatic".to_string();
        s.compression_mode = "automatic".to_string();
        let req = compression_request(&s);
        assert_eq!(req.pref, None);
        assert!(req.adaptive);

        // Pure status mapping (client bond snapshot → GUI contract).
        let dir = mt_bond::compression::DirCfg::new(Some(CodecKind::Zstd), 10, 10, false, 1);
        let snap = mt_bond::compression::CompressionSnapshot {
            state: BondCompression::Negotiated(mt_bond::compression::Negotiated {
                up: dir,
                down: dir,
                adaptive: false,
            }),
            send: mt_bond::compression::DirectionStatsSnapshot {
                original_bytes: 1000,
                encoded_bytes: 400,
                blocks: 4,
                compressed_blocks: 3,
                stored_blocks: 1,
                ..Default::default()
            },
            recv: Default::default(),
            offer: None,
        };
        let st = compression_status_of(snap);
        assert_eq!(st.state, CompressionState::Active);
        assert_eq!(st.codec.as_deref(), Some("zstd"));
        assert_eq!(st.level, Some(10));
        assert!(!st.adaptive);
        assert_eq!(st.upload.original_bytes, 1000);
        assert_eq!(st.upload.bytes_saved(), 600);
        let snap = mt_bond::compression::CompressionSnapshot {
            state: BondCompression::Unsupported(1),
            send: Default::default(),
            recv: Default::default(),
            offer: None,
        };
        let st = compression_status_of(snap);
        assert_eq!(st.state, CompressionState::Unsupported);
        assert_eq!(st.reason, Some(1));

        // Service validation: bad values error and persist nothing.
        let exit = spawn_exit_echo("127.0.0.1").await;
        let paths = scratch("compvalid");
        write_settings(&paths, exit.port(), false);
        let svc = RealService::with(
            paths,
            Arc::new(FakeFactory {
                echo: exit,
                fail: false,
            }),
        );
        let base = svc.settings().await;
        let mut bad = base.clone();
        bad.compression_mode = "ludicrous".to_string();
        let err = svc.set_settings(bad).await.expect_err("bad mode rejected");
        assert!(err.contains("compression mode"), "{err}");
        let mut bad = base.clone();
        bad.compression_algorithm = "brotli".to_string();
        let err = svc
            .set_settings(bad)
            .await
            .expect_err("bad algorithm rejected");
        assert!(err.contains("compression algorithm"), "{err}");
        let mut bad = base.clone();
        bad.compression_strength = 101;
        let err = svc
            .set_settings(bad)
            .await
            .expect_err("strength >100 rejected");
        assert!(err.contains("0–100"), "{err}");
        let after = svc.settings().await;
        assert_eq!(after.compression_mode, base.compression_mode);
        assert_eq!(after.compression_algorithm, base.compression_algorithm);
        assert_eq!(after.compression_strength, base.compression_strength);
        assert!(!after.compression_enabled);

        // Valid values persist; reconnect while disconnected is a no-op.
        let mut good = base;
        good.compression_enabled = true;
        good.compression_mode = "manual".to_string();
        good.compression_algorithm = "lz4".to_string();
        good.compression_strength = 80;
        svc.set_settings(good)
            .await
            .expect("valid compression settings");
        let after = svc.settings().await;
        assert!(after.compression_enabled);
        assert_eq!(after.compression_algorithm, "lz4");
        svc.reconnect()
            .await
            .expect("reconnect no-op while disconnected");
        assert_eq!(svc.status().await.state, ServiceState::Disconnected);
        assert_eq!(
            svc.status().await.compression.state,
            CompressionState::Off,
            "no live bond → honest Off"
        );
    }

    /// E73 Track C: the master-OFF immediate-reconnect gate keys off
    /// the LIVE bond state. Negotiated (either direction may be
    /// compressing) and Pending (an offer could still install) force
    /// the safe reconnect; terminal/idle states and per-connection
    /// mode never interrupt a transfer for a persisted-flag flip.
    #[test]
    fn e73_master_off_gate_keys_off_live_state() {
        let dir = mt_bond::compression::DirCfg::new(Some(CodecKind::Zstd), 10, 10, false, 1);
        let neg = BondCompression::Negotiated(mt_bond::compression::Negotiated {
            up: dir,
            down: dir,
            adaptive: true,
        });
        assert!(compression_live_disable_needed(false, "stream", Some(neg)));
        assert!(compression_live_disable_needed(
            false,
            "stream",
            Some(BondCompression::Pending)
        ));
        assert!(!compression_live_disable_needed(
            false,
            "stream",
            Some(BondCompression::NotOffered)
        ));
        assert!(!compression_live_disable_needed(
            false,
            "stream",
            Some(BondCompression::Unsupported(1))
        ));
        assert!(!compression_live_disable_needed(false, "stream", None));
        // Still enabled, or per-connection mode: never via this gate.
        assert!(!compression_live_disable_needed(
            true,
            "stream",
            Some(BondCompression::Pending)
        ));
        assert!(!compression_live_disable_needed(
            false,
            "per-connection",
            Some(BondCompression::Pending)
        ));
    }

    #[tokio::test]
    async fn diagnostics_mode_creates_file_and_forces_engine_debug() {
        // The sink is process-global: hold the crate's diag test lock for
        // the whole window.
        let _guard = crate::diagnostics::TEST_LOCK.lock().await;
        let _ = crate::diagnostics::disable();
        let exit = spawn_exit_echo("127.0.0.1").await;
        let paths = scratch("diagmode");
        write_settings(&paths, exit.port(), false);
        let svc = RealService::with(
            paths,
            Arc::new(FakeFactory {
                echo: exit,
                fail: false,
            }),
        );
        let view = svc.import_link(VLESS_REALITY).await.expect("import");
        svc.set_active_profile(&view.tag).await.expect("set active");

        // Turn the mode ON through the settings path (the real entry).
        let mut s = svc.settings().await;
        s.diagnostics = true;
        svc.set_settings(s).await.expect("save with diagnostics");
        let diag = svc.diagnostics_path().await.expect("file created");
        assert!(diag.contains("diagnostics-"), "{diag}");
        assert!(std::path::Path::new(&diag).is_file());

        // A connect forces the ENGINE log level to debug for the session.
        svc.connect().await;
        assert_eq!(svc.status().await.state, ServiceState::Connected);
        let level = wlock(&svc.core.engine_log_level).clone();
        assert_eq!(level.as_deref(), Some("debug"));

        // GUI log lines (the connected notice) land in the file.
        tokio::time::sleep(Duration::from_millis(50)).await;
        let text = std::fs::read_to_string(&diag).expect("read diag");
        assert!(text.contains("MultiTunnel"), "header present");
        assert!(text.contains("diagnostics mode started"));
        assert!(text.contains("engine log level forced to debug"));
        assert!(text.contains("[GUI]"), "GUI lines tee'd");
        // Redaction: the profile UUID must never appear.
        assert!(
            !text.contains("aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee"),
            "no credentials in the diagnostics file"
        );
        svc.disconnect().await;

        // Off: the path clears, the file stays.
        let mut s = svc.settings().await;
        s.diagnostics = false;
        svc.set_settings(s).await.expect("save without diagnostics");
        assert!(svc.diagnostics_path().await.is_none());
        assert!(std::path::Path::new(&diag).is_file(), "file kept");
    }

    #[tokio::test]
    async fn disconnect_releases_owned_proxy_state_without_a_session() {
        // S19: after a kill-switch give-up (or any death that left
        // sysproxy_set armed with no session), an explicit disconnect must
        // restore the proxy instead of leaving the black-hole engaged.
        let exit = spawn_exit_echo("127.0.0.1").await;
        let paths = scratch("ksrelease");
        write_settings(&paths, exit.port(), false);
        let svc = RealService::with(
            paths,
            Arc::new(FakeFactory {
                echo: exit,
                fail: false,
            }),
        );
        let mut events = svc.events();
        // Simulate the post-give-up state: no session, proxy still owned.
        svc.core.sysproxy_set.store(true, Ordering::SeqCst);
        assert!(svc.core.session.lock().unwrap().is_none());
        svc.disconnect().await;
        assert!(!svc.core.sysproxy_set.load(Ordering::SeqCst));
        let mut saw_restore = false;
        while let Ok(ev) = events.try_recv() {
            if let ServiceEvent::LogLine(l) = ev {
                if l.contains("system proxy restored") {
                    saw_restore = true;
                }
            }
        }
        assert!(saw_restore, "the restore is announced in the GUI log");
    }

    /// S19 (review fix): the black-hole OWNERS the port while engaged (a
    /// local process cannot pre-bind it) and stop_blackhole releases it —
    /// the accept loop swallows connections (an open TCP dial to it lands
    /// and closes immediately instead of being answered by anyone else).
    /// On hosts where binding port 9 is not permitted the bind is a
    /// documented no-op fallback (dev/linux root-only port).
    /// S20 (Copilot round 2): the bind and the engage are separate steps —
    /// give_up binds FIRST and only points the proxy at the port once
    /// ownership is proven.
    #[tokio::test]
    async fn blackhole_listener_owns_and_releases_the_port() {
        let exit = spawn_exit_echo("127.0.0.1").await;
        let paths = scratch("blackhole");
        write_settings(&paths, exit.port(), false);
        let svc = RealService::with(
            paths,
            Arc::new(FakeFactory {
                echo: exit,
                fail: false,
            }),
        );
        // Engage (bind first, then install the accept loop — the give_up
        // order).
        let listener = bind_blackhole().await.expect("bind blocking listener");
        let addr = listener.local_addr().expect("blocking address");
        let task = engage_blackhole(&svc.core, listener);
        assert!(lock(&svc.core.blackhole).is_some());
        let mut client = tokio::net::TcpStream::connect(addr)
            .await
            .expect("dial owned listener");
        let mut buf = [0];
        use tokio::io::AsyncReadExt as _;
        let dropped = tokio::time::timeout(Duration::from_secs(1), client.read(&mut buf))
            .await
            .expect("blocking listener dropped the socket");
        assert!(matches!(dropped, Ok(0) | Err(_)));
        stop_blackhole(&svc.core);
        tokio::time::timeout(Duration::from_secs(1), task)
            .await
            .expect("blocking listener stopped")
            .expect("blocking listener task joined");
    }

    /// S20 (Copilot round 2, high finding): the connect step-0 self-heal
    /// must CLEAR `sysproxy_set` together with the restore — after a
    /// kill-switch give-up + reconnect, a stale-true flag made a later
    /// no-session disconnect "restore" with no snapshot (which DISABLES
    /// the user's pre-existing proxy instead of leaving it untouched).
    #[tokio::test]
    async fn connect_selfheal_clears_stale_proxy_ownership() {
        let exit = spawn_exit_echo("127.0.0.1").await;
        let paths = scratch("selfheal");
        write_settings(&paths, exit.port(), false);
        let svc = RealService::with(
            paths,
            Arc::new(FakeFactory {
                echo: exit,
                fail: false,
            }),
        );
        let view = svc.import_link(VLESS_REALITY).await.expect("import");
        svc.set_active_profile(&view.tag).await.expect("active");
        // Simulate the post-give-up state: ownership armed, no session.
        svc.core.sysproxy_set.store(true, Ordering::SeqCst);
        svc.connect().await;
        assert_eq!(svc.status().await.state, ServiceState::Connected);
        assert!(
            !svc.core.sysproxy_set.load(Ordering::SeqCst),
            "the step-0 self-heal consumed the snapshot — ownership MUST clear"
        );
        svc.disconnect().await;
        assert!(!svc.core.sysproxy_set.load(Ordering::SeqCst));
    }

    /// S20 (Copilot round 2, medium findings): the edit dialog must reject
    /// port 0 and REALITY material the link parser would refuse — an empty
    /// SNI, a wrong-length/non-base64url public key or an invalid short ID
    /// must not silently reach the Xray config.
    #[tokio::test]
    async fn update_profile_rejects_port_zero_and_invalid_reality() {
        let exit = spawn_exit_echo("127.0.0.1").await;
        let paths = scratch("editreality");
        write_settings(&paths, exit.port(), false);
        let svc = RealService::with(
            paths,
            Arc::new(FakeFactory {
                echo: exit,
                fail: false,
            }),
        );
        let view = svc.import_link(VLESS_REALITY).await.expect("import");
        svc.set_active_profile(&view.tag).await.expect("active");

        // Port 0 parses as u16 but is not a server port.
        let mut d = svc.profile_details(&view.id).await.expect("details");
        d.port = "0".into();
        let err = svc.update_profile(&view.id, d).await.unwrap_err();
        assert!(err.contains("port 0"), "{err}");
        // Empty SNI.
        let mut d = svc.profile_details(&view.id).await.expect("details");
        d.sni = "   ".into();
        let err = svc.update_profile(&view.id, d).await.unwrap_err();
        assert!(err.contains("sni"), "{err}");
        // Wrong-length public key.
        let mut d = svc.profile_details(&view.id).await.expect("details");
        d.public_key = "short".into();
        let err = svc.update_profile(&view.id, d).await.unwrap_err();
        assert!(err.contains("public key"), "{err}");
        // Non-hex short id.
        let mut d = svc.profile_details(&view.id).await.expect("details");
        d.short_id = "zzzz".into();
        let err = svc.update_profile(&view.id, d).await.unwrap_err();
        assert!(err.contains("short id"), "{err}");
        // A fully valid edit still saves; an EMPTY short id is legal
        // (the parser allows `sid=` empty).
        let mut d = svc.profile_details(&view.id).await.expect("details");
        d.short_id = "".into();
        d.tag = "still fine".into();
        let updated = svc.update_profile(&view.id, d).await.expect("valid edit");
        assert_eq!(updated.tag, "still fine");
        // Nothing from the rejected edits leaked into the store.
        let store = svc.core.load_store().expect("reload");
        assert_eq!(store.profiles[0].tag, "still fine");
        assert_eq!(store.profiles[0].port, 443);
    }

    /// S20 (Copilot round 2, high finding): user-configurable URLs carry
    /// credentials in userinfo/query — the diagnostics header must render
    /// host:port:path only (the file is pasted into chats verbatim).
    #[tokio::test]
    async fn diag_header_redacts_url_credentials() {
        let exit = spawn_exit_echo("127.0.0.1").await;
        let paths = scratch("diagredact");
        write_settings(&paths, exit.port(), false);
        let svc = RealService::with(
            paths,
            Arc::new(FakeFactory {
                echo: exit,
                fail: false,
            }),
        );
        let mut s = svc.settings().await;
        s.exit_probe_url = "http://user:hunter2@probe.example.com:8080/path?token=T0PS3CRET".into();
        s.speed_test_url = "http://speed.example.com/down?key=abc123#frag".into();
        let header = svc.build_diag_header(&s);
        assert!(header.contains("probe.example.com:8080/path"), "{header}");
        assert!(header.contains("speed.example.com:80/down"), "{header}");
        for secret in ["hunter2", "user:", "T0PS3CRET", "abc123", "#frag"] {
            assert!(!header.contains(secret), "leaked {secret:?} in:\n{header}");
        }
        // Unparseable URLs never echo the raw value.
        s.exit_probe_url = "not a url at all".into();
        let header = svc.build_diag_header(&s);
        assert!(header.contains("<redacted (invalid URL)>"), "{header}");
        assert!(!header.contains("not a url"), "{header}");
    }

    /// S20 (Copilot round 2, medium finding): until `\r\n\r\n` is found
    /// nothing counts toward the 64 MiB payload cap — an endpoint flooding
    /// header-less bytes must hit the independent 64 KiB head cap fast
    /// instead of growing the buffer for the whole 30 s budget.
    #[tokio::test]
    async fn speed_test_rejects_a_header_flood() {
        // A server that answers with 256 KiB of header-less bytes and then
        // holds the connection open.
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind flood");
        let flood = listener.local_addr().expect("flood addr");
        tokio::spawn(async move {
            loop {
                let Ok((mut stream, _)) = listener.accept().await else {
                    break;
                };
                tokio::spawn(async move {
                    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
                    let mut buf = vec![0u8; 1024];
                    let _ = stream.read(&mut buf).await; // drain the request
                    let flood = vec![b'x'; 256 * 1024];
                    let _ = stream.write_all(&flood).await;
                    // Keep the connection open (no EOF, no \r\n\r\n).
                    loop {
                        tokio::time::sleep(Duration::from_secs(60)).await;
                    }
                });
            }
        });
        let paths = scratch("flood");
        write_settings(&paths, flood.port(), false);
        let mut file = SettingsFile::load(&paths.settings_file());
        file.settings.speed_test_url = format!("http://127.0.0.1:{}/down", flood.port());
        file.save(&paths.settings_file()).expect("save settings");
        let svc = RealService::with(
            paths,
            Arc::new(FakeFactory {
                echo: flood,
                fail: false,
            }),
        );
        let view = svc.import_link(VLESS_REALITY).await.expect("import");
        svc.set_active_profile(&view.tag).await.expect("active");
        let started = Instant::now();
        let err = svc.speed_test(None).await.unwrap_err();
        assert!(err.contains("malformed response"), "{err}");
        assert!(
            started.elapsed() < Duration::from_secs(10),
            "the head cap must fire long before the 30 s budget"
        );
    }

    /// S20 (Copilot round 2, medium finding): the exit probe and speed test
    /// may only ride the LIVE listeners when the session was built from the
    /// target profile — switching the active profile without reconnecting
    /// must fall back to the temporary tunnel (not report the old tunnel's
    /// exit against the new profile's endpoint).
    #[tokio::test]
    async fn probes_fall_back_when_active_profile_switched() {
        let exit = spawn_exit_echo("198.51.100.7").await;
        let echo = spawn_echo().await;
        let paths = scratch("switched");
        // Probe target = echo (so connect() succeeds); exit URL = exit echo.
        write_settings(&paths, echo.port(), false);
        let mut file = SettingsFile::load(&paths.settings_file());
        file.settings.exit_probe_url = format!("http://127.0.0.1:{}/json", exit.port());
        file.settings.speed_test_url = format!("http://127.0.0.1:{}/down", exit.port());
        file.save(&paths.settings_file()).expect("save settings");
        let svc = RealService::with(
            paths,
            Arc::new(FakeFactory {
                echo: exit,
                fail: false,
            }),
        );
        let a = svc.import_link(VLESS_REALITY).await.expect("import A");
        let b = svc
            .import_link(
                &VLESS_REALITY
                    .replace("203.0.113.10", "203.0.113.11")
                    .replace("synthetic-reality", "second-server"),
            )
            .await
            .expect("import B");
        svc.set_active_profile(&a.tag).await.expect("active A");
        svc.connect().await;
        assert_eq!(svc.status().await.state, ServiceState::Connected);
        // Matching session → the probe rides the live listeners.
        let live = svc.exit_probe().await.expect("live probe");
        assert!(!live.via_temp_tunnel, "session matches the active profile");
        // Switch the active profile WITHOUT reconnecting → both probes
        // must report the temporary-tunnel path.
        svc.set_active_profile(&b.tag).await.expect("active B");
        let temp = svc.exit_probe().await.expect("temp probe");
        assert!(
            temp.via_temp_tunnel,
            "stale session must not pose as B's tunnel"
        );
        let speed = svc
            .speed_test(Some(b.id.clone()))
            .await
            .expect("temp speed");
        assert!(speed.via_temp_tunnel, "speed test ditto");
        // And an explicit target that DOES match the session still rides it.
        let live_speed = svc
            .speed_test(Some(a.id.clone()))
            .await
            .expect("live speed");
        assert!(!live_speed.via_temp_tunnel);
        svc.disconnect().await;
    }

    /// S20 (Copilot round 2, medium finding): `engine_specs_for` preserves
    /// the user's bonded-adapter priority order — the one-shot probe link
    /// must be the FIRST (top-priority), not whatever `pop()` produced.
    #[tokio::test]
    async fn temp_link_uses_the_top_priority_first_link() {
        let first_exit = spawn_exit_echo("203.0.113.7").await;
        let second_exit = spawn_exit_echo("203.0.113.9").await;
        let paths = scratch("templink");
        write_settings(&paths, first_exit.port(), false);
        struct TwoLinkFactory {
            first: SocketAddr,
            second: SocketAddr,
        }
        #[async_trait::async_trait]
        impl LinkFactory for TwoLinkFactory {
            async fn build(
                &self,
                _profile: &Profile,
                _bonded: &[BondedAdapter],
            ) -> anyhow::Result<Vec<Arc<dyn Outbound>>> {
                Ok(vec![
                    Arc::new(FakeLinkNamed {
                        name: "first [Wi-Fi]".into(),
                        echo: self.first,
                    }) as Arc<dyn Outbound>,
                    Arc::new(FakeLinkNamed {
                        name: "second [LTE]".into(),
                        echo: self.second,
                    }),
                ])
            }
        }
        let svc = RealService::with(
            paths,
            Arc::new(TwoLinkFactory {
                first: first_exit,
                second: second_exit,
            }),
        );
        let view = svc.import_link(VLESS_REALITY).await.expect("import");
        let store = svc.core.load_store().expect("store");
        let profile = store
            .profiles
            .iter()
            .find(|p| p.id == view.id)
            .cloned()
            .expect("profile");
        let link = temp_link_for(&svc.core, &profile)
            .await
            .expect("one-shot link");
        assert_eq!(
            link.name(),
            "first [Wi-Fi]",
            "the FIRST link carries the probe"
        );
        // Prove it end-to-end: the chosen link dials the FIRST exit echo.
        let target = TargetAddr {
            host: Host::Domain("irrelevant.example".into()),
            port: 80,
        };
        let mut stream = link.connect(&target).await.expect("connect");
        let body = http_get(&mut stream, "irrelevant.example", "/", EXIT_PROBE_MAX_BYTES)
            .await
            .expect("http get");
        let exit = parse_exit_info(&body).expect("identity");
        assert_eq!(exit.exit_ip, "203.0.113.7", "rode the top-priority link");
    }

    /// S20 (Copilot round 2, medium finding): a failed `diagnostics::enable`
    /// (e.g. the log dir is unwritable) must REVERT the persisted toggle —
    /// the UI must never show the mode enabled with no file being written
    /// and no retry path.
    #[tokio::test]
    async fn diagnostics_enable_failure_reverts_the_toggle() {
        let _guard = crate::diagnostics::TEST_LOCK.lock().await;
        let _ = crate::diagnostics::disable();
        let exit = spawn_exit_echo("127.0.0.1").await;
        let paths = scratch("diagfail");
        write_settings(&paths, exit.port(), false);
        // Make the log dir unusable: a FILE where the dir should be.
        std::fs::create_dir_all(&paths.config_dir).expect("base");
        std::fs::write(&paths.log_dir, b"not a directory").expect("block log dir");
        let svc = RealService::with(
            paths,
            Arc::new(FakeFactory {
                echo: exit,
                fail: false,
            }),
        );
        let mut events = svc.events();
        let mut s = svc.settings().await;
        s.diagnostics = true;
        let err = svc
            .set_settings(s)
            .await
            .expect_err("the failed enable must be reported, not silently accepted");
        assert!(err.contains("toggle was reverted"), "{err}");
        // The persisted toggle is back OFF.
        let reloaded = SettingsFile::load(&svc.core.paths.settings_file());
        assert!(!reloaded.settings.diagnostics, "toggle reverted on failure");
        assert!(svc.diagnostics_path().await.is_none());
        let mut saw_revert = false;
        while let Ok(ev) = events.try_recv() {
            if let ServiceEvent::LogLine(l) = ev {
                if l.contains("could not start") && l.contains("reverted") {
                    saw_revert = true;
                }
            }
        }
        assert!(
            saw_revert,
            "the failure + revert is announced in the GUI log"
        );
    }

    /// S20 (Copilot round 2, medium finding): engines only read the debug
    /// log level at SPAWN time — enabling diagnostics on a LIVE session
    /// must reconnect, or the file silently misses the engine debug output
    /// the UI promises.
    #[tokio::test]
    async fn diagnostics_enable_while_connected_reconnects() {
        let _guard = crate::diagnostics::TEST_LOCK.lock().await;
        let _ = crate::diagnostics::disable();
        let exit = spawn_exit_echo("127.0.0.1").await;
        let echo = spawn_echo().await;
        let paths = scratch("diaglive");
        write_settings(&paths, echo.port(), false);
        let svc = RealService::with(
            paths,
            Arc::new(FakeFactory {
                echo: exit,
                fail: false,
            }),
        );
        let view = svc.import_link(VLESS_REALITY).await.expect("import");
        svc.set_active_profile(&view.tag).await.expect("active");
        svc.connect().await;
        assert_eq!(svc.status().await.state, ServiceState::Connected);
        let restarts_before = svc.core.restarts.load(Ordering::SeqCst);

        let mut s = svc.settings().await;
        s.diagnostics = true;
        svc.set_settings(s).await.expect("enable diagnostics");

        // The session was rebuilt at debug level.
        assert_eq!(
            svc.status().await.state,
            ServiceState::Connected,
            "the reconnect restores the session"
        );
        assert!(
            svc.core.restarts.load(Ordering::SeqCst) > restarts_before,
            "the live session reconnected"
        );
        let level = wlock(&svc.core.engine_log_level).clone();
        assert_eq!(level.as_deref(), Some("debug"));
        assert!(svc.diagnostics_path().await.is_some());
        svc.disconnect().await;
        let mut s = svc.settings().await;
        s.diagnostics = false;
        svc.set_settings(s).await.expect("disable diagnostics");
        assert!(svc.diagnostics_path().await.is_none());
    }

    #[tokio::test]
    async fn stream_bond_mode_connects_and_carries_traffic() {
        let (daemon, _guard) = spawn_merge_daemon().await;
        let echo = spawn_echo().await;
        let paths = scratch("streambond");
        write_settings(&paths, echo.port(), false);
        // Stream mode: the fake links dial the DAEMON (in production the
        // engines' VLESS connections land there through the tunnel).
        let mut file = SettingsFile::load(&paths.settings_file());
        file.settings.bond_mode = "stream".to_string();
        file.settings.merge_port = daemon.port();
        file.save(&paths.settings_file()).expect("save settings");

        // NOTE: synthetic bonded-adapter ids are SKIPPED by resolve_bonded
        // (they are not real adapters on this machine), so the factory
        // builds exactly ONE unbound link — the bond therefore rides ONE
        // carrier here. Multi-carrier coverage lives in mt-bond's own
        // integration tests (two fake links).

        let svc = RealService::with(
            paths,
            Arc::new(FakeFactory {
                echo: daemon,
                fail: false,
            }),
        );
        let view = svc.import_link(VLESS_REALITY).await.expect("import");
        svc.set_active_profile(&view.tag).await.expect("set active");
        svc.connect().await;
        assert_eq!(
            svc.status().await.state,
            ServiceState::Connected,
            "stream mode must connect when the daemon is reachable"
        );

        // Status rows are BOND CARRIERS now (D19): the fake factory's one
        // link became one carrier named after it.
        let status = svc.status().await;
        assert!(
            status.links.len() == 1,
            "one carrier row expected, got {:?}",
            status.links
        );
        assert_eq!(status.links[0].name, "fake-0");
        assert!(status.links[0].ok, "carrier healthy");
        // Traffic through the bond: SOCKS CONNECT to the echo target.
        let (socks, _) = svc.session_addrs();
        let socks = socks.expect("socks bound");
        let outbound = mt_net::Socks5Outbound::new(socks);
        let target = TargetAddr {
            host: Host::Ip("127.0.0.1".parse().unwrap()),
            port: echo.port(),
        };
        let mut stream = outbound.connect(&target).await.expect("socks connect");
        use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
        stream.write_all(b"bonded hello").await.expect("write");
        stream.shutdown().await.expect("shutdown");
        let mut buf = Vec::new();
        stream.read_to_end(&mut buf).await.expect("read");
        assert_eq!(buf, b"bonded hello", "echo must survive the bond");

        svc.disconnect().await;
        assert_eq!(svc.status().await.state, ServiceState::Disconnected);
    }

    #[tokio::test]
    async fn stream_bond_falls_back_when_daemon_unreachable() {
        // merge port with nothing listening: connect must still succeed
        // (per-connection fallback, D17 §5) and log the fallback.
        let echo = spawn_echo().await;
        let paths = scratch("streamfallback");
        write_settings(&paths, echo.port(), false);
        let mut file = SettingsFile::load(&paths.settings_file());
        file.settings.bond_mode = "stream".to_string();
        file.settings.merge_port = 9; // discard port — nothing listens
        file.save(&paths.settings_file()).expect("save settings");
        let svc = RealService::with(paths, Arc::new(FakeFactory { echo, fail: false }));
        let view = svc.import_link(VLESS_REALITY).await.expect("import");
        svc.set_active_profile(&view.tag).await.expect("set active");
        svc.connect().await;
        assert_eq!(
            svc.status().await.state,
            ServiceState::Connected,
            "fallback must never black-hole the tunnel"
        );
        svc.disconnect().await;
    }

    #[tokio::test]
    async fn connect_reaches_connected_and_serves_socks() {
        let echo = spawn_echo().await;
        let paths = scratch("connect");
        write_settings(&paths, echo.port(), false);
        let svc = RealService::with(paths, Arc::new(FakeFactory { echo, fail: false }));

        // Seed the store through the service itself (GUI-shaped path).
        let view = svc.import_link(VLESS_REALITY).await.expect("import");
        svc.set_active_profile(&view.tag).await.expect("set active");

        assert_eq!(svc.status().await.state, ServiceState::Disconnected);
        svc.connect().await;

        let snap = svc.status().await;
        assert_eq!(snap.state, ServiceState::Connected, "probe must succeed");
        assert_eq!(snap.restarts, 1);
        assert!(snap.up_since.is_some(), "up_since set when connected");
        assert_eq!(snap.links.len(), 1, "the fake link is reported");
        assert!(snap.links[0].ok);

        // The data plane is real: SOCKS5 CONNECT through the bound listener
        // lands on the echo server through the fake link.
        let (socks, http) = svc.session_addrs();
        let socks = socks.expect("socks listener bound");
        assert!(http.is_some(), "http listener bound");
        let client = Socks5Outbound::new(socks);
        let target = TargetAddr {
            host: Host::Domain("synthetic.example".to_string()),
            port: echo.port(),
        };
        let mut stream = client.connect(&target).await.expect("socks connect");
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        stream.write_all(b"ping").await.expect("write");
        let mut buf = [0u8; 4];
        stream.read_exact(&mut buf).await.expect("echo read");
        assert_eq!(&buf, b"ping");
        drop(stream);

        // Disconnect: server stops, addrs clear, state reports Disconnected.
        svc.disconnect().await;
        let snap = svc.status().await;
        assert_eq!(snap.state, ServiceState::Disconnected);
        assert_eq!(svc.session_addrs(), (None, None));
    }

    // ---- E76 Incident B: degraded connect (never abort on links.first()) ----

    /// Pure planner tests (deterministic, no I/O): stream bonding is used
    /// when available and usable; otherwise per-connection over the healthy
    /// subset; fail only when NO link is healthy.
    #[test]
    fn plan_links_stream_prefers_bond() {
        let health = [true, true, true];
        assert_eq!(plan_links(true, true, &health), LinkPlan::Bond);
        // Bond available with one dead carrier → still bond (D17 partial:
        // the carrier set is already reduced by ensure_carriers).
        assert_eq!(plan_links(true, true, &[true, false, true]), LinkPlan::Bond);
        // No bond + one dead → per-connection over the healthy subset.
        assert_eq!(
            plan_links(true, false, &[true, false, true]),
            LinkPlan::PerConnection(vec![true, false, true])
        );
        // No bond + all dead → fail (never a black hole).
        assert_eq!(
            plan_links(true, false, &[false, false, false]),
            LinkPlan::Fail
        );
    }

    #[test]
    fn plan_links_per_connection_mode() {
        // Per-connection mode: the bond is irrelevant; healthy subset or
        // fail when everything is dead.
        assert_eq!(
            plan_links(false, false, &[true, false, true]),
            LinkPlan::PerConnection(vec![true, false, true])
        );
        assert_eq!(
            plan_links(false, true, &[true, true]),
            LinkPlan::PerConnection(vec![true, true])
        );
        assert_eq!(plan_links(false, false, &[false, false]), LinkPlan::Fail);
    }

    /// E76 Incident B regression: per-connection mode with ONE dead link
    /// among healthy ones must SUCCEED degraded — the old code probed
    /// links.first() and aborted the whole connect when that one was dead.
    #[tokio::test]
    async fn incident_b_degraded_connect_one_dead_link_per_connection() {
        let exit = spawn_exit_echo("127.0.0.1").await;
        let dead = closed_port();
        let paths = scratch("b-degraded");
        write_settings(&paths, exit.port(), false);
        let mut file = SettingsFile::load(&paths.settings_file());
        file.settings.bond_mode = "per-connection".to_string();
        file.settings.exit_probe_url = format!("http://127.0.0.1:{}/json", exit.port());
        file.save(&paths.settings_file()).expect("save settings");
        let svc = RealService::with(
            paths,
            Arc::new(PatternFactory {
                echo: exit,
                dead,
                alive: [true, false, true],
            }),
        );
        let view = svc.import_link(VLESS_REALITY).await.expect("import");
        svc.set_active_profile(&view.tag).await.expect("set active");
        svc.connect().await;
        assert_eq!(
            svc.status().await.state,
            ServiceState::Connected,
            "one dead link must not abort the connect"
        );
        // The data plane flows over the HEALTHY links only (the dead one
        // is excluded from the server's link set).
        let info = svc.exit_probe().await.expect("degraded exit probe");
        assert_eq!(info.exit_ip, "127.0.0.1");
        svc.disconnect().await;
    }

    /// E76 Incident B: ALL links dead → the connect fails fast (the probe
    /// runs BEFORE the server build, so no listeners are bound — the
    /// Incident C partial-init rollback) and the service is not left
    /// Connected with a black-hole session.
    #[tokio::test]
    async fn incident_b_all_dead_links_fail_without_listeners() {
        let dead = closed_port();
        let paths = scratch("b-alldead");
        write_settings(&paths, dead.port(), false);
        let mut file = SettingsFile::load(&paths.settings_file());
        file.settings.bond_mode = "per-connection".to_string();
        file.save(&paths.settings_file()).expect("save settings");
        let svc = RealService::with(
            paths,
            Arc::new(PatternFactory {
                echo: dead,
                dead,
                alive: [false, false, false],
            }),
        );
        let view = svc.import_link(VLESS_REALITY).await.expect("import");
        svc.set_active_profile(&view.tag).await.expect("set active");
        svc.connect().await;
        assert_ne!(
            svc.status().await.state,
            ServiceState::Connected,
            "all links dead must not connect"
        );
        // No session/listeners installed: the pre-bind probe aborted first.
        assert_eq!(svc.session_addrs(), (None, None));
    }

    // ---- E77 Workstream A: probe completion-order collection (Kilo CRITICAL) ----

    /// A scripted link whose PROBE behavior is controllable without real
    /// network waits: Ok / Err / Hang(duration). Hang sleeps longer than the
    /// test budget so the collection deadline aborts it (fast, deterministic).
    #[derive(Clone)]
    enum ScriptedProbe {
        Ok,
        Err,
        Hang(std::time::Duration),
    }

    struct ScriptedLink {
        name: &'static str,
        behavior: ScriptedProbe,
    }

    #[async_trait::async_trait]
    impl Outbound for ScriptedLink {
        fn name(&self) -> &str {
            self.name
        }
        async fn connect(&self, _t: &TargetAddr) -> anyhow::Result<mt_net::ProxyStream> {
            anyhow::bail!("scripted link: connect not used in probe tests")
        }
        async fn probe(&self, _t: &TargetAddr) -> anyhow::Result<std::time::Duration> {
            match self.behavior {
                ScriptedProbe::Ok => Ok(std::time::Duration::from_millis(1)),
                ScriptedProbe::Err => anyhow::bail!("scripted link: probe fails"),
                ScriptedProbe::Hang(d) => {
                    tokio::time::sleep(d).await;
                    Ok(std::time::Duration::from_millis(1))
                }
            }
        }
    }

    fn scripted_links(specs: &[ScriptedProbe]) -> Vec<Arc<dyn Outbound>> {
        specs
            .iter()
            .enumerate()
            .map(|(i, b)| {
                Arc::new(ScriptedLink {
                    name: Box::leak(format!("s{i}").into_boxed_str()),
                    behavior: b.clone(),
                }) as Arc<dyn Outbound>
            })
            .collect()
    }

    fn probe_target() -> TargetAddr {
        TargetAddr {
            host: Host::Ip("127.0.0.1".parse().expect("ip")),
            port: 1,
        }
    }

    #[tokio::test]
    async fn probe_mask_preserves_success_when_first_link_hangs() {
        // Kilo CRITICAL repro: link 0 hangs past the budget; links 1-2 succeed
        // immediately. The OLD index-order await discarded 1-2 on timeout.
        // Completion-order collection must preserve them.
        let links = scripted_links(&[
            ScriptedProbe::Hang(std::time::Duration::from_secs(30)),
            ScriptedProbe::Ok,
            ScriptedProbe::Ok,
        ]);
        let start = std::time::Instant::now();
        let mask = probe_links_mask(
            &links,
            &probe_target(),
            std::time::Duration::from_millis(300),
        )
        .await;
        let elapsed = start.elapsed();
        assert_eq!(
            mask,
            vec![false, true, true],
            "completed successes must survive a hung earlier link"
        );
        assert!(
            elapsed < std::time::Duration::from_secs(5),
            "must return on the budget, not the hang: {elapsed:?}"
        );
    }

    #[tokio::test]
    async fn probe_mask_middle_and_last_hang_preserve_others() {
        // middle hangs, final succeeds
        let links = scripted_links(&[
            ScriptedProbe::Ok,
            ScriptedProbe::Hang(std::time::Duration::from_secs(30)),
            ScriptedProbe::Ok,
        ]);
        let mask = probe_links_mask(
            &links,
            &probe_target(),
            std::time::Duration::from_millis(300),
        )
        .await;
        assert_eq!(mask, vec![true, false, true]);
        // last hangs, earlier succeed
        let links = scripted_links(&[
            ScriptedProbe::Ok,
            ScriptedProbe::Ok,
            ScriptedProbe::Hang(std::time::Duration::from_secs(30)),
        ]);
        let mask = probe_links_mask(
            &links,
            &probe_target(),
            std::time::Duration::from_millis(300),
        )
        .await;
        assert_eq!(mask, vec![true, true, false]);
    }

    #[tokio::test]
    async fn probe_mask_all_hang_all_fail_all_succeed() {
        // all hang -> all false, returns on budget (not the hang)
        let links = scripted_links(&[
            ScriptedProbe::Hang(std::time::Duration::from_secs(30)),
            ScriptedProbe::Hang(std::time::Duration::from_secs(30)),
            ScriptedProbe::Hang(std::time::Duration::from_secs(30)),
        ]);
        let start = std::time::Instant::now();
        let mask = probe_links_mask(
            &links,
            &probe_target(),
            std::time::Duration::from_millis(300),
        )
        .await;
        assert_eq!(mask, vec![false, false, false]);
        assert!(start.elapsed() < std::time::Duration::from_secs(5));
        // all fail immediately -> all false, fast
        let links = scripted_links(&[ScriptedProbe::Err, ScriptedProbe::Err, ScriptedProbe::Err]);
        let mask =
            probe_links_mask(&links, &probe_target(), std::time::Duration::from_secs(5)).await;
        assert_eq!(mask, vec![false, false, false]);
        // all succeed -> all true, fast
        let links = scripted_links(&[ScriptedProbe::Ok, ScriptedProbe::Ok, ScriptedProbe::Ok]);
        let mask =
            probe_links_mask(&links, &probe_target(), std::time::Duration::from_secs(5)).await;
        assert_eq!(mask, vec![true, true, true]);
    }

    #[tokio::test]
    async fn probe_mask_panic_leaves_link_unhealthy_others_preserved() {
        // A panicking probe must not corrupt the mask: its link is unhealthy,
        // others that completed before the deadline are preserved.
        struct PanicLink;
        #[async_trait::async_trait]
        impl Outbound for PanicLink {
            fn name(&self) -> &str {
                "panic"
            }
            async fn connect(&self, _t: &TargetAddr) -> anyhow::Result<mt_net::ProxyStream> {
                anyhow::bail!("x")
            }
            async fn probe(&self, _t: &TargetAddr) -> anyhow::Result<std::time::Duration> {
                panic!("scripted probe panic");
            }
        }
        let links: Vec<Arc<dyn Outbound>> = vec![
            Arc::new(PanicLink),
            Arc::new(ScriptedLink {
                name: "ok1",
                behavior: ScriptedProbe::Ok,
            }),
            Arc::new(ScriptedLink {
                name: "ok2",
                behavior: ScriptedProbe::Ok,
            }),
        ];
        let mask =
            probe_links_mask(&links, &probe_target(), std::time::Duration::from_secs(5)).await;
        assert_eq!(
            mask,
            vec![false, true, true],
            "panic link unhealthy, others preserved"
        );
    }

    /// S21 P0 regression (user report: "it stops working when a second
    /// connection is added — the application must be restarted").
    ///
    /// Repro: connect, hold ONE live client connection open (a browser
    /// keep-alive through the proxy), then run the exact Status-picker
    /// switch sequence (import second profile → set_active_profile →
    /// disconnect → connect, as `StatusServerPicked` does).
    ///
    /// Platform note: on WINDOWS the lingering connection's socket pins the
    /// 10808 local endpoint and the re-bind fails `WSAEADDRINUSE`, landing
    /// `Failed` — dead tunnel until restart (Linux tolerates a listen re-
    /// bind over non-listening sockets, which is why this sandbox alone
    /// cannot reproduce the bind refusal). The platform-independent
    /// observable of the SAME defect is asserted here: the lingering
    /// client connection MUST be force-closed at the end of the drain
    /// grace (EOF on the client end). Pre-fix the connection task was
    /// never aborted and the client socket stayed ESTABLISHED forever.
    #[tokio::test]
    async fn picker_switch_with_lingering_client_reconnects() {
        use std::time::Duration;
        use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
        let echo = spawn_echo().await;
        let paths = scratch("picker-switch");
        write_settings(&paths, echo.port(), false);
        let svc = RealService::with(paths, Arc::new(FakeFactory { echo, fail: false }));

        let a = svc.import_link(VLESS_REALITY).await.expect("import A");
        svc.set_active_profile(&a.tag).await.expect("activate A");
        svc.connect().await;
        assert_eq!(svc.status().await.state, ServiceState::Connected);

        // The "browser": one long-lived connection through the proxy, held
        // OPEN across the whole switch (keep-alive; we never close it).
        // A reader parks on it and reports when the connection ENDS.
        let target = TargetAddr {
            host: Host::Domain("idle.example".to_string()),
            port: echo.port(),
        };
        let (socks, _) = svc.session_addrs();
        let held_client = Socks5Outbound::new(socks.expect("socks bound"));
        let held = held_client
            .connect(&target)
            .await
            .expect("open held connection");
        let (eof_tx, eof_rx) = tokio::sync::oneshot::channel();
        tokio::spawn(async move {
            let mut s = held;
            let mut buf = [0u8; 64];
            loop {
                match s.read(&mut buf).await {
                    Ok(0) | Err(_) => {
                        let _ = eof_tx.send(());
                        break;
                    }
                    Ok(_) => continue,
                }
            }
        });

        // The user adds a SECOND server (same #fragment tag — also the H2
        // shape) and picks it in the Status picker while connected.
        let b_link = VLESS_REALITY.replace("@203.0.113.10:", "@203.0.113.11:");
        let b = svc.import_link(&b_link).await.expect("import B");
        assert_ne!(a.id, b.id, "two distinct profiles exist");
        svc.set_active_profile(&b.tag).await.expect("activate B");
        svc.disconnect().await;
        svc.connect().await;

        let snap = svc.status().await;
        assert_eq!(
            snap.state,
            ServiceState::Connected,
            "reconnect with a lingering client connection must succeed (P0 fix)"
        );

        // The P0 mechanism observable: the lingering connection was
        // force-closed when the drain grace expired (the client sees EOF).
        // Pre-fix nothing ever aborted the connection task and this read
        // stayed pending forever.
        let closed = tokio::time::timeout(Duration::from_secs(5), eof_rx).await;
        assert!(
            matches!(closed, Ok(Ok(()))),
            "lingering client connection must be force-closed at the end of the drain grace"
        );

        // And the data plane serves NEW connections again.
        let (socks, _) = svc.session_addrs();
        let client = Socks5Outbound::new(socks.expect("socks re-bound"));
        let mut stream = client.connect(&target).await.expect("new socks connect");
        stream.write_all(b"ping").await.expect("write");
        let mut buf = [0u8; 4];
        stream.read_exact(&mut buf).await.expect("echo read");
        assert_eq!(&buf, b"ping");
    }

    /// S21 (feature o): the QoS toggle persists, flips the LIVE session's
    /// scheduler WITHOUT a reconnect, and is visible to a fresh service
    /// instance (settings.json round-trip).
    #[tokio::test]
    async fn qos_toggle_flips_live_without_reconnect_and_persists() {
        let echo = spawn_echo().await;
        let paths = scratch("qos");
        write_settings(&paths, echo.port(), false);
        let svc = RealService::with(paths.clone(), Arc::new(FakeFactory { echo, fail: false }));
        let view = svc.import_link(VLESS_REALITY).await.expect("import");
        svc.set_active_profile(&view.tag).await.expect("activate");
        svc.connect().await;
        assert_eq!(svc.status().await.state, ServiceState::Connected);

        // Flip ON: persisted, live scheduler enabled, session untouched.
        let mut settings = svc.settings().await;
        settings.qos_fair = true;
        svc.set_settings(settings).await.expect("save");
        assert!(svc.settings().await.qos_fair, "persisted");
        let sched = lock(&svc.core.session)
            .as_ref()
            .and_then(|s| s.server.qos())
            .expect("the live session carries the scheduler");
        assert!(sched.enabled(), "live flip applies without a rebuild");
        assert_eq!(
            svc.status().await.state,
            ServiceState::Connected,
            "the QoS toggle must NOT reconnect"
        );

        // Flip OFF: live disable.
        let mut settings = svc.settings().await;
        settings.qos_fair = false;
        svc.set_settings(settings).await.expect("save");
        assert!(!svc.settings().await.qos_fair);
        assert!(!sched.enabled(), "live disable applies");

        // Flip ON again and prove persistence across instances.
        let mut settings = svc.settings().await;
        settings.qos_fair = true;
        svc.set_settings(settings).await.expect("save");
        let svc2 = RealService::with(paths, Arc::new(FakeFactory { echo, fail: false }));
        assert!(svc2.settings().await.qos_fair, "survives a restart");
    }

    #[tokio::test]
    async fn factory_failure_reports_failed_with_no_leftover_server() {
        let paths = scratch("fail");
        write_settings(&paths, 9, false);
        let svc = RealService::with(
            paths,
            Arc::new(FakeFactory {
                echo: "127.0.0.1:9".parse().expect("addr"),
                fail: true,
            }),
        );
        let mut events = svc.events();

        svc.connect().await;
        assert_eq!(svc.status().await.state, ServiceState::Failed);
        assert!(
            svc.session_addrs().0.is_none(),
            "failed connect must not leave a server running"
        );

        let mut saw_failed = false;
        while let Ok(ev) = events.try_recv() {
            if matches!(ev, ServiceEvent::StateChanged(ServiceState::Failed)) {
                saw_failed = true;
            }
        }
        assert!(saw_failed, "StateChanged(Failed) must be broadcast");
    }

    #[tokio::test]
    async fn settings_round_trip_persists_across_instances() {
        let echo = spawn_echo().await;
        let paths = scratch("settings");
        let svc = RealService::with(paths.clone(), Arc::new(FakeFactory { echo, fail: false }));

        let view = SettingsView {
            theme_seed: 0xEA4335,
            dark_mode: true,
            theme_mode: "dark".to_string(),
            merge_policy: "lowestlatency".to_string(),
            socks_port: 0, // ephemeral — tests never bind fixed ports
            http_port: 0,
            qos_fair: true, // round-trips a non-default value
            ..SettingsView::default()
        };
        svc.set_settings(view.clone()).await.expect("save settings");
        assert_eq!(svc.settings().await, view);

        let rules = vec![
            RuleView {
                kind: "domainSuffix".to_string(),
                value: "example.org".to_string(),
                action: "direct".to_string(),
            },
            RuleView {
                kind: "any".to_string(),
                value: String::new(),
                action: "proxy".to_string(),
            },
        ];
        svc.set_routing_rules(rules.clone())
            .await
            .expect("save rules");
        assert_eq!(svc.routing_rules().await, rules);

        // A second service over the same paths reads the same on-disk state.
        let svc2 = RealService::with(
            paths,
            Arc::new(FakeFactory {
                echo: "127.0.0.1:9".parse().expect("addr"),
                fail: false,
            }),
        );
        assert_eq!(svc2.settings().await, view);
        assert_eq!(svc2.routing_rules().await, rules);
    }

    /// S23: the reset-to-defaults service round trip — the two calls the
    /// GUI's reset button dispatches (`set_settings(stock)` +
    /// `set_bonded_adapters([])`) leave a DIRTY install stock on disk:
    /// every settings field, the bonded selection, the legacy mirror
    /// fields — while profiles and routing rules survive untouched.
    #[tokio::test]
    async fn s23_reset_round_trip_persists() {
        let echo = spawn_echo().await;
        let paths = scratch("reset");
        let svc = RealService::with(paths.clone(), Arc::new(FakeFactory { echo, fail: false }));

        // Dirty: non-default settings + rules + a profile. The bonded
        // selection needs a REAL adapter id when the host has one (the
        // machine-independent parts run either way).
        let dirty = SettingsView {
            theme_seed: 0xEA4335,
            merge_policy: "priority".to_string(),
            bond_mode: "stream".to_string(),
            kill_switch: true,
            window_w: 1400,
            window_h: 900,
            ..SettingsView::default()
        };
        svc.set_settings(dirty.clone()).await.expect("dirty save");
        let host_adapter = svc
            .adapters()
            .await
            .iter()
            .find(|a| a.up || !a.ipv4.is_empty())
            .map(|a| a.id.clone());
        if let Some(id) = &host_adapter {
            svc.set_bonded_adapters(vec![id.clone()])
                .await
                .expect("dirty adapters");
        }
        let rules = vec![RuleView {
            kind: "domainSuffix".to_string(),
            value: "keep-me.example.org".to_string(),
            action: "direct".to_string(),
        }];
        svc.set_routing_rules(rules.clone()).await.expect("rules");
        let profile = svc.import_link(VLESS_REALITY).await.expect("import");
        svc.set_active_profile(&profile.id).await.expect("active");
        assert_eq!(
            svc.status().await.active_profile.as_deref(),
            Some(profile.tag.as_str()),
            "fixture sanity: the dirty profile is active"
        );

        // The reset: stock settings + empty bonded selection.
        svc.set_settings(SettingsView::default())
            .await
            .expect("reset save");
        svc.set_bonded_adapters(Vec::new())
            .await
            .expect("reset adapters");

        // A fresh instance over the same paths reads the STOCK state
        // (legacy mirror fields agree — no top-level socksPort leftover).
        let svc2 = RealService::with(
            paths,
            Arc::new(FakeFactory {
                echo: "127.0.0.1:9".parse().expect("addr"),
                fail: false,
            }),
        );
        assert_eq!(svc2.settings().await, SettingsView::default());
        assert_eq!(
            svc2.adapters().await.iter().filter(|a| a.selected).count(),
            0
        );
        // Profiles and rules are NOT part of the reset.
        assert_eq!(svc2.routing_rules().await, rules);
        let profiles = svc2.profiles().await;
        assert_eq!(profiles.len(), 1, "profiles survive the reset");
        assert_eq!(
            svc2.status().await.active_profile.as_deref(),
            Some(profile.tag.as_str())
        );
    }

    /// S23: the remembered window size round-trips through settings.json
    /// (a custom size persists; the stock view keeps 1080×720 and
    /// `window_size_is_default` flips accordingly).
    #[tokio::test]
    async fn s23_window_size_round_trip() {
        let echo = spawn_echo().await;
        let paths = scratch("winsize");
        let svc = RealService::with(paths.clone(), Arc::new(FakeFactory { echo, fail: false }));

        let custom = SettingsView {
            window_w: 1400,
            window_h: 900,
            ..SettingsView::default()
        };
        svc.set_settings(custom.clone()).await.expect("save");
        assert_eq!(svc.settings().await, custom);
        assert!(!svc.settings().await.window_size_is_default());

        let svc2 = RealService::with(
            paths,
            Arc::new(FakeFactory {
                echo: "127.0.0.1:9".parse().expect("addr"),
                fail: false,
            }),
        );
        let reloaded = svc2.settings().await;
        assert_eq!((reloaded.window_w, reloaded.window_h), (1400, 900));

        // Reset restores the stock size.
        svc2.set_settings(SettingsView::default())
            .await
            .expect("reset");
        let stock = svc2.settings().await;
        assert_eq!((stock.window_w, stock.window_h), (1080, 720));
        assert!(stock.window_size_is_default());
    }

    /// P1 regression: an older full-settings snapshot must not acquire the
    /// mutex after a newer invocation and publish over it. The test holds
    /// the mutex until both invocation revisions exist, so EITHER lock
    /// acquisition order produces the same newest-wins result.
    #[test]
    fn newest_full_settings_revision_wins_regardless_of_lock_order() {
        let paths = scratch("settings-revision");
        let svc = RealService::with(
            paths,
            Arc::new(FakeFactory {
                echo: "127.0.0.1:9".parse().expect("fake address"),
                fail: false,
            }),
        );
        let gate = lock(&svc.core.settings_mtx);
        let (done_tx, done_rx) = std::sync::mpsc::channel();
        let spawn_save = |service: RealService, width: u32, done: std::sync::mpsc::Sender<_>| {
            std::thread::spawn(move || {
                let runtime = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .expect("test runtime");
                let result = runtime.block_on(service.set_settings(SettingsView {
                    window_w: width,
                    ..SettingsView::default()
                }));
                let _ = done.send(result);
            })
        };
        let wait_revision = |target: u64| {
            for _ in 0..200 {
                if svc.core.settings_revision.load(Ordering::SeqCst) >= target {
                    return;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            panic!("settings revision {target} was not invoked within 2 s");
        };

        let older = spawn_save(svc.clone(), 1111, done_tx.clone());
        wait_revision(1);
        let newer = spawn_save(svc.clone(), 2222, done_tx.clone());
        wait_revision(2);
        drop(gate);

        for _ in 0..2 {
            done_rx
                .recv_timeout(Duration::from_secs(5))
                .expect("settings writer completed within 5 s")
                .expect("settings save");
        }
        older.join().expect("older thread");
        newer.join().expect("newer thread");
        assert_eq!(
            SettingsFile::load(&svc.core.paths.settings_file())
                .settings
                .window_w,
            2222,
            "the newer invocation wins under either mutex acquisition order"
        );
    }

    #[tokio::test]
    async fn system_proxy_disabled_is_a_no_op_path() {
        let echo = spawn_echo().await;
        let paths = scratch("sysproxy");
        write_settings(&paths, echo.port(), false);
        let svc = RealService::with(paths.clone(), Arc::new(FakeFactory { echo, fail: false }));

        let view = svc.import_link(VLESS_REALITY).await.expect("import");
        svc.set_active_profile(&view.tag).await.expect("set active");
        svc.connect().await;
        assert_eq!(svc.status().await.state, ServiceState::Connected);
        svc.disconnect().await;

        // On Windows the sysproxy snapshot file is only created by
        // sysproxy::set; with system_proxy=false it must never appear.
        // (On non-Windows set/restore are no-ops entirely.)
        assert!(
            !paths.state_dir.join("sysproxy.json").exists(),
            "system_proxy=false must not touch the system proxy"
        );
    }

    #[test]
    fn endpoint_from_profile_maps_reality_tcp() {
        let profile = parse_share_link(VLESS_REALITY).expect("parse");
        let ep = endpoint_from_profile(&profile).expect("endpoint");
        assert_eq!(ep.address, "203.0.113.10");
        assert_eq!(ep.port, 443);
        // Synthetic test vector (RFC 5737 + dummy UUID) — safe to assert (D9).
        assert_eq!(ep.uuid, "aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee");
        assert_eq!(ep.sni, "tunnel.example.org");
        assert_eq!(ep.fingerprint, "chrome");
        assert_eq!(ep.public_key, "0123456789_-ABCDEFGHIJKLMNOPQRSTUVWXYZabcde");
        assert_eq!(ep.short_id, "0123abcd");
        assert_eq!(ep.spider_x.as_deref(), Some("/"));
    }

    #[test]
    fn endpoint_from_profile_rejects_unwired_shapes_without_credential_echo() {
        // ws transport (reality × ws is parseable but not wired for v0.3)
        let ws = "vless://aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee@203.0.113.10:443?security=reality&sni=tunnel.example.org&fp=chrome&pbk=0123456789_-ABCDEFGHIJKLMNOPQRSTUVWXYZabcde&sid=0123abcd&type=ws&path=%2Fws#ws-one";
        let profile = parse_share_link(ws).expect("parse ws");
        let err = endpoint_from_profile(&profile).expect_err("ws must be rejected");
        assert!(err.to_string().contains("tcp"), "names the limitation");
        assert!(
            !err.to_string().contains("eeeeeeeeeeee"),
            "errors never echo the uuid"
        );

        // non-vless protocol
        let ss = "ss://YWVzLTI1Ni1nY206c3ludGhldGlj@203.0.113.10:8388#synthetic-ss";
        let profile = parse_share_link(ss).expect("parse ss");
        let err = endpoint_from_profile(&profile).expect_err("ss must be rejected");
        assert!(err.to_string().contains("VLESS"));

        // plain TLS (engine is REALITY-only)
        let tls = "vless://aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee@203.0.113.10:443?security=tls&sni=tunnel.example.org&type=tcp#tls-one";
        let profile = parse_share_link(tls).expect("parse tls");
        let err = endpoint_from_profile(&profile).expect_err("tls must be rejected");
        assert!(err.to_string().contains("REALITY"));
    }

    #[test]
    fn fmt_utc_formats_the_epoch_and_a_known_date() {
        assert_eq!(fmt_utc(UNIX_EPOCH), "1970-01-01 00:00:00 UTC");
        // 2024-02-29 12:34:56 UTC (leap day sanity).
        let secs: i64 = 1709210096;
        let t = UNIX_EPOCH + Duration::from_secs(secs as u64);
        assert_eq!(fmt_utc(t), "2024-02-29 12:34:56 UTC");
    }

    // --- S7: adapter bonding -------------------------------------------------

    fn net_adapter(id: &str, name: &str, ips: &[&str], up: bool) -> NetAdapter {
        NetAdapter {
            id: id.to_string(),
            name: name.to_string(),
            description: format!("desc of {name}"),
            ipv4: ips.iter().map(|s| s.parse().expect("test ip")).collect(),
            ipv6: Vec::new(),
            up,
            status_known: true,
            if_type: None,
        }
    }

    #[test]
    fn resolve_bonded_keeps_order_skips_unknown_and_ipless() {
        let adapters = vec![
            net_adapter("guid-wifi", "Wi-Fi", &["192.168.1.42", "169.254.1.1"], true),
            net_adapter("guid-eth", "Ethernet", &["10.0.0.5"], true),
            net_adapter("guid-dead", "Dead NIC", &[], false),
        ];
        // Settings order is preserved; unknown + IPv4-less skipped.
        let ids = ["guid-eth", "nope", "guid-dead", "guid-wifi"]
            .iter()
            .map(|s| s.to_string())
            .collect::<Vec<_>>();
        let bonded = resolve_bonded(&ids, &adapters);
        assert_eq!(
            bonded,
            vec![
                BondedAdapter {
                    id: "guid-eth".into(),
                    name: "Ethernet".into(),
                    bind_ip: "10.0.0.5".into(),
                },
                BondedAdapter {
                    id: "guid-wifi".into(),
                    name: "Wi-Fi".into(),
                    bind_ip: "192.168.1.42".into(),
                },
            ]
        );
        // Duplicates collapse; empty input → empty output.
        let dup = ["guid-wifi", "guid-wifi"]
            .iter()
            .map(|s| s.to_string())
            .collect::<Vec<_>>();
        assert_eq!(resolve_bonded(&dup, &adapters).len(), 1);
        assert!(resolve_bonded(&[], &adapters).is_empty());
    }

    /// D20: a v0.5.0 settings.json (no `settings_version`, the then-stock
    /// "failover") migrates to round-robin on load and persists version 1;
    /// an EXPLICIT failover on a current file is respected verbatim.
    #[test]
    fn settings_migration_failover_to_round_robin() {
        let paths = scratch("migrate");
        std::fs::create_dir_all(&paths.config_dir).expect("config dir");
        let path = paths.settings_file();

        // (a) v0.5.0-shaped file: no settings_version, stock failover.
        // (All v0.5.0-required fields present, as a real v0.5.0 write.)
        // D23: the migration CHAINS — failover (v0.5.0 stock) →
        // round-robin (v0.5.1 stock) → balanced (v0.7.0 stock).
        let v050_json = concat!(
            r#"{"settings":{"theme_seed":4273518,"dark_mode":false,"system_proxy":false,"#,
            r#""merge_policy":"failover","autostart":false,"bonded_adapters":[],"#,
            r#""bond_mode":"per-connection","merge_port":7443},"rules":[]}"#
        );
        std::fs::write(&path, v050_json).expect("write v0.5.0 file");
        let loaded = SettingsFile::load(&path);
        assert_eq!(
            loaded.settings.merge_policy, "balanced",
            "stock failover migrates through the chain to balanced"
        );
        assert_eq!(loaded.settings_version, SETTINGS_VERSION);
        // The migration persists (a second load is a no-op with the same
        // value — explicit failover from NOW ON is respected).
        let persisted = std::fs::read_to_string(&path).expect("migration persisted");
        assert!(persisted.contains("\"balanced\""));
        assert!(persisted.contains(&format!("\"settings_version\": {SETTINGS_VERSION}")));
        let reloaded = SettingsFile::load(&path);
        assert_eq!(reloaded.settings.merge_policy, "balanced");

        // (b) v0.6.1-shaped file (version 1) with the then-stock
        // round-robin: migrates ONCE to balanced.
        let mut file = SettingsFile::default();
        file.settings.merge_policy = "round-robin".to_string();
        file.settings_version = 1;
        file.save(&path).expect("save v0.6.1 stock");
        let loaded = SettingsFile::load(&path);
        assert_eq!(
            loaded.settings.merge_policy, "balanced",
            "v0.6.x stock round-robin migrates to balanced"
        );

        // (c) CURRENT file with an explicit round-robin: never touched.
        let mut file = SettingsFile::default();
        file.settings.merge_policy = "round-robin".to_string();
        file.settings_version = SETTINGS_VERSION;
        file.save(&path).expect("save explicit round-robin");
        let loaded = SettingsFile::load(&path);
        assert_eq!(
            loaded.settings.merge_policy, "round-robin",
            "explicit round-robin on a current file is respected"
        );

        // (d) CURRENT file with an explicit failover: never touched.
        let mut file = SettingsFile::default();
        file.settings.merge_policy = "failover".to_string();
        file.settings_version = SETTINGS_VERSION;
        file.save(&path).expect("save explicit failover");
        let loaded = SettingsFile::load(&path);
        assert_eq!(
            loaded.settings.merge_policy, "failover",
            "explicit failover on a current file is respected"
        );

        // (e) Fresh default (no file at all) is balanced.
        std::fs::remove_file(&path).expect("remove settings");
        let fresh = SettingsFile::load(&path);
        assert_eq!(fresh.settings.merge_policy, "balanced");
        assert_eq!(fresh.settings_version, SETTINGS_VERSION);
    }

    /// D20: the unknown-policy fallback is round-robin (the new stock).
    #[test]
    fn unknown_merge_policy_falls_back_to_round_robin() {
        assert!(matches!(
            merge_policy_from_str("garbage"),
            MergePolicy::RoundRobin
        ));
        assert!(matches!(
            merge_policy_from_str("failover"),
            MergePolicy::Failover
        ));
        assert!(matches!(
            merge_policy_from_str("roundrobin"),
            MergePolicy::RoundRobin
        ));
        assert!(matches!(
            merge_policy_from_str("lowestlatency"),
            MergePolicy::LowestLatency
        ));
    }

    /// S10 regression: the GUI's pick-list sends the HYPHENATED names —
    /// before this fix "lowest-latency" (and "round-robin") fell into the
    /// unknown-value fallback, so the lowest-latency policy silently
    /// behaved as round-robin. S11: the two new policies parse too.
    #[test]
    fn hyphenated_merge_policy_names_parse() {
        assert!(matches!(
            merge_policy_from_str("round-robin"),
            MergePolicy::RoundRobin
        ));
        assert!(matches!(
            merge_policy_from_str("lowest-latency"),
            MergePolicy::LowestLatency
        ));
        assert!(matches!(
            merge_policy_from_str("balanced"),
            MergePolicy::Balanced
        ));
        assert!(matches!(
            merge_policy_from_str("priority"),
            MergePolicy::Priority
        ));
        assert!(is_known_merge_policy("balanced"));
        assert!(is_known_merge_policy("priority"));
        assert!(!is_known_merge_policy("fastest"));
    }

    #[test]
    fn engine_specs_for_binds_one_engine_per_adapter() {
        let profile = parse_share_link(VLESS_REALITY).expect("parse");
        // No selection → exactly one UNBOUND spec with the plain tag.
        let unbound = engine_specs_for(&profile, &[]);
        assert_eq!(unbound.len(), 1);
        assert_eq!(unbound[0].tag, profile.tag);
        assert_eq!(unbound[0].send_through, None);

        // Two adapters → two specs, tags embed the adapter name,
        // sendThrough pins each adapter's IPv4.
        let bonded = vec![
            BondedAdapter {
                id: "guid-wifi".into(),
                name: "Wi-Fi".into(),
                bind_ip: "192.168.1.42".into(),
            },
            BondedAdapter {
                id: "guid-eth".into(),
                name: "Ethernet".into(),
                bind_ip: "10.0.0.5".into(),
            },
        ];
        let specs = engine_specs_for(&profile, &bonded);
        assert_eq!(specs.len(), 2);
        assert_eq!(specs[0].tag, "synthetic-reality [Wi-Fi]");
        assert_eq!(specs[0].send_through.as_deref(), Some("192.168.1.42"));
        assert_eq!(specs[1].tag, "synthetic-reality [Ethernet]");
        assert_eq!(specs[1].send_through.as_deref(), Some("10.0.0.5"));

        // Duplicate friendly names get distinct tags (config/log filenames
        // derive from the tag and must never collide).
        let twins = vec![
            BondedAdapter {
                id: "a1".into(),
                name: "Ethernet".into(),
                bind_ip: "10.0.0.5".into(),
            },
            BondedAdapter {
                id: "a2".into(),
                name: "Ethernet".into(),
                bind_ip: "10.0.0.6".into(),
            },
        ];
        let specs = engine_specs_for(&profile, &twins);
        assert_ne!(specs[0].tag, specs[1].tag, "twin names must diverge");
    }

    #[tokio::test]
    async fn set_bonded_adapters_validates_persists_and_reconnects() {
        let echo = spawn_echo().await;
        let paths = scratch("bonded");
        write_settings(&paths, echo.port(), false);
        let svc = RealService::with(paths.clone(), Arc::new(FakeFactory { echo, fail: false }));
        let view = svc.import_link(VLESS_REALITY).await.expect("import");
        svc.set_active_profile(&view.tag).await.expect("active");

        // Unknown ids are rejected with a message naming the id.
        let err = svc
            .set_bonded_adapters(vec!["definitely-not-an-adapter-id".into()])
            .await
            .expect_err("unknown id must be rejected");
        assert!(err.contains("definitely-not-an-adapter-id"));

        // Machine-dependent part: use a REAL adapter id when the host has
        // one (Linux CI: eth0; Windows runners: several). None at all →
        // only the validation path above is exercisable; skip the rest.
        let adapters = svc.adapters().await;
        let Some(first) = adapters
            .iter()
            .find(|a| a.bind_ipv4().is_some() && !a.bind_is_apipa())
        else {
            return;
        };
        let pick = first.id.clone();

        svc.connect().await;
        assert_eq!(svc.status().await.state, ServiceState::Connected);
        let restarts_before = svc.status().await.restarts;

        // Applying a selection while connected restarts the session
        // (FakeFactory builds one link per bonded adapter).
        svc.set_bonded_adapters(vec![pick.clone()])
            .await
            .expect("valid selection");
        let snap = svc.status().await;
        assert_eq!(snap.state, ServiceState::Connected, "reconnected");
        assert!(snap.restarts > restarts_before, "a fresh connect ran");

        // The selection is persisted and reflected by adapters().
        let adapters = svc.adapters().await;
        let selected: Vec<_> = adapters.iter().filter(|a| a.selected).collect();
        assert_eq!(selected.len(), 1, "exactly one adapter selected");
        assert_eq!(selected[0].id, pick);

        // settings() carries it too; set_settings must NOT clobber it.
        let mut s = svc.settings().await;
        s.dark_mode = !s.dark_mode;
        svc.set_settings(s).await.expect("save settings");
        assert_eq!(
            svc.settings().await.bonded_adapters,
            vec![pick.clone()],
            "set_settings preserves the bonded selection"
        );

        // Clearing the selection restores the single unbound link and
        // restarts again.
        svc.set_bonded_adapters(Vec::new()).await.expect("clear");
        assert_eq!(svc.status().await.state, ServiceState::Connected);
        assert!(
            svc.adapters().await.iter().all(|a| !a.selected),
            "selection cleared"
        );
        let snap = svc.status().await;
        // Linux CI: IPv4 discovery is unavailable (mt-platform note), so
        // the resolved bonded list can be EMPTY → the single fake link
        // carries the name "fake-0". With a resolvable adapter the link
        // name embeds the adapter name. Both are correct; assert >=1 link.
        assert!(!snap.links.is_empty());
        svc.disconnect().await;
    }

    mod acceptance;
}
