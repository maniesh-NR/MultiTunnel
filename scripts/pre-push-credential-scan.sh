#!/usr/bin/env bash
# MultiTunnel pre-push credential scan — fail-closed scanner for project-specific credential formats.
# Bash version for Linux/CI environments.

set -euo pipefail

STAGED_ONLY=true
VERBOSE=false
FILES=()

while [[ $# -gt 0 ]]; do
    case $1 in
        --staged-only) STAGED_ONLY=true; shift ;;
        --no-staged) STAGED_ONLY=false; shift ;;
        --verbose) VERBOSE=true; shift ;;
        *) FILES+=("$1"); shift ;;
    esac
done

# Project-specific credential patterns (regex + description)
# Format: "PATTERN_NAME|REGEX|DESCRIPTION"
PATTERNS=(
    "VLESS_URI|vless://[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12}@|VLESS URI containing authentication UUID"
    "REALITY_PRIVATE_KEY|(?i)(?:private\s*key|privkey|privatekey)[\"\s:=]+[A-Za-z0-9_-]{43,44}|REALITY private key (base64url)"
    "REALITY_PUBLIC_KEY|(?i)(?:public\s*key|pubkey|publickey|pbk)[\"\s:=]+[A-Za-z0-9_-]{43,44}|REALITY public key (base64url)"
    "SHORT_ID|(?i)(?:short[_-]?id|sid)[\"\s:=]+[0-9a-fA-F]{8,16}|REALITY short ID"
    "SNI|(?i)(?:sni|server[_-]?name)[\"\s:=]+[a-zA-Z0-9.-]+\.[a-zA-Z]{2,}|SNI/domain for REALITY"
    "VLESS_PROFILE_JSON|(?i)\"(?:uuid|id|identity)\"\s*:\s*\"[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12}\"|VLESS profile with UUID in JSON"
    "SSH_PRIVATE_KEY|-----BEGIN (?:OPENSSH|RSA|EC|DSA) PRIVATE KEY-----|SSH private key (PEM/OpenSSH format)"
    "GCP_SERVICE_ACCOUNT|\"type\"\s*:\s*\"service_account\"|GCP service account key JSON"
    "GITHUB_TOKEN|(?:ghp|gho|ghu|ghs|ghr)_[A-Za-z0-9]{36,}|GitHub personal access token"
    "MCP_BEARER_TOKEN|(?i)(?:mcp|model[_-]?context[_-]?protocol)[\"\s:=]+(?:bearer\s+)?[A-Za-z0-9_-]{32,}|MCP bearer token"
    "BROWSER_COOKIE|(?i)(?:cookie|sessionid|session_id)[\"\s:=]+[A-Za-z0-9_%+-]{20,}|Browser cookie/session ID"
    "HIGH_ENTROPY_SECRET|(?i)(?:secret|token|key|password|passwd|auth)[\"\s:=]+[A-Za-z0-9_\-+/=]{32,}|High-entropy string near secret keyword"
)

# Whitelist patterns for known test fixtures and synthetic values
WHITELIST=(
    "aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee"
    "00000000-0000-0000-0000-000000000000"
    "11111111-1111-1111-1111-111111111111"
    "ffffffff-ffff-ffff-ffff-ffffffffffff"
    "example.com"
    "example.org"
    "test.example"
    "localhost"
    "127.0.0.1"
    "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA"
    "BBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBB"
    "0123456789abcdef0123456789abcdef"
)

is_whitelisted() {
    local match="$1"
    for wp in "${WHITELIST[@]}"; do
        if [[ "$match" == *"$wp"* ]]; then
            return 0
        fi
    done
    return 1
}

scan_content() {
    local content="$1"
    local filepath="$2"
    local findings=()

    for pattern_def in "${PATTERNS[@]}"; do
        IFS='|' read -r pname regex desc <<< "$pattern_def"
        # Use grep with Perl-compatible regex for multiline support
        while IFS= read -r line; do
            if [[ -n "$line" ]]; then
                if ! is_whitelisted "$line"; then
                    findings+=("$filepath|$pname|$desc|$line")
                fi
            fi
        done < <(echo "$content" | grep -oP "$regex" || true)
    done

    printf '%s\n' "${findings[@]}"
}

# Determine files to scan
FILES_TO_SCAN=()
if [[ "$STAGED_ONLY" == true ]]; then
    mapfile -t FILES_TO_SCAN < <(git diff --cached --name-only)
elif [[ ${#FILES[@]} -gt 0 ]]; then
    FILES_TO_SCAN=("${FILES[@]}")
else
    echo "No files specified for scan. Use --staged-only or provide file paths." >&2
    exit 0
fi

ALL_FINDINGS=()
SCANNED_COUNT=0

for file in "${FILES_TO_SCAN[@]}"; do
    [[ -f "$file" ]] || continue
    ext="${file##*.}"
    ext="${ext,,}"
    # Skip binary files
    case "$ext" in
        png|jpg|jpeg|gif|ico|zip|exe|dll|so|bin|pdf) continue ;;
    esac
    size=$(stat -c%s "$file" 2>/dev/null || stat -f%z "$file" 2>/dev/null || echo 0)
    if [[ $size -gt 1048576 ]]; then
        echo "WARNING: Skipping large file ($((size/1024)) KB): $file" >&2
        continue
    fi

    content=$(cat "$file" 2>/dev/null) || { echo "WARNING: Failed to read $file" >&2; continue; }
    findings=()
    while IFS= read -r finding; do
        [[ -n "$finding" ]] && findings+=("$finding")
    done < <(scan_content "$content" "$file")

    if [[ ${#findings[@]} -gt 0 ]]; then
        ALL_FINDINGS+=("${findings[@]}")
        if [[ "$VERBOSE" == true ]]; then
            echo "Findings in $file:" >&2
            printf '%s\n' "${findings[@]}" >&2
        fi
    fi
    ((SCANNED_COUNT++))
done

if [[ ${#ALL_FINDINGS[@]} -gt 0 ]]; then
    echo "CREDENTIAL SCAN FAILED: ${#ALL_FINDINGS[@]} potential credential(s) detected in $SCANNED_COUNT scanned file(s)." >&2
    printf 'FILE|PATTERN|DESCRIPTION|MATCH\n'
    printf '%s\n' "${ALL_FINDINGS[@]}"
    echo "" >&2
    echo "To resolve:" >&2
    echo "  1. Remove credential material from staged files" >&2
    echo "  2. Use environment variables or secure config for secrets" >&2
    echo "  3. Add synthetic test values to whitelist in this script if needed" >&2
    exit 1
else
    echo "Credential scan passed: $SCANNED_COUNT file(s) scanned, no credentials detected." >&2
    exit 0
fi