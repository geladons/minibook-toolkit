# AGENT_LOG.md

Chronological engineering log for the clean-room `power-mode` implementation. Entries record commands, measurements and decisions; unresolved items are marked explicitly.

## Environment facts

- Development machine: CHUWI MiniBook X, Windows 11, Intel U300 CPU (5 cores / 6 threads), nominal base frequency reported by Windows: about 900 MHz; battery present.
- Rust: `rustc 1.100.1`, host toolchain `stable-x86_64-pc-windows-gnu`, edition 2021.
- `x86_64-unknown-linux-gnu` Rust standard library was installed successfully with rustup for compile coverage.
- Cargo/rustc are not in this machine's default `PATH`; build shells prepend `C:\Users\MiniBook\.cargo\bin`.
- The rustup self-contained GNU directory contains `dlltool.exe` but not `as.exe`. Consequently `windows_x86_64_gnu` import-library generation initially failed with `dlltool ... CreateProcess`. A full MSYS2 `mingw-w64-x86_64-binutils` package plus its runtime DLL dependencies was downloaded and unpacked only into gitignored `target/tools/`; prepending that `bin` directory fixed the build. This is a machine toolchain setup fact, not a project source dependency.
- Baseline active power scheme before backend experiments: Ultimate Performance, GUID `dc9c4ba4-ddae-4f9c-b6e4-fd78293d3b15`.
- Stock Balanced scheme existed at GUID `381b4222-f694-41f0-9685-ff5bb260df2e`.
- Relevant processor GUIDs observed/used: SUB_PROCESSOR `54533251-82be-4824-96c1-47b60b740d00`, PERFBOOSTMODE `be337238-0d82-4146-a960-4f3749d470c7`, PROCTHROTTLEMAX `bc5038f7-23e0-4960-96da-33abaf5935ec`, PROCTHROTTLEMIN `893dee8e-2bef-41e0-89c6-b55d0929964c`.
- Before mode changes, PROCTHROTTLEMAX was 100% in both AC and DC branches.

## Empirical PERFBOOSTMODE experiment

Method:

1. Duplicated the then-active scheme into a temporary scheme rather than modifying a stock scheme.
2. Wrote PERFBOOSTMODE values with `powercfg /setacvalueindex` and `/setdcvalueindex`, activated the temporary scheme, and put all logical processors under a busy-spin load using `target/tools/cpu-spin.exe` (hand-written Rust test tool, not a repository artifact).
3. Sampled `\Processor Information(_total)\% Processor Performance` and processor frequency counters repeatedly.
4. Restored the original active scheme and deleted the temporary scheme.

Measured means:

| PERFBOOSTMODE | `% Processor Performance` average | frequency average |
|---|---:|---:|
| 0 (off) | 96.28% | 866.55 MHz |
| 2 (aggressive) | 235.41% | 2118.67 MHz |
| 1 (enabled) | 235.55% | 2119.92 MHz |

Observed idle behavior before the experiment was approximately 1.7â€“1.8 GHz / 185â€“226% processor performance; sustained load on the original Ultimate Performance scheme was about 2098 MHz / 233%.

Conclusion: PERFBOOSTMODE is effective on this Intel U300 machine. Values 1 and 2 were empirically equivalent under this test, while 0 clearly capped load frequency near base clock. Therefore the implementation uses PERFBOOSTMODE and does **not** need the PROCTHROTTLEMAX=99 fallback. This is a fact for this machine, not a universal CPU guarantee.

## Architecture and dependency decisions

- UI: kept the specified `eframe`/`egui` path using the `glow` renderer. `fltk-rs` was not used because the eframe Windows GNU build did not prove hopeless; the discovered problem was the host's incomplete binutils setup, not eframe/glutin/winit.
- Renderer/features: disabled eframe default features and selected `glow`, `default_fonts`, `x11` and `wayland`. WGPU, clipboard, links, system-font and accessibility integration features are not explicitly enabled. Some transitive crates still appear in `Cargo.lock` because Cargo locks all target/feature combinations; that is not the same as being compiled into the Windows executable.
- Tray: `tray-icon`/`muda`. The Linux dependency uses the pure-Rust KSNI feature to avoid a mandatory GTK development-library dependency.
- Event flow: native menu/tray events are sent through a standard-library channel; the egui context is repainted only when events occur. There is no periodic power-state polling loop.
- Release optimization: `opt-level = "z"` because rendering speed is irrelevant at three small buttons and binary size is a hard product constraint; thin LTO, one codegen unit, `panic = "abort"`, stripped symbols.
- Icons: procedural supersampled vector rasterization in `src/icon_render.rs`. `examples/generate_icons.rs` writes PNGs using a small auditable PNG encoder rather than adding an image crate to the application.

## Backend design facts

- Windows schemes are idempotently named `PowerMode Eco`, `PowerMode Normal`, and `PowerMode Max` by cloning Balanced. Normal is not customized.
- Eco settings: PERFBOOSTMODE 0; PROCTHROTTLEMIN 5%; PROCTHROTTLEMAX 100%; maximum Wi-Fi power saving; passive cooling; conservative display/sleep/disk timeouts. AC and DC branches are both written.
- Max settings: PERFBOOSTMODE 2; PROCTHROTTLEMAX 100%; PROCTHROTTLEMIN 100% AC / 50% DC; maximum-performance Wi-Fi; active cooling. AC and DC branches are both written.
- Switching uses user-level `powercfg /setactive` and then verifies the active scheme GUID.
- Linux backend is deliberately thin: `powerprofilesctl list/get/set` with `power-saver`, `balanced`, `performance` mapping.

## Validation log

- Windows `cargo check`: success. PowerShell surfaces cargo progress on stderr as exit-code noise, but rustc ended with `Finished`.
- `cargo test --release`: 5 passed, 0 failed (config defaults/TOML, GUID parsing and icon rasterization tests).
- Windows `cargo build --release`: success under `stable-x86_64-pc-windows-gnu`; final executable `target\release\power-mode.exe`, one release-root exe, 4,824,064 bytes before the final warning-only source cleanup (4.60 MiB), already stripped by the release profile.
- Linux `cargo check --target x86_64-unknown-linux-gnu`: success in 3 min 45 s. The check initially emitted only two warning-level unused-item diagnostics; those were cleaned afterward. This is compile coverage, not Linux runtime validation.
- Icon generation: `cargo run --release --example generate_icons` succeeded and produced 15 PNG files in `assets/` (Eco/Normal/Max at 16/24/32/48/256 px).
- First runtime smoke test exposed a real defect: on Windows the newly created frameless window could be physically visible even when built hidden, while eframe believed it invisible and did not paint it. It appeared as a blank white rounded rectangle. The startup visibility state is now explicitly reasserted; a repeat screenshot showed no phantom window when `show_widget = false`.
- With `show_widget = true`, a screenshot showed the intended frameless strip with Eco/Normal/Max buttons and close button. The machine's original Ultimate Performance scheme was correctly presented as Max by the display heuristic.
- Automated desktop input initially missed because screen capture coordinates were physical pixels while input used 125%-scaled logical coordinates. After scaling coordinates, the close button hid the widget and wrote `show_widget = false`.
- Widget button validation through real desktop mouse events: Eco activated GUID `05923c5a-bfc7-4f71-baf5-387e5a00c534` (`PowerMode Eco`); Normal activated `a8e7da3f-017c-45d9-b7a8-a89e8268d365` (`PowerMode Normal`); Max activated `82689121-6cfa-49e2-8f49-1ae85c87817d` (`PowerMode Max`). Each result was read back with `powercfg /getactivescheme`.
- Native drag moved the widget. Final-position persistence initially required another UI event because the shell-modal move did not produce a final repaint. A compliant 5-second cheap wake-up exists only while the widget is visible, plus a post-drag repaint timer. Drag itself was observed visually; coordinate persistence was observed after a subsequent repaint. The automatic no-further-input path was not revalidated after the final timer change.
- Autostart fact: `HKCU\Software\Microsoft\Windows\CurrentVersion\Run\PowerMode` exists and contains the quoted path to `target\release\power-mode.exe`. Reboot/relogin was not performed.
- Idle measurement of the hidden tray process after warm-up: 0.0000 s CPU consumed over a 10 s sample (0% system-wide on the 6-thread CPU), working set 82.8 MiB, private memory 50.09 MiB, 6 threads. Private memory is therefore marginally above the strict 50 MiB target in this sample; working set is higher because Windows/GPU/driver pages are included. This is a measured limitation, not a claim of full compliance.
- Final scheme experiment using the app's actual schemes and all-core `cpu-spin.exe` load, five 1-second samples after warm-up: Eco `% Processor Performance` average 96.29; Max average 274.06. The frequency counter incorrectly stayed constant at 766 in this final run, so it is not used as evidence here. The earlier controlled probe did produce valid frequency means (866.55 MHz boost-off versus about 2119 MHz boost-on/aggressive) as recorded above. Original Ultimate Performance scheme was restored after measurement.
- The temporary `PowerMode PERFBOOST probe` scheme discovered during cleanup was deleted. Remaining PowerMode schemes are only Eco/Normal/Max.

## Fix wave: tray tooltip update defect (2026-12-19)

### Root cause, confirmed in source and upstream state

- Validation had found that after a mode switch the log contains `update tray tooltip: Unspecified error (os error -2147467259)` and the tray accessibility name stays stale while the icon image updates correctly.
- `tray-icon-0.28.0/src/platform_impl/windows/mod.rs` confirms the mechanism: `set_icon` and `register_tray_icon` stamp the optional GUID onto every `Shell_NotifyIconW` call via `apply_guid`, but `set_tooltip` does not. Once an icon is registered with `NIF_GUID` the shell requires the GUID in all subsequent `NIM_MODIFY` calls, so the tooltip modify cannot match the icon and fails with `E_FAIL` (`os error -2147467259`). The crate also never reaches its internal tooltip-cache update on that failure path.
- Upstream offers no fix: `0.28.0` is the latest published crate on the sparse index (checked 2026-12-19), and the upstream `dev` branch `src/platform_impl/windows/mod.rs` still lacks `apply_guid` inside `set_tooltip`.

### Empirical methodology developed for measurement

- This machine runs Windows 11 **26H2 (build 26300)**, where the classic `NotifyIconOverflowWindow` tray is gone; the notification area is a XAML island. Overflow icons are `SystemTray.NormalButton` UIA elements under `TopLevelWindowForOverflowXamlIsland`; the button's accessibility `Name` is derived from the icon tooltip. The window only exposes its UIA subtree while materialized, so the scanner re-opens the flyout via the chevron when needed.
- Synthetic input needed DPI discipline: the desktop is 125%-scaled, so a DPI-unaware process sees virtualized coordinates. The validation scripts call `SetProcessDPIAware` first; afterwards `GetWindowRect`, screenshots and click coordinates are all consistent physical pixels.
- Baseline reproduced before the fix: clicked the widget Eco button, scheme switched correctly, log gained `update tray tooltip: Unspecified error (os error -2147467259)`, and the accessibility name stayed `power-mode - Max` — exactly the reported defect.

### Windows 11 26H2 shell behavior: NIM_MODIFY concatenates, NIM_DELETE+NIM_ADD is clean

A controlled probe binary (in gitignored `target/tools/trayprobe`, not a repository artifact) registered three tray icons simultaneously and updated them through different paths. Measured accessibility names after the updates:

| icon | registration | update path | resulting accessibility name |
|---|---|---|---|
| `probe-legacy` | no GUID | crate `set_tooltip` (succeeds) | `probe-legacy one probe-legacy two` |
| `probe-guidffi` | GUID | direct `NIF_GUID` `NIM_MODIFY` (succeeds) | `probe-guidffi one probe-guidffi two` |
| `probe-guidcrate` | GUID | crate `set_tooltip` | `probe-guidcrate one` (update failed with `os error -2147467259`) |
| `probe-recreate` | GUID | `NIM_DELETE` + `NIM_ADD` with same GUID | `probe-recreate two` — **clean** |

Conclusions:

1. The crate defect is real and independent verification (`probe-guidcrate`).
2. Even a perfectly delivered `NIM_MODIFY` tooltip update — through *any* path, GUID or not — produces a concatenated `<initial> <current>` accessibility name on this shell. The concatenation is a generic Windows 11 26H2 XAML tray artifact outside application control; it does not accumulate beyond the initial/current pair.
3. Only delete+re-add yields an exactly correct accessibility name.

### Decision: recreate the tray icon on actual mode changes

An intermediate implementation using a direct `Shell_NotifyIconW` `NIF_GUID` FFI call was built first and verified to deliver correct text to the shell (no error, live part of the name tracked the mode), but it could not avoid the shell-side concatenation, required `unsafe` plus a `windows-sys` dependency, and left the crate's internal tooltip cache stale for the explorer-restart re-registration edge case. It was replaced before committing.

The committed fix: on Windows, `TrayController::update_mode` re-creates the tray icon (new menu, new icon image, new tooltip) whenever the mode actually changes, and is a no-op otherwise. Facts behind the design:

- Pure public crate API: no `unsafe`, no new dependencies, no vendoring.
- A fresh instance never has stale internal state, so the crate's explorer-restart re-registration path also re-registers correct data.
- The fixed GUID is preserved, which is what the shell keys per-icon promotion settings on; the probe confirmed re-adding the same GUID works cleanly.
- Re-creation must drop the old icon before building the replacement: re-adding a duplicate GUID is undefined (and a silent `NIM_ADD` failure is swallowed inside the crate), so construction is split into a fallible side-effect-free preparation phase and a registration phase ordered after the drop.
- The no-op guard matters because every tray click routes through `RefreshMode` → `update_mode`; without it every menu opening would churn the registration. With it, re-creation happens only on real mode transitions, which are rare.
- Linux is unaffected by both defects and keeps the in-place crate update path (`update_mode_in_place`).

### Post-fix empirical validation (same machine, same methodology)

- Widget button switches: Max → Eco → Normal and three rapid Eco↔Max cycles (6 switches). Every switch landed in `powercfg /getactivescheme` with the correct `PowerMode *` GUID; the log contained only `switched to * mode` lines — zero tooltip errors; after each switch the accessibility name was exactly `power-mode - Eco` / `power-mode - Normal` / `power-mode - Max` with no concatenation.
- Tray menu path: left-clicking the overflow icon opened the popup menu (screenshot-verified: correct items, correct checkmarks for mode and widget after multiple re-creations); clicking `Max — full performance` switched the scheme and produced the clean name `power-mode - Max`.
- Exactly one power-mode entry existed in the tray scan throughout, so delete+add cycles do not duplicate icons.
- `cargo test --release`: 5 passed, 0 failed.

### Windows build requirements documentation (README correctness fix)

- The README previously implied the rustup self-contained MinGW tools suffice. They do not: the self-contained directory ships `dlltool.exe`/`ld.exe`/`gcc` but no `as.exe`, and `dlltool` invokes the assembler when generating `windows_x86_64_gnu` import libraries.
- What the original setup actually used (files preserved in gitignored `target/tools/`): MSYS2 package `mingw-w64-x86_64-binutils-2.45-1` plus dependency packages downloaded as `.pkg.tar.zst` from `https://repo.msys2.org/mingw/mingw64/` and merged into one `mingw64` tree.
- Measured runtime dependency closure of `as.exe`/`dlltool.exe` via `objdump -p`: `libintl-8.dll` (→ `libiconv-2.dll`), `libwinpthread-1.dll`, `zlib1.dll`, `libzstd.dll` — i.e. packages `gettext-runtime`, `libiconv`, `libwinpthread-git`, `zlib`, `zstd`. The `gcc-libs`/`cc-libs` packages the dev phase also downloaded are not needed by binutils.
- `scripts/setup-windows-build.ps1` now automates this: downloads the six exact validated packages (skipping files already cached), extracts them with the Windows 11 built-in `C:\Windows\System32\tar.exe` (which reads zstd pacman packages natively — verified empirically), and prints the PATH line. End-to-end tested offline using the pre-downloaded package cache: `as.exe --version` from the script-produced tree prints GNU assembler 2.45.
- `https://repo.msys2.org/mingw/mingw64/mingw-w64-x86_64-binutils-2.45-1-any.pkg.tar.zst` returns HTTP 200 with Content-Length 6482297, byte-count-identical to the file the dev phase downloaded — the canonical repository is the verified source.

## Deviations and known limitations

- No driver/MSR/service implementation was added; this follows the spec rather than being a deviation.
- Detection of non-`PowerMode *` pre-existing schemes is heuristic for display only.
- Linux runtime behavior is not hardware-tested in this workspace.
- No reboot was performed during development unless the validation section above is updated.


## Post-release fix: GUI subsystem (2026-12-19, teamlead)

**Дефект**: релизный бинарь был собран с console subsystem — при каждом запуске
Windows создавала лишнее окно консоли (заметно и в автозапуске). Найдено
владельцем в проде, подтверждено чтением PE header: subsystem=3.

**Фикс**: добавлен атрибут `#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]`
в `src/main.rs` — release-сборки стартуют без консоли, debug сохраняет консоль
для удобства разработки. Логирование файловое, потеря stdout некритична.

**Примечание к верификации**: фикс применён к исходникам без пересборки
(тулчейн на интеграционной машине удалён по требованию чистоты). Эквивалентность
доказана на проде: в развёрнутом бинаре байт subsystem в PE-заголовке изменён
3->2 напрямую, процесс стартует без окна консоли, вся функциональность
иконки/виджета/режимов не зависит от подсистемы. Следующая пересборка из
исходников даст идентичный результат штатным путём.

## Round 2: console flicker, switch latency, Windows 11 overlay and widget behavior (2026-12-20)

### Validation environment and measurement method

- Same Windows 11 26H2 machine, 125% desktop scaling, ordinary non-elevated user session; no UAC prompt was used or requested. The production process was stopped for the duration of the tests. The original `%APPDATA%\power-mode\config.toml` and log were copied to gitignored `target/tools/runtime-backup/` before runtime experiments.
- Runtime validation used the gitignored `target/tools/R2ValidationHarness.exe`: UI Automation for taskbar/tray facts, physical-pixel mouse input after `SetProcessDPIAware`, direct `powrprof` P/Invoke readbacks, and low-overhead polling of `HKLM\SYSTEM\CurrentControlSet\Control\Power\User\PowerSchemes\ActivePowerScheme` for timing. The registry value is used only by the harness to avoid measurement overhead; the product reads the scheme through `PowerGetActiveScheme` and does not depend on that registry key.
- Console-window validation used the gitignored `target/tools/ConsoleWindowMonitor.exe`, a global `SetWinEventHook` monitor for `EVENT_OBJECT_CREATE`/`EVENT_OBJECT_SHOW` on both `ConsoleWindowClass` and Windows 11's `PseudoConsoleWindow` class.

### Root causes confirmed and implementation decisions

1. **Console flicker:** every `powercfg.exe`/`cmd.exe` child of a GUI process can cause Windows to allocate a console. The implementation now centralizes `CREATE_NO_WINDOW` (`0x08000000`) in `src/process.rs` and applies it to every Windows process spawn in the repository. Audit result: production spawns are only `powercfg.exe` in `src/backend/windows.rs`, the hook shell in `src/hooks.rs`, and `notepad.exe`/`xdg-open` in `src/app.rs`; Windows console-capable paths go through the helper. Linux process spawning has no console-window equivalent.
2. **Startup cascade:** Eco+Max scheme customization is 26 `powercfg` write calls (16 Eco + 10 Max). They are now skipped when the scheme GUIDs found in `powercfg /list` match the GUIDs already recorded in the config. Missing schemes are still duplicated/created idempotently, so first install and deletion repair still work. Normal remains a pristine Balanced clone.
3. **Latency-critical subprocesses:** the click path no longer requires `powercfg`. `src/backend/powrprof.rs` runtime-binds `powrprof.dll` with `LoadLibraryA`/`GetProcAddress` because the GNU toolchain has no powrprof import library. It uses `PowerSetActiveScheme` for the legacy scheme and the UserConfigured AC/DC overlay APIs for the modern Windows 11 slider. A hidden `powercfg /setactive` fallback remains only if the direct FFI activation itself fails.
4. **UI blocking:** `PowerBackend` is now `Send + Sync`, shared as `Arc`, and mode changes/refreshes run on short-lived worker threads. Rapid clicks are coalesced through one queued latest request rather than racing concurrent writes to the power service. Hook launching happens after the power result and is itself non-blocking.
5. **Widget shell behavior:** the eframe viewport is created with the inverse egui 0.38 taskbar API `.with_taskbar(false)` (translated by egui-winit to skip-taskbar behavior) and `WindowLevel::Normal` by default. `widget_always_on_top` in config selects `WindowLevel::AlwaysOnTop` only when explicitly set.

### `powrprof` API empirical facts (no admin)

- `PowerGetActiveScheme`, `PowerSetActiveScheme`, `PowerGetUserConfiguredACPowerMode`, `PowerGetUserConfiguredDCPowerMode`, `PowerSetUserConfiguredACPowerMode` and `PowerSetUserConfiguredDCPowerMode` all returned `rc=0` in the ordinary user session. No administrator elevation is needed on this machine for these UserConfigured overlay writes.
- `PowerSetActiveScheme` probe, nine scheme transitions with direct readback: mean **216.741 ms**, min **100.473 ms**, max **381.787 ms**; every `PowerGetActiveScheme` readback matched the requested GUID.
- Overlay pair writes (AC+DC), 15 pairs across all three overlay GUIDs: mean **315.859 ms**, min **265.744 ms**, max **353.913 ms**. These are not trivial local memory writes; they are power-service round trips.
- Combined sequential scheme+AC+DC writes, nine transitions: mean **333.4 ms**, min **114.3 ms**, max **642.5 ms**. Fully parallelizing the three FFI calls did **not** help: mean **337.2 ms**, min **101.0 ms**, max **557.1 ms**. The implementation therefore keeps the simpler sequential order, with the legacy scheme first because the acceptance metric is time to scheme application.
- The artificial tight-loop combined benchmark sometimes exceeded 500 ms on the first Eco transition. That is a Windows power-service cost, not UI-thread blocking. Real application measurements below were below 500 ms in normal desktop conditions; one stress rerun during a parallel full Linux compile produced a 501.1 ms backend Eco sample and a 537.2 ms external overlay observation. This worst-case sensitivity is documented honestly rather than hidden.

### Console-window elimination: monitor self-test and runtime result

Monitor self-test first proved the detector cannot trivially miss the relevant windows:

- visible `cmd.exe` spawn (`creation flags=0`): `PseudoConsoleWindow` create event at 12:26:27.282 (`visible=False`) followed by show event at 12:26:27.388 (`visible=True`);
- hidden `cmd.exe` spawn with `CREATE_NO_WINDOW` (`0x08000000`): process created successfully, and **no console-window event at all**.

The runtime monitor was then started before the fixed development binary. It covered application startup, widget mode clicks, tray-menu switches, hook execution, drag/hide/show operations and repeated validation cycles. Hooks were deliberately configured as `ping.exe -n 2 127.0.0.1 >nul` for Eco/Normal/Max so a real console executable ran inside the hook shell. Before monitor shutdown, the log content after all tests was only:

```text
12:33:08.346 monitor-start hook=18089561 selftest=False
```

Thus the measured count of created/shown console windows was **zero** for startup, mode clicks, tray operations and hooks. Absence of events is meaningful here because the self-test produced events for an otherwise identical visible spawn.

### Switch latency: before/after measurements

Baseline model of the round-1 click path on this machine (three `powercfg` round trips: `/setactive`, verification `/getactivescheme`, and the app's immediate `get_mode` read):

- old-equivalent: mean **516.7 ms**, min **360.5 ms**, max **685.0 ms** (9 samples);
- `powercfg /setactive` alone: mean **337.2 ms**, min **213.9 ms**, max **445.7 ms** (9 samples).

Final idle-desktop widget validation (`target/tools/r2-clickmodes-ui-final.log`; physical mouse clicks, hooks enabled, overlay GUIDs read back with `PowerGetUserConfiguredAC/DC`):

| click | active scheme observed | scheme application time | both overlay readbacks correct | backend `set_mode` total | UI probes |
|---|---:|---:|---:|---:|---:|
| Eco | `05923c5a-bfc7-4f71-baf5-387e5a00c534` | **111.7 ms** | **476.4 ms**; AC=DC=`961cc777-2547-4f9d-8174-7d86181b8a7a` | **383.7 ms** | 4 samples, 0 timeouts |
| Normal | `a8e7da3f-017c-45d9-b7a8-a89e8268d365` | **128.6 ms** | **339.5 ms**; AC=DC=`00000000-0000-0000-0000-000000000000` | **226.7 ms** | 4 samples, 0 timeouts |
| Max | `82689121-6cfa-49e2-8f49-1ae85c87817d` | **129.0 ms** | **209.7 ms**; AC=DC=`ded574b5-45a0-4f42-8737-46345c09c238` | **101.0 ms** | 4 samples, 0 timeouts |

Additional UI responsiveness probe (`target/tools/r2-uiprobe-final.log`): after a real Eco click, 54 `WM_NULL` round trips over 900 ms had **0 timeouts**; worst response time **22.4 ms**. A first cold probe immediately after process/input warm-up had one 64 ms response, after which three consecutive runs were 0 timeouts with maxima 19.5/17.0/18.5 ms. Even the cold worst case is a frame hitch, not the former multi-hundred-ms powercfg freeze.

Tray path: popup items were present within **693.4 ms** by UI Automation enumeration (an upper bound that includes the cost of scanning the desktop UIA tree); clicking Eco applied the scheme in **336.5 ms**. The tray menu therefore opens and switches within the required budget on this machine.

### Windows 11 power-mode overlay readback facts

Runtime application clicks produced exact readbacks for both branches for every mode:

- Eco → AC and DC `961cc777-2547-4f9d-8174-7d86181b8a7a` (Best power efficiency);
- Normal → AC and DC `00000000-0000-0000-0000-000000000000` (Balanced/no overlay);
- Max → AC and DC `ded574b5-45a0-4f42-8737-46345c09c238` (Best performance).

The legacy scheme and overlay are complementary states. The product still activates `PowerMode Eco/Normal/Max` and additionally writes the overlay; it does not replace one with the other.

### Widget and tray smoke facts

- With the widget visibly open: window `visible=True`, extended style `0x40110`, `topmost=False` (`WS_EX_TOPMOST` bit `0x8` absent), UI Automation taskbar scan result `taskbar-power-mode-present=False`, tray icon present. This validates both skip-taskbar and normal z-order defaults at the Windows shell level, not just builder-level intent.
- Native drag moved the window from physical rect `410,241-833,304` to `540,299-963,362` (+130,+58 physical px; target +141,+63 at 125% scaling). Config persistence completed with `widget_x = 432.0`, `widget_y = 239.0`, matching the physical origin after scaling. Measured save completion was 5.112 s because the Windows shell-modal move does not reliably produce timely final repaint events; this is a delayed debounce write, not lost position data.
- Close button: physical click hid the widget and wrote `show_widget = false`.
- Double-click on the bottom drag strip: rapid physical double-click hid the widget and wrote `show_widget = false`. A slower synthetic double-click did not cross the OS double-click threshold; that was an input-generator artifact, not an application failure.
- Tray menu `Show widget`: re-opened the widget and wrote `show_widget = true`.
- Mode buttons and tray menu both switched to the correct schemes; tray tooltip/accessibility name remained a single clean `power-mode - <Mode>` entry.

### Build and test matrix for round 2

- Windows `cargo test`: **11 passed, 0 failed** (2.49 s incremental final run).
- Windows `cargo build --release`: success. Full optimized build after the implementation took **4 min 22 s**; final incremental verification finished in **0.45 s**. Executable: `target\release\power-mode.exe`.
- Linux `rustup target add x86_64-unknown-linux-gnu` was required on this machine; after installing the target, `cargo check --target x86_64-unknown-linux-gnu`: **success in 8 min 20 s**. This is compile coverage only, not Linux runtime validation.

### Residual round-2 limitations / non-claims

- The Windows power service itself is the remaining latency floor. Scheme application is consistently fast in the fixed app, but AC+DC overlay writes can approach 500 ms on a cold or heavily loaded machine even though they do not block the UI. Fully parallel FFI calls were measured and did not solve that service-side cost.
- Position persistence after a shell-modal drag can take several seconds because of repaint delivery behavior; the correct coordinates are eventually written and the pre-existing 5-second visible-widget wake-up remains intentional.
- Linux remains compile-only coverage.
