# minibook-toolkit-hw service install (elevated, user-approved).
#
# Round-11 deployment contract: the Service Control Manager must execute the
# hardened staged copy under %ProgramData%\minibook-toolkit\bin, never the
# user-writable build/install directory. That staging and all SCM registration
# details are owned by the Rust binary's own --install command. This script is
# only the validation harness wrapper: it optionally copies the pinned signed
# validation modules into the machine-wide module directory and delegates the
# executable lifecycle to Rust.
#
# Nothing is started by this script; validation starts the service separately.

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$sourceExe = Join-Path $root 'target\release\minibook-toolkit-hw.exe'
if (-not (Test-Path $sourceExe)) {
    throw "service binary not found: $sourceExe (build the release target first)"
}

$dest = Join-Path $env:PROGRAMDATA 'minibook-toolkit'
$moduleSource = Join-Path $root 'target\hw-modules'
if (Test-Path $moduleSource) {
    $modules = Join-Path $dest 'modules'
    New-Item -ItemType Directory -Force -Path $modules | Out-Null
    Copy-Item (Join-Path $moduleSource '*.bin') $modules -Force
    "pinned validation modules copied to $modules"
} else {
    "no target\hw-modules directory present; the backend will report modules/driver absence honestly"
}

# --install is deliberately single-source-of-truth in Rust: it stops any
# existing broker, atomically stages a complete runtime copy into the hardened
# bin directory, corrects the SCM executable path, and preserves restart and
# preshutdown metadata. Never reimplement registration in this script.
& $sourceExe --install
if ($LASTEXITCODE -ne 0) {
    throw "minibook-toolkit-hw --install failed with exit code $LASTEXITCODE"
}

Get-Service -Name 'minibook-toolkit-hw' | Format-List Name, Status, StartType
"install script finished; service is NOT started - start it explicitly for validation"
