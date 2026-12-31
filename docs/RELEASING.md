# Releasing MiniBook Toolkit

Release-preparation checklist introduced during 0.7.0 and kept current for
subsequent releases. Application installation and ordinary mode switching are
user-level and require no administrator rights. The optional hardware-service
validation steps are explicitly marked where they require interactive UAC.
Commands are PowerShell 5.1.

## 1. Prerequisites

- `stable-x86_64-pc-windows-gnu` rustup toolchain (the MSVC default does not
  link on a machine without Visual Studio).
- Full MinGW binutils on `PATH` (`as.exe` + `dlltool.exe`) — see
  `scripts\setup-windows-build.ps1`, which downloads the MSYS2 packages into
  the gitignored `target\tools\` without an MSYS2 installation.
- `target\tools\rcpp-shim` on `PATH` so GNU `windres` can preprocess the
  version resource; without it the build still succeeds but the exe carries
  no file-properties version metadata (deliberate degradation, documented in
  `AGENT_LOG.md`).
- Inno Setup 7 x64 for the installer build. The official download hosts on
  GitHub releases (`github.com/jrsoftware/issrc/releases`); the
  files.jrsoftware.org direct links 404. Inno itself was installed silent
  into `%LOCALAPPDATA%\Programs\Inno Setup 7` on the development machine; its
  installer may exit with code 2 (a harmless reboot hint) — `ISCC.exe` works
  immediately regardless.

A convenient PATH prefix for every build command:

```powershell
$env:PATH = "$PWD\target\tools\rcpp-shim;" +
  "$env:USERPROFILE\.cargo\bin;" +
  "$PWD\target\tools\msys2-binutils\extracted\mingw64\bin;" +
  $env:PATH
```

## 2. Version bump — three locations

1. `Cargo.toml` — `version = "x.y.z"` (`Cargo.lock` regenerates on the next
   build; commit it too).
2. `minibook-toolkit.rc` — four values that must agree: `FILEVERSION x,y,z,0`,
   `PRODUCTVERSION x,y,z,0`, and the `FileVersion` / `ProductVersion` strings.
3. `scripts\installer.iss` — `MyAppVersion` (drives the installer filename
   and the uninstall-registry version).

Do not edit TOML/RC files with PowerShell `[IO.File]` byte APIs — a UTF-8 BOM
at the top of `Cargo.toml` breaks the build in confusing ways. Use a text
editor or git-aware tooling.

## 3. Test and build matrix

```powershell
cargo +stable-x86_64-pc-windows-gnu test
cargo +stable-x86_64-pc-windows-gnu build --release
cargo +stable-x86_64-pc-windows-gnu check --target x86_64-unknown-linux-gnu
```

All three must be clean. The Linux check needs the target standard library
(`rustup target add x86_64-unknown-linux-gnu`).

PowerShell 5.1 note: piping native-command stderr into PowerShell pipelines
can surface as a fake nonzero exit — confirm with `$LASTEXITCODE` after a
direct run before believing a failure.

## 4. Installer build

```powershell
& "$env:LOCALAPPDATA\Programs\Inno Setup 7\ISCC.exe" scripts\installer.iss
```

Output: `target\installer\minibook-toolkit-<version>-setup.exe` (gitignored).
The script compiles cleanly in a few seconds; any `[Code]`-section Pascal
error aborts before file compression, so a slow first phase with no error
text is normal.

Sanity-check the artifact before trusting it. Since round 11 the payload is
two executables (`minibook-toolkit.exe` and `minibook-toolkit-hw.exe`); both
`Compressing:` lines must appear in the compiler output. During power-mode
0.7.0 preparation an ISCC invocation that raced the linker finishing the exe
produced a silent exit-0 installer of under 1 MB that contained no payload at
all — always confirm the final installer size as well as the compression log,
and run the empirical install cycle on the exact artifact you ship.

## 5. Empirical install/uninstall validation

Do this on a sacrificial Windows installation, VM or separate test account at
least once per release. There is a non-negotiable safety rule: the user's
production instance and configuration must survive the test untouched.

Round 11 makes the separation stricter than in earlier rounds. The first
0.11.x installer is deliberately an upgrade migration: even when `/DIR` points
at a scratch directory, a machine with a registered legacy power-mode install
is supposed to terminate and remove that legacy install's executable and
shortcuts after successful installation. Therefore **do not run the 0.11
installer on the daily-driver Windows account/machine unless the team lead has
approved the real migration**. Likewise, launching the newly installed copy on
the production account can migrate `%APPDATA%\power-mode` immediately; use a
separate test account or VM for the empirical cycle.

```powershell
# install to a scratch dir, silent
.\setup.exe /VERYSILENT /SUPPRESSMSGBOXES /NORESTART "/DIR=$scratchDir"
# launch the copy in the sacrificial account, confirm it runs, then uninstall silent
& "$scratchDir\unins000.exe" /VERYSILENT /SUPPRESSMSGBOXES /NORESTART
```

Verify after the cycle:

- install directory fully removed, start-menu entry gone, per-user uninstall
  registry key gone;
- the production executable process (check `ExecutablePath` via
  `Get-CimInstance Win32_Process`, never the 32-bit `.Path` property — Inno's
  uninstaller is 32-bit and its child PowerShell cannot read 64-bit process
  paths through `Get-Process`; CIM/WMI is bitness-independent);
- the production config intact (the uninstaller must be answered "No" at the
  config prompt, which is the default);
- the HKCU `Run` key still points at the production executable.

For the 0.11 migration path specifically, stage a disposable copy of a
power-mode 0.10 installation and config in the sacrificial environment. The
expected externally observable result is: one uninstall registration (same
AppId), new install path, legacy executable/shortcuts removed, legacy config
tree merged into `%APPDATA%\minibook-toolkit` with no overwrite, power schemes
renamed in place with unchanged GUIDs, autostart repointed as
`MiniBookToolkit`, and no first-run wizard on the migrated account. A fresh
account with no legacy config must show the wizard exactly once.

Interactive UX should also be validated once per release: wizard pages,
first-run onboarding pages, config-removal prompt wording, and the final
power-settings reminder.

**Update-over-running must be validated too** — this is the step that caught
a release-blocking defect in 0.7.0 preparation. Place a *different* binary
at the install path first (otherwise content-identical files are skipped
and the file-in-use path never executes), launch it, and re-run the silent
install. Expected: exit 0, the running copy terminated, the payload binary
in place. Without the `PrepareToInstall` termination step this fails with
exit code 5, because MiniBook Toolkit redefines window close as back-to-tray and
the Restart Manager's message-based close is a no-op against it — there is
no graceful close path for this application, only crash-safe termination.

**Hardware-service validation is separate and elevated.** Installing the
application must never create the service. In the sacrificial environment,
open Settings → Hardware, use the explicit deploy button, approve one UAC
prompt, and verify: SCM service `minibook-toolkit-hw` runs the staged image
`%ProgramData%\minibook-toolkit\bin\minibook-toolkit-hw.exe` (not the install
copy), the pipe is reachable, any staged legacy `power-mode-hw` registration
is removed, and the removal button restores a clean no-service state. These
checks require interactive administrator consent and must not be folded into
silent installer validation.

Since 0.18.0 the deploy button also bootstraps prerequisites. Validate the
two branches separately in the sacrificial environment whenever possible:
with PawnIO absent exactly one pinned installer execution must be followed
by SCM/device verification; with a supported PawnIO 2.x already present the
installer must not execute at all. Do not uninstall the shared PawnIO driver
on the production machine merely to exercise the absent-driver branch — use
a VM or sacrificial account/machine for that validation.

## 6. Documented-release checklist

- `README.md` synchronized with the implementation (features, limitations,
  screenshots in `docs/screenshots/`).
- `AGENT_LOG.md` carries the round's externally observable measurements and
  the important engineering decisions.
- `LICENSE` present, MIT, correct copyright line.
- No `target/` paths or machine-private data in any committed file.
- SHA-256 of the installer recorded for the release notes:

```powershell
(Get-FileHash target\installer\minibook-toolkit-x.y.z-setup.exe -Algorithm SHA256).Hash
```

## 7. Git

Local commits only; remote creation and pushing are handled by the team
lead. Suggested split: version bump, feature/documentation commits, then the
installer script plus release docs as the final release-preparation commit.
