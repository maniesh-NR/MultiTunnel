[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$RunDirectory,
    [Parameter(Mandatory)][string]$Server,
    [Parameter(Mandatory)][string]$SshUser,
    [Parameter(Mandatory)][string]$IdentityFile,
    [Parameter(Mandatory)][int]$ClientProcessId,
    [Parameter(Mandatory)][ValidateRange(1, 65535)][int]$SocksPort,
    [ValidateSet(16, 24, 48)][int]$Hours = 16,
    [ValidateRange(30, 600)][int]$IntervalSeconds = 60
)

$ErrorActionPreference = 'Stop'
$null = New-Item -ItemType Directory -Path $RunDirectory -Force
$output = Join-Path $RunDirectory 'samples.jsonl'
$lockFile = Join-Path $RunDirectory 'runner.lock'
$lock = [IO.File]::Open($lockFile, 'OpenOrCreate', 'ReadWrite', 'None')
$segment = [Guid]::NewGuid().ToString()
$clock = [Diagnostics.Stopwatch]::StartNew()
$client = Get-Process -Id $ClientProcessId
$originalStart = $client.StartTime
$lastSample = $null

$serverMetrics = @'
awk '/^(MemAvailable|SwapFree):/ { print $1, $2 }' /proc/meminfo
awk '/^(pswpin|pswpout|oom_kill) / { print }' /proc/vmstat
awk '/^Tcp:/ { if (++n == 1) for (i=1;i<=NF;i++) k[i]=$i; else for (i=1;i<=NF;i++) if(k[i]=="RetransSegs" || k[i]=="CurrEstab") print k[i],$i }' /proc/net/snmp
for metric in cpu memory; do
    printf '%s ' "$metric"
    head -1 /proc/pressure/"$metric"
done
for unit in xray mt-merge-server; do
    pid=$(systemctl show "$unit" -p MainPID --value)
    printf '%s pid=%s ' "$unit" "$pid"
    if [ "$pid" -gt 0 ] && [ -r "/proc/$pid/status" ]; then
        awk '/^(VmRSS|Threads):/ { printf "%s%s ",$1,$2 }' /proc/"$pid"/status
        if [ -r "/proc/$pid/fd" ]; then
            printf 'fd=%s ' "$(ls -1 /proc/"$pid"/fd 2>/dev/null | wc -l)"
        fi
    fi
    printf '\n'
done
'@

function Write-Sample($Sample) {
    Add-Content -LiteralPath $output -Value ($Sample | ConvertTo-Json -Compress -Depth 5) -Encoding utf8
}

try {
    Write-Sample @{
        event = 'start'; utc = [DateTime]::UtcNow.ToString('o'); segment = $segment
        runnerPid = $PID; clientPid = $ClientProcessId; targetHours = $Hours
    }
    while ($true) {
        $client.Refresh()
        if ($client.HasExited -or (Test-Path (Join-Path $RunDirectory 'stop'))) { break }
        $sampleAt = $clock.Elapsed.TotalSeconds
        $gap = if ($null -ne $lastSample) { $sampleAt - $lastSample }
        $lastSample = $sampleAt
        $utc = [DateTime]::UtcNow.ToString('o')
        $probe = & curl.exe --silent --max-time 12 --output NUL --write-out '%{http_code} %{time_total}' `
            --proxy "socks5h://127.0.0.1:$SocksPort" 'https://connectivitycheck.gstatic.com/generate_204'
        $probeExit = $LASTEXITCODE

        $children = Get-CimInstance Win32_Process -Filter "ParentProcessId=$ClientProcessId AND Name='xray.exe'"
        $engines = @($children | ForEach-Object { Get-Process -Id $_.ProcessId -ErrorAction SilentlyContinue })
        $sockets = @(Get-NetTCPConnection -OwningProcess (@($ClientProcessId) + @($engines.Id)) -ErrorAction SilentlyContinue)
        $logs = @(Get-ChildItem "$env:APPDATA\MultiTunnel\logs" -File -ErrorAction SilentlyContinue)

        $sshClock = [Diagnostics.Stopwatch]::StartNew()
        $serverSample = @($serverMetrics -replace "`r", '' | & ssh.exe -o BatchMode=yes `
            -o StrictHostKeyChecking=yes -o ConnectTimeout=8 -o ServerAliveInterval=5 `
            -o ServerAliveCountMax=2 -i $IdentityFile "$SshUser@$Server" "sed 's/\r$//' | timeout 15s sh -s" 2>$null)
        $sshExit = $LASTEXITCODE
        Write-Sample @{
            event = 'sample'; utc = $utc; segment = $segment
            elapsedSeconds = [Math]::Round($sampleAt, 3); gapSeconds = $gap
            clientPid = $ClientProcessId; clientStartUtc = $originalStart.ToUniversalTime().ToString('o')
            proxyProbe = $probe; proxyExit = $probeExit; clientRss = $client.WorkingSet64
            clientHandles = $client.HandleCount; clientThreads = $client.Threads.Count
            engines = @($engines | ForEach-Object { @{ pid = $_.Id; rss = $_.WorkingSet64; handles = $_.HandleCount; threads = $_.Threads.Count } })
            tcpSockets = $sockets.Count; listeningSockets = @($sockets | Where-Object State -eq Listen).Count
            logBytes = ($logs | Measure-Object Length -Sum).Sum
            sshExit = $sshExit; sshElapsedMs = $sshClock.ElapsedMilliseconds
            serverMetrics = if ($sshExit -eq 0) { $serverSample }
        }
        if ($sampleAt -ge $Hours * 3600) { break }
        Start-Sleep -Seconds ([Math]::Max(1, $IntervalSeconds - ($clock.Elapsed.TotalSeconds - $sampleAt)))
    }
} finally {
    Write-Sample @{
        event = 'stop'; utc = [DateTime]::UtcNow.ToString('o'); segment = $segment
        elapsedSeconds = [Math]::Round($clock.Elapsed.TotalSeconds, 3)
    }
    $lock.Dispose()
}
