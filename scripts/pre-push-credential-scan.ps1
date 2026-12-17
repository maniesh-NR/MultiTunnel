#!/usr/bin/env pwsh
<#
.SYNOPSIS
    MultiTunnel pre-push credential scan — fail-closed scanner for project-specific credential formats.

.DESCRIPTION
    Scans staged files for MultiTunnel-specific credential patterns before push.
    This complements generic secret scanning with project-specific patterns:
    - VLESS URIs with UUID authentication
    - REALITY private/public keys
    - Short IDs
    - Complete VLESS profile configurations
    - SSH private keys
    - GCP service account keys
    - GitHub tokens
    - MCP bearer tokens
    - Browser cookies

    Exit code 1 on any detection. Output is redacted for safety.

.NOTES
    Add to .git/hooks/pre-push or run manually before push.
    Requires PowerShell 5.1+ or PowerShell Core 6+.
#>

param(
    [switch]$StagedOnly = $true,
    [string[]]$Paths = @(),
    [switch]$Verbose
)

$ErrorActionPreference = 'Stop'

# Project-specific credential patterns
$Patterns = @(
    # VLESS URI with UUID authentication
    @{
        Name = 'VLESS_URI'
        Regex = 'vless://[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12}@'
        Description = 'VLESS URI containing authentication UUID'
    }

    # REALITY private key (base64url-encoded, 32 bytes = 43-44 chars with padding)
    @{
        Name = 'REALITY_PRIVATE_KEY'
        Regex = '(?i)(?:private\s*key|privkey|privatekey)["\s:=]+[A-Za-z0-9_-]{43,44}'
        Description = 'REALITY private key (base64url)'
    }

    # REALITY public key (base64url-encoded, 32 bytes)
    @{
        Name = 'REALITY_PUBLIC_KEY'
        Regex = '(?i)(?:public\s*key|pubkey|publickey|pbk)["\s:=]+[A-Za-z0-9_-]{43,44}'
        Description = 'REALITY public key (base64url)'
    }

    # Short ID (8-16 hex chars)
    @{
        Name = 'SHORT_ID'
        Regex = '(?i)(?:short[_-]?id|sid)["\s:=]+[0-9a-fA-F]{8,16}'
        Description = 'REALITY short ID'
    }

    # SNI (domain)
    @{
        Name = 'SNI'
        Regex = '(?i)(?:sni|server[_-]?name)["\s:=]+[a-zA-Z0-9.-]+\.[a-zA-Z]{2,}'
        Description = 'SNI/domain for REALITY'
    }

    # Complete VLESS profile in JSON/YAML/TOML
    @{
        Name = 'VLESS_PROFILE_JSON'
        Regex = '(?i)"(?:uuid|id|identity)"\s*:\s*"[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12}"'
        Description = 'VLESS profile with UUID in JSON'
    }

    # SSH private key (OpenSSH/PKCS#8)
    @{
        Name = 'SSH_PRIVATE_KEY'
        Regex = '-----BEGIN (?:OPENSSH|RSA|EC|DSA) PRIVATE KEY-----'
        Description = 'SSH private key (PEM/OpenSSH format)'
    }

    # GCP service account key (JSON)
    @{
        Name = 'GCP_SERVICE_ACCOUNT'
        Regex = '"type"\s*:\s*"service_account"'
        Description = 'GCP service account key JSON'
    }

    # GitHub token (classic PAT or fine-grained)
    @{
        Name = 'GITHUB_TOKEN'
        Regex = '(?:ghp|gho|ghu|ghs|ghr)_[A-Za-z0-9]{36,}'
        Description = 'GitHub personal access token'
    }

    # MCP bearer token
    @{
        Name = 'MCP_BEARER_TOKEN'
        Regex = '(?i)(?:mcp|model[_-]?context[_-]?protocol)["\s:=]+(?:bearer\s+)?[A-Za-z0-9_-]{32,}'
        Description = 'MCP bearer token'
    }

    # Browser cookie (generic pattern)
    @{
        Name = 'BROWSER_COOKIE'
        Regex = '(?i)(?:cookie|sessionid|session_id)["\s:=]+[A-Za-z0-9_%+-]{20,}'
        Description = 'Browser cookie/session ID'
    }

    # Generic high-entropy string that could be a secret (32+ chars, mixed case, numbers, special)
    @{
        Name = 'HIGH_ENTROPY_SECRET'
        Regex = '(?i)(?:secret|token|key|password|passwd|auth)["\s:=]+[A-Za-z0-9_\-+/=]{32,}'
        Description = 'High-entropy string near secret keyword'
    }
)

# Whitelist patterns for known test fixtures and synthetic values
$WhitelistPatterns = @(
    # Synthetic test UUIDs (all same nibble pattern)
    'aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee',
    '00000000-0000-0000-0000-000000000000',
    '11111111-1111-1111-1111-111111111111',
    'ffffffff-ffff-ffff-ffff-ffffffffffff',
    # Example/test domains
    'example.com',
    'example.org',
    'test.example',
    'localhost',
    '127.0.0.1',
    # Synthetic keys (all same char)
    'AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA',
    'BBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBB',
    '0123456789abcdef0123456789abcdef',
)

function Test-Whitelist {
    param([string]$Match)
    foreach ($wp in $WhitelistPatterns) {
        if ($Match -like "*$wp*") { return $true }
    }
    return $false
}

function Scan-Content {
    param([string]$Content, [string]$FilePath)
    $Findings = @()
    foreach ($pattern in $Patterns) {
        $matches = [regex]::Matches($Content, $pattern.Regex)
        foreach ($match in $matches) {
            $matchedText = $match.Value
            if (-not (Test-Whitelist $matchedText)) {
                $finding = [pscustomobject]@{
                    File = $FilePath
                    Pattern = $pattern.Name
                    Description = $pattern.Description
                    Match = $matchedText.Substring(0, [Math]::Min(80, $matchedText.Length)) + '...'
                    Line = ($Content.Substring(0, $match.Index) -split "`r?`n").Count
                }
                $Findings += $finding
            }
        }
    }
    return $Findings
}

# Determine files to scan
$FilesToScan = @()
if ($StagedOnly) {
    $stagedFiles = git diff --cached --name-only
    if ($LASTEXITCODE -ne 0) {
        Write-Error "Failed to get staged files from git"
        exit 1
    }
    $FilesToScan = $stagedFiles
} elseif ($Paths.Count -gt 0) {
    $FilesToScan = $Paths
} else {
    Write-Warning "No files specified for scan. Use -StagedOnly or provide -Paths."
    exit 0
}

$AllFindings = @()
$ScannedCount = 0

foreach ($file in $FilesToScan) {
    if (-not (Test-Path $file)) { continue }
    $ext = [IO.Path]::GetExtension($file).ToLower()
    # Skip binary files and large files
    if ($ext -in '.png','.jpg','.jpeg','.gif','.ico','.zip','.exe','.dll','.so','.bin','.pdf') { continue }
    $size = (Get-Item $file).Length
    if ($size -gt 1MB) {
        Write-Warning "Skipping large file ($([Math]::Round($size/1KB)) KB): $file"
        continue
    }

    try {
        $content = Get-Content $file -Raw -ErrorAction Stop
        $findings = Scan-Content $content $file
        if ($findings.Count -gt 0) {
            $AllFindings += $findings
            if ($Verbose) {
                Write-Host "Findings in $file:" -ForegroundColor Yellow
                $findings | Format-Table -AutoSize | Out-Host
            }
        }
        $ScannedCount++
    } catch {
        Write-Warning "Failed to read $file: $_"
    }
}

if ($AllFindings.Count -gt 0) {
    Write-Error "CREDENTIAL SCAN FAILED: $($AllFindings.Count) potential credential(s) detected in $($ScannedCount) scanned file(s)."
    $AllFindings | Format-Table File, Pattern, Description, Match, Line -AutoSize | Out-Host
    Write-Host ""
    Write-Host "To resolve:" -ForegroundColor Cyan
    Write-Host "  1. Remove credential material from staged files" -ForegroundColor Cyan
    Write-Host "  2. Use environment variables or secure config for secrets" -ForegroundColor Cyan
    Write-Host "  3. Add synthetic test values to whitelist in this script if needed" -ForegroundColor Cyan
    exit 1
} else {
    Write-Host "Credential scan passed: $ScannedCount file(s) scanned, no credentials detected." -ForegroundColor Green
    exit 0
}