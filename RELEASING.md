# Releasing

Quick reference. The full release-preparation checklist lives in `docs/RELEASING.md` — read it before any actual rollout; this file is the bump/deploy cheat-sheet.

## Version bump locations — ALL of them, every time

The version string lives in FIVE places. Missing any one produces a binary
whose embedded metadata disagrees with the package (round-13 defect: the raw
`FILEVERSION`/`PRODUCTVERSION` were bumped but the string-table values were
not, so the deployed exe reported the old version in Explorer):

1. `Cargo.toml` — `version = "x.y.z"`
2. `minibook-toolkit.rc` — `FILEVERSION     0,x,y,0` (raw, comma-separated)
3. `minibook-toolkit.rc` — `PRODUCTVERSION  0,x,y,0` (raw, comma-separated)
4. `minibook-toolkit.rc` — `VALUE "FileVersion",      "x.y.z"` (string table)
5. `minibook-toolkit.rc` — `VALUE "ProductVersion",   "x.y.z"` (string table)
6. `scripts/installer.iss` — `#define MyAppVersion "x.y.z"`

## Building with version metadata

The resource compile needs `windres` plus the passthrough preprocessor shim
on PATH (no C compiler on this machine; see `scripts/setup-windows-build.ps1`):

```powershell
$env:PATH = 'target\tools\rcpp-shim;target\msys2-binutils\extracted\mingw64\bin;' + $env:PATH
cargo +stable-x86_64-pc-windows-gnu build --release
```

Verify after build:

```powershell
(Get-Item target\release\minibook-toolkit.exe).VersionInfo.FileVersion
```

## Deploy phases

- User phase (no elevation): stop tray app, copy both exes into
  `%LOCALAPPDATA%\Programs\minibook-toolkit`, SHA256-verify, relaunch.
- Elevated phase (UAC): required ONLY when `minibook-toolkit-hw.exe` changed —
  stops the service, replaces its binary, restarts it. App-only releases skip
  this phase entirely.
