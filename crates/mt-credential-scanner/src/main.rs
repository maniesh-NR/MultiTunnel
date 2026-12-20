//! MultiTunnel credential scanner — fail-closed scanner for project-specific credential formats.
//! Run as `cargo run -p mt-credential-scanner -- <PATHS...>` or integrate into CI.

use anyhow::{Context, Result};
use clap::Parser;
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use walkdir::WalkDir;

#[derive(Parser, Debug)]
#[command(
    name = "mt-credential-scanner",
    about = "MultiTunnel credential scanner"
)]
struct Args {
    /// Paths to scan (default: current directory)
    #[arg(value_name = "PATH")]
    paths: Vec<PathBuf>,

    /// Only scan staged git blobs (index content, never working-tree files)
    #[arg(long)]
    staged: bool,

    /// Scan the exact outgoing object set of a rev-list range (e.g.
    /// `origin/main..HEAD`): every blob reachable from the range is read
    /// from the object store, so committed-but-unstaged material is covered
    /// (E91 I03).
    #[arg(long, value_name = "RANGE")]
    git_range: Option<String>,

    /// Scan every blob reachable from REV (`git rev-list --objects REV`).
    #[arg(long, value_name = "REV")]
    git_objects: Option<String>,

    /// Verbose output
    #[arg(short, long)]
    verbose: bool,

    /// Fail on first finding (default: collect all)
    #[arg(long)]
    fail_fast: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Finding {
    file: String,
    pattern: String,
    description: String,
    /// Redacted placeholder; never contains credential material.
    match_preview: String,
    line: usize,
    /// Byte span of the matched region used for priority-based dedup.
    span: (usize, usize),
}

fn main() -> Result<()> {
    let args = Args::parse();

    let patterns = build_patterns();
    let whitelist = build_whitelist();

    let sources = collect_sources(&args)?;
    let mut all_findings = Vec::new();
    let mut scanned = 0;

    for source in sources {
        let bytes = &source.bytes;
        if bytes.len() > 1_048_576 {
            eprintln!(
                "WARNING: Skipping large file ({} KB): {}",
                bytes.len() / 1024,
                source.label
            );
            continue;
        }
        if is_binary(bytes) {
            if args.verbose {
                eprintln!("Skipping binary file: {}", source.label);
            }
            continue;
        }
        let content = String::from_utf8_lossy(bytes);

        let findings = scan_content(&content, Path::new(&source.label), &patterns, &whitelist);
        if !findings.is_empty() {
            if args.verbose {
                eprintln!("Findings in {}:", source.label);
                for f in &findings {
                    eprintln!(
                        "  {}:{}: {} - {}",
                        f.file, f.line, f.pattern, f.match_preview
                    );
                }
            }
            all_findings.extend(findings);
            if args.fail_fast {
                break;
            }
        }
        scanned += 1;
    }

    if !all_findings.is_empty() {
        eprintln!(
            "CREDENTIAL SCAN FAILED: {} potential credential(s) detected in {} scanned file(s).",
            all_findings.len(),
            scanned
        );
        for f in &all_findings {
            eprintln!("{}:{}: {} - {}", f.file, f.line, f.pattern, f.match_preview);
        }
        eprintln!("\nTo resolve:");
        eprintln!("  1. Remove credential material from staged files");
        eprintln!("  2. Use environment variables or secure config for secrets");
        eprintln!("  3. Add synthetic test values to whitelist if needed");
        std::process::exit(1);
    } else {
        println!(
            "Credential scan passed: {} file(s) scanned, no credentials detected.",
            scanned
        );
    }
    Ok(())
}

fn is_binary(content: &[u8]) -> bool {
    // Check for null bytes or high ratio of non-ASCII bytes
    if content.contains(&0) {
        return true;
    }
    let non_ascii = content.iter().filter(|&&b| b > 127).count();
    (non_ascii as f64 / content.len() as f64) > 0.3
}

fn scan_content(
    content: &str,
    file: &Path,
    patterns: &[(String, Regex, String)],
    whitelist: &[String],
) -> Vec<Finding> {
    let mut findings: Vec<Finding> = Vec::new();
    let file_str = file.to_string_lossy().to_string();

    // Patterns are ordered specific -> generic. Keep the higher-priority
    // (earlier) match and drop any lower-priority match whose span overlaps it.
    for (name, regex, desc) in patterns {
        for mat in regex.find_iter(content) {
            let matched = mat.as_str();
            if whitelist.iter().any(|w| matched.contains(w)) {
                continue;
            }
            let (start, end) = (mat.start(), mat.end());
            if findings.iter().any(|f| f.span.0 < end && start < f.span.1) {
                continue;
            }
            let line = content[..start].matches('\n').count() + 1;
            // Never print matched values — credential material must not reach output.
            let preview = format!("REDACTED ({} chars)", matched.chars().count());
            findings.push(Finding {
                file: file_str.clone(),
                pattern: name.clone(),
                description: desc.clone(),
                match_preview: preview,
                line,
                span: (start, end),
            });
        }
    }
    findings
}

/// One scannable unit: a display label (path) plus the exact bytes to
/// scan. Git modes fill `bytes` from the object store / index — never from
/// the working tree (E91 I03: a clean working file must not hide a staged
/// or committed credential).
struct Source {
    label: String,
    bytes: Vec<u8>,
}

fn is_binary_label(label: &str) -> bool {
    let binary_exts = [
        "zip", "exe", "dll", "so", "bin", "pdf", "png", "jpg", "jpeg", "gif", "ico", "woff",
        "woff2", "ttf", "eot",
    ];
    Path::new(label)
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| binary_exts.contains(&e.to_lowercase().as_str()))
}

fn git_output(args: &[&str]) -> Result<Vec<u8>> {
    let output = std::process::Command::new("git")
        .args(args)
        .output()
        .with_context(|| format!("running git {}", args.join(" ")))?;
    if !output.status.success() {
        anyhow::bail!(
            "git {} failed: {}",
            args.join(" "),
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    Ok(output.stdout)
}

/// Parse `git rev-list --objects -z` output into `(sha, path)` pairs,
/// de-duplicated by sha (first path wins — identical blobs scan once).
fn parse_object_entries(raw: &[u8]) -> Vec<(String, String)> {
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for entry in raw.split(|b| *b == 0) {
        if entry.is_empty() {
            continue;
        }
        let text = String::from_utf8_lossy(entry);
        let (sha, path) = match text.split_once(' ') {
            Some((sha, path)) => (sha.to_string(), path.to_string()),
            None => (text.trim().to_string(), String::new()),
        };
        if seen.insert(sha.clone()) {
            out.push((sha, path));
        }
    }
    out
}

/// Every blob in a rev-list object specification, read back from the
/// object store. Covers the exact publication object set regardless of
/// index/working-tree state.
fn git_blob_sources(spec: &str) -> Result<Vec<Source>> {
    let raw = git_output(&[
        "-c",
        "core.quotePath=false",
        "rev-list",
        "--objects",
        "-z",
        spec,
    ])?;
    let mut sources = Vec::new();
    for (sha, path) in parse_object_entries(&raw) {
        let kind = git_output(&["cat-file", "-t", &sha])?;
        if String::from_utf8_lossy(&kind).trim() != "blob" {
            continue;
        }
        let label = if path.is_empty() { sha.clone() } else { path };
        if is_binary_label(&label) {
            continue;
        }
        let bytes = git_output(&["cat-file", "blob", &sha])?;
        sources.push(Source { label, bytes });
    }
    Ok(sources)
}

/// Staged blobs exactly as indexed (`git show :path`), never the working
/// tree files that may have been edited after staging.
fn staged_sources() -> Result<Vec<Source>> {
    let raw = git_output(&["diff", "--cached", "--name-only", "-z", "--diff-filter=ACM"])?;
    let mut sources = Vec::new();
    for entry in raw.split(|b| *b == 0) {
        if entry.is_empty() {
            continue;
        }
        let path = String::from_utf8_lossy(entry).to_string();
        if is_binary_label(&path) {
            continue;
        }
        let bytes = git_output(&["show", &format!(":{path}")])?;
        sources.push(Source { label: path, bytes });
    }
    Ok(sources)
}

fn collect_sources(args: &Args) -> Result<Vec<Source>> {
    if let Some(range) = &args.git_range {
        return git_blob_sources(range);
    }
    if let Some(rev) = &args.git_objects {
        return git_blob_sources(rev);
    }
    if args.staged {
        return staged_sources();
    }

    let mut files = Vec::new();
    if !args.paths.is_empty() {
        for p in &args.paths {
            if p.is_dir() {
                for entry in WalkDir::new(p).into_iter().filter_map(|e| e.ok()) {
                    if entry.file_type().is_file() {
                        files.push(entry.path().to_path_buf());
                    }
                }
            } else if p.exists() {
                files.push(p.clone());
            }
        }
    } else {
        for entry in WalkDir::new(".").into_iter().filter_map(|e| e.ok()) {
            if entry.file_type().is_file() {
                files.push(entry.path().to_path_buf());
            }
        }
    }

    let mut sources = Vec::new();
    for file in files {
        let label = file.to_string_lossy().to_string();
        if is_binary_label(&label) {
            continue;
        }
        let bytes = fs::read(&file).with_context(|| format!("reading {}", file.display()))?;
        sources.push(Source { label, bytes });
    }
    Ok(sources)
}

fn build_patterns() -> Vec<(String, Regex, String)> {
    vec![
        ("VLESS_URI".into(), Regex::new(r"vless://[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12}@").unwrap(), "VLESS URI containing authentication UUID".into()),
        ("REALITY_PRIVATE_KEY".into(), Regex::new(r#"(?i)(?:private[_\- ]*key|privkey|privatekey)["\s:=]+[A-Za-z0-9_-]{43,44}"#).unwrap(), "REALITY private key (base64url)".into()),
        ("REALITY_PUBLIC_KEY".into(), Regex::new(r#"(?i)(?:public[_\- ]*key|pubkey|publickey|pbk)["\s:=]+[A-Za-z0-9_-]{43,44}"#).unwrap(), "REALITY public key (base64url)".into()),
        ("SHORT_ID".into(), Regex::new(r#"(?i)(?:short[_-]?id|sid)["\s:=]+[0-9a-fA-F]{8,16}"#).unwrap(), "REALITY short ID".into()),
        ("SNI".into(), Regex::new(r#"(?i)(?:sni|server[_-]?name)["\s:=]+[a-zA-Z0-9.-]+\.[a-zA-Z]{2,}"#).unwrap(), "SNI/domain for REALITY".into()),
        ("VLESS_PROFILE_JSON".into(), Regex::new(r#"(?i)"(?:uuid|id|identity)"\s*:\s*"[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12}""#).unwrap(), "VLESS profile with UUID in JSON".into()),
        ("SSH_PRIVATE_KEY".into(), Regex::new(r"-----BEGIN (?:OPENSSH|RSA|EC|DSA) PRIVATE KEY-----").unwrap(), "SSH private key (PEM/OpenSSH format)".into()),
        ("GCP_SERVICE_ACCOUNT".into(), Regex::new(r#""type"\s*:\s*"service_account""#).unwrap(), "GCP service account key JSON".into()),
        ("GITHUB_TOKEN".into(), Regex::new(r"(?:ghp|gho|ghu|ghs|ghr)_[A-Za-z0-9]{36,}").unwrap(), "GitHub personal access token".into()),
        ("MCP_BEARER_TOKEN".into(), Regex::new(r#"(?i)(?:mcp|model[_-]?context[_-]?protocol)["\s:=]+(?:bearer\s+)?[A-Za-z0-9_-]{32,}"#).unwrap(), "MCP bearer token".into()),
        ("BROWSER_COOKIE".into(), Regex::new(r#"(?i)(?:cookie|sessionid|session_id)["\s:=]+[A-Za-z0-9_%+-]{20,}"#).unwrap(), "Browser cookie/session ID".into()),
        ("HIGH_ENTROPY_SECRET".into(), Regex::new(r#"(?i)(?:secret|token|key|password|passwd|auth)["\s:=]+[A-Za-z0-9_\-+/=]{32,}"#).unwrap(), "High-entropy string near secret keyword".into()),
    ]
}

fn build_whitelist() -> Vec<String> {
    vec![
        "aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee".into(),
        "00000000-0000-0000-0000-000000000000".into(),
        "11111111-1111-1111-1111-111111111111".into(),
        "ffffffff-ffff-ffff-ffff-ffffffffffff".into(),
        "example.com".into(),
        "example.org".into(),
        "test.example".into(),
        "localhost".into(),
        "127.0.0.1".into(),
        "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA".into(),
        "BBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBB".into(),
        "0123456789abcdef0123456789abcdef".into(),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_vless_uri_detection() {
        let patterns = build_patterns();
        let whitelist = build_whitelist();
        let content = r#"vless://33d4d83c-ec5f-4799-b51d-5d70cc25504b@35.209.130.153:443"#;
        let findings = scan_content(content, Path::new("test.txt"), &patterns, &whitelist);
        assert_eq!(findings.len(), 1);
        assert_eq!(findings[0].pattern, "VLESS_URI");
    }

    #[test]
    fn test_synthetic_uuid_whitelisted() {
        let patterns = build_patterns();
        let whitelist = build_whitelist();
        let content = r#"vless://aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee@35.209.130.153:443"#;
        let findings = scan_content(content, Path::new("test.txt"), &patterns, &whitelist);
        assert_eq!(findings.len(), 0);
    }

    #[test]
    fn test_reality_private_key_detection() {
        let patterns = build_patterns();
        let whitelist = build_whitelist();
        let content = r#"private_key = "CI7F6xpaPgh6kJ0ZP8e9B-Smgi4i-n5663XQX9jrfnU""#;
        let findings = scan_content(content, Path::new("test.txt"), &patterns, &whitelist);
        assert_eq!(findings.len(), 1);
        assert_eq!(findings[0].pattern, "REALITY_PRIVATE_KEY");
    }

    #[test]
    fn test_synthetic_key_whitelisted() {
        let patterns = build_patterns();
        let whitelist = build_whitelist();
        let content = r#"private_key = "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA""#;
        let findings = scan_content(content, Path::new("test.txt"), &patterns, &whitelist);
        assert_eq!(findings.len(), 0);
    }

    #[test]
    fn test_github_token_detection() {
        let patterns = build_patterns();
        let whitelist = build_whitelist();
        let content = r#"token = "ghp_abcdefghijklmnopqrstuvwxyz1234567890abcd""#;
        let findings = scan_content(content, Path::new("test.txt"), &patterns, &whitelist);
        assert_eq!(findings.len(), 1);
        assert_eq!(findings[0].pattern, "GITHUB_TOKEN");
    }

    #[test]
    fn parse_object_entries_dedupes_and_keeps_first_path() {
        let raw = b"aaa111commit\x00bbb222blob src/main.rs\x00bbb222blob other/path.rs\x00ccc333tree dir with spaces/file.txt\x00";
        let entries = parse_object_entries(raw);
        assert_eq!(
            entries,
            vec![
                ("aaa111commit".to_string(), String::new()),
                ("bbb222blob".to_string(), "src/main.rs".to_string()),
                (
                    "ccc333tree".to_string(),
                    "dir with spaces/file.txt".to_string()
                ),
            ]
        );
    }

    #[test]
    fn test_ssh_key_detection() {
        let patterns = build_patterns();
        let whitelist = build_whitelist();
        let content =
            "-----BEGIN OPENSSH PRIVATE KEY-----\nb3BlbnNzaC1rZXktdjEAAAAABG5vbmUAAAAEbm9uZQ==";
        let findings = scan_content(content, Path::new("test.txt"), &patterns, &whitelist);
        assert_eq!(findings.len(), 1);
        assert_eq!(findings[0].pattern, "SSH_PRIVATE_KEY");
    }
}
