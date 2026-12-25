# minibook-toolkit-hw service uninstall (elevated, user-approved).
#
# Delegates stop+delete to the binary's own --uninstall when the development
# copy is available (bounded stop wait, single source of truth). The hardened
# runtime image under %ProgramData% is removed after the helper exits. The
# ownership-evidence directory is deliberately NOT deleted: if a release was
# unconfirmed, that evidence must survive for diagnosis.

$ErrorActionPreference = 'Continue'
$root = Split-Path -Parent $PSScriptRoot
$svc = Get-Service -Name 'minibook-toolkit-hw' -ErrorAction SilentlyContinue
$runtimeExe = Join-Path $env:PROGRAMDATA 'minibook-toolkit\bin\minibook-toolkit-hw.exe'

if (-not $svc) {
    "service not registered; nothing to uninstall"
} else {
    $sourceExe = Join-Path $root 'target\release\minibook-toolkit-hw.exe'
    if (Test-Path $sourceExe) {
        & $sourceExe --uninstall
        "binary uninstall exit=$LASTEXITCODE"
    } else {
        # Binary already gone: fall back to raw service control rather than
        # leaving a zombie registration behind.
        if ($svc.Status -ne 'Stopped') {
            Stop-Service -Name 'minibook-toolkit-hw' -Force -ErrorAction SilentlyContinue
            Start-Sleep -Seconds 3
        }
        sc.exe delete minibook-toolkit-hw | Out-Null
        "service registration deleted via sc.exe fallback (development binary absent)"
    }
}

$stillRegistered = $null -ne (Get-Service -Name 'minibook-toolkit-hw' -ErrorAction SilentlyContinue)
if (-not $stillRegistered -and (Test-Path $runtimeExe)) {
    Remove-Item $runtimeExe -Force -ErrorAction SilentlyContinue
    if (Test-Path $runtimeExe) {
        "WARNING: privileged runtime image could not be removed: $runtimeExe"
    } else {
        "privileged runtime image removed"
        Remove-Item (Split-Path -Parent $runtimeExe) -Force -ErrorAction SilentlyContinue
    }
}

$hwstate = Join-Path $env:PROGRAMDATA 'minibook-toolkit\hwstate'
if (Test-Path $hwstate) {
    "WARNING: hwstate marker directory still present (release evidence):"
    Get-ChildItem $hwstate | ForEach-Object { "  $($_.Name)" }
} else {
    "no ownership markers remain; release evidence is clean"
}
"uninstall script finished"
