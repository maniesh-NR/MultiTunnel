//! UI-E: redacted, timestamped log file export.
//!
//! The log view stores plain lines with a severity prefix
//! (`INFO` / `WARN` / `ERROR` / `DEBUG`). Per-line timestamps are not
//! recorded by the service, so the export cannot invent them; instead the
//! header records the export time, app version, active level filter and
//! diagnostic context, and every line is passed through the same
//! [`mt_service::redact_log_text`] boundary the rest of the UI uses.
//!
//! Rendering is pure and tested here; the GUI only adds the native save
//! dialog and the off-thread write.

use crate::settings_io::{format_timestamp_ms, now_unix_ms};

/// Context written above the log lines.
#[derive(Debug, Clone)]
pub struct LogExportContext<'a> {
    pub app_version: &'a str,
    pub exported_at_ms: u64,
    pub filter_label: &'a str,
    /// Diagnostics file currently being written (redacted like any line).
    pub diagnostics_path: Option<&'a str>,
}

impl<'a> LogExportContext<'a> {
    pub fn now(app_version: &'a str, filter_label: &'a str) -> Self {
        Self {
            app_version,
            exported_at_ms: now_unix_ms(),
            filter_label,
            diagnostics_path: None,
        }
    }
}

/// Render an export from already-filtered visible lines. Returns an error
/// when there is nothing to write (the UI reports that instead of creating
/// an empty file).
pub fn build_export<'a>(
    visible_lines: impl IntoIterator<Item = &'a str>,
    context: &LogExportContext<'_>,
) -> Result<String, String> {
    let lines: Vec<&str> = visible_lines.into_iter().collect();
    if lines.is_empty() {
        return Err("no visible log lines to export".to_string());
    }
    let diagnostics = context
        .diagnostics_path
        .map(mt_service::redact_log_text)
        .unwrap_or_else(|| "(off)".to_string());
    let mut output = String::new();
    output.push_str("# MultiTunnel log export\n");
    output.push_str("# format: multitunnel.logs\n");
    output.push_str(&format!("# app_version: {}\n", context.app_version));
    output.push_str(&format!(
        "# exported_at: {} (unix_ms={})\n",
        format_timestamp_ms(context.exported_at_ms),
        context.exported_at_ms
    ));
    output.push_str(&format!("# level_filter: {}\n", context.filter_label));
    output.push_str(&format!("# exported_lines: {}\n", lines.len()));
    output.push_str(&format!("# diagnostics_log: {diagnostics}\n"));
    output.push_str(
        "# note: per-line timestamps are not recorded by the app; severity prefixes are \
         preserved verbatim.\n",
    );
    output.push_str("# ----\n");
    for line in lines {
        output.push_str(&mt_service::redact_log_text(line));
        output.push('\n');
    }
    Ok(output)
}

/// Write a rendered export to `path`, surfacing the OS error with context.
pub fn write_export(path: &std::path::Path, text: &str) -> Result<(), String> {
    std::fs::write(path, text.as_bytes())
        .map_err(|e| format!("write log file {}: {e}", path.display()))
}

/// Default save-dialog file name (`multitunnel-logs-YYYYMMDD-HHMMSS.txt`).
pub fn default_filename(exported_at_ms: u64) -> String {
    let stamp = format_timestamp_ms(exported_at_ms);
    let compact: String = stamp
        .chars()
        .filter(|c| c.is_ascii_digit() || *c == 'T' || *c == 'Z')
        .collect();
    let (date, time) = compact
        .split_once('T')
        .map(|(date, time)| (date.to_string(), time.trim_end_matches('Z').to_string()))
        .unwrap_or_else(|| (compact, String::new()));
    let time = time.get(0..6).unwrap_or(&time);
    format!("multitunnel-logs-{date}-{time}.txt")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn context() -> LogExportContext<'static> {
        LogExportContext {
            app_version: "0.17.0",
            exported_at_ms: 1_709_210_096_000,
            filter_label: "warning",
            diagnostics_path: Some(r"C:\Users\test\mt-diag.log"),
        }
    }

    #[test]
    fn export_preserves_severity_and_adds_diagnostic_context() {
        let text = build_export(
            ["WARN  carrier down: Ethernet", "ERROR reconnect failed"],
            &context(),
        )
        .expect("export");
        assert!(text.starts_with("# MultiTunnel log export\n"));
        assert!(text.contains("# app_version: 0.17.0"));
        assert!(text.contains("# exported_at: 2024-02-29T12:34:56Z"));
        assert!(text.contains("# level_filter: warning"));
        assert!(text.contains("# exported_lines: 2"));
        assert!(text.contains("mt-diag.log"));
        assert!(text.contains("WARN  carrier down: Ethernet"));
        assert!(text.contains("ERROR reconnect failed"));
    }

    #[test]
    fn export_redacts_secrets_and_url_userinfo() {
        let uuid = "aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee";
        let line = format!(
            "INFO vless://user:pass@example.org:443/?uuid={uuid}&token=TOPSECRET payload={{\"pass\":\"hidden value\"}}"
        );
        let text = build_export([line.as_str()], &context()).expect("export");
        for secret in ["user:pass", uuid, "TOPSECRET", "hidden value"] {
            assert!(!text.contains(secret), "leaked {secret:?}: {text}");
        }
        assert!(text.contains("[redacted]"));
        assert!(text.contains("INFO vless://[redacted]@example.org"));
    }

    #[test]
    fn empty_export_is_an_error_not_an_empty_file() {
        let err = build_export(std::iter::empty(), &context()).expect_err("empty");
        assert!(err.contains("no visible log lines"), "{err}");
    }

    #[test]
    fn large_log_buffers_render_without_losing_lines() {
        // LOG_CAP in the app is 2000; the export must handle the whole ring.
        let lines: Vec<String> = (0..2000)
            .map(|i| format!("INFO  synthetic line {i}"))
            .collect();
        let text = build_export(lines.iter().map(String::as_str), &context()).expect("export");
        assert!(text.contains("# exported_lines: 2000"));
        assert!(text.contains("synthetic line 1999"));
        assert_eq!(text.lines().filter(|l| l.starts_with("INFO")).count(), 2000);
    }

    #[test]
    fn write_error_names_the_path() {
        let dir = std::env::temp_dir();
        let missing = dir.join(format!(
            "mt-logs-{}-{}/missing/out.txt",
            std::process::id(),
            crate::settings_io::now_unix_ms()
        ));
        let err = write_export(&missing, "content").expect_err("missing parent");
        assert!(err.contains("write log file"), "{err}");
    }

    #[test]
    fn default_filename_is_filesystem_safe() {
        assert_eq!(
            default_filename(1_709_210_096_000),
            "multitunnel-logs-20240229-123456.txt"
        );
    }
}
