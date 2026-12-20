# power-mode

A lightweight, user-level Windows and Linux tray utility for switching between three power modes: **Eco**, **Normal** and **Max**.

## Status

Early clean-room implementation (`0.1.0`). Windows is the primary tested platform; the Linux backend is implemented against `power-profiles-daemon` and compile-checked, but has not been run on physical Linux hardware in this workspace.

## What it does

- Shows a mode-colored icon in the system tray:
  - green leaf: Eco,
  - blue balanced strokes: Normal,
  - orange lightning bolt: Max.
- Left-clicking the tray icon opens a menu with the three modes; the detected current mode is checked.
- Switches power mode in one click.
- Provides an optional frameless floating widget with three mode buttons. It can be dragged, hidden with its close button or a double-click, and remembers its position in the TOML config.
- Can start with the operating system at user level:
  - Windows: `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`,
  - Linux: XDG autostart `.desktop` file.
- Works with zero configuration. A TOML file is created for users who want hooks or explicit settings.
- Generates all icons procedurally; there are no third-party image assets.

## How the modes work

### Windows

No driver, service, MSR access or administrator rights are used. On first startup the app idempotently duplicates the stock Balanced power scheme three times:

- `PowerMode Eco`
- `PowerMode Normal`
- `PowerMode Max`

`Normal` remains a Balanced clone and is a rollback/reference profile. Eco and Max are customized through documented `powercfg` settings. In particular, Eco disables processor boost (`PERFBOOSTMODE = 0`) and Max enables aggressive boost (`PERFBOOSTMODE = 2`). Both AC and DC setting branches are written. Switching is a user-level `powercfg /setactive <scheme-guid>` call.

The machine-specific verification measurements are in [`AGENT_LOG.md`](AGENT_LOG.md).

### Linux

The backend calls `powerprofilesctl`:

- Eco → `power-saver`
- Normal → `balanced`
- Max → `performance`

The runtime dependency is `power-profiles-daemon` / `powerprofilesctl`.

## Stack

- Rust, edition 2021
- `tray-icon` / `muda` for the cross-platform tray
- `eframe` / `egui` with the `glow` renderer for the floating widget
- `dirs` and `toml` for platform configuration
- `winreg` on Windows only for the per-user Run key

The release profile uses `opt-level = "z"`, thin LTO, one codegen unit, `panic = "abort"` and symbol stripping. Size is prioritized over peak UI rendering speed because the application is event-driven and computationally trivial.

## Build

### Windows requirements

The project targets `stable-x86_64-pc-windows-gnu` and needs **no Visual Studio**.
It does, however, need a complete enough MinGW binutils set on `PATH`, and this is
a real, easy-to-miss requirement:

1. Install rustup with the GNU toolchain:

   ```powershell
   rustup install stable-x86_64-pc-windows-gnu
   ```

2. **The rustup self-contained MinGW directory is not sufficient by itself.**
   It ships `dlltool.exe`, `ld.exe` and `gcc` but **no `as.exe`**. `dlltool`
   invokes the assembler at runtime while generating the `windows_x86_64_gnu`
   import libraries, so the link step fails on a fresh machine with a
   `dlltool ... CreateProcess` error. You need a full binutils installation —
   the MSYS2 `mingw-w64-x86_64-binutils` package is the canonical source.

   Either install [MSYS2](https://www.msys2.org/) and run
   `pacman -S mingw-w64-x86_64-binutils` (its `C:\msys64\mingw64\bin` then
   contains everything needed), **or** use the repository script, which
   downloads the exact same packages directly from `repo.msys2.org` without an
   MSYS2 installation and extracts them into the gitignored `target\tools\`:

   ```powershell
   powershell -ExecutionPolicy Bypass -File scripts\setup-windows-build.ps1
   ```

   The script uses only Windows' built-in `tar.exe` (which reads the
   zstd-compressed pacman packages) and caches the downloaded packages, so
   re-running it is cheap. It is exactly the setup used on the development
   machine; the precise package versions and runtime DLL dependency analysis
   are recorded in `AGENT_LOG.md`.

3. Build with both cargo and the binutils on `PATH`:

   ```powershell
   $env:PATH = "$env:USERPROFILE\.cargo\bin;" +
     "$PWD\target\tools\msys2-binutils\extracted\mingw64\bin;" +
     $env:PATH
   cargo build --release
   ```

   With a full MSYS2 installation, use `C:\msys64\mingw64\bin` instead of the
   `target\tools\...` path. Any shell that already resolves `as.exe`/`dlltool.exe`
   needs nothing but:

   ```powershell
   cargo build --release
   ```

The single executable is:

```text
target\release\power-mode.exe
```

### Linux compile check

```bash
rustup target add x86_64-unknown-linux-gnu
cargo check --target x86_64-unknown-linux-gnu
```

Native Linux GUI builds may additionally require system development libraries required by the platform stack. The crate selects the pure-Rust KSNI tray backend so GTK development libraries are not required by `tray-icon` itself.

## Run

```powershell
.\target\release\power-mode.exe
```

The application is a tray process. It does not require a terminal or administrator elevation.

## Tests and asset generation

```powershell
cargo test
cargo run --release --example generate_icons
```

The example regenerates the PNG files in `assets/` from the same vector geometry used at runtime.

## Configuration

The default config path follows the platform configuration convention. On Windows it is normally:

```text
%APPDATA%\power-mode\config.toml
```

Example:

```toml
schema_version = 1
autostart = true
show_widget = false
widget_x = 120.0
widget_y = 80.0

[windows]
eco_scheme = "..."
normal_scheme = "..."
max_scheme = "..."

[hooks]
on_eco = "C:\\Tools\\quiet-profile.cmd"
on_normal = ""
on_max = "C:\\Tools\\cooling-profile.cmd high"
```

Hooks are optional user-controlled shell commands executed after a successful mode switch. They are the extension point for OEM tools or advanced utilities; power-mode itself intentionally does not use drivers or undocumented hardware access.

Invalid TOML is not silently ignored: it is moved aside as `config.toml.bad` and defaults are used.

## Limitations and known issues

- Windows mode detection outside the three `PowerMode *` schemes is a presentation heuristic. Clicking a mode always performs an explicit switch.
- Linux has compile coverage but no runtime hardware validation in this workspace.
- The autostart-after-relogin path is created and inspectable, but a full reboot/relogin validation was not part of the development-machine test unless explicitly noted in `AGENT_LOG.md`.
- The floating widget uses an OpenGL (`glow`) window. Very old or broken OpenGL drivers may prevent it from opening; the tray remains the primary interface.
- Measured idle memory on the Windows validation machine was marginal: 50.09 MiB private memory (82.8 MiB working set), slightly above the strict 50 MiB product target even though idle CPU measured zero. This is documented transparently in `AGENT_LOG.md`.

## Roadmap

- Runtime validation on one or more Linux distributions.
- Optional native Windows notifications for failed switches.
- More detailed power/battery statistics without compromising the idle-resource budget.
- Optional localization.

## Русский раздел

`power-mode` — пользовательская утилита трея для быстрого переключения Eco/Normal/Max. На Windows она использует только `powercfg`, без драйверов и прав администратора; на Linux — `powerprofilesctl`. Сборка: `cargo build --release`, запуск: `target\release\power-mode.exe`. Подробности измерений и ограничений — в `AGENT_LOG.md`.

## License

MIT. See [`LICENSE`](LICENSE).
