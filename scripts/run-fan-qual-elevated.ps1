# Fan duty-envelope qualification runner (elevated). ASCII-only by repo law.
# One UAC click starts the full autonomous ceremony; the script retries the
# probe up to 3 times on transient precondition failures, holds a system-
# awake power request for the duration (auto-released with the process),
# and keeps the window open with the verdict at the end.
$repo = "C:\Users\MiniBook\Desktop\Agents_Workspace\powermode-r12"
Set-Location $repo
$exe = ".\target\debug\examples\fan_envelope_qual.exe"
$logFile = "C:\Users\MiniBook\AppData\Local\Temp\fan-qual-console.log"

if (-not (Test-Path $exe)) {
    Write-Host "PROBE BINARY MISSING: $exe - build it first" -ForegroundColor Red
    Read-Host "Press Enter to close"
    exit 1
}

# Keep the machine awake for the ceremony window. The execution state is a
# per-thread request: it dies with this process, so a killed runner can
# never leave the machine sleepless.
Add-Type -TypeDefinition @"
using System;
using System.Runtime.InteropServices;
public static class AwakeHolder {
    [DllImport("kernel32.dll")]
    public static extern uint SetThreadExecutionState(uint esFlags);
}
"@
$ES_CONTINUOUS = 0x80000000
$ES_SYSTEM_REQUIRED = 0x00000001
[void][AwakeHolder]::SetThreadExecutionState($ES_CONTINUOUS -bor $ES_SYSTEM_REQUIRED)
Write-Host "system-awake request held for the ceremony duration" -ForegroundColor DarkGray

$attempt = 0
$done = $false
while ($attempt -lt 3 -and -not $done) {
    $attempt += 1
    Write-Host "=== fan envelope qualification, attempt $attempt of 3 ===" -ForegroundColor Cyan
    & $exe 2>&1 | Tee-Object -FilePath $logFile
    if ($LASTEXITCODE -eq 0) {
        $done = $true
    } else {
        Write-Host "attempt $attempt ended with code $LASTEXITCODE" -ForegroundColor Yellow
        if ($attempt -lt 3) {
            Write-Host "retrying in 30 s (transient theft-race windows pass)..." -ForegroundColor Yellow
            Start-Sleep -Seconds 30
        }
    }
}

if ($done) {
    Write-Host "=== QUALIFICATION COMPLETE - evidence in target\fan-qual\ ===" -ForegroundColor Green
} else {
    Write-Host "=== QUALIFICATION DID NOT COMPLETE AFTER 3 ATTEMPTS ===" -ForegroundColor Red
}
Write-Host "This window stays open; close it when done reading." -ForegroundColor Cyan
Read-Host "Press Enter to close"
