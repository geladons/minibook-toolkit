# power-mode-hw service uninstall (elevated, user-approved).
#
# Stops the service (triggering its shutdown release path), deletes the
# registration, and reports leftover state honestly. The ownership-marker
# directory is deliberately NOT deleted: if a release was unconfirmed, that
# evidence must survive for diagnosis.

$ErrorActionPreference = 'Continue'
$svc = Get-Service -Name 'power-mode-hw' -ErrorAction SilentlyContinue
if (-not $svc) {
    "service not registered; nothing to uninstall"
    exit 0
}
if ($svc.Status -ne 'Stopped') {
    Stop-Service -Name 'power-mode-hw' -Force -ErrorAction SilentlyContinue
    Start-Sleep -Seconds 3
}
sc.exe delete power-mode-hw | Out-Null
"service registration deleted"

$hwstate = Join-Path $env:PROGRAMDATA 'power-mode\hwstate'
if (Test-Path $hwstate) {
    "WARNING: hwstate marker directory still present (release evidence):"
    Get-ChildItem $hwstate | ForEach-Object { "  $($_.Name)" }
} else {
    "no ownership markers remain; release evidence is clean"
}
"uninstall script finished"
