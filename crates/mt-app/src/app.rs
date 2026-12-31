//! The GUI application: MVU model, messages, update loop, subscriptions.
//!
//! The app never touches credentials and never panics on service errors:
//! every service result maps to user-facing state. All widget styling comes
//! from [`crate::theme`] helpers built on `mt-m3` tokens.

use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use std::time::Duration;

use mt_service::{
    ExitInfo, MtService, ServiceEvent, ServiceState, SettingsView, StatusSnapshot, TcpPortRange,
};
use tokio::sync::broadcast;
use tokio::sync::Mutex as AsyncMutex;

use iced::widget::scrollable;

use crate::theme::MtTheme;
use crate::{logs_io, screens, settings_io, util, Element};

/// The six top-level screens (left navigation rail order).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Screen {
    Status,
    Servers,
    Adapters,
    Routing,
    Settings,
    Logs,
}

/// One local listener setting that can be moved away from an OS-excluded port.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LocalPortKind {
    Socks,
    Http,
}

impl Screen {
    /// Rail order.
    pub const ALL: [Screen; 6] = [
        Screen::Status,
        Screen::Servers,
        Screen::Adapters,
        Screen::Routing,
        Screen::Settings,
        Screen::Logs,
    ];

    /// Human label used in the rail and the screen title.
    pub const fn label(self) -> &'static str {
        match self {
            Screen::Status => "Status",
            Screen::Servers => "Servers",
            Screen::Adapters => "Adapters",
            Screen::Routing => "Routing",
            Screen::Settings => "Settings",
            Screen::Logs => "Logs",
        }
    }
}

/// Log level filter for the Logs screen (derived from the "LEVEL " prefix
/// convention of service log lines).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LogFilter {
    All,
    Info,
    Warning,
    Error,
}

impl LogFilter {
    /// Pick-list labels.
    pub const LABELS: [&'static str; 4] = ["all", "info", "warning", "error"];

    /// Maps a pick-list label back to the filter.
    pub fn from_label(l: &str) -> Self {
        match l {
            "info" => LogFilter::Info,
            "warning" => LogFilter::Warning,
            "error" => LogFilter::Error,
            _ => LogFilter::All,
        }
    }

    /// The pick-list label of this filter.
    pub fn label(self) -> &'static str {
        match self {
            LogFilter::All => "all",
            LogFilter::Info => "info",
            LogFilter::Warning => "warning",
            LogFilter::Error => "error",
        }
    }

    pub fn matches(self, line: &str) -> bool {
        match self {
            LogFilter::All => true,
            LogFilter::Info => line.starts_with("INFO") || line.starts_with("DEBUG"),
            LogFilter::Warning => line.starts_with("WARN"),
            LogFilter::Error => line.starts_with("ERROR"),
        }
    }
}

/// One editable row of the Routing rule editor.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RuleRow {
    /// One of: domain-suffix, domain-keyword, ip-cidr, any.
    pub kind: String,
    /// Match value (suffix, keyword, CIDR; ignored for `any`).
    pub value: String,
    /// One of: proxy, direct, reject.
    pub action: String,
}

/// One row of the Adapters screen: the service's adapter view plus the
/// DRAFT checkbox state (the view's own `selected` mirrors what is
/// persisted; the row's `selected` is what the user is editing).
#[derive(Debug, Clone)]
pub struct AdapterRow {
    pub view: mt_service::AdapterView,
    pub selected: bool,
    /// D20: per-interface graph expanded (arrow toggle).
    pub expanded: bool,
}

/// The parsed preview shown under the "add by paste" field.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedPreview {
    /// Protocol short name (vless/vmess/ss/trojan).
    pub protocol: String,
    /// Profile tag (from the link fragment).
    pub tag: String,
    /// "address:port".
    pub endpoint: String,
    /// Security + transport summary (reality/tls/none + tcp/ws/grpc).
    pub security: String,
}

impl From<&mt_links::Profile> for ParsedPreview {
    fn from(p: &mt_links::Profile) -> Self {
        let proto = match p.protocol {
            mt_links::Protocol::Vless => "vless",
            mt_links::Protocol::Vmess => "vmess",
            mt_links::Protocol::Trojan => "trojan",
            mt_links::Protocol::Shadowsocks => "ss",
        };
        let security = match &p.security {
            mt_links::Security::None => "none".to_string(),
            mt_links::Security::Tls { allow_insecure, .. } => if *allow_insecure {
                "tls (insecure)"
            } else {
                "tls"
            }
            .to_string(),
            mt_links::Security::Reality { .. } => "reality".to_string(),
        };
        let transport = match &p.transport {
            mt_links::Transport::Tcp => "tcp".to_string(),
            mt_links::Transport::Ws { .. } => "ws".to_string(),
            mt_links::Transport::Grpc { .. } => "grpc".to_string(),
            mt_links::Transport::HttpUpgrade { .. } => "httpupgrade".to_string(),
        };
        Self {
            protocol: proto.to_string(),
            tag: p.tag.clone(),
            endpoint: format!("{}:{}", p.address, p.port),
            security: format!("{security} / {transport}"),
        }
    }
}

/// Latency test state per profile id.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LatencyState {
    /// Request in flight.
    InFlight,
    /// Result: measured ms or an error string.
    Done(Result<u32, String>),
}

/// Startup flags (CLI).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Flags {
    /// `--smoke`: run the update loop headlessly, then exit 0.
    pub smoke: bool,
    /// `--fixture`: select a mock fixture for deterministic testing.
    pub fixture: Fixture,
    /// `--screen <name>`: open the GUI on a specific screen for capture rigs.
    pub initial_screen: Option<Screen>,
    /// `--activity-open`: open Logs with the Activity explorer visible.
    pub activity_open: bool,
    /// Emit capture diagnostics; enabled only by the stand-alone mock binary.
    #[cfg(feature = "mock")]
    pub mock_diagnostics: bool,
}

/// Mock fixture selection for deterministic testing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Fixture {
    /// Default mock with three bonded adapters.
    #[default]
    Default,
    /// No available or bonded adapters and no synthetic links.
    NoAdapters,
}

impl Flags {
    /// Parses the binary's arguments. Unknown flags are ignored so the root
    /// crate can forward extra arguments without breakage.
    pub fn from_args<I, S>(args: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        let mut flags = Flags::default();
        let mut args_iter = args.into_iter().peekable();
        while let Some(a) = args_iter.next() {
            let s = a.as_ref();
            if s == "--smoke" {
                flags.smoke = true;
            } else if s == "--fixture" {
                flags.fixture = match args_iter.next_if(|arg| !arg.as_ref().starts_with('-')) {
                    Some(val) => match val.as_ref() {
                        "default" => Fixture::Default,
                        "no-adapters" => Fixture::NoAdapters,
                        other => {
                            eprintln!("Unknown fixture '{}', using default", other);
                            Fixture::Default
                        }
                    },
                    None => {
                        eprintln!("Missing fixture value, using default");
                        Fixture::Default
                    }
                };
            } else if s == "--screen" {
                flags.initial_screen = match args_iter.next_if(|arg| !arg.as_ref().starts_with('-'))
                {
                    Some(val) => match val.as_ref().to_ascii_lowercase().as_str() {
                        "status" => Some(Screen::Status),
                        "servers" => Some(Screen::Servers),
                        "adapters" => Some(Screen::Adapters),
                        "routing" => Some(Screen::Routing),
                        "settings" => Some(Screen::Settings),
                        "logs" => Some(Screen::Logs),
                        other => {
                            eprintln!("Unknown screen '{}', using status", other);
                            None
                        }
                    },
                    None => {
                        eprintln!("Missing screen value, using status");
                        None
                    }
                };
            } else if s == "--activity-open" {
                flags.activity_open = true;
            }
        }
        flags
    }
}

/// Report returned by a completed smoke run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SmokeReport {
    /// Update ticks driven.
    pub ticks: usize,
    /// Service events pumped through the update loop.
    pub events_seen: usize,
    /// Number of view builds executed.
    pub views_built: usize,
}

/// Every mutation the GUI can perform.
#[derive(Debug, Clone)]
pub enum Message {
    Activity(crate::explorer::Control),
    /// Periodic refresh tick (1 s subscription).
    Tick,
    /// Settings viewport movement observed by the mock capture rig.
    #[cfg(feature = "mock")]
    MockSettingsScrolled(f32),
    /// A service event arrived (broadcast bridge).
    Event(ServiceEvent),
    /// Switch the active screen.
    Screen(Screen),
    /// The connect/disconnect switch changed.
    ConnectToggle(bool),
    /// Loaded status snapshot.
    StatusLoaded(StatusSnapshot),
    /// Loaded profile list.
    ProfilesLoaded(Vec<mt_service::ProfileView>),
    /// Paste field content changed.
    PasteChanged(String),
    /// Add the pasted link.
    PasteAdd,
    /// Clear the paste field.
    PasteClear,
    /// import_link finished.
    ImportDone(Result<mt_service::ProfileView, String>),
    /// set_active_profile(id) finished.
    ActiveSet(String, Result<(), String>),
    /// remove_profile(id) finished.
    ProfileRemoved(String, Result<(), String>),
    /// Request: test_latency(id).
    LatencyTest(String),
    /// test_latency(id) finished.
    LatencyTested(String, Result<u32, String>),
    /// Request: set_active_profile(id).
    SetActive(String),
    /// Request: remove_profile(id).
    RemoveProfile(String),
    /// Loaded routing rules (canonical copy).
    RulesLoaded(Vec<mt_service::RuleView>),
    /// Edited a rule's kind.
    RuleKind(usize, String),
    /// Edited a rule's value.
    RuleValue(usize, String),
    /// Edited a rule's action.
    RuleAction(usize, String),
    /// Append a blank rule row.
    RuleAdded,
    /// Remove rule row at index.
    RuleRemoved(usize),
    /// Push the edited rules to the service.
    RulesApply,
    /// set_routing_rules finished.
    RulesSaved(Result<(), String>),
    /// Discard unsaved rule edits.
    RulesReverted,
    /// S10: the exclusions-import file path field changed.
    RulesImportPathChanged(String),
    /// S10: import exclusions from the file at [`App::rules_import_path`].
    RulesImport,
    /// S10: the import finished (parsed rules, or an I/O / parse error).
    RulesImported(Result<mt_service::ExclusionImport, String>),
    /// Loaded settings (canonical copy).
    SettingsLoaded(SettingsView),
    /// A seed swatch was pressed.
    SeedSwatch(u32),
    /// The numeric seed field changed.
    SeedFieldChanged(String),
    /// Commit the numeric seed field.
    SeedCommitted,
    /// S18: appearance mode picked — "system" | "light" | "dark"
    /// (replaces the S9 dark-mode toggler).
    ThemeModePicked(String),
    /// S18: the accent color wheel was pressed (drag starts; the color
    /// under the cursor is picked immediately).
    WheelPressed,
    /// S18: the cursor moved over the wheel (local coords; live seed
    /// update while dragging).
    WheelMoved(iced::Point),
    /// S18: the wheel drag ended (release anywhere) — persist the seed.
    WheelReleased,
    /// System proxy toggled.
    SystemProxyToggled(bool),
    AutoReconnectToggled(bool),
    AutoReconnectUnlimited(bool),
    AutoReconnectAttemptsEdited(String),
    AutoReconnectIntervalEdited(String),
    AutoReconnectSaveLimits,
    RetryNow(u64),
    CancelRecovery(u64),
    /// Merge policy picked.
    MergePolicyPicked(String),
    /// Autostart toggled.
    AutostartToggled(bool),
    /// S23: "Reset all settings to defaults" pressed — the FIRST press
    /// arms the button (label + status line tell the user what a reset
    /// does), a SECOND press executes it. Any other setting change
    /// disarms.
    ResetSettingsPressed,
    /// set_settings finished.
    SettingsSaved(Result<(), String>),
    /// Inspect local TCP excluded-port ranges.
    CheckExcludedTcpPorts,
    /// The exclusion scan finished.
    ExcludedTcpPortsChecked(Result<Vec<TcpPortRange>, String>),
    /// The replacement field was typed into or an option selected.
    PortReplacementChanged(LocalPortKind, String),
    /// Apply a replacement to the selected local listener.
    ApplyPortReplacement(LocalPortKind),
    /// The fresh pre-apply exclusion re-scan finished.
    PortReplacementValidated(LocalPortKind, Result<Vec<TcpPortRange>, String>),
    /// Applying a local-listener replacement finished (with the port that
    /// was attempted — the in-memory setting only moves on Ok).
    PortReplacementSaved(LocalPortKind, u16, Result<(), String>),
    /// Logs level filter picked.
    LogFilterPicked(String),
    /// Clear the log buffer.
    LogsCleared,
    // --- S17: logs screen navigation + autoscroll (D27) ---
    /// Scroll the logs viewport to the very top (floating button).
    LogsScrollTop,
    /// Scroll the logs viewport to the very bottom (floating button).
    LogsScrollBottom,
    /// Toggle autoscroll-to-bottom on new log lines.
    LogsAutoscrollToggled,
    /// Loaded the adapter list (Adapters screen).
    AdaptersLoaded(Vec<mt_service::AdapterView>),
    /// An adapter checkbox flipped (draft state). Carries the stable
    /// adapter ID, not a display index: grouped/sorted rows reorder
    /// independently of `App::adapters`.
    AdapterToggled(String),
    /// D20: an adapter's per-interface graph expanded/collapsed.
    AdapterExpanded(String),
    /// S11: move a SELECTED adapter row within the priority order
    /// (stable adapter ID, delta −1/±1; ignored at the block edges and
    /// for unselected rows).
    AdapterMoved(String, i32),
    /// Push the drafted selection to the service.
    AdaptersApply,
    /// set_bonded_adapters finished.
    AdaptersSaved(Result<(), String>),
    /// Discard the draft, restore the persisted selection.
    AdaptersReverted,
    /// Re-enumerate adapters from the OS.
    AdaptersRefresh,
    AdaptersRefreshed(Vec<mt_service::AdapterView>),
    AdapterHelp,
    CompressionDetails,
    // --- S9: Status screen (server picker, exit probe) ---
    /// Server picked in the Status dropdown (set active + reconnect).
    StatusServerPicked(String),
    /// Run the exit-IP probe through the live tunnel.
    ExitProbe,
    /// Exit probe finished.
    ExitProbed(Result<ExitInfo, String>),
    // --- S9: Advanced settings ---
    SocksPortChanged(String),
    HttpPortChanged(String),
    MergePortChanged(String),
    /// E69: engine-log rotation threshold (bytes) edited.
    EngineLogMaxChanged(String),
    /// E69: rotated engine-log backups retained edited.
    EngineLogRetainedChanged(String),
    /// E69: per-listener connection cap edited.
    ListenerMaxConnsChanged(String),
    /// E72: tunnel-compression master switch (default OFF; takes effect
    /// at the next connect — turning OFF on a live stream bond
    /// reconnects safely instead of pretending).
    CompressionToggled(bool),
    /// E72: compression mode picked ("automatic" | "manual"). No-op
    /// while compression is OFF (the stored preference is preserved).
    CompressionModePicked(String),
    /// E72: compression algorithm picked ("automatic" | "zstd" | "lz4").
    /// No-op while compression is OFF.
    CompressionAlgorithmPicked(String),
    /// E72: strength slider moved (draft only — nothing persists until
    /// the release commit).
    CompressionStrengthDraft(u8),
    /// E72: strength slider released — persist the draft.
    CompressionStrengthCommitted,
    /// E72: expand/collapse the codec comparison section.
    CompressionCompareToggled,
    /// E72 (Q2): "Reconnect now" for persisted compression changes that
    /// do not auto-reconnect.
    ReconnectNow,
    /// E72: the explicit reconnect finished.
    ReconnectDone(Result<(), String>),
    AllowLanToggled(bool),
    LogLevelPicked(String),
    BondModePicked(String),
    ProbeTargetChanged(String),
    ExitUrlChanged(String),
    // --- S15: blended title bar, tray, close-to-tray (D25) ---
    /// A window event arrived (Opened/CloseRequested/Resized…).
    WindowEvent(iced::window::Id, iced::window::Event),
    /// The titlebar drag strip was pressed (drag; double = maximize).
    TitleDrag,
    /// The titlebar minimize button.
    TitleMinimize,
    /// The titlebar maximize/restore button.
    TitleMaximize,
    /// The titlebar close button (same path as the OS close request).
    TitleClose,
    /// Queried maximize state arrived (drives the □/▣ glyph).
    WindowMaximized(bool),
    /// "close to tray" toggled in Settings.
    CloseToTrayToggled(bool),
    /// An event from the tray icon (left click / menu selection).
    Tray(crate::tray::TrayEvent),
    // --- S16: titlebar right-click menu + always-on-top ---
    /// The mouse moved inside the window (anchors the context menu).
    CursorMoved(iced::Point),
    /// The titlebar was RIGHT-clicked (open the window menu there).
    TitleContext,
    /// A click landed outside the open window menu (close it).
    TitleContextDismiss,
    /// UI-25: the Escape key was pressed - dismiss the topmost overlay
    /// (window menu, Edit dialog, import preview, paste preview) or disarm
    /// the two-click reset. iced 0.13 has no widget focus traversal, so
    /// this is the keyboard safety net for mouse-only dismiss paths.
    Escape,
    /// A window-menu entry was picked.
    TitleMenu(TitleMenuItem),
    /// "always on top" toggled (window menu or Settings).
    AlwaysOnTopToggled(bool),
    // --- S19: server editing, speed test, kill switch, diagnostics ---
    /// Open the Edit dialog for a server (fetch the editable material).
    EditServer(String),
    /// `profile_details` finished (id + the prefill, or an error).
    EditLoaded(String, Result<mt_service::ProfileDetails, String>),
    /// One Edit-dialog field changed.
    EditField(EditField, String),
    /// Save the Edit dialog's draft (`update_profile`).
    EditSave,
    /// `update_profile` finished.
    EditSaved(Result<mt_service::ProfileView, String>),
    /// Close the Edit dialog without saving.
    EditCancel,
    /// Run the speed test through the active profile.
    SpeedTest,
    /// The speed test finished.
    SpeedTested(Result<mt_service::SpeedTestInfo, String>),
    /// S22: push the upload payload through the tunnel (the button
    /// appears only after the download test has concluded).
    SpeedTestUpload,
    /// S22: the upload test finished.
    SpeedUploadTested(Result<mt_service::SpeedTestInfo, String>),
    /// Kill switch toggled (Settings → Network).
    KillSwitchToggled(bool),
    /// S21 (feature o): the fair-share bandwidth scheduler toggle.
    QosToggled(bool),
    /// Diagnostics mode toggled (Settings → Diagnostics).
    DiagnosticsToggled(bool),
    /// The diagnostics file path arrived (init / after a toggle).
    DiagPath(Option<String>),
    /// S22: the log directory path arrived (init).
    LogDirLoaded(String),
    /// Speed-test URL changed (Settings → Advanced).
    SpeedUrlChanged(String),
    /// S22: upload-test URL changed (Settings → Advanced).
    SpeedUploadUrlChanged(String),
    // --- E75: Web Access Companion (Settings → Advanced) ---
    /// E75: master toggle of the Web Access Companion (default OFF —
    /// while OFF the local companion endpoint refuses all web-companion
    /// requests; preferences are preserved).
    WebCompanionToggled(bool),
    /// E75: mode picked ("auto" ranked ladder | "manual" single backend).
    WebCompanionModePicked(String),
    /// E75: backend picked ("auto" or one of the nine evaluated ids).
    WebCompanionBackendPicked(String),
    /// E75: ranked-fallback toggle (manual mode only).
    WebCompanionFallbackToggled(bool),
    /// E75: restore the companion block to stock defaults.
    WebCompanionDefaultsRestored,
    /// E75: expand/collapse the backend comparison table.
    WebCompanionCompareToggled,
    /// Open the log folder in the OS file manager.
    OpenLogsFolder,
    // --- UI-A/B/C: adapter search / sort / group ---
    /// The adapter search text changed.
    AdapterSearchChanged(String),
    /// The adapter sort axis changed.
    SelectedFirst(bool),
    AdapterSortChanged(mt_service::AdapterSortCriteria),
    /// The adapter sort direction changed.
    AdapterSortDirectionChanged(mt_service::SortDirection),
    /// The adapter grouping mode changed.
    AdapterGroupChanged(mt_service::AdapterGroupMode),
    // --- UI-D: settings import/export ---
    /// Open the native "save settings" dialog and write the portable file.
    ExportSettings,
    /// The settings export finished (Ok(Some(path)) / Ok(None)=cancelled /
    /// Err(msg)).
    SettingsExported(Result<Option<String>, String>),
    /// Open the native "open settings" dialog, validate the file and show a
    /// preview (no mutation until the user confirms).
    ImportSettings,
    /// The settings file finished validating.
    SettingsImported(Result<Option<settings_io::ImportPreview>, String>),
    /// Apply the preview through the service (transactional + rollback).
    SettingsImportConfirmed,
    /// Dismiss the preview without changing anything.
    SettingsImportCancelled,
    /// The service finished applying (or rolling back) the import.
    SettingsImportApplied(Result<SettingsView, String>),
    // --- UI-E: logs export ---
    /// Copy the visible log lines to the clipboard.
    CopyLogs,
    /// Open the native "save logs" dialog and write the redacted export.
    ExportLogs,
    /// The log export finished (Ok(Some(path)) / Ok(None)=cancelled /
    /// Err(msg)).
    LogsExported(Result<Option<String>, String>),
}

/// S16: one entry of the titlebar right-click window menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TitleMenuItem {
    AlwaysOnTop,
    Minimize,
    Maximize,
    Close,
}

/// S19: one editable field of the server-Edit dialog (indexes into
/// [`EditDraft`]'s string fields; the update() arm writes exactly one).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditField {
    Tag,
    Remark,
    Address,
    Port,
    Identity,
    Sni,
    Fingerprint,
    PublicKey,
    ShortId,
    SpiderX,
}

/// S19: the Edit dialog's draft state (all text fields are strings; the
/// service validates + converts on save).
#[derive(Debug, Clone)]
pub struct EditDraft {
    pub id: String,
    pub tag: String,
    pub remark: String,
    /// Read-only protocol label ("vless" …).
    pub protocol: String,
    pub address: String,
    pub port: String,
    pub identity: String,
    /// Read-only security label ("reality" …); the REALITY-only fields
    /// below render only when this is "reality".
    pub security: String,
    pub sni: String,
    pub fingerprint: String,
    pub public_key: String,
    pub short_id: String,
    pub spider_x: String,
    /// A save is in flight (disables the Save button).
    pub saving: bool,
    /// Last save error (shown in the dialog; keeps it open).
    pub error: Option<String>,
}

impl EditDraft {
    /// Prefill from the service's `profile_details` payload.
    pub fn from_details(d: mt_service::ProfileDetails) -> Self {
        Self {
            id: d.id,
            tag: d.tag,
            remark: d.remark,
            protocol: d.protocol,
            address: d.address,
            port: d.port,
            identity: d.identity,
            security: d.security,
            sni: d.sni,
            fingerprint: d.fingerprint,
            public_key: d.public_key,
            short_id: d.short_id,
            spider_x: d.spider_x,
            saving: false,
            error: None,
        }
    }

    /// The draft as a save payload (the service re-validates).
    pub fn to_details(&self) -> mt_service::ProfileDetails {
        mt_service::ProfileDetails {
            id: self.id.clone(),
            tag: self.tag.clone(),
            remark: self.remark.clone(),
            protocol: self.protocol.clone(),
            address: self.address.clone(),
            port: self.port.clone(),
            identity: self.identity.clone(),
            security: self.security.clone(),
            sni: self.sni.clone(),
            fingerprint: self.fingerprint.clone(),
            public_key: self.public_key.clone(),
            short_id: self.short_id.clone(),
            spider_x: self.spider_x.clone(),
        }
    }

    /// TRUE iff the security-layer fields apply (REALITY profiles only).
    pub fn is_reality(&self) -> bool {
        self.security.eq_ignore_ascii_case("reality")
    }
}

/// Valid routing rule kinds (matches the mt-net router matcher).
pub const RULE_KINDS: [&str; 4] = ["domainSuffix", "domainKeyword", "ipCidr", "any"];
/// Valid routing rule actions (matches the mt-net router actions).
pub const RULE_ACTIONS: [&str; 3] = ["proxy", "direct", "reject"];
/// Valid merge policies (matches the mt-net aggregator + the real
/// service's parser; the first entry is the stock default).
pub const MERGE_POLICIES: [&str; 5] = [
    "balanced",
    "round-robin",
    "priority",
    "failover",
    "lowest-latency",
];
/// Valid bond modes (S9): whole-connection spreading vs stream bonding.
pub const BOND_MODES: [&str; 2] = ["per-connection", "stream"];
/// Valid log levels (engine + service).
pub const LOG_LEVELS: [&str; 4] = ["error", "warning", "info", "debug"];
/// E72: valid tunnel-compression modes. "automatic" adapts levels
/// sender-locally; "manual" pins the slider-mapped level.
pub const COMPRESSION_MODES: [&str; 2] = ["automatic", "manual"];
/// E72: valid tunnel-compression algorithms (production v1 approves
/// only Zstandard + LZ4 Frame; "automatic" prefers Zstandard).
pub const COMPRESSION_ALGORITHMS: [&str; 3] = ["automatic", "zstd", "lz4"];
/// E75: static evaluation summary of the nine web-retrieval backends
/// (Execution 75 §8): (id, license, deployment rule). Benchmark ranks are
/// served live by the server gateway (/admin/backends), not duplicated here.
pub const WEB_COMPANION_BACKEND_INFO: [(&str, &str, &str); 9] = [
    ("flaresolverr", "MIT", "permissive — may ship bundled"),
    ("trawl", "AGPL-3.0", "separate service only — never bundled"),
    ("byparr", "GPL-3.0", "separate service only — never bundled"),
    (
        "solverr",
        "GPL-3.0",
        "separate service only — never bundled",
    ),
    ("scrapling", "BSD-3-Clause", "permissive — may ship bundled"),
    ("crawl4ai", "Apache-2.0", "permissive — may ship bundled"),
    (
        "firecrawl",
        "AGPL-3.0",
        "separate service only — never bundled",
    ),
    (
        "browserless",
        "SSPL-1.0 / commercial",
        "internal owner-operated use only",
    ),
    (
        "fastcrw",
        "AGPL-3.0",
        "separate service only — never bundled",
    ),
];
/// S23: quiet ticks before a debounced window-size save (1 tick ≈ 1 s;
/// 2 keeps a drag's writes to one at the end).
pub const WINDOW_SAVE_DEBOUNCE_TICKS: u32 = 2;
/// S23: the persisted window size is clamped to the window's own
/// min_size (run_app) before it ever reaches settings.json.
pub const WINDOW_MIN_W: u32 = 880;
pub const WINDOW_MIN_H: u32 = 580;
/// Bandwidth graph window, one sample per Throughput event (1 s ticks).
pub const RATE_HISTORY_LEN: usize = 120;
const PORT_REPLACEMENT_CANDIDATES: [u16; 18] = [
    10808, 10809, 8080, 8081, 18080, 18081, 20808, 20809, 28080, 28081, 30080, 30081, 40080, 40081,
    18000, 18001, 20080, 20081,
];

fn port_replacement_options(ranges: &[TcpPortRange], occupied: u16) -> Vec<String> {
    PORT_REPLACEMENT_CANDIDATES
        .iter()
        .copied()
        .filter(|port| *port != occupied && !ranges.iter().any(|range| range.contains(*port)))
        .map(|port| port.to_string())
        .collect()
}

/// Static validation of a replacement listener port against a FRESH
/// exclusion scan and the OTHER local listener. Pure — every branch is
/// unit-tested. The remote merge-daemon port is deliberately NOT consulted
/// here: Windows exclusions only affect ports bound on the local machine.
fn validate_replacement_port(
    ranges: &[TcpPortRange],
    kind: LocalPortKind,
    raw: &str,
    current: u16,
    other: u16,
) -> Result<u16, String> {
    let label = match kind {
        LocalPortKind::Socks => "SOCKS",
        LocalPortKind::Http => "HTTP",
    };
    if current == 0 || !ranges.iter().any(|range| range.contains(current)) {
        return Err(format!("{label} port is no longer reported as excluded."));
    }
    let Ok(port) = raw.trim().parse::<u16>() else {
        return Err(format!("{label}: enter a port number from 1 to 65535."));
    };
    if port == 0 {
        return Err(format!("{label}: port 0 cannot replace an excluded port."));
    }
    if ranges.iter().any(|range| range.contains(port)) {
        return Err(format!("Port {port} is also excluded by Windows."));
    }
    if port == other {
        return Err(format!(
            "Port {port} is already used by the other local listener."
        ));
    }
    Ok(port)
}

/// Occupied-probe + persistence for one validated replacement port
/// (`settings` is the current draft — the replacement is written HERE, so
/// an Err leaves the caller's in-memory settings untouched). The occupied
/// probe is a moment-in-time hint; the real listener bind remains the
/// final authority and reports its own failure if the race is lost.
async fn persist_replacement_port(
    svc: Arc<dyn MtService>,
    kind: LocalPortKind,
    mut settings: SettingsView,
    port: u16,
) -> Result<u16, String> {
    if svc.listener_port_occupied(port).await {
        return Err(format!(
            "Port {port} appears to be in use by another process — pick another."
        ));
    }
    match kind {
        LocalPortKind::Socks => settings.socks_port = port,
        LocalPortKind::Http => settings.http_port = port,
    }
    svc.set_settings(settings).await?;
    Ok(port)
}

/// The GUI view model.
pub struct App {
    pub adapter_help: bool,
    pub compression_details: bool,
    pub(crate) explorer: crate::explorer::Explorer,
    /// The service backend (mock in standalone builds; real in wave 3).
    pub service: Arc<dyn MtService>,
    /// Broadcast receiver bridged into the events subscription (guarded so
    /// both the subscription stream and the lag-pump can drain it).
    pub events_rx: Arc<AsyncMutex<broadcast::Receiver<ServiceEvent>>>,
    /// Startup flags.
    pub flags: Flags,
    /// Active screen.
    pub screen: Screen,
    /// Theme snapshot (re-derived on seed/dark changes — live re-theme).
    pub theme: MtTheme,
    /// Latest status snapshot.
    pub status: Option<StatusSnapshot>,
    pub recovery_attempts_draft: Option<String>,
    pub recovery_interval_draft: Option<String>,
    /// Latest throughput sample (up_bps, down_bps).
    pub throughput: Option<(u64, u64)>,
    /// Profiles for the Servers screen.
    pub profiles: Vec<mt_service::ProfileView>,
    /// Paste field content.
    pub paste: String,
    /// Parse preview of the paste field.
    pub paste_preview: Option<Result<ParsedPreview, String>>,
    /// Transient user-facing notice (import/remove errors, confirmations).
    pub notice: Option<String>,
    /// Editable routing rules (draft).
    pub rules: Vec<RuleRow>,
    /// Canonical routing rules as last loaded/saved.
    pub rules_saved: Vec<RuleRow>,
    /// Routing editor status line.
    pub rules_status: Option<String>,
    /// S10: path of the exclusions file to import (Routing screen).
    pub rules_import_path: String,
    /// Adapters screen rows (service view + draft selection).
    pub adapters: Vec<AdapterRow>,
    /// Adapters screen status line.
    pub adapters_status: Option<String>,
    /// Settings draft (mutated live, saved immediately on change).
    pub settings: SettingsView,
    /// Numeric seed field text.
    pub seed_text: String,
    /// Settings status line.
    pub settings_status: Option<String>,
    /// Last Windows TCP exclusion scan; errors remain distinct from an
    /// empty exclusion list.
    pub excluded_tcp_port_ranges: Option<Result<Vec<TcpPortRange>, String>>,
    /// A Windows TCP exclusion scan is currently running.
    pub checking_tcp_port_ranges: bool,
    /// A replacement-port Apply is in flight END TO END (its re-scan,
    /// validation, occupied-probe and persistence — until the save
    /// confirmation or a terminal failure). While set, a second Apply
    /// (double-click, the other listener, an edited value) and a fresh
    /// Check are dropped: two concurrent persists would race their
    /// settings snapshots and could land them out of order. The disabled
    /// Apply/Check buttons make the drop visible instead of silent.
    pub port_replacement_in_flight: bool,
    /// Replacement port text for each local listener.
    pub socks_port_replacement: String,
    pub http_port_replacement: String,
    /// Editable dropdowns with candidate ports, refreshed after a scan.
    pub socks_port_combo: iced::widget::combo_box::State<String>,
    pub http_port_combo: iced::widget::combo_box::State<String>,
    /// Status and validation feedback for port inspection/replacement.
    pub port_exclusion_status: Option<String>,
    /// S23: the reset-to-defaults button is ARMED (one click warns, the
    /// second executes; any other settings change disarms).
    pub reset_armed: bool,
    /// S23: a reset is being persisted — when the save finishes, the
    /// status line says "reset to defaults" instead of plain "saved".
    pub settings_reset_pending: bool,
    /// E72: the codec-comparison section in Settings is expanded.
    pub compression_compare_open: bool,
    /// E75: the web-retrieval backend comparison table in Settings is
    /// expanded.
    pub web_companion_compare_open: bool,
    /// E72: in-progress strength-slider drag (draft only; persisted on
    /// release via `Message::CompressionStrengthCommitted`).
    pub compression_strength_draft: Option<u8>,
    /// S23: the persisted window size changed and is waiting for the
    /// debounce to settle (resize events stream continuously during a
    /// drag; writes happen only after WINDOW_SAVE_DEBOUNCE_TICKS quiet
    /// ticks).
    pub window_save_pending: bool,
    /// S23: how many quiet ticks since the last Resized event (only
    /// meaningful while [`Self::window_save_pending`] is set).
    pub window_quiet_ticks: u32,
    /// Latency test states per profile id.
    pub latency: HashMap<String, LatencyState>,
    /// Log buffer (ring, capped).
    pub logs: VecDeque<String>,
    /// Logs level filter.
    pub log_filter: LogFilter,
    /// Bandwidth graph samples: (up_bps, down_bps) per second, newest last
    /// (S9 / D19). Cleared on connect/disconnect.
    pub rate_history: VecDeque<(u64, u64)>,
    /// D20: per-ADAPTER rate samples (same shape as [`Self::rate_history`]),
    /// keyed by adapter id — one series per Adapters-screen row, driving
    /// the expandable per-interface graphs.
    pub adapter_rates: HashMap<String, VecDeque<(u64, u64)>>,
    /// D20: last seen CUMULATIVE (up, down) per link name, the delta base
    /// for [`Self::adapter_rates`] (links report lifetime byte counters;
    /// the graph needs bytes/second).
    pub link_last_bytes: HashMap<String, (u64, u64)>,
    /// Exit probe result for the Status screen (None = never run).
    pub exit: Option<Result<ExitInfo, String>>,
    /// An exit probe is in flight.
    pub exit_probing: bool,
    /// S15: the main window's iced id (captured from the first Opened
    /// event; window Tasks need it).
    pub window_id: Option<iced::window::Id>,
    /// S15: maximize state for the titlebar restore glyph.
    pub window_maximized: bool,
    /// S15: last titlebar press (double-click-to-maximize detect).
    pub last_title_press: Option<std::time::Instant>,
    /// S15: the in-app tray handle (None on non-Windows / spawn failure).
    pub tray: Option<crate::tray::TrayHandle>,
    /// S15: tray event receiver bridged into the subscription.
    pub tray_rx:
        Option<Arc<AsyncMutex<tokio::sync::mpsc::UnboundedReceiver<crate::tray::TrayEvent>>>>,
    /// S15: last tooltip text pushed to the tray (dedup on tick).
    pub tray_tip: String,
    /// S15: last Quick Settings model pushed to the tray (dedup).
    pub tray_model: Option<Vec<crate::tray::QuickEntry>>,
    /// S16: last cursor position inside the window (anchors the
    /// titlebar context menu; None until the first move).
    pub cursor: Option<iced::Point>,
    /// S16: current window size (clamps the context menu on screen).
    pub window_size: Option<iced::Size>,
    /// S16: the open titlebar window menu's anchor (None = closed).
    pub title_menu: Option<iced::Point>,
    /// S16: session-cumulative (up, down) bytes — the tray tooltip's
    /// "volume so far" (reset when the tunnel leaves Connected).
    pub session_bytes: (u64, u64),
    /// S16: tray icon style last pushed (dedup; starts Mono — the app
    /// boots not-connected).
    pub tray_icon: crate::tray::TrayIcon,
    /// S17: autoscroll the logs viewport to the bottom as new lines land
    /// (default ON — a log viewer should track the tail until the user
    /// opts out; the toggle lives in the Logs toolbar).
    pub logs_autoscroll: bool,
    /// S18: last-detected OS dark preference (System mode resolves through
    /// it; `MT_THEME_SYSTEM_DARK` env override for the rig).
    pub sys_dark: bool,
    /// S18: Tick counter for the System-mode OS preference re-poll.
    pub sys_poll: u32,
    /// S18: the accent wheel drag is in progress (seed updates live, the
    /// pick persists on release).
    pub wheel_dragging: bool,
    /// S18: last cursor position inside the wheel (local coords) — the
    /// press picks the color under the cursor without needing a move.
    pub wheel_cursor: Option<iced::Point>,
    /// S19: the open server-Edit dialog (None = closed). Holds the draft
    /// fields + the save-in-flight flag; opens via `Message::EditServer`.
    pub edit: Option<EditDraft>,
    /// S19: last speed-test result for the Status screen (None = never
    /// run).
    pub speed: Option<Result<mt_service::SpeedTestInfo, String>>,
    /// S19: a speed test is in flight (drives the card's button state).
    pub speed_testing: bool,
    /// S22: the upload-test result (right column of the merged panel;
    /// the button appears after the download test concluded).
    pub speed_up: Option<Result<mt_service::SpeedTestInfo, String>>,
    /// S22: an upload test is in flight.
    pub speed_up_testing: bool,
    /// S19: the diagnostics log file currently being written (Settings
    /// screen; None when the mode is off).
    pub diag_path: Option<String>,
    /// S22: the service's log directory (fetched once at init; the
    /// "Open log folder" button opens it in EVERY state).
    pub log_dir: Option<String>,
    // --- UI-A/B/C: adapter search / sort / group (Adapters screen) ---
    /// Live search text on the Adapters screen (filters name/description/IP).
    pub adapter_search: String,
    /// Current sort axis for the Adapters screen.
    pub adapter_sort_criteria: mt_service::AdapterSortCriteria,
    /// Current sort direction for the Adapters screen.
    pub adapter_sort_direction: mt_service::SortDirection,
    /// Current grouping mode for the Adapters screen.
    pub adapter_group_mode: mt_service::AdapterGroupMode,
    // --- UI-D: settings import/export (Settings screen) ---
    /// Last settings import/export outcome (Ok(message) / Err(msg)).
    pub export_settings_result: Option<Result<String, String>>,
    /// Validated import awaiting explicit confirmation.
    pub settings_import_preview: Option<settings_io::ImportPreview>,
    /// A native dialog / file read is in flight.
    pub settings_dialog_busy: bool,
    /// A service apply (or its rollback) is in flight.
    pub settings_import_busy: bool,
    // --- UI-E: logs export (Logs screen) ---
    /// Last log copy/export outcome (Ok(message) / Err(msg)).
    pub export_logs_result: Option<Result<String, String>>,
    /// A native log save dialog / write is in flight.
    pub logs_export_busy: bool,
}

/// S17: the release version shown next to the app name in the titlebar.
/// Inherited from the workspace package version (one-line release bumps).
pub fn app_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

/// S19 (review fix): should the Status screen show the KILL SWITCH banner?
/// Pure gate (unit-tested): the switch is armed AND the tunnel FAILED —
/// the give_up path engages the black hole exactly in that state.
pub fn kill_switch_banner_visible(state: ServiceState, kill_switch: bool) -> bool {
    kill_switch && state == ServiceState::Failed
}

/// Apply a settings import through the service transactionally. A rejected
/// save triggers one compensating write of `previous`; the returned error
/// says whether that rollback succeeded so the UI can be honest about it.
async fn apply_settings_transaction(
    service: Arc<dyn MtService>,
    target: SettingsView,
    previous: SettingsView,
) -> Result<SettingsView, String> {
    match service.set_settings(target.clone()).await {
        Ok(()) => Ok(target),
        Err(e) => match service.set_settings(previous).await {
            Ok(()) => Err(format!("{e}; the previous settings were restored")),
            Err(rollback) => Err(format!("{e}; ROLLBACK ALSO FAILED: {rollback}")),
        },
    }
}

impl App {
    /// Bare constructor with empty state (service loads fill it).
    pub fn new(service: Arc<dyn MtService>, flags: Flags) -> Self {
        let events_rx = Arc::new(AsyncMutex::new(service.events()));
        let seed_text = String::new();
        // S23: the pre-load placeholder IS the stock view (seed
        // 0x6750A4 = SEED_SWATCHES[0], balanced, per-connection,
        // warning — the same values the literals used to spell out).
        let settings = SettingsView::default();
        // S18: detect the OS appearance once so the System mode (the
        // stock default) starts honest.
        let sys_dark = crate::theme::system_prefers_dark();
        Self {
            theme: MtTheme::derive(settings.theme_seed, settings.effective_dark(sys_dark)),
            service,
            events_rx,
            flags,
            screen: flags.initial_screen.unwrap_or(Screen::Status),
            status: None,
            recovery_attempts_draft: None,
            recovery_interval_draft: None,
            throughput: None,
            profiles: Vec::new(),
            paste: String::new(),
            paste_preview: None,
            notice: None,
            rules: Vec::new(),
            rules_saved: Vec::new(),
            rules_status: None,
            rules_import_path: String::new(),
            adapters: Vec::new(),
            adapters_status: None,
            settings,
            seed_text,
            settings_status: None,
            excluded_tcp_port_ranges: None,
            checking_tcp_port_ranges: false,
            port_replacement_in_flight: false,
            socks_port_replacement: String::new(),
            http_port_replacement: String::new(),
            socks_port_combo: iced::widget::combo_box::State::new(Vec::new()),
            http_port_combo: iced::widget::combo_box::State::new(Vec::new()),
            port_exclusion_status: None,
            // S23
            reset_armed: false,
            settings_reset_pending: false,
            compression_compare_open: false,
            web_companion_compare_open: false,
            compression_strength_draft: None,
            window_save_pending: false,
            window_quiet_ticks: 0,
            latency: HashMap::new(),
            logs: VecDeque::new(),
            log_filter: LogFilter::All,
            rate_history: VecDeque::new(),
            adapter_rates: HashMap::new(),
            link_last_bytes: HashMap::new(),
            exit: None,
            exit_probing: false,
            window_id: None,
            window_maximized: false,
            last_title_press: None,
            tray: None,
            tray_rx: None,
            tray_tip: String::new(),
            tray_model: None,
            // S16
            cursor: None,
            window_size: None,
            title_menu: None,
            session_bytes: (0, 0),
            tray_icon: crate::tray::TrayIcon::Mono,
            // S17
            logs_autoscroll: true,
            adapter_help: false,
            compression_details: false,
            explorer: Default::default(),
            // S18
            sys_dark,
            sys_poll: 0,
            wheel_dragging: false,
            wheel_cursor: None,
            // S19
            edit: None,
            speed: None,
            speed_testing: false,
            // S22
            speed_up: None,
            speed_up_testing: false,
            diag_path: None,
            log_dir: None,
            // UI-A/B/C: adapter search/sort/group default to stock.
            adapter_search: String::new(),
            adapter_sort_criteria: mt_service::AdapterSortCriteria::default(),
            adapter_sort_direction: mt_service::SortDirection::default(),
            adapter_group_mode: mt_service::AdapterGroupMode::default(),
            // UI-D: settings import/export idle.
            export_settings_result: None,
            settings_import_preview: None,
            settings_dialog_busy: false,
            settings_import_busy: false,
            // UI-E: logs export idle.
            export_logs_result: None,
            logs_export_busy: false,
        }
    }

    /// Synchronous init for the iced runtime: returns the app plus a task
    /// batch that loads all screen data. The tray is spawned here — its
    /// lifetime is the app's (Windows; the stub returns None elsewhere),
    /// and NEVER in `init_async` (smoke/tests must not create real
    /// notification icons).
    pub fn init(service: Arc<dyn MtService>, flags: Flags) -> (Self, iced::Task<Message>) {
        let mut app = Self::new(service, flags);
        if app.flags.activity_open {
            app.screen = Screen::Logs;
            app.explorer.visible = true;
            app.explorer.refresh(app.service.as_ref());
        }
        // S16: the app boots not-connected → the monochrome tray icon.
        let initial_icon = crate::tray::TrayIcon::Mono;
        if let Some((handle, rx)) = crate::tray::spawn(
            crate::tray::tooltip(ServiceState::Disconnected, ""),
            crate::tray::model_from(None, &[]),
            initial_icon,
        ) {
            app.tray = Some(handle);
            app.tray_tip = crate::tray::tooltip(ServiceState::Disconnected, "");
            app.tray_model = Some(crate::tray::model_from(None, &[]));
            app.tray_icon = initial_icon;
            app.tray_rx = Some(Arc::new(AsyncMutex::new(rx)));
        }
        let tasks = [
            app.refresh_status(),
            app.load_profiles(),
            app.load_rules(),
            app.load_settings(),
            app.load_adapters(),
            app.fetch_diag_path(),
            app.fetch_log_dir(),
        ];
        (app, iced::Task::batch(tasks))
    }

    /// Async init for `--smoke` and tests: awaits the loads directly (no
    /// iced executor available outside the runtime).
    pub async fn init_async(service: Arc<dyn MtService>, flags: Flags) -> Self {
        let mut app = Self::new(service, flags);
        app.status = Some(app.service.status().await);
        app.profiles = app.service.profiles().await;
        app.rules = app
            .service
            .routing_rules()
            .await
            .into_iter()
            .map(|r| RuleRow {
                kind: r.kind,
                value: r.value,
                action: r.action,
            })
            .collect();
        app.rules_saved = app.rules.clone();
        app.settings = app.service.settings().await;
        app.seed_text = app.settings.theme_seed.to_string();
        app.diag_path = app.service.diagnostics_path().await;
        app.log_dir = Some(app.service.log_dir().await);
        // S18: resolve light/dark through the picked mode + OS preference.
        app.sys_dark = crate::theme::system_prefers_dark();
        app.theme.rederive(
            app.settings.theme_seed,
            app.settings.effective_dark(app.sys_dark),
        );
        app.adapters = app
            .service
            .adapters()
            .await
            .into_iter()
            .map(|view| AdapterRow {
                selected: view.selected,
                expanded: false,
                view,
            })
            .collect();
        app.seed_initial_logs();
        if app.flags.activity_open {
            app.screen = Screen::Logs;
            app.explorer.visible = true;
            app.explorer.refresh(app.service.as_ref());
        }
        app
    }

    /// Seeds the log buffer with a header line (real history lives on the
    /// service side; the GUI shows what it receives).
    fn seed_initial_logs(&mut self) {
        util::push_log(
            &mut self.logs,
            "INFO  gui: session started (log buffer only holds this session)".to_string(),
        );
    }

    // ------------------------------------------------------------------
    // Task helpers
    // ------------------------------------------------------------------

    fn refresh_status(&self) -> iced::Task<Message> {
        let svc = Arc::clone(&self.service);
        iced::Task::perform(async move { svc.status().await }, Message::StatusLoaded)
    }

    fn load_profiles(&self) -> iced::Task<Message> {
        let svc = Arc::clone(&self.service);
        iced::Task::perform(async move { svc.profiles().await }, Message::ProfilesLoaded)
    }

    fn load_rules(&self) -> iced::Task<Message> {
        let svc = Arc::clone(&self.service);
        iced::Task::perform(
            async move { svc.routing_rules().await },
            Message::RulesLoaded,
        )
    }

    fn load_settings(&self) -> iced::Task<Message> {
        let svc = Arc::clone(&self.service);
        iced::Task::perform(async move { svc.settings().await }, Message::SettingsLoaded)
    }

    /// S19: refresh the diagnostics file path shown on the Settings screen
    /// (the service creates the file when the mode turns on).
    fn fetch_diag_path(&self) -> iced::Task<Message> {
        let svc = Arc::clone(&self.service);
        iced::Task::perform(
            async move { svc.diagnostics_path().await },
            Message::DiagPath,
        )
    }

    /// S22: the log directory for the "Open log folder" button (fetched
    /// once at boot; the button opens it in every state).
    fn fetch_log_dir(&self) -> iced::Task<Message> {
        let svc = Arc::clone(&self.service);
        iced::Task::perform(async move { svc.log_dir().await }, Message::LogDirLoaded)
    }

    fn load_adapters(&self) -> iced::Task<Message> {
        let svc = Arc::clone(&self.service);
        iced::Task::perform(async move { svc.adapters().await }, Message::AdaptersLoaded)
    }

    /// UI-A/B/C: the filtered, sorted, grouped adapter rows for the Adapters
    /// screen. Returns (group_label, rows) pairs — each row is an owned
    /// `AdapterRow` clone so the GUI can still read the DRAFT checkbox state
    /// (`selected`) without borrowing `self.adapters` across view build.
    ///
    /// Search, sort and grouping semantics live in `mt-service` so the GUI
    /// and the tests share one implementation. Group labels stay in their
    /// canonical order with empty groups omitted, and switching the group
    /// mode never touches the search/sort fields.
    pub fn adapter_groups(&self) -> Vec<(String, Vec<AdapterRow>)> {
        let filtered: Vec<AdapterRow> = self
            .adapters
            .iter()
            .filter(|r| mt_service::adapter_matches_search(&r.view, &self.adapter_search))
            .cloned()
            .collect();

        // Extract before sorting: draft order is the user's bonding priority.
        let (selected, mut filtered): (Vec<_>, Vec<_>) = filtered
            .into_iter()
            .partition(|row| self.settings.selected_first && row.selected);
        filtered.sort_by(|a, b| {
            mt_service::compare_adapters(
                &a.view,
                &b.view,
                self.adapter_sort_criteria,
                self.adapter_sort_direction,
            )
        });

        let mut groups: Vec<(String, Vec<AdapterRow>)> = self
            .adapter_group_mode
            .labels()
            .iter()
            .map(|label| ((*label).to_string(), Vec::new()))
            .collect();
        let mut offline = Vec::new();
        for row in filtered {
            if self.settings.selected_first && !row.view.up {
                offline.push(row);
                continue;
            }
            let label = mt_service::adapter_group_label(&row.view, self.adapter_group_mode);
            if let Some((_, rows)) = groups.iter_mut().find(|(l, _)| l == label) {
                rows.push(row);
            }
        }
        groups.insert(0, ("Selected · bonding priority".into(), selected));
        groups.push(("Disconnected".into(), offline));
        groups.retain(|(_, rows)| !rows.is_empty());
        groups
    }

    /// D20: one per-interface rate sample from a fresh status snapshot.
    ///
    /// Links (per-connection mode) and bond carriers (stream mode) both
    /// report CUMULATIVE wire byte counters named `"<profile> [<adapter>]"`
    /// (the engine tag; the unbound single link has no bracket). For every
    /// adapter row we match its links, take the 1 s DELTA of the counters,
    /// and append `(up_bps, down_bps)` to that adapter's series. A counter
    /// reset (reconnect inside the same Connected state, engine respawn)
    /// yields a saturated zero delta for one sample — the graph dips, as it
    /// should.
    ///
    /// Sampling rides the 1 s `StatusLoaded` cadence (the same clock the
    /// combined graph uses), so "bps" here is "bytes since the previous
    /// snapshot" — Task-Manager-accurate for a 1 s poll.
    pub fn sample_adapter_rates(&mut self, snap: &StatusSnapshot) {
        // New per-adapter sample accumulation.
        let mut deltas: HashMap<String, (u64, u64)> = HashMap::new();
        for link in &snap.links {
            let cur = (link.bytes_up, link.bytes_down);
            let prev = self
                .link_last_bytes
                .insert(link.name.clone(), cur)
                .unwrap_or(cur); // first sight → delta 0 (no fake spike)
                                 // S16: session totals from the same counters — a counter
                                 // RESET (engine respawn / reconnect inside Connected) counts
                                 // its full value, not zero, so the totals never dip.
            if prev != cur {
                let (du, dd) = if cur >= prev {
                    (cur.0 - prev.0, cur.1 - prev.1)
                } else {
                    cur
                };
                self.session_bytes.0 = self.session_bytes.0.saturating_add(du);
                self.session_bytes.1 = self.session_bytes.1.saturating_add(dd);
            }
            let (du, dd) = (cur.0.saturating_sub(prev.0), cur.1.saturating_sub(prev.1));
            // Map the link to every adapter row whose name it carries.
            let mut matched = false;
            for row in &self.adapters {
                if link_matches_adapter(&link.name, &row.view.name) {
                    let e = deltas.entry(row.view.id.clone()).or_default();
                    e.0 = e.0.saturating_add(du);
                    e.1 = e.1.saturating_add(dd);
                    matched = true;
                }
            }
            if !matched {
                // Unbound single link (no adapter selected): it feeds the
                // combined graph via Throughput; no per-adapter row owns it.
                tracing::debug!(link = %link.name, "link maps to no adapter row");
            }
        }
        // Drop link entries that vanished (reconnect with fewer links) so
        // stale names never poison a later delta base.
        self.link_last_bytes
            .retain(|name, _| snap.links.iter().any(|l| &l.name == name));
        // Append one sample to EVERY adapter series (zeros included — a
        // flat line is the honest signal for "this NIC carries nothing").
        for row in &self.adapters {
            let series = self.adapter_rates.entry(row.view.id.clone()).or_default();
            let sample = deltas.get(&row.view.id).copied().unwrap_or((0, 0));
            series.push_back(sample);
            while series.len() > RATE_HISTORY_LEN {
                series.pop_front();
            }
        }
    }

    /// One numeric advanced field: parse (empty = 0), apply to the draft,
    /// save; invalid input is reported in the settings status line and NOT
    /// persisted.
    fn advanced_port_field(
        &mut self,
        apply: impl FnOnce(&mut SettingsView, u16),
        raw: String,
        label: &str,
    ) -> iced::Task<Message> {
        let trimmed = raw.trim().to_string();
        let parsed: Option<u16> = if trimmed.is_empty() {
            Some(0)
        } else {
            trimmed.parse().ok()
        };
        match parsed {
            Some(v) => {
                apply(&mut self.settings, v);
                self.save_settings(self.settings.clone())
            }
            None => {
                self.settings_status = Some(format!("{label}: enter a port number (0-65535)"));
                iced::Task::none()
            }
        }
    }

    /// E69: one generic numeric advanced field (empty = 0), same
    /// parse-apply-save discipline as [`Self::advanced_port_field`].
    /// Downstream clamps apply (engine rotation retained ≤16, listener
    /// cap ≤100_000), so any parseable u64 is accepted here.
    fn advanced_number_field(
        &mut self,
        apply: impl FnOnce(&mut SettingsView, u64),
        raw: String,
        label: &str,
    ) -> iced::Task<Message> {
        let trimmed = raw.trim().to_string();
        let parsed: Option<u64> = if trimmed.is_empty() {
            Some(0)
        } else {
            trimmed.parse().ok()
        };
        match parsed {
            Some(v) => {
                apply(&mut self.settings, v);
                self.save_settings(self.settings.clone())
            }
            None => {
                self.settings_status = Some(format!("{label}: enter a non-negative number"));
                iced::Task::none()
            }
        }
    }

    /// Adopt a fresh exclusion scan into GUI state and refresh the
    /// replacement suggestion dropdowns from it.
    fn adopt_exclusion_scan(&mut self, ranges: Vec<TcpPortRange>) {
        let socks = port_replacement_options(&ranges, self.settings.http_port);
        let http = port_replacement_options(&ranges, self.settings.socks_port);
        self.socks_port_combo = iced::widget::combo_box::State::new(socks);
        self.http_port_combo = iced::widget::combo_box::State::new(http);
        self.excluded_tcp_port_ranges = Some(Ok(ranges));
    }

    fn save_settings(&mut self, s: SettingsView) -> iced::Task<Message> {
        self.save_settings_with(s, Message::SettingsSaved)
    }

    fn save_settings_with(
        &mut self,
        s: SettingsView,
        completion: impl Fn(Result<(), String>) -> Message + Send + 'static,
    ) -> iced::Task<Message> {
        // S23: any settings mutation disarms the pending reset (the
        // two-click guard only survives its own confirm click).
        self.reset_armed = false;
        // S18: keep the legacy `dark_mode` bool at the EFFECTIVE state so a
        // v0.11-or-older binary reading this file lands on the appearance
        // the user currently sees (forward-compat shadow; D8).
        let mut s = s;
        s.dark_mode = s.effective_dark(self.sys_dark);
        let svc = Arc::clone(&self.service);
        iced::Task::perform(async move { svc.set_settings(s).await }, completion)
    }

    /// Drains pending broadcast events into the update loop. Returns the
    /// number of events handled. Tasks produced while pumping are dropped
    /// (in the GUI the subscription delivers events with live tasks; this
    /// path only reconciles lagged deliveries and drives the smoke run).
    pub fn pump_events(&mut self) -> usize {
        let mut events = Vec::new();
        {
            let Ok(mut rx) = self.events_rx.try_lock() else {
                return 0; // subscription stream is draining concurrently
            };
            loop {
                match rx.try_recv() {
                    Ok(ev) => events.push(ev),
                    Err(broadcast::error::TryRecvError::Empty)
                    | Err(broadcast::error::TryRecvError::Closed) => break,
                    Err(broadcast::error::TryRecvError::Lagged(_)) => continue,
                }
            }
        }
        let n = events.len();
        for ev in events {
            let task = self.update(Message::Event(ev));
            drop(task);
        }
        n
    }

    // ------------------------------------------------------------------
    // Update
    // ------------------------------------------------------------------

    /// The MVU update function (wired into `iced::application`).
    pub fn update(&mut self, message: Message) -> iced::Task<Message> {
        match message {
            Message::Activity(c) => return self.explorer.update(c, self.service.as_ref()),
            Message::Tick => {
                if self.screen == Screen::Logs && self.explorer.visible {
                    self.explorer.refresh(self.service.as_ref());
                }
                self.pump_events();
                // S18: System mode follows the OS — re-check the preference
                // every few ticks (cheap on Windows: one registry read; the
                // env seam makes the rig deterministic).
                if self.settings.theme_mode() == mt_service::ThemeMode::System {
                    self.sys_poll = self.sys_poll.saturating_add(1);
                    if self.sys_poll >= crate::theme::SYSTEM_THEME_POLL_TICKS {
                        self.sys_poll = 0;
                        let now_dark = crate::theme::system_prefers_dark();
                        if now_dark != self.sys_dark {
                            self.sys_dark = now_dark;
                            util::push_log(
                                &mut self.logs,
                                format!(
                                    "INFO  gui: system appearance changed → {}",
                                    if now_dark { "dark" } else { "light" }
                                ),
                            );
                            self.apply_theme();
                        }
                    }
                }
                let t = self.refresh_status();
                self.sync_tray();
                // S23: debounced window-size persistence — the size
                // settles for WINDOW_SAVE_DEBOUNCE_TICKS quiet ticks,
                // then one save lands (a drag never writes per event).
                if self.window_save_pending {
                    self.window_quiet_ticks = self.window_quiet_ticks.saturating_add(1);
                    if self.window_quiet_ticks >= WINDOW_SAVE_DEBOUNCE_TICKS {
                        self.window_save_pending = false;
                        self.window_quiet_ticks = 0;
                        return self.save_settings(self.settings.clone());
                    }
                }
                return t;
            }
            Message::Event(ev) => match ev {
                ServiceEvent::StateChanged(state) => {
                    if matches!(
                        state,
                        ServiceState::Disconnected
                            | ServiceState::Connecting
                            | ServiceState::Failed
                    ) {
                        // New session (or none): fresh graph, stale probe gone.
                        self.rate_history.clear();
                        self.throughput = None;
                        self.adapter_rates.clear();
                        self.link_last_bytes.clear();
                        self.session_bytes = (0, 0);
                        self.exit = None;
                    }
                    return self.refresh_status();
                }
                ServiceEvent::LinkUpdated(link) => {
                    if let Some(s) = self.status.as_mut() {
                        if let Some(slot) = s.links.iter_mut().find(|l| l.name == link.name) {
                            *slot = link;
                        }
                    }
                }
                ServiceEvent::Throughput { up_bps, down_bps } => {
                    self.throughput = Some((up_bps, down_bps));
                    self.rate_history.push_back((up_bps, down_bps));
                    while self.rate_history.len() > RATE_HISTORY_LEN {
                        self.rate_history.pop_front();
                    }
                }
                ServiceEvent::Latency { profile_id, ms } => {
                    self.latency.insert(
                        profile_id,
                        LatencyState::Done(ms.map_or_else(|| Err(String::from("no reply")), Ok)),
                    );
                }
                ServiceEvent::LogLine(line) => {
                    util::push_log(&mut self.logs, line);
                    // S17: keep the tail in view while autoscroll is on and
                    // the Logs screen is showing (the task no-ops if the
                    // scrollable with this id is not on screen).
                    if self.autoscroll_logs_now() {
                        return scrollable::snap_to(
                            screens::logs_scroll_id(),
                            scrollable::RelativeOffset { x: 0.5, y: 1.0 },
                        );
                    }
                }
            },
            Message::Screen(s) => {
                if s != Screen::Logs {
                    self.explorer.hide();
                }
                self.screen = s;
                return match s {
                    Screen::Servers => self.load_profiles(),
                    Screen::Adapters => self.load_adapters(),
                    Screen::Routing => self.load_rules(),
                    // S17: entering Logs with autoscroll on lands on the
                    // tail — the natural place to start reading live logs.
                    Screen::Logs if self.logs_autoscroll => scrollable::snap_to(
                        screens::logs_scroll_id(),
                        scrollable::RelativeOffset { x: 0.5, y: 1.0 },
                    ),
                    _ => iced::Task::none(),
                };
            }
            #[cfg(feature = "mock")]
            Message::MockSettingsScrolled(y) => {
                if self.flags.mock_diagnostics && self.screen == Screen::Settings {
                    eprintln!("GUI-RIG scroll screen=Settings offset_y={y}");
                }
            }
            Message::ConnectToggle(on) => {
                let cur = self
                    .status
                    .as_ref()
                    .map(|s| s.state)
                    .unwrap_or(ServiceState::Disconnected);
                let svc = Arc::clone(&self.service);
                if on && matches!(cur, ServiceState::Disconnected | ServiceState::Failed) {
                    return iced::Task::perform(
                        async move {
                            svc.connect().await;
                        },
                        |_| Message::Tick,
                    );
                } else if !on && matches!(cur, ServiceState::Connected | ServiceState::Connecting) {
                    // Connecting counts too (S6-REV-C P2-2): the service
                    // honors a disconnect request mid-connect (flag checked
                    // right after the link probe), so the switch cancels a
                    // pending connect instead of bouncing back silently.
                    return iced::Task::perform(
                        async move {
                            svc.disconnect().await;
                        },
                        |_| Message::Tick,
                    );
                }
            }
            Message::StatusLoaded(s) => {
                if self
                    .status
                    .as_ref()
                    .is_some_and(|current| current.sequence > s.sequence)
                {
                    return iced::Task::none();
                }
                self.sample_adapter_rates(&s);
                #[cfg(feature = "mock")]
                if self.flags.mock_diagnostics {
                    eprintln!(
                        "GUI-RIG state fixture={:?} screen={:?} state={:?} available={} selected={} bonded={} links={} status_empty={}",
                        self.flags.fixture,
                        self.screen,
                        s.state,
                        self.adapters.len(),
                        self.adapters.iter().filter(|row| row.selected).count(),
                        self.settings.bonded_adapters.len(),
                        s.links.len(),
                        self.screen == Screen::Status
                            && crate::screens::status_empty_state(self, Some(&s)).is_some(),
                    );
                }
                self.status = Some(s);
            }
            Message::RetryNow(generation) | Message::CancelRecovery(generation) => {
                let retry = matches!(message, Message::RetryNow(_));
                let svc = Arc::clone(&self.service);
                return iced::Task::perform(
                    async move {
                        if retry {
                            svc.retry_now(generation).await;
                        } else {
                            svc.cancel_recovery(generation).await;
                        }
                    },
                    |_| Message::Tick,
                );
            }
            Message::ProfilesLoaded(p) => self.profiles = p,
            Message::PasteChanged(t) => {
                self.paste = t;
                self.paste_preview = None;
                let trimmed = self.paste.trim();
                if trimmed.is_empty() {
                    return iced::Task::none();
                }
                self.paste_preview = Some(match mt_links::parse_share_link(trimmed) {
                    Ok(p) => Ok(ParsedPreview::from(&p)),
                    Err(e) => Err(e.to_string()),
                });
            }
            Message::PasteAdd => {
                let link = self.paste.trim().to_string();
                if link.is_empty() {
                    return iced::Task::none();
                }
                let svc = Arc::clone(&self.service);
                return iced::Task::perform(
                    async move { svc.import_link(&link).await },
                    Message::ImportDone,
                );
            }
            Message::PasteClear => {
                self.paste.clear();
                self.paste_preview = None;
                self.notice = None;
            }
            Message::ImportDone(res) => match res {
                Ok(pv) => {
                    self.notice = Some(format!("added server \"{}\"", pv.tag));
                    self.paste.clear();
                    self.paste_preview = None;
                    return self.load_profiles();
                }
                Err(e) => self.notice = Some(format!("import failed: {e}")),
            },
            Message::ActiveSet(id, res) => match res {
                Ok(()) => {
                    self.notice = Some("active server set".to_string());
                    return self.load_profiles();
                }
                Err(e) => self.notice = Some(format!("cannot set active {id}: {e}")),
            },
            Message::ProfileRemoved(id, res) => match res {
                Ok(()) => {
                    self.notice = Some("server removed".to_string());
                    return self.load_profiles();
                }
                Err(e) => self.notice = Some(format!("cannot remove {id}: {e}")),
            },
            Message::LatencyTest(id) => {
                self.latency.insert(id.clone(), LatencyState::InFlight);
                let svc = Arc::clone(&self.service);
                let id_for_fut = id.clone();
                let id_for_map = id;
                return iced::Task::perform(
                    async move { svc.test_latency(&id_for_fut).await },
                    move |res| Message::LatencyTested(id_for_map.clone(), res),
                );
            }
            Message::LatencyTested(id, res) => {
                self.latency.insert(id, LatencyState::Done(res));
            }
            Message::SetActive(id) => {
                let svc = Arc::clone(&self.service);
                return iced::Task::perform(
                    async move {
                        let res = svc.set_active_profile(&id).await;
                        (id, res)
                    },
                    |(id, res)| Message::ActiveSet(id, res),
                );
            }
            Message::RemoveProfile(id) => {
                let svc = Arc::clone(&self.service);
                return iced::Task::perform(
                    async move {
                        let res = svc.remove_profile(&id).await;
                        (id, res)
                    },
                    |(id, res)| Message::ProfileRemoved(id, res),
                );
            }
            Message::RulesLoaded(v) => {
                self.rules = v
                    .into_iter()
                    .map(|r| RuleRow {
                        kind: r.kind,
                        value: r.value,
                        action: r.action,
                    })
                    .collect();
                self.rules_saved = self.rules.clone();
                self.rules_status = None;
            }
            Message::RuleKind(i, k) => {
                if let Some(row) = self.rules.get_mut(i) {
                    row.kind = k;
                }
            }
            Message::RuleValue(i, v) => {
                if let Some(row) = self.rules.get_mut(i) {
                    row.value = v;
                }
            }
            Message::RuleAction(i, a) => {
                if let Some(row) = self.rules.get_mut(i) {
                    row.action = a;
                }
            }
            Message::RuleAdded => {
                self.rules.push(RuleRow {
                    kind: RULE_KINDS[0].to_string(),
                    value: String::new(),
                    action: RULE_ACTIONS[0].to_string(),
                });
            }
            Message::RuleRemoved(i) => {
                if i < self.rules.len() {
                    self.rules.remove(i);
                }
            }
            Message::RulesApply => {
                let svc = Arc::clone(&self.service);
                let rules = self.rules.clone();
                return iced::Task::perform(
                    async move {
                        svc.set_routing_rules(
                            rules
                                .into_iter()
                                .map(|r| mt_service::RuleView {
                                    kind: r.kind,
                                    value: r.value,
                                    action: r.action,
                                })
                                .collect(),
                        )
                        .await
                    },
                    Message::RulesSaved,
                );
            }
            Message::RulesSaved(res) => match res {
                Ok(()) => {
                    self.rules_saved = self.rules.clone();
                    self.rules_status = Some("rules saved".to_string());
                }
                Err(e) => self.rules_status = Some(format!("save failed: {e}")),
            },
            Message::RulesReverted => {
                self.rules = self.rules_saved.clone();
                self.rules_status = None;
            }
            Message::RulesImportPathChanged(t) => {
                self.rules_import_path = t;
            }
            Message::RulesImport => {
                let path = self.rules_import_path.trim().to_string();
                if path.is_empty() {
                    self.rules_status = Some("enter a file path first".to_string());
                    return iced::Task::none();
                }
                return iced::Task::perform(
                    async move {
                        let text = tokio::fs::read_to_string(&path)
                            .await
                            .map_err(|e| format!("cannot read {path:?}: {e}"))?;
                        Ok::<_, String>(mt_service::parse_exclusion_list(&text))
                    },
                    Message::RulesImported,
                );
            }
            Message::RulesImported(res) => match res {
                Ok(imp) => {
                    for (entry, reason) in &imp.skipped {
                        util::push_log(
                            &mut self.logs,
                            format!("WARN  routing import: skipped {entry:?} — {reason}"),
                        );
                    }
                    self.rules.extend(imp.rules.iter().map(|r| RuleRow {
                        kind: r.kind.clone(),
                        value: r.value.clone(),
                        action: r.action.clone(),
                    }));
                    self.rules_status =
                        Some(format!("{} — press Apply to activate", imp.summary()));
                }
                Err(e) => {
                    self.rules_status = Some(format!("import failed: {e}"));
                }
            },
            Message::SettingsLoaded(s) => {
                self.recovery_attempts_draft = None;
                self.recovery_interval_draft = None;
                // S23: the shared "a fresh canonical settings view just
                // arrived" path (also used by the reset button): apply
                // theme/seed/adapters/window state from it.
                //
                // A fresh load also cancels any armed reset (the state it
                // was about to clear is now current).
                self.reset_armed = false;
                // S23: restore the remembered window size once the
                // window exists (a load that races the first Opened
                // event simply keeps the stock size — the Resized event
                // will correct it).
                if self.window_id.is_some() && !s.window_size_is_default() {
                    let id = self.window_id.expect("checked above");
                    let apply = self.apply_settings_view(s.clone());
                    return iced::Task::batch([
                        apply,
                        iced::window::resize(
                            id,
                            iced::Size::new(s.window_w as f32, s.window_h as f32),
                        ),
                    ]);
                }
                return self.apply_settings_view(s);
            }
            Message::SeedSwatch(seed) => {
                self.settings.theme_seed = seed;
                self.seed_text = seed.to_string();
                self.apply_theme();
                return self.save_settings(self.settings.clone());
            }
            Message::SeedFieldChanged(t) => self.seed_text = t,
            Message::SeedCommitted => match parse_seed(&self.seed_text) {
                Some(seed) => {
                    self.settings.theme_seed = seed;
                    self.apply_theme();
                    return self.save_settings(self.settings.clone());
                }
                None => {
                    self.settings_status =
                        Some("invalid seed: use decimal or 0xRRGGBB".to_string());
                }
            },
            Message::ThemeModePicked(mode) => {
                if !["system", "light", "dark"].contains(&mode.as_str()) {
                    self.settings_status = Some(format!("unknown theme mode: {mode:?}"));
                    return iced::Task::none();
                }
                self.settings.theme_mode = mode;
                self.apply_theme();
                return self.save_settings(self.settings.clone());
            }
            // S18: the accent wheel. Press picks the color under the
            // cursor (the move that GOT the cursor there already recorded
            // the position); drag updates live; release persists.
            Message::WheelPressed => {
                self.wheel_dragging = true;
                if let Some(p) = self.wheel_cursor {
                    self.set_wheel_seed(crate::theme::wheel_seed_at(
                        p,
                        crate::theme::COLOR_WHEEL_DRAW,
                    ));
                }
            }
            Message::WheelMoved(p) => {
                self.wheel_cursor = Some(p);
                if self.wheel_dragging {
                    self.set_wheel_seed(crate::theme::wheel_seed_at(
                        p,
                        crate::theme::COLOR_WHEEL_DRAW,
                    ));
                }
            }
            Message::WheelReleased => {
                let was_dragging = self.wheel_dragging;
                self.wheel_dragging = false;
                if was_dragging {
                    // The mouse_area's own on_release also lands here — the
                    // second arrival no-ops (dragging already false).
                    return self.save_settings(self.settings.clone());
                }
            }
            Message::SystemProxyToggled(v) => {
                self.settings.system_proxy = v;
                return self.save_settings(self.settings.clone());
            }
            Message::AutoReconnectToggled(enabled) => {
                self.settings.auto_reconnect.enabled = enabled;
                return self.save_settings(self.settings.clone());
            }
            Message::AutoReconnectUnlimited(unlimited) => {
                self.settings.auto_reconnect.unlimited = unlimited;
                return self.save_settings(self.settings.clone());
            }
            Message::AutoReconnectAttemptsEdited(value) => {
                self.recovery_attempts_draft = Some(value);
            }
            Message::AutoReconnectIntervalEdited(value) => {
                self.recovery_interval_draft = Some(value);
            }
            Message::AutoReconnectSaveLimits => {
                let mut settings = self.settings.clone();
                let recovery = &mut settings.auto_reconnect;
                if !recovery.unlimited {
                    if let Some(value) = &self.recovery_attempts_draft {
                        recovery.max_attempts = value.trim().parse().unwrap_or(0);
                    }
                }
                if let Some(value) = &self.recovery_interval_draft {
                    recovery.interval_seconds = value.trim().parse().unwrap_or(0);
                }
                if let Err(error) = recovery.validate() {
                    self.settings_status = Some(error.into());
                    return iced::Task::none();
                }
                self.recovery_attempts_draft = None;
                self.recovery_interval_draft = None;
                self.settings = settings;
                return self.save_settings(self.settings.clone());
            }
            Message::MergePolicyPicked(p) => {
                if MERGE_POLICIES.contains(&p.as_str()) {
                    self.settings.merge_policy = p;
                    return self.save_settings(self.settings.clone());
                }
                self.settings_status = Some("unknown merge policy".to_string());
            }
            Message::AutostartToggled(v) => {
                self.settings.autostart = v;
                return self.save_settings(self.settings.clone());
            }
            // S23: "Reset all settings to defaults" — two-click confirm.
            // The FIRST press arms (the button relabels, the status line
            // explains the scope); the SECOND executes: the stock view
            // is applied locally (theme/seed/adapters/window level —
            // the same apply_settings_view path a fresh load takes)
            // and persisted through the NORMAL validated save (stock
            // values pass every check by construction). Profiles and
            // routing rules are NOT part of the reset — they live in
            // their own screens and files.
            Message::ResetSettingsPressed => {
                if !self.reset_armed {
                    self.reset_armed = true;
                    self.settings_status = Some(
                        "click the button again to reset every setting to \
                         defaults — servers and routing rules are kept"
                            .to_string(),
                    );
                    util::push_log(
                        &mut self.logs,
                        "INFO  gui: settings reset armed — click again to confirm".to_string(),
                    );
                    return iced::Task::none();
                }
                self.reset_armed = false;
                self.settings_reset_pending = true;
                self.recovery_attempts_draft = None;
                self.recovery_interval_draft = None;
                let stock = SettingsView::default();
                let apply = self.apply_settings_view(stock.clone());
                // Reset restores the stock window size too (a live
                // resize to 1080×720 — the next launch reads it back).
                let resize = if let Some(id) = self.window_id {
                    iced::window::resize(
                        id,
                        iced::Size::new(stock.window_w as f32, stock.window_h as f32),
                    )
                } else {
                    iced::Task::none()
                };
                let save = self.save_settings(stock);
                // bonded_adapters is owned by the ADAPTERS path on the
                // real service (set_settings deliberately never clobbers
                // it — a stale GUI copy must not undo a fresh selection),
                // so the reset clears it through its own API: the
                // service persists the empty (single-link, unpinned)
                // selection and restarts a live session if one is up.
                let svc = Arc::clone(&self.service);
                let clear_adapters = iced::Task::perform(
                    async move { svc.set_bonded_adapters(Vec::new()).await },
                    Message::AdaptersSaved,
                );
                // Mirror the service-side clear in the rows immediately
                // (AdaptersSaved's status counts them BEFORE its reload).
                for row in &mut self.adapters {
                    row.selected = false;
                }
                util::push_log(
                    &mut self.logs,
                    "INFO  gui: settings reset to defaults (servers and rules kept)".to_string(),
                );
                return iced::Task::batch([apply, resize, save, clear_adapters]);
            }
            Message::SettingsSaved(res) => match res {
                Ok(()) => {
                    // S23: the reset's completion note beats the generic
                    // "saved" (the user just clicked a destructive
                    // button — say what it did).
                    if self.settings_reset_pending {
                        self.settings_reset_pending = false;
                        self.settings_status = Some(
                            "settings reset to defaults — servers and routing rules \
                             untouched"
                                .to_string(),
                        );
                    } else {
                        self.settings_status = Some("settings saved".to_string());
                    }
                }
                Err(e) => {
                    self.settings_reset_pending = false;
                    self.settings_status = Some(format!("save failed: {e}"));
                }
            },
            Message::PortReplacementSaved(kind, port, result) => {
                // The whole Apply operation is over (persisted or failed) —
                // a new Apply/Check may start.
                self.port_replacement_in_flight = false;
                let label = match kind {
                    LocalPortKind::Socks => "SOCKS",
                    LocalPortKind::Http => "HTTP",
                };
                match result {
                    Ok(()) => {
                        match kind {
                            LocalPortKind::Socks => self.settings.socks_port = port,
                            LocalPortKind::Http => self.settings.http_port = port,
                        }
                        self.port_exclusion_status =
                            Some(format!("{label} listener port saved as {port}."));
                        self.settings_status = Some("settings saved".to_string());
                    }
                    Err(error) => {
                        // The in-memory draft never carried the replacement
                        // (it is only written on success) — state stays
                        // consistent with what is actually persisted.
                        self.port_exclusion_status =
                            Some(format!("{label} port NOT changed to {port}: {error}"));
                        self.settings_status = Some(format!("save failed: {error}"));
                    }
                }
            }
            Message::CheckExcludedTcpPorts => {
                if self.checking_tcp_port_ranges || self.port_replacement_in_flight {
                    return iced::Task::none();
                }
                self.checking_tcp_port_ranges = true;
                self.port_exclusion_status = Some("Checking Windows TCP port exclusions…".into());
                let svc = Arc::clone(&self.service);
                return iced::Task::perform(
                    async move { svc.excluded_tcp_port_ranges().await },
                    Message::ExcludedTcpPortsChecked,
                );
            }
            Message::ExcludedTcpPortsChecked(result) => {
                self.checking_tcp_port_ranges = false;
                match result {
                    Ok(ranges) => {
                        self.adopt_exclusion_scan(ranges);
                        self.socks_port_replacement.clear();
                        self.http_port_replacement.clear();
                        self.port_exclusion_status =
                            Some("Windows TCP port-exclusion ranges checked.".into());
                    }
                    Err(error) => {
                        self.excluded_tcp_port_ranges = Some(Err(error.clone()));
                        self.port_exclusion_status =
                            Some(format!("Could not check excluded TCP ports: {error}"));
                    }
                }
            }
            Message::PortReplacementChanged(kind, value) => match kind {
                LocalPortKind::Socks => self.socks_port_replacement = value,
                LocalPortKind::Http => self.http_port_replacement = value,
            },
            Message::ApplyPortReplacement(kind) => {
                // Never trust the cached scan: exclusion ranges shift across
                // reboots, so EVERY apply re-runs the scan first. A failure
                // here must NOT fall through to saving the replacement.
                // One Apply runs at a time, END TO END: a second Apply (or a
                // Check) while this one is still between its re-scan and the
                // save confirmation is dropped — two concurrent persists
                // would race their settings snapshots.
                if self.checking_tcp_port_ranges || self.port_replacement_in_flight {
                    return iced::Task::none();
                }
                self.checking_tcp_port_ranges = true;
                self.port_replacement_in_flight = true;
                self.port_exclusion_status =
                    Some("Re-checking Windows TCP port exclusions…".into());
                let svc = Arc::clone(&self.service);
                return iced::Task::perform(
                    async move { svc.excluded_tcp_port_ranges().await },
                    move |result| Message::PortReplacementValidated(kind, result),
                );
            }
            Message::PortReplacementValidated(kind, result) => {
                self.checking_tcp_port_ranges = false;
                let label = match kind {
                    LocalPortKind::Socks => "SOCKS",
                    LocalPortKind::Http => "HTTP",
                };
                let ranges = match result {
                    Ok(ranges) => {
                        let ranges_copy = ranges.clone();
                        self.adopt_exclusion_scan(ranges);
                        ranges_copy
                    }
                    Err(error) => {
                        self.excluded_tcp_port_ranges = Some(Err(error.clone()));
                        self.port_exclusion_status = Some(format!(
                            "Could not re-check exclusions — {label} port NOT changed: {error}"
                        ));
                        self.port_replacement_in_flight = false;
                        return iced::Task::none();
                    }
                };
                let (raw, current, other) = match kind {
                    LocalPortKind::Socks => (
                        self.socks_port_replacement.clone(),
                        self.settings.socks_port,
                        self.settings.http_port,
                    ),
                    LocalPortKind::Http => (
                        self.http_port_replacement.clone(),
                        self.settings.http_port,
                        self.settings.socks_port,
                    ),
                };
                let port = match validate_replacement_port(&ranges, kind, &raw, current, other) {
                    Ok(port) => port,
                    Err(message) => {
                        self.port_exclusion_status = Some(message);
                        self.port_replacement_in_flight = false;
                        return iced::Task::none();
                    }
                };
                let svc = Arc::clone(&self.service);
                let settings = self.settings.clone();
                self.port_exclusion_status = Some(format!(
                    "{label} port → {port}: checking availability, saving…"
                ));
                return iced::Task::perform(
                    persist_replacement_port(svc, kind, settings, port),
                    move |result| Message::PortReplacementSaved(kind, port, result.map(|_| ())),
                );
            }
            Message::LogFilterPicked(l) => self.log_filter = LogFilter::from_label(&l),
            Message::LogsCleared => self.logs.clear(),
            // S17: floating navigation buttons + autoscroll toggle (D27).
            Message::LogsScrollTop => {
                return scrollable::snap_to(
                    screens::logs_scroll_id(),
                    scrollable::RelativeOffset { x: 0.5, y: 0.0 },
                );
            }
            Message::LogsScrollBottom => {
                return scrollable::snap_to(
                    screens::logs_scroll_id(),
                    scrollable::RelativeOffset { x: 0.5, y: 1.0 },
                );
            }
            Message::LogsAutoscrollToggled => {
                self.logs_autoscroll = !self.logs_autoscroll;
                // Flipping it back ON should immediately re-anchor to the
                // tail (the user asked to follow again).
                if self.logs_autoscroll {
                    return scrollable::snap_to(
                        screens::logs_scroll_id(),
                        scrollable::RelativeOffset { x: 0.5, y: 1.0 },
                    );
                }
            }
            Message::AdaptersLoaded(views) => {
                // Fresh enumeration: the draft resets to the persisted
                // selection (an unsaved draft is discarded — same contract
                // as the Routing screen's reload). Expansion state follows
                // the rows (a vanished adapter's graph goes with it).
                // S11: rows land in PRIORITY order — selected adapters
                // first, in the saved bonded-adapter order, then the rest.
                let mut rows: Vec<AdapterRow> = views
                    .into_iter()
                    .map(|view| AdapterRow {
                        selected: view.selected,
                        expanded: false,
                        view,
                    })
                    .collect();
                sort_adapter_rows(&mut rows, &self.settings.bonded_adapters);
                self.adapters = rows;
            }
            Message::AdapterToggled(id) => {
                // S11 invariant: the list always reads selected-block-first
                // (the block IS the priority order). Ticking ON appends at
                // the END of the block (new adapter = lowest priority);
                // ticking OFF drops it to the head of the unselected rest.
                // Resolve the stable ID: grouped/sorted rows are not in
                // `self.adapters` order.
                if let Some(idx) = self.adapters.iter().position(|r| r.view.id == id) {
                    let mut row = self.adapters.remove(idx);
                    row.selected = !row.selected;
                    let insert_at = self.adapters.iter().filter(|r| r.selected).count();
                    self.adapters.insert(insert_at, row);
                }
                self.adapters_status = None;
            }
            Message::AdapterExpanded(id) => {
                if let Some(row) = self.adapters.iter_mut().find(|r| r.view.id == id) {
                    row.expanded = !row.expanded;
                }
            }
            Message::AdapterMoved(id, delta) => {
                // Swap with the previous/next SELECTED row — moving is a
                // priority-order operation, so unselected rows in between
                // are skipped, not displaced. The visible row may live in
                // any group; priority order itself is global.
                let Some(idx) = self.adapters.iter().position(|r| r.view.id == id) else {
                    return iced::Task::none();
                };
                if !self.adapters[idx].selected {
                    return iced::Task::none();
                }
                if delta < 0 {
                    if let Some(prev) = self.adapters[..idx].iter().rposition(|r| r.selected) {
                        self.adapters.swap(idx, prev);
                    }
                } else if let Some(next) = self.adapters[idx + 1..]
                    .iter()
                    .position(|r| r.selected)
                    .map(|i| i + idx + 1)
                {
                    self.adapters.swap(idx, next);
                }
                self.adapters_status = None;
            }
            Message::AdaptersApply => {
                let svc = Arc::clone(&self.service);
                let ids: Vec<String> = self
                    .adapters
                    .iter()
                    .filter(|r| r.selected)
                    .map(|r| r.view.id.clone())
                    .collect();
                self.adapters_status = Some("applying…".to_string());
                return iced::Task::perform(
                    async move { svc.set_bonded_adapters(ids).await },
                    Message::AdaptersSaved,
                );
            }
            Message::AdaptersSaved(result) => {
                match result {
                    Ok(()) => {
                        let n = self.adapters.iter().filter(|r| r.selected).count();
                        self.adapters_status = Some(if n == 0 {
                            "applied — no adapters selected (single link, OS picks the route)"
                                .to_string()
                        } else {
                            format!(
                                "applied — bonding across {n} adapter(s) in this priority \
                                 order; a live session was restarted"
                            )
                        });
                    }
                    Err(e) => self.adapters_status = Some(format!("apply failed: {e}")),
                }
                // Re-sync: SETTINGS first (the saved bonded order is the
                // sort key), then the rows (the service re-derived
                // `selected`), then status so the link list reflects the
                // new link set after the reconnect.
                return self
                    .load_settings()
                    .chain(self.load_adapters())
                    .chain(self.refresh_status());
            }
            Message::AdaptersReverted => {
                for row in &mut self.adapters {
                    row.selected = row.view.selected;
                }
                sort_adapter_rows(&mut self.adapters, &self.settings.bonded_adapters);
                self.adapters_status = None;
            }
            Message::AdapterHelp => self.adapter_help = !self.adapter_help,
            Message::CompressionDetails => self.compression_details = !self.compression_details,
            Message::AdaptersRefreshed(views) => {
                let order: Vec<_> = self
                    .adapters
                    .iter()
                    .filter(|r| r.selected)
                    .map(|r| r.view.id.clone())
                    .collect();
                let mut rows: Vec<_> = views
                    .into_iter()
                    .map(|view| {
                        let old = self.adapters.iter().find(|r| r.view.id == view.id);
                        AdapterRow {
                            selected: old.map_or(view.selected, |r| r.selected),
                            expanded: old.is_some_and(|r| r.expanded),
                            view,
                        }
                    })
                    .collect();
                sort_adapter_rows(&mut rows, &order);
                self.adapters = rows;
                self.adapters_status = None;
            }
            Message::AdaptersRefresh => {
                self.adapters_status = Some("refreshing…".to_string());
                let svc = self.service.clone();
                return iced::Task::perform(
                    async move { svc.adapters().await },
                    Message::AdaptersRefreshed,
                );
            }
            Message::StatusServerPicked(tag) => {
                let Some(profile) = self.profiles.iter().find(|p| p.tag == tag).cloned() else {
                    return iced::Task::none();
                };
                let id = profile.id.clone();
                let svc = Arc::clone(&self.service);
                return iced::Task::perform(async move { svc.switch_profile(&id).await }, |_| {
                    Message::Tick
                });
            }
            Message::ExitProbe => {
                if self.exit_probing {
                    return iced::Task::none();
                }
                self.exit_probing = true;
                let svc = Arc::clone(&self.service);
                return iced::Task::perform(
                    async move { svc.exit_probe().await },
                    Message::ExitProbed,
                );
            }
            Message::ExitProbed(res) => {
                self.exit_probing = false;
                if let Err(e) = &res {
                    util::push_log(&mut self.logs, format!("WARN  exit probe: {e}"));
                }
                self.exit = Some(res);
            }
            Message::SocksPortChanged(t) => {
                self.port_exclusion_status = None;
                return self.advanced_port_field(|st, v| st.socks_port = v, t, "SOCKS port");
            }
            Message::HttpPortChanged(t) => {
                self.port_exclusion_status = None;
                return self.advanced_port_field(|st, v| st.http_port = v, t, "HTTP port");
            }
            Message::MergePortChanged(t) => {
                return self.advanced_port_field(|st, v| st.merge_port = v, t, "merge port");
            }
            Message::EngineLogMaxChanged(t) => {
                return self.advanced_number_field(
                    |st, v| st.engine_log_max_bytes = v,
                    t,
                    "engine log max bytes",
                );
            }
            Message::EngineLogRetainedChanged(t) => {
                // E69 review P2-7: clamp at apply time so the stored /
                // redisplayed value matches the "(max 16)" label (the
                // engine clamps again defensively).
                return self.advanced_number_field(
                    |st, v| st.engine_log_retained = u32::try_from(v).unwrap_or(u32::MAX).min(16),
                    t,
                    "engine log backups kept",
                );
            }
            Message::ListenerMaxConnsChanged(t) => {
                // E69 review P2-7: clamp at apply time (the listener
                // builder clamps to 100_000 again defensively).
                return self.advanced_number_field(
                    |st, v| {
                        st.listener_max_conns = u32::try_from(v).unwrap_or(u32::MAX).min(100_000)
                    },
                    t,
                    "max connections per listener",
                );
            }
            Message::AllowLanToggled(on) => {
                self.settings.allow_lan = on;
                return self.save_settings(self.settings.clone());
            }
            // E72: compression changes persist immediately but do NOT
            // auto-reconnect (Q2) — the Settings screen shows a
            // pending-reconnect indicator + "Reconnect now" while the
            // live bond still runs the old request. The one exception
            // (master OFF on a live stream bond) reconnects inside
            // set_settings so OFF is never claimed falsely.
            Message::CompressionToggled(on) => {
                self.settings.compression_enabled = on;
                if !on {
                    self.compression_strength_draft = None;
                }
                return self.save_settings(self.settings.clone());
            }
            Message::CompressionModePicked(mode) => {
                if !self.settings.compression_enabled {
                    return iced::Task::none();
                }
                self.settings.compression_mode = mode;
                return self.save_settings(self.settings.clone());
            }
            Message::CompressionAlgorithmPicked(algorithm) => {
                if !self.settings.compression_enabled {
                    return iced::Task::none();
                }
                self.settings.compression_algorithm = algorithm;
                return self.save_settings(self.settings.clone());
            }
            Message::CompressionStrengthDraft(value) => {
                if !self.settings.compression_enabled {
                    return iced::Task::none();
                }
                self.compression_strength_draft = Some(value.min(100));
            }
            Message::CompressionStrengthCommitted => {
                if !self.settings.compression_enabled {
                    self.compression_strength_draft = None;
                    return iced::Task::none();
                }
                if let Some(value) = self.compression_strength_draft.take() {
                    self.settings.compression_strength = value.min(100);
                    return self.save_settings(self.settings.clone());
                }
            }
            Message::CompressionCompareToggled => {
                self.compression_compare_open = !self.compression_compare_open;
            }
            Message::ReconnectNow => {
                if self.status.as_ref().map(|s| s.state) != Some(ServiceState::Connected) {
                    return iced::Task::none();
                }
                let svc = Arc::clone(&self.service);
                return iced::Task::perform(
                    async move { svc.reconnect().await },
                    Message::ReconnectDone,
                );
            }
            Message::ReconnectDone(res) => match res {
                Ok(()) => {
                    self.notice = Some("reconnected — settings applied".to_string());
                }
                Err(e) => {
                    self.notice = Some(format!("reconnect failed: {e}"));
                    util::push_log(&mut self.logs, format!("ERROR reconnect: {e}"));
                }
            },
            Message::LogLevelPicked(level) => {
                self.settings.log_level = level;
                return self.save_settings(self.settings.clone());
            }
            Message::BondModePicked(mode) => {
                self.settings.bond_mode = mode;
                return self.save_settings(self.settings.clone());
            }
            Message::ProbeTargetChanged(t) => {
                self.settings.probe_target = t;
                return self.save_settings(self.settings.clone());
            }
            Message::ExitUrlChanged(t) => {
                self.settings.exit_probe_url = t;
                return self.save_settings(self.settings.clone());
            }
            Message::SpeedUrlChanged(t) => {
                self.settings.speed_test_url = t;
                return self.save_settings(self.settings.clone());
            }
            Message::SpeedUploadUrlChanged(t) => {
                self.settings.speed_test_upload_url = t;
                return self.save_settings(self.settings.clone());
            }
            // --- E75: Web Access Companion — additive settings block;
            // every change persists immediately, and the preferences
            // stay stored (unchanged) while the master toggle is OFF.
            Message::WebCompanionToggled(on) => {
                self.settings.web_companion.enabled = on;
                return self.save_settings(self.settings.clone());
            }
            Message::WebCompanionModePicked(mode) => {
                if !mt_service::WEB_COMPANION_MODES.contains(&mode.as_str()) {
                    return iced::Task::none();
                }
                self.settings.web_companion.mode = mode;
                return self.save_settings(self.settings.clone());
            }
            Message::WebCompanionBackendPicked(backend) => {
                if !mt_service::WEB_COMPANION_BACKENDS.contains(&backend.as_str()) {
                    return iced::Task::none();
                }
                self.settings.web_companion.backend = backend;
                return self.save_settings(self.settings.clone());
            }
            Message::WebCompanionFallbackToggled(on) => {
                self.settings.web_companion.allow_fallback = on;
                return self.save_settings(self.settings.clone());
            }
            Message::WebCompanionDefaultsRestored => {
                self.settings.web_companion = mt_service::WebCompanionSettings::default();
                return self.save_settings(self.settings.clone());
            }
            Message::WebCompanionCompareToggled => {
                self.web_companion_compare_open = !self.web_companion_compare_open;
            }
            // --- S19: server editing, speed test, kill switch, diagnostics ---
            Message::EditServer(id) => {
                let svc = Arc::clone(&self.service);
                let id_for_res = id.clone();
                return iced::Task::perform(
                    async move {
                        let res = svc.profile_details(&id_for_res).await;
                        (id_for_res, res)
                    },
                    |(id, res)| Message::EditLoaded(id, res),
                );
            }
            Message::EditLoaded(_id, res) => match res {
                Ok(details) => {
                    // Only open when no dialog is up (a stale fetch must
                    // never clobber the draft the user is typing into).
                    if self.edit.is_none() {
                        self.edit = Some(EditDraft::from_details(details));
                        self.notice = None;
                    }
                }
                Err(e) => self.notice = Some(format!("cannot edit server: {e}")),
            },
            Message::EditField(field, value) => {
                if let Some(d) = self.edit.as_mut() {
                    match field {
                        EditField::Tag => d.tag = value,
                        EditField::Remark => d.remark = value,
                        EditField::Address => d.address = value,
                        EditField::Port => d.port = value,
                        EditField::Identity => d.identity = value,
                        EditField::Sni => d.sni = value,
                        EditField::Fingerprint => d.fingerprint = value,
                        EditField::PublicKey => d.public_key = value,
                        EditField::ShortId => d.short_id = value,
                        EditField::SpiderX => d.spider_x = value,
                    }
                }
            }
            Message::EditSave => {
                let Some(draft) = self.edit.clone() else {
                    return iced::Task::none();
                };
                if draft.saving {
                    return iced::Task::none();
                }
                if let Some(d) = self.edit.as_mut() {
                    d.saving = true;
                    d.error = None;
                }
                let svc = Arc::clone(&self.service);
                let id = draft.id.clone();
                let payload = draft.to_details();
                return iced::Task::perform(
                    async move { svc.update_profile(&id, payload).await },
                    Message::EditSaved,
                );
            }
            Message::EditSaved(res) => match res {
                Ok(pv) => {
                    self.edit = None;
                    self.notice = Some(format!("saved server \"{}\"", pv.tag));
                    return self.load_profiles();
                }
                Err(e) => {
                    // Review fix: surface the failure in the Logs tab too —
                    // the dialog error is easy to dismiss and lose.
                    util::push_log(&mut self.logs, format!("WARN  server edit failed: {e}"));
                    if let Some(d) = self.edit.as_mut() {
                        d.saving = false;
                        d.error = Some(e);
                    }
                }
            },
            Message::EditCancel => self.edit = None,
            Message::SpeedTest => {
                if self.speed_testing {
                    return iced::Task::none();
                }
                self.speed_testing = true;
                let svc = Arc::clone(&self.service);
                return iced::Task::perform(
                    async move { svc.speed_test(None).await },
                    Message::SpeedTested,
                );
            }
            Message::SpeedTested(res) => {
                self.speed_testing = false;
                if let Err(e) = &res {
                    util::push_log(&mut self.logs, format!("WARN  speed test: {e}"));
                }
                self.speed = Some(res);
            }
            Message::SpeedTestUpload => {
                if self.speed_up_testing || self.speed_testing {
                    return iced::Task::none();
                }
                self.speed_up_testing = true;
                let svc = Arc::clone(&self.service);
                return iced::Task::perform(
                    async move { svc.speed_test_upload(None).await },
                    Message::SpeedUploadTested,
                );
            }
            Message::SpeedUploadTested(res) => {
                self.speed_up_testing = false;
                if let Err(e) = &res {
                    util::push_log(&mut self.logs, format!("WARN  upload speed test: {e}"));
                }
                self.speed_up = Some(res);
            }
            Message::KillSwitchToggled(v) => {
                self.settings.kill_switch = v;
                return self.save_settings(self.settings.clone());
            }
            // S21 (feature o): flips live in the service (no reconnect).
            Message::QosToggled(v) => {
                self.settings.qos_fair = v;
                return self.save_settings(self.settings.clone());
            }
            Message::DiagnosticsToggled(v) => {
                self.settings.diagnostics = v;
                // Review fix: CHAIN the path refresh after the save — a
                // batch could observe the pre-toggle path (stale caption).
                let save = self.save_settings(self.settings.clone());
                let svc = Arc::clone(&self.service);
                return save.then(move |_| {
                    let svc = Arc::clone(&svc);
                    iced::Task::perform(
                        async move { svc.diagnostics_path().await },
                        Message::DiagPath,
                    )
                });
            }
            Message::DiagPath(p) => self.diag_path = p,
            Message::OpenLogsFolder => {
                // S22: the button opens the LOG FOLDER in every state —
                // no more diagnostics-mode gate (the old gate reported
                // "turn diagnostics on first" after every restart, since
                // the sink only started on an off→on transition). The
                // dir is created on demand, the shell-open is the
                // platform file manager, and failures land in BOTH the
                // Settings status line and the Logs tab (never silent).
                //
                // S23: shell_open::open_folder — on Windows this is
                // ShellExecuteW first (the v0.15.0 explorer spawn hit
                // ERROR_NOT_SUPPORTED / "os error 50" in GUI-subsystem
                // builds: inherited null stdio handles), with an
                // explorer.exe fallback that now uses NUL stdio.
                let Some(dir) = self.log_dir.clone() else {
                    self.settings_status = Some(
                        "the log folder path is not available yet — try again in a moment"
                            .to_string(),
                    );
                    return iced::Task::none();
                };
                let path = std::path::PathBuf::from(&dir);
                if let Err(e) = std::fs::create_dir_all(&path) {
                    util::push_log(
                        &mut self.logs,
                        format!("WARN  open log folder: {}: {e}", path.display()),
                    );
                    self.settings_status = Some(format!("could not create the log folder: {e}"));
                    return iced::Task::none();
                }
                match crate::shell_open::open_folder(&path) {
                    Ok(()) => {
                        self.settings_status = Some(format!("log folder: {}", path.display()));
                    }
                    Err(e) => {
                        util::push_log(&mut self.logs, format!("WARN  {e}"));
                        self.settings_status = Some(e);
                    }
                }
            }
            // --- UI-A: adapter search ---
            Message::AdapterSearchChanged(text) => {
                self.adapter_search = text;
            }
            // --- UI-B: adapter sort axis ---
            Message::SelectedFirst(value) => {
                self.settings.selected_first = value;
                return self.save_settings(self.settings.clone());
            }
            Message::AdapterSortChanged(criteria) => {
                self.adapter_sort_criteria = criteria;
            }
            // --- UI-B: adapter sort direction ---
            Message::AdapterSortDirectionChanged(direction) => {
                self.adapter_sort_direction = direction;
            }
            // --- UI-C: adapter grouping ---
            Message::AdapterGroupChanged(mode) => {
                self.adapter_group_mode = mode;
            }
            // --- UI-D: settings export (native save dialog) ---
            Message::ExportSettings => {
                if self.settings_dialog_busy {
                    return iced::Task::none();
                }
                self.settings_dialog_busy = true;
                self.export_settings_result = None;
                let settings = self.settings.clone();
                return iced::Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            let Some(path) = rfd::FileDialog::new()
                                .add_filter("MultiTunnel settings", &["json"])
                                .set_file_name("multitunnel-settings.json")
                                .save_file()
                            else {
                                return Ok(None);
                            };
                            settings_io::write_export(
                                &settings,
                                &path,
                                env!("CARGO_PKG_VERSION"),
                                settings_io::now_unix_ms(),
                            )?;
                            Ok(Some(path.display().to_string()))
                        })
                        .await
                        .map_err(|e| format!("settings export task: {e}"))?
                    },
                    Message::SettingsExported,
                );
            }
            Message::SettingsExported(result) => {
                self.settings_dialog_busy = false;
                match result {
                    Ok(Some(path)) => {
                        self.export_settings_result =
                            Some(Ok(format!("settings exported to {path}")));
                        self.settings_status = Some(format!("settings exported to {path}"));
                        util::push_log(
                            &mut self.logs,
                            format!("INFO  settings exported to {path}"),
                        );
                    }
                    Ok(None) => {
                        self.settings_status = Some("settings export cancelled".to_string());
                    }
                    Err(e) => {
                        self.export_settings_result = Some(Err(e.clone()));
                        self.settings_status = Some(format!("export failed: {e}"));
                        util::push_log(
                            &mut self.logs,
                            format!("WARN  settings export failed: {e}"),
                        );
                    }
                }
            }
            // --- UI-D: settings import (native open dialog -> preview) ---
            Message::ImportSettings => {
                if self.settings_dialog_busy || self.settings_import_busy {
                    return iced::Task::none();
                }
                self.settings_dialog_busy = true;
                self.export_settings_result = None;
                self.settings_import_preview = None;
                let current = self.settings.clone();
                return iced::Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            let Some(path) = rfd::FileDialog::new()
                                .add_filter("MultiTunnel settings", &["json"])
                                .pick_file()
                            else {
                                return Ok(None);
                            };
                            settings_io::preview_from_path(&path, &current).map(Some)
                        })
                        .await
                        .map_err(|e| format!("settings import task: {e}"))?
                    },
                    Message::SettingsImported,
                );
            }
            Message::SettingsImported(result) => {
                self.settings_dialog_busy = false;
                match result {
                    Ok(Some(preview)) => {
                        let changed = preview.changed_fields.len();
                        self.export_settings_result = Some(Ok(format!(
                            "{}: {changed} field(s) to import — review and confirm",
                            preview.path
                        )));
                        self.settings_import_preview = Some(preview);
                    }
                    Ok(None) => {
                        self.settings_status = Some("settings import cancelled".to_string());
                    }
                    Err(e) => {
                        self.export_settings_result = Some(Err(e.clone()));
                        self.settings_status = Some(format!("import failed: {e}"));
                        util::push_log(
                            &mut self.logs,
                            format!("WARN  settings import failed: {e}"),
                        );
                    }
                }
            }
            Message::SettingsImportConfirmed => {
                let Some(preview) = self.settings_import_preview.clone() else {
                    return iced::Task::none();
                };
                let current = self.settings.clone();
                let target = match settings_io::apply_preview(&current, &preview) {
                    Ok(target) => target,
                    Err(e) => {
                        self.export_settings_result = Some(Err(e.clone()));
                        self.settings_status = Some(format!("import rejected: {e}"));
                        return iced::Task::none();
                    }
                };
                if target == current {
                    self.settings_import_preview = None;
                    self.export_settings_result =
                        Some(Ok("import contains no changes".to_string()));
                    self.settings_status = Some("import contains no changes".to_string());
                    return iced::Task::none();
                }
                self.settings_import_busy = true;
                let service = Arc::clone(&self.service);
                // Transactional apply: the GUI state changes only after the
                // service confirms; on a rejected/failed save the previous
                // settings are written back so the persisted state matches
                // what the user still sees.
                return iced::Task::perform(
                    apply_settings_transaction(service, target, current),
                    Message::SettingsImportApplied,
                );
            }
            Message::SettingsImportCancelled => {
                self.settings_import_preview = None;
                self.settings_status = Some("settings import cancelled".to_string());
            }
            Message::SettingsImportApplied(result) => {
                self.settings_import_busy = false;
                match result {
                    Ok(settings) => {
                        let path = self
                            .settings_import_preview
                            .as_ref()
                            .map(|p| p.path.clone())
                            .unwrap_or_else(|| "file".to_string());
                        self.settings_import_preview = None;
                        self.export_settings_result =
                            Some(Ok(format!("settings imported from {path}")));
                        self.settings_status = Some(format!("settings imported from {path}"));
                        util::push_log(
                            &mut self.logs,
                            format!("INFO  settings imported from {path}"),
                        );
                        return self.apply_settings_view(settings);
                    }
                    Err(e) => {
                        self.export_settings_result = Some(Err(e.clone()));
                        self.settings_status =
                            Some(format!("import failed: {e} — the preview is still open"));
                        util::push_log(
                            &mut self.logs,
                            format!("WARN  settings import failed: {e}"),
                        );
                    }
                }
            }
            // --- UI-E: logs copy/export ---
            Message::CopyLogs => {
                let lines: Vec<&str> = self
                    .logs
                    .iter()
                    .filter(|l| self.log_filter.matches(l))
                    .map(String::as_str)
                    .collect();
                if lines.is_empty() {
                    self.export_logs_result = Some(Err("no visible log lines to copy".to_string()));
                    return iced::Task::none();
                }
                let count = lines.len();
                let text = lines.join("\n");
                self.export_logs_result =
                    Some(Ok(format!("copied {count} log line(s) to clipboard")));
                util::push_log(&mut self.logs, format!("INFO  copied {count} log line(s)"));
                return iced::clipboard::write(text);
            }
            Message::ExportLogs => {
                if self.logs_export_busy {
                    return iced::Task::none();
                }
                let exported_at_ms = settings_io::now_unix_ms();
                // Snapshot the visible ring before leaving the UI thread:
                // redaction and file rendering then run off-thread too, not
                // just the dialog/write.
                let visible: Vec<String> = self
                    .logs
                    .iter()
                    .filter(|l| self.log_filter.matches(l))
                    .cloned()
                    .collect();
                if visible.is_empty() {
                    self.export_logs_result =
                        Some(Err("no visible log lines to export".to_string()));
                    return iced::Task::none();
                }
                let filter_label = self.log_filter.label().to_string();
                let diagnostics_path = self.diag_path.clone();
                self.logs_export_busy = true;
                self.export_logs_result = None;
                let file_name = logs_io::default_filename(exported_at_ms);
                return iced::Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            let context = logs_io::LogExportContext {
                                app_version: app_version(),
                                exported_at_ms,
                                filter_label: &filter_label,
                                diagnostics_path: diagnostics_path.as_deref(),
                            };
                            let text = logs_io::build_export(
                                visible.iter().map(String::as_str),
                                &context,
                            )?;
                            let Some(path) = rfd::FileDialog::new()
                                .add_filter("Log text", &["txt", "log"])
                                .set_file_name(file_name)
                                .save_file()
                            else {
                                return Ok(None);
                            };
                            logs_io::write_export(&path, &text)?;
                            Ok(Some(path.display().to_string()))
                        })
                        .await
                        .map_err(|e| format!("log export task: {e}"))?
                    },
                    Message::LogsExported,
                );
            }
            Message::LogsExported(result) => {
                self.logs_export_busy = false;
                match result {
                    Ok(Some(path)) => {
                        self.export_logs_result = Some(Ok(format!("log file exported to {path}")));
                        util::push_log(
                            &mut self.logs,
                            format!("INFO  log file exported to {path}"),
                        );
                    }
                    Ok(None) => {
                        self.export_logs_result = Some(Ok("log export cancelled".to_string()));
                    }
                    Err(e) => {
                        self.export_logs_result = Some(Err(e.clone()));
                        util::push_log(&mut self.logs, format!("WARN  log export failed: {e}"));
                    }
                }
            }
            Message::LogDirLoaded(dir) => {
                self.log_dir = Some(dir);
            }
            // --- S15: title bar / tray / close-to-tray (D25) ---
            Message::WindowEvent(id, event) => {
                if self.window_id.is_none() {
                    if let iced::window::Event::Opened { .. } = event {
                        self.window_id = Some(id);
                        // S16: honor a persisted always-on-top once the
                        // window exists (Settings arrive later → the
                        // SettingsLoaded path covers the reverse order).
                        if self.settings.always_on_top {
                            return self.apply_window_level(true);
                        }
                    }
                }
                match event {
                    iced::window::Event::CloseRequested => {
                        return self.handle_close_requested();
                    }
                    iced::window::Event::Resized(size) => {
                        // S16: remember the size (context-menu clamping).
                        self.window_size = Some(size);
                        // S23: persist the size (debounced on Tick — a
                        // drag streams Resized events; only the settled
                        // size is ever written). Clamped to the window
                        // minimum so a stored value can never wedge the
                        // layout; sub-minimal events (restored bounds
                        // before the WM clamps them) are ignored.
                        let w = size.width.max(WINDOW_MIN_W as f32);
                        let h = size.height.max(WINDOW_MIN_H as f32);
                        if (w as u32) != self.settings.window_w
                            || (h as u32) != self.settings.window_h
                        {
                            self.settings.window_w = w as u32;
                            self.settings.window_h = h as u32;
                            self.window_save_pending = true;
                            self.window_quiet_ticks = 0;
                        }
                        // Maximize state may have changed (OS restore,
                        // snap, our own toggle): re-query for the glyph.
                        if let Some(id) = self.window_id {
                            return iced::window::get_maximized(id).map(Message::WindowMaximized);
                        }
                    }
                    _ => {}
                }
            }
            Message::TitleDrag => {
                let now = std::time::Instant::now();
                let double = is_double_click(self.last_title_press.take(), now);
                self.last_title_press = Some(now);
                if let Some(id) = self.window_id {
                    if double {
                        return iced::Task::batch([
                            iced::window::toggle_maximize(id),
                            iced::window::get_maximized(id).map(Message::WindowMaximized),
                        ]);
                    }
                    return iced::window::drag(id);
                }
            }
            Message::TitleMinimize => {
                if let Some(id) = self.window_id {
                    return iced::window::minimize(id, true);
                }
            }
            Message::TitleMaximize => {
                if let Some(id) = self.window_id {
                    return iced::Task::batch([
                        iced::window::toggle_maximize(id),
                        iced::window::get_maximized(id).map(Message::WindowMaximized),
                    ]);
                }
            }
            Message::TitleClose => return self.handle_close_requested(),
            Message::WindowMaximized(m) => self.window_maximized = m,
            Message::CloseToTrayToggled(v) => {
                self.settings.close_to_tray = v;
                return self.save_settings(self.settings.clone());
            }
            Message::Tray(ev) => match ev {
                crate::tray::TrayEvent::Open => {
                    if let Some(id) = self.window_id {
                        return iced::Task::batch([
                            iced::window::run_with_handle(id, show_window).map(Message::Event),
                            iced::window::gain_focus(id),
                        ]);
                    }
                }
                crate::tray::TrayEvent::Connect => {
                    return self.update(Message::ConnectToggle(true));
                }
                crate::tray::TrayEvent::Disconnect => {
                    return self.update(Message::ConnectToggle(false));
                }
                crate::tray::TrayEvent::Server(id) => {
                    return self.update(Message::SetActive(id));
                }
                crate::tray::TrayEvent::Exit => return self.begin_exit(),
            },
            // --- S16: titlebar right-click window menu (D26) ---
            Message::CursorMoved(p) => self.cursor = Some(p),
            Message::TitleContext => {
                // Chromium-style: the menu opens AT the cursor, dropped
                // just below the 40 px titlebar strip; without a known
                // cursor (keyboard/edge case) it anchors top-right.
                let fallback =
                    iced::Point::new(self.window_size.map_or(900.0, |s| s.width - 260.0), 44.0);
                let raw = self.cursor.unwrap_or(fallback);
                let (mx, my) = Self::menu_bounds();
                let w = self.window_size.map_or(1080.0, |s| s.width);
                let h = self.window_size.map_or(720.0, |s| s.height);
                self.title_menu = Some(iced::Point::new(
                    raw.x.clamp(4.0, (w - mx - 8.0).max(4.0)),
                    raw.y.min(h - my - 8.0).max(44.0),
                ));
            }
            Message::TitleContextDismiss => self.title_menu = None,
            Message::Escape => {
                // Dismiss exactly ONE layer per press, topmost first, so a
                // user can back out of stacked overlays one Escape at a time.
                if self.title_menu.take().is_some() {
                    // window menu closed
                } else if self.edit.is_some() {
                    // A saving draft stays open: the write is already in
                    // flight and its EditSaved result needs the dialog for
                    // the error path; otherwise close like EditCancel.
                    if !self.edit.as_ref().is_some_and(|d| d.saving) {
                        self.edit = None;
                    }
                } else if self.settings_import_preview.is_some() {
                    // While an apply is in flight the preview is the retry
                    // surface; keep it until the apply resolves.
                    if !self.settings_import_busy {
                        self.settings_import_preview = None;
                        self.settings_status = Some("settings import cancelled".to_string());
                    }
                } else if self.paste_preview.take().is_some() {
                    // paste preview dismissed; the paste field is untouched
                } else {
                    self.reset_armed = false;
                }
            }
            Message::TitleMenu(item) => {
                self.title_menu = None;
                return match item {
                    TitleMenuItem::AlwaysOnTop => {
                        self.set_always_on_top(!self.settings.always_on_top)
                    }
                    TitleMenuItem::Minimize => self.update(Message::TitleMinimize),
                    TitleMenuItem::Maximize => self.update(Message::TitleMaximize),
                    TitleMenuItem::Close => self.update(Message::TitleClose),
                };
            }
            Message::AlwaysOnTopToggled(v) => return self.set_always_on_top(v),
        }
        iced::Task::none()
    }

    // ------------------------------------------------------------------
    // S15: window close paths + tray sync (D25)
    // ------------------------------------------------------------------

    /// S16: the window menu's (width, height) — kept in one place so the
    /// TitleContext clamp and the screens.rs overlay agree.
    pub fn menu_bounds() -> (f32, f32) {
        (232.0, 196.0)
    }

    /// S16: apply the always-on-top window level (cross-platform iced
    /// action — HWND_TOPMOST on Windows, _NET_WM_STATE_ABOVE on X11).
    fn apply_window_level(&self, on_top: bool) -> iced::Task<Message> {
        match self.window_id {
            Some(id) => iced::window::change_level(
                id,
                if on_top {
                    iced::window::Level::AlwaysOnTop
                } else {
                    iced::window::Level::Normal
                },
            ),
            None => iced::Task::none(),
        }
    }

    /// S16: the one always-on-top mutation point (window menu + Settings
    /// both land here): persist, then apply the level.
    fn set_always_on_top(&mut self, v: bool) -> iced::Task<Message> {
        if self.settings.always_on_top == v {
            return iced::Task::none();
        }
        self.settings.always_on_top = v;
        util::push_log(
            &mut self.logs,
            format!(
                "INFO  gui: always on top {}",
                if v {
                    "on — the window stays above others"
                } else {
                    "off"
                }
            ),
        );
        let t = self.save_settings(self.settings.clone());
        iced::Task::batch([t, self.apply_window_level(v)])
    }

    /// The one close decision point (window ✕, OS close request, tray
    /// Exit all land here after their own pre-steps). Pure decision via
    /// [`close_action`].
    fn handle_close_requested(&mut self) -> iced::Task<Message> {
        let tray_alive = self.tray.is_some();
        match close_action(self.settings.close_to_tray, tray_alive) {
            CloseAction::Hide => {
                if let Some(id) = self.window_id {
                    util::push_log(
                        &mut self.logs,
                        "INFO  gui: hidden to tray — reopen from the tray icon \
                         (right-click it for Quick Settings)"
                            .to_string(),
                    );
                    return iced::window::run_with_handle(id, hide_window).map(Message::Event);
                }
            }
            CloseAction::Minimize => {
                util::push_log(
                    &mut self.logs,
                    "INFO  gui: close-to-tray is on but this platform has no tray \
                     — minimizing instead (the window stays reachable)"
                        .to_string(),
                );
                if let Some(id) = self.window_id {
                    return iced::window::minimize(id, true);
                }
            }
            CloseAction::Exit => return self.begin_exit(),
        }
        iced::Task::none()
    }

    /// Real exit: tray down first (icon + thread), then close the window
    /// (with `exit_on_close_request: false`, closing is OUR call).
    fn begin_exit(&mut self) -> iced::Task<Message> {
        if let Some(tray) = self.tray.take() {
            tray.shutdown(std::time::Duration::from_millis(600));
        }
        if let Some(id) = self.window_id {
            return iced::window::close(id);
        }
        iced::Task::none()
    }

    /// Push tooltip + Quick Settings model + icon style to the tray when
    /// they changed (called on tick; the tray renders the menu fresh at
    /// every open).
    fn sync_tray(&mut self) {
        let Some(tray) = &self.tray else { return };
        let state = self
            .status
            .as_ref()
            .map(|s| s.state)
            .unwrap_or(ServiceState::Disconnected);
        let active = self
            .status
            .as_ref()
            .and_then(|s| s.active_profile.clone())
            .unwrap_or_default();
        // S16: while connected the hover tooltip carries the live speeds
        // and session totals (the user's ask); other states keep the
        // plain word form.
        let tip = if state == ServiceState::Connected {
            let (up_bps, down_bps) = self.throughput.unwrap_or((0, 0));
            let (total_up, total_down) = self.session_bytes;
            crate::tray::tooltip_live(up_bps, down_bps, total_up, total_down)
        } else {
            crate::tray::tooltip(state, &active)
        };
        if tip != self.tray_tip {
            self.tray_tip = tip.clone();
            tray.send(crate::tray::TrayCommand::Tooltip(tip));
        }
        // S16: colored icon while connected, monochrome otherwise.
        let icon = crate::tray::TrayIcon::for_state(state);
        if icon != self.tray_icon {
            self.tray_icon = icon;
            tray.send(crate::tray::TrayCommand::Icon(icon));
        }
        let model = crate::tray::model_from(self.status.as_ref(), &self.profiles);
        if self.tray_model.as_ref() != Some(&model) {
            self.tray_model = Some(model.clone());
            tray.send(crate::tray::TrayCommand::Model(model));
        }
    }

    // ------------------------------------------------------------------
    // View + theme + subscriptions
    // ------------------------------------------------------------------

    /// The MVU view function (wired into `iced::application`).
    pub fn view(&self) -> Element<'_> {
        let content = match self.screen {
            Screen::Status => screens::status(self),
            Screen::Servers => screens::servers(self),
            Screen::Adapters => screens::adapters(self),
            Screen::Routing => screens::routing(self),
            Screen::Settings => screens::settings(self),
            Screen::Logs => screens::logs(self),
        };
        let rail = screens::nav_rail(self);
        let titlebar = screens::titlebar(self);
        let s = self.theme.scheme;
        let base = iced::widget::container(iced::widget::column![
            titlebar,
            iced::widget::row![rail, content]
                .width(iced::Length::Fill)
                .height(iced::Length::Fill)
        ])
        .style(crate::theme::page(s))
        .width(iced::Length::Fill)
        .height(iced::Length::Fill);
        // S16: the titlebar window menu renders as a full-window layer on
        // top of everything (stack later children draw above the base).
        let mut stack = iced::widget::stack![base];
        if self.title_menu.is_some() {
            stack = stack.push(screens::title_menu_overlay(self));
        }
        // S19: the server Edit dialog — same full-window layer discipline.
        if self.edit.is_some() {
            stack = stack.push(screens::edit_overlay(self));
        }
        stack.into()
    }

    /// The window-level iced theme (custom palette from the seed).
    pub fn theme(&self) -> iced::Theme {
        self.theme.iced_theme()
    }

    /// Live subscriptions: service events bridge + 1 s tick.
    pub fn subscription(&self) -> iced::Subscription<Message> {
        let events = {
            let rx = Arc::clone(&self.events_rx);
            iced::Subscription::run_with_id(
                EVENTS_SUB_ID,
                iced::stream::channel(256, move |mut sender| async move {
                    use iced::futures::SinkExt;
                    loop {
                        let next = {
                            let mut guard = rx.lock().await;
                            guard.recv().await
                        };
                        match next {
                            Ok(ev) => {
                                let _ = sender.send(Message::Event(ev)).await;
                            }
                            Err(broadcast::error::RecvError::Lagged(n)) => {
                                let _ = sender
                                    .send(Message::Event(ServiceEvent::LogLine(format!(
                                        "WARN  gui: missed {n} service events"
                                    ))))
                                    .await;
                            }
                            Err(broadcast::error::RecvError::Closed) => break,
                        }
                    }
                }),
            )
        };
        let tray_events = match &self.tray_rx {
            Some(rx) => {
                let rx = Arc::clone(rx);
                iced::Subscription::run_with_id(
                    TRAY_SUB_ID,
                    iced::stream::channel(32, move |mut sender| async move {
                        use iced::futures::SinkExt;
                        loop {
                            let next = {
                                let mut guard = rx.lock().await;
                                guard.recv().await
                            };
                            match next {
                                Some(ev) => {
                                    let _ = sender.send(Message::Tray(ev)).await;
                                }
                                None => break,
                            }
                        }
                    }),
                )
            }
            None => iced::Subscription::none(),
        };
        iced::Subscription::batch([
            events,
            tick_subscription(),
            // S15: window events (Open/CloseRequested/Resized) + the tray
            // event stream.
            iced::window::events().map(|(id, ev)| Message::WindowEvent(id, ev)),
            // S16: cursor tracking (anchors the titlebar window menu) +
            // S18: a left release ANYWHERE ends an accent-wheel drag (the
            // mouse_area only sees releases inside its own bounds).
            iced::event::listen_with(|event, _status, _window| match event {
                iced::Event::Mouse(iced::mouse::Event::CursorMoved { position }) => {
                    Some(Message::CursorMoved(position))
                }
                iced::Event::Mouse(iced::mouse::Event::ButtonReleased(
                    iced::mouse::Button::Left,
                )) => Some(Message::WheelReleased),
                // UI-25: Escape dismisses the topmost overlay. iced 0.13 has
                // no widget focus traversal or focus-ring API, so this is the
                // keyboard path for every mouse-only "close" affordance.
                iced::Event::Keyboard(iced::keyboard::Event::KeyPressed {
                    key: iced::keyboard::Key::Named(iced::keyboard::key::Named::Escape),
                    ..
                }) => Some(Message::Escape),
                _ => None,
            }),
            tray_events,
        ])
    }

    /// Whether the connect switch should read "on".
    pub fn is_connected(&self) -> bool {
        matches!(
            self.status.as_ref().map(|s| s.state),
            Some(ServiceState::Connected)
        )
    }

    /// S17: should a freshly-landed log line re-anchor the logs viewport
    /// to the bottom? Pure gating for the autoscroll task (unit-tested):
    /// the user asked for it AND the Logs screen is the one on display
    /// (scrolling a viewport that is not on screen is a no-op task, but
    /// skipping it outright keeps the update path allocation-free when
    /// the user is elsewhere).
    pub fn autoscroll_logs_now(&self) -> bool {
        self.logs_autoscroll && self.screen == Screen::Logs
    }

    /// S18: the dark flag the picked mode + OS preference resolve to right
    /// now (the single source of truth for `MtTheme` re-derivation).
    pub fn theme_dark(&self) -> bool {
        self.settings.effective_dark(self.sys_dark)
    }

    /// S18: re-derive the theme snapshot from the CURRENT seed + resolved
    /// light/dark (every seed/mode change funnels through here).
    pub fn apply_theme(&mut self) {
        self.theme
            .rederive(self.settings.theme_seed, self.theme_dark());
    }

    /// S23: apply a freshly loaded (or freshly RESET) canonical settings
    /// view to the GUI state: seed field, OS-preference re-read, theme
    /// re-derivation, always-on-top window level, adapter re-sort. The
    /// one place that knows how a settings view becomes visible state
    /// (previously inline in SettingsLoaded).
    fn apply_settings_view(&mut self, s: SettingsView) -> iced::Task<Message> {
        self.settings = s.clone();
        self.seed_text = s.theme_seed.to_string();
        // S18: light/dark resolves through the picked mode + the CURRENT
        // OS preference (not the legacy bool).
        self.sys_dark = crate::theme::system_prefers_dark();
        self.apply_theme();
        // S16: honor (or CLEAR) always-on-top — `false` lowers the
        // window back to Normal, which a reset requires.
        let top = s.always_on_top;
        let level_task = if self.window_id.is_some() {
            self.apply_window_level(top)
        } else {
            iced::Task::none()
        };
        // S11: the saved bonded order may have arrived after the adapter
        // rows (the init batch is concurrent) — re-sort UNLESS a draft is
        // in progress (never reshuffle edits).
        if !self.adapters_dirty() && !self.adapters.is_empty() {
            sort_adapter_rows(&mut self.adapters, &s.bonded_adapters);
        }
        level_task
    }

    /// S18: live-update the accent seed during a wheel drag/pick (no disk
    /// write — the release persists; see [`Message::WheelReleased`]).
    fn set_wheel_seed(&mut self, seed: u32) {
        if seed != self.settings.theme_seed {
            self.settings.theme_seed = seed;
            self.seed_text = seed.to_string();
            self.apply_theme();
        }
    }

    /// S11: is the Adapters draft different from what is persisted?
    /// Dirty = the selected SET differs OR the selected ORDER differs
    /// from `settings.bonded_adapters` (restricted to adapters present in
    /// the current enumeration — a vanished id cannot be re-ordered).
    pub fn adapters_dirty(&self) -> bool {
        let draft: Vec<String> = self
            .adapters
            .iter()
            .filter(|r| r.selected)
            .map(|r| r.view.id.clone())
            .collect();
        let saved: Vec<String> = self
            .settings
            .bonded_adapters
            .iter()
            .filter(|id| self.adapters.iter().any(|r| &r.view.id == *id))
            .cloned()
            .collect();
        draft != saved
    }

    /// S11: the priority position (1-based) of adapter `id` in the SAVED
    /// bonded order — `None` when the adapter is not bonded. Drives the
    /// position chips on the Adapters and Status screens.
    pub fn priority_position_of(&self, id: &str) -> Option<usize> {
        self.settings
            .bonded_adapters
            .iter()
            .position(|saved| saved == id)
            .map(|p| p + 1)
    }
}

/// Stable subscription ids (iced deduplicates by id per render).
const EVENTS_SUB_ID: &str = "mt-app-events";
/// S15: the tray event stream subscription id.
const TRAY_SUB_ID: &str = "mt-app-tray";

/// What a close request should do (pure decision, D25 §3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CloseAction {
    /// Windows + tray alive: hide the window, keep the app in the tray.
    Hide,
    /// close-to-tray on a platform without a tray: minimize (the window
    /// stays reachable — hiding it would orphan the app).
    Minimize,
    /// Really exit (tray down + window close).
    Exit,
}

/// The close-request decision: only Windows-with-a-live-tray can truly
/// hide; everywhere else close-to-tray degrades to minimize; off = exit.
pub fn close_action(close_to_tray: bool, tray_alive: bool) -> CloseAction {
    if !close_to_tray {
        return CloseAction::Exit;
    }
    if tray_alive && cfg!(windows) {
        CloseAction::Hide
    } else {
        CloseAction::Minimize
    }
}

/// Titlebar double-click window (a bit above the OS default 500 ms to be
/// forgiving over a drag that never started).
const DOUBLE_CLICK_MS: u64 = 450;

/// Pure double-press detector for the titlebar strip.
pub fn is_double_click(last: Option<std::time::Instant>, now: std::time::Instant) -> bool {
    last.is_some_and(|t| now.duration_since(t) <= std::time::Duration::from_millis(DOUBLE_CLICK_MS))
}

/// Hide the main window via its native handle (run on the iced runtime
/// through `window::run_with_handle`; Windows-only effect — on other
/// platforms the caller already chose Minimize).
fn hide_window(handle: iced::window::raw_window_handle::WindowHandle<'_>) -> ServiceEvent {
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::WindowsAndMessaging::{ShowWindow, SW_HIDE};
        if let iced::window::raw_window_handle::RawWindowHandle::Win32(w) = handle.as_raw() {
            // SAFETY: w.hwnd is the live main window's handle handed to us
            // by the iced runtime; SW_HIDE is a plain visibility toggle.
            unsafe { ShowWindow(w.hwnd.get() as _, SW_HIDE) };
        }
    }
    #[cfg(not(windows))]
    {
        // Unreachable in practice (the caller chose Minimize on this
        // platform); kept for cross-platform compilation of the closure.
        let _ = &handle;
    }
    ServiceEvent::LogLine("INFO  gui: window hidden to tray".to_string())
}

/// Restore the main window from the tray (inverse of [`hide_window`]).
fn show_window(handle: iced::window::raw_window_handle::WindowHandle<'_>) -> ServiceEvent {
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::WindowsAndMessaging::{ShowWindow, SW_SHOW};
        if let iced::window::raw_window_handle::RawWindowHandle::Win32(w) = handle.as_raw() {
            // SAFETY: see hide_window; SW_SHOW restores without focus
            // stealing rules (gain_focus follows separately).
            unsafe { ShowWindow(w.hwnd.get() as _, SW_SHOW) };
        }
    }
    #[cfg(not(windows))]
    {
        // Unreachable in practice (the tray is Windows-only); kept for
        // cross-platform compilation of the closure.
        let _ = &handle;
    }
    ServiceEvent::LogLine("INFO  gui: window restored from tray".to_string())
}

/// 1 s refresh tick subscription.
fn tick_subscription() -> iced::Subscription<Message> {
    iced::time::every(Duration::from_secs(1)).map(|_| Message::Tick)
}

/// Parses the numeric seed field: decimal or 0x-prefixed hex.
pub fn parse_seed(s: &str) -> Option<u32> {
    let t = s.trim();
    if let Some(hex) = t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")) {
        u32::from_str_radix(hex, 16).ok()
    } else {
        t.parse::<u32>().ok()
    }
}

/// D20: does the status link `link_name` belong to the adapter named
/// `adapter_name`?
///
/// Engine tags (both per-connection links and stream carriers) are
/// `"<profile-tag> [<adapter-name>]"`, where the bracketed part carries a
/// ` #n` suffix when two bonded adapters share a friendly name
/// (`engine_specs_for` dedup). The matcher accepts both shapes. The
/// unbound single link (no brackets) matches nothing — no adapter row owns
/// it. Matching is by the LAST ` [` so a profile tag containing brackets
/// cannot smuggle a match.
pub fn link_matches_adapter(link_name: &str, adapter_name: &str) -> bool {
    let Some((_, rest)) = link_name.rsplit_once(" [") else {
        return false;
    };
    let Some(bracketed) = rest.strip_suffix(']') else {
        return false;
    };
    let adapter_name = adapter_name.trim();
    if adapter_name.is_empty() {
        return false;
    }
    bracketed == adapter_name || bracketed.starts_with(&format!("{adapter_name} #"))
}

/// S11: sort adapter rows into DISPLAY order — SELECTED rows first, in
/// the saved bonded-adapter (priority) order, then the unselected rows in
/// enumeration order. Pure + stable (unselected rows keep their relative
/// order; a selected id missing from `saved_order` — a fresh draft tick —
/// sorts last within the selected block, matching the toggle's
/// append-at-end invariant).
pub fn sort_adapter_rows(rows: &mut [AdapterRow], saved_order: &[String]) {
    rows.sort_by_key(|row| {
        if row.selected {
            (
                0,
                saved_order
                    .iter()
                    .position(|id| id == &row.view.id)
                    .unwrap_or(usize::MAX),
            )
        } else {
            (1, 0)
        }
    });
}

/// Launches the GUI with the given service backend (the root crate calls
/// this with its `RealService`; the `mt-app` binary passes a `MockService`).
pub fn run_app(service: Arc<dyn MtService>, flags: Flags) -> Result<(), crate::Error> {
    iced::application("MultiTunnel", App::update, App::view)
        .window(iced::window::Settings {
            size: iced::Size::new(1080.0, 720.0),
            min_size: Some(iced::Size::new(880.0, 580.0)),
            // S15 (D25): Chromium-style blended title bar — no native
            // decorations; the app draws its own strip (screens::titlebar).
            decorations: false,
            // S15: the app OWNS the close path (close-to-tray decides
            // between hide/minimize/exit in handle_close_requested).
            exit_on_close_request: false,
            icon: Some(window_icon()),
            ..Default::default()
        })
        .theme(App::theme)
        .subscription(App::subscription)
        .run_with(move || App::init(service, flags))?;
    Ok(())
}

/// The embedded 64×64 app logo (RGBA8; `scripts/make_logo_assets.py`).
fn window_icon() -> iced::window::Icon {
    const RGBA: &[u8] = include_bytes!("../../../assets/logo_64.rgba");
    iced::window::icon::from_rgba(RGBA.to_vec(), 64, 64)
        .expect("embedded logo_64.rgba is a 64x64 RGBA buffer (asset invariant)")
}

/// Headless smoke run: drives `ticks` update ticks (each pumps events,
/// refreshes status, rotates through every screen's view) without opening a
/// window. iced 0.13 cannot create a display-less window, so this exercises
/// model + update + view construction only; the CI gate asserts exit 0.
pub fn run_smoke(
    app: &mut App,
    ticks: usize,
    tick_sleep: Duration,
) -> Result<SmokeReport, crate::Error> {
    let mut events_seen = 0usize;
    let mut views_built = 0usize;
    for i in 0..ticks {
        events_seen += app.pump_events();
        drop(app.update(Message::Tick));
        let screen = Screen::ALL[i % Screen::ALL.len()];
        drop(app.update(Message::Screen(screen)));
        drop(app.view());
        views_built += 1;
        if !tick_sleep.is_zero() {
            std::thread::sleep(tick_sleep);
        }
    }
    // Final status sanity: the app must hold a loaded snapshot.
    if app.status.is_none() {
        return Err(crate::Error::NoBackend);
    }
    Ok(SmokeReport {
        ticks,
        events_seen,
        views_built,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn port_replacement_suggestions_skip_excluded_and_in_use_ports() {
        let ranges = [TcpPortRange {
            start: 10808,
            end: 10809,
        }];
        let suggestions = port_replacement_options(&ranges, 8080);
        assert!(!suggestions.contains(&"10808".to_string()));
        assert!(!suggestions.contains(&"10809".to_string()));
        assert!(!suggestions.contains(&"8080".to_string()));
        assert!(suggestions.contains(&"8081".to_string()));
    }

    /// The pure pre-apply validator: exclusions, the other listener, and
    /// input sanity. The remote merge-daemon port is NEVER consulted.
    #[test]
    fn port_replacement_rejects_exclusions_and_listener_collisions() {
        let excluded = [TcpPortRange {
            start: 10808,
            end: 10809,
        }];
        assert_eq!(
            validate_replacement_port(&excluded, LocalPortKind::Socks, "10808", 10808, 10809),
            Err("Port 10808 is also excluded by Windows.".to_string())
        );
        assert_eq!(
            validate_replacement_port(&excluded, LocalPortKind::Socks, "10809", 10808, 10809),
            Err("Port 10809 is also excluded by Windows.".to_string())
        );
        assert_eq!(
            validate_replacement_port(&excluded, LocalPortKind::Socks, "10809", 10808, 10809),
            Err("Port 10809 is also excluded by Windows.".to_string())
        );
        assert_eq!(
            validate_replacement_port(&excluded, LocalPortKind::Socks, "0", 10808, 10809),
            Err("SOCKS: port 0 cannot replace an excluded port.".to_string())
        );
        assert_eq!(
            validate_replacement_port(&excluded, LocalPortKind::Socks, "abc", 10808, 10809),
            Err("SOCKS: enter a port number from 1 to 65535.".to_string())
        );
        assert_eq!(
            validate_replacement_port(&excluded, LocalPortKind::Socks, "70000", 10808, 10809),
            Err("SOCKS: enter a port number from 1 to 65535.".to_string())
        );
        assert_eq!(
            validate_replacement_port(&excluded, LocalPortKind::Socks, "8080", 10808, 8080),
            Err("Port 8080 is already used by the other local listener.".to_string())
        );
        // Current port no longer excluded (ranges shifted since the scan).
        assert_eq!(
            validate_replacement_port(&[], LocalPortKind::Socks, "8080", 10808, 10809),
            Err("SOCKS port is no longer reported as excluded.".to_string())
        );
        assert_eq!(
            validate_replacement_port(&excluded, LocalPortKind::Socks, " 8080 ", 10808, 10809),
            Ok(8080)
        );
    }

    /// Regression lock: the merge-daemon port is a REMOTE server port —
    /// Windows exclusions do not apply to it and it must never block a
    /// local listener replacement (nor be suggested/checked itself).
    #[test]
    fn replacement_validation_ignores_the_merge_daemon_port() {
        let merge_port: u16 = 13935;
        let excluded = [
            TcpPortRange {
                start: merge_port,
                end: merge_port,
            },
            TcpPortRange {
                start: 10808,
                end: 10808,
            },
        ];
        // SOCKS (10808, excluded) → free local port: fine even though the
        // merge-daemon port sits in an excluded range too.
        assert_eq!(
            validate_replacement_port(&excluded, LocalPortKind::Socks, "8080", 10808, 10809),
            Ok(8080)
        );
        // The candidate list is built from LOCAL listener needs only.
        let options = port_replacement_options(&excluded, 10809);
        assert!(options.contains(&"8080".to_string()));
    }

    /// A replacement that became EXCLUDED after the Settings screen opened
    /// is rejected against the fresh scan, which is adopted into GUI state.
    #[test]
    fn apply_revalidates_against_a_fresh_scan_and_rejects_newly_excluded_ports() {
        let service = Arc::new(crate::mock::MockService::new());
        let mut app = App::new(service, Flags::default());
        drop(app.update(Message::ExcludedTcpPortsChecked(Ok(Vec::new()))));
        drop(crate::screens::settings(&app));
        app.socks_port_replacement = "8080".into();
        // Fresh scan still reports 10808 excluded AND has now swallowed
        // 8080 as well (Windows shifted its ranges after the first scan).
        drop(app.update(Message::PortReplacementValidated(
            LocalPortKind::Socks,
            Ok(vec![
                TcpPortRange {
                    start: 10808,
                    end: 10808,
                },
                TcpPortRange {
                    start: 8080,
                    end: 8081,
                },
            ]),
        )));
        assert_eq!(app.settings.socks_port, 10808);
        assert!(app
            .port_exclusion_status
            .as_deref()
            .is_some_and(|status| status.contains("also excluded")));
        // The fresh scan was adopted, so the UI reflects it.
        assert!(app.excluded_tcp_port_ranges.as_ref().is_some_and(
            |scan| matches!(scan, Ok(ranges) if ranges.iter().any(|r| r.contains(8080)))
        ));
    }

    /// A failed fresh re-scan must never fall through to saving the
    /// replacement — exclusion state stays "unknown", port unchanged.
    #[test]
    fn apply_with_failed_rescan_does_not_save() {
        let service = Arc::new(crate::mock::MockService::new());
        let mut app = App::new(service, Flags::default());
        app.socks_port_replacement = "8080".into();
        drop(app.update(Message::PortReplacementValidated(
            LocalPortKind::Socks,
            Err("netsh TCP port-exclusion check timed out".to_string()),
        )));
        assert_eq!(app.settings.socks_port, 10808);
        assert!(app
            .port_exclusion_status
            .as_deref()
            .is_some_and(|status| status.contains("NOT changed")));
        assert!(app
            .excluded_tcp_port_ranges
            .as_ref()
            .is_some_and(|scan| scan.is_err()));
    }

    /// Occupied-port probe + persistence: free port saves, occupied port
    /// fails BEFORE set_settings, and the previous setting stays persisted.
    #[tokio::test]
    async fn replacement_persistence_probes_occupied_ports() {
        let service = Arc::new(crate::mock::MockService::new());
        let mut settings = service.settings().await;
        settings.socks_port = 10808;
        assert_eq!(
            persist_replacement_port(
                Arc::clone(&service) as Arc<dyn MtService>,
                LocalPortKind::Socks,
                settings.clone(),
                8080
            )
            .await,
            Ok(8080)
        );
        assert_eq!(service.settings().await.socks_port, 8080);

        service.set_occupied_ports(vec![9090]).await;
        assert!(service.listener_port_occupied(9090).await);
        assert!(!service.listener_port_occupied(8081).await);
        assert!(persist_replacement_port(
            Arc::clone(&service) as Arc<dyn MtService>,
            LocalPortKind::Socks,
            settings,
            9090
        )
        .await
        .unwrap_err()
        .contains("in use by another process"));
        // The occupied port was never persisted.
        assert_eq!(service.settings().await.socks_port, 8080);
    }

    /// Persistence failure: the async helper errors AND the persisted
    /// settings keep the previous port; the GUI message leaves the in-memory
    /// draft untouched (it only ever moves on success).
    #[tokio::test]
    async fn replacement_persistence_failure_keeps_the_previous_port() {
        let service = Arc::new(crate::mock::MockService::new());
        service
            .set_settings_save_error(Some("settings file is not writable".to_string()))
            .await;
        let mut settings = service.settings().await;
        settings.socks_port = 10808;
        let error = persist_replacement_port(
            Arc::clone(&service) as Arc<dyn MtService>,
            LocalPortKind::Socks,
            settings.clone(),
            8080,
        )
        .await
        .unwrap_err();
        assert!(error.contains("not writable"));
        assert_eq!(service.settings().await.socks_port, 10808);

        // GUI completion path: Err keeps the draft on the previous port.
        let mut app = App::new(service, Flags::default());
        app.settings.socks_port = 10808;
        drop(app.update(Message::PortReplacementSaved(
            LocalPortKind::Socks,
            8080,
            Err("settings file is not writable".to_string()),
        )));
        assert_eq!(app.settings.socks_port, 10808);
        assert!(app
            .port_exclusion_status
            .as_deref()
            .is_some_and(|status| status.contains("NOT changed")));

        // Ok path moves the draft to the applied port.
        drop(app.update(Message::PortReplacementSaved(
            LocalPortKind::Socks,
            8080,
            Ok(()),
        )));
        assert_eq!(app.settings.socks_port, 8080);
        assert!(app
            .port_exclusion_status
            .as_deref()
            .is_some_and(|status| status.contains("saved as 8080")));
    }

    /// A failed exclusion scan is surfaced as UNAVAILABLE — never as a
    /// successful empty list — both in state and in the rendered card.
    #[test]
    fn failed_exclusion_scan_is_distinct_from_no_exclusions() {
        let service = Arc::new(crate::mock::MockService::new());
        let mut app = App::new(service, Flags::default());
        drop(app.update(Message::ExcludedTcpPortsChecked(Err(
            "netsh TCP port-exclusion check timed out".to_string(),
        ))));
        assert!(app
            .excluded_tcp_port_ranges
            .as_ref()
            .is_some_and(|s| s.is_err()));
        assert!(app
            .port_exclusion_status
            .as_deref()
            .is_some_and(|status| status.contains("Could not check")));
        drop(crate::screens::settings(&app));
    }

    /// Mock-driven end-to-end: a fresh manual scan with actual ranges flows
    /// into the combos and the rendered Settings card.
    #[test]
    fn manual_scan_with_ranges_adopts_state_and_renders() {
        let service = Arc::new(crate::mock::MockService::new());
        let mut app = App::new(service, Flags::default());
        drop(
            app.update(Message::ExcludedTcpPortsChecked(Ok(vec![TcpPortRange {
                start: 10808,
                end: 10809,
            }]))),
        );
        drop(crate::screens::settings(&app));
        assert!(app
            .port_exclusion_status
            .as_deref()
            .is_some_and(|status| status.contains("checked")));
    }

    /// One Apply at a time, END TO END: while an Apply is between its
    /// re-scan and the save confirmation, a second Apply (double-click,
    /// other listener, edited value) and a fresh Check are dropped —
    /// no second scan is started and no state is mutated. A Check is
    /// also dropped while the persist phase runs (not just the scan).
    #[test]
    fn concurrent_apply_and_check_are_ignored_while_an_apply_is_in_flight() {
        let service = Arc::new(crate::mock::MockService::new());
        let mut app = App::new(service, Flags::default());
        app.socks_port_replacement = "8080".into();

        // First Apply: scan phase starts; the produced task is dropped
        // (the mock scan never completes in this synchronous test).
        drop(app.update(Message::ApplyPortReplacement(LocalPortKind::Socks)));
        assert!(app.checking_tcp_port_ranges);
        assert!(app.port_replacement_in_flight);
        assert!(app
            .port_exclusion_status
            .as_deref()
            .is_some_and(|s| s.contains("Re-checking")));
        drop(crate::screens::settings(&app)); // in-flight render is safe

        // Second Apply (same listener, edited value): dropped.
        drop(app.update(Message::PortReplacementChanged(
            LocalPortKind::Socks,
            "9090".into(),
        )));
        drop(app.update(Message::ApplyPortReplacement(LocalPortKind::Socks)));
        assert!(app.checking_tcp_port_ranges);
        assert!(app.port_replacement_in_flight);
        assert!(app
            .port_exclusion_status
            .as_deref()
            .is_some_and(|s| s.contains("Re-checking")));

        // Apply for the OTHER listener: also dropped.
        drop(app.update(Message::ApplyPortReplacement(LocalPortKind::Http)));
        assert!(app.port_replacement_in_flight);

        // A fresh Check while the Apply is resolving: dropped too.
        drop(app.update(Message::CheckExcludedTcpPorts));
        assert!(app.checking_tcp_port_ranges);
        assert!(app
            .port_exclusion_status
            .as_deref()
            .is_some_and(|s| s.contains("Re-checking")));

        // The in-flight Apply resolves: validation reads the CURRENT draft
        // ("9090"), the persist task is dropped at the persist phase…
        drop(app.update(Message::PortReplacementValidated(
            LocalPortKind::Socks,
            Ok(vec![TcpPortRange {
                start: 10808,
                end: 10808,
            }]),
        )));
        assert!(!app.checking_tcp_port_ranges); // scan phase over
        assert!(app.port_replacement_in_flight); // …but the op is not
        assert!(app
            .port_exclusion_status
            .as_deref()
            .is_some_and(|s| s.contains("saving")));

        // …so a Check and an Apply are STILL dropped during the persist.
        drop(app.update(Message::CheckExcludedTcpPorts));
        drop(app.update(Message::ApplyPortReplacement(LocalPortKind::Socks)));
        assert!(app.port_replacement_in_flight);
        drop(crate::screens::settings(&app)); // saving render is safe

        // The save confirmation ends the operation: the port moves and a
        // new Apply/Check becomes possible again.
        drop(app.update(Message::PortReplacementSaved(
            LocalPortKind::Socks,
            9090,
            Ok(()),
        )));
        assert!(!app.port_replacement_in_flight);
        assert!(!app.checking_tcp_port_ranges);
        assert_eq!(app.settings.socks_port, 9090);

        drop(app.update(Message::CheckExcludedTcpPorts));
        assert!(app.checking_tcp_port_ranges);
        assert!(app
            .port_exclusion_status
            .as_deref()
            .is_some_and(|s| s.contains("Checking")));
    }

    /// Every TERMINAL failure of an Apply clears the in-flight guard, so a
    /// failed apply never wedges the card: the user can immediately retry.
    #[test]
    fn failed_apply_terminal_paths_release_the_in_flight_guard() {
        // (a) the re-scan itself failed.
        let service = Arc::new(crate::mock::MockService::new());
        let mut app = App::new(service, Flags::default());
        app.port_replacement_in_flight = true;
        drop(app.update(Message::PortReplacementValidated(
            LocalPortKind::Socks,
            Err("netsh TCP port-exclusion check timed out".to_string()),
        )));
        assert!(!app.port_replacement_in_flight);

        // (b) the fresh scan succeeded but validation rejected the value.
        let mut app = App::new(Arc::new(crate::mock::MockService::new()), Flags::default());
        app.port_replacement_in_flight = true;
        drop(app.update(Message::PortReplacementValidated(
            LocalPortKind::Socks,
            Ok(vec![TcpPortRange {
                start: 10808,
                end: 10808,
            }]),
        )));
        assert!(!app.port_replacement_in_flight); // validation rejected the value

        // (c) the persist step failed.
        let mut app = App::new(Arc::new(crate::mock::MockService::new()), Flags::default());
        app.port_replacement_in_flight = true;
        drop(app.update(Message::PortReplacementSaved(
            LocalPortKind::Socks,
            8080,
            Err("settings file is not writable".to_string()),
        )));
        assert!(!app.port_replacement_in_flight);

        // After any of them, a new Apply actually starts.
        let mut app = App::new(Arc::new(crate::mock::MockService::new()), Flags::default());
        app.port_replacement_in_flight = true;
        drop(app.update(Message::PortReplacementSaved(
            LocalPortKind::Socks,
            8080,
            Err("x".to_string()),
        )));
        drop(app.update(Message::ApplyPortReplacement(LocalPortKind::Socks)));
        assert!(app.port_replacement_in_flight);
    }

    /// `--smoke` flag parsing.
    #[test]
    fn smoke_flag_parse() {
        assert!(Flags::from_args(["mt-app", "--smoke"]).smoke);
        assert!(!Flags::from_args(["mt-app"]).smoke);
        assert!(!Flags::from_args(["--smokeful"]).smoke);
        assert!(!Flags::from_args(Vec::<String>::new()).smoke);
    }

    /// Numeric seed parsing (decimal + hex, garbage rejected).
    #[test]
    fn seed_parse() {
        assert_eq!(parse_seed("123"), Some(123));
        assert_eq!(parse_seed(" 123 "), Some(123));
        assert_eq!(parse_seed("0x6750A4"), Some(0x6750A4));
        assert_eq!(parse_seed("0XFF"), Some(0xFF));
        assert_eq!(parse_seed(" 4294967295 "), Some(u32::MAX));
        assert_eq!(
            parse_seed("6750A4"),
            None,
            "bare hex without 0x is rejected"
        );
        assert_eq!(parse_seed("-1"), None);
        assert_eq!(parse_seed("nope"), None);
    }

    /// D20: engine-tag → adapter matching (the per-interface graph's data
    /// router). Covers the plain shape, the dedup `#n` shape, the unbound
    /// link, name-prefix traps and bracket-in-tag traps.
    #[test]
    fn link_matches_adapter_shapes() {
        // Plain per-adapter link / carrier name.
        assert!(link_matches_adapter("gcp-vm [Wi-Fi]", "Wi-Fi"));
        assert!(link_matches_adapter("gcp-vm [Ethernet]", "Ethernet"));
        // Dedup suffix when two adapters share a friendly name.
        assert!(link_matches_adapter("gcp-vm [Ethernet #2]", "Ethernet"));
        // A DIFFERENT adapter must not match (no prefix smuggling:
        // "Ethernet 2" is not "Ethernet #2").
        assert!(!link_matches_adapter("gcp-vm [Ethernet 2]", "Ethernet"));
        assert!(!link_matches_adapter("gcp-vm [Wi-Fi Direct]", "Wi-Fi"));
        assert!(!link_matches_adapter("gcp-vm [Ethernet]", "Wi-Fi"));
        // The unbound single link (no adapter selected) owns no row.
        assert!(!link_matches_adapter("gcp-vm", "gcp-vm"));
        assert!(!link_matches_adapter("gcp-vm", "Ethernet"));
        // Brackets inside the PROFILE tag must not fake a match: the LAST
        // " [" is the adapter part.
        assert!(link_matches_adapter("weird [tag] [Ethernet]", "Ethernet"));
        assert!(!link_matches_adapter("weird [tag] [Ethernet]", "tag]"));
        // Empty adapter names never match.
        assert!(!link_matches_adapter("gcp-vm []", ""));
        assert!(!link_matches_adapter("gcp-vm [x]", "  "));
        // Unterminated bracket (defensive) matches nothing.
        assert!(!link_matches_adapter("gcp-vm [Ethernet", "Ethernet"));
    }

    /// D20: per-interface rate sampling — cumulative counters in, one
    /// (up, down) bytes/second sample per adapter row out; counter resets
    /// and vanished links degrade to a zero sample instead of a spike.
    #[cfg(feature = "mock")]
    #[test]
    fn adapter_rate_sampling_deltas_and_resets() {
        let mut app = App::new(Arc::new(crate::mock::MockService::new()), Flags::default());
        app.adapters = vec![
            AdapterRow {
                view: mt_service::AdapterView {
                    id: "eth-id".into(),
                    name: "Ethernet".into(),
                    description: String::new(),
                    ipv4: vec!["192.168.1.5".into()],
                    up: true,
                    selected: false,
                    ..mt_service::AdapterView::default()
                },
                selected: true,
                expanded: false,
            },
            AdapterRow {
                view: mt_service::AdapterView {
                    id: "wifi-id".into(),
                    name: "Wi-Fi".into(),
                    description: String::new(),
                    ipv4: vec!["192.168.1.6".into()],
                    up: true,
                    selected: false,
                    ..mt_service::AdapterView::default()
                },
                selected: true,
                expanded: false,
            },
        ];

        let snap = |eth: (u64, u64), wifi: (u64, u64)| StatusSnapshot {
            state: mt_service::ServiceState::Connected,
            active_profile: Some("gcp-vm".into()),
            up_since: None,
            restarts: 0,
            links: vec![
                mk_link("gcp-vm [Ethernet]", eth),
                mk_link("gcp-vm [Wi-Fi]", wifi),
            ],
            compression: Default::default(),
            sequence: 0,
            recovery: Default::default(),
        };
        fn mk_link(name: &str, bytes: (u64, u64)) -> mt_service::LinkStatus {
            mt_service::LinkStatus {
                adapter_name: mt_service::adapter_of_link_name(name),
                name: name.into(),
                ok: true,
                latency_ms: None,
                ewma_ms: None,
                quarantined: false,
                bytes_up: bytes.0,
                bytes_down: bytes.1,
                hint: None,
            }
        }

        // t0: first sight → zero sample (no fake spike).
        app.sample_adapter_rates(&snap((1000, 5000), (200, 900)));
        assert_eq!(
            app.adapter_rates["eth-id"].back(),
            Some(&(0, 0)),
            "first sample is zero"
        );
        // t1: +1 s counters → the delta is the rate.
        app.sample_adapter_rates(&snap((4000, 9000), (1200, 1900)));
        assert_eq!(app.adapter_rates["eth-id"].back(), Some(&(3000, 4000)));
        assert_eq!(app.adapter_rates["wifi-id"].back(), Some(&(1000, 1000)));
        // t2: counter RESET (engine respawn) saturates to zero, not u64 wrap.
        app.sample_adapter_rates(&snap((10, 10), (1300, 2900)));
        assert_eq!(app.adapter_rates["eth-id"].back(), Some(&(0, 0)));
        assert_eq!(app.adapter_rates["wifi-id"].back(), Some(&(100, 1000)));
        // t3: WiFi link GONE (adapter unticked + reconnect) → base cleared,
        // the surviving link keeps sampling; the vanished row goes flat-zero.
        let snap_eth_only = |eth: (u64, u64)| StatusSnapshot {
            state: mt_service::ServiceState::Connected,
            active_profile: Some("gcp-vm".into()),
            up_since: None,
            restarts: 0,
            links: vec![mk_link("gcp-vm [Ethernet]", eth)],
            compression: Default::default(),
            sequence: 0,
            recovery: Default::default(),
        };
        app.sample_adapter_rates(&snap_eth_only((5000, 12000)));
        assert_eq!(
            app.link_last_bytes.len(),
            1,
            "vanished link dropped from the delta base"
        );
        assert_eq!(app.adapter_rates["eth-id"].back(), Some(&(4990, 11990)));
        assert_eq!(app.adapter_rates["wifi-id"].back(), Some(&(0, 0)));
        // Series length is bounded by the graph window.
        for i in 0u64..(RATE_HISTORY_LEN as u64 + 20) {
            app.sample_adapter_rates(&snap_eth_only((5000 + i, 12000 + i)));
        }
        assert!(app.adapter_rates["eth-id"].len() <= RATE_HISTORY_LEN);
        assert!(app.adapter_rates["wifi-id"].len() <= RATE_HISTORY_LEN);
    }

    /// Rule editor model: add, edit, remove, dirty detection.
    #[test]
    fn rule_editor_add_edit_remove() {
        let saved = vec![RuleRow {
            kind: "domainSuffix".into(),
            value: "example.org".into(),
            action: "proxy".into(),
        }];
        let mut rules = saved.clone();
        rules.push(RuleRow {
            kind: RULE_KINDS[1].to_string(),
            value: "ads".to_string(),
            action: RULE_ACTIONS[2].to_string(),
        });
        assert!(rules != saved, "editor is dirty after add");
        rules[1].value = "trackers".to_string();
        assert_eq!(rules[1].value, "trackers");
        rules.remove(1);
        assert_eq!(rules, saved, "revert to canonical after remove");
    }

    /// fmt helpers (chip labels).
    #[test]
    fn fmt_helpers() {
        assert_eq!(util::fmt_bps(0), "0 B/s");
        assert_eq!(util::fmt_bps(1500), "1.5 KB/s");
        assert_eq!(util::fmt_bytes(1024 * 1024), "1.0 MB");
        assert_eq!(util::fmt_ms(84), "84 ms");
        assert_eq!(util::short("abcdef", 4), "abc…");
        assert_eq!(util::short("abc", 4), "abc");
    }

    /// Log filter prefix matching.
    #[test]
    fn log_filter_matches() {
        assert!(LogFilter::All.matches("anything"));
        assert!(LogFilter::Info.matches("INFO  core: tunnel up"));
        assert!(!LogFilter::Warning.matches("INFO  core: tunnel up"));
        assert!(LogFilter::Warning.matches("WARN  core: link degraded"));
        assert!(LogFilter::Error.matches("ERROR core: handshake failed"));
    }

    /// S17: autoscroll defaults ON (a log viewer tracks the tail until the
    /// user opts out), the toggle flips it, and re-enabling re-anchors.
    #[test]
    fn logs_autoscroll_default_and_toggle() {
        let mut app = App::new(Arc::new(crate::mock::MockService::new()), Flags::default());
        assert!(app.logs_autoscroll, "autoscroll defaults ON");
        let _ = app.update(Message::LogsAutoscrollToggled);
        assert!(!app.logs_autoscroll);
        let _ = app.update(Message::LogsAutoscrollToggled);
        assert!(app.logs_autoscroll);
    }

    /// S17: the autoscroll task is gated on the Logs screen being on
    /// display (scrolling an off-screen viewport is pointless work).
    #[test]
    fn logs_autoscroll_gated_on_screen() {
        let mut app = App::new(Arc::new(crate::mock::MockService::new()), Flags::default());
        app.screen = Screen::Status;
        assert!(!app.autoscroll_logs_now(), "off-screen: no task");
        app.screen = Screen::Logs;
        assert!(app.autoscroll_logs_now());
        app.logs_autoscroll = false;
        assert!(!app.autoscroll_logs_now(), "user opted out: no task");
    }

    /// S17: the titlebar version comes from the workspace-inherited
    /// CARGO_PKG_VERSION — a bare x.y.z triplet that moves with the
    /// release tag (guards the `version.workspace = true` wiring).
    #[test]
    fn app_version_is_release_triplet() {
        let v = app_version();
        let parts: Vec<&str> = v.split('.').collect();
        assert_eq!(parts.len(), 3, "version '{v}' must be x.y.z[-prerelease]");
        // Major and minor must be numeric digits.
        assert!(
            parts[0].bytes().all(|b| b.is_ascii_digit()),
            "version major '{v}' must be numeric"
        );
        assert!(
            parts[1].bytes().all(|b| b.is_ascii_digit()),
            "version minor '{v}' must be numeric"
        );
        // Patch may contain a prerelease suffix (e.g. "0-rc.1").
        assert!(
            !parts[2].is_empty()
                && parts[2]
                    .bytes()
                    .take_while(|b| b.is_ascii_digit())
                    .count()
                    > 0,
            "version patch '{v}' must start with a digit"
        );
    }

    /// S17: the logs scrollable id is stable across view rebuilds (the
    /// update path's snap_to targets the id the viewport was given).
    #[test]
    fn logs_scroll_id_stable() {
        assert_eq!(
            crate::screens::logs_scroll_id(),
            crate::screens::logs_scroll_id()
        );
    }

    /// Smoke run against the mock: init → tick loop → all screen views built.
    #[cfg(feature = "mock")]
    #[tokio::test]
    async fn smoke_run_drives_app_with_mock() {
        let service = Arc::new(crate::mock::MockService::new());
        let mut app = App::init_async(
            service,
            Flags {
                smoke: true,
                ..Flags::default()
            },
        )
        .await;
        assert!(app.status.is_some());
        assert_eq!(app.profiles.len(), 3, "mock seeds three synthetic profiles");
        assert_eq!(
            app.adapters.len(),
            8,
            "mock seeds the 3-NIC bond plus five virtual adapters (S13)"
        );

        // One tick per screen: every view (incl. Adapters) gets built.
        let report =
            run_smoke(&mut app, Screen::ALL.len(), Duration::from_millis(10)).expect("smoke ok");
        assert_eq!(report.ticks, Screen::ALL.len());
        assert_eq!(report.views_built, Screen::ALL.len());
        assert!(app.status.is_some());
    }

    #[cfg(feature = "mock")]
    #[tokio::test]
    async fn refresh_keeps_draft_identity_and_priority() {
        let mut app =
            App::init_async(Arc::new(crate::mock::MockService::new()), Flags::default()).await;
        let saved = app.settings.bonded_adapters.clone();
        drop(app.update(Message::AdapterMoved("mock-wifi".into(), 1)));
        drop(app.update(Message::AdapterExpanded("mock-ethernet".into())));
        let mut rows = app.service.adapters().await;
        rows.reverse();
        for v in &mut rows {
            v.name = "Duplicate".into();
            if v.id == "mock-ethernet" {
                v.up = false;
                v.ipv4.clear();
            }
        }
        drop(app.update(Message::AdaptersRefreshed(rows)));
        let grouped = app.adapter_groups();
        assert_eq!(grouped[0].1[0].view.id, "mock-ethernet");
        assert!(grouped[0].1[0].expanded);
        assert_eq!(app.settings.bonded_adapters, saved);
        assert_eq!(grouped.iter().map(|g| g.1.len()).sum::<usize>(), 8);
    }

    #[cfg(feature = "mock")]
    #[tokio::test]
    async fn strip_and_graph_share_samples_and_reset() {
        let mut app =
            App::init_async(Arc::new(crate::mock::MockService::new()), Flags::default()).await;
        for (up_bps, down_bps) in [(0, 0), (0, 100), (100, 0), (123456789, 987654321)] {
            drop(app.update(Message::Event(ServiceEvent::Throughput {
                up_bps,
                down_bps,
            })));
            assert_eq!(app.throughput, Some((up_bps, down_bps)));
            assert_eq!(app.rate_history.back().copied(), app.throughput);
        }
        for state in [
            ServiceState::Disconnected,
            ServiceState::Connecting,
            ServiceState::Failed,
        ] {
            drop(app.update(Message::Event(ServiceEvent::StateChanged(state))));
            assert!(app.throughput.is_none() && app.rate_history.is_empty());
        }
    }

    /// Adapters screen flow (S7 + S11): toggle → priority REORDER → apply
    /// → rows re-sync to the persisted selection AND order; revert drops a
    /// dirty draft (selection and order).
    #[cfg(feature = "mock")]
    #[tokio::test]
    async fn adapters_screen_toggle_move_apply_revert() {
        let service = Arc::new(crate::mock::MockService::new());
        let mut app = App::init_async(service, Flags::default()).await;

        // Seed (D23 + S13): the THREE wired adapters bonded, saved order
        // wifi → ethernet → cellular (the mock demo setup), plus five
        // virtual adapters that stay unticked (enumeration order below
        // the selected block).
        const UNTICKED: [&str; 5] = [
            "mock-bluetooth",
            "mock-vethernet-wsl",
            "mock-tailscale",
            "mock-loopback",
            "mock-virtualbox",
        ];
        assert_eq!(app.adapters.len(), 8);
        let ids: Vec<&str> = app.adapters.iter().map(|r| r.view.id.as_str()).collect();
        let mut expected = vec!["mock-wifi", "mock-ethernet", "mock-cellular"];
        expected.extend_from_slice(&UNTICKED);
        assert_eq!(ids, expected);
        assert!(app.adapters.iter().take(3).all(|r| r.selected));
        assert!(app.adapters.iter().skip(3).all(|r| !r.selected));
        assert!(!app.adapters_dirty(), "fresh load matches the saved order");
        assert_eq!(app.priority_position_of("mock-ethernet"), Some(2));
        assert_eq!(app.priority_position_of("mock-cellular"), Some(3));
        assert_eq!(app.priority_position_of("nope"), None);

        // Untick cellular (draft dirty, not persisted): it drops out of the
        // selected block but keeps its row position here (it was last).
        drop(app.update(Message::AdapterToggled("mock-cellular".into())));
        assert!(!app.adapters[2].selected);
        assert!(app.adapters[2].view.selected, "draft only — not applied");
        assert!(app.adapters_dirty());

        // Re-tick cellular: it must APPEND at the END of the selected
        // block (a re-admitted adapter gets the lowest priority).
        drop(app.update(Message::AdapterToggled("mock-cellular".into())));
        assert!(app.adapters[2].selected);
        assert!(!app.adapters_dirty(), "back to the saved set and order");

        // Untick ethernet: its row leaves the block (index moves!).
        drop(app.update(Message::AdapterToggled("mock-ethernet".into())));
        let ids: Vec<&str> = app.adapters.iter().map(|r| r.view.id.as_str()).collect();
        let mut expected = vec!["mock-wifi", "mock-cellular", "mock-ethernet"];
        expected.extend_from_slice(&UNTICKED);
        assert_eq!(
            ids, expected,
            "unselected row sinks below the selected block"
        );
        // Re-tick ethernet (now index 2): appends at the END of the block.
        drop(app.update(Message::AdapterToggled("mock-ethernet".into())));
        let ids: Vec<&str> = app.adapters.iter().map(|r| r.view.id.as_str()).collect();
        let mut expected = vec!["mock-wifi", "mock-cellular", "mock-ethernet"];
        expected.extend_from_slice(&UNTICKED);
        assert_eq!(
            ids, expected,
            "re-ticked adapter lands at the lowest priority"
        );
        assert!(app.adapters_dirty(), "order differs from the saved one");

        // REORDER: move Wi-Fi DOWN — swaps with cellular.
        drop(app.update(Message::AdapterMoved("mock-wifi".into(), 1)));
        let ids: Vec<&str> = app.adapters.iter().map(|r| r.view.id.as_str()).collect();
        let mut expected = vec!["mock-cellular", "mock-wifi", "mock-ethernet"];
        expected.extend_from_slice(&UNTICKED);
        assert_eq!(ids, expected);
        // Edge moves are no-ops (Wi-Fi is at the top of the block).
        drop(app.update(Message::AdapterMoved("mock-cellular".into(), -1)));
        let ids: Vec<&str> = app.adapters.iter().map(|r| r.view.id.as_str()).collect();
        assert_eq!(ids, expected);

        // Apply persists the new order (service call directly — the
        // established test idiom; the update task only wraps it in
        // Task::perform). NOTE: the real AdaptersApply filters to
        // SELECTED rows only — the unticked virtual adapters must NOT
        // land in bonded_adapters (this test idiom used to send every
        // row id, which the old all-bonded 3-seed could never expose).
        // The saved-handler chains settings + adapters + status reloads;
        // drive those service calls and feed the results back in the
        // same order.
        let draft: Vec<String> = app
            .adapters
            .iter()
            .filter(|r| r.selected)
            .map(|r| r.view.id.clone())
            .collect();
        app.service.set_bonded_adapters(draft).await.expect("apply");
        drop(app.update(Message::AdaptersSaved(Ok(()))));
        let settings = app.service.settings().await;
        drop(app.update(Message::SettingsLoaded(settings)));
        let views = app.service.adapters().await;
        drop(app.update(Message::AdaptersLoaded(views)));
        let ids: Vec<&str> = app.adapters.iter().map(|r| r.view.id.as_str()).collect();
        let mut expected = vec!["mock-cellular", "mock-wifi", "mock-ethernet"];
        expected.extend_from_slice(&UNTICKED);
        assert_eq!(ids, expected, "applied order survives the reload");
        assert!(!app.adapters_dirty());
        assert_eq!(app.priority_position_of("mock-cellular"), Some(1));
        assert!(app
            .adapters_status
            .as_deref()
            .unwrap_or("")
            .contains("priority"));

        // Revert drops an unsaved draft (selection AND order).
        drop(app.update(Message::AdapterToggled("mock-ethernet".into()))); // untick ethernet
        drop(app.update(Message::AdapterMoved("mock-cellular".into(), 1))); // cellular below wifi
        drop(app.update(Message::AdaptersReverted));
        let ids: Vec<&str> = app.adapters.iter().map(|r| r.view.id.as_str()).collect();
        assert_eq!(
            ids, expected,
            "revert restores the saved selection and order"
        );
        assert!(app.adapters.iter().take(3).all(|r| r.selected));
        assert!(app.adapters.iter().skip(3).all(|r| !r.selected));
    }

    /// S11: `sort_adapter_rows` (the load/revert ordering primitive).
    #[cfg(feature = "mock")]
    #[test]
    fn sort_adapter_rows_selected_first_in_saved_order() {
        let views = crate::mock::seed_adapters_public();
        let saved = vec!["mock-cellular".to_string(), "mock-wifi".to_string()];
        let mut rows: Vec<AdapterRow> = views
            .into_iter()
            .map(|view| AdapterRow {
                selected: saved.contains(&view.id),
                expanded: false,
                view,
            })
            .collect();
        sort_adapter_rows(&mut rows, &saved);
        let ids: Vec<&str> = rows.iter().map(|r| r.view.id.as_str()).collect();
        let mut expected = vec!["mock-cellular", "mock-wifi", "mock-ethernet"];
        expected.extend_from_slice(&[
            "mock-bluetooth",
            "mock-vethernet-wsl",
            "mock-tailscale",
            "mock-loopback",
            "mock-virtualbox",
        ]);
        assert_eq!(
            ids, expected,
            "selected block first in SAVED order, rest in enumeration order"
        );
    }

    /// Live re-theme: dispatching settings messages re-derives the theme.
    #[cfg(feature = "mock")]
    #[tokio::test]
    async fn theme_reroutes_on_settings_messages() {
        let service = Arc::new(crate::mock::MockService::new());
        let mut app = App::init_async(service, Flags::default()).await;
        let seed_before = app.theme.palette.seed();

        drop(app.update(Message::SeedSwatch(0xEA4335)));
        assert_eq!(app.theme.palette.seed(), 0xEA4335);
        assert_ne!(app.theme.palette.seed(), seed_before);
        assert_eq!(app.settings.theme_seed, 0xEA4335);
        assert_eq!(app.seed_text, "15352629");

        drop(app.update(Message::SeedFieldChanged("0x42f45b".to_string())));
        drop(app.update(Message::SeedCommitted));
        assert_eq!(app.theme.palette.seed(), 0x42F45B);

        // S18: explicit Dark mode flips the theme now (and the legacy
        // dark_mode shadow follows on save).
        drop(app.update(Message::ThemeModePicked("dark".to_string())));
        assert!(app.theme.dark);
        drop(app.update(Message::ThemeModePicked("light".to_string())));
        assert!(!app.theme.dark);
        // System mode resolves through the detected OS preference.
        drop(app.update(Message::ThemeModePicked("system".to_string())));
        assert_eq!(app.theme.dark, app.theme_dark());
        assert_eq!(app.settings.theme_mode, "system");
        // Garbage is rejected, leaving the mode untouched.
        drop(app.update(Message::ThemeModePicked("neon".to_string())));
        assert_eq!(app.settings.theme_mode, "system");

        // Invalid seed commit leaves the theme untouched.
        drop(app.update(Message::SeedFieldChanged("nope".to_string())));
        drop(app.update(Message::SeedCommitted));
        assert_eq!(app.theme.palette.seed(), 0x42F45B);
        assert!(app
            .settings_status
            .as_deref()
            .unwrap_or_default()
            .contains("invalid seed"));
    }

    /// S18: the accent wheel — press picks the color under the cursor,
    /// drag follows, release persists via the same save path as swatches.
    #[cfg(feature = "mock")]
    #[tokio::test]
    async fn wheel_drag_updates_seed_live_and_persists_on_release() {
        let service = Arc::new(crate::mock::MockService::new());
        let mut app = App::init_async(service, Flags::default()).await;
        let seed_before = app.theme.palette.seed();
        let s = crate::theme::COLOR_WHEEL_DRAW;

        // Cursor moves over the wheel WITHOUT dragging: remembered, no pick.
        drop(app.update(Message::WheelMoved(iced::Point::new(s / 2.0, s / 2.0))));
        assert_eq!(app.theme.palette.seed(), seed_before);

        // Press at the 12 o'clock rim: red seed, immediately applied.
        drop(app.update(Message::WheelPressed));
        assert!(app.wheel_dragging);
        let red = crate::theme::wheel_seed_at(iced::Point::new(s / 2.0, 4.0), s);
        drop(app.update(Message::WheelMoved(iced::Point::new(s / 2.0, 4.0))));
        assert_eq!(app.theme.palette.seed(), red);
        assert_eq!(app.seed_text, red.to_string());

        // Release: the drag ends and the pick rides the SAME save path as
        // the seed swatches (`save_settings` → Task::perform; the iced
        // runtime owns task execution, so a unit test drops the task —
        // the mock round-trip test covers the service save itself).
        drop(app.update(Message::WheelReleased));
        assert!(!app.wheel_dragging);
        assert_eq!(app.settings.theme_seed, red);
        assert_eq!(app.theme.palette.seed(), red);
        assert_eq!(app.settings.theme_mode, "system");

        // A stray release (no drag in progress) does nothing.
        drop(app.update(Message::WheelReleased));
        assert_eq!(app.theme.palette.seed(), red);
    }

    /// GUI update loop over the mock service: screen switches, the rules
    /// editor round-trips through the service, log events land, and the
    /// connect lifecycle is observable through the event pump.
    ///
    /// NOTE: `Task`s returned by `update` run on the iced runtime in
    /// production; here they are dropped, so service round-trips are driven
    /// by awaiting the service directly and re-entering `update` with the
    /// same messages the task mappers would produce.
    #[cfg(feature = "mock")]
    #[tokio::test]
    async fn update_loop_screens_and_rules() {
        let service = Arc::new(crate::mock::MockService::new());
        let mut app = App::init_async(service, Flags::default()).await;

        drop(app.update(Message::Screen(Screen::Routing)));
        assert_eq!(app.screen, Screen::Routing);
        let loaded = app.service.routing_rules().await;
        drop(app.update(Message::RulesLoaded(loaded)));
        assert_eq!(app.rules.len(), 4, "rules loaded");

        drop(app.update(Message::RuleAdded));
        assert_eq!(app.rules.len(), 5);
        assert_ne!(app.rules, app.rules_saved, "editor is dirty after add");
        drop(app.update(Message::RuleValue(4, "example.net".to_string())));

        // What `Message::RulesApply`'s task would do, then its result.
        let res = app
            .service
            .set_routing_rules(
                app.rules
                    .iter()
                    .map(|r| mt_service::RuleView {
                        kind: r.kind.clone(),
                        value: r.value.clone(),
                        action: r.action.clone(),
                    })
                    .collect(),
            )
            .await;
        drop(app.update(Message::RulesSaved(res)));
        assert_eq!(app.rules_saved, app.rules);
        assert_eq!(app.rules_saved[4].value, "example.net");
        assert_eq!(app.service.routing_rules().await.len(), 5);

        drop(app.update(Message::RuleRemoved(4)));
        let res = app
            .service
            .set_routing_rules(
                app.rules
                    .iter()
                    .map(|r| mt_service::RuleView {
                        kind: r.kind.clone(),
                        value: r.value.clone(),
                        action: r.action.clone(),
                    })
                    .collect(),
            )
            .await;
        drop(app.update(Message::RulesSaved(res)));

        // Event plumbing: a LogLine event reaches the buffer + filter.
        drop(app.update(Message::Event(mt_service::ServiceEvent::LogLine(
            "ERROR test: boom".to_string(),
        ))));
        assert!(app.logs.iter().any(|l| l.contains("boom")));
        drop(app.update(Message::LogFilterPicked("error".to_string())));
        assert_eq!(app.log_filter, LogFilter::Error);
        assert!(
            app.logs
                .iter()
                .find(|l| app.log_filter.matches(l))
                .is_some(),
            "filtered view is non-empty"
        );
        drop(app.update(Message::LogsCleared));
        assert!(app.logs.is_empty());

        // Connect lifecycle observed through the event pump.
        app.service.connect().await;
        tokio::time::sleep(Duration::from_millis(900)).await;
        assert!(app.pump_events() > 0, "state/link/log events pumped");
        app.status = Some(app.service.status().await);
        assert_eq!(
            app.status.as_ref().map(|s| s.state),
            Some(mt_service::ServiceState::Connected)
        );
        assert!(app.is_connected());
    }

    /// S15: the close-request decision table (D25 §3). The platform arm
    /// is compiled per-target; this test pins the reachable arms.
    #[test]
    fn close_action_decision() {
        // Off (the default) always really closes.
        assert_eq!(close_action(false, false), CloseAction::Exit);
        assert_eq!(close_action(false, true), CloseAction::Exit);
        // On: Windows + live tray hides; everything else minimizes.
        if cfg!(windows) {
            assert_eq!(close_action(true, true), CloseAction::Hide);
        }
        assert_eq!(close_action(true, false), CloseAction::Minimize);
        if !cfg!(windows) {
            assert_eq!(close_action(true, true), CloseAction::Minimize);
        }
    }

    /// S15: titlebar double-press detection window.
    #[test]
    fn titlebar_double_click_window() {
        let now = std::time::Instant::now();
        assert!(!is_double_click(None, now), "first press is never a double");
        assert!(is_double_click(
            Some(now - std::time::Duration::from_millis(100)),
            now
        ));
        assert!(
            is_double_click(Some(now - std::time::Duration::from_millis(449)), now),
            "inside the window"
        );
        assert!(
            !is_double_click(Some(now - std::time::Duration::from_millis(600)), now),
            "outside the window"
        );
    }

    /// S15: close_to_tray persists through the service (settings roundtrip
    /// through the mock backend, same pattern as the other toggles).
    #[tokio::test]
    async fn close_to_tray_settings_roundtrip() {
        let service = Arc::new(crate::mock::MockService::new());
        let mut s = service.settings().await;
        assert!(!s.close_to_tray, "default off");
        s.close_to_tray = true;
        service.set_settings(s).await.expect("save");
        let reloaded = service.settings().await;
        assert!(reloaded.close_to_tray);
    }

    /// S15: `begin_exit` releases the tray handle idempotently (the tray
    /// is None on this platform's test build; the take() path must still
    /// be safe to run twice).
    #[tokio::test]
    async fn begin_exit_is_idempotent_without_tray() {
        let service = Arc::new(crate::mock::MockService::new());
        let mut app = App::init_async(service, Flags::default()).await;
        drop(app.begin_exit());
        drop(app.begin_exit());
    }

    // --- S16: session totals, window-menu anchor, always-on-top --------------

    /// S16: session byte totals accumulate per-link deltas, count a
    /// counter RESET as its full new value (no dip), and zero when the
    /// tunnel leaves Connected.
    #[test]
    fn session_totals_accumulate_and_reset() {
        let service = Arc::new(crate::mock::MockService::new());
        let mut app = App::new(service, Flags::default());
        let snap = |eth: (u64, u64)| StatusSnapshot {
            state: mt_service::ServiceState::Connected,
            active_profile: Some("gcp-vm".into()),
            up_since: None,
            restarts: 0,
            links: vec![mt_service::LinkStatus {
                adapter_name: mt_service::adapter_of_link_name("gcp-vm [Ethernet]"),
                name: "gcp-vm [Ethernet]".into(),
                ok: true,
                latency_ms: None,
                ewma_ms: None,
                quarantined: false,
                bytes_up: eth.0,
                bytes_down: eth.1,
                hint: None,
            }],
            compression: Default::default(),
            sequence: 0,
            recovery: Default::default(),
        };
        // first sight: zero.
        app.sample_adapter_rates(&snap((1000, 5000)));
        assert_eq!(app.session_bytes, (0, 0));
        // +3 KB up / +4 KB down.
        app.sample_adapter_rates(&snap((4000, 9000)));
        assert_eq!(app.session_bytes, (3000, 4000));
        // counter reset (engine respawn): the full 10/10 counts.
        app.sample_adapter_rates(&snap((10, 10)));
        assert_eq!(app.session_bytes, (3010, 4010));
        // leaving Connected wipes the session totals (next session is
        // fresh, like the graphs).
        drop(app.update(Message::Event(ServiceEvent::StateChanged(
            ServiceState::Disconnected,
        ))));
        assert_eq!(app.session_bytes, (0, 0));
    }

    /// S16: the window menu anchor clamps to the window and drops below
    /// the 40 px titlebar strip; a missing cursor falls back top-right.
    #[test]
    fn title_menu_anchor_clamps() {
        let service = Arc::new(crate::mock::MockService::new());
        let mut app = App::new(service, Flags::default());
        app.window_size = Some(iced::Size::new(1080.0, 720.0));

        // Cursor near the right edge: the 232 px menu is pulled left.
        drop(app.update(Message::CursorMoved(iced::Point::new(1070.0, 20.0))));
        drop(app.update(Message::TitleContext));
        let a = app.title_menu.expect("menu open");
        assert_eq!(a.y, 44.0, "drops below the strip");
        assert!(a.x <= 1080.0 - 232.0 - 8.0 + 0.5, "clamped right: {}", a.x);
        assert!(a.x >= 4.0);

        // No cursor at all: falls back to a sane top-right anchor.
        app.cursor = None;
        drop(app.update(Message::TitleContext));
        let b = app.title_menu.expect("menu open");
        assert!(b.x >= 700.0, "fallback anchors right: {}", b.x);
        assert_eq!(b.y, 44.0);

        // Dismiss closes it.
        drop(app.update(Message::TitleContextDismiss));
        assert!(app.title_menu.is_none());
    }

    /// S16: the always-on-top menu item flips the setting and closes the
    /// menu; the Settings toggler flips it back; the view persists
    /// through the service (the update()'s Task save is runtime-driven,
    /// so persistence is proven directly, like the S15 twin test).
    #[tokio::test]
    async fn always_on_top_menu_item_roundtrips() {
        let service = Arc::new(crate::mock::MockService::new());
        let mut app = App::init_async(service, Flags::default()).await;
        assert!(!app.settings.always_on_top);
        drop(app.update(Message::TitleMenu(TitleMenuItem::AlwaysOnTop)));
        assert!(app.settings.always_on_top, "toggled on");
        assert!(app.title_menu.is_none(), "menu closed after pick");
        // Idempotent same-value path.
        drop(app.update(Message::AlwaysOnTopToggled(true)));
        assert!(app.settings.always_on_top);
        // And back off via the Settings toggler.
        drop(app.update(Message::AlwaysOnTopToggled(false)));
        assert!(!app.settings.always_on_top);
        // The SettingsView round-trips the field through the service.
        let mut s = app.service.settings().await;
        assert!(!s.always_on_top, "mock default off");
        s.always_on_top = true;
        app.service.set_settings(s).await.expect("save");
        assert!(app.service.settings().await.always_on_top);
    }

    // --- S19: server editing, speed test, kill switch, diagnostics ---------

    /// S19: the Edit dialog flow — open (fetch), type into fields, save
    /// (update_profile), close; a failing save keeps the dialog open with
    /// the error in it.
    #[cfg(feature = "mock")]
    #[tokio::test]
    async fn edit_dialog_open_type_save_close() {
        let service = Arc::new(crate::mock::MockService::new());
        let mut app = App::init_async(service, Flags::default()).await;
        let id = app.profiles[0].id.clone();
        assert!(app.edit.is_none());

        // Open: the fetch completes into a draft.
        drop(app.update(Message::EditServer(id.clone())));
        let details = app.service.profile_details(&id).await.expect("details");
        drop(app.update(Message::EditLoaded(id.clone(), Ok(details.clone()))));
        let draft = app.edit.as_ref().expect("dialog open");
        assert_eq!(draft.id, id);
        assert_eq!(draft.tag, details.tag);
        assert!(
            draft.is_reality(),
            "the mock's seed vless profile is REALITY"
        );

        // Type: rename + retag the port.
        drop(app.update(Message::EditField(EditField::Tag, "edited".into())));
        drop(app.update(Message::EditField(EditField::Port, "8443".into())));
        drop(app.update(Message::EditField(EditField::Sni, "new.sni.example".into())));
        let draft = app.edit.as_ref().expect("still open");
        assert_eq!(draft.tag, "edited");
        assert_eq!(draft.port, "8443");
        assert_eq!(draft.sni, "new.sni.example");

        // Save: the service applies the edit; the dialog closes and the
        // notice names the saved server.
        let res = app
            .service
            .update_profile(&id, app.edit.as_ref().unwrap().to_details())
            .await
            .expect("save");
        drop(app.update(Message::EditSaved(Ok(res))));
        assert!(app.edit.is_none(), "closed after a good save");
        assert!(app.notice.as_deref().unwrap_or("").contains("edited"));

        // A failing save keeps the dialog open with the error shown.
        drop(app.update(Message::EditServer(id.clone())));
        let details = app.service.profile_details(&id).await.expect("details");
        drop(app.update(Message::EditLoaded(id.clone(), Ok(details))));
        drop(app.update(Message::EditSaved(Err(
            "port must be a number 0-65535".into(),
        ))));
        let draft = app.edit.as_ref().expect("still open on error");
        assert_eq!(
            draft.error.as_deref(),
            Some("port must be a number 0-65535")
        );
        assert!(!draft.saving);
        drop(app.update(Message::EditCancel));
        assert!(app.edit.is_none(), "cancel closes");
    }

    /// S19: the speed-test card state machine — in-flight guard, result
    /// lands, errors land too.
    #[cfg(feature = "mock")]
    #[tokio::test]
    async fn speed_test_message_flow() {
        let service = Arc::new(crate::mock::MockService::new());
        let mut app = App::init_async(service, Flags::default()).await;
        assert!(app.speed.is_none());
        drop(app.update(Message::SpeedTest));
        assert!(app.speed_testing);
        let res = app.service.speed_test(None).await;
        drop(app.update(Message::SpeedTested(res)));
        assert!(!app.speed_testing);
        let info = app
            .speed
            .as_ref()
            .expect("result present")
            .as_ref()
            .expect("ok");
        assert!(info.mbps > 0.0);
        // Errors surface in the result and the log buffer.
        drop(app.update(Message::SpeedTest));
        drop(app.update(Message::SpeedTested(Err("no data received".into()))));
        assert!(app.speed.as_ref().expect("error result present").is_err());
        assert!(app.logs.iter().any(|l| l.contains("speed test")));
    }

    /// S22: the upload-test state machine — the in-flight guard, the
    /// result landing, and errors landing in the log buffer too.
    #[cfg(feature = "mock")]
    #[tokio::test]
    async fn speed_upload_test_message_flow() {
        let service = Arc::new(crate::mock::MockService::new());
        let mut app = App::init_async(service, Flags::default()).await;
        assert!(app.speed_up.is_none());
        drop(app.update(Message::SpeedTestUpload));
        assert!(app.speed_up_testing);
        // The in-flight guard: a second trigger while testing is a no-op.
        drop(app.update(Message::SpeedTestUpload));
        let res = app.service.speed_test_upload(None).await;
        drop(app.update(Message::SpeedUploadTested(res)));
        assert!(!app.speed_up_testing);
        let info = app
            .speed_up
            .as_ref()
            .expect("result present")
            .as_ref()
            .expect("ok");
        assert!(info.mbps > 0.0);
        // Errors surface in the result and the log buffer.
        drop(app.update(Message::SpeedTestUpload));
        drop(app.update(Message::SpeedUploadTested(Err("no data sent".into()))));
        assert!(app
            .speed_up
            .as_ref()
            .expect("error result present")
            .is_err());
        assert!(app.logs.iter().any(|l| l.contains("upload speed test")));
    }

    /// S23: the shell-open module carries the file-manager command test
    /// (crate::shell_open::tests::file_manager_command_targets_the_os_file_manager)
    /// plus the spawn-failure and ShellExecuteW-code-table tests.
    #[test]
    fn shell_open_module_is_wired() {
        // The handler path goes through crate::shell_open::open_folder;
        // smoke-cover the re-export direction on every platform.
        let dir = std::env::temp_dir().join("mt-shell-open-wired");
        let _ = std::fs::create_dir_all(&dir);
        let _ = crate::shell_open::open_folder(&dir);
    }

    /// S21 (feature o): the QoS toggle updates the draft settings exactly
    /// like the kill-switch twin (persistence through the service is
    /// proven directly in real_service's qos_toggle test).
    #[cfg(feature = "mock")]
    #[tokio::test]
    async fn s21_qos_toggle_updates_draft() {
        let service = Arc::new(crate::mock::MockService::new());
        let mut app = App::init_async(service, Flags::default()).await;
        assert!(!app.settings.qos_fair);
        drop(app.update(Message::QosToggled(true)));
        assert!(app.settings.qos_fair);
        drop(app.update(Message::QosToggled(false)));
        assert!(!app.settings.qos_fair);
    }

    /// E72: compression controls — OFF guards the sub-controls (stored
    /// preferences survive), the strength slider is draft-only until
    /// release, and values clamp to 0–100.
    #[cfg(feature = "mock")]
    #[tokio::test]
    async fn e72_compression_controls_guard_and_draft() {
        let service = Arc::new(crate::mock::MockService::new());
        let mut app = App::init_async(service, Flags::default()).await;
        assert!(!app.settings.compression_enabled);
        assert_eq!(app.settings.compression_mode, "automatic");
        assert_eq!(app.settings.compression_algorithm, "automatic");
        assert_eq!(app.settings.compression_strength, 50);

        // While OFF, sub-control messages are inert no-ops.
        drop(app.update(Message::CompressionModePicked("manual".to_string())));
        drop(app.update(Message::CompressionAlgorithmPicked("lz4".to_string())));
        drop(app.update(Message::CompressionStrengthDraft(90)));
        drop(app.update(Message::CompressionStrengthCommitted));
        assert_eq!(app.settings.compression_mode, "automatic");
        assert_eq!(app.settings.compression_algorithm, "automatic");
        assert_eq!(app.settings.compression_strength, 50);
        assert_eq!(app.compression_strength_draft, None);

        // Enable: picks now land; strength drags stay draft-only.
        drop(app.update(Message::CompressionToggled(true)));
        assert!(app.settings.compression_enabled);
        drop(app.update(Message::CompressionModePicked("manual".to_string())));
        drop(app.update(Message::CompressionAlgorithmPicked("lz4".to_string())));
        assert_eq!(app.settings.compression_mode, "manual");
        assert_eq!(app.settings.compression_algorithm, "lz4");
        drop(app.update(Message::CompressionStrengthDraft(80)));
        assert_eq!(app.compression_strength_draft, Some(80));
        assert_eq!(
            app.settings.compression_strength, 50,
            "draft does not persist until release"
        );
        drop(app.update(Message::CompressionStrengthDraft(140)));
        assert_eq!(
            app.compression_strength_draft,
            Some(100),
            "clamped to 0–100"
        );
        drop(app.update(Message::CompressionStrengthCommitted));
        assert_eq!(app.settings.compression_strength, 100);
        assert_eq!(app.compression_strength_draft, None);

        // Turning OFF preserves the stored preferences (re-enable restores).
        drop(app.update(Message::CompressionToggled(false)));
        assert!(!app.settings.compression_enabled);
        assert_eq!(app.settings.compression_mode, "manual");
        assert_eq!(app.settings.compression_algorithm, "lz4");
        assert_eq!(app.settings.compression_strength, 100);

        // Compare section flips independently.
        assert!(!app.compression_compare_open);
        drop(app.update(Message::CompressionCompareToggled));
        assert!(app.compression_compare_open);
    }

    /// S23: the reset-to-defaults button — one click arms (status line
    /// explains the scope, nothing changes), a second click applies the
    /// stock view locally, persists it through the service AND clears
    /// the bonded-adapter selection, and any other settings mutation
    /// disarms an armed reset.
    #[cfg(feature = "mock")]
    #[tokio::test]
    async fn s23_reset_settings_two_click_flow() {
        let service = Arc::new(crate::mock::MockService::new());
        let mut app = App::init_async(service.clone(), Flags::default()).await;
        // Dirty several settings (seed, policy, qos, bond mode) so the
        // reset has something to actually revert.
        app.settings.theme_seed = 0xEA4335;
        app.settings.merge_policy = "failover".to_string();
        app.settings.qos_fair = true;
        app.settings.kill_switch = true;
        app.settings.window_w = 1280;
        app.settings.window_h = 900;
        drop(app.update(Message::SettingsSaved(Ok(())))); // clear status noise

        // FIRST click: armed, nothing applied yet.
        drop(app.update(Message::ResetSettingsPressed));
        assert!(app.reset_armed);
        assert!(app
            .settings_status
            .as_deref()
            .unwrap_or_default()
            .contains("servers and routing rules are kept"));
        assert_eq!(app.settings.theme_seed, 0xEA4335, "first click is inert");

        // SECOND click: stock view applied locally, the persistence tasks
        // are dispatched (the iced runtime awaits them; this test drops
        // them — the service-side round-trip is proven in real_service's
        // s23_reset_round_trip_persists test).
        drop(app.update(Message::ResetSettingsPressed));
        assert!(!app.reset_armed);
        assert!(app.settings_reset_pending);
        assert_eq!(
            app.settings,
            SettingsView::default(),
            "GUI draft is the stock view"
        );
        assert_eq!(app.seed_text, "6770852", "seed field follows the reset");
        // The completion note (the SettingsSaved arrival follows the
        // persisted save in the runtime; here it is driven directly).
        drop(app.update(Message::SettingsSaved(Ok(()))));
        assert_eq!(
            app.settings_status.as_deref(),
            Some("settings reset to defaults — servers and routing rules untouched")
        );
        assert!(!app.settings_reset_pending);

        // An armed reset disarms on any other settings mutation.
        drop(app.update(Message::ResetSettingsPressed));
        assert!(app.reset_armed);
        drop(app.update(Message::QosToggled(true)));
        assert!(!app.reset_armed, "a settings mutation disarms the reset");
    }

    /// S23: window-size persistence — Resized updates the draft (clamped
    /// to the minimum), the debounce holds writes until quiet ticks, and
    /// the save round-trip lands exactly the settled size.
    #[cfg(feature = "mock")]
    #[tokio::test]
    async fn s23_window_size_persistence() {
        let service = Arc::new(crate::mock::MockService::new());
        let mut app = App::init_async(service, Flags::default()).await;
        assert_eq!((app.settings.window_w, app.settings.window_h), (1080, 720));

        // A stream of Resized events: only the LAST one matters.
        let id = iced::window::Id::unique();
        for (w, h) in [(1200.0, 800.0), (1280.0, 850.0), (1400.0, 900.0)] {
            drop(app.update(Message::WindowEvent(
                id,
                iced::window::Event::Resized(iced::Size::new(w, h)),
            )));
        }
        assert_eq!((app.settings.window_w, app.settings.window_h), (1400, 900));
        assert!(app.window_save_pending, "waiting for the debounce");

        // Debounce: quiet ticks below the threshold do not save yet.
        for _ in 0..(WINDOW_SAVE_DEBOUNCE_TICKS - 1) {
            drop(app.update(Message::Tick));
        }
        assert!(app.window_save_pending);
        drop(app.update(Message::Tick)); // the Nth quiet tick flushes
        assert!(!app.window_save_pending);
        // The flush dispatches the (dropped here) save task; the
        // service-side round-trip is proven in real_service's
        // s23_window_size_round_trip test.

        // Sub-minimal events are clamped, never wedging the layout.
        drop(app.update(Message::WindowEvent(
            id,
            iced::window::Event::Resized(iced::Size::new(400.0, 300.0)),
        )));
        assert_eq!(
            (app.settings.window_w, app.settings.window_h),
            (WINDOW_MIN_W, WINDOW_MIN_H),
            "clamped to the window minimum"
        );
    }

    /// S19: kill switch + diagnostics + speed-URL toggles update the draft
    /// settings (the save task is runtime-driven; persistence through the
    /// service is proven directly like the S15/S16 twins) and the view
    /// modal only exists while a dialog is open.
    #[cfg(feature = "mock")]
    #[tokio::test]
    async fn s19_settings_toggles_and_modal_gating() {
        let service = Arc::new(crate::mock::MockService::new());
        let mut app = App::init_async(service, Flags::default()).await;
        assert!(!app.settings.kill_switch);
        drop(app.update(Message::KillSwitchToggled(true)));
        assert!(app.settings.kill_switch);
        assert!(!app.settings.diagnostics);
        drop(app.update(Message::DiagnosticsToggled(true)));
        assert!(app.settings.diagnostics);
        drop(app.update(Message::SpeedUrlChanged("http://x.example/f".into())));
        assert_eq!(app.settings.speed_test_url, "http://x.example/f");

        // The modal layer only renders while the draft exists (view()
        // gates on edit.is_some()).
        drop(app.view());
        assert!(app.edit.is_none());
        let id = app.profiles[0].id.clone();
        let details = app.service.profile_details(&id).await.expect("details");
        drop(app.update(Message::EditLoaded(id, Ok(details))));
        assert!(app.edit.is_some());
        drop(app.view()); // builds fine with the dialog up (no panic)

        // The mock keeps no diagnostics file: DiagPath(None) keeps the
        // Settings caption honest.
        drop(app.update(Message::DiagPath(None)));
        assert!(app.diag_path.is_none());
        drop(app.update(Message::DiagPath(Some("/tmp/x.log".into()))));
        assert_eq!(app.diag_path.as_deref(), Some("/tmp/x.log"));
    }

    /// S19 (review fix): the KILL SWITCH banner gate — visible exactly
    /// when the switch is armed AND the tunnel FAILED (the give_up state).
    #[test]
    fn kill_switch_banner_gate() {
        use mt_service::ServiceState as St;
        assert!(crate::app::kill_switch_banner_visible(St::Failed, true));
        assert!(!crate::app::kill_switch_banner_visible(St::Failed, false));
        assert!(!crate::app::kill_switch_banner_visible(St::Connected, true));
        assert!(!crate::app::kill_switch_banner_visible(
            St::Disconnected,
            true
        ));
        assert!(!crate::app::kill_switch_banner_visible(
            St::Connecting,
            true
        ));
    }

    /// S19 (review fix): a failed server edit ALSO lands in the Logs tab.
    #[cfg(feature = "mock")]
    #[tokio::test]
    async fn edit_save_failure_is_logged() {
        let service = Arc::new(crate::mock::MockService::new());
        let mut app = App::init_async(service, Flags::default()).await;
        let id = app.profiles[0].id.clone();
        let details = app.service.profile_details(&id).await.expect("details");
        drop(app.update(Message::EditLoaded(id, Ok(details))));
        drop(app.update(Message::EditSaved(Err("boom".into()))));
        assert!(app
            .logs
            .iter()
            .any(|l| l.contains("server edit failed: boom")));
        assert!(app.edit.is_some(), "dialog stays open with the error");
    }

    // --- UI-A/B/C: adapter_groups tests ---
    #[cfg(feature = "mock")]
    #[tokio::test]
    async fn adapter_groups_all_and_search() {
        let service = Arc::new(crate::mock::MockService::new());
        let mut app = App::init_async(service, Flags::default()).await;

        // Seed adapters directly (bypassing the service for determinism).
        app.adapters = vec![
            AdapterRow {
                view: mt_service::AdapterView {
                    id: "eth0".to_string(),
                    name: "Ethernet".to_string(),
                    description: "Intel Ethernet".to_string(),
                    ipv4: vec!["192.168.1.5".to_string()],
                    up: true,
                    selected: false,
                    ..mt_service::AdapterView::default()
                },
                selected: true,
                expanded: false,
            },
            AdapterRow {
                view: mt_service::AdapterView {
                    id: "wlan0".to_string(),
                    name: "Wi-Fi".to_string(),
                    description: "Intel Wireless".to_string(),
                    ipv4: vec!["192.168.1.10".to_string()],
                    up: true,
                    selected: false,
                    ..mt_service::AdapterView::default()
                },
                selected: false,
                expanded: false,
            },
            AdapterRow {
                view: mt_service::AdapterView {
                    id: "bt0".to_string(),
                    name: "Bluetooth".to_string(),
                    description: "Intel Bluetooth".to_string(),
                    ipv4: vec![],
                    up: false,
                    selected: false,
                    ..mt_service::AdapterView::default()
                },
                selected: false,
                expanded: false,
            },
        ];

        let groups = app.adapter_groups();
        assert_eq!(groups.len(), 3);
        assert_eq!(groups[0].1[0].view.id, "eth0");
        assert_eq!(groups[2].1[0].view.id, "bt0");
        drop(app.update(Message::AdapterToggled("bt0".into())));
        app.adapter_sort_direction = mt_service::SortDirection::Descending;
        assert_eq!(app.adapter_groups()[0].1[1].view.id, "bt0");
        app.adapter_search = "bluetooth".into();
        assert_eq!(app.adapter_groups()[0].1.len(), 1);
        app.adapter_search.clear();
        drop(app.update(Message::AdapterToggled("bt0".into())));
        app.settings.selected_first = false;
        // Legacy display mode.
        let groups = app.adapter_groups();
        let total: usize = groups.iter().map(|(_, rows)| rows.len()).sum();
        assert_eq!(total, 3);
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].0, "All Adapters");

        // Search by name (case-insensitive).
        app.adapter_search = "wi-fi".to_string();
        let groups = app.adapter_groups();
        let total: usize = groups.iter().map(|(_, rows)| rows.len()).sum();
        assert_eq!(total, 1);
        assert_eq!(groups[0].1[0].view.id, "wlan0");

        // Search by IP.
        app.adapter_search = "192.168.1.5".to_string();
        let groups = app.adapter_groups();
        let total: usize = groups.iter().map(|(_, rows)| rows.len()).sum();
        assert_eq!(total, 1);
        assert_eq!(groups[0].1[0].view.id, "eth0");

        // Search by description.
        app.adapter_search = "bluetooth".to_string();
        let groups = app.adapter_groups();
        let total: usize = groups.iter().map(|(_, rows)| rows.len()).sum();
        assert_eq!(total, 1);
        assert_eq!(groups[0].1[0].view.id, "bt0");

        // Search matches nothing.
        app.adapter_search = "nonexistent".to_string();
        let groups = app.adapter_groups();
        let total: usize = groups.iter().map(|(_, rows)| rows.len()).sum();
        assert_eq!(total, 0);
    }

    #[cfg(feature = "mock")]
    #[tokio::test]
    async fn adapter_groups_search_ipv6_and_switch_preserves_state() {
        let service = Arc::new(crate::mock::MockService::new());
        let mut app = App::init_async(service, Flags::default()).await;
        app.adapters = vec![AdapterRow {
            view: mt_service::AdapterView {
                id: "eth0".to_string(),
                name: "Ethernet".to_string(),
                description: "Intel Ethernet".to_string(),
                ipv4: vec![],
                ipv6: vec!["2001:db8::42".to_string()],
                up: true,
                ..mt_service::AdapterView::default()
            },
            selected: false,
            expanded: false,
        }];

        app.adapter_search = "DB8::42".to_string();
        app.adapter_sort_criteria = mt_service::AdapterSortCriteria::Ip;
        app.adapter_sort_direction = mt_service::SortDirection::Descending;
        app.adapter_group_mode = mt_service::AdapterGroupMode::AllTogether;
        assert_eq!(app.adapter_groups()[0].1.len(), 1, "IPv6 search matches");

        // Switching the grouping mode must not clear search/sort.
        drop(app.update(Message::AdapterGroupChanged(
            mt_service::AdapterGroupMode::AdapterType,
        )));
        assert_eq!(app.adapter_search, "DB8::42");
        assert_eq!(
            app.adapter_sort_criteria,
            mt_service::AdapterSortCriteria::Ip
        );
        assert_eq!(
            app.adapter_sort_direction,
            mt_service::SortDirection::Descending
        );
        let groups = app.adapter_groups();
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].0, "Ethernet");
        assert_eq!(groups[0].1.len(), 1);
    }

    /// Grouped rows are display-ordered independently of `App::adapters`;
    /// every row action carries the stable adapter ID so the right row is
    /// changed even when a group-local index differs from the global one.
    #[cfg(feature = "mock")]
    #[tokio::test]
    async fn grouped_adapter_actions_target_stable_ids() {
        let service = Arc::new(crate::mock::MockService::new());
        let mut app = App::init_async(service, Flags::default()).await;
        let row = |id: &str, name: &str, selected: bool| AdapterRow {
            view: mt_service::AdapterView {
                id: id.to_string(),
                name: name.to_string(),
                description: name.to_string(),
                up: true,
                selected,
                ..mt_service::AdapterView::default()
            },
            selected,
            expanded: false,
        };
        // Global order: Wi-Fi(0), Ethernet(1). Name-sorted type groups show
        // Ethernet first, so the visible row index is NOT the global index.
        app.adapters = vec![row("wifi", "Wi-Fi", true), row("eth", "Ethernet", false)];
        app.settings.selected_first = false;
        app.adapter_group_mode = mt_service::AdapterGroupMode::AdapterType;
        app.adapter_sort_criteria = mt_service::AdapterSortCriteria::Name;
        let groups = app.adapter_groups();
        assert_eq!(groups[0].0, "Ethernet");
        assert_eq!(groups[0].1[0].view.id, "eth");

        drop(app.update(Message::AdapterExpanded("eth".into())));
        assert!(app.adapters[1].expanded, "eth expanded");
        assert!(!app.adapters[0].expanded, "wifi untouched");

        drop(app.update(Message::AdapterToggled("eth".into())));
        assert!(app.adapters[1].selected, "eth ticked");
        assert!(app.adapters[0].selected, "wifi keeps its state");

        drop(app.update(Message::AdapterMoved("eth".into(), -1)));
        let ids: Vec<&str> = app.adapters.iter().map(|r| r.view.id.as_str()).collect();
        assert_eq!(ids[0], "eth", "eth moved above wifi by stable id");
    }

    /// UI-D: a parsed file is only a preview until "Apply import"; cancel and
    /// a failed service save both leave the live settings untouched.
    #[cfg(feature = "mock")]
    #[tokio::test]
    async fn settings_import_is_previewed_confirmed_and_rolls_back_on_error() {
        let service = Arc::new(crate::mock::MockService::new());
        let mut app = App::init_async(service, Flags::default()).await;
        let original = app.settings.clone();
        let target = SettingsView {
            theme_seed: 0xABCDEF,
            merge_policy: "priority".into(),
            ..SettingsView::default()
        };
        let json = settings_io::export_json(&target, "0.17.0", 1).expect("export");
        let preview = settings_io::parse_preview(&json, "portable.json", &original).expect("parse");
        assert!(preview.changed_fields.contains(&"theme_seed".to_string()));

        drop(app.update(Message::SettingsImported(Ok(Some(preview)))));
        assert!(app.settings_import_preview.is_some());
        assert_eq!(app.settings, original, "preview mutates nothing");

        drop(app.update(Message::SettingsImportCancelled));
        assert!(app.settings_import_preview.is_none());
        assert_eq!(app.settings, original);

        let preview = settings_io::parse_preview(&json, "portable.json", &original).expect("parse");
        drop(app.update(Message::SettingsImported(Ok(Some(preview)))));
        let task = app.update(Message::SettingsImportConfirmed);
        assert!(app.settings_import_busy, "apply started");
        drop(task); // the iced runtime owns the service call; state is below

        let applied =
            settings_io::apply_preview(&original, app.settings_import_preview.as_ref().unwrap())
                .expect("apply");
        drop(app.update(Message::SettingsImportApplied(Ok(applied))));
        assert!(!app.settings_import_busy);
        assert!(app.settings_import_preview.is_none());
        assert_eq!(app.settings.theme_seed, 0xABCDEF);
        assert_eq!(app.settings.merge_policy, "priority");

        // A service failure keeps the preview for a retry and does not
        // report success.
        let json = settings_io::export_json(&target, "0.17.0", 1).expect("export");
        let preview =
            settings_io::parse_preview(&json, "portable.json", &app.settings).expect("parse");
        drop(app.update(Message::SettingsImported(Ok(Some(preview)))));
        let before = app.settings.clone();
        drop(app.update(Message::SettingsImportApplied(Err(
            "service refused; previous settings were restored".into(),
        ))));
        assert!(app.settings_import_preview.is_some(), "retry possible");
        assert_eq!(app.settings, before, "local state not half-applied");
        assert!(app
            .settings_status
            .as_deref()
            .unwrap_or_default()
            .contains("previous settings were restored"));
    }

    /// UI-D: a rejected import is compensated by writing the previous
    /// settings back; a second failure is reported as an incomplete rollback.
    #[cfg(feature = "mock")]
    #[tokio::test]
    async fn settings_import_rolls_back_through_the_service() {
        let service = Arc::new(crate::mock::MockService::new());
        let original = service.settings().await;
        let target = SettingsView {
            theme_seed: 0xABCDEF,
            ..original.clone()
        };

        service.fail_settings_saves(1).await;
        let err = apply_settings_transaction(service.clone(), target.clone(), original.clone())
            .await
            .expect_err("the first save is rejected");
        assert!(err.contains("previous settings were restored"), "{err}");
        assert_eq!(
            service.settings().await,
            original,
            "the compensating write restored the previous snapshot"
        );

        service.fail_settings_saves(2).await;
        let err = apply_settings_transaction(service.clone(), target, original)
            .await
            .expect_err("both saves fail");
        assert!(err.contains("ROLLBACK ALSO FAILED"), "{err}");
    }

    /// UI-E: copy/export report empty buffers and export outcomes instead of
    /// silently succeeding.
    #[cfg(feature = "mock")]
    #[tokio::test]
    async fn logs_copy_and_export_feedback() {
        let service = Arc::new(crate::mock::MockService::new());
        let mut app = App::init_async(service, Flags::default()).await;
        app.logs.clear();

        drop(app.update(Message::CopyLogs));
        assert!(matches!(
            app.export_logs_result,
            Some(Err(ref e)) if e.contains("no visible log lines")
        ));

        drop(app.update(Message::ExportLogs));
        assert!(matches!(
            app.export_logs_result,
            Some(Err(ref e)) if e.contains("no visible log lines")
        ));

        app.logs
            .push_back("WARN  carrier down: Ethernet".to_string());
        app.logs.push_back("INFO  synthetic".to_string());
        app.log_filter = LogFilter::Warning;
        let task = app.update(Message::CopyLogs);
        drop(task);
        assert!(matches!(
            app.export_logs_result,
            Some(Ok(ref message)) if message.contains("copied 1 log line")
        ));

        drop(app.update(Message::LogsExported(Ok(Some("C:/tmp/logs.txt".into())))));
        assert!(matches!(
            app.export_logs_result,
            Some(Ok(ref message)) if message.contains("exported to C:/tmp/logs.txt")
        ));
        assert!(!app.logs_export_busy);
    }

    #[cfg(feature = "mock")]
    #[tokio::test]
    async fn adapter_groups_sort_by_name_ip_status() {
        let service = Arc::new(crate::mock::MockService::new());
        let mut app = App::init_async(service, Flags::default()).await;

        app.adapters = vec![
            AdapterRow {
                view: mt_service::AdapterView {
                    id: "c".to_string(),
                    name: "Zebra".to_string(),
                    description: "d".to_string(),
                    ipv4: vec!["10.0.0.1".to_string()],
                    up: false,
                    selected: false,
                    ..mt_service::AdapterView::default()
                },
                selected: false,
                expanded: false,
            },
            AdapterRow {
                view: mt_service::AdapterView {
                    id: "a".to_string(),
                    name: "Alpha".to_string(),
                    description: "d".to_string(),
                    ipv4: vec!["1.2.3.4".to_string()],
                    up: true,
                    selected: false,
                    ..mt_service::AdapterView::default()
                },
                selected: false,
                expanded: false,
            },
            AdapterRow {
                view: mt_service::AdapterView {
                    id: "b".to_string(),
                    name: "Beta".to_string(),
                    description: "d".to_string(),
                    ipv4: vec!["192.168.1.1".to_string()],
                    up: false,
                    selected: false,
                    ..mt_service::AdapterView::default()
                },
                selected: false,
                expanded: false,
            },
        ];

        app.settings.selected_first = false;
        // Sort by name ascending.
        app.adapter_sort_criteria = mt_service::AdapterSortCriteria::Name;
        app.adapter_sort_direction = mt_service::SortDirection::Ascending;
        let groups = app.adapter_groups();
        let names: Vec<&str> = groups[0].1.iter().map(|r| r.view.name.as_str()).collect();
        assert_eq!(names, vec!["Alpha", "Beta", "Zebra"]);

        // Sort by name descending.
        app.adapter_sort_direction = mt_service::SortDirection::Descending;
        let groups = app.adapter_groups();
        let names: Vec<&str> = groups[0].1.iter().map(|r| r.view.name.as_str()).collect();
        assert_eq!(names, vec!["Zebra", "Beta", "Alpha"]);

        // Sort by IP ascending.
        app.adapter_sort_criteria = mt_service::AdapterSortCriteria::Ip;
        app.adapter_sort_direction = mt_service::SortDirection::Ascending;
        let groups = app.adapter_groups();
        let names: Vec<&str> = groups[0].1.iter().map(|r| r.view.name.as_str()).collect();
        assert_eq!(names, vec!["Alpha", "Zebra", "Beta"]); // 1.2.3.4 < 10.0.0.1 < 192.168.1.1

        // Sort by status ascending (UP first).
        app.adapter_sort_criteria = mt_service::AdapterSortCriteria::Status;
        app.adapter_sort_direction = mt_service::SortDirection::Ascending;
        let groups = app.adapter_groups();
        let names: Vec<&str> = groups[0].1.iter().map(|r| r.view.name.as_str()).collect();
        assert_eq!(names, vec!["Alpha", "Beta", "Zebra"]); // Alpha UP; down ties by name
    }

    #[cfg(feature = "mock")]
    #[tokio::test]
    async fn adapter_groups_by_type_and_wired_wireless() {
        let service = Arc::new(crate::mock::MockService::new());
        let mut app = App::init_async(service, Flags::default()).await;

        app.adapters = vec![
            AdapterRow {
                view: mt_service::AdapterView {
                    id: "wifi".to_string(),
                    name: "Wi-Fi".to_string(),
                    description: "wireless".to_string(),
                    ipv4: vec![],
                    up: true,
                    selected: false,
                    ..mt_service::AdapterView::default()
                },
                selected: false,
                expanded: false,
            },
            AdapterRow {
                view: mt_service::AdapterView {
                    id: "eth".to_string(),
                    name: "Ethernet".to_string(),
                    description: "wired".to_string(),
                    ipv4: vec![],
                    up: true,
                    selected: false,
                    ..mt_service::AdapterView::default()
                },
                selected: false,
                expanded: false,
            },
            AdapterRow {
                view: mt_service::AdapterView {
                    id: "bt".to_string(),
                    name: "Bluetooth".to_string(),
                    description: "pan".to_string(),
                    ipv4: vec![],
                    up: false,
                    selected: false,
                    ..mt_service::AdapterView::default()
                },
                selected: false,
                expanded: false,
            },
        ];

        // Group by adapter type.
        app.settings.selected_first = false;
        app.adapter_group_mode = mt_service::AdapterGroupMode::AdapterType;
        let groups = app.adapter_groups();
        let labels: Vec<&str> = groups.iter().map(|(l, _)| l.as_str()).collect();
        assert_eq!(labels, vec!["Ethernet", "Wi-Fi", "Bluetooth"]);

        // Group by wired/wireless.
        app.adapter_group_mode = mt_service::AdapterGroupMode::WiredWireless;
        let groups = app.adapter_groups();
        let labels: Vec<&str> = groups.iter().map(|(l, _)| l.as_str()).collect();
        assert_eq!(labels, vec!["Wired", "Wireless"]);
    }
    /// UI-25: Escape dismisses exactly ONE overlay per press, topmost first,
    /// so stacked layers can be backed out one keypress at a time.
    #[cfg(feature = "mock")]
    #[test]
    fn escape_dismisses_one_overlay_per_press() {
        let service = Arc::new(crate::mock::MockService::new());
        let mut app = App::new(service, Flags::default());

        // Nothing open: a no-op that must not panic.
        drop(app.update(Message::Escape));

        // The window menu sits above an armed destructive reset.
        app.title_menu = Some(iced::Point::new(10.0, 44.0));
        app.reset_armed = true;
        drop(app.update(Message::Escape));
        assert!(app.title_menu.is_none(), "topmost overlay closed");
        assert!(app.reset_armed, "only one layer per press");

        // The next press reaches the reset arming.
        drop(app.update(Message::Escape));
        assert!(!app.reset_armed, "two-click reset disarmed");
    }

    /// UI-25: Escape cancels the Edit dialog (same as EditCancel) and the
    /// settings-import preview, leaving persisted settings untouched.
    #[cfg(feature = "mock")]
    #[tokio::test]
    async fn escape_cancels_edit_and_import_preview() {
        let service = Arc::new(crate::mock::MockService::new());
        let mut app = App::init_async(service, Flags::default()).await;
        let id = app.profiles[0].id.clone();

        drop(app.update(Message::EditServer(id.clone())));
        let details = app.service.profile_details(&id).await.expect("details");
        drop(app.update(Message::EditLoaded(id, Ok(details))));
        assert!(app.edit.is_some(), "dialog open");
        drop(app.update(Message::Escape));
        assert!(app.edit.is_none(), "Escape closes the Edit dialog");

        let original = app.settings.clone();
        let target = SettingsView {
            theme_seed: 0xABCDEF,
            ..SettingsView::default()
        };
        let json = settings_io::export_json(&target, "0.17.0", 1).expect("export");
        let preview = settings_io::parse_preview(&json, "portable.json", &original).expect("parse");
        drop(app.update(Message::SettingsImported(Ok(Some(preview)))));
        assert!(app.settings_import_preview.is_some());
        drop(app.update(Message::Escape));
        assert!(app.settings_import_preview.is_none(), "preview dismissed");
        assert_eq!(app.settings, original, "nothing was applied");
    }

    /// Execution 21 acceptance (audit High): while an apply is in flight the
    /// preview is the retry surface, so Escape must leave it (and the busy
    /// flag) alone; the failure path still finds it for a retry.
    #[cfg(feature = "mock")]
    #[tokio::test]
    async fn escape_keeps_import_preview_while_apply_in_flight() {
        let service = Arc::new(crate::mock::MockService::new());
        let mut app = App::init_async(service, Flags::default()).await;
        let original = app.settings.clone();
        let target = SettingsView {
            theme_seed: 0x123456,
            ..SettingsView::default()
        };
        let json = settings_io::export_json(&target, "portable.json", 1).expect("export");
        let preview = settings_io::parse_preview(&json, "portable.json", &original).expect("parse");
        drop(app.update(Message::SettingsImported(Ok(Some(preview)))));
        drop(app.update(Message::SettingsImportConfirmed));
        assert!(app.settings_import_busy, "apply in flight");

        drop(app.update(Message::Escape));
        assert!(
            app.settings_import_preview.is_some(),
            "in-flight preview kept for the retry path"
        );
        assert!(app.settings_import_busy, "busy flag untouched");
        assert_eq!(app.settings, original, "nothing applied yet");
    }

    /// Execution 21 acceptance (audit Low): Escape does not discard an Edit
    /// draft whose save is already in flight; EditSaved still has a dialog.
    #[cfg(feature = "mock")]
    #[tokio::test]
    async fn escape_keeps_edit_dialog_while_saving() {
        let service = Arc::new(crate::mock::MockService::new());
        let mut app = App::init_async(service, Flags::default()).await;
        let id = app.profiles[0].id.clone();

        drop(app.update(Message::EditServer(id.clone())));
        let details = app.service.profile_details(&id).await.expect("details");
        drop(app.update(Message::EditLoaded(id, Ok(details))));
        drop(app.update(Message::EditSave));
        assert!(
            app.edit.as_ref().is_some_and(|d| d.saving),
            "save in flight"
        );

        drop(app.update(Message::Escape));
        assert!(app.edit.is_some(), "saving draft stays open");
    }
}
