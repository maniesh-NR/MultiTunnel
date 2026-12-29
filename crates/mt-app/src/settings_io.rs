//! UI-D: portable, validated settings import/export.
//!
//! The on-disk settings file (`settings.json`) is the service's private
//! store; this module defines the *portable* exchange format the user can
//! move between machines:
//!
//! * a versioned envelope (`format` + `schema_version` + `app_version` +
//!   `exported_at_unix_ms`),
//! * explicit `included_fields` / `excluded_fields`,
//! * one JSON object of settings values, and
//! * no credentials (the settings model carries none) and no machine
//!   specific adapter IDs (`bonded_adapters` is excluded by construction).
//!
//! Import is a two-phase workflow: [`parse_preview`] validates a candidate
//! file into a preview WITHOUT touching the app state, then the GUI asks
//! the user to confirm before calling [`apply_preview`] and persisting the
//! result through `MtService::set_settings`.
//!
//! Validation mirrors the live service's own allowed values so a rejected
//! import fails in the preview instead of half-way through a save. Unknown
//! fields are reported and ignored (forward compatibility); missing fields
//! keep the current value.

use crate::app::{BOND_MODES, LOG_LEVELS, MERGE_POLICIES, WINDOW_MIN_H, WINDOW_MIN_W};
use mt_service::SettingsView;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::BTreeSet;
use std::io::Write;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

/// Format identifier written into every portable settings file.
pub const SETTINGS_FORMAT: &str = "multitunnel.settings";
/// Current schema version. Bump only for incompatible layout changes.
pub const SETTINGS_SCHEMA_VERSION: u32 = 1;
/// Fields deliberately absent from portable files, with the reason shown in
/// the exported envelope and in the import preview.
pub const EXCLUDED_FIELDS: &[(&str, &str)] = &[
    (
        "bonded_adapters",
        "machine-specific adapter IDs; keep the importing machine's own binding",
    ),
    (
        "profiles",
        "server profiles and their credentials live in the profile store and are never exported with preferences",
    ),
    (
        "routing_rules",
        "routing/exclusion rules are service state, not portable preferences; the local rules are kept",
    ),
];

/// Envelope keys we understand. Anything else is reported as unsupported
/// rather than silently changing behavior.
const ENVELOPE_KEYS: &[&str] = &[
    "format",
    "schema_version",
    "app_version",
    "exported_at_unix_ms",
    "included_fields",
    "excluded_fields",
    "settings",
];

/// One excluded field as written to the export envelope.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExcludedField {
    pub field: String,
    pub reason: String,
}

/// A validated, not-yet-applied import.
#[derive(Debug, Clone, PartialEq)]
pub struct ImportPreview {
    /// Source path shown to the user.
    pub path: String,
    /// Envelope schema version (0 = legacy raw settings file).
    pub schema_version: u32,
    /// Version of the app that produced the file.
    pub app_version: String,
    /// Human-readable UTC export timestamp (or "unknown" for legacy files).
    pub exported_at: String,
    /// Portable settings fields provided by the file (unknown/excluded keys
    /// removed). Applying re-merges these over the CURRENT settings so a
    /// preview never captures stale values for fields the file omits.
    pub portable: Map<String, Value>,
    /// Field names whose value differs from the current settings.
    pub changed_fields: Vec<String>,
    /// Non-fatal compatibility/unhandled-field notices.
    pub warnings: Vec<String>,
    /// The merged view for display in the preview (computed at parse time).
    pub merged: SettingsView,
}

/// Build the pretty-printed portable JSON for `settings`.
pub fn export_json(
    settings: &SettingsView,
    app_version: &str,
    exported_at_ms: u64,
) -> Result<String, String> {
    let mut settings_value =
        serde_json::to_value(settings).map_err(|e| format!("serialize settings: {e}"))?;
    let object = settings_value
        .as_object_mut()
        .ok_or_else(|| "serialize settings: expected a JSON object".to_string())?;
    for (field, _) in EXCLUDED_FIELDS {
        object.remove(*field);
    }
    let mut included_fields: Vec<String> = object.keys().cloned().collect();
    included_fields.sort();
    let excluded_fields: Vec<ExcludedField> = EXCLUDED_FIELDS
        .iter()
        .map(|(field, reason)| ExcludedField {
            field: (*field).to_string(),
            reason: (*reason).to_string(),
        })
        .collect();
    let envelope = serde_json::json!({
        "format": SETTINGS_FORMAT,
        "schema_version": SETTINGS_SCHEMA_VERSION,
        "app_version": app_version,
        "exported_at_unix_ms": exported_at_ms,
        "included_fields": included_fields,
        "excluded_fields": excluded_fields,
        "settings": settings_value,
    });
    serde_json::to_string_pretty(&envelope).map_err(|e| format!("serialize envelope: {e}"))
}

/// Write a portable settings file to `path` atomically (temp file in the
/// same directory, fsync, then replace). On any failure the temp file is
/// removed and the destination is left untouched.
pub fn write_export(
    settings: &SettingsView,
    path: &Path,
    app_version: &str,
    exported_at_ms: u64,
) -> Result<(), String> {
    let json = export_json(settings, app_version, exported_at_ms)?;
    write_atomic(path, json.as_bytes())
        .map_err(|e| format!("write settings file {}: {e}", path.display()))
}

/// Read + validate a settings file into a preview without mutating anything.
pub fn preview_from_path(path: &Path, current: &SettingsView) -> Result<ImportPreview, String> {
    let text = std::fs::read_to_string(path)
        .map_err(|e| format!("read settings file {}: {e}", path.display()))?;
    parse_preview(&text, &path.display().to_string(), current)
}

/// Validate a settings file's text into a preview without mutating anything.
pub fn parse_preview(
    text: &str,
    path: &str,
    current: &SettingsView,
) -> Result<ImportPreview, String> {
    let value: Value =
        serde_json::from_str(text).map_err(|e| format!("parse settings JSON: {e}"))?;
    let object = value
        .as_object()
        .ok_or_else(|| "settings file must contain a JSON object".to_string())?;

    // The header advertises the exact field set. A present-but-wrong type is
    // a malformed file, not something to guess around.
    for key in ["included_fields", "excluded_fields"] {
        if let Some(value) = object.get(key) {
            if !value.is_array() {
                return Err(format!("{key} must be a JSON array"));
            }
        }
    }

    let mut warnings = Vec::new();
    let (settings_value, schema_version, app_version, exported_at) =
        if object.contains_key("format") || object.contains_key("schema_version") {
            let format = object.get("format").and_then(Value::as_str).unwrap_or("");
            if format != SETTINGS_FORMAT {
                return Err(format!(
                    "unsupported settings format {format:?} (expected {SETTINGS_FORMAT:?})"
                ));
            }
            let schema_version = object
                .get("schema_version")
                .and_then(Value::as_u64)
                .ok_or_else(|| "missing numeric schema_version".to_string())?;
            if schema_version > u64::from(SETTINGS_SCHEMA_VERSION) {
                return Err(format!(
                    "settings file uses schema {schema_version}, but this build supports up to \
                     {SETTINGS_SCHEMA_VERSION}; update MultiTunnel first"
                ));
            }
            if schema_version == 0 {
                return Err("settings file declares schema 0, which is not a valid export".into());
            }
            let app_version = object
                .get("app_version")
                .and_then(Value::as_str)
                .unwrap_or("unknown")
                .to_string();
            let exported_at_ms = object
                .get("exported_at_unix_ms")
                .and_then(Value::as_u64)
                .ok_or_else(|| "missing numeric exported_at_unix_ms".to_string())?;
            for key in object.keys() {
                if !ENVELOPE_KEYS.contains(&key.as_str()) {
                    warnings.push(format!("unsupported envelope field {key:?} ignored"));
                }
            }
            if let Some(included) = object.get("included_fields").and_then(Value::as_array) {
                let declared: BTreeSet<&str> = included.iter().filter_map(Value::as_str).collect();
                let settings_object = object
                    .get("settings")
                    .and_then(Value::as_object)
                    .ok_or_else(|| "missing settings object".to_string())?;
                for key in settings_object.keys() {
                    if !EXCLUDED_FIELDS.iter().any(|(field, _)| field == key)
                        && !declared.contains(key.as_str())
                    {
                        warnings.push(format!(
                            "settings field {key:?} is present but not listed in \
                             included_fields; it will still be validated"
                        ));
                    }
                }
            }
            let settings = object
                .get("settings")
                .ok_or_else(|| "missing settings object".to_string())?;
            if !settings.is_object() {
                return Err("settings must be a JSON object".into());
            }
            (
                settings.clone(),
                schema_version as u32,
                app_version,
                format_timestamp_ms(exported_at_ms),
            )
        } else {
            warnings.push(
                "legacy raw settings file (no format/schema header); importing as schema 0"
                    .to_string(),
            );
            (
                value.clone(),
                0,
                "unknown (legacy)".to_string(),
                "unknown".to_string(),
            )
        };

    let mut portable = settings_value
        .as_object()
        .cloned()
        .ok_or_else(|| "settings must be a JSON object".to_string())?;
    if portable.remove("bonded_adapters").is_some() {
        warnings.push(
            "bonded_adapters ignored: adapter IDs are machine-specific; the current binding is \
             kept"
                .to_string(),
        );
    }

    let known_fields = known_settings_fields()?;
    let mut reported_unknown = BTreeSet::new();
    portable.retain(|key, _| {
        if known_fields.contains(key) {
            true
        } else {
            if reported_unknown.insert(key.clone()) {
                match key.as_str() {
                    // Profiles carry credentials and are a separate store;
                    // this workflow never merges or duplicates them.
                    "profiles" => warnings.push(
                        "profiles are not part of the portable settings format; no profiles \
                         were imported or duplicated"
                            .to_string(),
                    ),
                    "routing_rules" => warnings.push(
                        "routing rules are not part of the portable settings format; the local \
                         rules are kept"
                            .to_string(),
                    ),
                    _ => warnings.push(format!("unsupported setting {key:?} ignored")),
                }
            }
            false
        }
    });

    // A complete envelope should carry every portable field. Missing keys
    // are legal (forward/backward compatibility) but worth telling the user
    // when they were probably expected.
    if schema_version >= 1 {
        let missing: Vec<&str> = known_fields
            .iter()
            .filter(|key| !EXCLUDED_FIELDS.iter().any(|(field, _)| field == key))
            .filter(|key| !portable.contains_key(key.as_str()))
            .map(String::as_str)
            .collect();
        if !missing.is_empty() {
            warnings.push(format!(
                "{} field(s) absent from the file keep the current value: {}",
                missing.len(),
                missing.join(", ")
            ));
        }
    }

    let (merged, changed_fields) = merge_and_validate(current, &portable)?;

    if schema_version >= 1 {
        if let (Some(file_major), Some(app_major)) = (
            major_version(&app_version),
            major_version(env!("CARGO_PKG_VERSION")),
        ) {
            if file_major != app_major {
                warnings.push(format!(
                    "file was exported by MultiTunnel {app_version}; this build is {} — review \
                     the changed fields",
                    env!("CARGO_PKG_VERSION")
                ));
            }
        } else {
            warnings.push(format!(
                "file app version {app_version:?} is not semver; review the changed fields"
            ));
        }
    }

    Ok(ImportPreview {
        path: path.to_string(),
        schema_version,
        app_version,
        exported_at,
        portable,
        changed_fields,
        warnings,
        merged,
    })
}

/// Merge a preview's portable fields over `current`, re-validating the
/// result. Fields the file omits keep `current`'s value; excluded fields
/// (machine-specific bindings) are never touched. This is the single write
/// path used by the confirmation handler.
pub fn apply_preview(
    current: &SettingsView,
    preview: &ImportPreview,
) -> Result<SettingsView, String> {
    let (merged, _) = merge_and_validate(current, &preview.portable)?;
    Ok(merged)
}

fn merge_and_validate(
    current: &SettingsView,
    portable: &Map<String, Value>,
) -> Result<(SettingsView, Vec<String>), String> {
    let mut merged_value =
        serde_json::to_value(current).map_err(|e| format!("serialize current settings: {e}"))?;
    let merged_object = merged_value
        .as_object_mut()
        .ok_or_else(|| "serialize current settings: expected a JSON object".to_string())?;
    let current_object = merged_object.clone();
    let mut changed_fields = Vec::new();
    for (key, value) in portable {
        if current_object.get(key) != Some(value) {
            changed_fields.push(key.clone());
        }
        merged_object.insert(key.clone(), value.clone());
    }
    changed_fields.sort();
    let merged: SettingsView = serde_json::from_value(merged_value)
        .map_err(|e| format!("settings values are invalid: {e}"))?;
    validate_settings(&merged)?;
    Ok((merged, changed_fields))
}

/// Validate the allowed values the live service enforces plus the bounds
/// the GUI assumes. Returns every problem in one message so the preview is
/// actionable.
pub fn validate_settings(settings: &SettingsView) -> Result<(), String> {
    settings.auto_reconnect.validate().map_err(str::to_string)?;
    let mut errors = Vec::new();
    if settings.socks_port != 0 && settings.socks_port == settings.http_port {
        errors.push("SOCKS and HTTP ports must differ".to_string());
    }
    if settings.merge_port == 0 {
        errors.push("server merge port must be 1-65535".to_string());
    }
    if !["", "system", "light", "dark"].contains(&settings.theme_mode.as_str()) {
        errors.push(format!(
            "theme_mode {:?} is not one of system/light/dark",
            settings.theme_mode
        ));
    }
    if !MERGE_POLICIES.contains(&settings.merge_policy.as_str()) {
        errors.push(format!(
            "merge_policy {:?} is not one of {}",
            settings.merge_policy,
            MERGE_POLICIES.join(", ")
        ));
    }
    if !BOND_MODES.contains(&settings.bond_mode.as_str()) {
        errors.push(format!(
            "bond_mode {:?} is not one of {}",
            settings.bond_mode,
            BOND_MODES.join(", ")
        ));
    }
    if !LOG_LEVELS.contains(&settings.log_level.as_str()) {
        errors.push(format!(
            "log_level {:?} is not one of {}",
            settings.log_level,
            LOG_LEVELS.join(", ")
        ));
    }
    // E72: compression enums + normalized slider bounds (validated
    // before persist; no schema bump for these additive fields).
    if !crate::app::COMPRESSION_MODES.contains(&settings.compression_mode.as_str()) {
        errors.push(format!(
            "compression_mode {:?} is not one of {}",
            settings.compression_mode,
            crate::app::COMPRESSION_MODES.join(", ")
        ));
    }
    if !crate::app::COMPRESSION_ALGORITHMS.contains(&settings.compression_algorithm.as_str()) {
        errors.push(format!(
            "compression_algorithm {:?} is not one of {}",
            settings.compression_algorithm,
            crate::app::COMPRESSION_ALGORITHMS.join(", ")
        ));
    }
    if settings.compression_strength > 100 {
        errors.push(format!(
            "compression_strength {} must be 0-100",
            settings.compression_strength
        ));
    }
    if !is_host_port(&settings.probe_target) {
        errors.push(format!(
            "probe_target {:?} must be host:port",
            settings.probe_target
        ));
    }
    if !is_plain_http_url(&settings.exit_probe_url) {
        errors.push(format!(
            "exit_probe_url {:?} must be a plain http:// URL",
            settings.exit_probe_url
        ));
    }
    if !is_plain_http_url(&settings.speed_test_url) {
        errors.push(format!(
            "speed_test_url {:?} must be a plain http:// URL",
            settings.speed_test_url
        ));
    }
    if !is_plain_http_url(&settings.speed_test_upload_url) {
        errors.push(format!(
            "speed_test_upload_url {:?} must be a plain http:// URL",
            settings.speed_test_upload_url
        ));
    }
    if settings.window_w < WINDOW_MIN_W || settings.window_w > 10_000 {
        errors.push(format!(
            "window_w {} is outside {}..=10000",
            settings.window_w, WINDOW_MIN_W
        ));
    }
    if settings.window_h < WINDOW_MIN_H || settings.window_h > 10_000 {
        errors.push(format!(
            "window_h {} is outside {}..=10000",
            settings.window_h, WINDOW_MIN_H
        ));
    }
    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors.join("; "))
    }
}

/// Every serialized SettingsView key — the portable allow-list.
fn known_settings_fields() -> Result<BTreeSet<String>, String> {
    let value = serde_json::to_value(SettingsView::default())
        .map_err(|e| format!("settings model: {e}"))?;
    let object = value
        .as_object()
        .ok_or_else(|| "settings model is not an object".to_string())?;
    Ok(object.keys().cloned().collect())
}

/// `host:port` with a non-empty host and a nonzero numeric port.
fn is_host_port(value: &str) -> bool {
    let mut parts = value.split(':');
    let (Some(host), Some(port), None) = (parts.next(), parts.next(), parts.next()) else {
        return false;
    };
    !host.is_empty()
        && !host.chars().any(char::is_whitespace)
        && port.parse::<u16>().is_ok_and(|port| port != 0)
}

/// Plain `http://host...` only (the project-wide zero-TLS rule for these
/// probes; the service re-checks, this catches typos in the preview).
fn is_plain_http_url(value: &str) -> bool {
    let Some(rest) = value.strip_prefix("http://") else {
        return false;
    };
    let authority_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    authority_end > 0
        && !rest.starts_with('/')
        && !value.chars().any(char::is_whitespace)
        && !rest[..authority_end].contains('@')
}

/// Milliseconds since the Unix epoch for `now` (0 before the epoch).
pub fn now_unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
        .unwrap_or(0)
}

/// Human-readable UTC timestamp (`YYYY-MM-DDTHH:MM:SSZ`) from epoch millis.
pub fn format_timestamp_ms(ms: u64) -> String {
    let secs = (ms / 1000) as i64;
    let days = secs.div_euclid(86_400);
    let day_secs = secs.rem_euclid(86_400);
    let (year, month, day) = civil_from_days(days);
    let hour = day_secs / 3600;
    let minute = (day_secs % 3600) / 60;
    let second = day_secs % 60;
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}Z")
}

/// Howard Hinnant's civil-date algorithm (days since 1970-01-01).
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let year = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if month <= 2 { year + 1 } else { year };
    (year, month as u32, day as u32)
}

fn major_version(value: &str) -> Option<u32> {
    value.split('.').next()?.parse().ok()
}

/// Write bytes to `path` atomically. The temp file lives in the destination
/// directory so the final replace never crosses a filesystem.
fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let parent = match path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent,
        _ => Path::new("."),
    };
    let file_name = path
        .file_name()
        .ok_or_else(|| format!("invalid settings path {}", path.display()))?;
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let temp_name = format!(
        ".{}.{}.{}.tmp",
        file_name.to_string_lossy(),
        std::process::id(),
        nonce
    );
    let temp_path = parent.join(temp_name);
    let write_result = (|| -> Result<(), String> {
        let mut file = std::fs::File::create(&temp_path)
            .map_err(|e| format!("create temp settings file: {e}"))?;
        file.write_all(bytes)
            .map_err(|e| format!("write temp settings file: {e}"))?;
        file.sync_all()
            .map_err(|e| format!("flush temp settings file: {e}"))?;
        replace_file(&temp_path, path).map_err(|e| format!("replace settings file: {e}"))
    })();
    if write_result.is_err() {
        let _ = std::fs::remove_file(&temp_path);
    }
    write_result
}

#[cfg(windows)]
fn replace_file(from: &Path, to: &Path) -> std::io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::{
        MoveFileExW, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH,
    };

    fn wide(path: &Path) -> Vec<u16> {
        path.as_os_str().encode_wide().chain(Some(0)).collect()
    }
    let from = wide(from);
    let to = wide(to);
    let ok = unsafe {
        MoveFileExW(
            from.as_ptr(),
            to.as_ptr(),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        )
    };
    if ok == 0 {
        Err(std::io::Error::last_os_error())
    } else {
        Ok(())
    }
}

#[cfg(not(windows))]
fn replace_file(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::rename(from, to)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(label: &str) -> std::path::PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!(
            "mt-settings-io-{label}-{}-{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).expect("scratch dir");
        dir
    }

    fn custom() -> SettingsView {
        SettingsView {
            theme_seed: 0x123456,
            theme_mode: "dark".into(),
            merge_policy: "priority".into(),
            bond_mode: "stream".into(),
            socks_port: 11080,
            http_port: 11081,
            merge_port: 7444,
            log_level: "debug".into(),
            allow_lan: true,
            qos_fair: true,
            kill_switch: true,
            window_w: 1280,
            window_h: 800,
            bonded_adapters: vec!["machine-a-nic".into()],
            ..SettingsView::default()
        }
    }

    #[test]
    fn export_envelope_lists_included_and_excluded_fields() {
        let json = export_json(&custom(), "0.17.0", 1_709_210_096_000).expect("export");
        let value: Value = serde_json::from_str(&json).expect("json");
        assert_eq!(value["format"], SETTINGS_FORMAT);
        assert_eq!(value["schema_version"], SETTINGS_SCHEMA_VERSION);
        assert_eq!(value["app_version"], "0.17.0");
        assert_eq!(value["exported_at_unix_ms"], 1_709_210_096_000u64);
        assert_eq!(value["settings"]["theme_seed"], 0x123456);
        assert!(
            value["settings"].get("bonded_adapters").is_none(),
            "machine-specific adapter IDs must not be exported"
        );
        let included = value["included_fields"].as_array().expect("included");
        assert!(included.iter().any(|f| f == "theme_seed"));
        assert!(!included.iter().any(|f| f == "bonded_adapters"));
        let excluded = value["excluded_fields"].as_array().expect("excluded");
        assert_eq!(excluded[0]["field"], "bonded_adapters");
        let excluded_names: Vec<&str> = excluded
            .iter()
            .filter_map(|entry| entry["field"].as_str())
            .collect();
        assert!(excluded_names.contains(&"profiles"), "{excluded_names:?}");
        assert!(
            excluded_names.contains(&"routing_rules"),
            "{excluded_names:?}"
        );
        assert!(!json.contains("machine-a-nic"));
    }

    #[test]
    fn roundtrip_imports_portable_fields_and_keeps_local_adapters() {
        let json = export_json(&custom(), "0.17.0", 1_709_210_096_000).expect("export");
        let current = SettingsView {
            bonded_adapters: vec!["local-nic".into()],
            ..SettingsView::default()
        };
        let preview = parse_preview(&json, "settings.json", &current).expect("preview");
        assert_eq!(preview.schema_version, SETTINGS_SCHEMA_VERSION);
        assert_eq!(preview.exported_at, "2024-02-29T12:34:56Z");
        assert!(preview.warnings.is_empty(), "{:?}", preview.warnings);
        assert!(preview.changed_fields.contains(&"theme_seed".to_string()));
        assert!(!preview
            .changed_fields
            .contains(&"bonded_adapters".to_string()));

        let applied = apply_preview(&current, &preview).expect("apply");
        assert_eq!(applied.theme_seed, 0x123456);
        assert_eq!(applied.merge_policy, "priority");
        assert_eq!(applied.socks_port, 11080);
        assert_eq!(applied.bonded_adapters, vec!["local-nic".to_string()]);
        // Previewing mutated nothing.
        assert_eq!(current.theme_seed, SettingsView::default().theme_seed);
    }

    #[test]
    fn import_preview_rejects_future_schema_and_wrong_format() {
        let base: Value =
            serde_json::from_str(&export_json(&custom(), "0.17.0", 1).expect("export"))
                .expect("json");
        let mut future = base.clone();
        future["schema_version"] = Value::from(SETTINGS_SCHEMA_VERSION + 1);
        let err = parse_preview(
            &serde_json::to_string(&future).expect("json"),
            "future.json",
            &SettingsView::default(),
        )
        .expect_err("future schema rejected");
        assert!(err.contains("update MultiTunnel"), "{err}");

        let mut wrong = base;
        wrong["format"] = Value::from("other.settings");
        let err = parse_preview(
            &serde_json::to_string(&wrong).expect("json"),
            "wrong.json",
            &SettingsView::default(),
        )
        .expect_err("wrong format rejected");
        assert!(err.contains("unsupported settings format"), "{err}");
    }

    #[test]
    fn import_reports_unknown_and_missing_fields_and_ignores_unknown() {
        let mut exported: Value =
            serde_json::from_str(&export_json(&custom(), "0.17.0", 1).expect("export"))
                .expect("json");
        exported["settings"]["future_field"] = Value::from(42);
        exported["settings"]
            .as_object_mut()
            .expect("obj")
            .remove("theme_seed");
        exported["mystery_envelope"] = Value::from(true);
        let preview = parse_preview(
            &serde_json::to_string(&exported).expect("json"),
            "partial.json",
            &SettingsView::default(),
        )
        .expect("preview");
        assert!(
            preview.warnings.iter().any(|w| w.contains("future_field")),
            "{:?}",
            preview.warnings
        );
        assert!(
            preview
                .warnings
                .iter()
                .any(|w| w.contains("mystery_envelope")),
            "{:?}",
            preview.warnings
        );
        assert!(
            preview.warnings.iter().any(|w| w.contains("theme_seed")),
            "{:?}",
            preview.warnings
        );
        assert_eq!(
            preview.merged.theme_seed,
            SettingsView::default().theme_seed,
            "missing field keeps the current value"
        );
    }

    #[test]
    fn import_ignores_profiles_and_rules_without_duplicating_them() {
        let mut exported: Value =
            serde_json::from_str(&export_json(&custom(), "0.17.0", 1).expect("export"))
                .expect("json");
        exported["settings"]["profiles"] = serde_json::json!([
            {"tag": "duplicate", "identity": "never-import-this"}
        ]);
        exported["settings"]["routing_rules"] =
            serde_json::json!([{"kind": "any", "action": "proxy"}]);
        let preview = parse_preview(
            &serde_json::to_string(&exported).expect("json"),
            "profiles.json",
            &SettingsView::default(),
        )
        .expect("preview");
        assert!(
            preview
                .warnings
                .iter()
                .any(|w| w.contains("no profiles were imported or duplicated")),
            "{:?}",
            preview.warnings
        );
        assert!(
            preview
                .warnings
                .iter()
                .any(|w| w.contains("local rules are kept")),
            "{:?}",
            preview.warnings
        );
        assert!(!preview.portable.contains_key("profiles"));
        assert!(!preview.portable.contains_key("routing_rules"));
    }

    #[test]
    fn reimporting_the_same_export_is_idempotent() {
        let current = custom();
        let json = export_json(&current, "0.17.0", 1).expect("export");
        for _ in 0..2 {
            let preview = parse_preview(&json, "same.json", &current).expect("preview");
            assert!(
                preview.changed_fields.is_empty(),
                "re-import must not duplicate changes: {:?}",
                preview.changed_fields
            );
        }
    }

    #[test]
    fn legacy_raw_settings_files_still_preview_with_a_warning() {
        let raw = serde_json::to_string(&custom()).expect("json");
        let preview =
            parse_preview(&raw, "old.json", &SettingsView::default()).expect("legacy preview");
        assert_eq!(preview.schema_version, 0);
        assert!(preview
            .warnings
            .iter()
            .any(|w| w.contains("legacy raw settings")));
        assert_eq!(preview.merged.merge_policy, "priority");
    }

    #[test]
    fn validation_rejects_bad_allowed_values_ports_and_urls() {
        let bad = SettingsView {
            log_level: "verbose".into(),
            merge_policy: "chaos".into(),
            bond_mode: "magic".into(),
            compression_mode: "ludicrous".into(),
            compression_algorithm: "brotli".into(),
            compression_strength: 101,
            socks_port: 10809,
            http_port: 10809,
            exit_probe_url: "https://example.org".into(),
            window_w: 320,
            ..SettingsView::default()
        };
        let err = validate_settings(&bad).expect_err("invalid");
        for needle in [
            "log_level",
            "merge_policy",
            "bond_mode",
            "compression_mode",
            "compression_algorithm",
            "compression_strength",
            "ports must differ",
            "plain http://",
            "window_w",
        ] {
            assert!(err.contains(needle), "missing {needle:?} in {err}");
        }
        validate_settings(&SettingsView::default()).expect("defaults valid");
    }

    #[test]
    fn import_rejects_type_errors_and_non_objects() {
        let mut exported: Value =
            serde_json::from_str(&export_json(&custom(), "0.17.0", 1).expect("export"))
                .expect("json");
        exported["settings"]["socks_port"] = Value::from("not-a-port");
        let err = parse_preview(
            &serde_json::to_string(&exported).expect("json"),
            "types.json",
            &SettingsView::default(),
        )
        .expect_err("wrong type rejected");
        assert!(err.contains("settings values are invalid"), "{err}");
        assert!(parse_preview("[]", "array.json", &SettingsView::default()).is_err());
        assert!(parse_preview("not json", "garbage.json", &SettingsView::default()).is_err());

        let mut bad_header: Value =
            serde_json::from_str(&export_json(&custom(), "0.17.0", 1).expect("export"))
                .expect("json");
        bad_header["included_fields"] = Value::from("not-an-array");
        let err = parse_preview(
            &serde_json::to_string(&bad_header).expect("json"),
            "header.json",
            &SettingsView::default(),
        )
        .expect_err("bad header type rejected");
        assert!(
            err.contains("included_fields must be a JSON array"),
            "{err}"
        );
    }

    #[test]
    fn atomic_write_replaces_existing_and_leaves_no_temp_file() {
        let dir = scratch("atomic");
        let path = dir.join("settings.json");
        std::fs::write(&path, b"old").expect("seed");
        write_export(&custom(), &path, "0.17.0", 1_709_210_096_000).expect("write");
        let text = std::fs::read_to_string(&path).expect("read");
        assert!(text.contains(SETTINGS_FORMAT), "{text}");
        let leftovers: Vec<_> = std::fs::read_dir(&dir)
            .expect("dir")
            .filter_map(Result::ok)
            .filter(|entry| entry.file_name().to_string_lossy().ends_with(".tmp"))
            .collect();
        assert!(leftovers.is_empty(), "{leftovers:?}");
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn write_error_names_the_destination() {
        let dir = scratch("missing-parent");
        let path = dir.join("missing").join("settings.json");
        let err = write_export(&custom(), &path, "0.17.0", 1).expect_err("missing parent");
        assert!(err.contains("write settings file"), "{err}");
        assert!(
            err.contains(&path.display().to_string()),
            "error must name the destination: {err}"
        );
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn timestamp_formatter_handles_known_epoch_and_leap_day() {
        assert_eq!(format_timestamp_ms(0), "1970-01-01T00:00:00Z");
        assert_eq!(
            format_timestamp_ms(1_709_210_096_000),
            "2024-02-29T12:34:56Z"
        );
    }
}
