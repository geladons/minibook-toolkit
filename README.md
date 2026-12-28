# MiniBook Toolkit

[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)
[![Platform: Windows · Linux](https://img.shields.io/badge/platform-Windows%20%C2%B7%20Linux-lightgrey.svg)](#status)
[![Rust: edition 2021](https://img.shields.io/badge/rust-edition%202021-orange.svg)](#stack)

A lightweight, user-level Windows and Linux tray utility built for the **CHUWI MiniBook X** — power modes, sleep-drain forensics, display and hardware care — that also works on other PCs as a general **Eco** / **Normal** / **Max** power-mode switcher.

## Status

Clean-room implementation (`0.17.2`). Windows is the primary tested platform; the Linux backend is implemented against `power-profiles-daemon` and compile-checked, but has not been run on physical Linux hardware in this workspace.

## Screenshots

The one-shot first-run wizard introduces the product honestly, scans the machine read-only, and offers only explicit next actions:

![first-run wizard](docs/screenshots/onboarding.png)

The flyout panel (left-click the tray icon) and the optional floating widget, with aligned live telemetry and the same mode-card interaction language:

![flyout panel](docs/screenshots/panel.png)
![floating widget](docs/screenshots/widget.png)

The settings window — power button and lid close actions with independent plugged-in/battery branches, and the display-item customization:

![power button and lid settings](docs/screenshots/settings-powerbutton.png)
![panel and widget settings](docs/screenshots/settings-panelwidget.png)

The round-11 before-polish captures are preserved beside these files as `*-before.png` for review comparison. The screenshots above are **historical** (pre-round-26 UI): the settings window's rail, Overview and Display pages and the panel's sleep card have been reworked since — the text below describes the current UI.

## What it does

- Shows a mode-colored icon in the system tray:
  - green leaf: Eco,
  - blue balanced strokes: Normal,
  - orange lightning bolt: Max.
- **Left-clicking the tray icon opens a flyout panel** anchored to the tray edge (EarTrumpet-style, positioned through the documented `Shell_NotifyIconGetRect`): three mode cards with the effective state highlighted, a live battery + CPU status line (updated at most 1–2 Hz and only while the panel is visible), quick switches for Agent mode and Keep screen on, and buttons for Settings, Widget and Display off. The panel closes on focus loss, Escape or a repeated tray click. **Right-clicking keeps the classic menu** as the power-user fallback — and as the fully screen-reader-accessible path, because Windows renders native menus accessibly by itself. On short, wide displays the flyout moves controls and telemetry into two columns at the current Windows text scale. On smaller work areas, overflow scrolls. Settings and first run also fit the usable desktop.
- The live status line can show **battery percent, charge/discharge power in watts, remaining-runtime estimate, CPU load and CPU frequency** — every item individually toggleable in settings (Panel and widget → "Shown in panel and widget"), so users disable clutter, not features. The watts reading is the battery firmware's own estimate (documented `SYSTEM_BATTERY_STATE.Rate`), displayed with honest sign handling and hidden entirely when the firmware reports nothing — see the measurement caveats in the limitations section.
- Tracks the machine honestly: an external power-scheme change (another tool, Windows itself) is detected within about two seconds through the documented registry notification on the power-schemes key, and every surface shows the *effective* state — effective overlay plus energy-saver engagement — not merely the last click.
- Switches power mode in one click; latency-sensitive Windows power calls run in-process and off the UI thread.
- Offers two independent, persistent power toggles in the tray menu, in the panel and in the widget's compact second row:
  - **Agent mode** — the system never sleeps: neither on idle nor when the laptop lid is closed. GUI applications and agents keep working; the display is still allowed to power off, which is a power-saving feature, not a bug.
  - **Keep screen on** — the display never powers down on idle. No persistent system settings are written for this toggle at all.
- **Turn off display now** menu item, panel button and widget chip: blanks the monitor immediately while everything keeps running.
- A full **settings window** (no TOML editing required): autostart, language, per-mode energy-saver and brightness preferences, power-button and lid-close actions, the Sleep/Battery guardian and remediation surface, agent/display toggles, widget options and the display-item customization, ThrottleStop companion status, a hooks editor and the about box. Changes apply instantly and are written to the config; hand-editing the TOML alongside is supported — the file is watched and re-read live.
- **English and Russian UI** with automatic system-locale detection and a manual override in settings. Cyrillic renders through the system Segoe UI font, which is already on every Windows machine.
- Manages the Windows **power button action** — Do nothing, Display off, Sleep, Hibernate, Shut down, or System default — with independent plugged-in/battery branches, mirroring Windows' own power-options granularity, and the same capture-originals-first crash-safety choreography as agent mode.
- Manages the Windows **lid close action** the same way (per-branch, minus Display off — powercfg rejects that index for the lid, measured on Windows 11 26H2), plus **custom lid-close behaviors** Windows cannot do at all: cycle power modes, switch to a chosen mode, run a user command, or turn the display off — implemented on the documented `GUID_LIDSWITCH_STATE_CHANGE` notification while the app is running.
- Adds a detection-driven **Sleep/Battery Guardian**: append-only sleep-drain forensics, optional wake-timer escalation from long sleep into hibernation, honest capability-aware remediation with exact rollback, and detailed `powercfg` report generation. It uses sleep-state capabilities rather than laptop-model hardcoding.
- Optionally configures an existing **ThrottleStop** installation for invisible start. ThrottleStop is never downloaded or bundled; the configuration of the user's own install requires one consented UAC elevation per run.
- Provides an optional frameless floating widget with three mode buttons. It can be dragged by any point of its background plate, hidden with its close button or a double-click, and remembers its position in the TOML config. The widget does not consume a taskbar slot and uses normal window z-order by default; `widget_always_on_top` is available for users who explicitly want it above other windows. The widget's controls are exposed to screen readers through accesskit (measured UIA tree: window plus all buttons).
- Can start with the operating system at user level:
  - Windows: `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`,
  - Linux: XDG autostart `.desktop` file.
- Works with zero configuration. A TOML file is created for users who want hooks or explicit settings.
- A one-shot **first-run onboarding wizard** welcomes genuinely fresh installs, scans the machine live, explains hardware support and sleep-model findings without pretending certainty, and points the user at the relevant settings. It is skippable, never reappears after completion or skip, and can be reopened deliberately from Settings → About. Upgraded power-mode installations do not see it as a fake "first run".
- **Per-app power automation** (opt-in, off by default): user-defined rules map the foreground application's executable name to a power mode — "game.exe in front → Max". The contract is deliberately strict and spelled out in the settings text itself: automation acts only through explicit rules (never guesses), acts on foreground *transitions* only (never re-asserts in between), any manual mode choice wins instantly and holds until the foreground genuinely changes again, and the previous mode is restored when the rule's application leaves the foreground — unless the user changed modes in between, in which case nothing is ever clobbered. The panel and settings show *why* the machine runs the current mode ("rule: game.exe" / "restored" / live automaton state). Detection is a lightweight foreground monitor running only while the feature is enabled; unreadable foregrounds (UAC prompts, secure desktops) are transparent rather than mode-flapping.
- **Global hotkeys** for mode switching, display-off, fan-override cycling and opening the panel: capture-based recording in settings, per-binding conflict detection against both internal duplicates and combos owned by other applications. Every binding defaults empty — no key is captured until the user binds one.
- **Quick system controls in the panel**: WiFi/Bluetooth radio toggles, brightness and volume sliders — each row appears only when the capability actually exists on the machine, with write verification and honest error surfaces.
- An experimental **60 Hz display profile** for the MiniBook X U300 uses factory geometry and a 15-second trial. Only the 50 Hz baseline is saved to Windows. Restoring 60 Hz at Toolkit startup is optional. Rate changes require the internal panel to be the only active display; removal of a recognized profile is also available with an external monitor.
- **Driver hub**: a device-health scan with problem-code explanations and an exportable report for forum help posts.
- **Graphics driver health** (devices page): panel-risk assessment for firmware-driven panel machines, Windows-Update driver-replacement protection state, and two verified download channels — the Microsoft Update Catalog (SHA-256 published payloads) and the machine's factory driver package through the vendor's own support portal resolved by the device serial. Downloads are verified before they ever reach an install decision; installation itself remains a separate, explicitly consented step.
- Generates all icons procedurally; there are no third-party image assets.

## Download and install (Windows)

Releases ship an [Inno Setup](https://jrsoftware.org/) installer, e.g. `minibook-toolkit-0.17.2-setup.exe`. It installs for the current user only — no administrator rights, no UAC prompt:

- files into `%LOCALAPPDATA%\Programs\minibook-toolkit`,
- a Start Menu shortcut in `Programs\MiniBook Toolkit`,
- standard per-user uninstall registration ("Installed apps" in Windows Settings).

The installer intentionally does **not** create an autostart entry: MiniBook Toolkit manages its own `Run` key from the settings window (default on, self-healing), so the decision stays with the user-visible toggle instead of a hidden installer step.

**SmartScreen notice.** The binaries are not code-signed (no certificate — this is a zero-budget clean-room project), so Windows SmartScreen and some browsers show a warning on first download/run ("Windows protected your PC" / "unknown publisher"). This is expected for unsigned software, not a sign of tampering: verify the SHA-256 published with the release if you want assurance, or build from source — the build needs only rustup and MinGW binutils, see below. Signing may be revisited if the project ever obtains a certificate.

Silent automation is supported with the standard Inno Setup switches (`/VERYSILENT /SUPPRESSMSGBOXES /NORESTART`). If MiniBook Toolkit is running when you install, update or uninstall, the installer force-terminates exactly the processes of its own installation first — a graceful close is impossible because the app redefines window close as back-to-tray, and termination is safe because application file writes are atomic/flushed and interrupted power-setting sequences are recoverable through their persisted backups. A second copy of MiniBook Toolkit elsewhere on the machine is never touched. Uninstalling interactively asks whether to remove the configuration too; the default (No) keeps `%APPDATA%\minibook-toolkit\config.toml` including the crash-recovery backups of your original power settings. For a fully restored system before uninstalling, turn the persistent features off inside MiniBook Toolkit first — set both Sleep Guardian thresholds to zero so the RTCWAKE backup is restored, and remove the display refresh profile if one was installed (the EDID override lives in the registry and survives uninstall); the uninstaller cannot perform those application-level convergence steps after removing the program.

## Upgrading from power-mode 0.10.x

MiniBook Toolkit is the same clean-room product under its round-11 name, and the installer deliberately keeps the existing Windows AppId so Windows treats the rebrand as one upgrade/uninstall chain rather than two applications. The new files install into `%LOCALAPPDATA%\Programs\minibook-toolkit`; after a successful install the installer removes the legacy `%LOCALAPPDATA%\Programs\power-mode` executable, uninstaller files and Start Menu shortcuts while leaving foreign user files untouched.

Data migration is lossless and crash-safe rather than a rename of the user's only copy. On first launch the application tree-merges `%APPDATA%\power-mode` into `%APPDATA%\minibook-toolkit`:

- existing destination files always win — migration never overwrites newer state;
- directories merge recursively and copied source files are removed only after the destination bytes have been flushed and verified;
- collision survivors remain in the legacy tree instead of being silently destroyed;
- state files keep their names and bytes verbatim; the only intentional file rename is `power-mode.log` → `minibook-toolkit.log`;
- the HKCU autostart value `PowerMode` becomes `MiniBookToolkit` after the new value has been written;
- the three Windows power schemes are renamed in place to `MiniBook Toolkit Eco/Normal/Max`, preserving their existing GUIDs, backup keys and all power-setting contents.

A migrated user is an upgrade, not a first run: the onboarding wizard is suppressed automatically when legacy state was migrated.

The optional hardware service cannot be migrated silently because service control correctly requires elevation. Settings → Hardware detects an orphaned legacy `power-mode-hw` registration and offers one explicit migration/repair button. Deployment stops/removes the legacy registration, migrates `%ProgramData%\power-mode` service state with the same tree-merge rules, and installs the hardened round-11 service. Its SCM executable is a staged copy in `%ProgramData%\minibook-toolkit\bin\minibook-toolkit-hw.exe`, never the user-writable application installation copy.

## How the modes work

### Windows

Mode switching uses no driver, service, MSR access or administrator rights. (The separate, explicitly user-initiated sleep-remediation and diagnostic-retry paths can request one normal UAC consent; ordinary mode switching never does.) On first startup the app idempotently duplicates the stock Balanced power scheme three times:

- `MiniBook Toolkit Eco`
- `MiniBook Toolkit Normal`
- `MiniBook Toolkit Max`

`Normal` remains a Balanced clone and is a rollback/reference profile. Eco and Max are customized through documented `powercfg` settings. In particular, Eco disables processor boost (`PERFBOOSTMODE = 0`) and Max enables aggressive boost (`PERFBOOSTMODE = 2`). Both AC and DC setting branches are written. These scheme-content writes are performed only when a scheme is missing or its GUID does not match the GUID recorded in the MiniBook Toolkit config; normal startup and normal mode switching do not rewrite the schemes.

Windows has two related but distinct power controls:

1. the legacy active power scheme, and
2. the modern Windows 11 **Power mode** overlay shown in Settings → System → Power & battery.

Mode switching updates both. The legacy scheme is activated in-process through `PowerSetActiveScheme` from `powrprof.dll` (with a hidden `powercfg /setactive` fallback), and the overlay is written through `PowerSetUserConfiguredACPowerMode` and `PowerSetUserConfiguredDCPowerMode` so AC and battery behavior remain consistent:

| MiniBook Toolkit | legacy scheme | Windows 11 overlay |
|---|---|---|
| Eco | `MiniBook Toolkit Eco` | Best power efficiency (`961cc777-2547-4f9d-8174-7d86181b8a7a`) |
| Normal | `MiniBook Toolkit Normal` | Balanced (`00000000-0000-0000-0000-000000000000`) |
| Max | `MiniBook Toolkit Max` | Best performance (`ded574b5-45a0-4f42-8737-46345c09c238`) |

The `powrprof` entry points are resolved at runtime with `LoadLibraryA`/`GetProcAddress`; no driver, service, MSR access, administrator elevation, `windows-sys` dependency or bundled Microsoft code is used. Switch execution is moved to a short-lived worker thread so the tray and widget remain responsive while the Windows power service processes the call. Any remaining console subprocesses (`powercfg`, hook shells) are spawned with the Win32 `CREATE_NO_WINDOW` flag, preventing console-window flicker from the GUI process.

The machine-specific verification measurements are in [`AGENT_LOG.md`](AGENT_LOG.md).

### Agent mode and keep screen on (Windows)

The two toggles are orthogonal to the three power modes and to each other. Both are stored in the config file and re-asserted at every application start.

**Agent mode** combines two mechanisms:

1. `SetThreadExecutionState` with `ES_CONTINUOUS | ES_SYSTEM_REQUIRED | ES_AWAYMODE_REQUIRED`, applied on the application's long-lived UI thread. Execution-state is per-thread state, so applying it from one of the short-lived power workers would silently lose the assertion when the worker exits; the process-lifetime placement is deliberate. The assertion is dynamic: Windows releases it automatically when the process exits, even on a crash, so nothing can leak. `ES_SYSTEM_REQUIRED` prevents idle sleep. Away mode is best-effort semantics for externally initiated sleep (screen off, system keeps running); it cannot be validated remotely and is documented as such.
2. Persistent `LIDACTION = 0` ("do nothing") writes in the hidden `SUB_BUTTONS` power subgroup, because lid close is a hardware button that execution-state cannot intercept. The values are written for AC and DC into all three `MiniBook Toolkit *` schemes — so the behavior survives mode switches — plus a foreign active scheme if one is in use. Before the first write, the original per-scheme values are captured into the config (`windows.lid_backup` — since schema version 2 one unified table shared with the custom lid-close behaviors); disabling the toggle writes them back and clears the backup. Backup entries are never overwritten once captured, so a crash anywhere in the sequence cannot mistake the application's own zeros for user data; startup convergence completes or re-applies whatever state the config describes. The writes go through `powercfg` on worker threads with `CREATE_NO_WINDOW`, and the active scheme is re-asserted afterwards so the change applies immediately.

**Keep screen on** is purely `SetThreadExecutionState` with `ES_DISPLAY_REQUIRED` added (plus `ES_SYSTEM_REQUIRED`, because a sleeping machine cannot keep its display on). No persistent power settings are written and nothing needs restoration.

**Turn off display now** broadcasts `WM_SYSCOMMAND`/`SC_MONITORPOWER` with lparam 2 — the documented immediate display power-off — without sleeping the system.

The validation machine is a classic S3 (`Standby (S3)`) system; `Standby (S0 Low Power Idle)` is not supported by its firmware, so no Modern Standby semantics apply. The behavioral validation chain (display idle-timeout experiments with power-setting notification monitoring) is recorded in `AGENT_LOG.md`.

### Power button action (Windows)

The settings window manages what Windows does when the physical power button is pressed (`PBUTTONACTION` in the hidden `SUB_BUTTONS` power subgroup): **System default**, **Do nothing** (0), **Sleep** (1), **Hibernate** (2), **Shut down** (3) or **Display off** (4) — the full documented 0–4 range, verified writeable on the validation machine. Plugged-in and battery are configured **independently per branch**, mirroring the granularity of Windows' own power options; each branch's action is written into all three `MiniBook Toolkit *` schemes, so the behavior survives mode switches, and the active scheme is re-asserted so the change applies immediately.

Userspace cannot intercept the button press itself; the product manages only the documented power-manager action that follows it. Multi-click or press-pattern behavior is impossible on Windows, and a long press remains firmware/EC force-off no matter what is configured. A custom application-defined action on power-button press was designed and experimentally evaluated in round 7 ("system action = display off, application catches the display-state transition and runs the custom behavior instead") and is **not implementable**: `GUID_CONSOLE_DISPLAY_STATE` notifications were never delivered to either message-only or top-level windows across six experiment variants even while the display power state visibly changed, and the complementary `NtPowerInformation` display-state queries return `STATUS_INVALID_PARAMETER` on current Windows 11 — the full negative evidence is in `AGENT_LOG.md` and the probe source (`examples/displaystate_probe.rs`) is kept in the repository as experiment documentation.

`System default` is not a hard-coded index: it is a restore/unmanaged state. Before the first managed write the original per-scheme AC/DC values are captured into `windows.power_button_backup` in the config (never overwritten once captured), and selecting System default writes them back. The backup is cleared only after a successful restore, and startup convergence completes an interrupted restore — the same crash-safety choreography as agent mode's lid handling. Schemes whose originals cannot be read are never written.

### Lid close action (Windows)

Two independent layers, both configured in the settings window:

**Native lid action** (`LIDACTION`, same hidden `SUB_BUTTONS` subgroup): System default, Do nothing (0), Sleep (1), Hibernate (2) or Shut down (3), again with independent plugged-in/battery branches written into all three MiniBook Toolkit schemes. There is deliberately **no Display off entry**: `powercfg` rejects index 4 for the lid as malformed on Windows 11 26H2 (measured) — use the custom behavior below for that.

**Custom lid-close behavior** — things Windows cannot do at all, implemented in userspace on the documented `GUID_LIDSWITCH_STATE_CHANGE` power-setting notification (registration proven at startup; physical lid events follow documented semantics):

- **Do nothing** — explicit no-op for completeness;
- **Cycle power modes** — each lid close advances Eco → Normal → Max;
- **Switch to a mode** — lid close always selects one configured mode;
- **Run a command** — lid close executes a user shell command (`CREATE_NO_WINDOW` like hooks);
- **Display off** — the missing native action, done through the documented `SC_MONITORPOWER` broadcast.

Any active custom behavior forces the native lid action to Do nothing in every managed scheme so the two never stack; originals are captured first into the unified `windows.lid_backup` table and restored when the feature is unmanaged — the same backup table agent mode shares, so both protections coexist and restore cleanly. Custom behaviors run only while MiniBook Toolkit itself is running (they are userspace features, honestly presented as such in the settings text).

### Sleep/Battery Guardian (Windows)

Round 8 adds a detection-driven sleep-drain feature. It probes platform capabilities (`powercfg /a`, hibernation state, Fast Startup, battery presence and the relevant power settings) and never hardcodes a MiniBook revision or model. The same code distinguishes classic-S3 machines from S0 Low Power Idle/Modern-Standby machines; remediation rows are shown only when their requirements actually apply.

**Drain measurement.** A hidden top-level power-broadcast window records suspend/resume endpoints synchronously into append-only JSON Lines at `sleep-journal.jsonl` in the config directory. The suspend entry is flushed before the machine can freeze. Battery endpoints use the kernel battery capacity in mWh rather than integer percent. Power-Troubleshooter provider EventID 1 is imported as forensic history because one event contains both endpoints plus wake ownership; malformed lines/events are counted and isolated rather than guessed. Rolling drain is duration/energy weighted, AC-powered and charge-gaining sessions are excluded from battery-drain averages, hibernate-classified sessions are excluded from S3-drain statistics, and `NoMeasuredDrop` is never presented as proof of zero drain because the capacity register is quantized.

**Escalation.** `hibernate_after_sleep_minutes_ac` and `hibernate_after_sleep_minutes_dc` are configurable independently; zero means never. Defaults are 0 on AC and 120 minutes on battery. When MiniBook Toolkit is running and observes `PBT_APMSUSPEND`, it synchronously arms a one-shot process-local wake timer for the configured deadline, then writes the durable journal entry. After resume it waits a short grace window, correlates the Power-Troubleshooter event, uses direct waiter-thread evidence when available, and hibernates only when the deadline has elapsed unattended. Any user-resume broadcast or keyboard/mouse input near/after resume cancels escalation. A wake from hibernate without user input is re-hibernated as `preserve_hibernate_intent` because user-mode cannot know whether S3 or S4 will be entered when the timer is armed; the guardian's own hibernation suppresses re-arming once, preventing the sleep→wake→hibernate→wake loop. Every decision is journaled with stable machine-readable action/reason keys.

Windows only permits process wake timers according to the active scheme's `RTCWAKE` setting (`0` disabled, `1` enabled, `2` important timers only; ordinary application timers need `1`). When the guardian is enabled, MiniBook Toolkit captures the original per-scheme AC/DC values first, writes the needed values, and converges crashed/interrupted sequences at startup. When it is fully disabled (both thresholds zero), the backup is restored and cleared only after success; backups are never overwritten by newer MiniBook Toolkit-owned state.

**Active-work boundary.** There is no documented unelevated Windows API that enumerates other applications' power availability requests. `powercfg /requests` required administrator privileges on the validation machine, and parsing its localized text would be brittle; the undocumented native alternatives are inappropriate for a safety-critical user-level decision. The guardian therefore deliberately uses user presence as its only automatic veto rather than pretending to know whether a download or background job is important. Hibernation preserves the application session, but network transfers and computations do not continue while the machine is hibernated; users who need unattended tasks should keep the corresponding threshold at zero. This tradeoff is explicit rather than hidden behind a fake activity detector.

**Forensics and reports.** The flyout summarizes average drain, guardian state/activation count and explicitly counterfactual estimated savings; settings shows recent sessions plus raw `powercfg /lastwake`, `/waketimers` and `/devicequery wake_armed` diagnostic text labeled as Windows output. The detailed-report button first tries `powercfg /sleepstudy` and a five-second `powercfg /energy` trace without elevation. Sleep Study is skipped only when capability probing positively proves that S0 Low Power Idle is unavailable; an unknown probe is not relabeled as unsupported, so the read-only report is still attempted. If report generation fails, MiniBook Toolkit asks through a normal UAC prompt and retries through a closed helper operation in the same executable. Report output paths are fixed under the config `reports` directory rather than caller-controlled, successful HTML files are opened in the default browser, and unsupported Sleep Study is reported as unsupported rather than faked.

**One-click remediation.** Hibernation can be enabled if it is disabled; Fast Startup can be toggled in either direction; `PlatformAoAcOverride=0` is offered only on machines with S0 Low Power Idle and no classic S3. Every state-changing remediation reads the original state, persists it in the config, asks for one interactive UAC consent, performs a closed operation in a short-lived copy of the same executable, and reads the result back. Rollback restores the exact original state of that remediation control — including original absence of the AoAc registry value — and never recaptures MiniBook Toolkit's own write as the user's original. Hibernation availability and the Fast Startup DWORD are related but independently recorded controls; rollback is not a whole-machine snapshot of unrelated dependent settings. When Microsoft's documented `Require use of fast startup` administrator policy is enabled, the row shows that override and does not offer a futile local off write; an existing rollback can still restore the backed-up local DWORD. MiniBook Toolkit itself otherwise remains unelevated.

**Hardware boundaries.** Battery drain while the machine is fully shut down and 12 V-only charging behavior are hardware/platform properties. MiniBook Toolkit can measure and explain them honestly; software cannot repair them, and the UI says so rather than implying otherwise.

### ThrottleStop companion (Windows)

ThrottleStop is a separate freeware utility by TechPowerUp. It is not open-source, so this clean-room MIT repository never downloads, bundles, copies or reimplements it. What MiniBook Toolkit offers is configuration of an installation the user already has: tray → Settings → **Configure ThrottleStop for invisible start** sets the "Start minimized" and "Minimize on close" options in the user's own `ThrottleStop.ini`, so subsequent starts show no window and no taskbar button — only the tray icon — and closing the window minimizes instead of exiting.

Facts and boundaries:

- The options live in bit `0x80` ("Start minimized") and bit `0x800` ("Minimize on close") of the hexadecimal `Options1..Options4` masks in `ThrottleStop.ini`. This mapping was validated against **ThrottleStop 9.7** only, both statically and behaviorally (the validation evidence is in `AGENT_LOG.md`); the constants are parametrized in `src/throttlestop.rs` so a future ThrottleStop version can be revalidated and adjusted.
- ThrottleStop rewrites its ini when it exits, so editing the file while it runs is unreliable. The companion therefore performs a stop → patch → restart cycle and keeps a sibling backup copy of the pre-patch ini. When the bits are already correct the file is not rewritten (`changed=false`), but the restart still happens so the end state is uniform.
- ThrottleStop normally runs **elevated**. An ordinary MiniBook Toolkit process cannot stop or restart it reliably, so the operation is delegated to a short-lived copy of the same MiniBook Toolkit binary launched with ShellExecute `runas` — one interactive UAC consent per run, no UAC bypass, no service, no token manipulation. MiniBook Toolkit itself still needs no elevation for anything else.
- Detection scans the per-user winget package layout (`%LOCALAPPDATA%\Microsoft\WinGet\Packages\TechPowerUp.ThrottleStop_*`); other install locations can be set explicitly with `windows.throttlestop_path` in the config.
- Do not redistribute `ThrottleStop.exe` or its driver files inside this repository or its release artifacts.

### Energy saver synchronization (Windows)

Windows 11 has a system **energy saver** (the Quick Settings tile, successor of battery saver) that is independent from both the legacy scheme and the Power mode overlay. MiniBook Toolkit synchronizes it with the three modes: switching into **Eco turns energy saver on**, switching into **Max turns it off**, and **Normal does not manage it at all**. The preference is configurable per mode (`[modes.eco]`/`[modes.normal]`/`[modes.max]`, `es_preference = "on" | "off" | "none"`).

Semantics and boundaries, honestly:

- The preference is applied **exactly once per successful mode switch**. There is no continuous enforcement loop: a manual energy-saver flip by the user afterwards is never overwritten until the next mode switch. MiniBook Toolkit does not fight the user.
- When Microsoft's documented group policy "Enable Energy Saver to Always Be On" (`HKLM\Software\Policies\Microsoft\Power\EnergySaver`, `EnableEnergySaver`) is in force, the write is skipped deliberately and the fact is logged, because user-level writes are meaningless under that policy.
- Every application is logged with its before-state read back through three independent channels, so the log shows what the system actually did rather than what the write hoped for.

The write path uses an **undocumented** Windows Notification Facility state publication (`ntdll!RtlPublishWnfStateData` on state name `0x41C6013DA3BC3075`, payload u32 LE 1 = on / 2 = off) — the same mechanism the Windows Quick Settings tile performs and the same interoperability fact the production G-Helper application relies on in the field. No third-party code was copied; the state name and payload encoding are system interoperability facts. Because the API is undocumented it may change in a future Windows build; the failure mode is benign (a logged non-zero NTSTATUS, every other feature unaffected). The read channels and full risk analysis are documented in `src/energysaver.rs` and `AGENT_LOG.md`.

Linux has no system energy-saver surface; the preference is parsed but inert there.

### Display refresh profile (experimental, Windows, CHUWI MiniBook X)

The MiniBook X panel ships at a 50 Hz factory refresh. Settings → Display offers an optional 60 Hz profile built strictly from the panel's **own factory timings** (1200×1920 inside the 1272×2174 totals, re-timed to 50 and 60 Hz) — no third-party or computed timings are ever offered, after this machine's panel showed visible stripes on a computed "exact" mode during development.

The procedure is deliberately closed:

1. **Eligibility is checked live.** The page reads the active display topology through the documented `QueryDisplayConfig` API and requires the stock CHUWI MiniBook X (U300) panel as the **only** active path — install and trial controls are disabled while a second display is mirrored or extended, and the recovery Remove path stays available so a user on an external monitor can always get back to stock.
2. **Install is a two-click explicit action** through a short-lived UAC-consented copy of the same binary. It writes a single `EDID_OVERRIDE` block under the panel's own device instance, refuses if any override already exists there, restarts the graphics adapter, then re-verifies the written bytes — rolling the override back itself if verification fails. A driver restart blanks **all** attached screens for a moment.
3. **Try 60 Hz** starts a 15-second trial. If the picture is unstable, select **Revert to 50 Hz**. An independent process also attempts to restore 50 Hz on timeout, even if the app exits. Leave the internal panel as the only active display throughout the trial. If the picture is clean, choose **This session** or **At Toolkit startup**. The latter restores the confirmed rate once per app launch; sign-in restoration requires Toolkit autostart.
4. **Remove** deletes the override and asks the graphics driver to restart — and only ever deletes bytes MiniBook Toolkit can byte-verify as its own generated profile, which is also why it can run while multiple displays are attached. The restart request itself does not guarantee the panel lands on 50 Hz; the recovery section's revert path is the verified way back.

Honest limitations: the EDID override **persists across reboots and across uninstall** until it is removed from Settings → Display; remove it before uninstalling if you want a fully stock system. Display modes live in firmware/driver territory and no outcome is guaranteed — if the panel shows stripes or flicker at 60 Hz, revert to 50 Hz, remove the profile, and if the picture still looks wrong do a full shutdown (Shift + Shut down after saving work). See the limitations list for the rest.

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
- `winreg` on Windows only for the per-user Run key and read-only/remediation registry access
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
target\release\minibook-toolkit.exe
```

### Linux compile check

```bash
rustup target add x86_64-unknown-linux-gnu
cargo check --target x86_64-unknown-linux-gnu
```

Native Linux GUI builds may additionally require system development libraries required by the platform stack. The crate selects the pure-Rust KSNI tray backend so GTK development libraries are not required by `tray-icon` itself.

## Run

```powershell
.\target\release\minibook-toolkit.exe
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
%APPDATA%\minibook-toolkit\config.toml
```

Example:

```toml
schema_version = 8
autostart = true
show_widget = false
widget_always_on_top = false
widget_x = 120.0
widget_y = 80.0
agent_mode = false
keep_screen_on = false

# Sleep/Battery Guardian escalation thresholds in minutes. Zero means never.
hibernate_after_sleep_minutes_ac = 0
hibernate_after_sleep_minutes_dc = 120

# Per-branch power button and native lid close actions. System default means
# unmanaged: nothing is written, and any backed-up originals are restored.
power_button_action_ac = "system_default"
power_button_action_dc = "system_default"
lid_action_ac = "system_default"
lid_action_dc = "system_default"

# Custom lid-close behavior (userspace, runs while MiniBook Toolkit is running):
# system_default / do_nothing / cycle_modes / switch_mode / run_command /
# display_off. lid_custom_mode is the mode slug for switch_mode,
# lid_custom_command the shell command for run_command.
lid_custom_action = "system_default"
lid_custom_mode = "normal"
lid_custom_command = ""

# Which live-data items the panel and widget render. All default to true.
# Detailed battery/GPU/memory rows are panel-only; the compact widget keeps
# its intentionally smaller battery + CPU summary.
[display]
battery_percent = true
watts = true
time_remaining = true
cpu_load = true
cpu_freq = true
battery_details = true
gpu = true
memory = true
effective_state = true
hardware_telemetry = true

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
# Populated automatically while agent mode or a custom lid behavior forces
# LIDACTION to zero, or a managed native lid action is in effect; original
# per-scheme AC/DC lid values awaiting restore. Normally absent/empty.
# [windows.lid_backup]
# 05923c5a-.... = [1, 1]
# Same idea for the managed power button action.
# [windows.power_button_backup]
# 05923c5a-.... = [4, 1]
# And for agent mode's persistent sleep-timeout writes.
# [windows.agent_sleep_backup]
# 05923c5a-.... = [900, 600]
# Original per-scheme RTCWAKE AC/DC values while the sleep guardian needs
# ordinary wake timers. Normally absent/empty.
# [windows.rtcwake_backup]
# 05923c5a-.... = [1, 0]
# Display refresh profile state, managed by Settings → Display and normally
# absent. boot_hz = 60 re-applies a confirmed rate at Toolkit startup only —
# it is never a Windows startup mode.
# [display_unlock]
# installed_family = "factory"
# confirmed_rates = [60]
# boot_hz = 0
# Exact pre-write originals for sleep remediation. These fields are managed by
# the UI/helper protocol and are normally absent. The AoAc pair distinguishes
# "no backup exists" from "the registry value originally did not exist".
# remediation_hibernate_original_enabled = false
# remediation_fast_startup_original_enabled = true
# remediation_aoac_original_present = true
# remediation_aoac_original_value = 0

[hooks]
on_eco = "C:\\Tools\\quiet-profile.cmd"
on_normal = ""
on_max = "C:\\Tools\\cooling-profile.cmd high"
```

Hooks are optional user-controlled shell commands executed after a successful mode switch. They are the extension point for OEM tools or advanced utilities. On Windows the hook shell is started with `CREATE_NO_WINDOW`, so a hook does not open a flashing console window. (Hardware access in MiniBook Toolkit itself exists only through the separate, explicitly consent-gated round-9 hardware service described below — never through hooks, never unelevated, never silently.)

Invalid TOML is not silently ignored: it is moved aside as `config.toml.bad` and defaults are used.

### Using hooks with ThrottleStop

The companion described above covers the common case — making an existing ThrottleStop install start invisibly. Mode-dependent process orchestration remains available through hooks if you want it: install ThrottleStop yourself, keep its configuration in its own `ThrottleStop.ini`, and let MiniBook Toolkit start or stop that separate installation when modes change.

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
- Hooks run unelevated like MiniBook Toolkit itself. Starting or killing an elevated ThrottleStop from a hook is limited by Windows permissions; the companion's consented elevated helper exists precisely because of that boundary. For unattended elevation, use the official Task Scheduler instructions outside MiniBook Toolkit.

## Hardware control service (round 9 architecture, round 11 hardened deployment)

Round 9 adds an optional, strictly consent-gated hardware-control layer for the Chuwi MiniBook X (Intel U300). It exists as a separate privileged Windows service, architecturally isolated from the tray app:

```
unprivileged tray UI  →  ACL'd named pipe (strict versioned whitelist protocol)
                      →  minibook-toolkit-hw service  →  signed PawnIO driver  →  EC / MSR
```

Security and safety properties, enforced in code rather than documentation:

- **No arbitrary hardware access crosses the pipe.** The protocol is a fixed whitelist of versioned operations with length-bounded strict framing; the pipe DACL grants full access to SYSTEM/Administrators and read/write to authenticated local users, with remote clients rejected. Malformed input closes the connection.
- **Only hash-pinned, signature-verified upstream PawnIO modules load.** Driver-enforced signature verification was negative-tested live: a one-bit-flipped module blob is rejected with `STATUS_INVALID_SIGNATURE (0xC000A000)`.
- **RAPL power limits** (per-mode PL1/PL2/window, user-configurable) implement capture-once stock baseline before any write, readback verification of every write, foreign-write conflict refusal (writes are refused outright while ThrottleStop runs), verified restore-to-stock on reset/shutdown, and post-resume re-verification. Corrupt baseline evidence disables writes rather than being overwritten.
- **Fan control** (Auto/Quiet/Balanced/Performance policy classes — raw duty is not representable anywhere above the controller) implements the full ownership architecture: a durable create-new ownership marker written before the first hardware write, read-modify-write of exactly one control bit, duty writes confined to the validated set (zero or 20–88, live-qualified in round 13), +2/−1 bounded ramping that never enters the never-validated low range, a thermal-emergency override driven by the independent MSR package temperature (never the EC byte alone), readback-verified writes, foreign-write detection that releases instead of fighting, fail-closed release on sensor loss or invariant violation, bounded idempotent release with `release_pending` evidence, startup reconciliation of orphaned state, and an explicitly user-confirmed supervised recovery flow for foreign ownership. Power transitions release before sleep within the power-event budget and re-verify after resume.
- **Defense in depth below the controller:** the service-side EC write path whitelists exactly two registers no matter what any higher layer asks; the MSR write path whitelists exactly one.
- **Round-11 deployment hardening:** the Service Control Manager never executes the copy inside the user-writable application directory. Deployment stages the runtime image at `%ProgramData%\minibook-toolkit\bin\minibook-toolkit-hw.exe`, points the service registration there, removes the runtime image again on consented service removal, and refuses to deploy when an undeletable legacy registration would leave two brokers racing the same hardware.
- **Keyboard backlight is an honest negative:** investigation established that control lives in I2EC internal memory validated only on the sibling N150 platform, that even read-only observation requires SuperIO configuration writes, and that the stock signed module permitting them is too wide for production. The capability reports `NotProbed` with cause rather than pretending support.

**Validation status, honestly:** the privileged hardware path was live-validated on the MiniBook X before the rebrand; the full evidence matrix is in `docs/HW_VALIDATION_VERDICT.md`. PawnIO signature enforcement, MSR telemetry, RAPL write/readback/restore, ThrottleStop-conflict refusal, EC reads, the service lifecycle, and the fan ownership/ramp/release mechanics all passed controlled on-hardware validation. Sustained fan control is truthful **partial/platform-contended**: when firmware thermal management reasserted itself during validation, the controller correctly refused to fight, released ownership, verified automatic control, and reported the event. Round 11 changed the service's identity and deployment path. The rebranded install/update/uninstall chain was then validated empirically on the production machine (round 25, evidence in `AGENT_LOG.md`): fresh silent install, exact-path protection of foreign copies, update-over-running termination with bit-perfect payload restore, and silent uninstall with complete cleanup all passed. Two paths remain honestly unvalidated: the legacy power-mode migration (requires a staged pre-rebrand install, which no longer exists on the validation machine) and the interactive wizard-page UX.

## Limitations and known issues

- Windows mode detection outside the three `MiniBook Toolkit *` schemes is a presentation heuristic. Clicking a mode always performs an explicit switch.
- Agent mode, keep screen on and immediate display power-off are implemented for Windows. On Linux the toggles are persisted but currently have no effect; logind inhibitor locks are the natural future implementation.
- The physical lid-close path cannot be proven remotely: closing the lid requires someone at the machine. What round 7 proves is the full chain short of the physical press: successful registration for `GUID_LIDSWITCH_STATE_CHANGE` at startup, byte-exact unit tests of the broadcast parser, per-branch native actions and the force-do-nothing resolution applied and read back across all schemes, and complete backup/restore cycles returning every scheme — including a foreign unrelated one — to its exact original state (full evidence in `AGENT_LOG.md`). The end-to-end lid behavior itself follows documented `powercfg`/power-setting-notification semantics.
- `ES_AWAYMODE_REQUIRED` is latched without error, but its real-world effect (converting externally initiated sleep into display-off operation) cannot be validated without deliberately sleeping the machine, which is unrecoverable in a remote session.
- The physical power button cannot be pressed in a remote validation session. What is proven is the externally read back `PBUTTONACTION` setting for every supported value in every MiniBook Toolkit scheme; actual press behavior follows documented Windows semantics, and long press remains firmware/EC force-off regardless of configuration.
- The power button action, the lid close actions and the ThrottleStop companion are Windows features; their menu items are disabled on Linux. On Linux the power button and lid are owned by systemd-logind (`HandlePowerKey`/`HandleLidSwitch` in `/etc/systemd/logind.conf`), which requires editing a system configuration file as root — outside this utility's user-level scope by design.
- The watts reading is the battery firmware's charge/discharge estimate, not a live system power meter. Measured on the round-7 machine (Windows 11 26H2, Intel U300): on AC the value is charge-controller telemetry updated in steps only when the capacity register ticks over — every ~15–30 s while charging at 7+ W, every few minutes in the full-battery taper region — and it does not respond to CPU load on AC within a 20 s stress window. A zero or directionless reading means "firmware not reporting" and hides the display rather than showing a misleading zero. The discharge path could not be measured remotely (the machine was AC-connected whenever under observation); sign handling follows the documented semantics and is magnitude-based so either firmware convention renders correctly. The settings UI itself carries a shortened form of this caveat next to the toggle.
- A custom application-defined power-button action is not implementable on current Windows: the round-7 experiment (documented in `AGENT_LOG.md`, probe source kept in `examples/displaystate_probe.rs`) showed `GUID_CONSOLE_DISPLAY_STATE` notifications are never delivered even when the display power state changes, so the designed "catch the display-off transition" mechanism has no event source. Multi-click or press-pattern power-button behavior remains impossible as before.
- The ThrottleStop companion's ini bit mapping is validated against ThrottleStop 9.7 only and must be revalidated before use with other versions. It requires one interactive UAC consent per run and cannot operate unattended. Auto-detection covers the per-user winget package layout; other install locations need `windows.throttlestop_path`.
- The Sleep/Battery Guardian is implemented for Windows only. It can arm escalation only for a sleep transition it observes while MiniBook Toolkit is running; importing the event log can reconstruct history but cannot retroactively arm a timer. Wake timers are best-effort platform mechanisms, require the scheme's `RTCWAKE` policy to allow ordinary timers, and are not precise real-time guarantees.
- The guardian's only automatic work-preservation veto is user input/resume evidence. As documented above, there is no reliable documented unelevated global active-work query; downloads and computations do not continue while hibernated, so unattended-task users should set the relevant threshold to zero.
- Drain precision is bounded by the battery firmware's capacity quantization and update cadence. A session with no measured capacity drop is labeled honestly as no measured drop, not as zero power consumption.
- Sleep Study is inherently a Modern Standby report and is expected to be unavailable or empty on the validation machine's classic-S3 configuration. The Energy report is a real short kernel-diagnostic trace best run while idle; it may require one UAC consent, and opening the resulting HTML depends on the machine's browser association.
- Sleep remediation writes are rare explicit actions, not continuous enforcement. Each requires interactive UAC consent; AoAc remediation also requires a reboot to take effect. Rollback restores the recorded pre-write state but cannot undo a reboot the user has already performed.
- Battery drain while fully shut down and 12 V-only charging are hardware/platform boundaries, not software defects that MiniBook Toolkit can fix.
- Round-8 validation is intentionally conservative: parsers, journal reconstruction, decisions, backup mapping and helper serialization are unit-tested, and earlier controlled experiments validated the wake/hibernate escalation evidence chain. A final user-approved controlled test of the finished UI-driven remediation/rollback flow is still pending; it is documented in `AGENT_LOG.md` rather than silently treated as complete.
- Hardware controls require the supported Windows U300 profile. Live testing covered fan takeover and release, not guaranteed sustained control against firmware intervention. See `docs/HW_VALIDATION_VERDICT.md`.
- The display refresh profile is Windows-only and restricted to a recognized stock CHUWI MiniBook X (U300) panel. Its `EDID_OVERRIDE` registry data **persists across reboots and across uninstall** until removed from Settings → Display — reinstalling the toolkit and using Remove remains the supported cleanup path. Display modes are firmware/driver territory: the toolkit verifies what it writes and offers a guarded trial with an automatic 50 Hz fallback, but there is **no hardware-safety guarantee** — visible artifacts mean stop testing, revert to 50 Hz and remove the profile.
- Updating the tray application does not replace the staged hardware-service image in `%ProgramData%`; service updates and removal are separate consent-gated steps in Settings → Hardware.
- Linux has compile coverage but no runtime hardware validation in this workspace.
- The autostart-after-relogin path is created and inspectable, but a full reboot/relogin validation was not part of the development-machine test unless explicitly noted in `AGENT_LOG.md`.
- The floating widget uses an OpenGL (`glow`) window. Very old or broken OpenGL drivers may prevent it from opening; the tray remains the primary interface. On this Windows/winit combination the initial window size and position requested through the viewport builder are dropped at creation; MiniBook Toolkit re-asserts both after startup, which is verified empirically but may interact with unusual multi-monitor DPI setups.
- Energy-saver synchronization writes through an undocumented WNF state publication. It is the same mechanism the Quick Settings tile performs and is field-proven by G-Helper, but Microsoft may change it without notice; a failure is logged and never breaks mode switching itself. The documented `GetSystemPowerStatus` `SystemStatusFlag` does not reflect modern energy-saver engagement on AC power (measured on the validation machine), so the product reads the registry override and the kernel effective-state channel instead.
- The energy-saver effect of Eco depends on the machine's own energy-saver configuration (brightness weight, etc.); MiniBook Toolkit only flips the system state, it does not define what energy saver does.
- Measured idle memory on the Windows validation machine was marginal: 50.09 MiB private memory (82.8 MiB working set), slightly above the strict 50 MiB product target even though idle CPU measured zero. This is documented transparently in `AGENT_LOG.md`.
- Accessibility is deliberately layered: the widget exposes its full control tree to screen readers through accesskit (measured), while the flyout panel and settings window are egui *child viewports*, for which eframe 0.38 initializes no accessibility adapter at all (`init_accesskit` runs for the root viewport only — verified in the framework source). Every panel and settings function is therefore duplicated in the native tray menu, which Windows itself renders accessibly; screen-reader users lose no functionality, only the custom-window presentation.
- The MiniBook Toolkit schemes are faithful custom copies, not byte-identical clones of stock Windows schemes (stock Balanced for example keeps a different brightness); an external switch to a foreign scheme is shown honestly as a custom state.

## Roadmap

- Runtime validation on one or more Linux distributions.
- Optional native Windows notifications for failed switches.
- Runtime validation of the normal S3 escalation branch and remediation rollback under a user-approved controlled power test.
- Further UI languages (the localization infrastructure is data-driven).

## Русский раздел

`MiniBook Toolkit` — пользовательская утилита трея, созданная для CHUWI MiniBook X (и пригодная на других ПК), для быстрого переключения Eco/Normal/Max. Левый клик открывает флаяут-панель у трея с карточками режимов, живой строкой батареи/CPU и быстрыми тумблерами; правый клик сохраняет доступное нативное меню. Есть полное окно настроек, необязательный плавающий виджет, русская и английская локализация, управление действиями кнопки питания и крышки, пользовательские действия при закрытии крышки, синхронизация энергосбережения Windows 11 и настройка уже установленного ThrottleStop без его распространения. На Windows переключаются и классическая схема питания, и современный ползунок Windows 11 через `powrprof`; обычное переключение режимов не требует драйверов, служб или прав администратора. Отдельный необязательный hardware service для MiniBook X разворачивается только явной кнопкой с обычным согласием UAC. На Linux применяется `powerprofilesctl`.

Новый раздел **«Сон и батарея»** измеряет реальный разряд во сне и при необходимости переводит долгий сон в гибернацию. Вход и выход из сна записываются в append-only журнал `sleep-journal.jsonl`, история дополняется событиями Power-Troubleshooter, а статистика честно учитывает квантование счётчика ёмкости, зарядку и питание от сети. Пороги для сети и батареи настраиваются отдельно; ноль означает «никогда». Страж ставит одноразовый таймер пробуждения при входе в сон, отменяет эскалацию при возвращении пользователя, распознаёт пробуждение из гибернации и подавляет опасный цикл «сон → пробуждение → гибернация → пробуждение». Исходные значения `RTCWAKE` сначала сохраняются, а при полном отключении стража восстанавливаются.

Раздел также показывает последние сессии, источники пробуждения, кнопку подробного отчёта powercfg и исправления с точным откатом: включение гибернации, переключение быстрого запуска и — только на машинах с S0 Low Power Idle без классического S3 — `PlatformAoAcOverride`. Каждая такая операция выполняется через обычное интерактивное согласие UAC короткоживущей копии MiniBook Toolkit; сначала сохраняется точное исходное состояние. Откат восстанавливает записанное состояние именно выбранного исправления; доступность гибернации и DWORD быстрого запуска сохраняются независимо, а не как общий снимок всех зависимых настроек Windows. Если включена административная политика `Require use of fast startup`, интерфейс показывает этот override и не предлагает бесполезную локальную попытку отключения; существующий откат по-прежнему восстанавливает сохранённый локальный DWORD. Важные границы показаны прямо в интерфейсе: разряд при полном выключении и зарядка только от 12 В — аппаратные особенности, которые программно не исправить; активные загрузки и вычисления не продолжаются во время гибернации, поэтому для unattended-задач соответствующий порог нужно оставить нулевым.

Версия 0.11.0 — это ребрендинг power-mode без потери данных. Установщик сознательно сохраняет прежний Windows AppId как единую цепочку обновления, ставит файлы в `%LOCALAPPDATA%\Programs\minibook-toolkit` и убирает старые исполняемые файлы/ярлыки power-mode после успешной установки. При первом запуске `%APPDATA%\power-mode` рекурсивно и без перезаписи переносится в `%APPDATA%\minibook-toolkit`; существующие новые файлы не затираются, журнал сна и резервные копии сохраняются, схемы питания переименовываются с теми же GUID, а автозапуск `PowerMode` заменяется на `MiniBookToolkit` только после записи нового значения. Обновлённая установка не считается первым запуском, поэтому мастер онбординга ей не показывается.

Для действительно новых установок есть одноразовый мастер первого запуска: честное приветствие unofficial/community-проекта, живое сканирование оборудования и сна, понятные предложения без скрытого включения опасных функций и финальный экран «что где искать». Мастер можно пропустить в любой момент и вручную открыть заново из Настройки → О программе.

Экспериментальный профиль дисплея для MiniBook X (Настройки → Дисплей) добавляет режим 60 Гц из заводских таймингов самой панели через реестровый EDID override: установка и удаление — только по явному действию с обычным согласием UAC, проба ограничена 15 секундами с автоматическим возвратом 50 Гц, а режим на старте применяется лишь при запуске самого Toolkit (не как системный режим). Override остаётся в реестре после перезагрузки и после удаления программы — снимите профиль перед деинсталляцией; при полосах или мерцании верните 50 Гц и удалите профиль, гарантий со стороны железа нет.

Сборка: `cargo build --release`; запуск: `target\release\minibook-toolkit.exe`. Подробная эмпирическая хроника, ограничения и матрица проверок — в `AGENT_LOG.md`.

## Author

Built and maintained by [geladons](https://github.com/geladons) as a clean-room, MIT-licensed community project — developed iteratively with AI agents and validated on a real CHUWI MiniBook X (U300); the full measurement journal is in [`AGENT_LOG.md`](AGENT_LOG.md).

## License

MIT. See [`LICENSE`](LICENSE).
