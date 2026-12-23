# power-mode-hw service install (elevated, user-approved).
#
# Copies the service binary and pinned signed modules into %ProgramData%\power-mode,
# registers the service as demand-start (NOT auto-start: the first validation round
# must be an explicit user action), and prints the exact state afterwards.
# Nothing is started by this script; validation starts the service separately.

$ErrorActionPreference = 'Stop'
$root = 'C:\Users\MiniBook\Desktop\Agents_Workspace\powermode-r9'
$dest = Join-Path $env:PROGRAMDATA 'power-mode'
$modules = Join-Path $dest 'modules'
New-Item -ItemType Directory -Force -Path $modules | Out-Null

Copy-Item (Join-Path $root 'target\release\power-mode-hw.exe') (Join-Path $dest 'power-mode-hw.exe') -Force
Copy-Item (Join-Path $root 'target\hw-modules\*.bin') $modules -Force

$exe = Join-Path $dest 'power-mode-hw.exe'
$existing = Get-Service -Name 'power-mode-hw' -ErrorAction SilentlyContinue
if ($existing) {
    "service already registered; updating binary path"
    sc.exe config power-mode-hw binPath= "`"$exe`"" | Out-Null
} else {
    sc.exe create power-mode-hw binPath= "`"$exe`"" start= demand DisplayName= "power-mode hardware service" | Out-Null
    sc.exe description power-mode-hw "Privileged hardware broker for power-mode. Exposes only versioned whitelist operations over an ACL'd local named pipe." | Out-Null
    # SCM restart-on-failure is part of the ownership-recovery contract:
    # a crashed owner is restarted so its startup reconciliation can release
    # or re-establish ownership evidence.
    sc.exe failure power-mode-hw reset= 60 actions= restart/5000/restart/10000/restart/30000 | Out-Null
}

Get-Service -Name 'power-mode-hw' | Format-List Name, Status, StartType
"install script finished; service is NOT started — start it explicitly for validation"
