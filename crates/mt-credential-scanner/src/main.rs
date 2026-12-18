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

    /// Only scan staged git files
    #[arg(long)]
    staged: bool,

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

    let files = collect_files(&args)?;
    let mut all_findings = Vec::new();
    let mut scanned = 0;

    for file in files {
        let bytes = fs::read(&file).with_context(|| format!("reading {}", file.display()))?;
        if bytes.len() > 1_048_576 {
            eprintln!(
                "WARNING: Skipping large file ({} KB): {}",
                bytes.len() / 1024,
                file.display()
            );
            continue;
        }
        if is_binary(&bytes) {
            if args.verbose {
                eprintln!("Skipping binary file: {}", file.display());
            }
            continue;
        }
        let content = String::from_utf8_lossy(&bytes);

        let findings = scan_content(&content, &file, &patterns, &whitelist);
        if !findings.is_empty() {
            if args.verbose {
                eprintln!("Findings in {}:", file.display());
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

fn collect_files(args: &Args) -> Result<Vec<PathBuf>> {
    let mut files = Vec::new();

    if args.staged {
        let output = std::process::Command::new("git")
            .args(["diff", "--cached", "--name-only"])
            .output()
            .context("running git diff --cached --name-only")?;
        if !output.status.success() {
            anyhow::bail!(
                "git diff failed: {}",
                String::from_utf8_lossy(&output.stderr)
            );
        }
        for line in String::from_utf8_lossy(&output.stdout).lines() {
            let path = PathBuf::from(line.trim());
            if path.exists() {
                files.push(path);
            }
        }
    } else if !args.paths.is_empty() {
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

    // Filter out binary files by extension
    let binary_exts = [
        "zip", "exe", "dll", "so", "bin", "pdf", "png", "jpg", "jpeg", "gif", "ico", "woff",
        "woff2", "ttf", "eot",
    ];
    files.retain(|f| {
        f.extension()
            .and_then(|e| e.to_str())
            .map(|e| !binary_exts.contains(&e.to_lowercase().as_str()))
            .unwrap_or(true)
    });

    Ok(files)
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
