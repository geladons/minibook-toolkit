# MiniBook Toolkit 0.18.0

This update removes the biggest first-run hardware-setup gap: the optional hardware service can now provision its verified prerequisites through the product itself. One Deploy click downloads pinned upstream artifacts without elevation, verifies them, asks for one UAC consent, installs only missing prerequisites and starts the matching service.

## Hardware service bootstrap

- Downloads exactly two pinned upstream artifacts when needed: PawnIO `2.2.0` and signed PawnIO modules `0.2.12`; SHA-256 constants are in `src/hwbootstrap.rs`.
- Extracts only `IntelMSR.bin`, `LpcACPIEC.bin` and the upstream `COPYING` notice from the signed-module archive.
- Treats the user-local staging directory as hostile input inside the elevated helper: paths, links, sizes and payload hashes are revalidated before use.
- Installs PawnIO only when its driver service is absent. An existing PawnIO installation is never upgraded, downgraded, repaired or removed by MiniBook Toolkit.
- Supports offline/manual preparation: exact hash-matching files can be placed in `%TEMP%\minibook-toolkit-pawnio-bootstrap` and are reused.
- Verifies completion independently through SCM state, final module hashes, exact service/protocol identity and a capabilities roundtrip instead of trusting elevated-helper output.
- Adds a Settings → Hardware **Repair/update service** path and a version-mismatch warning when the running service belongs to another Toolkit version.

## First-run and usability fixes

- The first-run wizard more clearly ends at the system-tray explanation.
- ThrottleStop settings include the supported winget installation command and explain the manual-install path override.
- Display-off controls explain that moving the mouse or pressing a key wakes the display.
- The floating widget has a visible **Open** action for the quick panel.

## Security and deployment hardening

- Privileged state paths reject reparse-point redirection and refuse pre-created user-owned `%ProgramData%\minibook-toolkit` objects instead of hardening them as security theatre.
- Elevated helper processes use a safe System32 working directory rather than inheriting a user-writable one.
- Machine-state atomic writes no longer follow pre-existing temporary-file objects.
- Uninstall wording now states explicitly that the shared PawnIO driver and pinned modules are not removed.

## Validation

- 497/497 Windows tests passed.
- Linux-target compile check passed.
- The release binaries carry FileVersion/ProductVersion `0.18.0`.
- Live one-UAC validation updated the real machine-wide service to 0.18.0: SCM running, runtime-binary hash matched the release build, both pinned module hashes matched, and IPC reported all three prerequisite capabilities available. PawnIO was already installed, so the installer correctly was not executed in that run.
- The exact installer artifact below was tested over a running copy of the app: exit 0, the old process was terminated, both installed executables matched the release hashes and the updated app restarted successfully.

## Windows installer

`minibook-toolkit-0.18.0-setup.exe` (4,308,549 bytes)

SHA-256: `C9A7ED06A0E7802A67CCF45D617C7FD57B3DC6985DA1779AE47700861FC3F4C4`

The installer is unsigned, so SmartScreen may warn. It installs only for the current user and does not itself install the hardware service.
