//! mt-service — the UI service contract.
//!
//! Written by the orchestrator (complete, no expert fills this in): the
//! types and trait the GUI (mt-app) codes against. The root crate provides
//! `RealService` (ProfileStore + mt-net::ProxyServer + mt-engine +
//! mt-platform + legacy sysproxy); mt-app ships a `MockService` for
//! standalone development. All payloads are UI-shaped (Strings, millis) —
//! this crate depends on no other mt-* crate by design.
//!
//! S7 (adapter bonding): [`AdapterView`] + the `adapters` /
//! `set_bonded_adapters` trait methods + `SettingsView::bonded_adapters`.
//! `bonded_adapters` holds adapter IDS (not display names): on Windows the
//! stable adapter GUID, on dev hosts the interface name. Empty = no
//! pinning (one link, the OS routing table decides — v0.3 behavior).

use serde::{Deserialize, Serialize};
use tokio::sync::broadcast;

/// Connection lifecycle state (mirrors the root supervisor's State).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ServiceState {
    Disconnected,
    Connecting,
    Connected,
    Failed,
}

/// Point-in-time status for the Status screen.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StatusSnapshot {
    #[serde(default)]
    pub sequence: u64,
    pub state: ServiceState,
    pub active_profile: Option<String>,
    pub up_since: Option<String>,
    pub restarts: u32,
    pub links: Vec<LinkStatus>,
    /// E72: negotiated tunnel-compression telemetry (client-bond-local
    /// counters; `Off` in per-connection mode — compression is a
    /// stream-bonding-layer feature, default OFF everywhere).
    #[serde(default)]
    pub compression: CompressionStatus,
    #[serde(default)]
    pub recovery: RecoveryStatus,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RecoveryPhase {
    #[default]
    Idle,
    Waiting,
    Retrying,
    Exhausted,
    InvalidConfiguration,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct RecoveryStatus {
    pub generation: u64,
    pub phase: RecoveryPhase,
    pub attempts: u64,
    /// None means unlimited.
    pub limit: Option<u16>,
    pub retry_in_seconds: Option<u64>,
    pub last_failure: Option<String>,
    pub system_proxy_blocked: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AutoReconnectSettings {
    pub enabled: bool,
    pub max_attempts: u16,
    pub unlimited: bool,
    pub interval_seconds: u16,
}

impl Default for AutoReconnectSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            max_attempts: 10,
            unlimited: false,
            interval_seconds: 15,
        }
    }
}

impl AutoReconnectSettings {
    pub fn validate(&self) -> Result<(), &'static str> {
        if !(1..=999).contains(&self.max_attempts) {
            return Err("Automatic reconnection attempts must be between 1 and 999");
        }
        if !(1..=3600).contains(&self.interval_seconds) {
            return Err("Automatic reconnection interval must be between 1 and 3600 seconds");
        }
        Ok(())
    }
}

fn deserialize_auto_reconnect<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<AutoReconnectSettings, D::Error> {
    let value = serde_json::Value::deserialize(deserializer)?;
    // Keep unrelated settings (especially proxy policy) if this section
    // was explicitly malformed. A zero attempt limit fails validation.
    Ok(
        serde_json::from_value(value).unwrap_or_else(|_| AutoReconnectSettings {
            enabled: false,
            max_attempts: 0,
            ..AutoReconnectSettings::default()
        }),
    )
}

#[cfg(test)]
mod auto_reconnect_tests {
    use super::*;

    #[test]
    fn legacy_and_invalid_values_are_distinct() {
        let mut value = serde_json::to_value(SettingsView::default()).unwrap();
        value["system_proxy"] = true.into();
        value.as_object_mut().unwrap().remove("auto_reconnect");
        let legacy: SettingsView = serde_json::from_value(value.clone()).unwrap();
        assert_eq!(legacy.auto_reconnect, AutoReconnectSettings::default());
        for invalid in [
            serde_json::json!({"max_attempts": 0}),
            serde_json::json!(null),
        ] {
            value["auto_reconnect"] = invalid;
            let settings: SettingsView = serde_json::from_value(value.clone()).unwrap();
            assert!(settings.auto_reconnect.validate().is_err());
            assert!(
                settings.system_proxy,
                "invalid retry settings must not reset proxy policy"
            );
        }
    }
}

/// E72: bond-level compression negotiation state as the GUI reports it.
/// `Unsupported` carries the DECLINE/legacy reason in
/// [`CompressionStatus::reason`] (1 server-disabled, 2 no common codec,
/// 3 bad ext version, 4 legacy peer echo).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CompressionState {
    /// Not requested (or per-connection mode): plain legacy framing.
    #[default]
    Off,
    /// Requested; offer in flight, no verdict yet.
    Pending,
    /// Negotiated and active on this bond.
    Active,
    /// Terminal for this bond: server declined or legacy peer.
    Unsupported,
}

/// E72: per-direction compression counters (client endpoint perspective:
/// upload = direction the client sends, download = direction it receives;
/// counted once at admission/decode-delivery — replay never recounts).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct CompressionDirectionStats {
    pub original_bytes: u64,
    pub encoded_bytes: u64,
    pub metadata_bytes: u64,
    pub blocks: u64,
    pub compressed_blocks: u64,
    pub stored_blocks: u64,
    pub bypass_too_small: u64,
    pub bypass_incompressible: u64,
    pub bypass_cpu: u64,
    pub comp_us: u64,
    pub decomp_us: u64,
}

impl CompressionDirectionStats {
    #[must_use]
    pub fn bytes_saved(&self) -> i64 {
        self.original_bytes as i64 - self.encoded_bytes as i64 - self.metadata_bytes as i64
    }
}

/// E72: compression status riding the 1 s status poll. Counters are
/// client-Endpoint-local v1 (the merge daemon has no query surface);
/// the GUI labels them honestly as such.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct CompressionStatus {
    pub state: CompressionState,
    /// Negotiated codec name ("zstd" / "lz4") when Active.
    #[serde(default)]
    pub codec: Option<String>,
    /// Negotiated ceiling level (upload direction) when Active.
    #[serde(default)]
    pub level: Option<u8>,
    /// Whether sender-local adaptation is in play (manual never adapts).
    #[serde(default)]
    pub adaptive: bool,
    /// DECLINE/legacy reason code when Unsupported (see [`CompressionState`]).
    #[serde(default)]
    pub reason: Option<u8>,
    pub upload: CompressionDirectionStats,
    pub download: CompressionDirectionStats,
}

/// E72: the manual-mode codec level for a 0–100 strength slider.
/// MIRRORS the mt-bond production ladders (zstd: 0–24→1, 25–44→3,
/// 45–64→7, 65–100→10 operating cap; lz4: 0–24→1, 25–44→2, 45–64→4,
/// 65–84→7, 85–100→9) — mt-service intentionally depends on no other
/// mt-* crate, so the GUI's pending-reconnect derivation uses this
/// mirror. Anchor-pinned by unit tests on both sides.
#[must_use]
pub fn manual_compression_level(algorithm: &str, strength: u8) -> Option<u8> {
    let s = u32::from(strength.min(100));
    match algorithm {
        "zstd" => Some(match s {
            0..=24 => 1,
            25..=44 => 3,
            45..=64 => 7,
            _ => 10,
        }),
        "lz4" => Some(match s {
            0..=24 => 1,
            25..=44 => 2,
            45..=64 => 4,
            65..=84 => 7,
            _ => 9,
        }),
        _ => None,
    }
}

/// E72 (Q2): does the persisted compression request differ from what the
/// live bond negotiated, so a reconnect is needed for it to take effect?
/// Pending/Unsupported verdicts are NOT pending-reconnect (negotiation
/// is in flight / terminally declined — the GUI reports those honestly
/// instead). Pure derivation from settings + status; the GUI gates the
/// "Reconnect now" affordance on a live connection.
#[must_use]
pub fn compression_pending_reconnect(settings: &SettingsView, status: &CompressionStatus) -> bool {
    use CompressionState::{Active, Off, Pending, Unsupported};
    if !settings.compression_enabled {
        // Requested OFF takes effect only when the bond actually stops
        // negotiating (the master toggle reconnects immediately; this
        // covers the in-flight window honestly).
        return status.state == Active;
    }
    match status.state {
        Pending | Unsupported => false,
        Off => true,
        Active => {
            let negotiated_codec = status.codec.as_deref().unwrap_or("");
            let wanted_codec = match settings.compression_algorithm.as_str() {
                "zstd" => "zstd",
                "lz4" => "lz4",
                _ => negotiated_codec, // automatic: any negotiated codec matches
            };
            if wanted_codec != negotiated_codec {
                return true;
            }
            let want_adaptive = settings.compression_mode != "manual";
            if want_adaptive != status.adaptive {
                return true;
            }
            if !want_adaptive {
                if let (Some(want), Some(got)) = (
                    manual_compression_level(wanted_codec, settings.compression_strength),
                    status.level,
                ) {
                    if want != got {
                        return true;
                    }
                }
            }
            false
        }
    }
}

/// One aggregated link's live status.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LinkStatus {
    pub name: String,
    /// S22: the local adapter this link rides — parsed from the engine
    /// link name's `"<tag> [<adapter>]"` suffix (the same grammar the
    /// GUI's per-adapter rate sampler has always matched; the dedup
    /// form `"[Ethernet #2]"` keeps the adapter name without the
    /// ordinal). None when the name carries no adapter suffix (e.g. a
    /// single unbonded link).
    #[serde(default)]
    pub adapter_name: Option<String>,
    pub ok: bool,
    pub latency_ms: Option<u32>,
    pub ewma_ms: Option<f32>,
    pub quarantined: bool,
    pub bytes_up: u64,
    pub bytes_down: u64,
    /// E91 Phase H: concise recovery explanation for a down link
    /// (adapter unavailable / address changed / engine failed …),
    /// from the engine's typed hint. `None` when healthy or unknown.
    #[serde(default)]
    pub hint: Option<String>,
}

/// S22: the adapter a link rides, from the `"<tag> [<adapter>]"` link
/// name grammar (shared by the core's status builder, the mock seeds
/// and the GUI's rate sampler).
pub fn adapter_of_link_name(link_name: &str) -> Option<String> {
    let (_, rest) = link_name.rsplit_once(" [")?;
    let bracketed = rest.strip_suffix(']')?;
    let bracketed = bracketed.trim();
    if bracketed.is_empty() {
        return None;
    }
    // The dedup ordinal ("Wi-Fi #2") belongs to the matcher, not to the
    // displayed adapter — strip " #<n>" for display.
    match bracketed.rsplit_once(" #") {
        Some((base, ordinal))
            if ordinal.chars().all(|c| c.is_ascii_digit()) && !base.is_empty() =>
        {
            Some(base.to_string())
        }
        _ => Some(bracketed.to_string()),
    }
}

// ---------------------------------------------------------------------------
// UI-E/log export: secret redaction
// ---------------------------------------------------------------------------

const SENSITIVE_LOG_KEYS: &[&str] = &[
    "credentials",
    "uuid",
    "key",
    "token",
    "secret",
    "password",
    "payload",
    "data",
    "auth",
    "frame",
    "pbk",
    "sid",
    "identity",
    "publickey",
    "public_key",
];

fn redact_uuids(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut cursor = 0;
    let mut index = 0;
    while index + 36 <= bytes.len() {
        let candidate = &bytes[index..index + 36];
        let shape = [8, 13, 18, 23];
        let uuid = candidate.iter().enumerate().all(|(offset, byte)| {
            if shape.contains(&offset) {
                *byte == b'-'
            } else {
                byte.is_ascii_hexdigit()
            }
        });
        if uuid {
            out.push_str(&text[cursor..index]);
            out.push_str("[redacted]");
            cursor = index + 36;
            index = cursor;
        } else {
            index += 1;
        }
    }
    out.push_str(&text[cursor..]);
    out
}

/// Redact the secret shapes the service/UI contract can emit: URL userinfo,
/// sensitive key/value fields (query or JSON-style), and UUIDs. Production
/// log call sites already avoid credentials; this is a second boundary for
/// user-triggered export, not a license to log secrets in the first place.
pub fn redact_log_text(input: &str) -> String {
    // Assignments are handled on the WHOLE line first: quoted and structured
    // values may contain whitespace, query delimiters and nested fields.
    let input = redact_log_assignments(input);
    let mut output = String::with_capacity(input.len());
    for token in input.split_inclusive(|c: char| c.is_whitespace() || matches!(c, '&' | '?')) {
        let mut owned = token.to_string();
        // URL userinfo: scheme://user:password@host → scheme://[redacted]@host.
        if let Some(scheme) = owned.find("://") {
            let authority = scheme + 3;
            let authority_end = owned[authority..]
                .find(['/', '?', '#'])
                .map(|offset| authority + offset)
                .unwrap_or_else(|| owned.len());
            if let Some(at) = owned[authority..authority_end].find('@') {
                owned.replace_range(authority..authority + at, "[redacted]");
            }
        }
        output.push_str(&redact_uuids(&owned));
    }
    output
}

/// Single-pass sensitive key/value redaction. Values may be bare tokens,
/// quoted strings, or balanced JSON-style objects/arrays with whitespace.
fn redact_log_assignments(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut output = String::with_capacity(input.len());
    let mut copied_through = 0;
    let mut index = 0;
    while index < bytes.len() {
        let previous_is_key_char =
            index > 0 && (bytes[index - 1].is_ascii_alphanumeric() || bytes[index - 1] == b'_');
        if previous_is_key_char || !(bytes[index].is_ascii_alphabetic() || bytes[index] == b'_') {
            index += 1;
            continue;
        }
        let Some((key_end, separator)) = SENSITIVE_LOG_KEYS.iter().find_map(|key| {
            let end = index + key.len();
            if end <= bytes.len() && input[index..end].eq_ignore_ascii_case(key) {
                let mut cursor = end;
                while cursor < bytes.len()
                    && (bytes[cursor].is_ascii_whitespace()
                        || matches!(bytes[cursor], b'"' | b'\''))
                {
                    cursor += 1;
                }
                if cursor < bytes.len() && matches!(bytes[cursor], b'=' | b':') {
                    Some((end, cursor))
                } else {
                    None
                }
            } else {
                None
            }
        }) else {
            index += 1;
            continue;
        };
        let mut value_start = separator + 1;
        while value_start < bytes.len() && bytes[value_start].is_ascii_whitespace() {
            value_start += 1;
        }
        if value_start >= bytes.len() {
            index = key_end;
            continue;
        }
        let first = bytes[value_start];
        let value_end = if first == b'"' || first == b'\'' {
            let mut cursor = value_start + 1;
            let mut escaped = false;
            while cursor < bytes.len() {
                let byte = bytes[cursor];
                if byte == first && !escaped {
                    cursor += 1;
                    break;
                }
                escaped = byte == b'\\' && !escaped;
                if byte != b'\\' {
                    escaped = false;
                }
                cursor += 1;
            }
            cursor
        } else if first == b'{' || first == b'[' {
            let open = first;
            let close = if first == b'{' { b'}' } else { b']' };
            let mut depth = 0usize;
            let mut cursor = value_start;
            let mut quote = None;
            let mut escaped = false;
            while cursor < bytes.len() {
                let byte = bytes[cursor];
                if let Some(active_quote) = quote {
                    if byte == active_quote && !escaped {
                        quote = None;
                    }
                    escaped = byte == b'\\' && !escaped;
                    if byte != b'\\' {
                        escaped = false;
                    }
                } else {
                    match byte {
                        b'"' | b'\'' => quote = Some(byte),
                        _ if byte == open => depth += 1,
                        _ if byte == close => {
                            depth = depth.saturating_sub(1);
                            if depth == 0 {
                                cursor += 1;
                                break;
                            }
                        }
                        _ => {}
                    }
                }
                cursor += 1;
            }
            cursor
        } else {
            bytes[value_start..]
                .iter()
                .position(|byte| byte.is_ascii_whitespace() || matches!(byte, b'&' | b';' | b','))
                .map(|offset| value_start + offset)
                .unwrap_or(bytes.len())
        };
        output.push_str(&input[copied_through..value_start]);
        output.push_str("[redacted]");
        copied_through = value_end;
        index = value_end;
    }
    output.push_str(&input[copied_through..]);
    output
}

// ---------------------------------------------------------------------------
// UI-A/B/C: adapter classification, sorting, grouping (Adapters screen)
// ---------------------------------------------------------------------------

// Stable interface-type values from the OS registry (Windows `IfType`,
// ipifcons.h). Kept here as plain integers so mt-service stays platform
// independent; the platform crate copies the OS value onto `AdapterView`.
pub const IF_TYPE_ETHERNET_CSMACD: u32 = 6;
pub const IF_TYPE_PPP: u32 = 23;
pub const IF_TYPE_SOFTWARE_LOOPBACK: u32 = 24;
pub const IF_TYPE_IEEE80211: u32 = 71;
pub const IF_TYPE_TUNNEL: u32 = 131;
pub const IF_TYPE_USB: u32 = 160;

/// How the GUI classifies an adapter for grouping/labeling.
///
/// Reliable OS metadata (`AdapterView::if_type`) is authoritative; the
/// name/description heuristics only fill the gaps. A USB-connected Ethernet
/// NIC therefore lands in exactly one category (Ethernet when the OS reports
/// Ethernet, USB when it reports USB) instead of being duplicated.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum AdapterType {
    Ethernet,
    Wifi,
    Usb,
    Bluetooth,
    #[default]
    Other,
}

impl AdapterType {
    /// Human label for the group header.
    pub fn label(self) -> &'static str {
        match self {
            AdapterType::Ethernet => "Ethernet",
            AdapterType::Wifi => "Wi-Fi",
            AdapterType::Usb => "USB",
            AdapterType::Bluetooth => "Bluetooth",
            AdapterType::Other => "Other",
        }
    }

    /// Canonical group order (independent of enumeration/sort order).
    pub const GROUP_ORDER: [AdapterType; 5] = [
        AdapterType::Ethernet,
        AdapterType::Wifi,
        AdapterType::Usb,
        AdapterType::Bluetooth,
        AdapterType::Other,
    ];
}

/// Wired vs wireless vs unknown — a coarser grouping axis than AdapterType.
/// USB-connected Ethernet collapses into Wired, Bluetooth into Wireless, and
/// virtual/tunnel/loopback adapters into Unknown.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum WiredWireless {
    Wired,
    Wireless,
    #[default]
    Unknown,
}

impl WiredWireless {
    pub fn label(self) -> &'static str {
        match self {
            WiredWireless::Wired => "Wired",
            WiredWireless::Wireless => "Wireless",
            WiredWireless::Unknown => "Unknown",
        }
    }

    /// Canonical group order (independent of enumeration/sort order).
    pub const GROUP_ORDER: [WiredWireless; 3] = [
        WiredWireless::Wired,
        WiredWireless::Wireless,
        WiredWireless::Unknown,
    ];
}

/// Classify an adapter using reliable OS metadata first, then name and
/// description heuristics as a fallback. Case-insensitive substring match.
///
/// Two name/description markers are checked before the generic OS type:
/// Bluetooth PAN adapters commonly report Ethernet even though they are
/// wireless, and Windows virtual/tunnel adapters report Ethernet even though
/// they must group as Other (wired/wireless = Unknown).
pub fn adapter_type(view: &AdapterView) -> AdapterType {
    let hay = format!("{} {}", view.name, view.description).to_ascii_lowercase();
    let virtual_or_tunnel = [
        "virtual",
        "hyper-v",
        "vmware",
        "virtualbox",
        "tailscale",
        "wsl",
    ]
    .iter()
    .any(|needle| hay.contains(needle))
        || hay.contains("loopback")
        || hay.contains("tunnel")
        || hay.contains("vpn");
    if hay.contains("bluetooth") {
        return AdapterType::Bluetooth;
    }
    // Virtual/tunnel/loopback NICs frequently report IF_TYPE_ETHERNET_CSMACD
    // on Windows, so the name/description marker has to win before the
    // generic OS metadata; otherwise a WSL/Hyper-V/VPN adapter would
    // masquerade as physical wired Ethernet.
    if virtual_or_tunnel {
        return AdapterType::Other;
    }
    if let Some(if_type) = view.if_type {
        match if_type {
            IF_TYPE_ETHERNET_CSMACD => return AdapterType::Ethernet,
            IF_TYPE_IEEE80211 => return AdapterType::Wifi,
            IF_TYPE_USB => return AdapterType::Usb,
            IF_TYPE_PPP | IF_TYPE_TUNNEL | IF_TYPE_SOFTWARE_LOOPBACK => {
                return AdapterType::Other;
            }
            _ => {}
        }
    }
    if hay.contains("wi-fi")
        || hay.contains("wifi")
        || hay.contains("wireless")
        || hay.contains("wlan")
        || hay.contains("802.11")
    {
        AdapterType::Wifi
    } else if hay.contains("usb") {
        AdapterType::Usb
    } else if hay.contains("ethernet")
        || hay.contains("lan")
        || hay.contains("gigabit")
        || hay.contains("10/100/1000")
        || hay.contains("10g")
        || hay.contains("2.5g")
    {
        AdapterType::Ethernet
    } else {
        AdapterType::Other
    }
}

/// Classify an adapter as wired / wireless / unknown (coarser than
/// [`adapter_type`]). USB Ethernet is wired; Bluetooth is wireless;
/// virtual/tunnel/loopback is unknown.
pub fn wired_wireless(view: &AdapterView) -> WiredWireless {
    match adapter_type(view) {
        AdapterType::Ethernet | AdapterType::Usb => WiredWireless::Wired,
        AdapterType::Wifi | AdapterType::Bluetooth => WiredWireless::Wireless,
        AdapterType::Other => WiredWireless::Unknown,
    }
}

/// Case-insensitive search over name, description and every assigned IPv4 /
/// IPv6 address. An empty query matches everything.
pub fn adapter_matches_search(view: &AdapterView, query: &str) -> bool {
    let query = query.trim();
    if query.is_empty() {
        return true;
    }
    let needle = query.to_lowercase();
    view.name.to_lowercase().contains(&needle)
        || view.description.to_lowercase().contains(&needle)
        || view
            .ipv4
            .iter()
            .chain(view.ipv6.iter())
            .any(|ip| ip.to_lowercase().contains(&needle))
}

/// The axis to sort adapters by (Adapters screen → "Sort by").
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum AdapterSortCriteria {
    #[default]
    Name,
    Ip,
    Status,
}

impl AdapterSortCriteria {
    pub fn label(self) -> &'static str {
        match self {
            AdapterSortCriteria::Name => "Name",
            AdapterSortCriteria::Ip => "IP",
            AdapterSortCriteria::Status => "Status",
        }
    }
}

/// Sort direction.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum SortDirection {
    #[default]
    Ascending,
    Descending,
}

impl SortDirection {
    pub fn label(self) -> &'static str {
        match self {
            SortDirection::Ascending => "Ascending",
            SortDirection::Descending => "Descending",
        }
    }
}

/// The grouping axis (Adapters screen → "Group by").
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum AdapterGroupMode {
    #[default]
    AllTogether,
    AdapterType,
    WiredWireless,
}

impl AdapterGroupMode {
    pub fn label(self) -> &'static str {
        match self {
            AdapterGroupMode::AllTogether => "All Adapters",
            AdapterGroupMode::AdapterType => "Type",
            AdapterGroupMode::WiredWireless => "Wired / Wireless",
        }
    }

    /// Canonical group labels in display order. Empty groups are omitted.
    pub fn labels(self) -> &'static [&'static str] {
        match self {
            AdapterGroupMode::AllTogether => &["All Adapters"],
            AdapterGroupMode::AdapterType => &["Ethernet", "Wi-Fi", "USB", "Bluetooth", "Other"],
            AdapterGroupMode::WiredWireless => &["Wired", "Wireless", "Unknown"],
        }
    }
}

/// The canonical group label for one adapter under `mode`.
pub fn adapter_group_label(view: &AdapterView, mode: AdapterGroupMode) -> &'static str {
    match mode {
        AdapterGroupMode::AllTogether => "All Adapters",
        AdapterGroupMode::AdapterType => adapter_type(view).label(),
        AdapterGroupMode::WiredWireless => wired_wireless(view).label(),
    }
}

/// The first parseable address of an adapter (IPv4 preferred, then IPv6).
/// Missing or malformed addresses return `None`.
pub fn adapter_first_ip(view: &AdapterView) -> Option<std::net::IpAddr> {
    view.ipv4
        .iter()
        .chain(view.ipv6.iter())
        .find_map(|s| parse_ip_addr(s))
}

/// Numeric IP ordering with missing/malformed addresses last in BOTH
/// directions (a missing address is not a low address).
fn ip_ordering(a: &AdapterView, b: &AdapterView, direction: SortDirection) -> std::cmp::Ordering {
    match (adapter_first_ip(a), adapter_first_ip(b)) {
        (Some(a_ip), Some(b_ip)) => {
            let ordering = a_ip.cmp(&b_ip);
            match direction {
                SortDirection::Ascending => ordering,
                SortDirection::Descending => ordering.reverse(),
            }
        }
        (Some(_), None) => std::cmp::Ordering::Less,
        (None, Some(_)) => std::cmp::Ordering::Greater,
        (None, None) => std::cmp::Ordering::Equal,
    }
}

/// Operational-status rank: UP first, UNKNOWN in the middle, reported DOWN
/// last. Unknown is deliberately not collapsed into DOWN.
fn status_rank(view: &AdapterView) -> u8 {
    if !view.status_known {
        1
    } else if view.up {
        0
    } else {
        2
    }
}

/// Deterministic fallback used whenever the primary comparison ties.
/// Ascending name/id order is preserved regardless of the requested
/// direction so a descending sort is still stable and reproducible.
fn adapter_tiebreak(a: &AdapterView, b: &AdapterView) -> std::cmp::Ordering {
    a.name
        .to_lowercase()
        .cmp(&b.name.to_lowercase())
        .then_with(|| a.id.cmp(&b.id))
}

/// Compare two adapters for the requested criteria/direction with a
/// deterministic secondary ordering.
pub fn compare_adapters(
    a: &AdapterView,
    b: &AdapterView,
    criteria: AdapterSortCriteria,
    direction: SortDirection,
) -> std::cmp::Ordering {
    let primary = match criteria {
        AdapterSortCriteria::Name => {
            let ordering = a.name.to_lowercase().cmp(&b.name.to_lowercase());
            match direction {
                SortDirection::Ascending => ordering,
                SortDirection::Descending => ordering.reverse(),
            }
        }
        AdapterSortCriteria::Ip => ip_ordering(a, b, direction),
        AdapterSortCriteria::Status => {
            let ordering = status_rank(a).cmp(&status_rank(b));
            match direction {
                SortDirection::Ascending => ordering,
                SortDirection::Descending => ordering.reverse(),
            }
        }
    };
    if primary == std::cmp::Ordering::Equal {
        adapter_tiebreak(a, b)
    } else {
        primary
    }
}

/// Sort a slice of adapter views in place.
pub fn sort_adapters(
    views: &mut [AdapterView],
    criteria: AdapterSortCriteria,
    direction: SortDirection,
) {
    views.sort_by(|a, b| compare_adapters(a, b, criteria, direction));
}

/// Group adapter views by the given mode. Groups use the canonical order
/// from [`AdapterGroupMode::labels`], empty groups are omitted, and rows
/// keep the input (already sorted) order inside each group.
pub fn group_adapters(
    views: &[AdapterView],
    mode: AdapterGroupMode,
) -> Vec<(String, Vec<AdapterView>)> {
    let mut groups: Vec<(String, Vec<AdapterView>)> = mode
        .labels()
        .iter()
        .map(|label| ((*label).to_string(), Vec::new()))
        .collect();
    for view in views {
        let label = adapter_group_label(view, mode);
        if let Some((_, rows)) = groups.iter_mut().find(|(l, _)| l == label) {
            rows.push(view.clone());
        }
    }
    groups.retain(|(_, rows)| !rows.is_empty());
    groups
}

/// Parse an IPv4/IPv6 address string; returns None when unparseable.
pub fn parse_ip_addr(s: &str) -> Option<std::net::IpAddr> {
    s.parse().ok()
}

/// Find an adapter id by its link name, matching against the enumeration.
/// Returns None when no adapter carries that name (an unbound single link,
/// or a link whose adapter suffix names a NIC that isn't enumerated).
pub fn adapter_id_for_link(adapters: &[AdapterView], link_name: &str) -> Option<String> {
    let want = adapter_of_link_name(link_name)?;
    adapters
        .iter()
        .find(|a| a.name == want || a.description == want)
        .map(|a| a.id.clone())
}

/// A profile as the GUI sees it.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProfileView {
    pub id: String,
    pub tag: String,
    pub protocol: String,
    pub endpoint: String,
    pub remark: String,
    pub active: bool,
}

/// One network adapter as the GUI's Adapters screen sees it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AdapterView {
    /// Stable id — matches entries in
    /// [`SettingsView::bonded_adapters`].
    pub id: String,
    /// Friendly display name ("Wi-Fi", "Ethernet").
    pub name: String,
    /// Hardware/driver description ("Intel(R) Wi-Fi 6 AX201").
    pub description: String,
    /// Unicast IPv4 addresses (display; the service binds the engine to
    /// the first one when the adapter is bonded).
    pub ipv4: Vec<String>,
    /// OS reports the interface operationally up.
    pub up: bool,
    /// False when the OS did not report an operational status (distinct
    /// from a reported DOWN; old/unknown snapshots default to true so a
    /// legacy `up=false` keeps meaning DOWN).
    #[serde(default = "status_known_default")]
    pub status_known: bool,
    /// Currently selected for bonding (derived from settings by the
    /// service; a pure convenience for the GUI draft state).
    pub selected: bool,
    /// Reliable OS interface type when available (Windows `IfType`;
    /// see the `IF_TYPE_*` constants). `None` falls back to heuristics.
    #[serde(default)]
    pub if_type: Option<u32>,
    /// Unicast IPv6 addresses (display/search only — the engine binds
    /// IPv4 only). Empty when the platform did not report them.
    #[serde(default)]
    pub ipv6: Vec<String>,
}

fn status_known_default() -> bool {
    true
}

impl Default for AdapterView {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: String::new(),
            description: String::new(),
            ipv4: Vec::new(),
            up: false,
            status_known: true,
            selected: false,
            if_type: None,
            ipv6: Vec::new(),
        }
    }
}

impl AdapterView {
    /// The first unicast IPv4 address, if any — what the engine binds to
    /// when this adapter is bonded.
    pub fn bind_ipv4(&self) -> Option<&str> {
        self.ipv4.first().map(|s| s.as_str())
    }

    /// True when the first IPv4 is an APIPA link-local address
    /// (169.254.0.0/16) — Windows auto-assigns this when DHCP fails.
    pub fn bind_is_apipa(&self) -> bool {
        match self.ipv4.first() {
            Some(ip) => ip.starts_with("169.254."),
            None => false,
        }
    }

    /// True when ANY IPv4 on this adapter is APIPA (169.254.0.0/16).
    pub fn has_apipa(&self) -> bool {
        self.ipv4.iter().any(|ip| ip.starts_with("169.254."))
    }
}

/// One inclusive TCP port range reserved by the operating system.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct TcpPortRange {
    pub start: u16,
    pub end: u16,
}

impl TcpPortRange {
    /// Whether `port` falls inside this inclusive range.
    pub fn contains(self, port: u16) -> bool {
        (self.start..=self.end).contains(&port)
    }
}

/// A routing rule as the GUI sees it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuleView {
    pub kind: String,
    pub value: String,
    pub action: String,
}

/// App settings as the GUI sees them.
///
/// S9 advanced fields carry `#[serde(default)]` so settings.json written
/// by v0.3/v0.4 loads unchanged; the RealService mirrors the legacy
/// top-level `socksPort`/`httpPort`/`probeTarget` into the view on load
/// (top-level wins — it is what v0.4 actually used at runtime).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SettingsView {
    pub theme_seed: u32,
    pub dark_mode: bool,
    /// S18: how the app resolves light vs dark — "system" | "light" |
    /// "dark". Absent in files written by v0.11 and older → the legacy
    /// [`SettingsView::dark_mode`] bool decides (true → Dark, false →
    /// Light); see [`SettingsView::theme_mode`]. `dark_mode` itself stays
    /// serialized (the GUI keeps it at the EFFECTIVE state on every save)
    /// so a v0.11-or-older binary still reads future files.
    #[serde(default)]
    pub theme_mode: String,
    pub system_proxy: bool,
    #[serde(default, deserialize_with = "deserialize_auto_reconnect")]
    pub auto_reconnect: AutoReconnectSettings,
    pub merge_policy: String,
    pub autostart: bool,
    /// Adapter ids to bond the tunnel across (S7). `#[serde(default)]` so
    /// settings.json written by v0.3 loads unchanged (empty = one link,
    /// no adapter pinning).
    #[serde(default)]
    pub bonded_adapters: Vec<String>,
    /// S9: how the bonded adapters carry traffic — "per-connection"
    /// (S8: whole TCP connections spread across links) or "stream"
    /// (bytes of every connection split across carriers, merged by the
    /// mt-merge-server daemon on the tunnel server; falls back to
    /// per-connection when the daemon is unreachable).
    #[serde(default = "default_bond_mode")]
    pub bond_mode: String,
    /// S9: the merge-daemon port ON THE SERVER (stream mode).
    #[serde(default = "default_merge_port")]
    pub merge_port: u16,
    /// S9 (v2rayN parity): local SOCKS5 listener port.
    #[serde(default = "default_socks_port")]
    pub socks_port: u16,
    /// S9 (v2rayN parity): local HTTP proxy listener port.
    #[serde(default = "default_http_port")]
    pub http_port: u16,
    /// S9 (v2rayN parity): bind listeners on 0.0.0.0 instead of loopback
    /// (exposes the proxy to the LAN — opt-in, off by default).
    #[serde(default)]
    pub allow_lan: bool,
    /// S9: engine/core log level — "error" | "warning" | "info" | "debug".
    #[serde(default = "default_log_level")]
    pub log_level: String,
    /// S9 (v2rayN parity): latency-test target, "host:port".
    #[serde(default = "default_probe_target")]
    pub probe_target: String,
    /// S9: exit-IP probe URL (plain HTTP inside the tunnel, D18).
    #[serde(default = "default_exit_probe_url")]
    pub exit_probe_url: String,
    /// S15: closing the window keeps the app running in the tray
    /// (Windows; elsewhere the window minimizes instead). Absent in
    /// older files → false, i.e. close really closes (D8 version-free
    /// migration by serde default, D20 precedent).
    #[serde(default)]
    pub close_to_tray: bool,
    /// S16: keep the window above all normal windows (titlebar
    /// right-click menu + Settings → Window & tray). Absent in older
    /// files → false (same D8 version-free migration).
    #[serde(default)]
    pub always_on_top: bool,
    /// S19: fail-closed on spontaneous tunnel death — when the tunnel
    /// dies on its own while the app owns the system proxy, the proxy is
    /// repointed at a dead local port (traffic FAILS) instead of being
    /// restored (traffic would silently go direct). A manual disconnect
    /// always restores. Absent in files written by v0.12 and older →
    /// false (D8 version-free migration by serde default).
    #[serde(default)]
    pub kill_switch: bool,
    /// S19: diagnostics mode — while on, the service writes one
    /// self-contained log file (connection lifecycle, engine output,
    /// link health; credentials redacted) the user can paste into a
    /// support chat. Absent → false (D8).
    #[serde(default)]
    pub diagnostics: bool,
    /// S19: speed-test download URL (Status screen). Plain `http://` by
    /// design — the client→server leg rides the REALITY tunnel, so the
    /// payload needs no TLS of its own (D18's zero-TLS rule).
    #[serde(default = "default_speed_test_url")]
    pub speed_test_url: String,
    /// S22: speed-test UPLOAD URL (the "Test upload speed" button that
    /// appears after the download test concludes). Plain `http://` by
    /// design — same zero-TLS rule as `speed_test_url` (the payload
    /// rides the REALITY tunnel). Absent in older files → the stock
    /// Cloudflare `__up` endpoint (D8 version-free migration by serde
    /// default).
    #[serde(default = "default_speed_test_upload_url")]
    pub speed_test_upload_url: String,
    /// S21 (feature o): fair-share bandwidth scheduler ("QoS") — when ON,
    /// the proxy groups flows by TARGET and, under contention (≥2 groups
    /// racing for an aggregate above the floor), caps each group at its
    /// `aggregate / groups` share, so no single application/site can
    /// dominate all the bandwidth. Flips live (no reconnect). Absent in
    /// older files → false (D8 version-free migration by serde default).
    #[serde(default)]
    pub qos_fair: bool,
    /// Presentation only. Bonding order lives in bonded_adapters.
    #[serde(default = "selected_first_default")]
    pub selected_first: bool,
    /// S23: the remembered main-window WIDTH (restored at startup; saved
    /// debounced after a resize — see the app's Resized handler). Absent
    /// in older files → the stock 1080 (D8 version-free migration by
    /// serde default; the GUI clamps to the window's 880 minimum).
    #[serde(default = "default_window_w")]
    pub window_w: u32,
    /// S23: the remembered main-window HEIGHT. Absent in older files →
    /// the stock 720 (same rules as [`SettingsView::window_w`]; clamped
    /// to the 580 minimum).
    #[serde(default = "default_window_h")]
    pub window_h: u32,
    /// E69: engine log rotation threshold in bytes (per engine log file;
    /// rotated backups are `<stem>.log.1`, `<stem>.log.2`, …). `0`
    /// selects the mt-engine default (10 MiB). Absent in files written
    /// before E69 → the default (D8 version-free migration).
    #[serde(default = "default_engine_log_max_bytes")]
    pub engine_log_max_bytes: u64,
    /// E69: number of rotated engine-log backups retained per engine, in
    /// addition to the active log (clamped to 16 by mt-engine). Absent →
    /// the default (3).
    #[serde(default = "default_engine_log_retained")]
    pub engine_log_retained: u32,
    /// E69: max concurrent connections PER local listener (SOCKS and
    /// HTTP each). `0` = unlimited (the historical behavior). Absent →
    /// 0 (D8 version-free migration).
    #[serde(default)]
    pub listener_max_conns: u32,
    /// E72 (D42/D43): negotiated stream-bonding compression master
    /// switch. Default OFF — an absent key (pre-E72 file) parses OFF
    /// (D8 version-free migration). Compression additionally REQUIRES
    /// the server operator's permission (daemon `--compression`); the
    /// client toggle alone never compresses.
    #[serde(default)]
    pub compression_enabled: bool,
    /// E72: "automatic" (sender-local adaptive levels) or "manual"
    /// (fixed slider-mapped level). Absent → "automatic".
    #[serde(default = "default_compression_mode")]
    pub compression_mode: String,
    /// E72: "automatic" (prefer Zstandard), "zstd", or "lz4". Production
    /// v1 approves only Zstandard + LZ4 Frame. Absent → "automatic".
    #[serde(default = "default_compression_algorithm")]
    pub compression_algorithm: String,
    /// E72: normalized 0–100 strength slider (mapped to codec levels at
    /// connect; the top band never selects a codec maximum). Absent → 50;
    /// values above 100 are rejected at save/import validation.
    #[serde(default = "default_compression_strength")]
    pub compression_strength: u8,
    /// E75: Web Access Companion (Settings → Advanced). Additive with
    /// serde defaults, so settings.json written before E75 loads unchanged
    /// with the companion master toggle OFF (D8 version-free migration).
    /// Preferences are preserved while the toggle is OFF.
    #[serde(default)]
    pub web_companion: WebCompanionSettings,
}

/// E75: Web Access Companion settings. The master toggle (`enabled`,
/// default OFF) controls a real functional operation — the local companion
/// endpoint refuses all web-companion requests while OFF. The MCP gateway
/// on the server is independent of these client settings.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WebCompanionSettings {
    /// Master toggle, default OFF.
    #[serde(default)]
    pub enabled: bool,
    /// "auto" (benchmark-ranked ladder) or "manual" (single backend).
    #[serde(default = "default_companion_mode")]
    pub mode: String,
    /// "auto" or one of the nine evaluated backend ids
    /// (flaresolverr, trawl, byparr, solverr, scrapling, crawl4ai, firecrawl,
    /// browserless, fastcrw).
    #[serde(default = "default_companion_backend")]
    pub backend: String,
    /// Allow the ranked fallback ladder after the selected backend
    /// (manual mode only; auto always uses the ladder).
    #[serde(default = "default_companion_fallback")]
    pub allow_fallback: bool,
}

fn default_companion_mode() -> String {
    "auto".to_string()
}
fn default_companion_backend() -> String {
    "auto".to_string()
}
fn default_companion_fallback() -> bool {
    true
}

impl Default for WebCompanionSettings {
    fn default() -> Self {
        WebCompanionSettings {
            enabled: false,
            mode: default_companion_mode(),
            backend: default_companion_backend(),
            allow_fallback: default_companion_fallback(),
        }
    }
}

/// E75: selectable companion modes.
pub const WEB_COMPANION_MODES: [&str; 2] = ["auto", "manual"];
/// E75: selectable backends — "auto" plus the nine evaluated candidates in
/// catalog order. Kept in sync with `mt_retrieval::types::BackendId::ALL`
/// (asserted by a test in the mt-retrieval crate).
pub const WEB_COMPANION_BACKENDS: [&str; 10] = [
    "auto",
    "flaresolverr",
    "trawl",
    "byparr",
    "solverr",
    "scrapling",
    "crawl4ai",
    "firecrawl",
    "browserless",
    "fastcrw",
];

impl WebCompanionSettings {
    /// E116: validate the persisted Web Access Companion block before the
    /// local companion endpoint trusts it. Unknown modes/backends fail
    /// closed at the companion boundary (the settings file itself stays
    /// loadable so a corrupt block cannot reset unrelated proxy policy).
    pub fn validate(&self) -> Result<(), &'static str> {
        if !WEB_COMPANION_MODES.contains(&self.mode.as_str()) {
            return Err("web_companion.mode must be 'auto' or 'manual'");
        }
        if !WEB_COMPANION_BACKENDS.contains(&self.backend.as_str()) {
            return Err("web_companion.backend is not a known companion backend");
        }
        Ok(())
    }
}

/// E75: runtime status of the web companion as shown in Settings →
/// Advanced → Web Access Companion. Written by the companion endpoint
/// process; the GUI reads it read-only.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CompanionStatus {
    /// Companion endpoint reachable and master toggle ON.
    #[serde(default)]
    pub active: bool,
    #[serde(default)]
    pub requested_backend: String,
    #[serde(default)]
    pub effective_backend: String,
    #[serde(default)]
    pub last_fallback_reason: Option<String>,
    #[serde(default)]
    pub healthy_backends: u32,
    #[serde(default)]
    pub total_backends: u32,
    /// ISO-8601 timestamp of the last refresh.
    #[serde(default)]
    pub updated_at: String,
}

impl Default for CompanionStatus {
    fn default() -> Self {
        CompanionStatus {
            active: false,
            requested_backend: "auto".to_string(),
            effective_backend: String::new(),
            last_fallback_reason: None,
            healthy_backends: 0,
            total_backends: 0,
            updated_at: String::new(),
        }
    }
}

/// S18: how the app resolves light vs dark appearance. Serialized as
/// the lowercase string in [`SettingsView::theme_mode`] (the existing
/// merge_policy String convention; the GUI owns the parse).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ThemeMode {
    /// Follow the OS preference (re-polled while the app runs).
    System,
    /// Always light.
    Light,
    /// Always dark.
    Dark,
}

impl ThemeMode {
    /// The serialized form (also the pick_list value).
    pub fn as_str(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::Light => "light",
            Self::Dark => "dark",
        }
    }

    /// Parse a stored `theme_mode` string. Unknown/absent values fall
    /// back to the LEGACY `dark_mode` bool (files written by v0.11 and
    /// older carry no `theme_mode` key).
    pub fn parse(s: &str, legacy_dark_mode: bool) -> Self {
        match s {
            "system" => Self::System,
            "light" => Self::Light,
            "dark" => Self::Dark,
            // Absent (serde default "") or garbage: keep what the legacy
            // bool said so an upgrade never flips the user's theme.
            _ if legacy_dark_mode => Self::Dark,
            _ => Self::Light,
        }
    }

    /// The effective dark flag given the OS preference (`System` mode).
    #[must_use]
    pub fn resolves_dark(self, system_prefers_dark: bool) -> bool {
        match self {
            Self::System => system_prefers_dark,
            Self::Light => false,
            Self::Dark => true,
        }
    }
}

impl SettingsView {
    /// S18: the parsed appearance mode (legacy `dark_mode` decides when
    /// the stored string is absent/invalid).
    pub fn theme_mode(&self) -> ThemeMode {
        ThemeMode::parse(&self.theme_mode, self.dark_mode)
    }

    /// S18: the dark flag the GUI should apply right now.
    #[must_use]
    pub fn effective_dark(&self, system_prefers_dark: bool) -> bool {
        self.theme_mode().resolves_dark(system_prefers_dark)
    }

    /// S23: is the remembered window size the stock 1080×720? (Loads
    /// skip the resize task when nothing was ever customized.)
    #[must_use]
    pub fn window_size_is_default(&self) -> bool {
        self.window_w == default_window_w() && self.window_h == default_window_h()
    }
}

fn default_bond_mode() -> String {
    "per-connection".to_string()
}
fn default_merge_port() -> u16 {
    7443
}
fn default_socks_port() -> u16 {
    10808
}
fn default_http_port() -> u16 {
    10809
}
fn default_log_level() -> String {
    "warning".to_string()
}
fn default_probe_target() -> String {
    "connectivitycheck.gstatic.com:80".to_string()
}
fn default_exit_probe_url() -> String {
    "http://ip-api.com/json".to_string()
}
fn default_speed_test_url() -> String {
    "http://speed.cloudflare.com/__down?bytes=25000000".to_string()
}
fn default_speed_test_upload_url() -> String {
    "http://speed.cloudflare.com/__up".to_string()
}
fn selected_first_default() -> bool {
    true
}

fn default_window_w() -> u32 {
    1080
}
fn default_window_h() -> u32 {
    720
}
fn default_engine_log_max_bytes() -> u64 {
    // E69: mirrors mt_engine::DEFAULT_LOG_MAX_BYTES (10 MiB).
    10 * 1024 * 1024
}
fn default_engine_log_retained() -> u32 {
    3
}
fn default_compression_mode() -> String {
    "automatic".to_string()
}
fn default_compression_algorithm() -> String {
    "automatic".to_string()
}
fn default_compression_strength() -> u8 {
    50
}

impl Default for SettingsView {
    /// S23: the STOCK settings — the single source of truth the
    /// "Reset all settings to defaults" button restores, and what a
    /// fresh settings.json carries. Every optional field must equal its
    /// serde default (a file written with the optional keys ABSENT
    /// parses to exactly this view — asserted by
    /// `settings_defaults_match_serde_defaults`).
    fn default() -> Self {
        Self {
            // Material baseline primary #6750A4 (the S9 stock seed).
            theme_seed: 0x6750A4,
            dark_mode: false,
            // S18: fresh installs follow the OS appearance.
            theme_mode: "system".to_string(),
            system_proxy: false,
            auto_reconnect: AutoReconnectSettings::default(),
            // D23: "balanced" is the v0.7.0+ stock policy.
            merge_policy: "balanced".to_string(),
            autostart: false,
            bonded_adapters: Vec::new(),
            bond_mode: default_bond_mode(),
            merge_port: default_merge_port(),
            socks_port: default_socks_port(),
            http_port: default_http_port(),
            allow_lan: false,
            log_level: default_log_level(),
            probe_target: default_probe_target(),
            exit_probe_url: default_exit_probe_url(),
            close_to_tray: false,
            always_on_top: false,
            kill_switch: false,
            diagnostics: false,
            speed_test_url: default_speed_test_url(),
            speed_test_upload_url: default_speed_test_upload_url(),
            qos_fair: false,
            selected_first: true,
            window_w: default_window_w(),
            window_h: default_window_h(),
            engine_log_max_bytes: default_engine_log_max_bytes(),
            engine_log_retained: default_engine_log_retained(),
            listener_max_conns: 0,
            compression_enabled: false,
            compression_mode: default_compression_mode(),
            compression_algorithm: default_compression_algorithm(),
            compression_strength: default_compression_strength(),
            web_companion: WebCompanionSettings::default(),
        }
    }
}

pub mod activity;
/// Live events pushed to the GUI.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum ServiceEvent {
    StateChanged(ServiceState),
    LinkUpdated(LinkStatus),
    Throughput { up_bps: u64, down_bps: u64 },
    Latency { profile_id: String, ms: Option<u32> },
    LogLine(String),
}

/// The service the GUI talks to. Implementations: root crate's
/// `RealService`, mt-app's `MockService`.
#[async_trait::async_trait]
pub trait MtService: Send + Sync {
    fn activity(&self, _version: u64) -> Option<activity::Snapshot> {
        None
    }
    fn clear_activity(&self) {}
    async fn status(&self) -> StatusSnapshot;
    async fn connect(&self);
    async fn disconnect(&self);
    /// E72: restart the live session so persisted settings that do NOT
    /// auto-reconnect take effect (compression request changes, Q2 =
    /// defer), or rebuild a failed session in place.
    async fn reconnect(&self) -> Result<(), String>;
    async fn retry_now(&self, _generation: u64) {}
    async fn cancel_recovery(&self, _generation: u64) {}

    async fn profiles(&self) -> Vec<ProfileView>;
    /// Parse + store a share link; errors are user-facing Strings that
    /// never contain credential values.
    async fn import_link(&self, link: &str) -> Result<ProfileView, String>;
    async fn remove_profile(&self, id: &str) -> Result<(), String>;
    async fn set_active_profile(&self, id: &str) -> Result<(), String>;
    /// Select the profile and rebuild a live tunnel (Status picker).
    async fn switch_profile(&self, id: &str) -> Result<(), String> {
        self.set_active_profile(id).await?;
        if self.status().await.state == ServiceState::Connected {
            self.reconnect().await?;
        }
        Ok(())
    }
    async fn test_latency(&self, id: &str) -> Result<u32, String>;

    /// S19: the full editable material of one stored profile (the Edit
    /// dialog's prefill). Errors are user-facing.
    async fn profile_details(&self, id: &str) -> Result<ProfileDetails, String>;

    /// S19: apply edits to a stored profile. The id and the active
    /// selection are preserved; a live session keeps running on the old
    /// links until the next reconnect (the service logs a reminder when
    /// the edited profile is the active one).
    async fn update_profile(&self, id: &str, edit: ProfileDetails) -> Result<ProfileView, String>;

    /// S19: download a speed-test payload through the tunnel and report
    /// throughput — through the LIVE session when the target is the
    /// active profile, through a temporary probe tunnel otherwise.
    /// `None` targets the active profile.
    async fn speed_test(&self, id: Option<String>) -> Result<SpeedTestInfo, String>;

    /// S22: push a fixed-size payload UP through the tunnel and report
    /// the send rate — same profile/tunnel selection and caps as
    /// [`Self::speed_test`] (live session for the active profile, a
    /// temporary probe tunnel otherwise). `None` targets the active
    /// profile.
    async fn speed_test_upload(&self, id: Option<String>) -> Result<SpeedTestInfo, String>;

    async fn routing_rules(&self) -> Vec<RuleView>;
    async fn set_routing_rules(&self, rules: Vec<RuleView>) -> Result<(), String>;

    async fn settings(&self) -> SettingsView;
    async fn set_settings(&self, settings: SettingsView) -> Result<(), String>;

    /// Read TCP port ranges excluded by the local OS. Unsupported platforms
    /// and command failures are reported so the UI can distinguish them from
    /// a successful scan with no excluded ports. An unrecognized netsh dump
    /// is an Err too — never silently an empty list.
    async fn excluded_tcp_port_ranges(&self) -> Result<Vec<TcpPortRange>, String>;

    /// Best-effort answer to "does something already LISTEN on this loopback
    /// port right now?". A CONNECT probe — it never binds, so it cannot
    /// disturb an existing listener (MultiTunnel's own included). Inherently
    /// racy and one-sided: a port that probes free can be bound by another
    /// process a moment later, and UDP-only or non-loopback occupants are
    /// invisible — the actual listener bind stays the FINAL authority.
    /// Never errors; on any probe failure the port simply "looks free".
    async fn listener_port_occupied(&self, port: u16) -> bool;

    /// Enumerate the machine's network adapters with their current
    /// bonding selection (never errors — enumeration fails open to an
    /// empty list, like the rest of the contract's read paths).
    async fn adapters(&self) -> Vec<AdapterView>;

    /// Replace the bonded-adapter selection (ids from [`Self::adapters`]).
    /// Persists immediately; a live session is restarted so the new link
    /// set takes effect. Unknown ids are an `Err` naming the id.
    async fn set_bonded_adapters(&self, ids: Vec<String>) -> Result<(), String>;

    /// Subscribe to live events (state, links, throughput, logs).
    fn events(&self) -> broadcast::Receiver<ServiceEvent>;

    /// Probe the tunnel's EXIT identity (Status screen, D18): rides the
    /// LIVE session when one is up; S19 falls back to a temporary probe
    /// tunnel through the active profile when the app is disconnected
    /// (same exit identity, no session left behind).
    async fn exit_probe(&self) -> Result<ExitInfo, String>;

    /// S19: the diagnostics log file currently being written (Settings
    /// screen), if diagnostics mode is on. The file stays on disk after
    /// the mode is turned off.
    async fn diagnostics_path(&self) -> Option<String>;

    /// S22: the log directory — ALWAYS resolvable (not gated on
    /// diagnostics mode), so the Settings "Open log folder" button works
    /// in every state (mode off, after a restart, mock builds).
    async fn log_dir(&self) -> String;
}

/// Result of the Status-screen exit probe (D18): which IP the tunnel
/// EXITS from, as the internet sees it, plus the profile endpoint for the
/// match/mismatch verdict.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExitInfo {
    /// The measured exit IP (the echo service's "query" field).
    pub exit_ip: String,
    /// Geolocation reported for the exit IP ("" when unknown).
    pub country: String,
    pub city: String,
    /// ISP / organization of the exit IP ("" when unknown).
    pub isp: String,
    /// Autonomous-system label of the exit ("" when unknown).
    pub asn: String,
    /// The ACTIVE profile's server endpoint ("host:port") for comparison.
    pub server_endpoint: String,
    /// Human verdict: true when the exit IS the profile server (single
    /// hop); false means an extra egress hop exists (e.g. a VPN on the
    /// server VM's default route).
    pub direct_exit: bool,
    /// S19: true when the probe rode a TEMPORARY tunnel spawned for the
    /// check (the app was disconnected); false when it rode the live
    /// session. Same exit identity either way — the flag only tells the
    /// GUI which caption to show.
    #[serde(default)]
    pub via_temp_tunnel: bool,
}

/// S19: the full editable material of one server profile (Servers screen
/// → Edit dialog). `profile_details` produces the prefill; `update_profile`
/// consumes the edited copy. Carries credential fields by necessity — it
/// exists only for the one GUI edit round-trip and is never logged.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProfileDetails {
    pub id: String,
    /// Display name (derived from the link on import; freely editable).
    pub tag: String,
    /// Free-form note shown under the name ("" = hidden).
    pub remark: String,
    /// Protocol label — "vless" | "vmess" | "trojan" | "ss" (read-only:
    /// re-protocoling is a re-import, not an edit).
    pub protocol: String,
    /// Server host (domain or IP literal).
    pub address: String,
    /// Server port (decimal string — the dialog is a text field).
    pub port: String,
    /// UUID (vless/vmess) or password (trojan/ss).
    pub identity: String,
    /// Security label — "reality" | "tls" | "none" (read-only).
    pub security: String,
    /// REALITY SNI ("" for non-reality profiles).
    pub sni: String,
    /// REALITY uTLS fingerprint, e.g. "chrome" ("" for non-reality).
    pub fingerprint: String,
    /// REALITY public key ("" for non-reality).
    pub public_key: String,
    /// REALITY short ID ("" for non-reality).
    pub short_id: String,
    /// REALITY spiderX path ("" = default "/" on save).
    pub spider_x: String,
}

/// S19: one speed-test run's outcome (Status screen → Speed test card).
#[derive(Debug, Clone, PartialEq)]
pub struct SpeedTestInfo {
    /// Measured download throughput, megabits per second.
    pub mbps: f64,
    /// Megabytes actually received (1 MiB units, one decimal of
    /// precision in the GUI).
    pub mbytes: f64,
    /// Wall-clock seconds of the measured transfer (excludes tunnel
    /// setup — the clock starts once the stream is connected).
    pub seconds: f64,
    /// The profile that was measured (tag).
    pub profile_tag: String,
    /// true = measured through a temporary probe tunnel (the app was
    /// disconnected / another profile was picked); false = through the
    /// live session.
    pub via_temp_tunnel: bool,
}

// ---------------------------------------------------------------------------
// S10: exclusions import (v2rayN parity)
// ---------------------------------------------------------------------------

/// Outcome of parsing an exclusions file (Routing screen → "Import from
/// file"). Pure — file I/O is the caller's business.
#[derive(Debug, Clone, PartialEq)]
pub struct ExclusionImport {
    /// Parsed rules in file order. A plain list maps every entry to
    /// `action = "direct"` (that is what "exclude from the tunnel" means);
    /// a v2rayN routing JSON keeps each rule's own outbound
    /// (direct/freedom → "direct", proxy → "proxy", block/blackhole →
    /// "reject").
    pub rules: Vec<RuleView>,
    /// Entries that could not be mapped, each with a human reason.
    /// Never fatal: the import proceeds with everything it understood.
    pub skipped: Vec<(String, String)>,
    /// Human name of the detected format.
    pub format: &'static str,
}

impl ExclusionImport {
    /// One-line summary for the Routing screen status field.
    pub fn summary(&self) -> String {
        let mut s = format!(
            "imported {} rule{} from {}",
            self.rules.len(),
            if self.rules.len() == 1 { "" } else { "s" },
            self.format
        );
        if !self.skipped.is_empty() {
            s.push_str(&format!(
                ", skipped {} (see tooltips / logs)",
                self.skipped.len()
            ));
        }
        s
    }
}

/// Parse an exclusions file: either a plain text list (one domain / IP /
/// CIDR per line, `#`/`//`/`;` comments, every entry becomes a DIRECT
/// rule) or a v2rayN/Xray routing-rules JSON (`{"routing":{"rules":[..]}}`,
/// a bare `{"rules":[..]}`, or a bare `[..]` array — entries keep their
/// outbound tags where they map to ours).
///
/// Mapping notes (documented, honest):
/// - `example.com` (or `.example.com`) → domainSuffix — matches the domain
///   itself AND all subdomains (label-boundary semantics).
/// - `full:example.com` in JSON → domainSuffix (WIDENED to subdomains; we
///   have no exact-match matcher and widening is the safe direction for
///   an exclusion list).
/// - a bare IP → `ip/32` (v4) or `ip/128` (v6).
/// - `geosite:x`, `geoip:x`, `regexp:x` are NOT supported (no geo
///   databases in a zero-dependency build) — they are skipped with a
///   reason. `geoip:private` is unnecessary: private ranges are already
///   routed direct by the engine.
pub fn parse_exclusion_list(text: &str) -> ExclusionImport {
    let trimmed = text.trim_start();
    if trimmed.starts_with('{') || trimmed.starts_with('[') {
        parse_v2rayn_routing_json(text)
    } else {
        parse_plain_list(text)
    }
}

fn parse_plain_list(text: &str) -> ExclusionImport {
    let mut rules = Vec::new();
    let mut skipped = Vec::new();

    for raw in text.lines() {
        // Full-line AND inline comments: '#' never occurs in a domain,
        // IP or CIDR, so a plain split is unambiguous.
        let line = raw.split('#').next().unwrap_or("").trim();
        if line.is_empty() || line.starts_with("//") || line.starts_with(';') {
            continue;
        }
        match classify_entry(line) {
            Ok((kind, value)) => rules.push(RuleView {
                kind: kind.to_string(),
                value,
                action: "direct".to_string(),
            }),
            Err(reason) => skipped.push((line.to_string(), reason)),
        }
    }

    ExclusionImport {
        rules,
        skipped,
        format: "plain list",
    }
}

/// Classify one plain-list entry into a (kind, value) rule pair.
fn classify_entry(entry: &str) -> Result<(&'static str, String), String> {
    // CIDR / bare IP?
    if entry.contains('/') || entry.parse::<std::net::IpAddr>().is_ok() {
        return classify_ip(entry);
    }
    // Known unsupported prefixes (v2rayN list styles).
    let lower = entry.to_ascii_lowercase();
    for prefix in ["geosite:", "geoip:", "regexp:"] {
        if let Some(rest) = lower.strip_prefix(prefix) {
            let _ = rest;
            return Err(format!(
                "{prefix} entries need geo/regex databases — not supported in the zero-dependency build"
            ));
        }
    }
    // Domain (leading '.' = explicit suffix form).
    let domain = entry.trim_start_matches('.');
    if is_plausible_domain(domain) {
        return Ok(("domainSuffix", domain.to_ascii_lowercase()));
    }
    Err("not a domain, IP or CIDR".to_string())
}

/// Validate + normalize an IP / CIDR entry.
fn classify_ip(entry: &str) -> Result<(&'static str, String), String> {
    if let Some((ip, prefix)) = entry.split_once('/') {
        let ip: std::net::IpAddr = ip
            .parse()
            .map_err(|_| format!("'{entry}' is not a valid IP/CIDR"))?;
        let prefix: u8 = prefix
            .parse()
            .map_err(|_| format!("'{entry}' has a non-numeric prefix length"))?;
        let max = match ip {
            std::net::IpAddr::V4(_) => 32,
            std::net::IpAddr::V6(_) => 128,
        };
        if prefix > max {
            return Err(format!("'{entry}': prefix /{prefix} exceeds /{max}"));
        }
        return Ok(("ipCidr", entry.to_string()));
    }
    // Bare IP → host route.
    let ip: std::net::IpAddr = entry
        .parse()
        .map_err(|_| format!("'{entry}' is not a valid IP"))?;
    let cidr = match ip {
        std::net::IpAddr::V4(_) => format!("{ip}/32"),
        std::net::IpAddr::V6(_) => format!("{ip}/128"),
    };
    Ok(("ipCidr", cidr))
}

/// Conservative domain plausibility: non-empty, no spaces, no path/query
/// separators, at least one dot (bare TLDs like "localhost" are not
/// routing-relevant) and only ASCII host characters.
fn is_plausible_domain(s: &str) -> bool {
    !s.is_empty()
        && s.contains('.')
        && !s.contains(' ')
        && !s.contains('/')
        && !s.contains(':')
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-' || c == '_')
}

fn parse_v2rayn_routing_json(text: &str) -> ExclusionImport {
    let mut rules: Vec<RuleView> = Vec::new();
    let mut skipped: Vec<(String, String)> = Vec::new();

    let value: serde_json::Value = match serde_json::from_str(text) {
        Ok(v) => v,
        Err(e) => {
            return ExclusionImport {
                rules,
                skipped: vec![("<whole file>".to_string(), format!("invalid JSON: {e}"))],
                format: "v2rayN routing JSON",
            }
        }
    };

    // Accept {"routing":{"rules":[..]}}, {"rules":[..]} and a bare [..].
    let array = value
        .get("routing")
        .and_then(|r| r.get("rules"))
        .or_else(|| value.get("rules"))
        .and_then(|r| r.as_array())
        .cloned()
        .or_else(|| value.as_array().cloned());

    let Some(array) = array else {
        return ExclusionImport {
            rules,
            skipped: vec![(
                "<whole file>".to_string(),
                "JSON has no routing.rules array".to_string(),
            )],
            format: "v2rayN routing JSON",
        };
    };

    for rule in &array {
        // outboundTag → our action vocabulary. v2rayN stock tags:
        // direct/freedom → direct, proxy → proxy, block/blackhole → reject.
        let tag = rule
            .get("outboundTag")
            .and_then(|t| t.as_str())
            .unwrap_or("direct");
        let action = match tag.to_ascii_lowercase().as_str() {
            "direct" | "freedom" => "direct",
            "proxy" => "proxy",
            "block" | "blackhole" => "reject",
            other => {
                skipped.push((
                    rule.to_string(),
                    format!("outboundTag '{other}' has no MultiTunnel equivalent"),
                ));
                continue;
            }
        };

        let mut rule_added = false;
        // domain: [ "domain:x", "full:x", "geosite:x", "x" ]
        if let Some(domains) = rule.get("domain").and_then(|d| d.as_array()) {
            for d in domains {
                let Some(d) = d.as_str() else {
                    skipped.push((d.to_string(), "non-string domain entry".to_string()));
                    continue;
                };
                let lower = d.to_ascii_lowercase();
                let (suffix, widened) = if let Some(rest) = lower.strip_prefix("domain:") {
                    (rest, false)
                } else if let Some(rest) = lower.strip_prefix("full:") {
                    (rest, true) // widened to subdomains — documented
                } else if lower.starts_with("geosite:") || lower.starts_with("regexp:") {
                    skipped.push((
                        d.to_string(),
                        format!("'{d}': geo/regex matchers are not supported"),
                    ));
                    continue;
                } else {
                    (lower.as_str(), false)
                };
                if !is_plausible_domain(suffix) {
                    skipped.push((d.to_string(), "not a plausible domain".to_string()));
                    continue;
                }
                let _ = widened; // summary-level note only; semantics documented
                rules.push(RuleView {
                    kind: "domainSuffix".to_string(),
                    value: suffix.to_string(),
                    action: action.to_string(),
                });
                rule_added = true;
            }
        }
        // ip: [ "1.2.3.4", "10.0.0.0/8", "geoip:cn" ]
        if let Some(ips) = rule.get("ip").and_then(|i| i.as_array()) {
            for ip in ips {
                let Some(ip) = ip.as_str() else {
                    skipped.push((ip.to_string(), "non-string ip entry".to_string()));
                    continue;
                };
                if ip.to_ascii_lowercase().starts_with("geoip:") {
                    if ip.eq_ignore_ascii_case("geoip:private") {
                        // Already enforced by the engine; importing it would
                        // be redundant, not wrong — skip with the reason.
                        skipped.push((
                            ip.to_string(),
                            "geoip:private is already routed direct by the engine".to_string(),
                        ));
                    } else {
                        skipped.push((
                            ip.to_string(),
                            "geoip entries need geo databases — not supported".to_string(),
                        ));
                    }
                    continue;
                }
                match classify_ip(ip) {
                    Ok((kind, value)) => {
                        rules.push(RuleView {
                            kind: kind.to_string(),
                            value,
                            action: action.to_string(),
                        });
                        rule_added = true;
                    }
                    Err(reason) => skipped.push((ip.to_string(), reason)),
                }
            }
        }

        if !rule_added {
            skipped.push((
                rule.to_string(),
                "rule carried no mappable domain/ip entries".to_string(),
            ));
        }
    }

    ExclusionImport {
        rules,
        skipped,
        format: "v2rayN routing JSON",
    }
}

#[cfg(test)]
mod exclusion_tests {
    use super::*;

    #[test]
    fn plain_list_domains_ips_and_comments() {
        let text = "# my exclusions\n\
                    example.com\n\
                    .bank.example.org   # leading dot = suffix form\n\
                    192.168.50.7\n\
                    10.20.0.0/16\n\
                    ;; semicolon comment\n\
                    geosite:cn\n";
        let out = parse_exclusion_list(text);
        assert_eq!(out.format, "plain list");
        assert_eq!(out.rules.len(), 4);
        assert_eq!(
            out.rules[0],
            RuleView {
                kind: "domainSuffix".into(),
                value: "example.com".into(),
                action: "direct".into()
            }
        );
        assert_eq!(out.rules[1].value, "bank.example.org");
        assert_eq!(
            out.rules[2],
            RuleView {
                kind: "ipCidr".into(),
                value: "192.168.50.7/32".into(),
                action: "direct".into()
            }
        );
        assert_eq!(out.rules[3].value, "10.20.0.0/16");
        assert_eq!(out.skipped.len(), 1);
        assert!(out.skipped[0].0.contains("geosite:cn"));
    }

    #[test]
    fn plain_list_ipv6_and_garbage() {
        let out = parse_exclusion_list("fd00::1\nnot a domain!!\n2001:db8::/32\n");
        assert_eq!(out.rules.len(), 2);
        assert_eq!(out.rules[0].value, "fd00::1/128");
        assert_eq!(out.rules[1].value, "2001:db8::/32");
        assert_eq!(out.skipped.len(), 1);
        assert!(out.skipped[0].1.contains("not a domain"));
    }

    #[test]
    fn plain_list_rejects_bad_cidr_prefix() {
        let out = parse_exclusion_list("10.0.0.0/40\n");
        assert!(out.rules.is_empty());
        assert!(out.skipped[0].1.contains("exceeds /32"));
    }

    #[test]
    fn v2rayn_routing_json_full_shape() {
        let text = r#"{
            "routing": {
                "rules": [
                    { "type": "field", "domain": ["domain:example.com", "full:exact.org", "geosite:cn"], "outboundTag": "direct" },
                    { "type": "field", "ip": ["geoip:private", "geoip:cn", "192.0.2.0/24"], "outboundTag": "direct" },
                    { "type": "field", "domain": ["ads.example.net"], "outboundTag": "block" },
                    { "type": "field", "domain": ["proxy.example.net"], "outboundTag": "proxy" },
                    { "type": "field", "domain": ["weird.example.net"], "outboundTag": "my-own-tag" }
                ]
            }
        }"#;
        let out = parse_exclusion_list(text);
        assert_eq!(out.format, "v2rayN routing JSON");
        assert_eq!(out.rules.len(), 5);
        assert_eq!(out.rules[0].value, "example.com");
        assert_eq!(out.rules[1].value, "exact.org");
        assert_eq!(out.rules[2].kind, "ipCidr");
        assert_eq!(out.rules[2].value, "192.0.2.0/24");
        assert_eq!(out.rules[3].action, "reject");
        assert_eq!(out.rules[4].action, "proxy");
        // geosite:cn, geoip:private, geoip:cn, unknown outboundTag rule.
        assert_eq!(out.skipped.len(), 4);
        assert!(out.summary().contains("imported 5 rules"));
    }

    #[test]
    fn v2rayn_bare_rules_array_and_invalid_json() {
        let out = parse_exclusion_list(r#"[{"domain":["a.com"],"outboundTag":"direct"}]"#);
        assert_eq!(out.rules.len(), 1);
        assert_eq!(out.rules[0].value, "a.com");

        let bad = parse_exclusion_list("{not json");
        assert!(bad.rules.is_empty());
        assert!(bad.skipped[0].1.contains("invalid JSON"));
    }

    #[test]
    fn summary_counts() {
        let out = parse_exclusion_list("a.com\nb.net\ngoop:x\n");
        assert!(out
            .summary()
            .starts_with("imported 2 rules from plain list"));
        assert!(out.summary().contains("skipped 1"));
    }
}

#[cfg(test)]
mod close_to_tray_migration_tests {
    use super::*;

    /// S15: settings.json written by v0.7/v0.8 (no `close_to_tray` key)
    /// loads with close_to_tray = false — the serde-default migration
    /// (D8 version-free, D20 precedent), so the toggle starts honest.
    #[test]
    fn old_settings_without_close_to_tray_default_off() {
        let json = r#"{
            "theme_seed": 42,
            "dark_mode": false,
            "system_proxy": true,
            "merge_policy": "balanced",
            "autostart": false,
            "bonded_adapters": ["wifi"],
            "bond_mode": "per-connection",
            "merge_port": 7443,
            "socks_port": 10808,
            "http_port": 10809,
            "allow_lan": false,
            "log_level": "info",
            "probe_target": "connectivitycheck.gstatic.com:80",
            "exit_probe_url": "http://ip-api.com/json"
        }"#;
        let v: SettingsView = serde_json::from_str(json).expect("old settings load");
        assert!(!v.close_to_tray);
        assert_eq!(v.merge_policy, "balanced", "unrelated fields intact");
    }

    /// The round trip: a file written by S15 reads back the same value.
    #[test]
    fn close_to_tray_roundtrips() {
        let mut v = SettingsView::default_settings_for_tests();
        v.close_to_tray = true;
        let json = serde_json::to_string(&v).expect("serialize");
        assert!(json.contains("\"close_to_tray\":true"));
        let back: SettingsView = serde_json::from_str(&json).expect("reload");
        assert!(back.close_to_tray);
    }

    impl SettingsView {
        pub(crate) fn default_settings_for_tests() -> Self {
            // S23: build off the stock view, preserving this fixture's
            // historical deviations (seed 0, blank mode, info logs,
            // blank probe/exit URLs).
            SettingsView {
                theme_seed: 0,
                theme_mode: String::new(),
                log_level: "info".into(),
                probe_target: String::new(),
                exit_probe_url: String::new(),
                ..SettingsView::default()
            }
        }
    }
}

#[cfg(test)]
mod always_on_top_migration_tests {
    use super::*;

    /// S16: settings.json written by v0.9 (no `always_on_top` key) loads
    /// with always_on_top = false — the serde-default migration (D8).
    #[test]
    fn old_settings_without_always_on_top_default_off() {
        let json = r#"{
            "theme_seed": 42,
            "dark_mode": false,
            "system_proxy": true,
            "merge_policy": "balanced",
            "autostart": false,
            "close_to_tray": true,
            "log_level": "info",
            "probe_target": "connectivitycheck.gstatic.com:80",
            "exit_probe_url": "http://ip-api.com/json"
        }"#;
        let v: SettingsView = serde_json::from_str(json).expect("old settings load");
        assert!(!v.always_on_top);
        assert!(v.close_to_tray, "S15 field intact");
    }

    /// The round trip: a file written by S16 reads back the same value.
    #[test]
    fn always_on_top_roundtrips() {
        let mut v = SettingsView::default_settings_for_tests();
        v.always_on_top = true;
        let json = serde_json::to_string(&v).expect("serialize");
        assert!(json.contains("\"always_on_top\":true"));
        let back: SettingsView = serde_json::from_str(&json).expect("reload");
        assert!(back.always_on_top);
    }
}

#[cfg(test)]
mod theme_mode_migration_tests {
    use super::*;

    /// S18: settings.json written by v0.11 and older (no `theme_mode`
    /// key) loads with the mode derived from the legacy `dark_mode` bool —
    /// an upgrade never flips the user's appearance (D8 version-free
    /// migration via serde default + the legacy fallback).
    #[test]
    fn old_settings_derive_mode_from_legacy_dark_mode() {
        let base = r#"{
            "theme_seed": 42,
            "dark_mode": {},
            "system_proxy": false,
            "merge_policy": "balanced",
            "autostart": false
        }"#;
        let dark: SettingsView =
            serde_json::from_str(&base.replace("{}", "true")).expect("legacy dark loads");
        assert_eq!(dark.theme_mode(), ThemeMode::Dark);
        assert!(dark.effective_dark(false));
        let light: SettingsView =
            serde_json::from_str(&base.replace("{}", "false")).expect("legacy light loads");
        assert_eq!(light.theme_mode(), ThemeMode::Light);
        assert!(!light.effective_dark(true));
    }

    /// The three S18 modes round-trip through JSON and resolve correctly
    /// against both OS preferences.
    #[test]
    fn theme_mode_strings_roundtrip_and_resolve() {
        for (mode, sys_dark, want) in [
            (ThemeMode::System, true, true),
            (ThemeMode::System, false, false),
            (ThemeMode::Light, true, false),
            (ThemeMode::Dark, false, true),
        ] {
            let mut v = SettingsView::default_settings_for_tests();
            v.theme_mode = mode.as_str().to_string();
            let json = serde_json::to_string(&v).expect("serialize");
            assert!(json.contains(&format!("\"theme_mode\":\"{}\"", mode.as_str())));
            let back: SettingsView = serde_json::from_str(&json).expect("reload");
            assert_eq!(back.theme_mode(), mode);
            assert_eq!(back.effective_dark(sys_dark), want);
        }
    }

    /// Garbage in the stored string keeps the legacy bool's answer
    /// (never a panic, never a silent theme flip).
    #[test]
    fn invalid_theme_mode_falls_back_to_legacy_bool() {
        assert_eq!(ThemeMode::parse("neon", true), ThemeMode::Dark);
        assert_eq!(ThemeMode::parse("neon", false), ThemeMode::Light);
        assert_eq!(ThemeMode::parse("", true), ThemeMode::Dark);
    }

    /// S22: the per-link adapter grammar — the same `"<tag> [<adapter>]"`
    /// shapes the GUI's rate sampler matches, including the dedup
    /// ordinal (display keeps the adapter, drops " #<n>"); names
    /// without a suffix parse to None.
    #[test]
    fn adapter_of_link_name_parses_the_engine_grammar() {
        assert_eq!(
            adapter_of_link_name("gcp-vm [Wi-Fi]"),
            Some("Wi-Fi".to_string())
        );
        assert_eq!(
            adapter_of_link_name("gcp-vm [Ethernet #2]"),
            Some("Ethernet".to_string())
        );
        // No prefix smuggling / no suffix → None.
        assert_eq!(adapter_of_link_name("gcp-vm"), None);
        assert_eq!(adapter_of_link_name("gcp-vm ["), None);
        assert_eq!(adapter_of_link_name("gcp-vm []"), None);
        // The rate sampler's tricky cases round-trip verbatim.
        assert_eq!(
            adapter_of_link_name("gcp-vm [Wi-Fi Direct]"),
            Some("Wi-Fi Direct".to_string())
        );
        assert_eq!(
            adapter_of_link_name("gcp-vm [Ethernet 2]"),
            Some("Ethernet 2".to_string())
        );
    }
}

#[cfg(test)]
mod s19_migration_tests {
    use super::*;

    /// S19: settings.json written by v0.12 and older (no `kill_switch`,
    /// `diagnostics` or `speed_test_url` keys) loads with the safe
    /// defaults — kill switch off, diagnostics off, the stock speed-test
    /// URL (D8 version-free migration via serde defaults).
    #[test]
    fn old_settings_without_s19_keys_load_with_defaults() {
        let json = r#"{
            "theme_seed": 42,
            "dark_mode": false,
            "system_proxy": true,
            "merge_policy": "balanced",
            "autostart": false,
            "close_to_tray": true,
            "always_on_top": false,
            "log_level": "info",
            "probe_target": "connectivitycheck.gstatic.com:80",
            "exit_probe_url": "http://ip-api.com/json"
        }"#;
        let v: SettingsView = serde_json::from_str(json).expect("old settings load");
        assert!(!v.kill_switch);
        assert!(!v.diagnostics);
        assert_eq!(v.speed_test_url, default_speed_test_url());
        assert_eq!(v.speed_test_upload_url, default_speed_test_upload_url());
        assert!(v.close_to_tray, "S15 field intact");
        assert!(!v.always_on_top, "S16 field intact");
    }

    /// The S19 fields round-trip through JSON verbatim (an explicit
    /// non-default choice persists).
    #[test]
    fn s19_fields_roundtrip() {
        let mut v = SettingsView::default_settings_for_tests();
        v.kill_switch = true;
        v.diagnostics = true;
        v.speed_test_url = "http://127.0.0.1:9/down".to_string();
        v.speed_test_upload_url = "http://127.0.0.1:9/up".to_string();
        let json = serde_json::to_string(&v).expect("serialize");
        assert!(json.contains("\"kill_switch\":true"));
        assert!(json.contains("\"diagnostics\":true"));
        let back: SettingsView = serde_json::from_str(&json).expect("reload");
        assert!(back.kill_switch);
        assert!(back.diagnostics);
        assert_eq!(back.speed_test_url, "http://127.0.0.1:9/down");
        assert_eq!(back.speed_test_upload_url, "http://127.0.0.1:9/up");
    }

    /// S21 (feature o): settings.json written by v0.13 and older (no
    /// `qos_fair` key) loads with the scheduler OFF (D8 version-free
    /// migration via serde default), and an explicit choice round-trips.
    #[test]
    fn s21_qos_fair_defaults_and_roundtrip() {
        let json = r#"{
            "theme_seed": 42,
            "dark_mode": false,
            "system_proxy": true,
            "merge_policy": "balanced",
            "autostart": false,
            "log_level": "info"
        }"#;
        let v: SettingsView = serde_json::from_str(json).expect("old settings load");
        assert!(v.selected_first);
        assert!(!v.qos_fair, "absent key → scheduler off");
        let mut v = SettingsView::default_settings_for_tests();
        v.qos_fair = true;
        v.selected_first = false;
        let json = serde_json::to_string(&v).expect("serialize");
        assert!(json.contains("\"qos_fair\":true"));
        let back: SettingsView = serde_json::from_str(&json).expect("reload");
        assert!(back.qos_fair);
        assert!(!back.selected_first);
    }

    /// E69: settings.json written before E69 (no rotation/cap keys)
    /// loads with the stock caps (10 MiB, 3 backups, unlimited
    /// listeners), and explicit choices round-trip.
    #[test]
    fn e69_rotation_and_max_conns_defaults_and_roundtrip() {
        let json = r#"{
            "theme_seed": 42,
            "dark_mode": false,
            "system_proxy": true,
            "merge_policy": "balanced",
            "autostart": false,
            "log_level": "info"
        }"#;
        let v: SettingsView = serde_json::from_str(json).expect("old settings load");
        assert_eq!(v.engine_log_max_bytes, 10 * 1024 * 1024);
        assert_eq!(v.engine_log_retained, 3);
        assert_eq!(v.listener_max_conns, 0, "absent key → unlimited");
        let mut v = SettingsView::default_settings_for_tests();
        v.engine_log_max_bytes = 1024;
        v.engine_log_retained = 5;
        v.listener_max_conns = 250;
        let json = serde_json::to_string(&v).expect("serialize");
        assert!(json.contains("\"engine_log_max_bytes\":1024"));
        assert!(json.contains("\"engine_log_retained\":5"));
        assert!(json.contains("\"listener_max_conns\":250"));
        let back: SettingsView = serde_json::from_str(&json).expect("reload");
        assert_eq!(back.engine_log_max_bytes, 1024);
        assert_eq!(back.engine_log_retained, 5);
        assert_eq!(back.listener_max_conns, 250);
    }

    /// E72: pre-E72 settings files (no compression keys) load OFF/auto/50,
    /// and explicit choices round-trip. No schema bump (D8 migration).
    #[test]
    fn e72_compression_defaults_and_roundtrip() {
        let json = r#"{
            "theme_seed": 42,
            "dark_mode": false,
            "system_proxy": true,
            "merge_policy": "balanced",
            "autostart": false,
            "log_level": "info"
        }"#;
        let v: SettingsView = serde_json::from_str(json).expect("old settings load");
        assert!(!v.compression_enabled, "absent key → OFF (default)");
        assert_eq!(v.compression_mode, "automatic");
        assert_eq!(v.compression_algorithm, "automatic");
        assert_eq!(v.compression_strength, 50);
        let mut v = SettingsView::default_settings_for_tests();
        v.compression_enabled = true;
        v.compression_mode = "manual".to_string();
        v.compression_algorithm = "lz4".to_string();
        v.compression_strength = 80;
        let json = serde_json::to_string(&v).expect("serialize");
        assert!(json.contains("\"compression_enabled\":true"));
        assert!(json.contains("\"compression_algorithm\":\"lz4\""));
        assert!(json.contains("\"compression_strength\":80"));
        let back: SettingsView = serde_json::from_str(&json).expect("reload");
        assert!(back.compression_enabled);
        assert_eq!(back.compression_mode, "manual");
        assert_eq!(back.compression_algorithm, "lz4");
        assert_eq!(back.compression_strength, 80);
    }

    /// E72: pending-reconnect derivation + ladder anchors (mirrored from
    /// mt-bond; keep both sides' anchors in sync).
    #[test]
    fn e72_pending_reconnect_derivation() {
        assert_eq!(manual_compression_level("zstd", 0), Some(1));
        assert_eq!(manual_compression_level("zstd", 24), Some(1));
        assert_eq!(manual_compression_level("zstd", 25), Some(3));
        assert_eq!(manual_compression_level("zstd", 50), Some(7));
        assert_eq!(manual_compression_level("zstd", 100), Some(10));
        assert_eq!(manual_compression_level("lz4", 0), Some(1));
        assert_eq!(manual_compression_level("lz4", 30), Some(2));
        assert_eq!(manual_compression_level("lz4", 100), Some(9));
        assert_eq!(manual_compression_level("automatic", 50), None);

        let mut settings = SettingsView::default_settings_for_tests();
        let off = CompressionStatus::default();
        assert!(!compression_pending_reconnect(&settings, &off));

        settings.compression_enabled = true;
        assert!(
            compression_pending_reconnect(&settings, &off),
            "requested, bond Off"
        );
        let pending = CompressionStatus {
            state: CompressionState::Pending,
            ..Default::default()
        };
        assert!(!compression_pending_reconnect(&settings, &pending));
        let unsupported = CompressionStatus {
            state: CompressionState::Unsupported,
            reason: Some(1),
            ..Default::default()
        };
        assert!(!compression_pending_reconnect(&settings, &unsupported));

        let active_auto_zstd = CompressionStatus {
            state: CompressionState::Active,
            codec: Some("zstd".to_string()),
            level: Some(10),
            adaptive: true,
            ..Default::default()
        };
        assert!(!compression_pending_reconnect(&settings, &active_auto_zstd));
        // Algorithm pref mismatch.
        settings.compression_algorithm = "lz4".to_string();
        assert!(compression_pending_reconnect(&settings, &active_auto_zstd));
        settings.compression_algorithm = "automatic".to_string();
        // Mode mismatch (manual requested, adaptive live).
        settings.compression_mode = "manual".to_string();
        assert!(compression_pending_reconnect(&settings, &active_auto_zstd));
        // Manual level mismatch: slider 50 -> zstd 7 != negotiated 10.
        let active_manual = CompressionStatus {
            adaptive: false,
            ..active_auto_zstd.clone()
        };
        assert!(compression_pending_reconnect(&settings, &active_manual));
        settings.compression_strength = 80; // -> zstd 10 == negotiated
        assert!(!compression_pending_reconnect(&settings, &active_manual));
        // Master OFF while still active: pending until the bond drops it.
        settings.compression_enabled = false;
        assert!(compression_pending_reconnect(&settings, &active_manual));
        assert!(!compression_pending_reconnect(&settings, &off));
    }
}

/// S23: the stock-settings single source of truth (`Default for
/// SettingsView`) — the material the "Reset all settings to defaults"
/// button restores.
#[cfg(test)]
mod stock_defaults_tests {
    use super::*;

    /// A file carrying ONLY the five required v1 fields parses to the
    /// DEFAULT view — every optional field's serde default must equal
    /// the `Default` impl (the version-free D8 migration and the reset
    /// button agree by construction).
    #[test]
    fn settings_defaults_match_serde_defaults() {
        // 0x6750A4 = 6,770,852 (the Material baseline primary seed).
        // NOTE `theme_mode` is listed explicitly: an ABSENT key means the
        // legacy migration ("" → dark_mode decides), not the stock
        // "system" — fresh installs write it out, the reset restores it.
        let minimal = r#"{
            "theme_seed": 6770852,
            "dark_mode": false,
            "theme_mode": "system",
            "system_proxy": false,
            "merge_policy": "balanced",
            "autostart": false
        }"#;
        let v: SettingsView = serde_json::from_str(minimal).expect("minimal file parses");
        assert_eq!(v, SettingsView::default(), "serde defaults == Default impl");
    }

    /// Round-trip: serializing the stock view and re-parsing yields the
    /// stock view (schema stability for the reset path).
    #[test]
    fn stock_settings_roundtrip() {
        let json = serde_json::to_string(&SettingsView::default()).expect("serialize");
        let back: SettingsView = serde_json::from_str(&json).expect("parse");
        assert_eq!(back, SettingsView::default());
        // The remembered window size is stock 1080x720.
        assert_eq!((back.window_w, back.window_h), (1080, 720));
    }
}

#[cfg(test)]
mod adapter_classification_tests {
    use super::*;

    fn make_view(name: &str, desc: &str, ipv4: Vec<String>) -> AdapterView {
        AdapterView {
            id: "id".to_string(),
            name: name.to_string(),
            description: desc.to_string(),
            ipv4,
            up: true,
            status_known: true,
            selected: false,
            if_type: None,
            ipv6: Vec::new(),
        }
    }

    fn with_id(id: &str, name: &str, desc: &str) -> AdapterView {
        AdapterView {
            id: id.to_string(),
            ..make_view(name, desc, Vec::new())
        }
    }

    #[test]
    fn adapter_type_classifies_wifi() {
        assert_eq!(
            adapter_type(&make_view("Wi-Fi", "Intel Wireless", vec![])),
            AdapterType::Wifi
        );
        assert_eq!(
            adapter_type(&make_view("wlan0", "Wireless-AC", vec![])),
            AdapterType::Wifi
        );
        assert_eq!(
            adapter_type(&make_view("802.11g", "WiFi", vec![])),
            AdapterType::Wifi
        );
    }

    #[test]
    fn adapter_type_classifies_ethernet() {
        assert_eq!(
            adapter_type(&make_view("Ethernet", "Intel Gigabit", vec![])),
            AdapterType::Ethernet
        );
        assert_eq!(
            adapter_type(&make_view("LAN", "10/100/1000", vec![])),
            AdapterType::Ethernet
        );
        assert_eq!(
            adapter_type(&make_view("10G", "2.5G Ethernet", vec![])),
            AdapterType::Ethernet
        );
    }

    #[test]
    fn adapter_type_classifies_bluetooth_usb_and_other() {
        assert_eq!(
            adapter_type(&make_view("Bluetooth", "Intel Bluetooth PAN", vec![])),
            AdapterType::Bluetooth
        );
        assert_eq!(
            adapter_type(&make_view("USB Ethernet", "USB 3.0 NIC", vec![])),
            AdapterType::Usb
        );
        assert_eq!(
            adapter_type(&make_view("USB Wireless", "802.11ac dongle", vec![])),
            AdapterType::Wifi,
            "a USB Wi-Fi stick is wireless, not a wired USB NIC"
        );
        assert_eq!(
            adapter_type(&make_view("Loopback", "Loopback Pseudo-Interface", vec![])),
            AdapterType::Other
        );
        assert_eq!(
            adapter_type(&make_view("Tailscale", "Tailscale virtual NIC", vec![])),
            AdapterType::Other
        );
        assert_eq!(
            adapter_type(&make_view(
                "vEthernet",
                "Hyper-V Virtual Ethernet Adapter",
                vec![]
            )),
            AdapterType::Other,
            "virtual Ethernet must not masquerade as physical Ethernet"
        );
    }

    #[test]
    fn adapter_type_prefers_os_metadata_and_keeps_one_group() {
        // The OS says Ethernet even though the description mentions USB:
        // one deterministic category, not USB + Ethernet.
        let mut usb_eth = make_view("Ethernet 4", "USB Ethernet Adapter", vec![]);
        usb_eth.if_type = Some(IF_TYPE_ETHERNET_CSMACD);
        assert_eq!(adapter_type(&usb_eth), AdapterType::Ethernet);
        assert_eq!(wired_wireless(&usb_eth), WiredWireless::Wired);

        // The OS reports a USB interface type directly.
        let mut usb = make_view("Ethernet 5", "Realtek USB NIC", vec![]);
        usb.if_type = Some(IF_TYPE_USB);
        assert_eq!(adapter_type(&usb), AdapterType::Usb);
        assert_eq!(wired_wireless(&usb), WiredWireless::Wired);

        // Metadata wins over a misleading name.
        let mut wifi = make_view("Ethernet-like", "Intel Wireless", vec![]);
        wifi.if_type = Some(IF_TYPE_IEEE80211);
        assert_eq!(adapter_type(&wifi), AdapterType::Wifi);

        // Tunnel/PPP metadata is Other even when the name says Ethernet.
        let mut tunnel = make_view("Ethernet tunnel", "VPN", vec![]);
        tunnel.if_type = Some(IF_TYPE_TUNNEL);
        assert_eq!(adapter_type(&tunnel), AdapterType::Other);
        assert_eq!(wired_wireless(&tunnel), WiredWireless::Unknown);

        // Windows virtual adapters report Ethernet metadata; the virtual
        // marker must still win so they group as Other/Unknown.
        let mut veth = make_view(
            "vEthernet (WSL)",
            "Hyper-V Virtual Ethernet Adapter",
            vec![],
        );
        veth.if_type = Some(IF_TYPE_ETHERNET_CSMACD);
        assert_eq!(adapter_type(&veth), AdapterType::Other);
        assert_eq!(wired_wireless(&veth), WiredWireless::Unknown);
    }

    #[test]
    fn adapter_type_is_case_insensitive() {
        assert_eq!(
            adapter_type(&make_view("WI-FI", "WIRELESS", vec![])),
            AdapterType::Wifi
        );
        assert_eq!(
            adapter_type(&make_view("ETHERNET", "GIGABIT", vec![])),
            AdapterType::Ethernet
        );
        assert_eq!(
            adapter_type(&make_view("BLUETOOTH", "PAN", vec![])),
            AdapterType::Bluetooth
        );
    }

    #[test]
    fn wired_wireless_maps_every_category() {
        assert_eq!(
            wired_wireless(&make_view("Wi-Fi", "wireless", vec![])),
            WiredWireless::Wireless
        );
        assert_eq!(
            wired_wireless(&make_view("Bluetooth", "pan", vec![])),
            WiredWireless::Wireless
        );
        assert_eq!(
            wired_wireless(&make_view("Ethernet", "wired", vec![])),
            WiredWireless::Wired
        );
        assert_eq!(
            wired_wireless(&make_view("USB Ethernet", "usb", vec![])),
            WiredWireless::Wired
        );
        assert_eq!(
            wired_wireless(&make_view("Tailscale", "virtual", vec![])),
            WiredWireless::Unknown
        );
    }

    #[test]
    fn adapter_type_and_group_labels() {
        assert_eq!(AdapterType::Ethernet.label(), "Ethernet");
        assert_eq!(AdapterType::Wifi.label(), "Wi-Fi");
        assert_eq!(AdapterType::Usb.label(), "USB");
        assert_eq!(AdapterType::Bluetooth.label(), "Bluetooth");
        assert_eq!(AdapterType::Other.label(), "Other");
        assert_eq!(WiredWireless::Wired.label(), "Wired");
        assert_eq!(WiredWireless::Wireless.label(), "Wireless");
        assert_eq!(WiredWireless::Unknown.label(), "Unknown");
        assert_eq!(
            AdapterGroupMode::AdapterType.labels(),
            &["Ethernet", "Wi-Fi", "USB", "Bluetooth", "Other"]
        );
        assert_eq!(
            AdapterGroupMode::WiredWireless.labels(),
            &["Wired", "Wireless", "Unknown"]
        );
    }

    #[test]
    fn adapter_search_matches_name_description_and_both_ip_families() {
        let mut view = make_view("Ethernet", "Intel Gigabit", vec!["192.168.1.5".to_string()]);
        view.ipv6 = vec!["2001:db8::42".to_string()];
        assert!(adapter_matches_search(&view, ""));
        assert!(adapter_matches_search(&view, "ether"));
        assert!(adapter_matches_search(&view, "GIGABIT"));
        assert!(adapter_matches_search(&view, "192.168"));
        assert!(adapter_matches_search(&view, "2001:db8"));
        assert!(adapter_matches_search(&view, "DB8::42"));
        assert!(!adapter_matches_search(&view, "bluetooth"));
    }

    #[test]
    fn sort_criteria_and_direction_labels() {
        assert_eq!(AdapterSortCriteria::Name.label(), "Name");
        assert_eq!(AdapterSortCriteria::Ip.label(), "IP");
        assert_eq!(AdapterSortCriteria::Status.label(), "Status");
        assert_eq!(SortDirection::Ascending.label(), "Ascending");
        assert_eq!(SortDirection::Descending.label(), "Descending");
        assert_eq!(AdapterGroupMode::AllTogether.label(), "All Adapters");
        assert_eq!(AdapterGroupMode::AdapterType.label(), "Type");
        assert_eq!(AdapterGroupMode::WiredWireless.label(), "Wired / Wireless");
    }

    #[test]
    fn sort_adapters_by_name_is_case_insensitive_and_deterministic() {
        let mut views = vec![
            with_id("z", "Zebra", "desc"),
            with_id("a", "Alpha", "desc"),
            with_id("b", "beta", "desc"),
            with_id("a2", "alpha", "desc"),
        ];
        sort_adapters(
            &mut views,
            AdapterSortCriteria::Name,
            SortDirection::Ascending,
        );
        assert_eq!(
            views.iter().map(|v| v.id.as_str()).collect::<Vec<_>>(),
            vec!["a", "a2", "b", "z"],
            "ties break by id"
        );
        sort_adapters(
            &mut views,
            AdapterSortCriteria::Name,
            SortDirection::Descending,
        );
        assert_eq!(views[0].name, "Zebra");
        assert_eq!(views[1].id, "b");
        // The secondary ordering stays ascending even in a descending sort:
        // same-name rows keep id order (a before a2).
        assert_eq!(views[2].id, "a");
        assert_eq!(views[3].id, "a2");
    }

    #[test]
    fn sort_adapters_by_ip_numeric_and_ipv6() {
        let mut views = vec![
            make_view("a", "desc", vec!["10.0.0.1".to_string()]),
            make_view("b", "desc", vec!["192.168.1.1".to_string()]),
            make_view("c", "desc", vec!["1.2.3.4".to_string()]),
            make_view("d", "desc", vec!["::1".to_string()]),
            make_view("e", "desc", vec!["10.0.0.10".to_string()]),
            make_view("f", "desc", vec!["10.0.0.2".to_string()]),
        ];
        sort_adapters(
            &mut views,
            AdapterSortCriteria::Ip,
            SortDirection::Ascending,
        );
        assert_eq!(
            views.iter().map(|v| v.name.as_str()).collect::<Vec<_>>(),
            vec!["c", "a", "f", "e", "b", "d"],
            "IPv4 octets compare numerically (2 before 10), then IPv6"
        );
    }

    #[test]
    fn sort_adapters_by_ip_missing_is_last_in_both_directions() {
        for direction in [SortDirection::Ascending, SortDirection::Descending] {
            let mut views = vec![
                make_view("missing", "desc", vec![]),
                make_view("bad", "desc", vec!["not-an-ip".to_string()]),
                make_view("low", "desc", vec!["10.0.0.1".to_string()]),
                make_view("high", "desc", vec!["192.168.1.1".to_string()]),
            ];
            sort_adapters(&mut views, AdapterSortCriteria::Ip, direction);
            assert!(
                views[2].ipv4.is_empty() || views[2].ipv4[0] == "not-an-ip",
                "{direction:?}: missing IP must stay last, got {:?}",
                views.iter().map(|v| v.name.clone()).collect::<Vec<_>>()
            );
            assert!(
                views[3].ipv4.is_empty() || views[3].ipv4[0] == "not-an-ip",
                "{direction:?}: missing IP must stay last"
            );
        }
    }

    #[test]
    fn sort_adapters_by_status_up_then_unknown_then_down() {
        let mut unknown = make_view("unknown", "desc", vec![]);
        unknown.status_known = false;
        unknown.up = false;
        let mut down = make_view("down", "desc", vec![]);
        down.up = false;
        let mut views = vec![down, unknown, make_view("up", "desc", vec![])];
        sort_adapters(
            &mut views,
            AdapterSortCriteria::Status,
            SortDirection::Ascending,
        );
        assert_eq!(
            views.iter().map(|v| v.name.as_str()).collect::<Vec<_>>(),
            vec!["up", "unknown", "down"],
            "unknown is not treated as DOWN"
        );
        sort_adapters(
            &mut views,
            AdapterSortCriteria::Status,
            SortDirection::Descending,
        );
        assert_eq!(
            views.iter().map(|v| v.name.as_str()).collect::<Vec<_>>(),
            vec!["down", "unknown", "up"]
        );
    }

    #[test]
    fn group_adapters_all_together_and_empty() {
        let views = vec![
            make_view("Wi-Fi", "wireless", vec![]),
            make_view("Ethernet", "wired", vec![]),
        ];
        let groups = group_adapters(&views, AdapterGroupMode::AllTogether);
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].0, "All Adapters");
        assert_eq!(groups[0].1.len(), 2);
        assert!(group_adapters(&[], AdapterGroupMode::AllTogether).is_empty());
    }

    #[test]
    fn group_adapters_by_type_uses_canonical_order_and_hides_empty() {
        let views = vec![
            make_view("Bluetooth", "pan", vec![]),
            make_view("Wi-Fi", "wireless", vec![]),
            make_view("Ethernet", "wired", vec![]),
            make_view("Tailscale", "virtual", vec![]),
        ];
        let groups = group_adapters(&views, AdapterGroupMode::AdapterType);
        assert_eq!(
            groups.iter().map(|(l, _)| l.as_str()).collect::<Vec<_>>(),
            vec!["Ethernet", "Wi-Fi", "Bluetooth", "Other"],
            "USB is omitted because it has no rows; order is canonical"
        );
        assert_eq!(groups[0].1[0].name, "Ethernet");
        assert_eq!(groups[1].1[0].name, "Wi-Fi");
    }

    #[test]
    fn group_adapters_usb_ethernet_lands_in_exactly_one_wired_group() {
        let mut usb_eth = make_view("Ethernet 4", "USB Ethernet Adapter", vec![]);
        usb_eth.if_type = Some(IF_TYPE_ETHERNET_CSMACD);
        let views = vec![usb_eth, make_view("Wi-Fi", "wireless", vec![])];
        let type_groups = group_adapters(&views, AdapterGroupMode::AdapterType);
        let total_types: usize = type_groups.iter().map(|(_, rows)| rows.len()).sum();
        assert_eq!(total_types, 2);
        let ww_groups = group_adapters(&views, AdapterGroupMode::WiredWireless);
        assert_eq!(
            ww_groups
                .iter()
                .map(|(l, _)| l.as_str())
                .collect::<Vec<_>>(),
            vec!["Wired", "Wireless"]
        );
        assert_eq!(ww_groups[0].1.len(), 1, "USB Ethernet is wired once");
    }

    #[test]
    fn group_adapters_by_wired_wireless_is_stable() {
        let views = vec![
            make_view("Wi-Fi", "wireless", vec![]),
            make_view("Bluetooth", "pan", vec![]),
            make_view("Tailscale", "virtual", vec![]),
            make_view("Ethernet", "wired", vec![]),
        ];
        let groups = group_adapters(&views, AdapterGroupMode::WiredWireless);
        assert_eq!(
            groups.iter().map(|(l, _)| l.as_str()).collect::<Vec<_>>(),
            vec!["Wired", "Wireless", "Unknown"]
        );
        assert_eq!(groups[0].1[0].name, "Ethernet");
        assert_eq!(
            groups[1]
                .1
                .iter()
                .map(|v| v.name.as_str())
                .collect::<Vec<_>>(),
            vec!["Wi-Fi", "Bluetooth"]
        );
        assert_eq!(groups[2].1[0].name, "Tailscale");
    }

    #[test]
    fn adapter_view_bind_ipv4() {
        let v = make_view(
            "eth0",
            "desc",
            vec!["192.168.1.5".to_string(), "10.0.0.1".to_string()],
        );
        assert_eq!(v.bind_ipv4(), Some("192.168.1.5"));
        let v = make_view("eth0", "desc", vec![]);
        assert_eq!(v.bind_ipv4(), None);
    }

    #[test]
    fn adapter_view_bind_is_apipa() {
        let v = make_view("eth0", "desc", vec!["169.254.0.1".to_string()]);
        assert!(v.bind_is_apipa());
        let v = make_view("eth0", "desc", vec!["192.168.1.5".to_string()]);
        assert!(!v.bind_is_apipa());
        let v = make_view("eth0", "desc", vec![]);
        assert!(!v.bind_is_apipa());
    }

    #[test]
    fn adapter_view_has_apipa() {
        let v = make_view(
            "eth0",
            "desc",
            vec!["192.168.1.5".to_string(), "169.254.0.1".to_string()],
        );
        assert!(v.has_apipa());
        let v = make_view("eth0", "desc", vec!["192.168.1.5".to_string()]);
        assert!(!v.has_apipa());
    }

    #[test]
    fn parse_ip_addr_parses_v4_and_v6() {
        assert!(parse_ip_addr("192.168.1.1").is_some());
        assert!(parse_ip_addr("::1").is_some());
        assert!(parse_ip_addr("not an ip").is_none());
        assert!(parse_ip_addr("").is_none());
    }

    #[test]
    fn adapter_id_for_link_matches_by_name() {
        let adapters = vec![
            make_view("Wi-Fi", "wireless", vec![]),
            make_view("Ethernet", "wired", vec![]),
        ];
        assert_eq!(
            adapter_id_for_link(&adapters, "gcp-vm [Wi-Fi]"),
            Some("id".to_string())
        );
        assert_eq!(
            adapter_id_for_link(&adapters, "gcp-vm [Ethernet #2]"),
            Some("id".to_string())
        );
        assert_eq!(adapter_id_for_link(&adapters, "gcp-vm"), None);
        assert_eq!(adapter_id_for_link(&adapters, "gcp-vm [Bluetooth]"), None);
    }
}

#[cfg(test)]
mod log_redaction_tests {
    use super::*;

    #[test]
    fn export_redaction_covers_userinfo_fields_payloads_and_uuids() {
        let uuid = "aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee";
        let input = format!(
            "vless://user:pass@example.org:443/?uuid={uuid}&pbk=PUBLIC-KEY&token=T0PS3CRET \
             payload={{\"pass\":\"hidden value\",\"nested\":1}} note=ok"
        );
        let redacted = redact_log_text(&input);
        for secret in ["user:pass", uuid, "PUBLIC-KEY", "T0PS3CRET", "hidden value"] {
            assert!(!redacted.contains(secret), "leaked {secret:?}: {redacted}");
        }
        assert!(redacted.contains("[redacted]"), "{redacted}");
        assert!(redacted.contains("note=ok"), "{redacted}");
    }

    #[test]
    fn export_redaction_leaves_plain_lines_untouched() {
        assert_eq!(redact_log_text("INFO proxy started"), "INFO proxy started");
        assert_eq!(
            redact_log_text("WARN  carrier down: Ethernet"),
            "WARN  carrier down: Ethernet"
        );
    }
}

#[cfg(test)]
mod web_companion_settings_tests {
    use super::*;

    #[test]
    fn e116_web_companion_defaults_are_off_and_valid() {
        let wc = WebCompanionSettings::default();
        assert!(!wc.enabled, "companion master toggle must default OFF");
        assert_eq!(wc.mode, "auto");
        assert_eq!(wc.backend, "auto");
        assert!(wc.allow_fallback);
        assert_eq!(wc.validate(), Ok(()));
    }

    #[test]
    fn e116_legacy_settings_without_companion_block_load_defaults() {
        let json = r#"{
            "theme_seed": 42,
            "dark_mode": false,
            "system_proxy": true,
            "merge_policy": "balanced",
            "autostart": false,
            "log_level": "info"
        }"#;
        let v: SettingsView = serde_json::from_str(json).expect("old settings load");
        assert_eq!(v.web_companion, WebCompanionSettings::default());
        assert!(!v.qos_fair, "qos_fair must default OFF");
        assert!(!v.compression_enabled, "compression must default OFF");
    }

    #[test]
    fn e116_web_companion_unknown_values_fail_validation() {
        let wc = WebCompanionSettings {
            mode: "made-up".to_string(),
            ..WebCompanionSettings::default()
        };
        assert!(wc.validate().is_err());
        let wc = WebCompanionSettings {
            backend: "not-a-backend".to_string(),
            ..WebCompanionSettings::default()
        };
        assert!(wc.validate().is_err());
        for mode in WEB_COMPANION_MODES {
            for backend in WEB_COMPANION_BACKENDS {
                let wc = WebCompanionSettings {
                    enabled: true,
                    mode: mode.to_string(),
                    backend: backend.to_string(),
                    allow_fallback: false,
                };
                assert_eq!(wc.validate(), Ok(()));
            }
        }
    }

    #[test]
    fn e116_web_companion_settings_roundtrip() {
        let v = SettingsView {
            web_companion: WebCompanionSettings {
                enabled: true,
                mode: "manual".to_string(),
                backend: "trawl".to_string(),
                allow_fallback: false,
            },
            ..SettingsView::default()
        };
        let json = serde_json::to_string(&v).expect("serialize");
        let back: SettingsView = serde_json::from_str(&json).expect("reload");
        assert_eq!(back.web_companion, v.web_companion);
        assert_eq!(back.web_companion.validate(), Ok(()));
        assert!(!back.qos_fair);
        assert!(!back.compression_enabled, "compression must default OFF");
    }
}
