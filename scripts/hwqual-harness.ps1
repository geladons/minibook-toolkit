# minibook-toolkit round-9 phase-1 qualification harness (elevated).
#
# This script is launched once with UAC elevation. It is strictly read-only
# against hardware: the negative probe only loads blobs into the PawnIO VM
# without executing any io function, and the broker backend in this round
# implements whitelist reads only while every write operation is Disabled.
#
# Evidence is written to target\hwqual-results so the unprivileged dev agent
# can collect it afterwards.

$ErrorActionPreference = 'Continue'
$root = 'C:\Users\MiniBook\Desktop\Agents_Workspace\powermode-r9'
$out = Join-Path $root 'target\hwqual-results'
New-Item -ItemType Directory -Force -Path $out | Out-Null

$env:MINIBOOK_TOOLKIT_HW_MODULE_DIR = Join-Path $root 'target\hw-modules'

# Marker protocol for the unprivileged orchestrator.
Remove-Item -Force -ErrorAction SilentlyContinue (Join-Path $out 'broker-ready.txt')
Remove-Item -Force -ErrorAction SilentlyContinue (Join-Path $out 'harness-done.txt')

"elevated harness started utc=$((Get-Date).ToUniversalTime().ToString('o'))" |
    Out-File -Encoding utf8 (Join-Path $out 'harness-log.txt')

# 1. Negative/positive signature-enforcement probe (no hardware access).
$negOut = Join-Path $out 'negative-probe.txt'
$negExe = Join-Path $root 'target\debug\examples\pawnio_negative_probe.exe'
cmd /c "`"$negExe`" > `"$negOut`" 2>&1"
"negative probe exit=$LASTEXITCODE" | Out-File -Append -Encoding utf8 (Join-Path $out 'harness-log.txt')

# 1b. Raw EC transaction diagnostic (before any broker traffic).
$diagOut = Join-Path $out 'ec-diagnostic.txt'
$diagExe = Join-Path $root 'target\debug\examples\ec_diagnostic_probe.exe'
cmd /c "`"$diagExe`" > `"$diagOut`" 2>&1"
"ec diagnostic exit=$LASTEXITCODE" | Out-File -Append -Encoding utf8 (Join-Path $out 'harness-log.txt')

# 2. Start the console broker in this elevated session.
$broker = Start-Process -PassThru -NoNewWindow `
    -FilePath (Join-Path $root 'target\debug\minibook-toolkit-hw.exe') `
    -ArgumentList '--console' `
    -RedirectStandardOutput (Join-Path $out 'broker-stdout.txt') `
    -RedirectStandardError (Join-Path $out 'broker-stderr.txt')
"broker pid=$($broker.Id)" | Out-File -Append -Encoding utf8 (Join-Path $out 'harness-log.txt')

# 3. Wait for the pipe, then open the unprivileged-probe window.
$pipeReady = $false
foreach ($i in 1..40) {
    if (Test-Path '\\.\pipe\minibook-toolkit-hw') { $pipeReady = $true; break }
    Start-Sleep -Milliseconds 250
}
"pipe_ready=$pipeReady" | Out-File -Append -Encoding utf8 (Join-Path $out 'harness-log.txt')
if (-not $pipeReady) {
    if (-not $broker.HasExited) { Stop-Process -Id $broker.Id -Force }
    'pipe never appeared' | Out-File -Encoding utf8 (Join-Path $out 'harness-done.txt')
    exit 1
}

"ready" | Out-File -Encoding utf8 (Join-Path $out 'broker-ready.txt')

# 4. Unprivileged-probe window: 75 seconds. Meanwhile the harness itself does
#    nothing, so outside probes observe a quiet broker.
Start-Sleep -Seconds 75

# 5. Elevated probe series: three rounds one second apart. The first telemetry
#    round primes the RAPL energy counter inside the persistent backend, so
#    later rounds carry real package power.
foreach ($round in 1..3) {
    "--- round $round utc=$((Get-Date).ToUniversalTime().ToString('o'))" |
        Out-File -Append -Encoding utf8 (Join-Path $out 'elevated-probes.txt')
    $probeOut = Join-Path $out 'elevated-probes.txt'
    $probeExe = Join-Path $root 'target\debug\examples\hwclient_probe.exe'
    cmd /c "`"$probeExe`" >> `"$probeOut`" 2>&1"
    Start-Sleep -Seconds 1
}

# 6. Stop the broker and finish.
if (-not $broker.HasExited) {
    Stop-Process -Id $broker.Id -Force
    'broker stopped by harness' | Out-File -Append -Encoding utf8 (Join-Path $out 'harness-log.txt')
} else {
    "broker exited early code=$($broker.ExitCode)" | Out-File -Append -Encoding utf8 (Join-Path $out 'harness-log.txt')
}

# Copy the privileged service log if present.
$svcLog = Join-Path $env:PROGRAMDATA 'minibook-toolkit\hw-service.log'
if (Test-Path $svcLog) {
    Copy-Item $svcLog (Join-Path $out 'hw-service.log') -Force
}

"done utc=$((Get-Date).ToUniversalTime().ToString('o'))" |
    Out-File -Encoding utf8 (Join-Path $out 'harness-done.txt')
