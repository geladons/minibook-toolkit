# power-mode

A lightweight, user-level Windows and Linux tray utility for switching between three power modes: **Eco**, **Normal** and **Max**.

## Status

Clean-room implementation (`0.6.0`). Windows is the primary tested platform; the Linux backend is implemented against `power-profiles-daemon` and compile-checked, but has not been run on physical Linux hardware in this workspace.

## What it does

- Shows a mode-colored icon in the system tray:
  - green leaf: Eco,
  - blue balanced strokes: Normal,
  - orange lightning bolt: Max.
- **Left-clicking the tray icon opens a flyout panel** anchored to the tray edge (EarTrumpet-style, positioned through the documented `Shell_NotifyIconGetRect`): three mode cards with the effective state highlighted, a live battery + CPU status line (updated at most 1–2 Hz and only while the panel is visible), quick switches for Agent mode and Keep screen on, and buttons for Settings, Widget and Display off. The panel closes on focus loss, Escape or a repeated tray click. **Right-clicking keeps the classic menu** as the power-user fallback — and as the fully screen-reader-accessible path, because Windows renders native menus accessibly by itself.
- Tracks the machine honestly: an external power-scheme change (another tool, Windows itself) is detected within about two seconds through the documented registry notification on the power-schemes key, and every surface shows the *effective* state — effective overlay plus energy-saver engagement — not merely the last click.
- Switches power mode in one click; latency-sensitive Windows power calls run in-process and off the UI thread.
- Offers two independent, persistent power toggles in the tray menu, in the panel and in the widget's compact second row:
  - **Agent mode** — the system never sleeps: neither on idle nor when the laptop lid is closed. GUI applications and agents keep working; the display is still allowed to power off, which is a power-saving feature, not a bug.
  - **Keep screen on** — the display never powers down on idle. No persistent system settings are written for this toggle at all.
- **Turn off display now** menu item, panel button and widget chip: blanks the monitor immediately while everything keeps running.
- A full **settings window** (no TOML editing required): autostart, language, per-mode energy-saver and brightness preferences, power-button action, agent/display toggles, widget options, ThrottleStop companion status, a hooks editor and the about box. Changes apply instantly and are written to the config; hand-editing the TOML alongside is supported — the file is watched and re-read live.
- **English and Russian UI** with automatic system-locale detection and a manual override in settings. Cyrillic renders through the system Segoe UI font, which is already on every Windows machine.
- Manages the Windows **power button action**: Do nothing, Display off, Sleep, Shut down, or System default — with the same capture-originals-first crash-safety choreography as agent mode.
- Optionally configures an existing **ThrottleStop** installation for invisible start. ThrottleStop is never downloaded or bundled; the configuration of the user's own install requires one consented UAC elevation per run.
- Provides an optional frameless floating widget with three mode buttons. It can be dragged by any point of its background plate, hidden with its close button or a double-click, and remembers its position in the TOML config. The widget does not consume a taskbar slot and uses normal window z-order by default; `widget_always_on_top` is available for users who explicitly want it above other windows. The widget's controls are exposed to screen readers through accesskit (measured UIA tree: window plus all buttons).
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

### Power button action (Windows)

The tray Settings submenu manages what Windows does when the physical power button is pressed (`PBUTTONACTION` in the hidden `SUB_BUTTONS` power subgroup): **System default**, **Do nothing** (0), **Display off** (4), **Sleep** (1) or **Shut down** (3). The chosen action is written to the AC and DC branches of all three `PowerMode *` schemes, so the behavior survives mode switches, and the active scheme is re-asserted so the change applies immediately.

Userspace cannot intercept the button press itself; the product manages only the documented power-manager action that follows it. Multi-click or press-pattern behavior is impossible on Windows, and a long press remains firmware/EC force-off no matter what is configured.

`System default` is not a hard-coded index: it is a restore/unmanaged state. Before the first managed write the original per-scheme AC/DC values are captured into `windows.power_button_backup` in the config (never overwritten once captured), and selecting System default writes them back. The backup is cleared only after a successful restore, and startup convergence completes an interrupted restore — the same crash-safety choreography as agent mode's lid handling. Schemes whose originals cannot be read are never written.

### ThrottleStop companion (Windows)

ThrottleStop is a separate freeware utility by TechPowerUp. It is not open-source, so this clean-room MIT repository never downloads, bundles, copies or reimplements it. What power-mode offers is configuration of an installation the user already has: tray → Settings → **Configure ThrottleStop for invisible start** sets the "Start minimized" and "Minimize on close" options in the user's own `ThrottleStop.ini`, so subsequent starts show no window and no taskbar button — only the tray icon — and closing the window minimizes instead of exiting.

Facts and boundaries:

- The options live in bit `0x80` ("Start minimized") and bit `0x800` ("Minimize on close") of the hexadecimal `Options1..Options4` masks in `ThrottleStop.ini`. This mapping was validated against **ThrottleStop 9.7** only, both statically and behaviorally (the validation evidence is in `AGENT_LOG.md`); the constants are parametrized in `src/throttlestop.rs` so a future ThrottleStop version can be revalidated and adjusted.
- ThrottleStop rewrites its ini when it exits, so editing the file while it runs is unreliable. The companion therefore performs a stop → patch → restart cycle and keeps a sibling backup copy of the pre-patch ini. When the bits are already correct the file is not rewritten (`changed=false`), but the restart still happens so the end state is uniform.
- ThrottleStop normally runs **elevated**. An ordinary power-mode process cannot stop or restart it reliably, so the operation is delegated to a short-lived copy of the same power-mode binary launched with ShellExecute `runas` — one interactive UAC consent per run, no UAC bypass, no service, no token manipulation. power-mode itself still needs no elevation for anything else.
- Detection scans the per-user winget package layout (`%LOCALAPPDATA%\Microsoft\WinGet\Packages\TechPowerUp.ThrottleStop_*`); other install locations can be set explicitly with `windows.throttlestop_path` in the config.
- Do not redistribute `ThrottleStop.exe` or its driver files inside this repository or its release artifacts.

### Energy saver synchronization (Windows)

Windows 11 has a system **energy saver** (the Quick Settings tile, successor of battery saver) that is independent from both the legacy scheme and the Power mode overlay. power-mode synchronizes it with the three modes: switching into **Eco turns energy saver on**, switching into **Max turns it off**, and **Normal does not manage it at all**. The preference is configurable per mode (`[modes.eco]`/`[modes.normal]`/`[modes.max]`, `es_preference = "on" | "off" | "none"`).

Semantics and boundaries, honestly:

- The preference is applied **exactly once per successful mode switch**. There is no continuous enforcement loop: a manual energy-saver flip by the user afterwards is never overwritten until the next mode switch. power-mode does not fight the user.
- When Microsoft's documented group policy "Enable Energy Saver to Always Be On" (`HKLM\Software\Policies\Microsoft\Power\EnergySaver`, `EnableEnergySaver`) is in force, the write is skipped deliberately and the fact is logged, because user-level writes are meaningless under that policy.
- Every application is logged with its before-state read back through three independent channels, so the log shows what the system actually did rather than what the write hoped for.

The write path uses an **undocumented** Windows Notification Facility state publication (`ntdll!RtlPublishWnfStateData` on state name `0x41C6013DA3BC3075`, payload u32 LE 1 = on / 2 = off) — the same mechanism the Windows Quick Settings tile performs and the same interoperability fact the production G-Helper application relies on in the field. No third-party code was copied; the state name and payload encoding are system interoperability facts. Because the API is undocumented it may change in a future Windows build; the failure mode is benign (a logged non-zero NTSTATUS, every other feature unaffected). The read channels and full risk analysis are documented in `src/energysaver.rs` and `AGENT_LOG.md`.

Linux has no system energy-saver surface; the preference is parsed but inert there.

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
   are recorded in `AGENT_LOG.md`. The script also compiles the tiny
   passthrough preprocessor shim (`scripts/rcpp-shim.rs`) that GNU `windres`
   needs on a machine without a C compiler so the Windows version resource
   (file properties → Details) can be embedded; without it the build still
   succeeds, just without version metadata.

3. Build with both cargo and the binutils on `PATH`:

   ```powershell
   $env:PATH = "$PWD\target\tools\rcpp-shim;" +
     "$env:USERPROFILE\.cargo\bin;" +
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
power_button_action = "system_default"

# Per-mode energy-saver synchronization. Defaults shown; "none" means the
# mode never touches the system energy saver.
[modes.eco]
es_preference = "on"

[modes.normal]
es_preference = "none"

[modes.max]
es_preference = "off"

[windows]
eco_scheme = "..."
normal_scheme = "..."
max_scheme = "..."
# Optional explicit path to ThrottleStop.exe when it is not installed in the
# per-user winget package layout. Detection override only; never bundled.
# throttlestop_path = "C:\\Tools\\ThrottleStop\\ThrottleStop.exe"
# Populated automatically while agent mode is active; original lid close
# actions awaiting restore. Normally absent/empty.
# [windows.agent_lid_backup]
# 05923c5a-.... = [1, 1]
# Same idea for the managed power button action.
# [windows.power_button_backup]
# 05923c5a-.... = [4, 1]

[hooks]
on_eco = "C:\\Tools\\quiet-profile.cmd"
on_normal = ""
on_max = "C:\\Tools\\cooling-profile.cmd high"
```

Hooks are optional user-controlled shell commands executed after a successful mode switch. They are the extension point for OEM tools or advanced utilities; power-mode itself intentionally does not use drivers or undocumented hardware access. On Windows the hook shell is started with `CREATE_NO_WINDOW`, so a hook does not open a flashing console window.

Invalid TOML is not silently ignored: it is moved aside as `config.toml.bad` and defaults are used.

### Using hooks with ThrottleStop

The companion described above covers the common case — making an existing ThrottleStop install start invisibly. Mode-dependent process orchestration remains available through hooks if you want it: install ThrottleStop yourself, keep its configuration in its own `ThrottleStop.ini`, and let power-mode start or stop that separate installation when modes change.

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
- Hooks run unelevated like power-mode itself. Starting or killing an elevated ThrottleStop from a hook is limited by Windows permissions; the companion's consented elevated helper exists precisely because of that boundary. For unattended elevation, use the official Task Scheduler instructions outside power-mode.

## Limitations and known issues

- Windows mode detection outside the three `PowerMode *` schemes is a presentation heuristic. Clicking a mode always performs an explicit switch.
- Agent mode, keep screen on and immediate display power-off are implemented for Windows. On Linux the toggles are persisted but currently have no effect; logind inhibitor locks are the natural future implementation.
- The physical lid-close path cannot be proven remotely: closing the lid requires someone at the machine. What is proven is that `LIDACTION` becomes 0 in all schemes and that Windows reports no error applying it; the end-to-end lid behavior follows documented `powercfg` semantics. See `AGENT_LOG.md`.
- `ES_AWAYMODE_REQUIRED` is latched without error, but its real-world effect (converting externally initiated sleep into display-off operation) cannot be validated without deliberately sleeping the machine, which is unrecoverable in a remote session.
- The physical power button cannot be pressed in a remote validation session. What is proven is the externally read back `PBUTTONACTION` setting for every supported value in every PowerMode scheme; actual press behavior follows documented Windows semantics, and long press remains firmware/EC force-off regardless of configuration.
- The power button action and the ThrottleStop companion are Windows features; their menu items are disabled on Linux. On Linux the power button is owned by systemd-logind (`HandlePowerKey` in `/etc/systemd/logind.conf`), which requires editing a system configuration file as root — outside this utility's user-level scope by design.
- The ThrottleStop companion's ini bit mapping is validated against ThrottleStop 9.7 only and must be revalidated before use with other versions. It requires one interactive UAC consent per run and cannot operate unattended. Auto-detection covers the per-user winget package layout; other install locations need `windows.throttlestop_path`.
- Linux has compile coverage but no runtime hardware validation in this workspace.
- The autostart-after-relogin path is created and inspectable, but a full reboot/relogin validation was not part of the development-machine test unless explicitly noted in `AGENT_LOG.md`.
- The floating widget uses an OpenGL (`glow`) window. Very old or broken OpenGL drivers may prevent it from opening; the tray remains the primary interface. On this Windows/winit combination the initial window size and position requested through the viewport builder are dropped at creation; power-mode re-asserts both after startup, which is verified empirically but may interact with unusual multi-monitor DPI setups.
- Energy-saver synchronization writes through an undocumented WNF state publication. It is the same mechanism the Quick Settings tile performs and is field-proven by G-Helper, but Microsoft may change it without notice; a failure is logged and never breaks mode switching itself. The documented `GetSystemPowerStatus` `SystemStatusFlag` does not reflect modern energy-saver engagement on AC power (measured on the validation machine), so the product reads the registry override and the kernel effective-state channel instead.
- The energy-saver effect of Eco depends on the machine's own energy-saver configuration (brightness weight, etc.); power-mode only flips the system state, it does not define what energy saver does.
- Measured idle memory on the Windows validation machine was marginal: 50.09 MiB private memory (82.8 MiB working set), slightly above the strict 50 MiB product target even though idle CPU measured zero. This is documented transparently in `AGENT_LOG.md`.
- Accessibility is deliberately layered: the widget exposes its full control tree to screen readers through accesskit (measured), while the flyout panel and settings window are egui *child viewports*, for which eframe 0.38 initializes no accessibility adapter at all (`init_accesskit` runs for the root viewport only — verified in the framework source). Every panel and settings function is therefore duplicated in the native tray menu, which Windows itself renders accessibly; screen-reader users lose no functionality, only the custom-window presentation.
- The PowerMode schemes are faithful custom copies, not byte-identical clones of stock Windows schemes (stock Balanced for example keeps a different brightness); an external switch to a foreign scheme is shown honestly as a custom state.

## Roadmap

- Runtime validation on one or more Linux distributions.
- Optional native Windows notifications for failed switches.
- More detailed power/battery statistics without compromising the idle-resource budget.
- Further UI languages (the localization infrastructure is data-driven).

## Русский раздел

`power-mode` — пользовательская утилита трея для быстрого переключения Eco/Normal/Max. Левый клик по иконке открывает **флаяут-панель** у трея: карточки трёх режимов с подсветкой эффективного состояния, живая строка батареи и CPU, быстрые тумблеры, кнопки настроек и виджета; правый клик — классическое меню. Полное **окно настроек** избавляет от правки TOML (хотя ручная правка поддерживается — файл отслеживается и перечитывается на живую). Интерфейс на русском и английском с автоопределением системной локали. На Windows утилита переключает и классическую схему питания, и современный ползунок Windows 11 через `powrprof`, без драйверов и прав администратора; оставшиеся `powercfg`/hook-процессы скрыты флагом `CREATE_NO_WINDOW`. На Linux используется `powerprofilesctl`. Два независимых переключателя: **Агент-режим** — система не спит ни по простою, ни при закрытии крышки (`SetThreadExecutionState` + persistent `LIDACTION=0` и `STANDBYIDLE=0` с восстановлением исходных значений при выключении), **Keep screen on** — экран никогда не гаснет; оба сохраняются в конфиге и восстанавливаются при старте. Кнопка **выключения экрана** гасит монитор немедленно, не прерывая работу. Секция **Кнопка питания** управляет действием кнопки питания Windows с тем же протоколом capture-backup-restore, что и у крышки; перехват самого нажатия невозможен в userspace — управляется только документированное действие power manager. Секция **ThrottleStop** настраивает уже установленный пользователем ThrottleStop на невидимый запуск (биты `0x80`/`0x800` масок `Options1..4`, проверено на ThrottleStop 9.7); сам ThrottleStop никогда не скачивается и не распространяется, а операция выполняется короткоживущим elevated-хелпером через ShellExecute `runas` — одно интерактивное согласие UAC на запуск, без обходов UAC. Виджет не занимает место в таскбаре, перетаскивается за любую точку фона и по умолчанию не находится поверх окон (`widget_always_on_top` включается вручную). Переключение режимов также синхронизирует системное энергосбережение Windows 11: **Eco** включает его, **Max** выключает, **Normal** не трогает вовсе; применение происходит один раз при успешном переключении режима и никогда не перезаписывает ручной выбор пользователя до следующего переключения (настройка — `es_preference` в `[modes.*]`). Запись использует недокументированный WNF-механизм — тот же, что и плитка быстрых настроек Windows; риски и каналы чтения документированы в `AGENT_LOG.md`. Сборка: `cargo build --release`, запуск: `target\release\power-mode.exe`. Подробности измерений и ограничений — в `AGENT_LOG.md`.

## License

MIT. See [`LICENSE`](LICENSE).
