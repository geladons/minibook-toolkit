# minibook-toolkit-hw service uninstall (elevated, user-approved).
#
# Delegates stop+delete to the binary's own --uninstall (bounded stop wait,
# single source of truth), then reports leftover state honestly. The
# ownership-marker directory is deliberately NOT deleted: if a release was
# unconfirmed, that evidence must survive for diagnosis.

$ErrorActionPreference = 'Continue'
$svc = Get-Service -Name 'minibook-toolkit-hw' -ErrorAction SilentlyContinue
if (-not $svc) {
    "service not registered; nothing to uninstall"
    exit 0
}

$exe = Join-Path $env:PROGRAMDATA 'minibook-toolkit\minibook-toolkit-hw.exe'
if (Test-Path $exe) {
    & $exe --uninstall
    "binary uninstall exit=$LASTEXITCODE"
} else {
    # Binary already gone: fall back to raw service control rather than
    # leaving a zombie registration behind.
    if ($svc.Status -ne 'Stopped') {
        Stop-Service -Name 'minibook-toolkit-hw' -Force -ErrorAction SilentlyContinue
        Start-Sleep -Seconds 3
    }
    sc.exe delete minibook-toolkit-hw | Out-Null
    "service registration deleted via sc.exe fallback (binary absent)"
}

$hwstate = Join-Path $env:PROGRAMDATA 'minibook-toolkit\hwstate'
if (Test-Path $hwstate) {
    "WARNING: hwstate marker directory still present (release evidence):"
    Get-ChildItem $hwstate | ForEach-Object { "  $($_.Name)" }
} else {
    "no ownership markers remain; release evidence is clean"
}
"uninstall script finished"
