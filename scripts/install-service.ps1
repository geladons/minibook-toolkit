# minibook-toolkit-hw service install (elevated, user-approved).
#
# Copies the service binary and pinned signed modules into %ProgramData%\minibook-toolkit,
# then delegates registration to the binary's own --install command. Registration
# is single-source-of-truth in Rust: launch arguments (--service), the PawnIO
# dependency, description, preshutdown timeout and restart-on-failure actions.
# The live round proved why: the previous sc.exe rewrite here silently dropped
# the --service argument, so SCM started a process that printed usage and
# exited - StartService FAILED 1053. Never reimplement registration in a script.
#
# Nothing is started by this script; validation starts the service separately.

$ErrorActionPreference = 'Stop'
$root = 'C:\Users\MiniBook\Desktop\Agents_Workspace\powermode-r9'
$dest = Join-Path $env:PROGRAMDATA 'minibook-toolkit'
$modules = Join-Path $dest 'modules'
New-Item -ItemType Directory -Force -Path $modules | Out-Null

Copy-Item (Join-Path $root 'target\release\minibook-toolkit-hw.exe') (Join-Path $dest 'minibook-toolkit-hw.exe') -Force
Copy-Item (Join-Path $root 'target\hw-modules\*.bin') $modules -Force

$exe = Join-Path $dest 'minibook-toolkit-hw.exe'
& $exe --install
if ($LASTEXITCODE -ne 0) {
    throw "minibook-toolkit-hw --install failed with exit code $LASTEXITCODE"
}

Get-Service -Name 'minibook-toolkit-hw' | Format-List Name, Status, StartType
"install script finished; service is NOT started - start it explicitly for validation"
