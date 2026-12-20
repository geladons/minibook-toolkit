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
- Switches power mode in one click; latency-sensitive Windows power calls run in-process and off the UI thread.
- Offers two independent, persistent power toggles in the tray menu and in the widget's compact second row:
  - **Agent mode** — the system never sleeps: neither on idle nor when the laptop lid is closed. GUI applications and agents keep working; the display is still allowed to power off, which is a power-saving feature, not a bug.
  - **Keep screen on** — the display never powers down on idle. No persistent system settings are written for this toggle at all.
- **Turn off display now** menu item and widget chip: blanks the monitor immediately while everything keeps running.
- Provides an optional frameless floating widget with three mode buttons. It can be dragged, hidden with its close button or a double-click, and remembers its position in the TOML config. The widget does not consume a taskbar slot and uses normal window z-order by default; `widget_always_on_top` is available for users who explicitly want it above other windows.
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

`Normal` remains a Balanced clone and is a rollback/reference profile. Eco and Max are customized through documented `powercfg` settings. In particular, Eco disables processor boost (`PERFBOOSTMODE = 0`) and Max enables aggressive boost (`PERFBOOSTMODE = 2`). Both AC and DC setting branches are written. These scheme-content writes are performed only when a scheme is missing or its GUID does not match the GUID recorded in the power-mode config; normal startup and normal mode switching do not rewrite the schemes.

Windows has two related but distinct power controls:

1. the legacy active power scheme, and
2. the modern Windows 11 **Power mode** overlay shown in Settings → System → Power & battery.

Mode switching updates both. The legacy scheme is activated in-process through `PowerSetActiveScheme` from `powrprof.dll` (with a hidden `powercfg /setactive` fallback), and the overlay is written through `PowerSetUserConfiguredACPowerMode` and `PowerSetUserConfiguredDCPowerMode` so AC and battery behavior remain consistent:

| power-mode | legacy scheme | Windows 11 overlay |
|---|---|---|
| Eco | `PowerMode Eco` | Best power efficiency (`961cc777-2547-4f9d-8174-7d86181b8a7a`) |
| Normal | `PowerMode Normal` | Balanced (`00000000-0000-0000-0000-000000000000`) |
| Max | `PowerMode Max` | Best performance (`ded574b5-45a0-4f42-8737-46345c09c238`) |

The `powrprof` entry points are resolved at runtime with `LoadLibraryA`/`GetProcAddress`; no driver, service, MSR access, administrator elevation, `windows-sys` dependency or bundled Microsoft code is used. Switch execution is moved to a short-lived worker thread so the tray and widget remain responsive while the Windows power service processes the call. Any remaining console subprocesses (`powercfg`, hook shells) are spawned with the Win32 `CREATE_NO_WINDOW` flag, preventing console-window flicker from the GUI process.

The machine-specific verification measurements are in [`AGENT_LOG.md`](AGENT_LOG.md).

### Agent mode and keep screen on (Windows)

The two toggles are orthogonal to the three power modes and to each other. Both are stored in the config file and re-asserted at every application start.

**Agent mode** combines two mechanisms:

1. `SetThreadExecutionState` with `ES_CONTINUOUS | ES_SYSTEM_REQUIRED | ES_AWAYMODE_REQUIRED`, applied on the application's long-lived UI thread. Execution-state is per-thread state, so applying it from one of the short-lived power workers would silently lose the assertion when the worker exits; the process-lifetime placement is deliberate. The assertion is dynamic: Windows releases it automatically when the process exits, even on a crash, so nothing can leak. `ES_SYSTEM_REQUIRED` prevents idle sleep. Away mode is best-effort semantics for externally initiated sleep (screen off, system keeps running); it cannot be validated remotely and is documented as such.
2. Persistent `LIDACTION = 0` ("do nothing") writes in the hidden `SUB_BUTTONS` power subgroup, because lid close is a hardware button that execution-state cannot intercept. The values are written for AC and DC into all three `PowerMode *` schemes — so the behavior survives mode switches — plus a foreign active scheme if one is in use. Before the first write, the original per-scheme values are captured into the config (`windows.agent_lid_backup`); disabling the toggle writes them back and clears the backup. Backup entries are never overwritten once captured, so a crash anywhere in the sequence cannot mistake the application's own zeros for user data; startup convergence completes or re-applies whatever state the config describes. The writes go through `powercfg` on worker threads with `CREATE_NO_WINDOW`, and the active scheme is re-asserted afterwards so the change applies immediately.

**Keep screen on** is purely `SetThreadExecutionState` with `ES_DISPLAY_REQUIRED` added (plus `ES_SYSTEM_REQUIRED`, because a sleeping machine cannot keep its display on). No persistent power settings are written and nothing needs restoration.

**Turn off display now** broadcasts `WM_SYSCOMMAND`/`SC_MONITORPOWER` with lparam 2 — the documented immediate display power-off — without sleeping the system.

The validation machine is a classic S3 (`Standby (S3)`) system; `Standby (S0 Low Power Idle)` is not supported by its firmware, so no Modern Standby semantics apply. The behavioral validation chain (display idle-timeout experiments with power-setting notification monitoring) is recorded in `AGENT_LOG.md`.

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
- runtime-bound Win32 `powrprof` FFI on Windows for power-scheme and overlay activation; implemented with `std`/`core` FFI and no extra crate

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
widget_always_on_top = false
widget_x = 120.0
widget_y = 80.0
agent_mode = false
keep_screen_on = false

[windows]
eco_scheme = "..."
normal_scheme = "..."
max_scheme = "..."
# Populated automatically while agent mode is active; original lid close
# actions awaiting restore. Normally absent/empty.
# [windows.agent_lid_backup]
# 05923c5a-.... = [1, 1]

[hooks]
on_eco = "C:\\Tools\\quiet-profile.cmd"
on_normal = ""
on_max = "C:\\Tools\\cooling-profile.cmd high"
```

Hooks are optional user-controlled shell commands executed after a successful mode switch. They are the extension point for OEM tools or advanced utilities; power-mode itself intentionally does not use drivers or undocumented hardware access. On Windows the hook shell is started with `CREATE_NO_WINDOW`, so a hook does not open a flashing console window.

Invalid TOML is not silently ignored: it is moved aside as `config.toml.bad` and defaults are used.

### Using hooks with ThrottleStop

ThrottleStop is a separate freeware utility, not open-source software. It is therefore not bundled, copied, decompiled or reimplemented in this clean-room MIT repository. The supported integration boundary is simple: install ThrottleStop yourself, keep its configuration in its own `ThrottleStop.ini`, and let power-mode start or stop that separate installation through hooks if you want mode-dependent behavior.

Example (adapt the path and choose the modes yourself):

```toml
[hooks]
# Start the user's separate ThrottleStop installation when Eco is selected.
on_eco = "start \"\" \"C:\\Tools\\ThrottleStop\\ThrottleStop.exe\""

# Stop it in the other modes. `exit /b 0` makes an already-absent process
# a no-op instead of a hook failure.
on_normal = "taskkill /IM ThrottleStop.exe /F >nul 2>&1 & exit /b 0"
on_max = "taskkill /IM ThrottleStop.exe /F >nul 2>&1 & exit /b 0"
```

Notes:

- This is only an example of process orchestration, not a recommended thermal or voltage profile.
- Enable ThrottleStop's own **Start Minimized** option if you do not want its window to appear.
- power-mode does not elevate or bypass UAC. If a particular ThrottleStop setup requires administrative rights, configure that outside power-mode (for example with the official Task Scheduler instructions) and use hooks only where Windows permissions allow them.
- Do not redistribute `ThrottleStop.exe` or its driver files inside this repository or its release artifacts.

## Limitations and known issues

- Windows mode detection outside the three `PowerMode *` schemes is a presentation heuristic. Clicking a mode always performs an explicit switch.
- Agent mode, keep screen on and immediate display power-off are implemented for Windows. On Linux the toggles are persisted but currently have no effect; logind inhibitor locks are the natural future implementation.
- The physical lid-close path cannot be proven remotely: closing the lid requires someone at the machine. What is proven is that `LIDACTION` becomes 0 in all schemes and that Windows reports no error applying it; the end-to-end lid behavior follows documented `powercfg` semantics. See `AGENT_LOG.md`.
- `ES_AWAYMODE_REQUIRED` is latched without error, but its real-world effect (converting externally initiated sleep into display-off operation) cannot be validated without deliberately sleeping the machine, which is unrecoverable in a remote session.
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

`power-mode` — пользовательская утилита трея для быстрого переключения Eco/Normal/Max. На Windows она переключает и классическую схему питания, и современный ползунок Windows 11 через `powrprof`, без драйверов и прав администратора; оставшиеся `powercfg`/hook-процессы скрыты флагом `CREATE_NO_WINDOW`. На Linux используется `powerprofilesctl`. Два независимых переключателя: **Agent mode** — система не спит ни по простою, ни при закрытии крышки (`SetThreadExecutionState` + persistent `LIDACTION=0` с восстановлением исходных значений при выключении), **Keep screen on** — экран никогда не гаснет; оба сохраняются в конфиге и восстанавливаются при старте. Пункт **Turn off display now** гасит монитор немедленно, не прерывая работу. Виджет не занимает место в таскбаре и по умолчанию не находится поверх окон (`widget_always_on_top` включается вручную). Сборка: `cargo build --release`, запуск: `target\release\power-mode.exe`. Подробности измерений и ограничений — в `AGENT_LOG.md`.

## License

MIT. See [`LICENSE`](LICENSE).
