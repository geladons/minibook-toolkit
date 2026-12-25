# minibook-toolkit round-9 CONSOLIDATED live round - ONE user-approved elevation
# validates everything, in this order:
#
#   Phase A (hwqual-harness-r2.ps1): signature enforcement, EC diagnostic,
#     broker startup, RAPL apply/readback/reset, fan takeover/ramp/release.
#     THE FAN MAY AUDIBLY CHANGE SPEED for about 8-10 seconds.
#   Phase B (this script): service install, SCM start, IPC validation of the
#     service instance, controlled stop (shutdown release path), uninstall,
#     leftover-state verification.
#
# What this round NEVER does: trigger sleep/hibernate, touch the unprivileged
# minibook-toolkit tray application, write outside the qualified whitelist, or leave
# anything installed. The service registration is REMOVED at the end; the
# ownership-marker directory is deliberately preserved if release evidence
# exists (it should not exist - that absence is itself the evidence).
#
# If ThrottleStop is running, RAPL writes are REFUSED by design. Close
# ThrottleStop before this round if you want the real write path validated;
# the refusal itself is also valid conflict-honesty evidence.
#
# Evidence lands in target\hwqual-results for the unprivileged agent.

$ErrorActionPreference = 'Continue'
$root = 'C:\Users\MiniBook\Desktop\Agents_Workspace\powermode-r9'
$out = Join-Path $root 'target\hwqual-results'
New-Item -ItemType Directory -Force -Path $out | Out-Null
$svcLog = Join-Path $out 'service-validation.txt'

"=== consolidated live round utc=$((Get-Date).ToUniversalTime().ToString('o')) ===" |
    Out-File -Encoding utf8 $svcLog

# ---------- Phase A: hardware write validation harness ----------
"--- phase A: hwqual harness ---" | Out-File -Append -Encoding utf8 $svcLog
& (Join-Path $root 'scripts\hwqual-harness-r2.ps1')
"harness finished; harness-done marker: $(Test-Path (Join-Path $out 'harness-done.txt'))" |
    Out-File -Append -Encoding utf8 $svcLog

# The harness has stopped its console broker, so the pipe is free for the
# service instance. Small settle delay for pipe teardown.
Start-Sleep -Seconds 2

# ---------- Phase B: service install / start / probe / stop / uninstall ----------
"--- phase B: service validation ---" | Out-File -Append -Encoding utf8 $svcLog

# B1. Install (demand-start, restart-on-failure recovery actions).
& (Join-Path $root 'scripts\install-service.ps1') |
    Out-File -Append -Encoding utf8 $svcLog

# B2. SCM start.
sc.exe start minibook-toolkit-hw | Out-File -Append -Encoding utf8 $svcLog

$pipeReady = $false
foreach ($i in 1..60) {
    if (Test-Path '\\.\pipe\minibook-toolkit-hw') { $pipeReady = $true; break }
    Start-Sleep -Milliseconds 250
}
"service pipe_ready=$pipeReady" | Out-File -Append -Encoding utf8 $svcLog

# B3. Probe the SERVICE instance (evidence: SCM-mode IPC, capabilities,
#     honest telemetry or honest unavailability).
if ($pipeReady) {
    Start-Sleep -Seconds 2
    $probeExe = Join-Path $root 'target\debug\examples\hwclient_probe.exe'
    "--- service probe output ---" | Out-File -Append -Encoding utf8 $svcLog
    cmd /c "`"$probeExe`" 2>&1" | Out-File -Append -Encoding utf8 $svcLog
    Get-Service -Name 'minibook-toolkit-hw' |
        Format-List Name, Status, StartType |
        Out-File -Append -Encoding utf8 $svcLog
} else {
    'SERVICE PIPE NEVER APPEARED - install/start validation FAILED honestly' |
        Out-File -Append -Encoding utf8 $svcLog
}

# B4. Controlled stop: exercises the SCM shutdown release path.
sc.exe stop minibook-toolkit-hw | Out-File -Append -Encoding utf8 $svcLog
Start-Sleep -Seconds 4
Get-Service -Name 'minibook-toolkit-hw' -ErrorAction SilentlyContinue |
    Format-List Name, Status |
    Out-File -Append -Encoding utf8 $svcLog

# B5. Uninstall and leftover verification.
& (Join-Path $root 'scripts\uninstall-service.ps1') |
    Out-File -Append -Encoding utf8 $svcLog

$gone = $null -eq (Get-Service -Name 'minibook-toolkit-hw' -ErrorAction SilentlyContinue)
"service fully removed=$gone" | Out-File -Append -Encoding utf8 $svcLog

# B6. Copy the elevated service log evidence if present.
$svcLogSrc = Join-Path $env:PROGRAMDATA 'minibook-toolkit\hw-service.log'
if (Test-Path $svcLogSrc) {
    Copy-Item $svcLogSrc (Join-Path $out 'hw-service-log-final.txt') -Force
    "service log captured" | Out-File -Append -Encoding utf8 $svcLog
}

"=== consolidated round finished utc=$((Get-Date).ToUniversalTime().ToString('o')) ===" |
    Out-File -Append -Encoding utf8 $svcLog
'done' | Out-File -Encoding utf8 (Join-Path $out 'round-done.txt')
