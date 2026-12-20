<#
.SYNOPSIS
    MultiTunnel pre-push credential scan — thin wrapper around the Rust
    scanner (`mt-credential-scanner`), the SINGLE scanning implementation.

.DESCRIPTION
    All patterns, whitelists and redaction live in the Rust scanner; this
    script only selects the scan mode and propagates the exit code (1 on
    any detection). Matched credential material is never printed by
    either layer (E91 I04/I05).

    Modes:
      pre-push hook (ref lines on stdin): scan each outgoing range
        <remote>..<local> (new refs: every object reachable from local)
      -Range A..B     scan the exact outgoing object set of a rev-list range
      -Objects REV    scan every blob reachable from REV
      -StagedOnly     scan staged blobs from the index (default)
      -Paths <paths>  scan working-tree paths

    The scanner binary is resolved as: $env:MT_CREDENTIAL_SCANNER, then
    target\release, then target\debug, then `cargo run` from the repo root.

.NOTES
    Add to .git/hooks/pre-push or run manually before push.
#>
param(
    [switch]$StagedOnly = $true,
    [string[]]$Paths = @(),
    [string]$Range = '',
    [string]$Objects = '',
    [switch]$Verbose
)

$ErrorActionPreference = 'Stop'

$repoRoot = (& git rev-parse --show-toplevel 2>$null)
if (-not $repoRoot) { $repoRoot = (Get-Location).Path }

function Resolve-Scanner {
    if ($env:MT_CREDENTIAL_SCANNER) { return $env:MT_CREDENTIAL_SCANNER }
    foreach ($candidate in @(
        (Join-Path $repoRoot 'target\release\mt-credential-scanner.exe'),
        (Join-Path $repoRoot 'target\debug\mt-credential-scanner.exe'),
        (Join-Path $repoRoot 'target\release\mt-credential-scanner'),
        (Join-Path $repoRoot 'target\debug\mt-credential-scanner')
    )) {
        if (Test-Path -LiteralPath $candidate) { return $candidate }
    }
    return $null
}

$scannerBin = Resolve-Scanner

function Invoke-Scanner {
    param([string[]]$ScannerArgs)
    if ($scannerBin) {
        & $scannerBin @ScannerArgs
    } else {
        & cargo run --quiet --locked --manifest-path (Join-Path $repoRoot 'Cargo.toml') `
            -p mt-credential-scanner -- @ScannerArgs
    }
    return $LASTEXITCODE
}

$verboseArgs = @()
if ($Verbose) { $verboseArgs = @('--verbose') }

$zero = '0' * 40
$status = 0
$sawRange = $false

# Pre-push stdin lines: <local ref> <local sha> <remote ref> <remote sha>.
# Only consulted when no explicit mode was selected and stdin is piped.
if (-not $Range -and -not $Objects -and $Paths.Count -eq 0 -and [Console]::IsInputRedirected) {
    $stdinText = [Console]::In.ReadToEnd()
    foreach ($line in ($stdinText -split "`r?`n")) {
        $parts = @($line.Trim() -split '\s+' | Where-Object { $_ -ne '' })
        if ($parts.Count -lt 4) { continue }
        $localSha = $parts[1]
        $remoteSha = $parts[3]
        $sawRange = $true
        if ($remoteSha -eq $zero) {
            $code = Invoke-Scanner (@('--git-objects', $localSha) + $verboseArgs)
        } else {
            $code = Invoke-Scanner (@('--git-range', "${remoteSha}..${localSha}") + $verboseArgs)
        }
        if ($code -ne 0) { $status = 1 }
    }
    if ($sawRange) { exit $status }
}

if ($Range) {
    exit (Invoke-Scanner (@('--git-range', $Range) + $verboseArgs))
} elseif ($Objects) {
    exit (Invoke-Scanner (@('--git-objects', $Objects) + $verboseArgs))
} elseif ($Paths.Count -gt 0) {
    exit (Invoke-Scanner ($verboseArgs + $Paths))
} else {
    exit (Invoke-Scanner (@('--staged') + $verboseArgs))
}
