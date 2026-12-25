# minibook-toolkit round-9 phase-2/3 CONSOLIDATED live-validation harness (elevated).
#
# UNLIKE the phase-1 harness, this round intentionally performs hardware
# writes - strictly through the minibook-toolkit service whitelist, every one
# verified by readback, every phase ending in the safe end state:
#
#   * RAPL: one mild power-limit profile (PL1 20 W / PL2 40 W) is applied,
#     verified and reset to stock inside seconds.
#   * Fan: quiet mode is engaged for about 8-10 seconds. THE FAN MAY BECOME
#     AUDIBLY SLOWER OR FASTER. It is then released to firmware automatic
#     control and the release is verified.
#
# Safety notes for the user approving this elevation:
#   * If ThrottleStop is running, RAPL writes are REFUSED by design - close
#     ThrottleStop first if you want the write path validated (the refusal
#     itself is also valid evidence of conflict honesty).
#   * The service releases all ownership on shutdown, and startup recovery
#     would release an orphaned state even if everything crashed mid-test.
#   * No sleep/hibernate is ever triggered. Nothing persists after the run
#     except log evidence in target\hwqual-results.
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

"elevated r2 harness started utc=$((Get-Date).ToUniversalTime().ToString('o'))" |
    Out-File -Encoding utf8 (Join-Path $out 'harness-log.txt')

# ThrottleStop presence evidence: determines which RAPL outcome is expected.
$ts = Get-Process -Name 'ThrottleStop' -ErrorAction SilentlyContinue
"throttlestop_running=$($null -ne $ts)" | Out-File -Append -Encoding utf8 (Join-Path $out 'harness-log.txt')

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
    -FilePath (Join-Path $root 'target\release\minibook-toolkit-hw.exe') `
    -ArgumentList '--console' `
    -RedirectStandardOutput (Join-Path $out 'broker-stdout.txt') `
    -RedirectStandardError (Join-Path $out 'broker-stderr.txt')
"broker pid=$($broker.Id)" | Out-File -Append -Encoding utf8 (Join-Path $out 'harness-log.txt')

# 3. Wait for the pipe.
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

# 4. Let the broker settle: probe_once, resync and initial qualification
#    happen on first client contact; two warm-up rounds establish baseline
#    energy counters before the write validation begins.
Start-Sleep -Seconds 3
$probeExe = Join-Path $root 'target\debug\examples\hwclient_probe.exe'

# Bounded probe invocation: the round-3 stall showed that a worst-case EC
# qualification cascade behind the backend lock can hold IPC callers for
# minutes. A hung probe must become honest evidence, not a silent freeze
# of the whole round. 150-180 seconds is an order of magnitude beyond the
# healthy worst case.
function Invoke-BoundedProbe {
    param($exe, $outFile, $timeoutSec, $logFile)
    $proc = Start-Process -PassThru -NoNewWindow -FilePath $exe `
        -RedirectStandardOutput $outFile `
        -RedirectStandardError ("$outFile.stderr")
    $null = $proc | Wait-Process -Timeout $timeoutSec -ErrorAction SilentlyContinue
    if (-not $proc.HasExited) {
        Stop-Process -Id $proc.Id -Force -ErrorAction SilentlyContinue
        "PROBE TIMEOUT after ${timeoutSec}s; process killed - evidence of lock starvation or IPC hang" |
            Out-File -Append -Encoding utf8 $logFile
        return $false
    }
    return $true
}

$null = Invoke-BoundedProbe $probeExe (Join-Path $out 'warmup-probe.txt') 150 (Join-Path $out 'harness-log.txt')
Start-Sleep -Seconds 2

# 5a. PASS 1 with ThrottleStop still running: the RAPL apply is expected to
#    be REFUSED by conflict honesty (fan validation runs regardless). This
#    is the live end-to-end proof of the conflict-refusal path; detection
#    itself was already visible in the warm-up capabilities capture.
$liveExe = Join-Path $root 'target\debug\examples\hw_live_validation_probe.exe'
$pass1Out = Join-Path $out 'live-validation-pass1-throttlestop-running.txt'
$p1ok = Invoke-BoundedProbe $liveExe $pass1Out 180 (Join-Path $out 'harness-log.txt')
"pass1 (throttlestop running) completed=$p1ok" | Out-File -Append -Encoding utf8 (Join-Path $out 'harness-log.txt')

# 5b. Suspend the competing writer for the real write validation. The user
#    explicitly authorized this inside the elevated round: ThrottleStop is
#    force-killed (its configuration file is never touched) and RESTARTED
#    at the end of the round. If the kill fails, pass 2 simply records
#    continued refusals - honest evidence either way.
$tsProc = Get-Process -Name 'ThrottleStop' -ErrorAction SilentlyContinue
$tsPath = $null
if ($null -ne $tsProc) {
    $tsPath = $tsProc.Path
    "throttlestop pid=$($tsProc.Id) path=$tsPath" | Out-File -Append -Encoding utf8 (Join-Path $out 'harness-log.txt')
    Stop-Process -Id $tsProc.Id -Force -ErrorAction SilentlyContinue
    Start-Sleep -Seconds 2
    $stillThere = Get-Process -Name 'ThrottleStop' -ErrorAction SilentlyContinue
    "throttlestop kill attempted; still_running=$($null -ne $stillThere)" | Out-File -Append -Encoding utf8 (Join-Path $out 'harness-log.txt')
} else {
    'throttlestop not running at kill step (unexpected but recorded)' | Out-File -Append -Encoding utf8 (Join-Path $out 'harness-log.txt')
}

# 5c. Capabilities re-capture: conflict detection is evaluated per-operation,
#    so throttlestop_active must now read false.
cmd /c "`"$probeExe`" > `"$(Join-Path $out 'post-kill-probe.txt')`" 2>&1"

# 5d. PASS 2: the real write validation - RAPL apply/readback/reset then fan
#    takeover/ramp/release, self-releasing, bounded under 30 seconds.
$liveOut = Join-Path $out 'live-validation.txt'
$p2ok = Invoke-BoundedProbe $liveExe $liveOut 180 (Join-Path $out 'harness-log.txt')
"pass2 (write validation) completed=$p2ok" | Out-File -Append -Encoding utf8 (Join-Path $out 'harness-log.txt')

# 5e. Restore the user's machine state: restart ThrottleStop if we killed it.
if ($null -ne $tsPath -and (Test-Path $tsPath)) {
    Start-Process -FilePath $tsPath
    'throttlestop restarted (user autostart state restored)' | Out-File -Append -Encoding utf8 (Join-Path $out 'harness-log.txt')
}

# 6. Post-validation state capture: ownership must be fully released.
Start-Sleep -Seconds 1
cmd /c "`"$probeExe`" > `"$(Join-Path $out 'post-probe.txt')`" 2>&1"

# 7. Copy the service log (ownership evidence) into the results.
$svcLog = Join-Path $env:PROGRAMDATA 'minibook-toolkit\hw-service.log'
if (Test-Path $svcLog) {
    Copy-Item $svcLog (Join-Path $out 'hw-service.log') -Force
}
$hwstate = Join-Path $env:PROGRAMDATA 'minibook-toolkit\hwstate'
if (Test-Path $hwstate) {
    "hwstate contents after validation:" | Out-File -Append -Encoding utf8 (Join-Path $out 'harness-log.txt')
    Get-ChildItem $hwstate | ForEach-Object { "  $($_.Name)" } |
        Out-File -Append -Encoding utf8 (Join-Path $out 'harness-log.txt')
} else {
    "hwstate dir absent after validation (clean release evidence)" |
        Out-File -Append -Encoding utf8 (Join-Path $out 'harness-log.txt')
}

# 8. Stop the broker and finish.
if (-not $broker.HasExited) {
    Stop-Process -Id $broker.Id -Force
    'broker stopped by harness' | Out-File -Append -Encoding utf8 (Join-Path $out 'harness-log.txt')
} else {
    "broker already exited code=$($broker.ExitCode)" | Out-File -Append -Encoding utf8 (Join-Path $out 'harness-log.txt')
}

'done' | Out-File -Encoding utf8 (Join-Path $out 'harness-done.txt')
