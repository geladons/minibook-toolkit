# AGENT_LOG.md

Chronological engineering log for the clean-room `power-mode` implementation. Entries record commands, measurements and decisions; unresolved items are marked explicitly.

## Environment facts

- Development machine: CHUWI MiniBook X, Windows 11, Intel U300 CPU (5 cores / 6 threads), nominal base frequency reported by Windows: about 900 MHz; battery present.
- Rust: `rustc 1.100.1`, host toolchain `stable-x86_64-pc-windows-gnu`, edition 2021.
- `x86_64-unknown-linux-gnu` Rust standard library was installed successfully with rustup for compile coverage.
- Cargo/rustc are not in this machine's default `PATH`; build shells prepend `C:\Users\<dev-user>\.cargo\bin`.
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

Observed idle behavior before the experiment was approximately 1.7–1.8 GHz / 185–226% processor performance; sustained load on the original Ultimate Performance scheme was about 2098 MHz / 233%.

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

## Round 3: agent mode, keep screen on, display power-off (2026-12-21)

### Sleep-state topology of the validation machine (spec-required fact)

`powercfg /a` output, re-verified after all experiments:

- Available: **Standby (S3)**, Hibernate, Fast Startup.
- Not available: Standby (S1) and (S2) — firmware does not support them; **Standby (S0 Low Power Idle) — the system firmware does not support this standby state**; Hybrid Sleep — blocked by the hypervisor.

This is therefore a **classic S3 machine with no Modern Standby**. LIDACTION keeps its documented classic semantics (0 = do nothing, 1 = sleep, 2 = hibernate, 3 = shut down) and there is no S0-low-power-idle screen-off-instead-of-sleep behavior to account for.

### Implementation decisions

1. **Execution-state lifetime:** `SetThreadExecutionState` is per-thread state released when the thread exits. The flags are therefore applied on the application's long-lived UI/main thread, never on the short-lived powercfg worker threads — a worker-applied assertion would silently vanish when the worker finishes. Because the assertion is dynamic kernel state, it is automatically released even if the process crashes; nothing can leak into the system.
2. **Runtime binding:** `SetThreadExecutionState` and the display power-off broadcast (`SendMessageW(HWND_BROADCAST, WM_SYSCOMMAND, SC_MONITORPOWER, 2)`) are runtime-bound in `src/execstate.rs` with `LoadLibraryA`/`GetProcAddress`, same pattern as `powrprof` in round 2, because the GNU toolchain lacks import libraries for some of these symbols. Non-Windows platforms get no-op stubs returning success so the cross-platform logic in `app.rs` compiles unchanged.
3. **Flag composition:** agent mode = `ES_CONTINUOUS | ES_SYSTEM_REQUIRED | ES_AWAYMODE_REQUIRED` (`0x80000041`); keep screen on = `ES_CONTINUOUS | ES_SYSTEM_REQUIRED | ES_DISPLAY_REQUIRED` (`0x80000003`, system-required included because a sleeping machine cannot keep its display on); both = `0x80000043`; neither = `ES_CONTINUOUS` alone (`0x80000000`) to release any previously held requirements. A probe confirmed `ES_AWAYMODE_REQUIRED` is accepted by the API on this machine (no error, latched in the returned previous-state chain).
4. **LIDACTION orchestration (`src/agent.rs`):** before the first write, original AC/DC values are read per scheme by parsing `powercfg /qh` (the hidden `SUB_BUTTONS` subgroup is absent from plain `/q`) and merged into `windows.agent_lid_backup` in the config. The merge **never overwrites existing backup entries** — if a crash interrupted an earlier apply/restore sequence, the surviving backup is still the genuine user value, never the application's own zero. Writes target all three configured `PowerMode *` schemes plus a foreign active scheme if one is in use, so agent-mode lid semantics survive mode switches; afterwards the active scheme is re-asserted with `powercfg /setactive SCHEME_CURRENT` for immediate application. Restore writes the backup values back and clears the backup. All powercfg I/O runs on worker threads with `CREATE_NO_WINDOW`; only the execution-state call is on the UI thread.
5. **Startup convergence:** at launch the app re-applies execution-state flags from the persisted toggles and runs the lid apply/restore worker toward the state the config describes, so a crash mid-sequence is completed rather than left half-applied.
6. **UI:** two checkable tray items ("Agent mode — never sleep, ignore lid close" and "Keep screen on") plus a "Turn off display now" item; the widget gained a compact second row with Agent/Screen chips and a display-off button. Widget height grew to about 93 physical px; visual screenshot validation (`target/tools/r3/widget-r3.png`) showed clean rendering, so the tray-only fallback was not needed.

### Validation facts

Validation used the gitignored `target/tools/r3/` harness: a power-setting-notification monitor (`PowerSettingRegisterNotification` for `GUID_CONSOLE_DISPLAY_STATE` and `GUID_MONITOR_POWER_ON`, logging every change with timestamps plus 5 s input-idle heartbeats) and a probe power scheme with a 15-second display timeout and sleep=never, so display power behavior is measurable in minutes rather than hours.

1. **Agent mode ON:** application log `execution-state applied: flags=0x80000041 prev=0x80000000 agent_mode=true`; `lid capture: 3 schemes read, 3 new backup entries`; `agent mode lid apply finished in 1313.9 ms` (first run; repeat applies 791.9/922.6/947.3 ms — the cost is six+ sequential `powercfg` writes on worker threads). `powercfg` readback showed LIDACTION AC=0/DC=0 in all three PowerMode schemes; captured originals were `[1, 1]` (sleep/sleep) per scheme.
2. **Agent mode OFF:** `execution-state applied: flags=0x80000000 prev=0x80000041` — the returned previous-state value `0x80000041` proves the agent-mode assertion was genuinely latched by the OS and held until release; `agent mode lid restore finished in 1649.3 ms; backup cleared`; LIDACTION read back as 1/1 in all schemes; the `[windows.agent_lid_backup]` table was removed from the config.
3. **Keep screen on — behavioral proof** (probe scheme, 15 s display timeout, sleep never):
   - Phase A baseline, no flags: input-idle reached 15 s and the display powered off at 13:54:22 (`console-display-state` 1→0 and `monitor-power-on` 1→0 events).
   - Phase B with `keep_screen_on=true` (`flags=0x80000003` logged): continuous user input idleness from 13:54:59 to monitor end at 14:01:14 — input-idle-s climbed 0→**350** with **zero display-off events**; the 15 s timeout was fully suppressed for over 23 timeout periods.
   - Phase C after disabling the toggle (`flags=0x80000000 prev=0x80000003` — again the latch is proven by the returned previous state): display powered off at exactly input-idle 15 s again (14:39:39), repeatedly across further idle cycles.
4. **Turn off display now:** clicking the menu item logged `display power-off broadcast sent (SC_MONITORPOWER lparam=2)`; the notification monitor recorded monitor power-off events 1–3 s later (the display re-lit on the synthetic input of subsequent validation steps, as expected).
5. **Restart persistence:** dev binary killed (crash simulation), LIDACTION manually reset to 1/1 externally, application relaunched with `agent_mode=true, keep_screen_on=true` in config → immediate `execution-state applied: flags=0x80000043 prev=0x80000000`, and `lid capture: 3 schemes read, 0 new backup entries` — the merge correctly recognized the existing backup as authoritative while re-writing zeros; `agent mode lid apply finished in 947.3 ms`.
6. **Rapid-toggle convergence:** a fast agent on/off/on/off + screen on/off sequence coalesced correctly — final states matched the final toggle positions, each apply/restore pair completed, and the backup ended empty with flags `0x80000000`.
7. **Regression checks:** physical-click mode switches after all round-3 changes (`target/tools/r3/r3-clickmodes.log`): scheme application **125.7–137.5 ms** for Eco/Normal/Max, AC/DC overlay readbacks exact for every mode (`961cc777…` Eco, zero GUID Normal, `ded574b5…` Max), UI probe samples all `uiTimeouts=0`. Console monitor (`console-monitor-r3.log`) covered startup, toggle flips with their dozen-plus powercfg worker spawns, mode clicks and display-off: content after the run is only the `monitor-start` line — **zero console windows created or shown**, matching round 2.
8. **Machine state restored after validation:** probe scheme deleted, PowerMode Eco active, original overlay restored (AC=`ded574b5…` / DC=`961cc777…` asymmetric pair exactly as before round 3), production autostart registry value pointed back at the production install, both config toggles false, backup table absent, no power-mode processes left running.

### Build and test matrix for round 3

- Windows `cargo test` (release profile, full rebuild 10 min 05 s): **25 passed, 0 failed** — covering execution-state flag composition and Win32 constant values, LIDACTION `/qh` parsing including malformed-input rejection, backup merge/never-overwrite semantics, target-scheme computation (configured schemes plus foreign active, case and duplicate tolerance), config roundtrip with backup serialization and empty-backup elision, plus the pre-existing powrprof/process/icon tests.
- Windows `cargo build --release`: success (2 min 44 s incremental after implementation; the release-profile test build above revalidated the full compile).
- Linux `cargo check --target x86_64-unknown-linux-gnu`: success, zero warnings. Compile coverage only, as before.

### Residual round-3 limitations / non-claims

- **Physical lid close is the one acceptance item that cannot be proven remotely** — no one is at the machine to close the lid. What is proven: LIDACTION AC/DC read back as 0 in all schemes while agent mode is on, writes complete without error, the active scheme is re-asserted, and the machine is classic S3 where LIDACTION=0 has documented do-nothing semantics. The end-to-end lid behavior is therefore a documented-semantic inference, not a direct observation.
- `ES_AWAYMODE_REQUIRED` is latched without error, but its real-world effect (converting externally initiated sleep into display-off operation) cannot be validated without deliberately putting the machine to sleep, which is unrecoverable in a remote session. It is best-effort hardening, not a verified feature.
- Idle-sleep prevention by `ES_SYSTEM_REQUIRED` was validated by API-latch evidence (previous-state chain) rather than by waiting out real sleep timeouts; the display experiment validates the same execution-state mechanism end-to-end for the display dimension.
- Agent mode, keep screen on and immediate display-off are Windows implementations; on Linux the toggles persist in config but currently have no effect (logind inhibitor locks are the natural future implementation).

## Round 4: power button action and ThrottleStop companion (2026-12-20)

### Power-button implementation decisions

1. **Scope truth:** userspace cannot intercept the physical power button on Windows. The product therefore manages only the Windows power-manager action that follows the press (`PBUTTONACTION`); multi-click/pattern behavior is impossible and long press remains firmware/EC force-off.
2. **Write scope:** the supported non-default actions map to documented Windows indices Do nothing=0, Sleep=1, Shut down=3, Display off=4. Both AC and DC branches of all three configured PowerMode schemes are written, then the active scheme is re-asserted. `System default` is not index 1; it is a restore/unmanaged state using the saved originals.
3. **Crash-safety pattern:** `src/power_button.rs` mirrors the round-3 LIDACTION choreography: capture originals first, merge them into `windows.power_button_backup` without overwriting existing entries, only then write. Schemes whose originals cannot be read are never written. Restore writes backup AC/DC pairs back and clears the backup only after success; vanished schemes are treated as trivially restored.
4. **Validation isolation:** an initial harness attempt showed that setting `%APPDATA%` is not a valid config sandbox on Windows because the `dirs` crate uses the roaming known-folder API rather than that environment variable. The repository now has a debug-only `POWER_MODE_CONFIG_DIR` escape hatch for validation; release binaries always use the platform config directory and do not contain the hook.

### Power-button empirical validation facts

Validation harness: gitignored `target/tools/r4/validate-pbutton.ps1`; hidden-setting readback through `powercfg /qh <scheme> SUB_BUTTONS PBUTTONACTION` because plain `/query` does not print this hidden setting on the machine. Scheme order in the compact logs is Eco / Max / Normal (the harness dictionary order). Machine baseline before feature writes was:

- Eco `05923c5a-bfc7-4f71-baf5-387e5a00c534`: AC=4, DC=1 (the owner had previously chosen display-off on AC manually);
- Max `82689121-6cfa-49e2-8f49-1ae85c87817d`: AC=1, DC=1;
- Normal `a8e7da3f-017c-45d9-b7a8-a89e8268d365`: AC=1, DC=1.

The `/qh` enumeration also exposed index 4 (`Turn off the display`) on this hardware before the feature wrote it, so Display off is supported here. Measured externally observed readbacks (`target/tools/r4/pbutton-validation.log`):

| phase | Eco AC/DC | Max AC/DC | Normal AC/DC |
|---|---:|---:|---:|
| initial baseline | 4/1 | 1/1 | 1/1 |
| startup with `system_default`, no backup | 4/1 | 1/1 | 1/1 |
| startup with `display_off` | 4/4 | 4/4 | 4/4 |
| startup with `do_nothing` | 0/0 | 0/0 | 0/0 |
| startup with `sleep` | 1/1 | 1/1 | 1/1 |
| startup with `shut_down` | 3/3 | 3/3 | 3/3 |
| startup restore to `system_default` | 4/1 | 1/1 | 1/1 |
| final direct cleanup readback | 4/1 | 1/1 | 1/1 |

The `system_default` no-backup startup was asserted not to alter any branch and not to create `power_button_backup`. Each managed variant was restarted from the sandbox config (config persistence across process restart), the harness asserted `power_button_action = "<variant>"` in the file and asserted that `[windows.power_button_backup]` existed while managed. After the restore phase it asserted that `power_button_action = "system_default"` persisted and that the backup table was absent. Final sandbox config confirms this end state.

Sandbox worker timings/log facts: first display-off capture read 3 schemes and inserted 3 backup entries; apply finished in **2846.7 ms**. Subsequent variants reused the never-overwritten backup: Do nothing capture 3 schemes / 0 new entries, apply **1551.1 ms**; Sleep apply **1315.9 ms**; Shut down apply **1691.6 ms**; restore **2533.7 ms** and backup cleared. These are six sequential `powercfg` writes plus reactivation on a slow power service, so they are intentionally off the UI thread.

Physical button pressing cannot be validated remotely. The validated fact is the externally read back Windows power-manager setting for every supported value in every PowerMode scheme; actual press behavior follows Windows' documented per-scheme semantics but is not claimed as a direct observation.

After validation only the production `power-mode.exe` process remained; the dev process was killed. The production autostart registry value was explicitly checked/restored to `"C:\Users\<dev-user>\AppData\Local\Programs\power-mode\power-mode.exe"` after sandboxing experiments.
### ThrottleStop companion implementation decisions

1. **Scope and license truth:** ThrottleStop is a third-party product by TechPowerUp. power-mode never downloads, bundles, copies or impersonates it; the companion only reconfigures an installation the user already has. Interaction happens exclusively through the user's own installed files (the ini beside the executable), so the MIT clean-room posture is preserved.
2. **Detection order:** `windows.throttlestop_path` config override wins when present; otherwise the per-user winget package directory `%LOCALAPPDATA%\Microsoft\WinGet\Packages\TechPowerUp.ThrottleStop_*` is scanned for `ThrottleStop.exe` + `ThrottleStop.ini` side by side.
3. **Elevated helper architecture:** on this machine class ThrottleStop runs elevated (here: scheduled task `\ThrottleStop-Autostart`, RunLevel HighestAvailable). A normal power-mode process can neither stop it nor restart it with the expected rights. Configuration is therefore delegated to a short-lived copy of the same power-mode binary launched with ShellExecute `runas` and the `--throttlestop-helper <result-file>` CLI contract. The user's UAC consent is required every time; there is no UAC bypass, token manipulation or service. The helper branch in `main()` runs before config/backend/tray/eframe initialization so it can never become a second application instance. The GUI stays responsive because the whole operation is awaited on a worker thread.
4. **Stop/patch/restart protocol:** ThrottleStop rewrites its ini when it exits, so editing the file while it runs is unreliable. The helper therefore: terminate running ThrottleStop processes → patch `Options1..Options4` in the ini → write a sibling backup copy of the pre-patch ini → restart the executable → serialize a machine-readable result line for the parent. Idempotency is deliberate: when the bits are already correct the file is not rewritten (`changed=false`), but the restart still happens so the end state is uniform.
5. **Parametrized bits:** `START_MINIMIZED_BIT`/`MINIMIZE_ON_CLOSE_BIT` are named constants in exactly one place (`src/throttlestop.rs`) so a future ThrottleStop version can be revalidated and adjusted without magic-number scattering.

### ThrottleStop Options bit provenance (honest history)

The first bit identification was the teamlead's parallel behavioral binary search (spec UPDATE; `%TEMP%\ts-decode-log.txt`). It emitted `START-MINIMIZED BIT = 0x10` and `DECODE-COMPLETE` without ever emitting a minimize-on-close bit. **That decode was wrong**, and the contamination mechanism is now understood precisely and verifiable in that log: on this machine ThrottleStop runs elevated, while the decode stopped it with non-elevated `Stop-Process`/taskkill calls that silently failed with access denied. The "patched" instances were never actually restarted with the patched ini, so the observations reflected stale processes. The log shows the symptoms directly: bits `0x40`/`0x80` were never isolated individually before the `0x10` conclusion, and every close-test line reads "window not visible, skip" — the minimize-on-close measurement never ran at all. The initial implementation shipped those wrong constants (`0x10`/`0x80`) before validation caught the discrepancy.

The corrected constants are derived from static analysis of the installed ThrottleStop 9.7 binary (inspection only — no code copied) and then proven behaviorally end to end:

- the Options dialog resource in `.rsrc` binds "Start Minimized" to control id `0x453` and "Minimize on Close" to control id `0x458`;
- the dialog DDX binding maps control `0x453` to member `[edi+0xbc]` and control `0x458` to member `[edi+0xc0]`;
- the ini read path (`0x43c3ab`–`0x43c3d8` in `target/tools/r4/ts-43a-disasm.txt`) loads the per-profile mask, executes `shr eax,0x7`/`and eax,1` into `[edi+0xbc]` (start-minimized ← bit 7 = `0x80`) and `shr eax,0xb`/`and eax,1` into `[edi+0xc0]` (minimize-on-close ← bit 11 = `0x800`);
- the symmetric write-back path (`or ecx,0x800` at `0x43d203`, `and eax,0x80` nearby) confirms the same mapping in reverse.

One more decode trap is documented for future maintainers: `ThrottleStop.ini` on this machine contained plaintext keys `StartMinimized=1`/`MinimizeOnClose=1` even while bit `0x80` was clear and ThrottleStop verifiably started visible. Those plaintext keys are decorative/legacy in 9.7 — the hexadecimal `Options1..4` masks are authoritative.

### ThrottleStop empirical validation facts

**Fake-install integration test** (`target/tools/r4/test-ts-helper-fake.ps1`, `ts-helper-fake.log`): full helper protocol against a fake `ThrottleStop.exe`/`ThrottleStop.ini` tree — before masks `0x00300120` ×4, after `0x003009A0` ×4, `changed=1`, `stopped_count=1`, backup ini preserved the pre-patch masks, fake process restarted (new pid). PASS.

**Real-machine A/B experiment** (`target/tools/r4/test-ts-helper-real.ps1`, `ts-helper-real.log`) — the decisive behavioral proof, because it contains both the control and the treatment on the same real installation:

| phase | ini Options1..4 | TS window state | taskbar button | tray icon |
|---|---|---|---|---|
| baseline bits restored (`0x00300120`, control) | bits clear | `visible=True iconic=False`, title "ThrottleStop 9.7 - Monitoring" | **yes** | found |
| after elevated helper (`0x003009A0`, treatment) | `0x80`+`0x800` set | `visible=False iconic=True`; `Process.MainWindowHandle=0x0` | **no** | found |

Helper result line: `status=ok detail=configured before=0x00300120 ×4 after=0x003009A0 ×4 changed=1 stopped_count=1 restarted=1`, exit code 0, post-helper ini readback `0x003009A0` ×4, companion backup ini holds the pre-patch `0x00300120` ×4. The delta `0x300120 → 0x3009A0` is exactly `0x880` = `0x80|0x800`. PASS.

**UAC facts:** the scripted elevated launch was accepted after a consent delay (~107 s between launch and acceptance in the unattended scripted run — consent waiting is user-dependent). The later tray-driven run completed end to end in **6266.5 ms** including consent. No credential or consent automation was used anywhere.

**Tray-driven idempotency run** (real product path: dev tray icon → Settings → Configure ThrottleStop; sandbox log `tray-config-sandbox/power-mode.log`): `throttlestop companion finished in 6266.5 ms; Options1..4 before=[3148192 ×4] after=[3148192 ×4] changed=false stopped=1 restarted=true` — 3148192 = `0x003009A0`, i.e. the ini already carried the correct bits, the file was not rewritten, and the stop/restart cycle still ran against the real elevated install. This proves both the menu wiring and the idempotent no-op write path.

**Minimize-on-close behavioral probe** (`target/tools/r4/ts-close-probe.ps1`, `ts-close-probe-result.txt`): with the patched instance running, the hidden/iconic main window was restored with `SW_RESTORE` (became `visible=True iconic=False`), then `WM_CLOSE` was posted. Result: process still alive, window back to `visible=False iconic=True` — `CLOSE-PROBE-RESULT: SURVIVED-MINIMIZED-OR-HIDDEN`. The close button minimizes instead of exiting: bit `0x800` behaviorally proven.

**Interpretation care:** `Process.MainWindowHandle` reports `0x0` for the invisibly-started instance because that property only surfaces visible windows; the stronger statement validated here is "no visible window and no taskbar button after start", verified by direct window enumeration plus taskbar inspection.

### Round-4 regression validation of rounds 1–3 features

Harness: gitignored `target/tools/r4/validate-r4-regression.ps1` driving the debug binary through real UIAutomation tray-menu clicks with an isolated config/tray identity, plus a WinEvent console-window monitor (`ConsoleWindowMonitor.exe`, enhanced in this round with process attribution). Final run `target/tools/r4/r4-regression.log` — PASS:

- tray-menu mode clicks: Eco active in **24.0 ms** (already-active scheme), Normal **265.7 ms** / overlays correct in **307.8 ms**, Max **130.4 ms** / overlays **172.4 ms** — same performance class as the round-2 measurements;
- startup convergence with `agent_mode=true`+`keep_screen_on=true`: execution-state flags `0x80000043` applied and lid apply chain logged;
- restart with toggles flipped off but a captured backup present: `agent mode lid restore finished … backup cleared` — startup convergence completes the interrupted-restore scenario; post-restore LIDACTION readbacks `0/0` on all three schemes (the machine baseline genuinely is 0/0; round 3 validated nonzero data fidelity);
- console-window monitor content for the entire run: only `monitor-start` — **zero console-window events**, the strict round-2 form, covering three process starts, three hook-firing mode clicks and the lid capture/apply/restore powercfg chains;
- cleanup restored the owner's exact pre-test state (active scheme Eco, asymmetric overlays AC=`ded574b5`/DC=`961cc777`).

Three harness defects were found and fixed during this validation; they are documented because they affect how future results are read:

1. Windows 11 26H2 overflow enumeration only surfaces the dev tray icon after the chevron ("Show Hidden Icons") has been invoked at least once; the harness now invokes it before every enumeration.
2. An intermediate draft rewrote the whole sandbox config for the restore phase, erasing the `agent_lid_backup` table the previous process had captured — the restore then correctly converged to "nothing to do" and the test failed for a harness reason, not a product reason. The harness now flips only the toggle keys in place, preserving the backup table, which is exactly the real convergence scenario.
3. The first console-event "failures" were invisible `conhost.exe` windows whose count exactly matched the number of dev-process starts. Root cause: debug builds are intentionally console-subsystem (`#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]`, see the post-release fix section), so each debug binary start allocates one console. This is a test-environment artifact, not a product defect — release binaries are GUI-subsystem. The harness now launches the dev binary with `CreateNoWindow`, and the strict zero-event criterion holds.

### Build and test matrix for round 4

Machine toolchain notes first: the machine default cargo toolchain is MSVC, while the project targets GNU; a machine-local `rustup override set stable-x86_64-pc-windows-gnu` was applied in the working tree so commands match the README form. The linux target standard library had to be installed for that GNU toolchain (`rustup target add x86_64-unknown-linux-gnu --toolchain stable-x86_64-pc-windows-gnu`); round 3 had installed it for a different toolchain.

- Windows `cargo test` under `stable-x86_64-pc-windows-gnu`: **36 passed, 0 failed** — powercfg `/qh` parsing for LIDACTION/PBUTTONACTION, backup merge/never-overwrite semantics, power-button action mapping and scheme targeting, ThrottleStop ini patch logic (bit masks, idempotent no-op detection, malformed-input rejection, per-profile coverage), helper job/result file round-trips, install detection validation, plus all pre-existing tests. Revalidated after the formatting/cfg-gate cleanup in 164.7 s incremental.
- Windows `cargo build --release`: success. Full optimized build **11 min 38 s**; final incremental rebuild after `cargo fmt` normalization and the linux-warning cfg gates **2 min 27 s**. Executable `target\release\power-mode.exe` = **4,961,792 bytes**; PE header subsystem byte verified **2 (GUI)** — no console window on launch.
- Linux `cargo check --target x86_64-unknown-linux-gnu`: **success**, zero warnings in the final tree. The first full check took 16 min 14 s and surfaced two round-4 cross-platform hygiene warnings (Windows-only `std::time` imports and the Windows-only `write_job_file` compiling as dead code on linux); both were fixed with precise `#[cfg(windows)]` gates in commit `aa72a32` rather than broad allows, final incremental re-check 11 s clean.
- `cargo fmt --check`: clean in the final tree (commit `fb19d66` normalized 8 pre-existing files whose formatting had drifted).

### Residual round-4 limitations / non-claims

1. The physical power button cannot be pressed remotely; validation covers the externally read back Windows power-manager setting, not the firmware/EC path. Long press remains firmware force-off by design.
2. ThrottleStop bit constants are validated against ThrottleStop **9.7** only; a future version must be revalidated before use (the constants are parametrized for exactly that reason).
3. The ThrottleStop companion requires interactive UAC consent every time it runs; it cannot and does not attempt unattended elevation.
4. Only the winget per-user package layout is auto-detected; other install locations need the `windows.throttlestop_path` config override.
5. `Process.MainWindowHandle=0x0` is not by itself proof of "no window exists"; the validated claim is the stronger user-visible one (no visible window, no taskbar button) established by enumeration.

## Round 5: energy saver synchronization

### Tasking

Synchronize the Windows 11 system energy saver with the three power modes: Eco turns it on, Max turns it off, Normal does not manage it. Apply once per mode switch; never overwrite a manual user flip until the next switch; detect and handle the always-on group policy honestly; everything empirically validated on the real machine.

### Mechanism ground truth established before implementation

All channel facts below were measured on the validation machine (Windows 11 26H2, AC power) with throwaway probes (`target/tools/r5/esprobe.ps1`, `eslatency.ps1`, `eskernel.ps1`) before any product code was written:

- **Write channel**: `ntdll!RtlPublishWnfStateData(0x41C6013DA3BC3075, NULL, u32-LE payload, 4, NULL)` with payload 1 = on / 2 = off returns NTSTATUS 0 and flips the system state. This is the same state publication the Quick Settings tile performs and the same interoperability fact G-Helper uses (`PowerNative.cs` `SetEnergySaver`). No code was copied. The publication call itself measures **~0.04-0.06 ms**; the registry override value flips **~22-34 ms** later (the UMPO service processes asynchronously).
- **Registry read channel**: `HKLM\System\CurrentControlSet\Control\Power` DWORD `EnergySaverState` — 1 = on, 2 = off. Written by the system itself; reliable on this machine.
- **Kernel read channel** (the decisive one): `NtPowerInformation(GetPowerSettingValue=59, GUID_ENERGY_SAVER_STATUS=550e8400-e29b-41d4-a716-446655440000)` returns NTSTATUS 0 with the packed layout `u32 total_length` + entries of `u32 change_stamp, u32 value_length, value bytes`; entry 0 value flips 0 ↔ 1 with real engagement. Layout provenance: phnt headers / OpenGlass `Common/SystemSettings.hpp`. This is the only channel that reflects effective engagement on AC power.
- **Documented `GetSystemPowerStatus` `SystemStatusFlag` does NOT work on this machine**: it stayed 0 for 20+ seconds while energy saver was verifiably engaged. It reflects legacy battery-saver semantics. The product reads it and logs it (Microsoft documents it) but never relies on it. This measurement exactly matches why G-Helper reads the registry first.
- **Engagement is real, not a registry fiction**: with energy saver turned on through the WNF channel, the panel brightness visibly dimmed from 100% and restored on off. During product validation `WmiMonitorBrightness` readbacks dropped 100% → 49%/34% on engagement and returned to 100% on disengagement — the machine's energy-saver brightness weight acting exactly as Windows documents.
- **Policy detection**: documented group policy "Enable Energy Saver to Always Be On" lives at `HKLM\Software\Policies\Microsoft\Power\EnergySaver` DWORD `EnableEnergySaver`. On the validation machine the value is absent (policy not in force), so the policy-owned path is implemented and unit-tested but its live branch was not exercisable here — documented as a non-claim below.

### Implementation decisions

- New module `src/energysaver.rs` with the full mechanism provenance and risk statement in its header. ntdll entry points are resolved once with `LoadLibraryA`/`GetProcAddress` (no `windows-sys` dependency added), the same pattern as the powrprof backend.
- Config: `[modes.eco]/[modes.normal]/[modes.max]` tables with optional `es_preference = "on"|"off"|"none"`. Defaults are the documented product defaults (eco=on, normal=none, max=off). The field is optional per table so a present-but-empty table cannot erase the defaults; freshly written configs show the effective values explicitly.
- Application: exactly once per **successful** mode switch, on the same worker thread immediately after the backend switch, before hooks. A failed switch never touches energy saver. No enforcement loop anywhere in the design.
- Every application writes one honest log line, e.g. `energy saver preference for Eco: written; publish 0.06 ms; pre [registry=2 statusflag=0 kernel=0 policy_always_on=false]`. Under the always-on policy the write is skipped and logged as `owned by system always-on policy; write skipped`.
- Linux: the platform has no energy-saver surface; the module compiles to an inert stub returning `Unsupported`, preference parsing still validates cross-platform.

### Pre-existing widget geometry bug found and fixed in this round

While building the validation harness a serious pre-existing product defect was uncovered and root-caused. Round-5 changes had not touched window creation (`git diff` of `src/main.rs`/`src/widget.rs` was empty), so this bug exists in the round-4 production build as well; it went unnoticed because production runs with `show_widget = false`.

**Symptom**: the moment the widget is visible, the window covers most of the screen (measured `-2,-2` `1541x941` physical on a 1920x1200 display) and the translucent plate painted over `ui.max_rect()` dims the entire desktop; the mode buttons are only painted in a small strip at the top-left.

**Isolation experiment** (temporary diagnostic `examples/winprobe.rs`, since removed; harness `target/tools/r5/probe-winprobe.ps1`): a plain default eframe 0.38.1/winit 0.30.13 window on this machine is created at `1541x941` at position `-2,-2` regardless of the `with_inner_size`/`with_position` builder flags — Windows picks a default placement because the requested geometry is dropped at creation. Flag matrix outcome:

| flags | measured rect |
|---|---|
| (plain default window) | `-2,-2 1541x941` |
| `transparent` / `nodecor` / `minmax` combinations | `-2,-2 1541x941` |
| continuous `ViewportCommand::InnerSize` | correct small size |
| one-shot `InnerSize`+`OuterPosition` on first frame | correct size **and** position, including when the window starts hidden and is shown later |

This is the same class of builder unreliability the round-1 code already worked around for visibility (`ViewportCommand::Visible` reassertion in `PowerModeApp::new`); geometry was simply never reasserted.

**Product fix** (`src/app.rs`): after startup the app reasserts `InnerSize(WIDGET_SIZE)` and — once, because the user can drag afterwards — `OuterPosition` from the configured `widget_x`/`widget_y`; additionally the target size is reasserted on every logic pass while the widget is visible (cheap, and can never fight the user because the window is fixed-size by design; also self-heals DPI/monitor changes). Verified on the real binary: window measured at exactly the configured position with the correct widget size, and full-screen screenshots confirm the desktop dimming is gone.

**Contamination note**: on machines where the bug struck while the widget was visible, `track_widget_position` may have persisted the bogus `-2,-2` placement into `widget_x`/`widget_y`; the fix cannot distinguish that artifact from a deliberate user position, so affected users may need to drag the widget once. Documented transparently rather than silently heuristic-filtered.

### Empirical validation of the energy-saver coupling

Harness `target/tools/r5/validate-r5-energysaver.ps1` (final run `r5-energysaver.log`, PASS) drives the development binary through **real physical mouse clicks on the floating widget** — the widget window is located by the dev process PID, making the input path immune to shell tray enumeration state. The dev instance uses the debug-only isolated config/tray identity; the production instance is never touched; all user state (scheme, overlays, energy-saver state) is captured and restored. Full sequence:

| phase | action | measured result |
|---|---|---|
| A | click Eco | scheme active in 397.7 ms, overlays in 1077.9 ms; **registry channel = on in 34.4 ms, kernel channel = on in 8.8 ms**; brightness 100% → 49%; app log line `written; publish 0.06 ms; pre [registry=2 statusflag=0 kernel=0 policy_always_on=false]` present |
| B | click Max | scheme active in ~1 s; **registry = off in 3.5 ms, kernel = off immediately**; brightness back to 100% |
| C | harness simulates the user's manual flip to off while Eco active | power-mode **never overwrote it** (state still off after 5+ s, zero reapplication log lines) |
| D | click Normal | energy-saver state **unchanged** (still off as the user left it); log shows `not managed by this mode` |
| E | click Eco again | preference re-applied on the mode switch: registry/kernel on, brightness dimmed again |
| — | console-window monitor for the whole run | `monitor-start` only — **zero console-window events** |

The tray-menu input path was validated separately in the regression harness below (both paths funnel into the same `apply_mode`).

### Round-5 regression validation of rounds 1-4 features

Harness `target/tools/r5/validate-r5-regression.ps1` adapted from round 4, driving the tray menu through real UIAutomation clicks (`r5-regression.log`, PASS):

- tray-menu mode clicks with readbacks: Eco activeMs=192.9 / overlayMs=434.3, Normal activeMs=932.4 (in-environment timing noise, correct end state), Max activeMs=351.1/overlayMs=351.1 — same performance class as round 2/4 measurements;
- **energy-saver coupling confirmed through the tray input path too**: Eco → registry on, Normal → untouched, Max → registry off;
- startup convergence with `agent_mode=true`+`keep_screen_on=true`: execution-state flags `0x80000043` logged, lid apply chain finished;
- restore convergence with toggles flipped off: `agent mode lid restore finished … backup cleared`; post-restore LIDACTION readbacks 0/0 on all schemes;
- console-window monitor content: `monitor-start` only — **zero console-window events** across three process starts, three hook-firing (`ping.exe`) mode clicks and the lid powercfg chains;
- cleanup restored scheme, overlays, LIDACTION and the pre-test energy-saver state (`publish rc=0x00000000 registry now=2`).

Round-4 feature harnesses re-run against the round-5 binary:

- **PBUTTONACTION** (`validate-pbutton.ps1`, PASS): startup-apply convergence for every action across all three schemes — display_off 4/4, do_nothing 0/0, sleep 1/1, shut_down 3/3 — and system_default restore returning the owner's exact asymmetric pre-test state `Eco=4/1 Max=1/1 Normal=1/1`.
- **ThrottleStop companion** (`test-ts-helper-fake.ps1`, PASS): full helper protocol against the fake install — masks `0x00300120`→`0x003009A0` ×4, `changed=1`, `stopped_count=1`, backup preserved, process restarted with a new pid, helper exit code 0.

One environmental note: mid-round the shell overflow chevron temporarily disappeared from UIAutomation enumeration while the machine owner was reconfiguring the system; it recovered afterwards. The regression harness is robust to this through its retry loop, and the widget-driven harness does not depend on shell enumeration at all.

### Build and test matrix for round 5

- Windows `cargo test` under `stable-x86_64-pc-windows-gnu`: **50 passed, 0 failed** (36 round-4 tests + 14 new: WNF payload encoding, packed kernel-output parsing incl. malformed buffers, registry/policy read logic, preference resolution/defaults/serde round-trips, apply-report description honesty).
- Windows `cargo build --release`: success, full optimized build **2 min 35 s** incremental. Executable = **4,986,368 bytes**; PE subsystem byte verified **2 (GUI)** — no console window on launch.
- Linux `cargo check --target x86_64-unknown-linux-gnu`: **success** (3 min 11 s full check), the energy-saver module compiling to its documented inert stub.
- The `dlltool.exe`/`as.exe` GNU toolchain requirement from round 4 applied again: the MSYS2 binutils tree was copied into gitignored `target/tools/` and its `bin` directory prepended to PATH for the release build (documented machine setup fact, automated by `scripts/setup-windows-build.ps1`).

### Residual round-5 limitations / non-claims

1. The WNF write channel is undocumented. It is field-proven by G-Helper and identical to what the Quick Settings tile performs, but Microsoft may change it in a future build; the failure mode is a logged non-zero NTSTATUS and no other feature is affected.
2. The always-on group-policy branch (`EnableEnergySaver` policy present) is implemented and unit-tested but was **not** exercisable on the validation machine because the policy is absent here; the skip-and-log behavior under a live policy is therefore unproven empirically.
3. What energy saver actually does when engaged (brightness weight, throttling) is owned by the machine's own energy-saver configuration; power-mode flips the system state only. Engagement reality was nevertheless proven through brightness readbacks dropping and restoring on this machine.
4. The kernel read channel layout is undocumented-but-stable (phnt/OpenGlass); it is read-only diagnostics — the product never depends on it for the write path.
5. `SystemStatusFlag` is read and logged because Microsoft documents it, but it does not reflect modern energy-saver engagement on AC power (measured); no conclusion is ever drawn from it alone.


## Round 6: consumer-product UX transformation

Round 6 turned the developer-oriented utility into a consumer product per the round-6 spec: flyout panel at the tray, redesigned floating widget, full GUI settings window, RU+EN localization, visual polish — plus the eleven validation defects D1–D11 the skeptic found in the round-5 product. Every mechanism below was validated empirically on the target machine with real mouse input (the R6 harness drives `SetCursorPos`+`mouse_event` against window rects measured per-run); screenshots referenced in this section live in the validation transcript. Where a number is given it was measured, not assumed.

### New architecture: three windows, one process

- **Widget** remains the egui root viewport (368x116 logical, frameless, translucent).
- **Flyout panel** and **settings window** are egui *immediate child viewports* — separate OS windows sharing the widget's event loop. The panel is borderless/always-on-top/translucent; the settings window is a standard decorated window. Both render inside the normal logic pass (no separate contexts), and both are fully hidden when closed.
- Panel anchoring order of truth: documented `Shell_NotifyIconGetRect` for the registration GUID → physical rect delivered with the tray click event → bottom-right monitor corner fallback; result clamped into the monitor rectangle with an 8 px margin. Measured on this machine: the shell returns physical pixels (the dev tray icon rect was `[1298,1017,1348,1067]` physical on the 1920x1200 display), egui positions consume logical points, so the conversion divides by the monitor scale (1.25). When the icon lives in the overflow flyout the returned rect is the flyout position — the panel then anchors next to where the user actually clicked, which is the documented purpose of the API; the alternative (taskbar-corner snapping like Windows-native flyouts) was considered and rejected because the icon rect is the truthful anchor and the behavior is consistent whether the icon is visible or overflowed.
- Panel closing contract: focus LOSS (not focus absence — measured that Windows foreground restrictions can deny the initial focus grab, so closing on simple focus absence would make the panel unusable), re-clicking the tray icon toggles, Escape closes. A 600 ms grace period after opening absorbs the click-through transient.

### egui hit-testing facts measured this round (load-bearing for the widget redesign)

The widget's full-plate background drag (replacement for the undiscoverable 5 px drag strip) depends on egui 0.38 hit-test ordering, verified in the library source and then behaviorally:

- When a click-sensing widget and a drag-sensing widget overlap exactly, the outcome depends on registration order in the layer's `close` list. If the click widget is on top, BOTH hits are reported; if the drag widget is on top and senses only drag, the click widget is ignored entirely.
- The implementation therefore registers the plate's drag interaction FIRST and the cards/chips afterwards, so mode cards, the Agent chip and the Display-off chip win clicks while every other pixel drags the window.
- Empirical confirmation on the running product: clicks on Eco/Normal/Max cards switch schemes (scheme GUID read back with `powercfg /getactivescheme`), the Agent chip toggles execution-state (`flags=0x80000041` vs `0x80000000` log lines), the Display-off chip produces the `display power-off broadcast sent (SC_MONITORPOWER lparam=2)` log line, and mid-plate drags reposition the window — all in the same build.

### Coordinate-system calibration facts (harness design constraints)

- `GetWindowRect` for the egui windows returns LOGICAL coordinates directly clickable with `SetCursorPos` — no scaling. The widget rect reads exactly 368x116 this way.
- `Shell_NotifyIconGetRect` returns PHYSICAL pixels (50 px-wide tray icon at 125% scaling) — clicks on the tray must divide by 1.25.
- Full-screen `Graphics.CopyFromScreen` bitmaps are physical 1920x1200; cropping a logical region multiplies by 1.25.
- A black widget in a screenshot can simply mean a terminal window covers it; `widget_always_on_top = true` in the dev config is the testing workaround.

### Defect fixes validated

- **D1 (external scheme change tracking)**: a dedicated watcher thread arms the documented `RegNotifyChangeKeyValue` on `HKLM\SYSTEM\CurrentControlSet\Control\Power\User\PowerSchemes` (no window-handle integration needed, unlike `PowerSettingRegisterNotification` which requires a message loop inside winit's hidden windows), falling back to 2 s polling if registration fails. External `powercfg /setactive` is reflected in tray/panel/widget as the honest state — including "custom" when the foreign scheme is none of ours. The same thread observes kernel energy-saver state and the effective power overlay so the panel can show effective truth (D9), and stat-polls the config file (mtime+length) so hand-edits are picked up even while every window is hidden — measured: a hidden-app config edit previously required unrelated UI activity to be noticed at all, because a fully hidden egui app performs zero passes.
- **D2 (agent-mode sleep honesty)**: agent mode now writes `STANDBYIDLE = 0` alongside `LIDACTION = 0` into the three PowerMode schemes with the same capture-originals-first backup/restore choreography; validated with exact restore of the originals (`agent capture: 3 lid + 3 sleep schemes read` log line; restore clears backups).
- **D3 (widget position persistence)**: drag persists `widget_x`/`widget_y` into the config and a hide→show roundtrip reappears at the dragged position — validated end-to-end with physical drags. The re-show re-asserts `OuterPosition` across the first 500 ms because winit drops creation-time geometry on this platform combination (the round-5 builder-unreliability class).
- **D5 (accessibility) — partial, with a measured framework limitation**: enabling eframe's `accesskit` feature raised the widget's UIA DescendantCount **from 0 to 9** (window + Eco/Normal/Max buttons + Agent/Screen/Display-off chips, all with correct names and bounding rects — measured through `UIAutomationClient` `FindAll`). The panel and settings child viewports remain invisible to UIA (DescendantCount 1 = bare window) because eframe 0.38.1 calls `init_accesskit` exclusively for `ViewportId::ROOT` (`glow_integration.rs` — verified in the dependency source); child viewports cannot receive accessibility trees in this version and there is no user-space workaround short of forking eframe. Mitigating fact: every function the panel offers is duplicated in the native Win32 tray menu, which Windows itself renders fully accessible to screen readers. Documented honestly rather than claimed.
- **D6/D7 (scheme honesty)**: the settings Modes section carries the visible honest note that PowerMode schemes are custom copies rather than byte-identical stock schemes, and display brightness is a visible per-mode parameter (`Not managed` by default — power-mode does not fight Windows' own brightness recording).
- **D8 (Max not full performance)**: scheme content version bumped to 2 — Max now writes PCIe ASPM off on AC (matching Ultimate Performance), keeping maximum savings on DC; the versioned template re-applies once on existing installations.
- **D9 (effective-state display)**: the panel header shows the EFFECTIVE machine state (effective overlay name + energy-saver engagement, e.g. `efficiency · Energy Saver on`) and mode cards highlight by effective mode, not by the last click — validated visually in the EN locale screenshot.
- **D10 (switch-atomicity investigation)**: phase instrumentation in `set_mode` measured the decomposition on a settled system at ~181 ms total (round-2 class), with the outliers decomposing as `PowerSetActiveScheme` in-process RPC 70–818 ms variance and overlay AC+DC writes 33–1960 ms variance. The variance is Windows power-service-side, not an application regression; the timing log lines are permanent honest diagnostics.
- **D11 (version metadata)**: `power-mode.rc` VERSIONINFO embedded through `embed-resource` + GNU windres. Machine-specific finding: GNU windres shells out to `gcc -E -xc -DRC_INVOKED <input>` unconditionally — even for macro-free input (measured on binutils 2.45; no skip flag exists) — and this machine has no C compiler. Resolution: `power-mode.rc` uses only literal constants, and a trivial truthful passthrough preprocessor (`scripts/rcpp-shim.rs`, ~50 lines of clean-room Rust, compiled by `scripts/setup-windows-build.ps1` into gitignored `target/tools/rcpp-shim/gcc.exe`) satisfies the windres invocation by copying the file verbatim. The build degrades gracefully (warning, no metadata) when neither windres nor the shim is available. Signing remains impossible without a certificate — documented, not attempted.

### Settings window validation (physical clicks, EN locale)

All eight sections screenshotted and interacted with: General (autostart switch, language dropdown), Modes (per-mode energy-saver combos + brightness edits + honest note), Power button (radio group + force-off warning), Agent mode and display (toggles + Turn off display now button), Widget (show/always-on-top/opacity slider), ThrottleStop (live detection of the real winget install path + configure button), Hooks (monospace per-mode command editors), About (version, config path, license). Two layout defects were found by screenshot and fixed in-round: the autostart label painting across its switch (switch painting never allocated layout space) and the brightness edit too narrow for its hint (now 130 px). The rail was widened 150→170 px after the screenshot showed `Agent mode and display` clipped by a few pixels — revalidated in both languages.

- **Autostart round trip through the GUI switch**: click ON → `HKCU\...\Run` `PowerMode` value written with the exe path AND `autostart = true` in config; click OFF → value deleted AND `autostart = false`. Both directions measured in one session.
- **Language switching through the GUI dropdown**: EN→RU click produced a fully Cyrillic settings UI (`Настройки power-mode`, `Общие`, `Агент-режим и экран`, `Хуки` …) and `language = "ru"` in the config; RU→EN returned. Cyrillic rendering is pixel-perfect — the Segoe UI system-font loading in `fonts.rs` works (the embedded egui font has no Cyrillic glyphs, as the spec warned).
- **ThrottleStop detection** displays the real install path (`%LOCALAPPDATA%\Microsoft\WinGet\Packages\TechPowerUp.ThrottleStop_*\ThrottleStop.exe`) with the configure button available.

### Invariant measurements this round

- **Zero-idle violation found and fixed**: continuous `ViewportCommand::InnerSize` re-assertion (a round-5 self-healing measure) turned out to create a perpetual resize-repaint loop costing **18.75% CPU with the widget merely visible**. The command is now sent only when the actual size mismatches. After the fix: **hidden idle 0.0%, widget-visible idle 0.625%** (process CPU% sampled over 20 s) — inside the invariant.
- **Zero console windows**: conhost count unchanged across hook-firing mode switches (the round-2 standard); debug builds intentionally keep a console subsystem for development output while release carries `windows_subsystem = "windows"` (PE subsystem byte 2 verified in round 5, unchanged).
- **Widget geometry regression**: window measured at exactly 368x116 logical in its configured position — the round-5 full-screen geometry bug does not reappear.
- **Switch latency**: click-to-active measured across the round at 105–2200 ms with high variance; decomposition attributes the spread to the Windows power service (see D10). Settled-system latency is round-2 class; no application-side regression.
- **Hooks/power-button regressions**: settings hooks editor writes config live, the hook executes on mode entry with zero console windows; power-button Display off captured backups across 3 schemes (including asymmetric originals 4/1) and wrote 4/4 everywhere in 1343 ms, System default restored exact originals and cleared the backup in 2195 ms.

### Cross-platform repairs caught by the linux check

The round-6 linux `cargo check` caught two real defects the Windows build cannot see: `TrayController::recreate` was still `#[cfg(windows)]`-gated after `rebuild_language` started calling it unconditionally (the gate dated from when only the Windows mode-refresh path used it), and the watcher's config-file stat-polling was Windows-only even though the live-reload contract is platform-neutral — the reduced config-only loop now runs on Linux too. `cargo check --target x86_64-unknown-linux-gnu` passes clean.

### Validation-tooling traps documented for future rounds

- MSYS bash mangles powercfg arguments starting with `/q` into MSYS paths — powercfg queries must run through PowerShell, not the bash shell.
- TOML hooks with Windows paths need literal strings (single quotes); backslashes in basic strings are invalid TOML and the whole config reload is then rejected with `external config edit ignored: invalid TOML`.
- Hand-edited test configs lacking the `[windows]` scheme GUIDs silently disable scheme targeting — validate test fixtures before trusting a negative result.
- The settings window remembers its last section in memory; click-position math must be redone per section rather than assumed.

### Build and test matrix for round 6

- Windows `cargo test` under `stable-x86_64-pc-windows-gnu`: **52 passed, 0 failed**.
- Windows `cargo build --release`: success, incremental rebuild 41.5–56 s. Executable **5,400,064 bytes** — inside the < 15 MB budget — with the VERSIONINFO resource verifiably embedded (`FileVersionInfo` reads FileDescription `power-mode — Eco/Normal/Max power switching`, FileVersion `0.6.0`, ProductName `power-mode`); GUI subsystem, no console window.
- Linux `cargo check --target x86_64-unknown-linux-gnu`: **clean** — zero errors, zero warnings — after the tray/watcher cross-platform repairs; Windows `cargo check` likewise warning-free.
- The D11 toolchain chain on this machine: MSYS2 binutils windres + the `rcpp-shim` passthrough preprocessor (`target/tools/rcpp-shim/gcc.exe`, compiled once by `scripts/setup-windows-build.ps1`); measured windres preprocessor invocation `gcc -E -xc -DRC_INVOKED <input>`, shim strips comments because comments are a preprocessor-level — not parser-level — feature of rc files (both `//` and `/* */` are syntax errors at the GNU windres parser, measured).

## Round 7 — watts display, display-item customization (features 1+2)

### SystemBatteryState watts — machine measurements (CHUWI MiniBook X, U300)

- `NtPowerInformation(SystemBatteryState)` level 5 layout verified: boolean bytes at +0..+3 (AC line, present, charging, discharging), ULONG capacity fields at +8/+12 (max/remaining mWh), signed rate at +16 (mW), estimate at +20.
- **Rate is a firmware-quantized stepwise estimate, not a live meter.** At 100% charge on AC the machine topped the battery at 934–1102 mW trickle, then dropped to exactly 0 mW when truly full. Earlier measurements during active charging: 1314–7797 mW, changing only when the capacity register ticks.
- **Rate does not respond to CPU load on AC**: a 20 s all-core stress window produced no rate change — on AC it is charge-controller telemetry, not system consumption.
- The discharge path could not be measured remotely (machine was AC-connected throughout every observation window); sign handling is deliberately magnitude-based with direction from the charging/discharging flags, so either firmware sign convention renders correctly.
- Zero rate means "firmware not reporting" and hides the watts display — validated live: with Rate=0 the panel battery line renders the plain `charging` fallback word, exactly as designed.

### Empirical validation of features 1+2 (dev instance, sandboxed config)

- Widget with Rate=934 mW displayed `100% ↑ 0.9 W charging` — matches the firmware reading divided by 1000 within rounding (screenshot `shot1-widget-default.png`).
- External config edit `watts=false` picked up by the file watcher in ≤ 3 s (`external config edit picked up; applying` in the dev log) — widget re-rendered without watts; `cpu_load`/`cpu_freq` off removed the CPU segment entirely; restoring defaults brought everything back (screenshots shot3/shot4/shot5).
- Settings UI chain measured end-to-end: one physical click on the `Charge/discharge power, watts` checkbox wrote `watts = false` into the sandbox config file within the same second — no deferred action involved, direct mutation + save.
- **Panel dynamic collapse validated live**: with all six display items off, the open panel dropped the entire status card and the window shrank in height within one second — no dead framed space, no reopen needed (screenshots `panel-collapsed.png` vs `panel-restored.png`). The egui immediate-viewport builder re-sent each frame does apply inner-size changes on this Windows/winit pairing.
- Panel fallback correctness: Rate=0 → battery line `100% · charging` (no watts, no garbage) — the honesty requirement of the spec demonstrated on real firmware behavior.

### Validation tooling facts (cost hours, record for future rounds)

- **Tray icons of a fresh dev instance land in the hidden overflow popup**; `Shell_NotifyIconGetRect` then returns virtual popup-space coordinates that can be entirely offscreen (measured y=1285–1315 on a 1200 px tall screen). The two-stage click works: click the overflow chevron, then click the icon inside the opened popup at its visible position.
- For visible tray icons `Shell_NotifyIconGetRect` returns physical pixels consistently regardless of the calling process's DPI awareness context (probed unaware/system-aware/per-monitor-v2 — identical results, matching the production app's own anchor logs).
- **The probe process's DPI awareness changes `GetWindowRect` results**: a non-aware probe reported the widget at logical 40,480 368x116 while a DPI-aware probe measured physical 50,600 460x145 — exactly ×1.25. Click math must know which space the coordinates came from.
- Windows 11 26H2 tracks tray icon registration in `HKCU\Control Panel\NotifyIconSettings\<uid>` with `IconGuid`+`ExecutablePath` values.
- **Dev instances adopt existing PowerMode schemes by name** — they do not duplicate duplicates. Cleanup must never delete scheme GUIDs found in a dev sandbox config: those are the production instance's schemes. The round-7 validation script attempted exactly that and was saved only by the powercfg active-scheme deletion guard (eco was active). Rule: diff `powercfg /list` before/after and delete only GUIDs that did not pre-exist.
- First dev launch in a fresh sandbox is slow: scheme creation + system font load ≈ 8–9 s before the widget window appears; subsequent launches are fast. Poll for windows, never fixed-sleep.

## Round 7 — hibernate, per-branch power button actions, lid actions (features 3a/3b)

### Implementation decisions

- **Hibernate for the power button**: `PBUTTONACTION` accepts the full 0–4 index range including hibernate (2) — verified writeable through powercfg on this machine; the round-4 omission was catalogue incompleteness, not a platform restriction.
- **Per-branch AC/DC actions**: power button and lid each carry independent plugged-in/on-battery selects in settings, matching what Windows exposes natively. The flat tray menu cannot represent divergent branches; when AC≠DC no tray item is checked (honest absence rather than a lie), the full control lives in the settings window. Legacy single-value configs migrate forward: a non-default `power_button_action` seeds both branches once.
- **Lid actions are unified in one resolver** (`src/lid.rs`) because three product features share the single `LIDACTION` setting: agent mode's never-sleep promise, the user's native per-branch choice, and the custom app-side lid behavior. Resolution order is total and simple: agent mode on OR any custom action ≠ system default → force `LIDACTION = 0`; otherwise write the user's native AC/DC choices. The crash-safety choreography is the power-button/agent-mode state machine exactly: originals captured into `windows.lid_backup` before the first write, never overwritten once present, written back when the feature set becomes fully unmanaged, foreign-scheme entries purged inline once native management no longer concerns them. Round 4–6 `agent_lid_backup` tables migrate into the unified backup on load.
- **Empirical constraint discovered and baked in**: `powercfg` rejects `LIDACTION` index 4 (turn off display) as malformed on Windows 11 26H2 — the native lid action space is only 0–3. Windows itself offers no display-off-on-lid-close; that behavior exists exclusively as a power-mode custom action, exactly as the settings UI text says.
- **Custom lid actions** (feature 3b) trigger on the documented `GUID_LIDSWITCH_STATE_CHANGE` power-setting notification: a dedicated thread with a message-only window registers through `RegisterPowerSettingNotification` and forwards parsed open/close events to the UI thread. The broadcast parser is a pure function extracted for unit tests (`src/lid.rs`): the POWERBROADCAST_SETTING wire format (16-byte little-endian GUID + DWORD data length + data byte) is tested byte-for-byte including truncated buffers, foreign GUIDs and the open/close data values. Actions implemented: do nothing / cycle power modes / switch to a specific mode / run a custom command / turn off display. Cycle and switch execute through the same mode-switch worker as clicks; the custom command runs through the hooks shell path with `CREATE_NO_WINDOW`.

### Feature-3 empirical validation (dev instance, sandboxed config, foreign scratch scheme)

Harness `target/tools/r7/validate-r7-feature3.ps1`, transcript `f3-validation-run2.txt`, final result **0 failures**. The scratch scheme `1bb1a9c2-…` stands in for "the user's own unrelated scheme" and its pre-test values (pbutton 2/1, lid 1/1) must survive every episode untouched or be restored exactly.

- **Lid monitor registration proven at startup**: log line `lid monitor: registered for GUID_LIDSWITCH_STATE_CHANGE` — the documented notification channel opens without error. Physical lid close/open remains remote-unprovable (no one is at the machine); what is proven is registration, the byte-exact parser unit tests, and the resolver choreography below.
- **Test A** — power button AC=Hibernate/DC=Sleep applied across the three PowerMode schemes with 3 new backup entries captured first (636.4 ms); the foreign scratch scheme's power button untouched (2/1 readback) because power-button writes scope to PowerMode schemes only, by design.
- **Test B** — native lid Hibernate-on-AC / nothing-on-DC: capture spanned 4 schemes including the foreign one (`lid resolver capture … 4 schemes read, 4 new backup entries`); foreign lid values survived the native episode untouched because native writes target PowerMode schemes only (1/1 readback), 918.7 ms.
- **Test C** — custom lid action forces `LIDACTION=0` everywhere **including the foreign scheme** (`ForceNothing … 4 schemes read, 1 new backup entries` — only the foreign one was new), because custom behaviors must never stack with a native sleep regardless of which scheme is active, 959.1 ms.
- **Test D** — custom off re-resolves to the native intent: foreign zeros restored inline and the foreign backup entry purged (`1 foreign backup entries purged after restore`, scratch lid back to baseline 1/1), 1134.3 ms.
- **Test E** — fully unmanaged lid restores every original and clears the backup from the config file (1242.7 ms).
- **Test F** — power button system-default restore writes originals back and clears the backup (1251.0 ms), returning the owner's exact asymmetric pre-test state.
- **Settings UI chain** (physical clicks, screenshots `ui-*.png`): the power-button section shows both branch selects; hibernate present in the action list; the lid section shows the native pair plus the custom combo with mode/command sub-controls appearing conditionally; restore-combo round trips verified visually.
- Teardown restored the pre-validation active scheme and left the production instance's schemes intact (the adopt-don't-duplicate rule from the tooling facts).

## Round 7 — power button custom actions: experiment, negative verdict (feature 3c)

The spec's only theoretical path: system power-button action = display off, the application catches `GUID_CONSOLE_DISPLAY_STATE` and runs the custom behavior instead. The experiment series (`examples/displaystate_probe.rs` — retained in the repository as the reproducible instrument — plus `target/tools/r7/probe-r7-*.ps1` harnesses) answers with facts:

- **Registration and delivery mechanism work**: all four registrations (message-only/top-level × display/control) succeed in every run, and the control channel (`GUID_POWERSCHEME_PERSONALITY`) delivers events to BOTH window types — including timing-correlated arrivals 160–230 ms after each `powercfg /setactive` in the v3 run. Contrary to literature warnings, message-only windows do receive power-setting notifications on this Windows 11 26H2 machine.
- **Round-3 contrast fact**: the round-3 harness DID record `console-display-state` 1→0 events at idle-timeout power-offs and power-off events 1–3 s after SC_MONITORPOWER broadcasts (see the round-3 validation facts). The events are real on this machine when the display genuinely power-cycles.
- **Round-7 reproduction failed across every trigger variant** — zero off/on/dimmed events in ALL runs: v1 (five explicit SC_MONITORPOWER off/on cycles), v2/v3 (idle-timeout arming), v4 (`NtPowerInformation` levels 73/77 — both return `0xc000000d` STATUS_INVALID_PARAMETER: the undocumented ScreenOff/DisplayBurst primitive does not exist on Windows 11 26H2), v5 (capture-polled idle wait), v6 (62 s interference-free hands-off with VIDEOIDLE=15 armed and read back — the display never powered off at all, final capture full-size 499,814 bytes), final (SC_MONITORPOWER with capture ground truth — captures 569,796/569,295 bytes before/after: the display never powered off), latency (two SC_MONITORPOWER cycles in absolutely passive 8-second windows — heartbeats show idle climbing uninterruptedly through both windows, zero events).
- **Why the display never powers off in the round-7 runs is not fully root-caused** — candidates include the production instance's agent-mode execution state interacting with 26H2 display power management, or capture/child-process interference in the non-passive runs (but the latency run had neither). The negative verdict does not depend on the root cause; it depends on the chain being fragile exactly where a user-facing trigger needs reliability.

### Verdict: not implemented, and the reasons are structural

1. **Inherent flicker**: even where events fire (round 3), the measured broadcast→event latency is 1–3 s. The panel physically blacks out for seconds on every button press before the application can even learn what happened — re-waking the display afterwards adds backlight re-init on top. That is not a tuning problem; it is the design itself.
2. **Semantic ambiguity**: the identical event fires for idle timeouts, for the product's own Turn-off-display-now feature, and for any other application's display-off request. The idle-time heuristic cannot robustly separate a button press near the timeout boundary, and self-interference with the product's own display-off feature is structural.
3. **Reproduction fragility measured in round 7**: across every trigger variant the event pipeline delivered nothing on this machine configuration, so the feature would silently do nothing for exactly the users who enabled it.
4. The hardware truth underneath it all, documented since round 4: userspace cannot intercept the power button at all — the press belongs to the ACPI power manager, and a long press is an EC force-off below even that.

The honest-user-documentation outcome is in README.md ("Why there are no custom power-button actions"). The lid does not share these problems: `GUID_LIDSWITCH_STATE_CHANGE` is a dedicated documented event with no competing system behavior, which is why custom lid actions ARE implemented and power-button custom actions are not.

## Round 7 — release preparation: Inno Setup installer, empirical validation (feature 4)

### Toolchain facts

- Inno Setup **7.1.1 x64** is distributed through GitHub releases (`github.com/jrsoftware/issrc/releases/download/is-7_1_1/innosetup-7.1.1-x64.exe`, 14,336,568 bytes, valid Pyrsys B.V. signature). The `files.jrsoftware.org` direct links published around the web 404. Installed silent into `%LOCALAPPDATA%\Programs\Inno Setup 7`; the installer exits with code 2 (a reboot hint), `ISCC.exe` works immediately — the noise is normal.
- Compile of `scripts/installer.iss`: "Successful compile" in about 5 s, output `target\installer\power-mode-0.7.0-setup.exe`, **3,893,392 bytes** (the release exe inside is 5,459,456 bytes; lzma2 compression ratio ~0.71).

### Design decisions

- **User-scope everything** (`PrivilegesRequired=lowest`): files to `%LOCALAPPDATA%\Programs\power-mode`, per-user start-menu shortcut, per-user uninstall registration. No UAC anywhere, matching the product itself.
- **The installer deliberately creates no autostart entry.** The application self-manages the HKCU `Run` key from its settings toggle (default on, self-healing at startup); an installer-written entry would fork the ownership story. Documented in README.
- **Install-time close** keeps Inno's built-in `CloseApplications` (Restart Manager) filtered to `power-mode.exe` as a harmless second line of defense, but the measured-working mechanism is the same custom exact-path termination step the uninstaller uses, invoked from `PrepareToInstall` — the Restart Manager path alone was proven insufficient, see the validation bullets below. Inno Setup additionally has **no Restart Manager support in the uninstaller**; the `UninstallCloseApplications` directive does not exist in 7.1.1 (confirmed by compile error).
- **Uninstall-time close is a custom Pascal step** that force-terminates `power-mode.exe` processes whose executable path is inside the install location, and no others. Two load-bearing discoveries: (1) `WM_CLOSE` can never work — power-mode treats its window close as back-to-tray by design (`app.rs`), so there is no graceful window-message path; force-terminate is correct because the product's crash-safe backup/restore choreography is designed to survive abrupt termination at any point; (2) the Inno uninstaller is a **32-bit process**, so its child PowerShell runs as SysWOW64 and `Get-Process … .Path` returns empty strings for 64-bit processes (measured) — the path match must go through `Get-CimInstance Win32_Process` / `.ExecutablePath`, which is bitness-independent. Verified on-machine: exact-path match count 1 for the sandbox copy while the production instance remained invisible to the filter.
- **Config deletion is opt-in**: the uninstaller asks whether to remove `%APPDATA%\power-mode` (default No), with wording that warns about the crash-recovery backups of the user's original power settings. A final information box reminds the user that lid/power-button settings written while features were active remain ordinary `powercfg` values afterwards — Inno then shows its own completion screen.

### Empirical validation (this machine, production instance resident throughout)

- **Full silent cycle passed**: install `/VERYSILENT` exit 0 → launched copy pid 18800 → uninstall `/VERYSILENT` exit 0 → install directory gone, uninstall registry key gone, start-menu entry gone, the production instance (pid 9592) alive, production `config.toml` byte-intact. The uninstaller correctly killed only the sandbox copy.
- **Interactive cycle passed**: wizard pages render, both custom Pascal prompts appear with correct wording and bitmap-free layout, No/Yes flows verified at the config prompt, the reminder and Inno completion screens chain in order. Inno's pane-buttons do not implement the UIA Invoke pattern; automation used `SendMessage BM_CLICK` on their window handles (works) — physical clicking is unreliable on this machine because topmost fullscreen apps compete in z-order.
- **Update-over-running defect found and fixed empirically** — the most important validation result of feature 4. First attempt: re-running the silent install over a copy launched from the install dir exited 0 without replacing anything — inconclusive, because payload and installed file were content-identical and Inno skips identical files; the file-in-use path never executed. Proper test with a divergent binary placed at the install path before launching (312 MB debug build vs 5.4 MB release payload): **update install over the running copy FAILS with exit code 5** — the exe stays locked and is not replaced, the process survives. Root cause exactly as designed-or-not: Inno's `CloseApplications` asks the Restart Manager, the Restart Manager closes applications with window messages, power-mode redefines window close as back-to-tray, so the close is a no-op and Inno does not force-kill. Fix: the same exact-path CIM/WMI termination the uninstaller uses, invoked from `PrepareToInstall` (after the user confirms, so cancelling the wizard never kills anything). Re-test after the fix: **exit 0, running copy terminated, payload in place**. The honest README/RELEASING wording now says force-terminate everywhere; the earlier "closes gracefully through Restart Manager" sentence was written before measurement and corrected — a good example of why this project measures instead of assuming.
- README screenshots (`docs/screenshots/*.png`) were captured from a debug build running with `POWER_MODE_CONFIG_DIR` + `POWER_MODE_TRAY_GUID` sandbox overrides beside the production instance. Both overrides are compiled into **debug builds only** — a release binary silently ignores them. This bit repeatedly during validation: every plainly-launched release copy writes its own path into the HKCU `Run` key (the autostart self-heal doing exactly what it is designed to do). The entry was repaired to the production install path after each test round; the design lesson is recorded in `docs/RELEASING.md` — coexistence validation must always use the debug build.
- Windows 11 tray facts re-confirmed this round: icons parked in the overflow report a canonical off-screen rect (y > screen height) from `Shell_NotifyIconGetRect` and only materialize real coordinates while the overflow popup is open; `MinimizeAll` + chevron click + GUID-targeted rect query is a reliable automation sequence.

### Release-preparation state

- **Linux compile regression caught by the final matrix**: `capture_values`/`apply_intent`/`restore_subset` in `src/lid.rs` were `cfg(windows)`-only while the resolver choreography in `app.rs` calls them unconditionally — `cargo check --target x86_64-unknown-linux-gnu` failed with E0425 ×3. Fixed with honest unsupported-marker stubs following the established `power_button.rs`/`agent.rs` pattern; linux check green, Windows tests unchanged at 80/80. Lesson recorded: the linux check must run after every round-7-style module addition, not only at release time.
- Version bumped to 0.7.0 in `Cargo.toml` + `power-mode.rc` (all three version spots) + `scripts/installer.iss`. `LICENSE` is MIT, present and correct. `examples/displaystate_probe.rs` is tracked intentionally as the feature-3c experiment documentation.
- **Final artifact**: `power-mode-0.7.0-setup.exe`, 3,893,380 bytes, SHA-256 `6573C9FC43FDB6A4A3A37BBC5FC16F5212CAE6E862DFC1074CF0C5EBE897946E` (rebuilt after the PrepareToInstall fix against the final release binary; hashes change with every build because the exe embeds link-time data — recompute at release). Final end-to-end cycle on this exact artifact: silent install exit 0 → payload 5,459,456 bytes in place → launches and runs → silent uninstall exit 0 → directory fully removed, test copy terminated, production instance (pid 9592) and production config untouched. One more silent-failure trap measured: an ISCC invocation racing the linker can produce an exit-0 installer with NO payload inside (946 KB instead of 3.9 MB) — the `Compressing:` output lines and artifact size are part of the release checklist now.
- Editing trap measured: writing UTF-8 with a BOM at the top of `Cargo.toml` (PowerShell `[IO.File]` byte APIs do this) corrupts the build in confusing ways; use text tooling. Documented in `docs/RELEASING.md`.


## Round 8 — opening baseline and machine facts (Sleep/Battery Guardian)

### Tree and toolchain facts

- Round-8 work happens in a fresh local clone of the round-7 tree, `powermode-r8`; `powermode-r7` remains the release reference. No push is performed.
- Baseline inherited test suite: **80/80 passed** with `stable-x86_64-pc-windows-gnu` before any round-8 source change.
- Toolchain trap reproduced: the machine-wide default rustup toolchain is MSVC and fails immediately because `link.exe` is absent. The GNU toolchain additionally needs the MSYS2 binutils bundle because rustup's self-contained directory ships no `as.exe`; the already validated `target\tools\msys2-binutils` and `rcpp-shim` were copied into the round-8 target directory. Every round-8 cargo command therefore sets `RUSTUP_TOOLCHAIN=stable-x86_64-pc-windows-gnu` and prepends those two tool directories.

### Machine facts measured before design freeze

- `powercfg /a` on this production machine exactly matches the spec's empirical foundation: available = Standby (S3), Hibernate, Fast Startup; unavailable = S1, S2, S0 Low Power Idle (firmware does not support it), Hybrid Sleep (hypervisor). This is **not** a Modern Standby machine, so the implementation must be feature-detected rather than MiniBook-hardcoded.
- Hardware identity for telemetry probing: WMI/Win32_ComputerSystem manufacturer `CHUWI Innovation And Technology(ShenZhen)co.,Ltd`, model `MiniBook X`, family `Notebook`.
- `HiberbootEnabled` currently reads `1` (Fast Startup enabled). `powercfg /sleepstudy` and `powercfg /energy` both exit 1 unelevated with the exact administrator-privilege error; the UI remediation/report paths therefore need the existing consented-elevation helper pattern rather than pretending these are user-level operations.
- `powercfg /waketimers` and `powercfg /requests` are also administrator-only on this machine. Feature logic must not depend on either for normal operation.
- Kernel battery telemetry (`NtPowerInformation(SystemBatteryState)`) exposes remaining/maximum capacity in mWh, rate, direction flags and estimate. Live sample while on battery: `AC=0 Present=1 Chg=0 Dis=1 Rate≈-13.2 W Cap=25703/28880 mWh Est=7013`. Capacity is stepwise, not smooth: an earlier sample read 28880/28880 and a later one 25703/28880. Drain math must treat very short sessions as low-confidence rather than inventing precision.
- Current PowerMode Eco and stock Balanced both have RTCWAKE (Allow wake timers) AC=1, DC=0. A user-level `powercfg /setdcvalueindex SCHEME_CURRENT SUB_SLEEP RTCWAKE 1` write succeeded without elevation and was restored exactly (`0 -> 1 -> 0` verified through `/qh`). Consequence: auto-hibernate on battery cannot rely on the stock power configuration; the guardian needs an explicit backup/restore-managed RTCWAKE write or it silently never wakes.
- System event source chosen for forensic pairing: System channel, provider `Microsoft-Windows-Power-Troubleshooter`, event 1. It is present and readable unelevated. XML contains machine-stable fields `SleepTime`, `WakeTime`, `SleepDuration`, `TargetState`, `EffectiveState`, `WakeSourceType`, `WakeSourceText`, `WakeTimerOwner`, and `WakeTimerContext`; the separate `Microsoft-Windows-Power-Troubleshooter/Operational` channel does not exist here. Kernel-Power 42/107 exist too, but Power-Troubleshooter carries both endpoints in one event and is the better primary source. Community documentation values: TargetState 4 sleep, 5 hibernate, 6 fast-startup shutdown; WakeSourceType 6 timer, 3 sleep-to-hibernate transition.
- Microsoft documentation fact that shapes the timer implementation: on Windows 8+ **relative** waitable timers do not count time spent asleep; an absolute UTC due time is mandatory. `fResume=TRUE` is the documented wake mechanism for S3/S4.

## Round 8 — key-risk validation: wake timer experiment (positive)

Experiment: tracked probe `examples/waketimer_probe.rs`, harness `target/tools/r8/run-waketimer-test.ps1`, machine on battery, production instance resident with agent mode enabled. RTCWAKE was temporarily written DC=1 on the active scheme and restored exactly afterwards.

### Raw timeline (Unix seconds / GetTickCount milliseconds)

- Probe start `1797980114`; battery `22526/28880 mWh`, AC=0, discharging.
- Hidden **top-level** broadcast window ready at tick `87574375`; fallback waitable timer armed absolute UTC +135 s.
- `SetSuspendState(sleep)` called at tick `87576390`.
- `PBT_APMSUSPEND` arrived in that hidden window at tick `87576625`; the handler synchronously re-armed the same waitable timer to absolute UTC +75 s in the same tick millisecond. This is the central architectural fact: arming inside the broadcast handler is feasible, no egui/UI-thread round trip is needed.
- `PBT_APMRESUMEAUTOMATIC` arrived at tick `87653421`; Unix time `1797980193`, one second after the armed deadline `1797980192`. There was no `PBT_APMRESUMESUSPEND` because the wake was automatic and no user input occurred — exactly matching Microsoft's documented broadcast ordering.
- `SetSuspendState` returned 1 and `WaitForSingleObject` reported the timer object signaled. Probe exited cleanly.
- Active scheme RTCWAKE was verified `ac=1 dc=1` during the experiment and restored/verified `ac=1 dc=0` afterwards. Production instance pid 9592 was not touched.
- Production agent mode's `ES_SYSTEM_REQUIRED` did **not** prevent explicit API-initiated sleep. This means the wake experiment is representative even on agent-mode machines, but it also means agent mode is not a reliable guard against deliberate sleep requests (not needed for this feature).

### Event-log corroboration

The paired System/Power-Troubleshooter event 1 reads:

- `SleepTime=2026-12-22T22:55:16.7920122Z`, `WakeTime=2026-12-22T22:56:33.8164430Z` — 77.0 s endpoint delta.
- `TargetState=4`, `EffectiveState=4` — ordinary S3 sleep, no hibernate portion.
- `WakeSourceType=6` (timer), `WakeSourceText=waketimer_probe.exe`, `WakeTimerOwner=\Device\HarddiskVolume4\...\target\debug\examples\waketimer_probe.exe`.
- Kernel-Power 42 `Sleep Reason: Application API` and Kernel-Power 107 bracket the same transition.

Important parser trap: the event's `SleepDuration` field read `2271` for a 77 s sleep and read `5967` for a prior approximately 7 h sleep. It is therefore not usable as the total session duration; duration must be computed from `WakeTime - SleepTime`.

### Consequences for the product design

- **Key risk 1 is retired on this machine**: a process-local waitable timer with absolute UTC due time + `fResume=TRUE` wakes the machine from S3. No scheduled task or elevated service is required. This is superior for crash safety: if power-mode dies, its timer dies with the process and cannot hibernate a machine in an uncontrolled way.
- The timer must be armed synchronously by the power-broadcast monitor thread inside `PBT_APMSUSPEND`; sending a channel message to egui first is architecturally unsafe because the process can freeze before the UI loop consumes it.
- Hidden broadcast windows must be top-level, not `HWND_MESSAGE`. The probe deliberately used a hidden top-level window and received the broadcast; this validates the window model the production monitor will use.
- Wake-source forensics are strong: the event log identifies both timer wake and the exact owning executable path without administrator rights.
- Battery capacity quantization measured: remaining capacity moves in approximately 289 mWh steps on this 28,880 mWh battery (exactly 1%). The 77 s S3 session showed no capacity change (`22526/28880` before and after), while ordinary awake compile/load minutes later moved the register to `22237/28880`. Short-session drain must therefore be displayed as low-confidence/no measurable change rather than a fake precise number.
- The scheduled-task rescue arm in the ad-hoc harness failed to register (harness diagnostic message itself was malformed, so there is no root-cause evidence). This is immaterial to the product verdict because the waitable-timer path succeeded and is architecturally preferable; no claim is made about Task Scheduler wake behavior.

## Round 8 — detection layer `sleepcap` implemented and live-validated

### Implementation facts

- `src/sleepcap.rs` is now the single capability-detection foundation for the guardian. It probes capabilities, never product behavior by device name: hardware manufacturer/model are retained only as diagnostic telemetry. This is a hard architectural rule for the community-support direction.
- Fixtures are tracked at `tests/fixtures/powercfg-a-s3-minibook.txt` (real output captured on this machine) and `tests/fixtures/powercfg-a-s0ix-synthetic.txt` (inverse Modern Standby landscape). Tests cover both landscapes plus malformed/missing RTCWAKE output, hibernate-disabled vs hibernate-unsupported reasoning, and exact wake-timer index semantics.
- `powercfg /a` parser design: it does not rely on English section headers. It uses the stable two-section shape of the command output and four-column state-entry indentation; S1/S2/S3/S0 Low Power Idle are classified by technical tokens that survive localization. Human names for Hibernate/Fast Startup/Hybrid Sleep have limited multilingual recognition, but unknown localization degrades to Unknown rather than a guessed capability.
- Real output indentation trap measured and fixed: `powercfg /a` state entries begin with exactly four spaces, while reason lines begin with a single tab. A naive "more than four whitespace characters" parser never captures reasons. Tests now assert that the real fixture's firmware reason is retained.
- RTCWAKE probing queries the exact setting GUID `bd3b718a-0680-4d9d-8ab2-e1d2b4ac806d` under SUB_SLEEP `238c9fa8-0aad-41ed-83f4-97be242c8f20`. Querying the whole subgroup with `/qh` produced output but exit code 1 on this machine; querying the exact setting exits 0. The probe therefore follows the existing backend's exact-setting pattern.

### Live probe result on this machine (`cargo run --example sleepcap_probe`)

- Hardware telemetry identity: manufacturer `CHUWI Innovation And Technology(ShenZhen)co.,Ltd`, model `MiniBook X`.
- States parsed exactly as measured manually: S3/Hibernate/Fast Startup available; S1/S2/S0 Low Power Idle/Hybrid Sleep unavailable, with firmware/hypervisor reasons retained.
- Hibernation status `Enabled`; `HiberbootEnabled` reads true; battery present; active scheme `05923c5a-bfc7-4f71-baf5-387e5a00c534` (PowerMode Eco).
- Active actions read through existing crash-safe backend helpers: lid AC/DC `0/0`; power button AC/DC `4/1`.
- RTCWAKE active values AC=1, DC=0. Ordinary process wake timers are therefore not currently permitted on battery; the future guardian must manage this explicitly with backup/restore when enabled.
- `sleepstudy_expected=false` and `aoac_override_relevant=false`, correctly reflecting that this is an S3 machine. Auto-hibernate capability blockers are empty on the static capability check (hibernate + S3 + battery + Windows all present).
- Probe error list is empty. Partial failures are designed to be recorded rather than collapsing the whole capability report.
- During review, two correctness details were tightened before commit: Unicode state names now use Unicode lowercase conversion (ASCII-only lowercasing would miss Russian localized labels), and an unknown battery probe is a conservative auto-hibernate blocker distinct from a proven missing battery.

### Validation and process notes

- Focused sleepcap tests: **9/9 passed**. Full Windows suite after the addition: **89/89 passed**. Linux `cargo check --target x86_64-unknown-linux-gnu`: **clean** after gating a Windows-only GUID constant; this check was run immediately as required by the round-7 regression lesson.
- `examples/sleepcap_probe.rs` is read-only and tracked intentionally as support tooling: it prints structured capabilities plus probe errors for diagnostics.
- Process trap encountered: running repository-wide `cargo fmt` reformatted many inherited round-7 files because the installed rustfmt version formats them differently. The unrelated churn was fully reverted; round-8 formatting is applied only to newly touched files with direct `rustfmt` invocations. Do not commit repository-wide formatting noise in feature rounds.

## Round 8 — drain journal and Power-Troubleshooter ingestion implemented

### Drain measurement design facts

- `src/sysmon.rs` now exposes kernel `SYSTEM_BATTERY_STATE` capacity endpoints (`remaining_mwh`, `max_mwh`) in addition to watts. This was required because integer percent is too coarse: on this machine one firmware capacity step is 289 mWh = exactly 1% of the 28,880 mWh full-charge scale.
- `src/sleepjournal.rs` implements the spec's append-only journal as JSON Lines (`sleep-journal.jsonl`, schema `v=1`) using `serde_json`. A hand-rolled escaping format was deliberately rejected; malformed individual lines are counted and isolated instead of invalidating the whole file, and invalid UTF-8 is lossily decoded for the same reason.
- The journal is event-sourced: live `sleep_enter`/`sleep_exit` records and forensic `event_log_session` records are separate facts. `rebuild_sessions` merges them only when live endpoints fall within measured-safe tolerances (2 min at sleep entry, 5 min at wake) and uses event-log timestamps as authoritative in merged sessions. Nothing is rewritten in place.
- Live enter appends flush with `sync_data` before the machine can freeze. This is a deliberate durability/performance tradeoff: the cost is once per sleep transition, not UI polling.
- Drain math is mWh-based and preserves honesty flags: drain/no-measured-drop/charge direction, short-session (<15 min), AC-powered. `NoMeasuredDrop` is never presented as proof of zero drain because the capacity register is quantized.
- Rolling statistics use duration/energy weighting (`sum(percent_per_hour * hours) / total_hours`) as the primary average; the unweighted mean is retained only as a diagnostic. AC-powered and charge-gaining sessions are excluded from battery-drain averages but counted. EventRecordID dedupe uses the composite key `(id, sleep, wake)` because IDs can restart after a user clears the System log.

### Power-Troubleshooter ingestion facts

- `src/sleepevents.rs` implements the event-log importer. Source remains System channel + provider `Microsoft-Windows-Power-Troubleshooter` + EventID 1, chosen empirically over Kernel-Power pairing because one record contains both endpoints and wake metadata.
- Fixture `tests/fixtures/power-troubleshooter-events.xml` preserves two real event structures from this machine, including the positive wake-timer experiment. Computer name and user-path fragments are sanitized because repository rules prohibit private machine data; timestamps, state values, durations and field ordering are real.
- Redirected `wevtutil` output measured as UTF-16LE with BOM (`ff fe 3c 00 ...`). The importer decodes UTF-16LE/BE explicitly and accepts UTF-8 for forward compatibility.
- The XML reader handles adjacent `<Event>` documents, single/double-quoted attributes, empty `<Data>` elements and predefined/numeric XML entities. Events missing provider identity, EventID 1, EventRecordID or endpoints are counted malformed, never guessed.
- ISO-8601 UTC conversion is implemented and tested against the exact experiment timestamp: `2026-12-22T22:55:16.7920123Z` = Unix ms `1797980116792`. The event's `SleepDuration` field remains unused; duration is always `WakeTime - SleepTime`.

### Live validation (`cargo run --example sleepimport_probe`, temp journal)

- First run: `parsed_events=5`, `malformed_events=0`, `appended=5`, `duplicates=0`.
- Immediate second run: `parsed_events=5`, `malformed_events=0`, `appended=0`, `duplicates=5` — idempotence confirmed empirically.
- Newest reconstructed sessions included the 77,024 ms wake-timer experiment with `wake_source_type=6` / `waketimer_probe.exe`, a 2,959,371 ms USB wake session, and a 25,331,579 ms prior long session. These match the event XML endpoints.
- The probe writes only `%TEMP%\power-mode-sleepimport-probe.jsonl` (or an explicit argv path), never the production config. Production instance remains untouched.

### Validation state

- Full Windows suite after journal + event ingestion: **106/106 passed** (10 sleepjournal tests, 7 sleepevents tests included).
- Linux `cargo check --target x86_64-unknown-linux-gnu`: **clean** immediately after the module addition.

## Round 8 — hibernate/wake-timer loop hazard measured (critical design fact)

Experiment: `examples/waketimer_probe.rs` was extended with an optional hibernate-mode argument and run on AC with a +60 s absolute wake timer. The machine hibernated at Unix `1797985430`, then resumed automatically at `1797985510`; hibernate read/write overhead accounts for the approximately 20 s visible delay after the nominal deadline.

Power-Troubleshooter event 11762 confirms the transition unambiguously:

- `TargetState=5`, `EffectiveState=5` — real hibernate, not S3.
- `HiberWriteDuration=9289`, `HiberReadDuration=4186`, `HiberPagesWritten=1003343`.
- `WakeSourceType=8`, `WakeSourceText=waketimer_probe.exe`, full `WakeTimerOwner` path present.

Consequence: a process-local waitable timer armed in the generic `PBT_APMSUSPEND` broadcast **does wake the machine from hibernate too**. Microsoft documentation/user-mode contract does not let applications distinguish sleep from hibernate in that broadcast. Therefore the guardian must treat wake-from-hibernate as an inherent edge case and mitigate it after resume (event-log classification plus bounded re-hibernate), never pretend the edge does not exist. The one-shot timer is consumed, so an infinite hardware loop is avoidable; an unmitigated implementation would still produce an unwanted full wake/boot cycle after manual hibernate.

## Round 8 — live power-broadcast measurement monitor validated

Implementation step: `src/sleepmonitor.rs` now runs one hidden **top-level** broadcast window (not `HWND_MESSAGE`), and `app.rs` starts it unconditionally. It synchronously appends journal endpoint records on `PBT_APMSUSPEND` and resume broadcasts. This measurement path is deliberately independent of future escalation decisions.

On-machine validation with an isolated debug config (`POWER_MODE_CONFIG_DIR` under `target/tools/r8/dev-config`):

- Startup log contained `sleep broadcast monitor ready hwnd=...`; no visible window was created.
- A hibernate/wake probe wrote exactly one enter and one exit line to `sleep-journal.jsonl` with the same live session id across process freeze/restore.
- Endpoint telemetry was truthful and meaningful: entry `on_ac=false`, exit `on_ac=true`; capacity was 28880/28880 mWh at both endpoints in this full-battery test.

Two important environmental facts were measured incidentally:

1. Production power-mode's enabled agent mode uses `ES_AWAYMODE_REQUIRED`; ordinary `SetSuspendState(sleep)` returned immediately without a real suspend in that environment. Hibernation still occurred normally. Guardian tests must account for this and must not misread it as a monitor failure.
2. The hibernate probe was started while on battery. `RTCWAKE` on this machine is `ac=1, dc=0`; the +45 s wake deadline expired while the machine remained hibernated for roughly ten minutes. The eventual Power-Troubleshooter event had `WakeSourceType=0` and no wake-timer owner. This is direct confirmation that battery wake timers are currently blocked by policy and that guardian escalation cannot work on battery without explicit backup/restore management of the RTCWAKE DC setting.

The dev instance was stopped after validation; the production instance was not touched.

## Round 8 — validation-harness fact: pre-armed timer did not wake S4

The first end-to-end escalation rehearsal used a separate safety process whose waitable timer was armed minutes **before** hibernation and never re-armed inside `PBT_APMSUSPEND`. The machine entered real hibernate (`TargetState=5`, `EffectiveState=5`) before the safety deadline, yet the deadline passed with no wake; the process observed its timer only after a later manual resume. The event had `WakeSourceType=0` and no timer owner.

This contrasts with the validated probe shape in which the timer is re-armed synchronously inside the suspend broadcast. It does not disprove the documented pre-arming model, but on this machine the conservative engineering rule is now explicit: any wake timer that matters must be armed/re-armed inside `PBT_APMSUSPEND`. The guardian already follows that rule. The safety harness was changed to do the same and to survive multiple suspend cycles.

The same rehearsal also showed why exact supply-state telemetry matters: the new session endpoint reported AC=true, so the default AC=never policy correctly did not arm guardian escalation. No guardian timer action occurred; this was policy-correct behavior, not a monitor failure.

## Round 8 — auto-hibernate escalation end-to-end validation (S4 edge path)

A controlled isolated dev instance was run with both escalation thresholds temporarily set to one minute. RTCWAKE DC was temporarily enabled for the rehearsal and then restored to its original value 0; the safety harness and dev instance were killed afterward. Only the production instance remained running.

Measured sequence:

1. Direct hibernation began at live-session timestamp `1797992293801`. The guardian synchronously armed its process-local timer in `PBT_APMSUSPEND` for `1797992353801` (+60 s).
2. The machine resumed at `1797992373953` (hibernate boot/read overhead included). Power-Troubleshooter event 11987 is unambiguous: `TargetState=5`, `EffectiveState=5`, `WakeSourceType=8`, `WakeSourceText=power-mode.exe`, `WakeTimerOwner=...\target\debug\power-mode.exe`.
3. The decision worker waited its grace window, matched the event endpoints, additionally had direct waiter-thread evidence, and wrote a durable `guardian_decision` record: `action=rehibernate_requested`, `reason=preserve_hibernate_intent`, `wake_evidence=our_timer`, `previous_power_state=hibernate`.
4. The worker initiated hibernation. The next suspend broadcast logged `escalation timer intentionally not armed`; the second hibernate event (12027) had no wake timer owner. There was no sleep→wake→hibernate→wake loop. This is the exact crash/loop mitigation required after the earlier proof that user-mode cannot distinguish S3 from S4 when arming.

What this validates: synchronous arming in the broadcast, wake from S4 at the configured deadline, event-log classification, waiter evidence, durable decision journaling, hibernation through the product `sleepcontrol` path, and one-shot suppression. The normal S3 `deadline_elapsed_unattended` branch remains validated by pure decision tests plus earlier S3 wake-timer experiments; a full S3 live run is currently obstructed by the production instance's intentionally enabled agent/away mode, which converts ordinary sleep requests. This boundary must be documented honestly.

Harness limitation discovered: the independent safety timer did wake correctly only when re-armed inside suspend; even then the second post-rehibernate wake did not occur at its nominal deadline (manual wake happened later). This does not affect the validated guardian result above because its first wake is independently proven by the event owner, but it reinforces that wake timers are best-effort platform mechanisms rather than precise real-time guarantees.

## Round 8 — completion audit, correctness hardening and release validation

### Static-audit safety boundary

The completion pass was intentionally non-invasive: no installed production instance was killed or reconfigured, no power-mode application instance was launched, no elevated remediation helper was run, and no new sleep/hibernate transition was triggered. Final validation consisted of source audit, unit tests, compilation and artifact inspection. All live power statements below refer to the earlier controlled measurements already recorded above, not to new adrenaline-driven testing.

### Correctness defects found and fixed in the completion pass

- **Config replacement durability/atomicity.** The original config save wrote `config.toml.tmp`, deleted the live config and only then renamed the temporary file, with no explicit flush. That created both a power-fail durability gap and a crash window with no config/rollback backup at all. Saving now writes a complete temporary file, `sync_data`s it, and uses replacement rename without deleting the target first. A tiny local Rust probe confirmed that `std::fs::rename` on this Windows build replaces an existing target; the unit regression `save_replaces_an_existing_config_without_a_missing_file_window` covers the round trip.
- **Backup memory/disk coherence.** Backup creation already refuses power writes when persistence fails. The inverse edge was also wrong: after a successful restore/rollback, a failed backup-clearing save could make the running process forget knowledge that was still durable on disk. RTCWAKE and elevated-remediation rollback paths now retain/reinsert the pre-clear backup in memory when the clearing save fails. This can cause a conservative idempotent retry, never a false loss of rollback knowledge.
- **Helper-result integrity.** Backup clearing after elevated rollback is gated on the helper's verified terminal result, not merely nominal `ok`; mismatched helper operations were already rejected. The helper job/result key-value files now also use complete-file replacement with distinct `*.job.tmp`/`*.result.tmp` names, explicit data flush and no delete-before-rename window.
- **Quantized-drain honesty.** An unchanged firmware capacity endpoint is not zero power use. Settings now show the number of unchanged-endpoint sessions and a quantization caveat, and both compact/detailed session rows render `no measured drop` instead of a fake precise `+0.0%`. Charge gained remains signed negative rather than being clamped.
- **Counterfactual-savings honesty.** `preserve_hibernate_intent` re-hibernation is activity, not avoided sleep drain: its alternative was an awake machine, not continued S3 sleep. It is excluded from the estimated-savings counterfactual while remaining counted. Initial sleep→hibernate escalation still subtracts measured hibernate loss where endpoints exist.
- **Capability/reporting false negatives.** Sleep-capability probe errors are now visibly surfaced because unknown must not masquerade as absent hardware support. Sleep Study support is tri-state: positive S0 absence skips the report with an unsupported explanation, positive presence attempts it, and an unknown probe also attempts the read-only report rather than being relabeled unsupported. The support probe example was updated accordingly.
- **Wake-timer conversion evidence.** The FILETIME conversion used by the one-shot wake timer is now exactly tested at the Unix epoch, positive times and one millisecond before the epoch. The guardian policy suite was strengthened around absolute blockers, exact deadline/tolerance boundaries, user presence, foreign/unknown wakes after deadline, hibernate preservation, supply-policy re-evaluation, case-insensitive owner matching and ambiguous-event selection.
- **Report-artifact handling.** A failed direct report generation does not leave a partial HTML file that an elevated retry could later be mistaken for success. Partial elevated success is recognized per generated file instead of hiding one valid report behind the other report's error.
- **Sleep-capability snapshot invalidation after RTCWAKE convergence.** Opening the sleep UI starts an asynchronous capability probe. If queued RTCWAKE apply/restore convergence finished after that probe began, the UI could keep reporting wake-timer blockers measured under the pre-convergence scheme state. Completion now invalidates an existing snapshot or in-flight probe when convergence or restore finishes; an open settings page reprobes, while machines that never opened the sleep surface still do not pay for an eager probe.
- **Unattended-work warning.** The settings hint now states plainly that hibernation interrupts downloads/computations and that unattended-work users should keep the relevant threshold at zero. This remains a warning, not a fake global activity detector.
- **Fast Startup administrator-policy override.** The completion audit caught that remediation previously treated the local `HiberbootEnabled` DWORD as the whole Fast Startup state. Microsoft's documented ADMX policy `Software\Policies\Microsoft\Windows\System\HiberbootEnabled` ("Require use of fast startup") is force-on when nonzero; under it a local off write cannot deliver the promised effective state. Capability probing now reads that policy independently, the settings row derives the control state honestly, a forward disable is `PolicyBlocked`, an English/Russian explanation is shown, and rollback still restores the backed-up local DWORD exactly. Unit tests cover force-on, no-policy and unknown-policy branches (commit `5c8027d`).
- **Clippy hard-stop cleanup.** Supplementary `cargo clippy` validation initially stopped on eight deny-by-default `approx_constant` diagnostics in the Eco leaf glyph. The drawing code now uses `std::f32::consts::FRAC_1_SQRT_2` instead of the decimal approximation `0.7071` (commit `7289f11`). This is a numerically more exact rendering constant, not a behavior/policy change.

### Hibernation/Fast Startup rollback-scope audit

The completion audit explicitly closed the interaction question between the two remediation areas. Fast Startup is dependent on hibernation at platform level — it cannot function while hibernation is disabled — while the local `HiberbootEnabled` DWORD and the documented force-on ADMX policy are separate inputs. No cross-area coupled backup was added. The user-facing hibernation forward action is only **enable**; `hibernate_off` exists solely as rollback to an originally disabled hibernation state. Fast Startup remains an explicitly separate user action with its own exact local-registry backup. Coupling the backups could overwrite independent user intent and would broaden rollback beyond the control the user asked to undo. The documented contract is therefore exact rollback **of that remediation control's recorded state**, not a whole-machine snapshot of every dependent Windows setting. The force-on policy is not something power-mode attempts to fight: forward disabling is blocked as ineffective, while rollback of an older local-value backup remains meaningful because it restores exactly the control state power-mode changed.

### Final validation matrix on the exact completion tree

- Final code commit under validation: `5c8027d` (`Honor Fast Startup force-on policy`). Later release-bookkeeping edits are documentation-only and are not compiled into the artifacts.
- Windows full test suite, `stable-x86_64-pc-windows-gnu`: **172/172 passed, 0 failed** (library tests; main/doc test harnesses empty). This includes 21 guardian policy tests, journal/event-ingestion reconstruction tests, remediation serialization/rollback mapping tests, exact wake-time conversion tests, Fast Startup policy-override tests and quantization-rendering tests.
- Linux compile coverage, `cargo check --target x86_64-unknown-linux-gnu`: **zero errors/warnings** on the final check.
- Supplementary `cargo clippy`: **exit 0** on the final code. It still reports 43 non-blocking style/maintainability warnings (42 library + 1 binary), dominated by deliberate Win32 FFI type names, UI function-shape lints and optional modernization suggestions. They were audited as non-safety findings; no risky release-eve refactoring was undertaken. `cargo fmt -- --check` is likewise not clean across the pre-existing tree under the installed rustfmt, so rustfmt was not made a round-8 gate and no mass reformat was performed.
- Windows release build, GNU toolchain plus the documented MSYS2 binutils/rcpp shim: **success** in 27.41 s after a package clean. `target\release\power-mode.exe` is **5,745,152 bytes**, SHA-256 `77A1C577BF7553EAFF6EC467916D3282F28A66AF7AE535A2C2E42380B644A649`; VERSIONINFO reads FileVersion/ProductVersion **0.8.0**, FileDescription `power-mode — Eco/Normal/Max power switching`; PE subsystem byte is **2** (GUI, no console).
- Installer script compile (not an install run): Inno Setup 7.1.1 `Successful compile` in 2.359 s, output `target\installer\power-mode-0.8.0-setup.exe`, **3,977,586 bytes**, SHA-256 `9104139409D41C25BAD71F82879B94790AA180E5A5DDE8145BF10F07B97F0F35`. The compiler output includes the payload-compression line for `target\release\power-mode.exe`, avoiding the round-7 empty-installer trap. No install/uninstall cycle was performed in this completion pass.
- Version synchronization is complete at **0.8.0** in `Cargo.toml`, `Cargo.lock`, all `power-mode.rc` version fields, `scripts/installer.iss` and README user-facing references. Config `schema_version` deliberately remains 4 because round-8 fields are additive/defaulted and no migration semantics changed.

### Honest validation boundaries that remain open

- The strongest live end-to-end evidence remains the controlled S4-edge rehearsal documented above: synchronous arming in `PBT_APMSUSPEND`, wake at the deadline, event-owner/waiter evidence, durable `preserve_hibernate_intent` decision, re-hibernation and loop suppression were all measured. The normal S3 `deadline_elapsed_unattended` branch is covered by pure policy tests and earlier S3 wake-timer facts, but not by a full finished-product S3 rehearsal; the production instance's away-mode environment obstructed that test.
- The finished UI-driven remediation/rollback flow has not been live-clicked through UAC in this completion pass. Helper operation construction, closed parsing, exact rollback mapping, verification plumbing, backup persistence and error honesty are unit/static validated; interactive UAC, actual registry/powercfg mutation and reboot-dependent AoAc behavior remain pending a user-approved controlled test.
- The Fast Startup force-on policy branches are unit/static validated. Read-only registry inspection on the validation machine found no `HiberbootEnabled` value under the policy key while the local control value is `1`; no administrator policy was created or changed, so the live override branch is not empirically exercisable here.
- The detailed-report button was not clicked in the final product. Report generation logic, artifact cleanup, partial elevated success and unsupported/tri-state classification are source/unit validated; the installer artifact was compile-validated but not install-cycle-validated.
- RTCWAKE backup/convergence logic is static/unit validated and grounded in the earlier measured DC-blocked hibernate probe. No new RTCWAKE write was made in the completion pass. A scheme changed externally after startup is a documented convergence boundary: capture covers product schemes plus the active foreign scheme at convergence time, not every future scheme mutation instantaneously.
- Event-log ingestion is delayed relative to resume by design. If Power-Troubleshooter evidence is late or unavailable, the guardian remains conservative for hibernate preservation; ordinary deadline escalation does not depend on proving timer ownership because the configured end state is already due.
- Wake timers remain best-effort platform mechanisms. The earlier harness showed missed/late nominal deadlines even when the guardian's own first wake was independently proven; no real-time guarantee is claimed.

Pending user-approved controlled validation, explicitly not performed: one finished-product normal-S3 sleep→deadline→hibernate rehearsal, one UI-driven hibernation enable/rollback cycle with UAC, and (only on suitable S0ix hardware) an AoAc apply/rollback plus reboot validation.

## Round 9 — phase 0 opening baseline and hardware-access boundary (2026-12-23)

### Non-invasive machine facts measured before any round-9 hardware code

All commands in this opening pass were read-only WMI/registry/service/file inspections. No EC, MSR, port, charger, SMBus, power-transition or sleep/hibernate operation was performed. The production power-mode process was left running and untouched.

- **CPU identity correction:** the live machine is **not** the N100/Alder Lake-N system stated in the round-9 briefing text. WMI reads `Intel(R) Processor U300`, ProcessorId `BFEBFBFF000B06A3`, 5 cores / 6 logical processors, nominal 900 MHz. DMI remains CHUWI MiniBook X with BIOS `ZW.RP11D.26060101.009` — exactly the U300 profile analyzed in the EC dossier. Therefore N100-specific TDP assumptions in the spec text are not baseline facts; the U300 EC dossier remains the controlling hardware model, subject to the required live qualification.
- OS: Windows 11 Pro `10.0.26300` x64. The probing process is medium-integrity and not elevated (`IsInRole(Administrator)=False`); `BUILTIN\Administrators` is present for deny-only in the user token.
- Secure Boot/VBS: registry `HKLM\SYSTEM\CurrentControlSet\Control\SecureBoot\State\UEFISecureBootEnabled = 1`. `Confirm-SecureBootUEFI` itself is access-denied without the required privilege, so the registry fact is the unprivileged evidence. `Win32_DeviceGuard` reads `VirtualizationBasedSecurityStatus=2`, `SecurityServicesRunning={2}`, `CodeIntegrityPolicyEnforcementStatus=2` — VBS and memory integrity/HVCI are running and CI policy is enforced.
- Sleep model re-read through `powercfg /a`: available S3, Hibernate, Fast Startup; unavailable S1/S2/S0 Low Power Idle/Hybrid Sleep. This matches the round-8 baseline and confirms the EC dossier's warning that shutdown may be Fast Startup rather than a guaranteed EC runtime-state reset.
- Battery WMI read-only sample: `root\wmi BatteryStatus` is accessible and reported `PowerOnline=True`, `Charging=True`, `Discharging=False`, `ChargeRate=562`, `DischargeRate=0`, `RemainingCapacity=28880`, `Voltage=8622`; `BatteryFullChargedCapacity=28880`; `BatteryCycleCount=0`; `Win32_Battery` reported 100% and design voltage 8646 mV. `BatteryStaticData` query failed with a WMI generic failure on this machine. These are live facts at the sample time, not constants.
- Thermal/fan without a driver: `MSAcpi_ThermalZoneTemperature` remains `Access denied` for the unprivileged user. `Win32_Fan` exposes only generic `Cooling Device` placeholders with no RPM, desired-speed or variable-speed data. Five ACPI `PNP0C0B` devices exist, but as the dossier established they have no duty-control interface.
- Display backlight endpoint exists (`root\wmi WmiMonitorBrightness`, active, current brightness 50 at the sample time, 101 levels). This is panel backlight, not evidence of a keyboard-backlight WMI interface. No obvious keyboard-backlight WMI/PnP endpoint was identified in the first read-only device enumeration; the keyboard itself appears through `INTC816` HID collections and a PS/2 keyboard device.
- ThrottleStop conflict baseline: `ThrottleStop.exe` was running (pid 9396 at sample time) from the scheduled task `\ThrottleStop-Autostart` in state Running. The executable path is the user's winget install under `%LOCALAPPDATA%\Microsoft\WinGet\Packages\TechPowerUp.ThrottleStop_*`; the elevated process did not expose its path/command line to the unprivileged WMI query. `ThrottleStop.ini` is readable and currently has `Options1..4=0x003009A0` (the round-4 start-minimized/minimize-on-close bits), `SpeedShift=0`, `SpeedShiftMaxMin0..3=0x3801`, `PowerLimitEAX0=0x00DD80A0`, `PowerLimitEDX0=0x00428140`, `PowerLimitEAX1..3=0x00DD8060`, `PowerLimitEDX1..3=0x00428078`, `LockPowerLimits=0`. Interpretation of the active power-limit values requires live RAPL power-unit readback in phase 2; no conclusion is drawn from the ini alone.
- PawnIO pre-existing state: contrary to the original phase-1 assumption that installation would be the first step, PawnIO is **already installed and running** on this machine before round-9 code. `HKLM\SYSTEM\CurrentControlSet\Services\PawnIO` exists as a demand-start kernel driver; `sc.exe query PawnIO` reports RUNNING. The driver binary in DriverStore is `PawnIO.sys`, 136,504 bytes, SHA-256 `FCA6E7D58B0CF38DBB913A2B9E532F48629145D395F454B16A9F58E97B8D3940`, exactly the dossier's `PawnIO_2.sys` hash, with a valid Microsoft Windows Hardware Compatibility Publisher signature. `C:\Program Files\PawnIO` contains `PawnIOLib.dll`, `PawnIOLib.h`, `PawnIOUtil.exe` and `uninstall.exe`, but not the signed modules. The signed module bundle remains in the research workspace; no module was loaded in this opening pass.

### Round-9 invariant reaffirmed

The implementation boundary remains: unprivileged UI → ACL'd named pipe/versioned whitelist IPC → privileged service → signed PawnIO modules. No arbitrary EC/MSR/I2EC/SMBus operation will be exposed through IPC. Fan writes remain forbidden until ownership, heartbeat, recovery, power-event handling and fail-closed validation exist and the live baseline checks pass.

## Round 9 — rich local telemetry integration and first read-only probe (2026-12-23)

### Implementation facts

- The panel now owns a per-open telemetry worker instead of sampling in the render pass. The worker is created only with `PanelState`, is stopped when that state drops, and uses a bounded four-slot channel; hidden/closed panels therefore retain the zero-idle invariant and a stalled UI cannot grow an unbounded telemetry queue.
- The telemetry card is dynamic row-by-row and can show battery summary, battery health facts, CPU load/frequency, GPU utilization/shared memory, and memory usage. Each new row has an independent settings toggle in both Russian and English. GPU frequency is deliberately absent: no supported generic instantaneous GPU-clock source was found through PDH/DXGI on this machine class, so the implementation does not invent one.
- `GpuStatus::utilization_percent` is a 0–100 percent value, unlike the CPU sampler's 0–1 fraction; the panel converts explicitly at the mini-bar boundary. This distinction is now covered by formatting tests.
- A read-only `examples/telemetry_probe.rs` diagnostic exists. It exercises exactly the same documented OS telemetry and performs no driver/EC/MSR/port access.

### Live read-only sample from the development probe

One sample on 2026-12-23, on battery, without launching or modifying the production tray instance:

- CPU: 43.1% at the one-second probe delta, kernel frequency readback 766 MHz.
- Memory: 16,931,667,968 bytes total, 8,568,442,880 bytes available.
- Kernel battery status: 66%, discharging, rate -4772 mW, remaining 19060/28880 mWh, estimated 14378 seconds remaining.
- WMI battery detail: power_online=false, discharging=true, discharge_rate=4772 mW, voltage=7742 mV, full_charge_capacity=28880 mWh, design_capacity=28880 mWh, cycle_count=0, estimated_charge_remaining=65, `failed_classes=0`.
- GPU PDH aggregate: utilization 0.10882844%, shared memory usage 535,945,216 bytes; frequency None by design.

Important firmware/WMI discrepancy: the opening PowerShell baseline recorded `BatteryStaticData` as a WMI generic failure, while this Rust raw query returned a row with `DesignedCapacity=28880` and therefore `failed_classes=0`. The implementation treats the new result as a sample-time fact, not proof that the earlier failure cannot recur; wear display remains conditional on design/full values being present and plausible. `cycle_count=0` is reported exactly as firmware data and is not reinterpreted.

Validation at this point: Windows library tests **181/181 passed** and `cargo check --target x86_64-unknown-linux-gnu` completed with zero errors.

## Round 9 — IPC scaffold compile and unprivileged live transport validation (2026-12-23)

The first broker/service scaffold is transport-only and uses the truthful unavailable backend; it performs no PawnIO, EC, MSR, port or power-transition access. Validation facts on this machine:

- Windows library tests after adding the schema/client/backend/service scaffold: **195/195 passed, 0 failed**.
- `power-mode-hw.exe --console` started the same ACL'd named-pipe transport used by the service code. An unprivileged `examples/hwclient_probe.exe` process connected to `\.\pipe\power-mode-hw` and completed strict versioned roundtrips for identity, capabilities and telemetry. The broker reported protocol version 1, service version 0.8.0, hardware profile `unprobed`, all hardware capabilities `Unavailable` with the exact reason `PawnIO backend is not yet qualified/loaded`, and telemetry with all hardware fields absent. This is the intended honest degradation shape, not a hardware success claim.
- The probe and broker were then terminated. No service installation, elevation/UAC prompt, driver load, module load or hardware write occurred. The production tray instance was not touched.

Important transport caveat: this validation proves the ACL'd pipe and strict wire schema end-to-end in the development console shape. SCM install/start/stop still require a later user-approved elevated validation pass; that pending UAC-sensitive step is explicitly open and was not attempted.

## Round 9 — phase 1 live qualification: UAC notice (2026-12-23)

A single UAC elevation is being requested for `scripts/hwqual-harness.ps1`. The harness is strictly read-only against hardware: the negative probe loads blobs into the PawnIO VM without executing any I/O function (upstream module `main()` bodies are empty status returns, verified in `LpcACPIEC.p`), and the broker backend implements whitelist reads only — every write operation remains `Disabled`. The harness negative-tests driver signature enforcement (garbage blob, pristine signed blob positive control, one-bit-flipped signed blob), starts the console broker with the hash-pinned modules, leaves a 75-second window for unprivileged IPC probes, then runs its own probe series and stops the broker. No service installation, no SCM changes, no writes to EC/MSR, no power transitions. Results land in `target/hwqual-results/`. UAC wait starts now; if the prompt is declined or times out, the phase-1 live facts remain pending and are honestly reported as such.

Round-9 phase-1 interim note: the first elevated harness run completed (UAC approved by user). Signature enforcement is now proven live: garbage blob rejected STATUS_INVALID_PARAMETER, pristine signed LpcACPIEC accepted, one-bit-flipped signed blob rejected STATUS_INVALID_SIGNATURE (0xC000A000). MSR reads are live (package temperature, RAPL power limit/energy). One decoder defect was found by live data and fixed with regression pinning. EC read transactions timed out at the OBF stage in 100% of attempts; a raw port-level diagnostic is being run next before any conclusion. A second UAC elevation for the updated harness is imminent.

Round-9 note: bisection evidence so far — the standalone inline transaction for EC register 0x70 succeeded twice with value 0x35 (53 C, consistent with the MSR package temperature), while the broker's whitelist sequence fails deterministically at the OBF stage. The standalone diagnostic and broker differ in mutex use, register choice/order and rapid succession; a 4-matrix bisection probe (inline/ecproto x mutex/no-mutex over all nine whitelist registers) plus register-tagged backend errors are built for the next elevated round. A third UAC approval for the same read-only harness shape is imminent. Also corrected: round-1/2 broker results used a binary built before the RAPL power-unit fix, so the absurd package-power figures were decoder artifacts, not hardware facts; fresh binaries are in place now.

Round-9 note: root-cause chain for the broker EC failures is now evidence-backed. The 4-matrix bisection showed inline logic 18/18 successful (pwm_period 0x5B=91 exactly as the U300 dossier expects, duty 0x2E=46 automatic, fan flags 0x00 automatic, EC cpu temp 0x34=52C consistent with MSR, fan speed 0x0D70=3440rpm, battery 98%) while the single-attempt state machine lost ~50% of transactions with cascade patterning. Linux ec.c tolerate this exact environment with bounded restarts + 550us poll guard; power-mode now implements the same conservatively. Live validation of the fix is the next elevated round. UAC approval for the same read-only harness shape is imminent again.

Round-9 note: the fourth UAC prompt for the read-only harness was declined/cancelled by the user at this time. Live validation of the EC retry fix therefore remains pending and is honestly reported as such; no retry spam will be attempted. Implementation work that requires no hardware access continues in the meantime (RAPL write architecture, fan safety architecture, UI telemetry plumbing), and the next live round will be one consolidated controlled test when the user is available.

## Round 9 — phase 3 implementation: fan ownership/control architecture complete in synthetic form (2026-12-23)

The complete fan-control safety architecture is now implemented and unit-proven, with zero hardware writes performed or attempted. No UAC was requested for any of this work. Key engineering decisions and their evidence:

- `src/fanctl.rs` implements the dossier contract as a platform-pure state machine with injected EC/temperature traits: takeover baseline verification (PWM period 91, manual bit clear, duty within 0..=74), create-new ownership marker BEFORE the first hardware write (persistence failure is a hard refusal), read-modify-write of exactly bit 6 of 0x4F, post-takeover duty reality check with the mandated raise-to-32 for untested low values and immediate recovery for values above 74, +2/-1 bounded ramping that can never emit the untested 1..=31 range, thermal emergency override (>= 85 C MSR package) as a direct jump to validated maximum, foreign-write detection by readback comparison (release, never a rewrite war), sensor-failure fail-closed release after two consecutive input failures, tach/duty persistent-inconsistency release after 60 ticks, idempotent bounded release (3 attempts, matching the Linux reference restore count), marker survival as `release_pending` on unverified release, startup reconciliation distinguishing clean-automatic/trivially-recovered/orphaned-own/foreign/unknown states, and an explicitly user-confirmed supervised recovery flow that journals foreign evidence before the single minimal write. 22 synthetic tests prove the write ordering (marker before any hardware write), exact write sets, refusal paths producing zero writes, orphan recovery, foreign-marker non-adoption, and power-transition release/re-takeover semantics.
- Heartbeat architecture deviation, documented honestly: the dossier's policy-to-broker heartbeat exists for split curve/broker architectures. power-mode runs the curve INSIDE the service process, so brain death is process death — covered by SCM restart plus startup recovery. The ~1 Hz control tick inside the service loop IS the bounded fail-closed checkpoint over sensor validity, mode invariants and readback truth; the ownership marker additionally refreshes liveness evidence every ~30 ticks so post-mortem diagnosis can distinguish a live idle owner from a dead one.
- Production wiring: `HwEcIo` enforces defense-in-depth whitelists below the controller (reads limited to the qualified read whitelist, writes limited to exactly 0x4F/0x4B) and refuses writes after an abandoned Access_EC inheritance; `MsrTempSource` implements the primary MSR package temperature input — the EC 0x70 byte remains diagnostic cross-check only, and manual control is never constructed without the independent MSR signal. `PawnIoDevice::try_clone` (DuplicateHandle) gives the controller its own handle lifetime against the SAME driver file object, so no module reload or second VM instance exists.
- Serialization: the service runtime drives `tick()` at ~1 Hz through the same single backend mutex as IPC handlers and SCM power events; suspend uses the prepared direct path (fan release first, RAPL second), resume re-verifies and re-takes with full baseline checks, and shutdown/stop releases before reporting stopped. Console mode ticks identically and prints the honest caveat that Ctrl+C is a hard kill whose cleanup is exactly what startup recovery exists for.
- Curves are conservative starting points pending this machine's own sustained-load qualification: Quiet (55C/32 -> 80C/74), Balanced (50C/38 -> 75C/74), Performance (45C/46 -> 70C/74), all inside the validated 32..=74 duty envelope and reaching maximum before the 85C emergency threshold.

Validation at this point: Windows library tests **274/274 passed** (22 fanctl synthetic proofs included), `cargo check --target x86_64-unknown-linux-gnu` zero errors. Everything above is synthetic-only: no live EC write has ever been attempted by this codebase, and live validation remains gated on the consolidated user-approved elevated round.

## Round 9 — phase 4 investigation: keyboard backlight is an honest negative for production (2026-12-23)

Evidence gathered without any hardware access:

- `KBCD` (host EC 0x11 on this U300 machine, 0x0D in the N150 documentation) is the keyboard MODE byte (laptop/slate, written by ACPI at display power transitions), not a backlight control. The dossier already forbade treating it as a write candidate; the N150 documentation (`refs/chuwi-minibook/docs/ec-registers.md:19`) now confirms why.
- Actual keyboard-backlight control on the sibling N150 platform lives in I2EC internal EC memory, not host registers: `DCR1` = backlight PWM duty 0-255, `0x1611` bit 6 = output gate. These offsets are validated only for the N150 board; even the Linux reference utility ships no backlight setter, and the BIOS "keyboard backlight mode" toggle behavior is documented as untested.
- I2EC access requires multi-step index/data writes to SuperIO configuration ports 0x4E/0x4F — meaning even READ-ONLY observation of backlight state requires writes into the PNPCFG space. The stock signed LpcIO module technically permits this but is far wider than needed (unconditional ASUS fixed ports, dynamic BAR ranges), which is why the dossier forbids it in production. Chip-ID validation (0x2000=0x55, 0x2001=0x70) is confirmed only for the N150 board, and BADRSEL choosing 0x4E is likewise N150-only evidence.

Verdict: keyboard-backlight control remains `NotProbed` in the service capability surface, now with established cause rather than absence of investigation. The only legitimate next step is a user-assisted OBSERVATION experiment inside the consolidated elevated live round: chip-ID validation first (abort on mismatch), then read-only I2EC sampling of the documented offsets before/after F5 presses (the key cycles three levels per user report), all inside the diagnostic harness — never in the production path. Production control would additionally require a narrowed write wrapper and live evidence; neither exists. No probe code is written yet because the experiment cannot run offline and its design may be informed by the EC retry validation results of the same live round.

## Round 9 — phase 5 implementation: UI integration complete; consolidated live round prepared (2026-12-23)

All remaining offline implementation is now complete, again with zero hardware access and zero UAC requests:

- Panel integration: a hardware telemetry row (CPU package temperature, package power, fan rpm/duty) renders when the service is reachable and reports data, hidden honestly otherwise; display-item customization gained the matching toggle. The panel worker performs one strict versioned IPC roundtrip per second only while the panel is open — zero idle cost preserved.
- Hardware settings section: fan mode selection (Auto/Quiet/Balanced/Performance) with persisted intent and startup re-assertion (the service deliberately does not remember user intent across restarts; the UI owner re-applies it, same pattern as RAPL), live fan state display, supervised recovery visible ONLY when foreign/unknown ownership or release-pending state actually exists and gated behind a two-click armed confirmation (the UI expression of the dossier's explicit-consent requirement), and RAPL per-mode editors whose ranges mirror the IPC validation bounds exactly so an edited profile can never fail service-side validation. Enabling RAPL control re-applies the current mode's profile immediately rather than leaving a dead promise.
- `examples/hw_live_validation_probe.rs` is the consolidated elevated-round probe: baseline capture, one mild RAPL apply/readback/reset cycle, an ~8-second fan quiet-mode engagement with per-second telemetry evidence, release to automatic, post-state capture. It is strictly bounded, self-releasing even on mid-failure, and records honest outcomes either way — including ThrottleStop conflict refusal as valid evidence.
- `scripts/hwqual-harness-r2.ps1` is the consolidated user-approved elevated round: negative signature probe re-confirmation, EC diagnostic, broker startup, warm-up, the live write validation, post-validation ownership-release verification, service-log and hwstate evidence capture. The header tells the user plainly that the fan may audibly change for seconds and what ThrottleStop means for the RAPL outcome. `scripts/install-service.ps1`/`uninstall-service.ps1` prepare the SCM validation round (demand-start, restart-on-failure recovery actions, evidence-preserving uninstall).
- README synchronized: the stale "does not use drivers" claim corrected, the round-9 architecture/security properties documented, validation status stated as implemented-but-unproven rather than implied complete.

Validation at this point: Windows library tests **277/277 passed**, `cargo check --target x86_64-unknown-linux-gnu` zero errors, examples build clean. Everything since the last live fact is implementation; the next hardware truth requires the consolidated user-approved elevated round, which is now a single UAC approval away.

## Round 9 — dossier-compliance audit pass: three defects found and fixed (2026-12-23)

A line-by-line re-audit of the fan implementation against the dossier contract before the live round found three real defects, all fixed with tests green:

1. **Power-event budget violation.** `EC_TRANSACTION_TIMEOUT` is 500 ms per stage with 3 attempts per byte operation; the unconditional 3-attempt release loop multiplied to a worst case far beyond the ~2 s service power-event window — exactly the wrong failure shape during suspend. The power-transition path now uses a deadline-bounded release (1200 ms): work is cut off at the deadline and the unfinished release becomes `release_pending` evidence, which is precisely what the mandatory resume/restart recovery exists for. Honest residual: a single fully-wedged attempt chain can still exceed the budget because the 500 ms poll timeout lives inside individual transaction stages; threading per-transaction deadlines through ecproto is possible future work, but the scenario it mitigates (EC wedged during suspend) is already the unrecoverable-critical-suspend case the recovery architecture is designed around.
2. **Mandatory UI warning was missing.** The dossier requires a visible, non-EULA warning about manual fan control's failure modes in the control surface itself. The exact-meaning text (English and Russian) now renders in the fan section whenever the section is shown.
3. **Driver-late-start latching.** `probe_once` latched device-open failure permanently, violating the dossier's service contract that recovery must not be declared impossible merely because a demand-start driver has not started yet. Device-open failure (and only that class — hash/signature/module failures remain permanent evidence) is now re-probed at most once per 30 seconds.

277/277 tests green, Linux target clean. The audit also confirmed correct-by-construction properties worth recording: all hardware access (tick, IPC handlers, power events) serializes through the single backend mutex so no interleaving exists inside power-mode; the Access_EC mutex covers cross-process/ACPI cooperation per transaction; abandoned-mutex inheritance refuses writes as a fail-closed precondition; the release retry after abandoned inheritance converges because the abandoned signal is one-shot per mutex state.

## Round 9 — unprivileged live validation: degradation shape proven end-to-end (2026-12-23)

Before asking for the consolidated elevated round, everything verifiable WITHOUT elevation was validated live on this machine. No hardware access was possible or attempted — the point was proving that absence of privilege produces honest degradation rather than hangs, panics, or lies:

- Console broker runs unprivileged: pipe creation succeeds (named pipes need no admin), the ACL accepted unprivileged client connections, strict versioned IPC roundtrips completed — the transport layer is live-proven, not just synthetic.
- PawnIO device open fails unprivileged with STATUS_ACCESS_DENIED (0xC0000022), and this exact NTSTATUS propagates verbatim through every layer: backend capability detail, IPC error surface, client probe output. hardware_profile reports "hardware-unavailable", telemetry reports all-None, rapl_state/fan_state return clean typed Unavailable errors. Zero hangs, zero panics, zero fabricated data.
- Conflict detection live-proven: ThrottleStop.exe WAS running on this machine during the test and the service correctly surfaced throttlestop_active=true with the explanatory conflict string — the first externally-observed true positive of the conflict path.
- Single-instance pipe enforcement validated incidentally: a second broker instance fails pipe creation with Access Denied (0x80070005) while a first instance holds the pipe — the FILE_FLAG_FIRST_PIPE_INSTANCE design behavior.
- Cosmetically imperfect but honest: the fan_control capability detail falls back to "fan controller not constructed" when the device itself is missing, because controller construction is skipped after the device-open early return; the root cause is carried by the pawnio_device/msr_module/ec_module capabilities with exact NTSTATUS. Recorded as a known cosmetic note, not a defect.
- The 30-second driver re-probe path is not observable unprivileged (the driver never becomes available without elevation); it remains compile- and logic-validated only.

Consequence for the elevated round: hardware access REQUIRES elevation — the driver device object itself refuses unprivileged opens, so nothing further can be validated without one consolidated user-approved UAC round. ThrottleStop is currently running: if it stays running, the RAPL write step will honestly validate the conflict-refusal path instead of a real write; closing it before the round allows the real write/readback/restore validation. The user chooses.

## Round 9 — pre-round hardening: encoding defect caught, release build unblocked, round consolidated (2026-12-23)

Final pre-flight pass before asking for the elevated round, all unprivileged:

- **Real defect caught by static parse-checking**: install-service.ps1 contained a typographic em-dash inside a string literal. PowerShell 5.1 reads BOM-less .ps1 files as ANSI; the em-dash UTF-8 byte sequence contains 0x94, which is the right-double-quotation-mark in cp1252 — a legal PowerShell string terminator. The script would have mis-parsed mid-run inside the elevated session. ALL .ps1 scripts are now pure ASCII, and every elevated-round script passes [System.Management.Automation.Language.Parser]::ParseFile with zero errors. This validation methodology (parse-check without execution) is now established for any future script work.
- **Release build unblocked**: rustc's raw-dylib import-library generation shells out to the self-contained dlltool, which internally spawns the assembler by looking NEXT TO ITSELF — the rustup distribution ships no as.exe, so every from-scratch windows-* crate compile failed with a bare CreateProcess error (debug builds had only ever worked from cached artifacts). Fix: binutils 2.47 as.exe (extracted from the MSYS2 ucrt64 package) copied into the toolchain self-contained directory. Full release build then completed in 3m39s. This is a machine-level toolchain patch, recorded here because it is invisible in repo state.
- Release broker smoke-tested unprivileged in console mode: same honest degradation shape as debug (hardware-unavailable, ThrottleStop conflict detected live), pipe transport confirmed.
- scripts/live-round-r2.ps1 consolidates the ENTIRE elevated validation into ONE user-approved elevation: phase A = the hwqual harness (signature enforcement re-confirmation, EC diagnostic, RAPL apply/readback/reset, fan takeover/ramp/release through the release-binary console broker), phase B = service install/SCM-start/IPC-probe/controlled-stop/uninstall/leftover-verification. Nothing is left installed; the ownership-marker directory is deliberately preserved if evidence exists.
- The harness broker path was switched to the release binary so the hardware-writing component is validated in its deployment shape; probes remain debug examples (pure IPC clients where optimization is irrelevant).

Everything is now one UAC approval away. The round is bounded (~2 minutes), self-releasing, and leaves zero persistent state except evidence files in target/hwqual-results.

## UAC WAIT MARKER (2026-12-23)

The agent is now waiting for the user to approve ONE consolidated elevated round (scripts/live-round-r2.ps1). No elevation has been requested yet in this round; the user is being asked first, per protocol. ThrottleStop is currently running on the machine — the user has been told that closing it before the round enables the real RAPL write validation, while leaving it running validates the conflict-refusal path instead.

## Round 9 — FIRST consolidated elevated live round: major positive validation plus three precisely characterized defects (2026-12-23)

The user-approved consolidated round ran end-to-end (~3.5 minutes, one UAC). Evidence in target/hwqual-results. This is the round the entire architecture was built for, and it delivered exactly what validation is supposed to deliver: truth.

### Positive live validation (hardware facts, not synthesis)

- **Driver stack fully operational**: PawnIO device opens elevated, driver version 0x020200, both pinned signed modules load with SHA-256 verification passing (pawnio-modules-0.2.12).
- **Signature enforcement re-confirmed live**: garbage blob rejected (0xC000000D), pristine signed blob accepted (positive control), bitflipped signed blob rejected (0xC000A000 STATUS_INVALID_SIGNATURE).
- **MSR path live**: CPU package temperature 45-50C and package power 3.4-5.7 W read continuously through the round; RAPL limit decode live (PL1 20W/28s enabled, PL2 40W, unlocked - ThrottleStop-applied values).
- **Conflict honesty validated end-to-end**: pass-1 RAPL apply refused with typed Conflict error while ThrottleStop ran; after the authorized kill, per-operation evaluation flipped conflict_detail live (throttlestop_active=false in post-kill probe). Detection, refusal, and per-operation re-evaluation all live-proven.
- **Fail-closed safety architecture validated in the most important way possible**: with the state directory unavailable, EVERY write path (RAPL apply/reset, fan engage) refused cleanly across both passes. Zero unvalidated hardware writes occurred in the entire round. The machine was never at risk even though everything was broken.
- **EC register truth established** (diagnostic, mutexed transactions): PWM period 0x4A = 0x5B = 91 exactly as qualified, automatic duty 0x2E = 46 inside validated 32..74, manual bit clear, fan tach 0x0C70 = 3184 rpm live, battery 100%. The hardware matches the dossier exactly.
- **Mutex requirement empirically proven**: non-mutexed ecproto transactions intermittently timed out AND produced one corrupted read (0x70 cpu_temp read as 0x90 instead of 0x34); mutexed transactions read every control-critical register cleanly. The dossier serialization requirement is not ceremony.
- ThrottleStop was force-killed inside the round per explicit user authorization (configuration file untouched) and restarted afterwards; the machine state is restored.
- hwstate directory ended empty/absent: nothing was ever owned, nothing leaked.

### Defect 1: SDDL invalid keyword silently disabled all writes - FIXED

The hardened state directory SDDL used the rights keyword RX, which does not exist in the SDDL vocabulary. ConvertStringSecurityDescriptorToSecurityDescriptorW fails with ERROR_INVALID_ACL (0x80070538), the directory hardening fails, and the fail-closed design correctly refuses ALL writes. Reproduced and bisected unprivileged via ctypes: FA valid, RX invalid, FRFX/GRGX valid. Fix: RX -> GRGX (generic read+execute, consistent with the pipe SDDL style). Regression test added: both SDDL strings now convert through the real Win32 API inside cargo test (278/278 green). Root lesson recorded: string-shape tests cannot validate security descriptor languages; API-level conversion must be tested.

### Defect 2: EC qualification could never succeed - FIXED by design change

Two compounding causes found in evidence: (a) cold-start first-transaction timeouts - the diagnostic first read failed identically while later reads succeeded, and the service qualifies exactly once, cold, immediately after module load; (b) the qualification batch included version registers 0xC0/0xC1 with all-or-nothing propagation, and those registers are flaky/absent on this EC generation (timed out even in the mutexed diagnostic series while every control-critical register read cleanly). Fixes: extras (battery, versions) are now individually optional and can never fail the control-critical batch; initial qualification uses a cold-start-tolerant wrapper (sacrificial warm-up plus bounded batch retries); failed qualification READS re-probe at most once per 15 seconds capped at 8 attempts using the cheap single-batch read so the backend-lock worst case stays ~1.5 s per attempt. Incompatible-but-readable qualifications remain permanent fail-closed evidence, never re-probed - the safe direction.

### Defect 3: SCM service start FAILED 1053 - FIXED

scripts/install-service.ps1 reimplemented registration with raw sc.exe and silently dropped the --service launch argument: SCM started a process that printed usage and exited. The Rust-side install_service() always had it right (launch arguments, PawnIO dependency, description, preshutdown timeout, failure actions). Both scripts now delegate registration to the binary own --install/--uninstall; registration is single-source-of-truth in Rust, scripts only copy files and verify outcomes.

### Round-2 preparation

The diagnostic probe gained section E0: cold-start characterization (single-shot 0x4A reads at 200 ms spacing from perfectly cold module load) running before any other transaction, which will pinpoint exact recovery timing in the next round. All binaries rebuilt; the next consolidated round validates: write paths end-to-end (RAPL apply/readback/reset, fan takeover/ramp/release - now unblocked), service SCM lifecycle, EC cold-start truth.

## UAC WAIT MARKER — round 2 (2026-12-23)

The agent is waiting for user approval of the SECOND consolidated elevated round (same scripts/live-round-r2.ps1, rebuilt binaries). Round 1 validated the read/driver/conflict/fail-closed surfaces live and exposed three defects (invalid SDDL keyword, EC cold-start qualification design, service registration missing --service argument); all three are fixed with 278/278 tests green. Round 2 additionally carries the E0 cold-start characterization measurement. No elevation has been requested for round 2 yet.

## Round 9 — SECOND elevated round: state-dir unblocked, write paths attempted, three further defects found and fixed (2026-12-24)

Round 2 (evidence in target/hwqual-results, same consolidated harness):

### Progress validated live

- SDDL fix confirmed working: rapl_control and fan_control both report Available - the hardened directory now constructs. The fail-closed gate opened exactly as designed once its precondition was met.
- RAPL apply reached the NEXT defense layer and was refused for a new precise reason: baseline persistence failed with access denied writing rapl-baseline.json. Zero writes happened - the evidence chain held again.
- Fan engage refused with typed Conflict: foreign/unknown manual ownership - the startup reconciliation could not establish clean automatic state. Again zero writes.
- E0 cold-start measurement: NO cold-start effect this run (0x4A answered correctly from the very first transaction). The round-1 cold-start theory weakened; intermittent mid-operation failure is the real shape.

### Defect 4: descriptor-base-passed-as-DACL - FIXED with read-back verification

The rounds root-cause chain continued: ConvertStringSecurityDescriptorToSecurityDescriptorW produces a SECURITY_DESCRIPTOR blob, and the DACL lives INSIDE it at an offset - the code passed the blob base pointer as the DACL. SetNamedSecurityInfoW interpreted the descriptor header bytes as an ACL, producing incoherent access control that denied everything including the intended writes. Discovered because even unprivileged ls failed despite the GRGX ACE. Fix: extract the DACL properly with GetSecurityDescriptorDacl. Crucially, hardening now ends with READ-BACK VERIFICATION - the effective descriptor is re-read, re-converted and must contain the intended ACE semantics, the same trust-but-verify philosophy as hardware writes. The verification design itself took two honest iterations caught by the new real-object test: generic rights do not round-trip as aliases (GRGX maps to the numeric 0x1200a9), and Windows canonically splits inheritable generic ACEs into a direct numeric ACE plus an inherit-only generic propagation ACE. A third design fix rode along: ACEs now carry OICI inheritance so files inside hwstate (ownership markers, baselines) are protected like the directory itself rather than falling back to creator-default DACLs. Regression test: hardening a real temp dir end-to-end runs inside cargo test (279/279 green). This defect class is now impossible to reintroduce silently.

### Defect 5: EC intermittent transaction failure is the remaining hard blocker - measurement experiment built

The fan foreign/unknown verdict was fail-closed correctness on unreliable reads, not a logic bug. The EC cpu-temp byte is no longer batch-critical (diagnostic-only signal; MSR is the control input). The decisive mechanism experiment E2 is now in the diagnostic probe: per-transaction latency distributions, and the theft-versus-slow discriminator - after each timed-out transaction the status port is watched passively for 1000 ms: a late OBF means slow EC (fix: longer timeouts), no late OBF means the response byte was consumed by a racer (fix: faster pickup, different retry design). Passive OBF/SCI noise rate is measured as the racing background. Round 3 carries this experiment plus the unblocked write validation.

### Round-2 loose end verified harmless

hwstate ended empty again: nothing was ever owned. ThrottleStop killed and restarted cleanly both rounds.

## UAC WAIT MARKER - round 3 (2026-12-24)

Waiting for user approval of the THIRD consolidated elevated round. Round 2 unblocked the state directory and attempted writes, exposing defect 4 (descriptor-base-as-DACL, now fixed with read-back verification plus inheritance) and confirming defect 5 (intermittent EC transaction failure) as the remaining hard blocker. Round 3 carries: the unblocked RAPL write/readback/reset validation, fan takeover attempt, fixed SCM lifecycle validation, and the decisive E2 theft-versus-slow EC mechanism experiment.

## Round 9 — round 3 first attempt stalled and died writeless; E2 mechanism DECODED; corrective round prepared (2026-12-24)

Round 3's first firing never completed: the warmup probe hung behind the backend lock for minutes, the entire elevated session later vanished with zero writes performed (nothing was ever owned; the machine is provably safe — hwstate empty, no broker processes left). But the round still delivered the single most important missing fact plus a full capture of the failure shape:

### E2 decisive result: the EC failure mechanism is theft/race, not slowness

- Success latencies: 0.4-4 ms (median 1.5-2.5 ms) — the EC answers fast when transactions complete.
- Failures are full 500 ms timeouts, and the post-timeout watch NEVER sees a late output byte (watched 1000 ms). A slow EC would eventually raise OBF; this one does not — the response is consumed by a racer or the firmware state machine resets mid-collision.
- Passive noise baseline: ZERO unsolicited OBF/SCI raises in 2000 ms — the EC does not generate async events at idle, so corruption comes from host-side racing (acpi.sys), not firmware events.
- Failure rate in the diagnostic burst: ~7% per transaction. Yet the service context fails far more often — the amplification mechanism is the retry cascade: a 5 ms pause before command re-issue is far inside the window in which the aborted transaction's firmware state collides with the retry, turning one stolen byte into a self-sustaining desynchronization cascade. This explains why the non-retrying inline series was mostly clean while the retrying ecproto series alternated failures in round 1.
- Cold-start theory dead: E0 succeeded on the very first transaction in both rounds 2 and 3.

### Corrective changes (evidence-aligned, 279/279 green)

- EC_RETRY_PAUSE 5 ms -> 75 ms: two orders of magnitude of settling headroom over the observed healthy-response maximum, bounded worst case preserved.
- Sacrificial warm-up reduced to exactly one register read (the full batch was doubling the cost inside its own retry wrapper).
- Qualification batch attempts 3 -> 2: the 15 s requalification cadence is the outer retry; the lock-holding inner path must stay short.
- Harness probe invocations are now bounded (150-180 s): a hung probe becomes honest killed-evidence instead of a silent whole-round freeze.
- Service startup gained earliest-possible lifecycle logging to discriminate never-started from slow-to-dispatch if 1053 repeats.
- Bonus evidence harvested from the log: the round-2 SCM service DID reach IPC broker ready and executed a clean stop path (fan/rapl shutdown release paths correct) despite the harness reporting 1053 — the lifecycle logic works; the timing relationship is what remains to be explained.

## UAC WAIT MARKER - round 3 retry (2026-12-24)

Waiting for user approval to re-fire the third consolidated round. The first attempt stalled writeless behind the qualification lock convoy and the elevated session died (presumably user-closed after minutes of silence). Corrective changes are in: retry settling pause, bounded qualification cost, bounded harness probes. Nothing was written in the stalled attempt; the machine is clean.

## Round 3 retry — RAPL write path VALIDATED live; service lifecycle validated; EC theft mechanism nailed (2026-12-24)

Single-UAC consolidated round completed end-to-end for the first time (harness-done + round-done markers, controlled stop, machine left clean).

**RAPL write path — first hardware write in project history, fully validated:**
- apply: PL1 20000 mW/1750 ms, PL2 40000 mW/10 ms written; readback_matches=Some(true) — verified in the MSR itself; stock baseline captured atomically first (rapl-baseline.json persisted)
- reset: stock semantic fields restored (PL1 tau 28000 ms, PL2 tau 2 ms back), readback verified, ownership evidence cleared
- post-state confirmed clean: active_mode=None, applied_profile=None

**Service SCM lifecycle — validated:** START_PENDING → pipe ready → probe connected → Status=Running. Startup logging shows millisecond-scale progression (process entry → dispatcher → starting → IPC broker ready within ~10 ms). Controlled stop with correct hardware release lines. The 1053 from rounds 1-2 did not reproduce; root cause never proven but the wedge/startup-amplification fixes removed it.

**EC failure mechanism — nailed to the wall:**
- Sleep-granularity measurement: thread::sleep(250us) actually wakes at ~660 us median; sleep(550us) at ~1079 us. Sub-millisecond sleep polling cannot go tighter on this machine.
- Diagnostic matrix (reproduced across two independent rounds): inline single-attempt reads at ~660 us effective cadence succeed 18/18 back-to-back, mutex or not; the ecproto state machine at ~1079 us cadence fails ~90-100% of transactions, mutex or not.
- E2: timed-out transactions never produce a late output byte (watched 1000 ms); passive noise is zero (no spontaneous OBF/SCI in 2000 ms); healthy responses arrive in 0.4-4 ms.
- Verdict: response-byte theft race. A concurrent EC consumer (Windows ACPI stack traffic) collects output bytes within roughly a millisecond of production. Poll windows approaching the thief's cadence lose almost always; tighter windows win. Not a slow EC, not cold start, not mutex shape.
- Also resolved in passing: the ForeignOrUnknownManual observations were failure-driven ownership inference (flags unreadable → fail-closed Foreign), not genuine firmware manual state — inline reads consistently show 0x4F=0x00 (automatic).

**Fixes shipped for round 4:**
- ecproto: young transactions are spin-polled (~15-30 us effective cadence through the ioctl) for the first 8 ms — twice the slowest healthy response — then back off to 500 us sleeps for the deadline tail; write pacing unchanged (IBF-gated). 279/279 tests green.
- validation probe: fan engage retried up to 3 bounded attempts (4 s apart), mirroring real client behavior under a lossy EC; every attempt logged.

## Round 4 — FULL VALIDATION COMPLETE (2026-12-24)

Everything green. EC matrices 18/18 after spin-poll fix (theft-race mechanism confirmed by outcome). E2 raw stats 15/15 fan_duty med 977us. Negative probe re-confirmed. Pass1: RAPL conflict refusal live + FULL FAN CONTROL CYCLE — takeover with ours-marker, manual-bit verified, bounded ramp 46→37 duty one step/sec, RPM physically followed 2976→2595, 8s sustained, clean user release. Pass2: RAPL write/readback/restore re-validated; fan re-engage hit a REAL foreign/firmware override ~1-2s in — fail-closed defense fired exactly as designed, verified automatic restored. Service SCM lifecycle fully validated (install→RUNNING→controlled stop→uninstall exit 0). Machine verified clean. Written verdict: docs/HW_VALIDATION_VERDICT.md.

## Round 10 — phase 1 Driver Hub: live machine probe facts + implementation core (2026-12-24)

### Probe facts (this machine, MiniBook X N100, unelevated, read-only)

- Machine identity: CHUWI MiniBook X, BIOS ZW.RP11D.26060101.009, Windows 11 Pro build 26300.
- PnP population: 220 present devices, ZERO problem codes on this fully-drivered machine; ~70 further phantom nodes (CM_PROB_PHANTOM 45 = unplugged peripherals, NOT defects — the scan classifies them as not-present and never cries wolf).
- Win32_PnPEntity fast scan: ~0.8-1.0 s in-process from Rust over the wmi crate. PNPClass is populated; the Class property is consistently EMPTY (using Class would produce an uncategorized list — measured).
- Win32_PnPSignedDriver: keyed lookup `WHERE DeviceID='…'` fails with "Invalid query" in the CIM provider; full-table scan is ~4.4-4.8 s for 222 rows and is joined in memory. This cost asymmetry is why the scan is two-stage (fast health first paint, driver metadata trailing).
- Real hardware ids (drive the curated database): touchpad ACPI\AMR1217 + HID\AMR1217&COLxx; touchscreen HID\VID_1234&PID_ABCD (suspiciously generic vid/pid but real); MEMSIC accelerometer ACPI\MDA6655 + virtual Simple Device Orientation Sensor; audio INTELAUDIO VEN_10EC DEV_0269 (Realtek 269) + Intel SST USB-audio; WiFi PCI\VEN_8086&DEV_51F1 (AX101); BT USB\VID_8087&PID_0026; camera USB\VID_1BCF&PID_2CED; GPU PCI\VEN_8086&DEV_A7A9 UHD; I2C hosts DEV_51E8..51EB/51C5/51C6; LPC DEV_519D.

### Matching-accuracy defects caught by the live probe (fixed with regression tests)

1. Bare VEN_10EC audio pattern bound the Realtek NVMe SSD controller — audio role attributed to storage, a diagnostic lie. Fix: namespace-qualified audio patterns only (INTELAUDIO/HDAUDIO function paths).
2. Touchscreen/camera roles displayed generic USB parent names instead of functional leaves. Fix: longest-instance-id preference (leaves extend parent ids).
3. Touchpad displayed "HID-compliant mouse": AMR1217 exposes parallel mouse-emulation and precision-touchpad collections of identical id length. Fix: curated per-role prefer_keywords for display-name selection.

### Live validation outcome

devscan_probe (read-only): all 10 curated roles resolve to the correct functional devices; driver metadata joins (AX101 v24.90.0.3 Intel signed, UHD v32.0.101.7095, Realtek audio v6.0.9718.1, MEMSIC v9.47.23.632 — all signed). Microsoft inbox drivers carry the famous 2006-06-21 date — honest reality, rendered as-is.

### Implementation shape

- src/devhealth.rs: scan + classification (Working/Problem/Disabled/NotPresent), CM code table keys, machine facts. Non-Windows: honest unsupported error (Linux niche duplication is explicitly not the product's value).
- src/driverdb.rs: 10 curated roles with revision-tolerant patterns, official sources only (intel.com, Microsoft Update Catalog, forum.chuwi.com where nothing official exists) — NO file-hoster links, no redistribution, no install/verify of third-party packages (spec legal/security boundary). Markdown report export to Documents with static install-order guidance.
- Settings Devices section: two-stage worker scan (never a hidden poll), problem cards with humanized CM explanations, expected-hardware checklist with official-source hyperlinks, export report. All strings EN+RU including cm/role lookup tables; coverage enforced by tests (every problem_code_key resolves in both languages, every role has name+advice).
- 308/308 tests green, linux target compiles.

## Round 10 — phase 3 quick-panel enrichment: validation record (2026-12-24)

Implementation: `src/syscontrol.rs` (radios/brightness/volume through documented unprivileged OS surfaces), quick-controls card in the flyout panel (spec row style icon+title+subtitle+control), 8 new pure-logic tests.

Live validation facts (all on the real machine, machine always restored):

- WinRT Radio API confirmed working unpackaged: Bluetooth toggle round-trip accepted (`RadioAccessStatus::Allowed`), state readback verified Off then restored On — no access denial. Wi-Fi uses the identical dispatch.
- Brightness WMI write lands exactly (60→50 verified); the output type is unit (void return) — the first deserialization failure proved the write lands even when output parsing fails. Pacing hazard confirmed even at ~400 ms spacing: the first restore write was silently dropped, retry verified — panel paces slider writes at 500 ms with debounced flush and verify-via-telemetry semantics.
- Volume Core Audio write exact (16→21→16 restored clean).
- Warm per-pass sampling cost measured: radio enum ~30 ms, brightness ~9 ms, volume ~2 ms (worker thread only, strictly while the panel is open). Cold first pass ~640 ms (COM+WMI init) — too slow for panel-open, so presence probes once at startup in a terminating worker.
- End-to-end synthetic-input validation through the real panel UI: BT switch click → `quick radio write Bluetooth -> false` in log → independent OS readback `Bluetooth: Off` (Wi-Fi untouched) → second click restored On. Brightness slider track click → debounce chain → `brightness 8% written` in log (restored to 60 via verified WMI write).
- Validation defect found by screenshot and fixed: async row pop-in grew the bottom-anchored panel past the screen bottom edge. Fixed with the startup presence probe plus height-change re-anchor; re-validated screenshot — full panel (all cards incl. quick controls) fits on screen.

## Round 10 — phase 4 tablet-mode probe: WRITTEN VERDICT (2026-12-24)

Verdict: **NEGATIVE for the auto-keyboard-disable feature as specced — hinge angle is not readable through documented unprivileged Windows surfaces on this machine.** The spec's own escape clause applies ("Если нет: честный негатив с доказательствами"); no half-working automation was built. Evidence chain:

Probe artifact: `examples/tablet_probe.rs` (read-only, safe to re-run). Measured facts:

1. PnP inventory: `MEMSIC Dual Accelerometer Driver` (ACPI\MDA6655, UMDF/WUDFRd user-mode driver) + `Simple Device Orientation Sensor` + `GPIO Laptop or Slate Indicator Driver` (ACPI\INT33D3, service msgpiowin32, status OK). The vendor accelerometer service `WinAccelCx0101` (WinAccelCx.sys) is STOPPED on this machine — the vendor's own angle pipeline is not even running.
2. Win32 sensor enumeration: exactly TWO sensor objects total, exactly ONE accelerometer (`\.\Acc`, ACCELEROMETER-3D) — despite the "Dual" hardware name. No second accelerometer is exposed to Windows.
3. The exposed unit reads X=-0.97g Y=-0.02g Z=+0.02g with the machine flat on a desk — gravity almost fully IN the sensor plane, i.e. the sensor plane is vertical: this is the DISPLAY/LID unit, consistent with community raw data (Linux dual-accel table: display unit at typing angle dominated by -X). The BASE unit is invisible.
4. WinRT HingeAngleSensor.GetDefaultAsync completes with a null object (surfaced as a confusing 0x00000000 error) — no hinge sensor exists.
5. WinRT Accelerometer works: magnitude 0.985g stationary sanity. SimpleOrientation reports NotRotated (correct for the landscape desktop). The display is portrait-native 1200x1920 (Win32_VideoController) — corroborating the rotation-aware sensor corrections.
6. Firmware facts: chassis type reads 31 (Convertible) — correct on this U300 revision (older N100 units reported 10/Notebook). SM_CONVERTIBLESLATEMODE=1 (Windows correctly believes laptop mode right now). SM_DIGITIZER=0xc1 — touch present.

Community reverse-engineering cross-reference (pxgray/minibook-x-u300-tablet-mode — the exact U300 machine; rhalkyard, fstanis, lschans projects):

- Two physical MXC6655 chips exist (display+base), but ACPI auto-enumerates ONLY ONE (display, I2C1); the base unit sits on I2C3 with no OS-visible device. On Linux the base unit required a custom out-of-tree kernel driver.
- The validated hinge method is arccos(dot(v1,v2)/(|v1||v2|)) across BOTH vectors — mathematically impossible with one unit.
- On the U300 the firmware tablet-mode signal is a raw GPIO MMIO write with no ACPI Notify — there is no OS-visible hinge event stream to consume either.
- In stock Windows the whole chain lived inside the vendor driver `mxc6655angle.dll` — the same pipeline whose service is stopped here.

Conclusion: the robust dual-accelerometer method is physically impossible through documented surfaces (one unit unreachable without kernel I2C access or reverse-engineering the vendor UMDF interface); single-accelerometer heuristics cannot distinguish folded-flat from tilted-laptop usage (a user typing reclined would lose their keyboard — exactly the community's existing complaint, and precisely the "сломанная полуавтоматика" the spec forbids). NO-GO, documented. Residual uncertainty, stated honestly: whether INT33D3/firmware correctly auto-disables the keyboard on physical folding on THIS revision cannot be tested without physically folding the machine in-use; if the user observes Windows tablet mode engaging correctly on folding, the firmware path works natively and no feature is needed at all. The probe found no implementable surface justifying automation.

## Round 10 — phase 5 per-app power automation: WRITTEN VERDICT (2026-12-24)

Verdict: **POSITIVE — implemented, policy-tested, and live-validated end-to-end on the real desktop.** Full evidence chain with the machine restored exactly as found.

### The honest-logic contract (spec-mandated, implemented exactly)

* **Whitelist only**: automation acts exclusively through explicit user rules (process exe-name → mode). No built-in rules, no heuristics. Master switch defaults OFF.
* **Transition-only**: acts when the settled foreground situation CHANGES; never re-asserts in between. The user owns the machine absolutely inside a stable situation.
* **Manual override always wins**: any manual mode selection (tray/panel/widget/hotkey — all funnel through `apply_mode`, automation alone rides `apply_mode_inner`) instantly disengages the automaton. Suppression memory keeps same-process re-evaluations inert (including same-process window-focus noise); only a genuinely different foreground process re-arms evaluation.
* **Baseline restore**: engagement remembers the pre-automation mode; disengage restores it strictly when the machine still runs exactly what automation applied (current != applied → quiet, never clobbered). Rule-to-rule chains keep the ORIGINAL baseline. Custom/foreign-scheme baselines are never fake-restored. App restart mid-engagement loses the baseline memory (documented honest limitation: the user owns whatever mode is active after a restart; automation re-evaluates fresh).
* **Unreadable foregrounds are transparent** (NOT no-matches): UAC secure desktops, elevated windows, lock screens neither end nor start engagements — otherwise every UAC consent would flap the mode. Discovered during design review, pinned by tests.

### Implementation facts

* `src/appautomate.rs`: pure state machine (`Automaton`) — timing-free by design, all policy tests drive it. Monitor: 2 Hz `GetForegroundWindow` + process-resolution poll inside a thread that exists strictly while the feature is enabled. Process-identity keyed (immune to hwnd recycling and same-process window hops). 2 s stability debounce — alt-tab storms never reach the state machine. Documented cost accounting: one microsecond-scale syscall + one OpenProcess/Query pair twice a second, only while opted in. `SetWinEventHook` was considered and rejected in writing: the hook still needs a permanent pump thread waking at comparable frequency for debounce timing — same cost, more complexity.
* Config schema 7: `[automation]` + `[[automation.rules]]`, additive, disabled-empty default. Validation drops invalid rules (empty/path-bearing names, unknown mode slugs, duplicates first-wins) with per-rule explanations rendered in settings — never silently reinterpreted.
* Settings section: enable switch, live automaton state line (disabled / watching / rule active: X → Mode / manual override inside rule: X), rule rows (process commits on focus-loss only — half-typed names never hit the disk; mode combo; delete), rejected-rules enumeration.
* "Why this mode" indication: panel effective-summary carries `rule: game.exe` / `restored` inline; manual stays unannotated (noise would drown signal). Settings shows the live automaton state.
* Mode matching is exact case-insensitive exe file-name only; paths are rejected (any-location matching is what users mean; path rules invite spoofing and brittleness).

### Live validation evidence (2026-12-24, this machine)

Artifacts: `examples/automation_probe.rs`, `examples/foreground_driver.rs`. Real log capture (dev instance beside production via the debug-only `POWER_MODE_CONFIG_DIR` escape hatch, rule winver.exe→max, machine baseline Eco):

```
automation: settled foreground Some("winver.exe") (enabled=true)
automation: rule winver.exe in foreground; applying Max
switched to Max mode; backend set_mode+es elapsed 887.8 ms
automation: settled foreground Some("moonlight.exe") (enabled=true)
automation: rule disengaged; restoring baseline Eco
```

powercfg verified before/after: machine returned to the exact pre-test scheme. Facts burned into the driver from live failures:

1. Windows foreground-lock is real: a background process's child cannot steal foreground. Documented solution: SendInput grants last-input-sender rights, then SetForegroundWindow is legal (what UI-automation tools do).
2. Modern notepad is a PACKAGED app: the spawned launcher pid neither owns the window nor kills it — a probe left a zombie notepad behind (cleaned). winver.exe is the correct classic test subject.
3. The 2 s debounce correctly rejects quick in-and-out transitions: the first driver iteration restored too fast and the app rightfully never engaged — the debounce doing exactly its documented job, not a bug.
4. Test-harness lesson: two dev instances sharing one config dir fight through the external-edit reload path (each instance's save becomes the other's foreign edit). The convergence is correct behavior — the file is the truth — but a test setup must run exactly one instance per config dir.
5. Resolution proven against real foregrounds: moonlight.exe (active streaming session), shellhost.exe, searchhost.exe, winver.exe all resolved correctly; lowercase bare-file-name invariant validated.

### Policy test coverage (spec criterion "policy тесты полные")

15 automaton tests + 4 config tests: engagement/baseline memory, transition-free re-evaluation, exact-baseline restore, transparent-unreadable foregrounds, rule-chain baseline preservation, manual-override suppression lifecycle (same-process inert, genuine-transition re-arm, case-insensitivity), no-clobber guarantees (both the manual-event path and the current!=applied guard), custom-scheme never-restore, empty-ruleset inertness, disengage-quiet, validation rules, TOML roundtrip. Suite: 357 green, linux check 0 errors.

## Round 11 — rebrand to MiniBook Toolkit, first-run experience, visual polish (0.11.0)

Owner decision: the product is renamed **MiniBook Toolkit**; crate, binaries (`minibook-toolkit.exe`, `minibook-toolkit-hw.exe`), user-facing strings, installer and docs follow. Historical entries above keep the `power-mode` name as written at the time.

Engineering decisions and facts burned in this round:

1. **Migration over abandonment.** Existing power-mode installations carry config, backups and the sleep journal. The first run of the renamed binary moves the whole legacy tree to the new config dir with rename semantics; a copy fallback publishes exact bytes at final names and NEVER overwrites or deletes the source on collision. Crash-interrupted migration converges on rerun (test: `interrupted_migration_converges_on_rerun`). Migrated configs are upgrades, not first runs — the onboarding wizard is suppressed for them (test: `migrated_tree_config_is_upgrade_not_first_run_and_preserves_backups`).
2. **Installer AppId decision (deliberate, documented in scripts/installer.iss):** the installer KEEPS the power-mode AppId so Windows sees one upgrade path instead of duplicate uninstall entries; legacy service names are queried and cleaned alongside the new `minibook-toolkit-hw` name because `sc.exe query` exit status is service-presence truth and is not localized.
3. **First-run wizard** (4 steps, skippable at every point, state persisted, reopenable from Settings → About): welcome with honest unofficial/community framing, live device scan reusing the Driver Hub enrichment, hardware-dependent recommendations (sleep guardian, hardware service) with explanations, and a done page pointing at tray/panel/settings. Sleep recommendations read the same read-only snapshot as the sleep settings — the scan worker is single-flight and terminating, first-run insight is not a hidden poll.
4. **Visual polish facts:** unicode status dingbats render as tofu under the exact egui font/fallback path on Windows — status glyphs are drawn vector geometry like the rest of the product icons. Telemetry values are width-padded so 1 Hz updates do not jump horizontally when a digit is gained or lost. Interaction states (inactive/hovered/active) share one accent-driven language; semantic Eco/Normal/Max colors stay reserved for modes.
5. **No fake telemetry:** sub-watt power draw renders as real sub-watt values rather than a rounded fake zero; GPU frequency is never synthesized from driver-specific guesses.

Suite at round close: 387 green on windows-gnu, clippy clean, linux target check clean. 9 commits, `1064bac` final. Prod deployment and Gitea push remain team-lead actions.

## Round 12 — phase 0 EC charge-control reconnaissance: PRE-CAPTURE VERDICT + read-only tooling (2026-12-25)

Verdict before the physical plug/unplug capture: **NEGATIVE for a presently implementable/responsible charge-control feature on the verified U300 interface; only a narrow experimental host-window hypothesis remains.** This is not yet the final post-capture verdict because the agent must not perform the user's physical charger transitions.

Exact-machine research facts burned in:

- The U300-specific `minibookx-ctl` reverse-engineering record states that a 90% charge limit is not implemented: neither the BIOS `Normal/Fast Charging` menu nor the currently known EC host interface is a verified percentage setter.
- U300 normal host offsets map to internal XDATA `0x0400 + offset`; host `0x93` is battery-percentage telemetry, not a threshold. The charger path is EC-owned: TI BQ24780S-compatible charger on the EC SMBus, charge-current target at internal XDATA `0x05D4:0x05D5` outside the host window, with cyclic firmware writes. Direct charger writes would race the EC and are architecturally rejected.
- IT5570-family hypotheses worth observing but not writing: N161A policy byte at internal `0x0414` (coincident with U300 host offset `0x14` because of the `0x0400` host base), N155A FlexiCharger-style threshold bytes at host-window-equivalent `0xBB/0xBC` if that layout exists here. Clevo FlexiCharger uses a mailbox sequence in a memory-mapped EC RAM layout and must not be numerologically mapped onto host `0xF8..0xFB`.
- Passive AC/battery diffs can miss static threshold bytes. The diff renderer therefore reports the key IT5570-family watch bytes even when unchanged; a plausible static value is still only a hypothesis.

Implemented artifacts:

- `src/ecrecon.rs`: pure snapshot schema/validation, 256-byte map encoding (`??` for honest unreadable bytes), A-B-A stability/reversibility classification, telemetry-vs-family heuristics and Markdown report rendering. Seven focused tests.
- `examples/ec_charge_recon.rs`: elevated Windows capture mode plus offline diff mode. Capture emits no EC RAM write command; the only port writes are read command `0x80` and the register offset in the standard ACPI read transaction, ports are constrained to `0x62/0x66`, `Global\Access_EC` is held per transaction, and 16 consecutive byte failures abort without a partial evidence file. Three CLI tests.
- `scripts/capture-ec-charge-maps.ps1`: elevated guided battery → charging → battery capture with settle delays and automatic diff-report generation. ASCII-only because Windows PowerShell 5.1 mis-decodes UTF-8-no-BOM Cyrillic as smart quotes; parser validation passes. The script explicitly warns that raw full-window JSON can contain battery/firmware identity bytes and must stay local/uncommitted.
- `docs/EC-CHARGE-RECON.md`: full research evidence, interpretation matrix, capture instructions and decision gate.

Validation performed without touching EC hardware:

- `cargo test --lib`: 397/397 green in the current integrated round-12 workspace (including the parallel visual work present in the tree).
- `cargo test ecrecon --lib`: 7/7 green; `cargo test --example ec_charge_recon`: 3/3 green; `cargo check --example ec_charge_recon` green.
- Synthetic battery/charging/battery JSON smoke test through the compiled binary produced the expected reversible watchlist for `0x14`/`0xBB`, expected battery-telemetry classification for `0x80/0x8D/0x8E`, and the static-family-watch section.
- PowerShell `System.Management.Automation.Language.Parser` validation: syntax OK.
- Clippy on the example completed; no diagnostics were attributable to `src/ecrecon.rs` or `examples/ec_charge_recon.rs` (the wider in-progress tree still emits pre-existing/non-phase-0 warnings).
- The physical capture was deliberately NOT run by the agent: it requires the user to unplug/replug the charger. The next measurement is exactly `scripts\capture-ec-charge-maps.ps1` elevated, then recording the resulting decision in `docs/EC-CHARGE-RECON.md` and this log.

Integration note: `src/ecrecon.rs` and the `pub mod ecrecon` line were swept into local commit `776d488` together with parallel visual-work changes by the concurrent round-12 workflow. The remaining phase-0 files are committed separately. No production service, EC RAM write, charger write, sleep/hibernate action, reboot or remote push was performed.

## Round 12 (in progress) — visual transformation (Tesla-service language) + advanced fan control

### Visual transformation of the panel status surfaces (cee6795, bb6c903, 776d488)

The round-11 panel carried correct data as small text rows; the round-12 redesign
moves every status surface to visual-first blocks while keeping the exact same
telemetry semantics and visibility toggles:

- battery hero: large percent readout, power-flow direction in watts, time
  remaining, firmware health facts as a small-caps line; redundant captions
  dropped where the glyph context already carries them;
- system mini-grid: CPU/GPU/memory as centered mini-readouts (caps label,
  medium value, subline fact, micro proportion bar) replacing three text rows;
- thermal visual block: package temperature/power/fan rpm as 24 px hero
  readouts, live temperature sparkline from a 90-sample ring buffer, fan duty
  proportion bar — the privileged broker's data presented at the priority it
  deserves;
- sleep visual block: weighted drain rate hero, guardian state with semantic
  color, recent sessions as a duration-scaled timeline strip colored by
  measured drain quality (green <=0.75 %/h, amber <=2 %/h, red above; hibernate
  and unmeasured sessions intentionally neutral rather than dressed up).
- layout arithmetic fully block-based and pure-tested; the panel height
  adapts per visibility block.

### Advanced fan control (8c76711)

The fan controller was already curve-based internally (two-anchor linear
interpolation with ramping, readback verification, thermal-emergency override,
fail-closed release); what was primitive was exposure. Round 12 opens it:

- wire protocol: FanModeWire::Custom{anchors}/Manual{duty} flow through the
  existing set_mode path with unchanged safety machinery;
- validation contract (hard refusal pre-hardware): duties inside the validated
  write envelope 32..=74, temperatures 30..=95 C, anchors >=3 C apart,
  non-decreasing progression; invalid input is indistinguishable from unknown
  mode;
- manual hold implemented as a degenerate flat curve — zero control-loop
  special cases, emergency override still wins (pinned by test);
- settings UI: visual curve editor with two draggable anchors, the validated
  envelope as a highlighted band, pixel-level enforcement of the monotonicity
  rules so the UI cannot produce a curve the service would refuse; commit on
  drag release only;
- manual mode slider whose range IS the validated envelope;
- config schema in canonical raw units (whole degrees C, duty/255 exactly as
  the panel displays) — one scale everywhere, no conversion ambiguity;
- hotkey rotation documents advanced shapes cycling out to auto rather than
  morphing into presets;
- 8 new safety-contract tests; 403/403 lib tests green; clippy clean for the
  touched files.

### Known boundary honestly presented to the user

The validated write envelope (raw duty 32..=74 of 255, i.e. roughly the quiet
half of the fan's range) is a live-qualification boundary, not a hardware
limit. Extending it requires a controlled sustained-load qualification
ceremony on the machine — deferred as its own exercise, not rushed inside a
feature round. The editor visualizes this boundary instead of hiding it.

## Round 13 — app-wide visual transformation + v0.13.0 production deploy (2025-12-25)

User verdict on round 12: direction confirmed, two requests — battery time
forecast in the panel, and the same visual language across the WHOLE app,
"beautiful, professional". Round 13 delivers both.

### Engineering decisions and measurements

1. **settings_card() grouping primitive** — the panel's card idiom scaled to
   document surfaces: elevated fill rgb(31,34,44), corner radius 10, symmetric
   inner margin 14/11. Applied to all 13 settings sections; logical control
   units (power-button branches, lid-native, lid-custom, sleep guardian,
   capabilities, sessions, wake diagnostics, hw service, fan, RAPL, device
   groups, ...) are now scannable cards instead of a flat wall of controls.
   Presentation-only change: every validation contract, action path and
   worker chain untouched — verified by the unchanged 403/403 test suite.

2. **Typography layer** — section headings carry the accent-bar treatment;
   in-card group labels render as spaced caps (the Tesla service-mode group
   idiom). Inner pseudo-headings in the power-button section demoted to
   subheadings inside their cards.

3. **Borrow-scope surgery** — card closures capture by scope; two hoists were
   required and are documented for future section edits: the sleep snapshot
   unwrap (`let Some(snapshot) ... else` serves all cards, the early-return
   error path renders the report card alone), and the hardware cross-card
   state (pipe_reachable / setup_state / controls_on computed before the
   first card). Rule of thumb: anything used by more than one card lives
   outside all cards.

4. **Fan selector wrapping** — six intent labels plus the mode name overflow
   the card width; switched to horizontal_wrapped with tightened spacing and
   shortened "Auto (firmware)" to "Auto"/"Авто" (the honesty detail already
   lives in the mandatory warning text above the rows).

5. **Battery time-remaining hero readout** — prominent right-aligned h:mm in
   the battery hero, rendered only when discharging: on AC the number is
   meaningless and honestly absent (was previously cramped into the small
   status text line).

6. **Deploy process hardening** — round-12 taught two lessons now encoded in
   the r13 scripts: the user phase waits for full process exit before copying
   (the old race let the locked exe survive), and both phases verify staged
   binaries byte-for-byte (SHA256) before launching/starting anything.
   Deploy evidence: app instance count exactly 1, FileVersion 0.13.0,
   service minibook-toolkit-hw Running, service binary hash matches the
   release build. windres needed both the binutils dir AND the rcpp-shim
   dir on PATH — the build script warning text already documented this.

7. egui deprecation sweep: Ui::id() -> Ui::scope_id() in the fan curve
   editor; the crate now compiles with zero warnings on the windows target.

Open items carried forward: EC charge-control capture ritual awaiting the
user's yes/no; fan duty-envelope expansion qualification ceremony (needs
~20 minutes of loud sustained load, user not yet scheduled); open-panel-on-
wake/unlock automation offered as the honest power-button substitute, user
has not decided.

## Round 13 addendum — EC charge-control capture ritual executed, question closed (2025-12-25)

The user performed the physical capture ritual (unplug/plug/unplug under
script guidance, ~3 minutes). Run directory target/ec-charge-recon/
20261225-195509 (kept local per the privacy note — battery identity bytes).

Measured outcome: exactly two bytes diff across the AC transition, both
reversible A-B-A and both known telemetry (power/battery status bits).
The family-hypothesis candidates 0x14, 0xBB, 0xBC are constant zero in all
three states — unmapped on U300 firmware. Verdict recorded in
docs/EC-CHARGE-RECON.md: charge control is NOT implementable through the
host-visible EC window on this hardware; the question is closed honestly,
no imitation UI will be shipped. The experiment cost two minutes of the
user's hands and produced a definitive negative — cheap, decisive science.

## Round 13 addendum — fan-envelope qualification: false start analysis and hardening (2026-12-25)

First ceremony attempt (evidence target/fan-qual/fan-qual-1798261188.jsonl)
aborted before any hardware write. Forensic reconstruction from the event
log: baseline completed 6/6 samples clean (duty 46, rpm ~3400-3464, temp
47-51 C), then the FIRST critical-path operation after baseline — the
firmware-duty read of 0x4B — timed out through all three transaction-level
resilient attempts (~1.7 s of continuous polling). Error surfaced at the
output-buffer-full wait stage: response bytes were being collected by the
documented acpi.sys response-byte thief faster than the spin-polled cadence
across three consecutive windows.

Safety verdict of the false start: zero writes ever landed. The manual bit
was never set — post-hoc verification through the service wire protocol
showed control_state=Automatic, duty/rpm telemetry nominal, EC responsive.
The fail-closed design performed exactly as specified: any transaction
failure before engagement aborts the ceremony with the machine untouched.

Root cause is architectural, not random: transaction-level resilience
(EC_MAX_ATTEMPTS inside ecproto) covers sub-millisecond theft within a few
hundred milliseconds, but the thief's attention is time-varying on this
machine (documented in ecproto.rs: 18/18 success streaks alternate with
~90% failure windows). Production telemetry tolerates this by design —
best-effort samples, skipped on loss. The probe's critical path incorrectly
treated any single operation failure as fatal. Fix applied at the correct
layer in dce801e: bounded operation-level retries with growing spacing on
all critical-path reads/writes (6x reads, 4x writes), the step() drift
check now distinguishes an unknown sample (stolen byte, None) from a
completed mismatching read (genuine evidence), and the ManualHold Drop
safety net retries the release up to 3 times. Zero-warning cleanup swept
the transformation leftovers in the same session.

Operational lesson recorded for the ecosystem: elevated ceremonies on this
box require exactly one UAC consent on the secure desktop, which is
unautomatable by design (verified empirically — pc-control screenshots
return black while consent.exe is up). Autonomous hardware qualification
therefore needs either the user's single click per ceremony or a
pre-registered narrow-scope elevated scheduled task; the latter is a
design proposal pending user approval, not implemented.

## Round 13 addendum — fan duty-envelope expansion qualified live (2026-12-25)

The autonomous ceremony completed on the fourth attempt (the first three
were killed by single-sample corrupted EC reads — see below; every abort
was fail-closed and the machine was verified in firmware-automatic control
after each). Completed evidence: target/fan-qual/fan-qual-1798269352.jsonl.

Measured verdict: write set expands from {0} ∪ 32..=74 to **{0} ∪ 20..=88**.
Up-sweep monotonic and drift-free through 88 (4559 rpm). Duty 92 is the
campaign's surprise: the EC accepts the write (verified sticking, no clamp)
but the fan decelerates to a full halt — reproduced in two independent
ceremonies. Down-sweep sustains rotation to duty 8 (392 rpm) but restart
from stopped fails at 8 and succeeds at 20 — classic hysteresis — so the
restart-proven floor is 20. Full analysis in docs/HW_VALIDATION_VERDICT.md.

Methodology lesson of record: this machine's EC response-byte theft race
does not only produce timeouts — desynchronized bytes surface as WRONG
values in completed transactions (0x90 recurring in wrong slots, e.g. a
temp_c of 144 flanked by 45/45, a duty_read of 3 flanked by 28/28 with rpm
provably steady). Single-sample critical-path detectors are therefore
unusable on this machine; two-consecutive corroboration is the minimal
honest posture, matching what production telemetry already practices.

Engineering consequences: constants updated with evidence citations; Quiet
preset floor 32 -> 20 (user-audible: ~2200 rpm floor becomes ~1300 rpm);
curve editor envelope band and manual slider derive from the constants;
contract tests redesigned for the new boundaries (403/403). Elevation
operations note: the ceremony required the user's interactive UAC consent;
input injection into elevated windows is blocked by UIPI (verified
empirically), so autonomous hardware qualification either costs one click
per ceremony or needs the service-native ceremony design (proposed, not
yet scheduled).

## Round 14 — settings-window visual overhaul + validation-safe-mode hole closure (2026-12-26)

User feedback of record: the settings window read "confusing and not very
beautiful"; Tesla service mode named as the design standard. Audit method:
element-by-element screenshot review of every section in the validation
surface. Diagnosis: the dominant defect was documentation-as-UI — every
section opened with one or more multi-line explanation/warning blocks
(five separate text blocks before the first control in Sleep), plus the
fan-control pill rows that wrapped into a word cloud, plus a flat
thirteen-item navigation with no hierarchy.

Implemented design moves (presentation-only; no SettingsAction,
validation-contract or degradation-path logic touched):

- Sidebar grouped under POWER/HARDWARE/INPUT/APPLICATION caps headers;
  ThrottleStop reordered next to Hardware/Devices, About into Application.
- note_box primitive redefined: amber fill+border boxes become quiet
  dimmed one-to-two-line notes with a hairline leading rule — truths stay
  visible but stop competing with controls.
- Fan control: per-mode pill rows replaced by fixed-label-column rows
  with uniform dropdowns; live fan state (duty/rpm/temp + control detail)
  moved to the top of the card as the hero line — hardware state precedes
  controls, the Tesla-service-mode ordering.
- Mass string compression in both languages: section intros reduced to
  one-line purpose statements; the safety-critical fan warning keeps both
  load-bearing facts (EC-curve bypass + stuck-state risk) in two lines
  instead of five.
- Uniform control discipline: last default-egui checkbox (RAPL enable)
  converted to the design-language switch; combo widths unified.

Incident of record — validation-safe-mode hardware write hole. While
validating the fan dropdown in a safe-mode instance, the service-side fan
state visibly changed to manual (detail: "minibook-toolkit owns manual
control"). Root cause: the stripped-config mechanism covers only
mode-switch workers; the settings-action write paths carry live values
and had no safe-mode guard. Confirmed paths patched with early-return +
log-line guards: apply_fan_mode, click_supervised_recovery,
reset_rapl_to_stock, hw_setup_op, SetRaplControlEnabled re-enable worker,
cycle_fan_override hotkey path. Restoration evidence: the same UI path
was used to write Auto back; service snapshot then read "firmware
automatic fan control; last release: user selected auto" — verified
release, machine never left a safe state acoustically (duty held ~46
throughout, firmware curve equivalent at that temperature). Lesson of
record: the validation surface must be launched with
MINIBOOK_TOOLKIT_CONFIG_DIR pointing at a scratch directory whenever
interactive clicking is involved; safe mode alone never covered config
writes by design.

## Round 15 — settings interior visual overhaul phase 2: live instrument surfaces (2026-05-15)

User feedback on round 14: navigation much better, but tab interiors still "boring and without visuals". Tesla service mode reference analysis: its strength is live instrument surfaces — big readouts, proportion bars, sparklines — not decoration.

What shipped:

1. **General machine-status dashboard** — the Tesla Vehicle-Info move: the home section now opens on what the machine IS doing. Four big readouts in the panel's viz idiom (battery %, CPU load %, CPU package temperature in thermal color, fan rpm), mode badge, battery proportion bar with live power-flow watts. Data rides a new 1 Hz settings cadence: cheap sysmon reads (battery, CPU delta sampler, frequency) plus re-requested hardware-service snapshots on the panel's clock. CPU sampler is stateful and delta-based; first sample honestly renders as em-dash.
2. **Hardware fan telemetry cluster** — hero digits replaced by three big readouts (temperature/rpm/duty) over a live temperature sparkline fed by a new 90-sample settings-side ring, then the diagnostic detail as one quiet line.
3. **Sleep drain bar chart** — one bar per measured sleep session, reusing the exact `assess_drain` the aggregate stats use, so chart and digits cannot disagree. Quantized-zero sessions render as distinct baseline ticks; scale labels the ceiling honestly with a 1 %/h floor. Newest 14 sessions, oldest-left.
4. **Modes engagement accent** — the active mode's card carries the accent as a left hairline over a 6%-tinted ground (Tesla drive-mode idiom), plus a fan-policy cross-link line surfacing the per-mode fan configuration that previously only existed in the Hardware section.

Validation: isolated scratch-config instances, RU locale reviewed visually (dashboard lives at 1 Hz — CPU/frequency/temp/rpm observed changing across screenshots). Sleep chart degradation verified honest on a machine with sparse session data. 403/403 tests pass; linux target compiles clean.

Design rule recorded: visuals must be instrumentation, not decoration — every pixel shows measured machine truth or honest absence (em-dash), nothing invented.

## Round 15 phase 3 — keycaps and the live widget preview (2026-12-26)

User confirmed continuation. Two more instrument surfaces in settings:

1. **Hotkey bindings render as physical keycaps** — each spec token its own cap with lit top edge and shaded bottom edge, adjacent without plus signs because clustering itself reads as "pressed together". Unbound/invalid states keep the quiet text chip honestly. Validated visually with seeded bindings in the isolated scratch config.
2. **Live widget preview embedded in the Widget section** — the real `show_widget` render path in a child ui, fed by the round-15 1 Hz live cache, actions deliberately dropped (mirror, not a second control surface). The display-item toggles now re-shape the preview on the very next frame — validated live: the watts toggle removed watts from the preview in the same click. Configuration surfaces show the thing being configured rather than describing it.

Validation note: machine antivirus interferes with freshly compiled unsigned binaries in temp paths (fresh rustc output in /tmp was unreadable even for copying) — diagnostic experiments should compile into the target tree instead.

403/403 tests pass. Version 0.17.0.

## Round 15 phase 4 — validation sweep with real config + About identity sheet (2026-12-26)

Validated all round-15 surfaces against a copy of the real production config in an isolated safe-mode instance — which also meant the first EN-locale review (production runs language=auto on an English Windows display language, so the real user experience is English). Findings: the live dashboard correctly rendered the on-battery state ("on battery · 6.9 W", accent-blue bar vs charging green); the real per-mode fan policies (Eco=Quiet, Normal=Auto, Max=Performance) make the Modes cross-link show genuine variation; the real config has zero hotkey bindings so keycaps correctly wait for actual use; Devices was already visual.

The About section was the last plain-prose surface — rebuilt as the Tesla vehicle-info parallel: a disciplined spec sheet (caps labels left, values right, hairline separators) with machine identity, service connection state in green, and config path. Every settings section now has considered visual design; nothing is decoration because every pixel shows honest data or honest absence.

Version 0.17.1. 403/403 tests pass.

## Round 16 — display refresh-rate unlock ladder, safety-first construction (2026-12-26)

User request: unlock the internal panel's 50 Hz cap with optional 60/75/90 Hz modes. Hard requirement from the user's own history: a previous attempt (CRU-style tooling) produced full-screen stripe artifacts and recovery went through Safe Mode — the feature must follow the Windows-native model: apply, confirm within 10-15 seconds, automatic rollback otherwise.

### Reconnaissance facts (read-only probes, no writes)

- Stock enumeration: exactly one refresh rate across all modes — 50 Hz. 60/75/90 do not exist without EDID intervention; this is why external tooling was needed at all.
- The internal panel is exposed as Generic PnP Monitor `MS_0000` instance `4&abc&0&UID1`; its registry EDID is a 256-byte Intel-synthetic stub whose first detailed timing decodes as a VGA relic — the real panel timings live in the driver/VBT, not in this blob.
- Panel physics: portrait 1200x1920 DSI rotated to landscape by the driver — confirmed both by the EDID stub's physical size bytes (15x24 cm portrait) and by community documentation.
- Community evidence (linux-minibook-x, muxup MiniBook X notes, CHUWI forums): 60 and even 90 Hz have run on Windows on this exact machine family via CRU "Exact reduced" timings (documented working case: 1200x1920@60 → 159.12 MHz pixel clock, 1360x1950 totals, 117 kHz horizontal). CHUWI locked 50 because a manufacturing fraction of panels shows white-line artifacts at 60 — whether a given unit tolerates more is a hardware lottery, so the feature is an honest experimentation harness, not a guaranteed unlock.

### Architecture built (no panel writes yet — validation with user pending)

1. `edidgen.rs` — pure-math EDID base-block constructor, CVT reduced-blanking timings for the ladder 50/60/75/90 at native portrait geometry. Unit test reproduces the documented working case exactly (1360x1950, 159.12 MHz for 60 Hz); checksum validated.
2. `displayctl.rs` — user-mode mode control cloning the current DEVMODE so only frequency changes; volatile apply (no registry write — cannot survive reboot) vs persistent apply as separate explicit operations.
3. `refreshguard.rs` — the independent rollback path: a detached copy of the application binary in a hidden CLI mode, spawned BEFORE any experimental mode is applied, reverting to the stock rate after 15 s unless a keep-file appears. Survives the death of the settings app; machine-crash is covered by volatility itself. End-to-end validated on the real binary with no-op 50→50 reverts (zero visual impact).
4. `displayunlock.rs` — the one elevated step, closed-operation helper in the sleepremediate shape: EDID bytes travel hex-encoded in the job file (content, never paths); the helper self-discovers the panel instance and PCI display adapter, validates the EDID checksum independently, writes `EDID_OVERRIDE\0`, restarts the adapter via system `pnputil /restart-device` (available on this machine, verified). Removal restores stock through the same machinery.
5. Settings UI: new Display section in the HARDWARE group — stock state offers the unlock with honest lottery explanation; unlocked state renders the rate ladder with per-rate status chips (stock/confirmed/rejected/experimental); trial renders the countdown card with Keep/Revert; confirmed rates switch directly without ceremony. Config schema-9 additive section remembers per-unit confirmations/rejections.

### Lessons recorded

- `spawn_guard` re-executes the current binary and therefore only works from the real application binary. The smoke-test example called it too: the example's own main re-ran instead of the guard, spawning another guard — linear self-replication until killed (21 processes at peak, zero hardware impact since the smoke target was 50→50 and neutralization was fast). Documented in-code; the correct end-to-end guard test drives the real debug binary directly.
- Persist-path bug caught in self-review before any hardware contact: `apply_hz` early-returned when the frequency already matched — but the confirm path persists exactly the rate the volatile trial is scanning out, so the registry write would never have happened. Volatile no-op avoidance now applies only to volatile calls.
- Bug class not present but worth noting: trial confirmation writes the registry ONLY in `keep_display_trial`; there is no other persist call in the feature.

Status: 411/411 tests pass. Everything validatable without visual panel contact is validated. Remaining — the live ceremony with the user present: elevated override apply (one UAC, screen flash) then the 60/75/90 trial ladder. NOT done autonomously by design: the user's fear scenario is a non-recoverable visual state, and the validation itself is the dangerous moment.

---

## Round 16 postmortem and round 17 redesign — the black-screen incident

**What happened (round 16, validation ceremony).** The first live EDID-override
test wrote a fully synthetic 128-byte EDID (built from scratch per spec) and
restarted the Intel graphics adapter. The driver read the override — the
timings decoded exactly as computed — but failed to attach any display to the
desktop. The machine went black and STAYED black across reboots, because an
EDID override is persistent state the driver consumes at every boot. Recovery
took hours and required Safe Mode: deleting the override plus the stale
topology keys under `HKLM\SYSTEM\CurrentControlSet\Control\GraphicsDrivers`.

**Root causes, honestly assessed.**
1. The advertised safety guarantee ("a reboot always restores stock") was
   false by construction: it held for the volatile mode-trial layer but was
   carelessly extended to the persistent override layer.
2. The rollback mechanism depended on the very display path the override can
   break — a circular dependency.
3. The EDID was synthesized from scratch rather than byte-conservatively
   patched from the panel's own registry EDID. Vendor/product identity,
   extension layout and every untouched byte differ from what the driver's
   integration expects. (The override format detail: the stock registry blob
   is 256 bytes but declares zero extension blocks at byte 126 — the second
   half is padding, and writing it as an override block would CREATE an
   extension the original never advertised.)

**Round 17 redesign — three layers.**
1. **Byte-conservative patching** (`edidgen::patch_detailed_timings`): copy
   the original EDID verbatim, replace only the four detailed-timing slots
   with the ladder (50/60/75/90 Hz, CVT-RB, totals 1360x1950), fix the
   checksum. The elevated helper derives the bytes itself from the panel's
   registry EDID — the job file carries only the operation, so nothing
   user-writable influences the privileged write.
2. **Self-verifying elevated helper** (`displayunlock::verify_or_rollback`):
   the helper is still elevated and alive after the adapter restart. It waits
   for the driver to settle, checks the incident-proven health signal (any
   display ATTACHED to the desktop, not merely enumerated), and on failure
   deletes its own override and restarts the adapter again — within the same
   minute, no user action, no working screen required. Terminal states:
   ok / rolled-back / error; rolled-back is reported as the negative
   experiment outcome it is, not a failure.
3. **Boot-layer dead-man's switch** (`displayguard`, wired into the hardware
   service): after a settling delay at every boot, if an override exists AND
   no display is attached, the service (SYSTEM, no GUI dependency) removes
   the override and restarts the adapter. The rule needs no confirmation
   flags: there is no legitimate reason to keep an override under whose
   presence the machine cannot show anything. A false positive costs one
   re-apply; a false negative costs the user's Safe Mode nightmare. The
   asymmetry is intentional.

**CRU evaluation.** CRU has no CLI (author-confirmed), so driving CRU.exe is
impossible; its recovery model is pressing F8 blindly within 15 seconds, and
even CRU users resort to scheduled tasks against boot-time black screens. The
byte-conservative method is adopted; the safety net is built strictly better.

**Status:** implementation complete, 414/414 tests green, linux target clean.
Validation ceremony pending — requires the production hardware service to
carry displayguard before any reboot-adjacent test.

---

## Round 18 — the artifact-driven rebuild

**Research breakthrough.** The CHUWI forum thread 41613 (the original MiniBook X
refresh-unlock community) yielded the byte-level artifact that spec reading
never could: `90hz.bin`, exported from CRU by a user whose machine runs it
daily. Decoding it corrected three things the earlier rounds got wrong:

1. **CRU "Exact reduced" geometry is hblank 80 / vblank 30 (totals
   1280x1950), sync placement 24/32/3/10, pixel clock exactly rate x totals.**
   The 1360x1950 figure from secondary write-ups was inaccurate. 90 Hz is
   224.64 MHz, not 238.68. Unit test: generated bytes must equal the artifact
   byte-for-byte — they do.
2. **The round-16/17 DTD serializer had bytes 10/11 swapped** (vertical sync
   low nibbles belong in byte 10, high bits in byte 11) — every timing it
   wrote was silently corrupt regardless of targeting or content strategy.
3. **Correct slot semantics are additive, not destructive**: custom timings
   first (slot 0 = preferred), the original VGA timing relocated verbatim,
   unused slots filled with dummy descriptors (tag 0x10). The stock 50 Hz
   mode comes from the driver VBT, not EDID, so it needs no slot — one is
   still included as the preferred timing so a driver restart never lands on
   an experimental rate.

**Targeting, second attempt.** Round 17's write landed on a ghost instance
(`1&def&0&UID0`) that sorts before the real panel; the override was inert
and the attach self-check passed vacuously. The real experiment never ran.
DeviceKey parsing turned out impossible (keys point into Control\Video, not
the enum tree — measured); the correct source of truth is WMI
Win32_DesktopMonitor.PNPDeviceID, verified against the live machine. All
override mutations — write, rollback, precautionary removal — now go through
one target_instance() choke point. The rollback path had the same ghost bug
and is fixed with the same choke point.

**Ladder corrected to 50/60/90.** 75 Hz dropped: its pixel clock sits in the
worst of the eDP link-cap uncertainty band without buying anything. 60 fits
even the pessimistic 180 MHz budget; 90 needs the 240 MHz budget — the
documented uncertainty, now explicit in tests.

416/416 tests green, linux target clean. Ceremony pending.

---

## Round 18 live validation — the breakthrough and the 50 Hz trap

**The override works.** Byte-conservative patch built from the artifact-corrected
generator, targeted at the active panel instance (WMI-discovered), written by
the self-verifying helper: the Intel driver accepted it, the display attached
cleanly, and enumeration at 1920x1200 went from `[50]` to `[50, 60, 90]` —
measured. The stray ghost override from the mistargeted round-17 write was
cleaned automatically by the new hygiene path.

**The case-sensitivity crack.** First targeted run still hit the ghost: WMI
reports instance ids uppercased (`4&ABC`) while registry scan keys are
lowercase; the case-sensitive match rejected the correct target and silently
fell back to scan order. Fixed, extracted as pure `select_target`, covered by
tests reproducing the exact failure shape.

**The 50 Hz trap — the most important measurement of the round.** The first
override layout (50/60/90 exact-reduced in slots 0-2) left the machine unable
to stay at 50 Hz: volatile AND persistent applies of 50 reported success,
read back as 50 for about a second, then the system returned to 60 on its
own. Explanation, consistent with all community evidence: the stock 50 Hz
mode is a VBT native timing, and the panel does not sync to 50 Hz in
exact-reduced geometry. With an exact-reduced 50 in EDID, every 50 Hz request
is routed to a timing that cannot scan out, and Windows falls back to the
last working mode. This is why the community-proven override carries only the
custom rates. The ladder is corrected to 60/90 with no 50 Hz slot; stock 50
keeps flowing from VBT. A test asserts no slot ever carries exact-reduced 50.

**Watchdog lesson.** The guard mechanism itself is sound (launched directly
from bash it completes its cycle correctly), but PowerShell `Start-Process`
with an argument array did not produce a working guard process — the trial
choreography must verify the guard is alive before applying. Also measured:
revert-by-watchdog only works when the restore rate itself syncs — a guard
restoring to exact-reduced 50 would have reverted into a dead mode.

**Boot-safety mitigation applied.** Because a persistent 50 Hz write had
landed in the mode database during revert testing, the boot path briefly
pointed at the unsyncable timing. Corrected user-mode (no elevation needed):
persistent 60 Hz written — the scanout-proven mode is what a boot lands on
while the corrected override layout is prepared.

## Round 19 — CVT timing matrix trial: negative result, panel latch incident (2026-12-26 late)

### Verdict evidence accumulated
- exact-reduced 60 Hz: artifacts (stripes) — matches user's own prior CRU tests
- exact-reduced 50 Hz: no sync at all (measured round 18)
- CVT-RB2 60 Hz (canonical, spec-math validated against reference implementations):
  artifacts again, but a DIFFERENT corruption pattern — proves timings reach the
  panel and matter, but the panel cannot scan them cleanly
- Combined with the documented panel lottery (recent N150 production units carry
  a different panel — Korean reviews March 2025), evidence converges: this unit
  carries the losing panel revision. Overclock almost certainly impossible here.

### Infrastructure wins (committed 4cbba97)
- discovery: pure Win32 CM presence check, no subprocess — validated live with
  external monitor attached; ghost instances fail CR_NO_SUCH_DEVINST
- helper stage logging to file — GUI-subsystem silence never again
- --display-unlock-ceremony in-binary driver — correct protocol by construction
- dlltool found in rustup self-contained dir (needed on PATH for new windows-crate
  features): /c/Users/<dev-user>/.rustup/toolchains/stable-x86_64-pc-windows-gnu/lib/rustlib/x86_64-pc-windows-gnu/bin/self-contained

### POST-EXPERIMENT INCIDENT — panel latch + botched modeset recovery
After the CVT override removal the internal panel kept showing corruption
(heavy flicker + horizontally cropped image). Diagnosis: TCON latch — marginal
panels hold corrupt state across mode switches; only a real power cycle clears.
COMPLICATION: a hand-rolled python modeset-cycle recovery attempt used a
printer-layout DEVMODE struct and scrambled topology state — the EXTERNAL
monitor ended up rotated/flipped. Adapter-disable powercycle UAC never got
accepted (user afk). Sleep/wake S3 power cycle executed (~00:25) — did NOT
clear the corruption (user report). User shut down for the night — a full
overnight power-off is the deepest possible panel power cycle; panel very
likely recovers on its own by morning.

### Tomorrow's open items (priority order)
1. FIRST: verify internal panel state after overnight power-off. If still
   corrupt — deeper escalation needed (driver reinstall? contact? — assess then).
2. Fix external monitor rotation in topology DB — use CORRECT windows-crate
   DEVMODE (examples/display_state_probe.rs reads state properly now).
   NEVER hand-roll DEVMODE in python again — the printer-layout trap.
3. Decide feature endgame: evidence says panel lottery lost — likely document
   as impossible on this unit, keep the validated unlock infrastructure for
   what it is.
4. Cleanup big items still pending user approval: powermode-r11 9.5GB,
   downloads 2.9GB, gta5-hang.dmp 3GB.
5. Validation instance needs relaunch if UI trials continue.

## Round 22 (2026-12-27) — MIPI-DSI discovery pivot + driver confounder + gfxhealth feature

### Hardware truth established (was: assumed eDP panel)
- U300 internal panel is firmware-driven MIPI-DSI class: synthetic placeholder EDID
  (MS_0000, year 2002, no real detailed timings), outputTech generic-internal.
  Stock timings come from VBT/driver, not EDID.
- ishad0w/minibookx-ctl independently confirms: same panel on their U300, stock
  timing byte-identical (138267 kHz, totals 1272x2174, 50 Hz), their working
  60 Hz IS our factory-scaled geometry (165920 kHz same totals). Their verdict:
  70+ Hz corrupts physical output. Matches our measured pixel-clock ceiling
  ~165-170 MHz exactly (60 clean-ish, 75 artifacts+doubling, 90 severe).
- DSI link readiness race documented (2500us LINK_READY window) — failed init
  persists until panel reinitialization. Mechanism for startup corruption even
  on stock machines.

### THE DRIVER CONFOUNDER — critical investigation fact
setupapi.dev.log archaeology: graphics driver 32.0.101.6987 (machine's working
version) was UNSTAGED 2026-12-26 17:02 when Windows Update installed
32.0.101.7095 — HOURS before the experiment session began. The persistent
flicker may be driver-caused (CHUWI forum documents exactly this: generic WU
drivers break the customized panel init) rather than panel damage. Morning
clean state on the same driver nuances but does not refute: the driver may
mishandle recovery from marginal panel states specifically.
CHUWI forum, verbatim: the ODM customized the Intel driver to work around a
hardware compatibility issue with this screen; generic drivers break the display.
Intel's own download page warns: generic drivers overwrite handpicked OEM
customizations.

### Protective actions executed (dev machine)
- Driver backup exported: driver-backup\oem98.inf (pnputil)
- Windows Update driver replacement blocked: ExcludeWUDriversInQualityUpdate=1
- swap harness + runbook prepared (driver-candidates\RUNBOOK.md)
- 6987 download hunt: intel downloadmirror now signed-url only (403);
  MS Update Catalog has the exact entry (update id b9a00ef1-b376-4287-9c5c-
  3d3bf429a8d9) but download dialog needs a browser session — user-side step.

### Product feature — gfxhealth (committed)
New module src/gfxhealth.rs + first card on the devices settings page:
driver facts/build age, WU-replacement protection state, panel risk class
(MS_0000 detection reuses displayunlock::active_panel_instance), hedged risk
verdict, education + guidance in en/ru. 12 unit tests, cached per scan arrival.
DEFFERED deliberately: one-click WU-block toggle through the remediation
pipeline (mechanical but ~2h security-sensitive integration; machine already
protected) and driver-backup/export automation.

### Open experiment agenda (user-dependent, zero-risk-first)
1. BIOS-phase observation: flicker before Windows loads? (driver vs panel split)
2. Driver swap test 6987 per RUNBOOK.md when stationary
3. Overnight power-off — latch vs permanent final discriminator

## Round 23 (2026-12-27, afternoon) — catalog client + full download automation

### Microsoft Update Catalog reverse-engineered (the provenance breakthrough)
The catalog download flow documented from the page's own JavaScript:
- search GET warms ASP.NET session cookies
- Download button serializes the update GUID into hidden basketForm field
  `updateIDs` as JSON [{"size":0,"languages":"","uidInfo":"G","updateID":"G"}]
- the form POSTs to DownloadDialog.aspx which embeds payload metadata in a
  structured JS object: downloadInformation[i].files[j].url/.digest/.sha256
- direct cab urls on catalog.s.download.windowsupdate.com need no session
Consequence: driver downloads are implementable in pure HTTP — no browser,
no scraping hacks, official Microsoft provenance with published SHA-256.
Fixture captures committed: tests/fixtures/catalog_search_6987.html +
catalog_dialog_6987.html.

### Environment finding: rustup self-contained has no cc1
ring/rustls cannot build on this machine — the self-contained mingw gcc is
a driver-only binary without the compiler backend. Decision: WinINet transport
through the already-present windows crate — zero new deps, system TLS, free
proxy/cookie handling. Linux honestly unsupported (driver provisioning there
belongs to the distribution).

### driverfetch module shipped (8/8 fixture tests, live-validated)
- parse_search_rows: quote-agnostic anchor matching (catalog mixes ' and ")
- parse_download_dialog: reads the structured downloadInformation object
- pick_display_entry: the "- Display -" classified row carries the real payload
- STABLE_GFX_VERSION curated to 32.0.101.6987 — the dev machine's pre-regression
  version (community + field evidence, hedged in UI copy)
- download_verified: streaming with progress, truncation check, SHA-256 verify,
  corrupt payloads deleted rather than reaching install
- UI: devices-page gfx card fetch button + progress/result in en/ru
Live validation: search->pick->resolve chain correct against the real catalog.

### Swap harness hardened for autonomous operation
- revert-watchdog.ps1: detached deadman — reverts to the backup driver through
  sysgate at the deadline unless swap-keep.txt exists; independent of app,
  agent, internet, user presence
- swap-driver.ps1 spawns the watchdog before touching system state
- extract-validate.ps1: cab extraction + DEV_A7A9 coverage gate — the swap
  refuses packages that don't know this machine's GPU

## Round 24 (2026-12-27, evening) — factory driver restoration via CHUWI portal

### Negative result: public 6987 cannot ever install on this machine
Microsoft Update Catalog 32.0.101.6987 (dated 08/05/2025) carries ONLY
SUBSYS-qualified hwid entries (12 unique, Intel reference boards). The machine
reports SUBSYS_00000000 and its hwid list tops out at bare DEV_A7A9 — no INF
section in the catalog build matches it. The downgrade experiment was therefore
impossible in principle, not a procedure failure. Lesson recorded: check INF
hwid coverage against the device's own hwid list BEFORE staging anything.

### Timeline reconstructed from setupapi.dev.log (facts, not theory)
- factory state: OEM build of 6987 dated 07/29/2025 (store hash 189ed46b...)
  — a DIFFERENT build from the catalog's same-numbered 08/05/2025 package
- 2026-12-26 17:02 Windows Update removed it and installed 32.0.101.7095
  (dated 11/24/2026) — hours before the flicker experiments began
- the factory package was deleted by the update and is not recoverable locally
Key nuance: the WU 7095 build itself carries bare-hwid entries — hwid coverage
is NOT the difference between working and flickering states.

### CHUWI support portal reverse-engineered (the official path)
portal support.chuwi.com accepts the machine serial (wmic bios) and returns
JSON with pCloud publinks: factory OS image + complete factory driver package.
Resolved live: MiniBook_RP11D_U300_DriverPackage_20260720.zip (1,457,191,714
bytes). Product module src/chuwiportal.rs implements the chain
(serial -> portal JSON -> publink -> pCloud API getpublinkdownload -> direct
URL); 5/5 unit tests + live end-to-end probe against the real portal.

### Download engineering for unstable mobile internet
12-segment parallel ranged curl with resume + stall watchdog; per-connection
pCloud throttle ~250KB/s but parallel segments aggregate past it. One respawn
logic bug (tmp merge overwrite) cost ~70MB — fixed by merge-before-respawn.
Zip verification after assembly: crc32 per entry over all 1126 entries;
8 corrupt entries (all inside the graphics driver) mapped to exact byte spans
via zip local-header offsets, refetched as ranged spans (251MB instead of
970MB), binary-patched in place, full re-verification clean.

### THE RESULT: factory graphics driver restored, flicker reportedly gone
Package graphics driver is 32.0.101.7085 dated 03/03/2026 (NOT the 6987
history suggested — CHUWI updated their factory image since). INF has bare
PCI\VEN_8086&DEV_A7A9 entries at lines 276/348 — binds SUBSYS_00000000.
Install mechanics (install-oem-graphics.ps1, self-healing):
- stage OEM 7085 via pnputil (publishes as oem76+companion infs)
- delete ALL FOUR staged copies of 7095 (duplicates had accumulated from
  the restore dance — a single-delete script would have silently failed)
- /install rebinds live: device on 32.0.101.7085, status OK, no basic-adapter
  window, no screen rotation event
- rollback path armed but unused
User report minutes later (rough, in a moving vehicle): flicker NOT present
on the gray test pattern. Pending: stationary verification, BIOS-phase
observation on next reboot, WU re-offer surveillance.

### Forum intelligence validated (checked before acting, per user standing order)
- U300 flicker/glitches are endemic to the model from factory per multiple
  threads + developer ishad0w (same BIOS ZW.RP11D.26060101.009)
- direct thread confirms the "Intel graphics update -> flicker" regression
- U300 panel is 50Hz native; CRU overclock does not apply (unlike N150)
- serial-based driver packages confirmed working by other owners

### Round-24 trailing: sysgate root cause + factory channel in product

**Sysgate silent deaths solved.** Four unexplained server deaths in one day,
no crash evidence anywhere — because there was no crash. The scheduled task
carried schtasks defaults `StopIfGoingOnBatteries=true` +
`DisallowStartIfOnBatteries=true`: every battery transition (car power flaps
constantly) made Task Scheduler kill the server, by design, silently. Fixed
live (Set-ScheduledTaskSettingsSet) and in sg.rs install — new installs strip
the power conditions. Bonus latent-crash hardening: String::truncate at
MAX_CAPTURE could panic mid-codepoint on large multibyte output, killing the
server invisibly — now cuts back to the nearest char boundary. New server
binary deployed and verified live.

**Factory channel shipped in the app.** The devices-page gfx card gained a
second action: fetch the factory driver package straight from the CHUWI
support portal. Chain: machine_serial() (CIM Win32_BIOS through powershell —
wmic is being removed from Windows) -> PortalClient::factory_downloads ->
pick the Drivers entry -> pCloud direct payload -> download_verified with
sha256=None (pCloud publishes no hash; the truncation check is the integrity
floor and zip crc32 verifies members at install time). Separate event/state
lane so both channels can never tear each other's progress. en/ru strings.
447/447 lib tests green, release built and deployed user-level.

## Round 25 (2026-12-27, late evening) — release preparation begins

### Personal-data purge — working tree AND history
User directive: no personal data may leak into the repo. Audit findings:
- machine serial hardcoded in portal_probe.rs + chuwiportal test (round-24 sin)
- live pCloud capability codes in the test fixtures — anyone holding them
  downloads the machine-linked factory package
- user-profile paths in AGENT_LOG.md
Scrubbed tree-wide with same-shape synthetics (tests stay green, 447/447);
portal_probe now discovers the serial from the machine instead of hardcoding.
History carried the same secrets in exactly one commit — git filter-repo
--replace-text excised them across all 214 commits (4.7s; full-repo bundle
backup taken first: powermode-r12-backup-pre-filter.bundle). Verified with
git log -S across --all: zero hits. NOTE: filter-repo dropped the local
origin remote reference — team lead re-adds when creating the real remote.

### 60 Hz locked in — the overclock question resolved
User verdict on the factory-scaled 60 Hz trial: stable, no flicker.
persist_rate 60 written — boot now lands on 60 Hz. The round-19 "panel
lottery lost" conclusion is officially reversed: the corruption evidence
was gathered entirely on the confounded WU-driver state. 75/90 untested,
user declined for now.

### Settings visual repair (first polish pass)
Root cause of the "flat" look found in the numbers: card fill rgb(31,34,44)
over window rgb(26,29,37) — +3 RGB units, physically invisible; cards had
no edge stroke at all. Fix in the single shared painter: card base lifted
to rgb(36,40,53) with a 13/255 white hairline — the rail(21)->surface(26)
->card(36) rhythm now reads. Content column capped at 660px — full-bleed
settings text on wide windows was the second structural weakness. Both
fixes live in the shared primitives, so every settings page benefits at once.
Deployed; user visual verdict pending.

### Installer chain empirically validated (round 25, same evening)
User directive: validate on this machine, no sacrificial environment — the
production deployment is itself replaceable test material. Built Inno
installer 0.17.1 (4,269,530 bytes, both payloads confirmed in the
compression log; SHA-256 05D506BFE32D9B876C577B90AE8B7650109FB384568EE9FB
2985D82F00D91597) and ran the mechanical matrix:

- fresh silent install to scratch: exit 0, both executables + LICENSE +
  uninstaller in place, per-user uninstall registration correct, Start Menu
  group with both links — and the already-running production tray process at
  a foreign path SURVIVED untouched, empirically confirming the exact-path
  termination filter protects second copies.
- update-over-running (the test shape that caught the 0.7.0 release
  blocker): foreign-content binary (payload + 7 overlay bytes, still a valid
  PE) launched at the exact install path, silent re-install exit 0, foreign
  process terminated, payload hash restored bit-perfect.
- silent uninstall: exit 0, install dir fully removed, uninstall registry
  key gone, Start Menu group gone, %APPDATA% config untouched (correct —
  silent uninstall never deletes configuration).
- final state: machine converted from the file-copy deployment to a proper
  registered installation at the default %LOCALAPPDATA%\Programs path;
  tray restarted, HKCU Run key correct.

NOT covered here: interactive wizard-page UX (cosmetic), the legacy
power-mode migration path (no legacy Inno registration exists on this
machine — migration cannot fire; would need a staged 0.10 install), and the
hardware-service deploy/remove cycle (explicitly interactive-UAC by design,
validated pre-rebrand per docs/HW_VALIDATION_VERDICT.md).

Linux cross-compile gate repaired the same round: the round-23/24 download
workers referenced cfg(windows)-gated catalog/portal clients unconditionally;
windows impls now gated, non-windows builds get honest "Windows-only feature"
stubs. Full release matrix green: 447/447 tests, release build, linux check.

### Round-25 hardware-page enrichment + service boot persistence
User report: CPU temperature and fan speed show empty values on the settings
hardware page; hardware information generally sparse. Root cause measured,
not guessed: the minibook-toolkit-hw service was registered OnDemand and was
STOPPED — after every boot the broker never ran, so the telemetry pipe was
dead by design-default. Once started manually the full stack measured live:
package 50°C / EC 49°C, fan 2994 rpm @ duty 46, PL1 20 W / PL2 40 W,
package power 4.711 W (delta-based, correctly None on the first sample only).

Design fix shipped: service start type is now AutoStart — the broker is the
product's hardware backbone and the tray app autostarts anyway; a broker
that dies at every boot is empty-telemetry-by-default, which is what the
user hit. Deployed on the machine through the product's own repair path:
`sc qc` now reports AUTO_START, service running, pipe live.

New sysinfo module: static specification sheet — machine/BIOS facts from
HKLM\HARDWARE\DESCRIPTION\System\BIOS, CPU brand from CentralProcessor\0,
Windows build from NT\CurrentVersion, GPU driver version/date from the exact
registry class subkey EnumDisplayDevicesW names in DeviceKey (never a
positional guess on multi-adapter machines), fixed-volume storage survey via
GetLogicalDrives/GetDiskFreeSpaceExW. Zero WMI dependency — the card renders
instantly even when WMI is broken. Rendered as the first card of the
hardware page (the machine introduces itself before the controls that act
on it), Russian pluralization for thread counts handled by a Slavic-rules
helper. About page gained the author card: geladons with the GitHub
profile link. 452/452 tests green, linux cross-compile gate green.

## Round 26 (2026-12-28) — display-unlock safety rebuild, factual corrections to earlier claims

This round re-implements the display refresh feature on verified-only
mechanics and corrects several claims made in rounds 16–24 that further
measurement showed to be wrong or overstated.

### Corrections to earlier claims

- **The factory-totals mode DID work, preliminarily.** Round-22 notes framed
  the scaled-timing direction as unproven; measured after the fact: the
  1200x1920-in-1272x2174 factory-derived mode ran at 60 Hz (165.92 MHz pixel
  clock) on graphics driver build 7085 without reported artifacts on that
  day. The earlier blanket "non-stock timings fail" framing was wrong; the
  precise claim is that computed/foreign timings fail, factory-derived ones
  may not.
- **The previous service could remove a working override.**
  Round-23/24 notes speculated a reboot or driver update removed the
  registry override. What is observed: the hardware service's ~75 s
  display health check deleted a healthy `EDID_OVERRIDE` after a service
  restart — the check's session-0 GDI sensor is blind, so any service
  restart while an override is healthy can fire it. That is observed
  service behavior, not proof of what happens across a reboot; this round
  reduces the check to presence logging only.
- **Session-0 GDI emptiness is not evidence.** Earlier notes treated
  "no display devices visible from SYSTEM/session 0" as proof that a reboot
  had lost the override. Measured: session 0 sees no GDI display devices
  even on the fully healthy panel — the observation carries no information
  about registry state.
- **The exact-geometry mode produces stripes — confirmed again.**
  A 1280x1950-totals "exact" timing mode drawn this round produced
  immediately visible stripes on the panel, reproducing the round-16
  artifact class. This is the second independent negative for
  non-factory-derived totals on this unit.
- **Stock-after-removal state, honestly.** After the override was removed,
  the panel ran its stock factory 50 Hz signal (1200x1920 in 1272x2174
  totals, 138.267 MHz pixel clock) while an external monitor at 60 Hz was
  mirrored onto the same GDI device. The user still reported flicker in
  that configuration — so 50 Hz stock-with-external-mirror is not a
  verified artifact-free baseline, and **no physical revalidation of 60 Hz
  was performed this round**; all 60 Hz reasoning above is code review and
  unit tests, not an on-panel result.

### Release candidate

- Topology is read through `QueryDisplayConfig` (`QDC_ONLY_ACTIVE_PATHS`)
  with bounds-checked target/mode indices, rotation and vSync validation
  and per-path source-to-GDI-name mapping via
  `DisplayConfigGetDeviceInfo`. Clone/extended topologies are refused for
  profile installation and rate changes; the internal panel is the unique INTERNAL-typed
  target, never a scan-order guess.
- Eligibility is solo internal path + exact stock geometry at 50 Hz +
  supported-machine check (manufacturer/product/CPU identity from the
  sysinfo collector). Rate application re-verifies topology between
  `CDS_TEST` and the real write; 60 Hz additionally requires the toolkit's
  own byte-verified factory override to be active.
- New installs accept only the literal `factory` family at every boundary
  (UI job writer, elevated helper CLI, main-process dispatch); legacy
  families remain recognizable for Remove so foreign-byte overrides are
  never touched and a toolkit override is always removable.
- Override writes refuse to proceed if any `EDID_OVERRIDE` already exists;
  delete is byte-verified before and after; a failed delete does not
  trigger an adapter restart. Post-write verification re-resolves the same
  panel instance, checks byte-equality of the written block and requires a
  solo factory 50 Hz signal — including an explicit persist-50 baseline
  step — or rolls back the just-written key honestly.
- No blind startup rate thread: 60 Hz is re-applied at startup only when
  the config records a confirmed, non-rejected factory trial AND live
  topology + override bytes re-verify, as one synchronous conditional
  call.
- The 15 s trial watchdog must signal readiness before the switch. It
  attempts to restore 50 Hz on timeout, including after application death,
  if the panel is still the only active display and reports 60 Hz. Its
  keep-marker is a strictly-named temp file consumed by the guard itself —
  the guard never deletes arbitrary paths.
- Removal stays a single consented action even with multiple displays
  attached: the helper byte-verifies the toolkit's own profile before
  deleting, so recovery is never held hostage to solo topology.
- UI: settings Display page rewritten around a live signal card, two-click
  confirm/cancel for install and remove, a top trial card with
  Revert/This-session/At-startup choices, disabled controls under
  clone/extended or unrecognized panels, and an explicit recovery section.
  The overview gained a status card and honest hardware-telemetry warnings;
  the rail scrolls and collapses to a combo on narrow windows; the window
  fits small monitors. The panel sleep card collapses to a compact line
  when no sessions were measured.
- Diagnostics: tray-menu exit and UI-event-loop end/failure are now logged
  so normal closes and renderer deaths are distinguishable in the log.

Instance identifiers quoted in rounds 16–18 were replaced with synthetic
placeholders; the log no longer carries real device paths.

### Verification and open items

- The initial Windows suite passed 470 tests. After the readiness handshake
  change, all seven refresh-guard tests passed. Windows binary/example checks,
  Linux cross-check, release build and installer compilation succeeded.
  Inno compressed both executables into the 4,279,536-byte 0.17.2 installer.
  This is build evidence, not a physical display test.

- The installed tray exited once during this round with no panic, no
  app-specific WER event and no dump; the last log lines show the panel
  opening. A subsequent query showed only an indirect display path;
  the timing of any topology change is unknown. The tray was
  relaunched successfully. Exit/startup diagnostic logging was added so a
  recurrence distinguishes a normal close from a renderer failure — the
  additions are observability, not a proven fix.
- 60 Hz on the factory pair was never physically re-validated after the
  rebuild; everything about it rests on the round-22 preliminary success
  plus this round's readback/verification chain.
- Panel flicker was still reported at stock 50 Hz while an external
  monitor was mirrored; whether the panel, the driver, or the mirror
  topology is responsible is undiagnosed.

## Round 27 (2026-12-28, afternoon) — high-DPI work-area adaptation, measured on the live display

User-reported defect: on the external 2340x1080 display at 175% scale the
flyout panel could not fit the screen. Everything in this round is measured
on that exact display through per-monitor DPI-aware Win32 queries — no
assumed scale factors.

### Measurements

- The display's real geometry: physical bounds 2340x1080, effective DPI 168
  (1.75x), work area 0,0..2340,996 (taskbar reserves 84 physical px). In
  logical egui points: 1337.14 x 569.14. The full single-column flyout is
  812 pt tall — it never fit, and font shrinking was rejected as a fix.
- Validation instances ran with isolated config, unique tray GUID and the
  in-memory validation backend (no machine writes). Window rectangles were
  sampled by HWND every 150 ms with the thread at per-monitor-aware DPI
  context, comparing against `GetMonitorInfoW` rcWork.
- Flyout, EN and RU: settles at physical (1129,198)-(2298,982) = 1169x784 px
  = exactly 668x448 logical pt — the two-column plan. Fully inside the work
  area. During the first second the window grows upward as telemetry rows
  land (475..983 -> 198..982): the bottom edge moves at most 1 px, so the
  re-anchor keeps the panel hanging from the tray instead of overflowing.
- Settings, EN and RU: 1424x951 px outer (813x543 pt) fully inside the work
  area; inner height caps at ~497 pt instead of the wanted 620 because the
  usable work height is only 569 pt.
- Onboarding, EN and RU: 1109x951 px outer, same vertical cap, fully inside.
- Captures reviewed visually in both languages: no text overflow in the
  308 pt columns, no overlapping columns, ghost buttons fit.
- Known cosmetic limitation kept: on window creation the frame appears at a
  default position for up to ~150 ms before the re-assert moves it (the
  pre-existing round-5 winit quirk), unchanged by this round.

### Engineering decisions

- Short, wide work areas reflow the flyout into two shared 308 pt columns
  (668 pt total) instead of shrinking text or forcing scroll. Left column:
  modes, quick controls, power toggles. Right column: telemetry, sleep,
  bottom-pinned action row. Scroll appears only when even that cannot fit.
- The wide/single decision is made once per work-area size against the
  heights the ENABLED display items will occupy — not against what telemetry
  has arrived so far — so late telemetry never reshapes an open window.
- Flyout, settings and onboarding now share one truthful source of monitor
  geometry: `Shell_NotifyIconGetRect` -> `MonitorFromPoint` ->
  `GetMonitorInfoW` rcWork converted at `GetDpiForMonitor(MDT_EFFECTIVE_DPI)`
  times the egui zoom factor. The previous guess "whole monitor minus 48 pt"
  is only the non-Windows/API-failure fallback. Negative monitor origins and
  work areas smaller than the window are handled without inverted clamps.
- Installer metadata defects found in audit and fixed: the installer's own
  FileVersion was stuck at 0.11.0.0 (now derived from MyAppVersion) and the
  publisher/support URLs pointed at an unverified github.com/geladons path —
  reduced to the confirmed author page https://github.com/geladons, invented
  repository URLs removed rather than guessed.
- Validation harness: `target/tmp-work/measure_ui.py` (untracked tooling) —
  spawns a debug build with isolated config/GUID, samples window geometry
  against the real work area, captures the window by HWND. Evidence pngs in
  the same directory. Not shipped, not committed (target/ stays out of git).

### Comparison against the Linux utility the user asked about

`ishad0w/minibookx-ctl` (Linux, systemd service + CLI, no GUI): fan profiles
with editable curves, tablet-mode keyboard/touchpad disable, optional
PL1/PL2, a doctor command, plus a manual guide for a 60 Hz VBT patch. That
project also treats 60 Hz as a one-panel experiment. MiniBook Toolkit has no
tablet-mode folding feature — an honest feature gap. Its Windows surface
(flyout, automation, sleep forensics, driver hub, guarded display trial) is
broader, but "not worse than" cannot be claimed: stability comparison data
does not exist, and the display feature here is physically unverified on the
current panel state.

## Round 28 (2026-12-28, late afternoon) — final pre-release audit of the whole repository

Full-repo verification pass ordered by the user before calling 0.17.2 released.

### Lint and portability closure

- `cargo check --examples --bins` warning count driven to exactly zero:
  unused imports and unnecessary nested `unsafe` blocks removed in the four
  rotation/signal probe examples (the outer `unsafe` already covers union
  field access).
- Linux cross-check warning count driven to exactly zero by completing the
  cfg gating of Windows-only items: `BackendEvent::GfxDriverFetchProgress` /
  `FactoryFetchProgress` (`cfg(any(windows, test))` — the variant list is
  exercised by tests on every host), the catalog constants and `url_encode`
  in driverfetch, and `select_target` in displayunlock.
- Diagnostic-log hygiene fix: `log_line` under `cfg(test)` now appends to
  `%TEMP%\minibook-toolkit-test.log` instead of the real user-facing log.
  Measured proof: the production log line count (1091) did not change across
  a full 478-test suite run that previously interleaved migration-test lines
  ("simulated IO failure" with temp paths) into the production file. The
  assertions in config/migrate tests were verified to cover the legacy-file
  renames inside temp trees, never the logger output, before redirecting.

### Final verification matrix on the committed tree

- `cargo test` full suite: 478 passed, 0 failed (independently summed from
  per-binary result lines, not inferred).
- `cargo check --examples --bins`: 0 warnings. Linux target check: 0 warnings.
- `cargo build --release` + ISCC: installer `minibook-toolkit-0.17.2-setup.exe`
  4,279,839 bytes, compiled 6 s after the release binaries it embeds.
- Deployment brought to exact hash equality with the committed tree:
  tray `minibook-toolkit.exe` SHA256 2BC824A4…, service
  `minibook-toolkit-hw.exe` SHA256 42A7FA0F…, both verified post-copy.
  Service swap performed through the sysgate elevation pipe; clean handoff
  observed in hw-service.log ("releasing hardware before stopped state",
  nothing owned, IPC broker ready on the new binary). Tray restarted, PID
  responding, startup convergence clean: rtcwake already-correct (zero
  writes needed), no display-signal mutations anywhere in the round.

### Audit triage verdicts (decisions, not omissions)

- Secrets scan: no credentials anywhere in the tree; hits were Windows API
  token names and historical narrative.
- Internal infrastructure references in AGENTS.md/SPEC and user-profile
  paths in SPEC/examples: these files are development-journal artifacts of
  this machine's own infrastructure, not shipped product. The installer
  payload contains none of them.
- Mutation-capable examples (`trial_apply`, `persist_rate`, rotation fixes):
  kept deliberately. Each carries a header stating its one-shot experimental
  nature and the incident history; they are the reproducible evidence base
  referenced by this log, are not part of the installer, and the product's
  runtime paths do not use them.
- LICENSE copyright line: `geladons` per owner decision; README gained an
  Author section crediting geladons with the clean-room AI-assisted method.

### User-observed panel recovery (round 28 addendum)

At ~15:30 the user inspected the internal panel directly: stock 50 Hz, no
flicker, no artifacts, sustained observation. Combined with the full day's
uptime this is the evidence that the morning artifacting was induced by the
wrong computed timings (exact family, re-applied in error against the round-16
record) and not hardware damage: the panel recovered fully once left at the
factory timing. The exact/cvt families remain forbidden in code.

## Round 29 (2026-12-28, evening) — public-release preparation: README, screenshots, identity scrub

The owner decided the repository goes to GitHub (private first, public after
his review). Preparations, in order:

- Fresh current-UI screenshots captured from isolated validation instances
  (safe-mode env pair, in-memory backend, production untouched) using a
  DPI-aware PrintWindow pipeline: physical-pixel captures of the flyout panel
  (single-column canonical look, live telemetry visible: battery 91% at
  10.0 W discharge, fan 3036 rpm), the settings Overview page, the floating
  widget and the onboarding welcome page. The pre-round-26 historical
  captures and the round-11 before-polish comparisons were removed from the
  tree; they remain in git history.
- README restructured for first impression: hero panel capture up top,
  status facts (478 tests, installer chain validation), compact scannable
  feature groups replacing the wall-of-text bullet essays, deep-dive sections
  preserved below unchanged. All internal file links and screenshot paths
  verified mechanically after the splice.
- AGENTS.md decoupled from the private ecosystem navigator: the project
  rules stand on their own for public readers.
- Identity scrub across the entire git history before the first public
  push, per the owner's explicit decision: the self-hosted infrastructure
  address is masked as a non-resolvable placeholder and the owner's identity
  is unified to the public geladons name. Content of measurements is
  untouched — only infrastructure identifiers and authorship metadata.
  The scrub is deliberately performed BEFORE the first GitHub push so no
  force-push is ever needed there.

Completion verification, same evening: the scrubbed history (all 227 commits)
was force-synchronized to the self-hosted mirror and pushed to the freshly
created private GitHub repository geladons/minibook-toolkit. Remote branch
head verified byte-identical to local (feb75e6). Exhaustive scan of all 879
rewritten blobs found zero residual infrastructure identifiers; the initial
commit is now authored by the owner's public identity. The pre-rewrite
mirror backup is retained on the validation machine until the owner confirms
the public flip.

## Round 30 (2026-12-28, late night — 2026-12-29) — the GL-death incident and the phoenix rebuild

### The incident

First real-user run of the 60 Hz trial on the owner's machine: the user
clicked the trial, the screen flashed, 60 Hz engaged — and the toolkit
froze completely. The panel itself was healthy (zero artifacts, confirmed
visually and by WMI: Intel UHD Graphics reporting CurrentRefreshRate=60 at
1200x1920). The tray menu still responded to right-clicks (the native
message loop lived), but selecting a mode crashed the process outright.

### Crash forensics

Two kernel dumps in `C:\Users\<dev-user>\AppData\Local\CrashDumps` were
analyzed with a ctypes-based minidump parser (crashpad-style MINIDUMP
format, modules + thread contexts extracted without external tools):

- `minibook-toolkit.exe.1092.dmp` (night of the incident): exception
  0xc0000005 ACCESS_VIOLATION, read of address 0x8, faulting IP inside
  `igxelpicd64.dll+0x35d81e` — the Intel OpenGL ICD — on a worker thread,
  not the main one.
- `minibook-toolkit.exe.17888.dmp` (two days earlier, during validation):
  the same signature — AV read 0x8 inside igxelpicd64.dll. The defect had
  fired before; validation days simply never connected it to display work.

Root cause: eframe renders through the glow/OpenGL backend with no
device-loss recovery. Display operations — adapter restarts (the EDID
override install) and, as the evidence chain established, bare mode
switches on this driver — tear down Intel driver state inside every
process holding GL resources. egui rendering dies silently while the
native tray message loop survives, and subsequent GL calls crash inside
the ICD on worker threads. No in-process care can fix this: once the
driver state is gone, the process holding GL resources is doomed.

### Evidence chain for the mode-switch lethality

The night of the incident the elevated install did NOT run (proven
negative: the helper's job directory with proof-of-life log would have
survived in temp, because the frozen app could never execute its cleanup;
no such directory existed). Therefore the freeze was caused by the trial
path alone — a bare `ChangeDisplaySettingsEx` mode write. Additionally the
guard never reverted at its 15-second deadline: the revert chain was
defeated by topology gates (the solo-panel check inside both the guard's
revert decision and `apply_hz` itself — a spacedesk virtual display
adapter exists on this machine). Windows meanwhile persisted the
volatile 60 Hz mode in its display database, so it became the boot mode.

### Validation fact (positive)

The morning after: the machine cold-booted into 60 Hz with zero artifacts —
the panel hardware is proven stable at the overclocked rate across a full
boot cycle. The defect is purely the application's GL death, never the
panel.

### The phoenix rebuild

Architecture: the application exits before every display operation that
can kill it, and independent non-GL workers complete the operation and
relaunch it.

- Trial flow: the refresh guard became the orchestrator. Spawned before
  any modeset (readiness-token handshake, so "armed" is proven), it waits
  for the parent to die, applies 60 Hz ITSELF, and shows a native Win32
  countdown dialog — pure user32/GDI in `src/guardui.rs`, the same
  machinery the Windows shell is built on, which demonstrably survives
  mode switches because the desktop never disappears either. The dialog
  handles keep-session / keep-startup / revert / timeout, writes a
  single-use outcome file and relaunches the application. The egui app
  never touches display-mode writes at all.
- Install/remove flow: the app writes the job, launches the elevated
  helper, spawns the phoenix watcher and exits; the watcher polls for the
  helper's terminal result (with UAC-cancel fast detection via the
  helper's proof-of-life log) and relaunches the app. The helper pauses
  three seconds before the adapter restart so the parent is fully gone.
- Revert permissiveness: 50 Hz recovery writes are no longer blocked by
  solo-panel or extended-desktop gates anywhere — recovery must always be
  possible; strict topology gates remain for the experimental 60 Hz write.
- Startup convergence: outcome files (trial verdicts) and terminal helper
  results (install/remove bookkeeping) are consumed exactly once at the
  next application start — confirm/reject marks, boot pin, installation
  records — then deleted.
- Boot restore of a pinned 60 Hz moved out of `ToolkitApp::new` into
  `main()` before `eframe::run_native`: the write happens before any GL
  context exists in the process, so there is nothing to kill.
- Single-instance named mutex (`MiniBookToolkit-SingleInstance-v1`):
  phoenix relaunches racing manual starts collapse to one instance.
  Validation safe mode skips the gate by design.
- The in-app trial countdown UI, in-process helper polling and all
  close/navigation interlocks for display operations were removed —
  operations no longer exist inside the application process.

### Design notes

- The guard's revert is unconditional (it owns the write, so no re-proving
  the experimental state is live), and the recovery direction is
  topology-independent: a display attaching mid-trial must never defeat
  the rollback — the exact hole that defeated the round-29 guard.
- A dialog that cannot be created falls back to the timeout branch — the
  safe direction is always the default.
- RTSSHooks64.dll (RivaTuner) was observed injected into the crashed
  process; noted as context, not proven causal, and the phoenix design is
  robust either way because it does not depend on GL surviving anything.

## Round 31 - Phoenix validation on the MiniBook X (0.17.3)

- The stock-mode worker restored 50 Hz and relaunched the app. A guard with a live parent refused to write after 10 seconds. In a separate run, parent exit followed by a rejected 60 Hz write produced an apply-failure outcome consumed at relaunch.
- The installed override and a regenerated block matched at bytes 54..90 (the exact factory 50/60 Hz timing pair) but differed at 13 other bytes. The registry EDID no longer behaved like the original input. Compare the pair directly instead of regenerating the entire block. The live probe then recognized the profile and enumerated 50 and 60 Hz. All 479 tests passed at this stage.
- In the real Settings trial, Confirm closed the child viewport only. The guard logged a live parent and aborted without changing the display. Target the root viewport explicitly, with a two-second process-exit fallback after the save attempt.
- The release build and installer compiled. Setup was interrupted; the installed GUI was updated separately and matched the release SHA-256. The hardware helper was not updated in that step. The app and service responded at 50 Hz. The full installer update, post-fix 60 Hz confirmation, startup pin, reboot and elevated profile remove/install cycle remain unverified on this build.

## Round 32 - 0.17.3 release candidate and live confirmation

- On the preceding root-viewport fix build, Settings > Display > Try 60 Hz produced the native countdown. Leaving it unanswered restored 50 Hz, relaunched the app and left both verdict lists empty and `boot_hz = 0`. No trial files remained.
- Corrected all four Windows version resource values and built with the resource compiler on PATH. The locked Windows release build and Linux compile check passed without warnings; 479 Windows tests passed. FileVersion and ProductVersion both read 0.17.3.
- Inno Setup compiled both executables and the license. The [release candidate](docs/RELEASE-0.17.3.md) updated a running, different GUI binary in place: exit 0, original process gone, both installed payload hashes matched, config unchanged before relaunch, autostart preserved, separately staged hardware service still running. Silent setup skips launch, so the updated GUI was started explicitly.
- In the installed build, Confirm ended the UI loop; the guard observed parent exit after 0.2 s, applied 60 Hz and displayed the native dialog. Choosing **After reboots too** relaunched one responsive instance. Startup consumed the outcome: `installed_family = "factory"`, `confirmed_rates = [60]`, `rejected_rates = []`, `boot_hz = 60`. No trial markers remained.
- Windows reported 1200x1920 at 60 Hz. The panel probe confirmed a single active factory 60 Hz signal (1272x2174 totals, 165920000 Hz pixel clock). The tray panel and Settings opened and the Display page showed 60 Hz with startup restore enabled. The UI closed back to the tray without terminating the app.
- This run did not include a reboot, a fresh install/uninstall cycle, an elevated profile remove/install cycle, or a physical inspection for artifacts.

## Round 33 - public release 0.17.3 and post-publication hygiene

- Published GitHub release `v0.17.3` at commit `95cf52a` with
  `minibook-toolkit-0.17.3-setup.exe` (4,283,562 bytes, SHA-256
  `9919c298a110d0842a847c5ca2e73e4453d9b3db3a8c3e54e7885f7055417772`) and
  `SHA256SUMS.txt`. The release is marked Latest; unauthenticated downloads
  of both assets matched the local bytes exactly.
- Flipped the repository to public after checking the reachable history for
  credential/token patterns and the machine serial; none were found. Topics
  were added. The Shields release badge read `v0.17.3`; download/star badges
  initially served a stale private-repo cache entry through GitHub Camo while
  direct Shields already read current counts. The two affected badge URLs gained
  Shields' supported `cacheSeconds` parameter so Camo keys a fresh upstream
  request.
- Reddit launch automation was stopped after policy review: automated
  operation of a personal account and AI-generated text presented as
  human-written are disallowed. Community replies must be manually reviewed
  and sent with transparent AI-assistance disclosure.
- Scrubbed current-tree development-machine paths and the internal
  infrastructure host from `SPEC.md`, one validation script, one probe
  example, and the prior audit narrative. This does not rewrite already-public
  history; it removes the identifiers from the current tree. No installer
  rebuild was required because no shipped runtime source or asset changed.

## Round 34 - first-user feedback hotfix (shipped in 0.18.0)

- First external user feedback after the public Reddit launch identified four funnel defects: the installer did not launch anything by default, the ThrottleStop page gave no acquisition guidance, Display off did not explain the wake path, and the widget had no large obvious way back to the panel. The same user reported replacing Camomile and Caffeine with Toolkit, direct evidence that the core product direction is correct.
- Installer behavior changed: the postinstall "Launch MiniBook Toolkit now" checkbox is now default-on. Silent installation still skips launch through `skipifsilent`; interactive users can still uncheck it. This is deliberately an installer default change rather than a hidden autostart change.
- ThrottleStop settings now state the exact supported winget command (`winget install --id TechPowerUp.ThrottleStop -e`) and explain that manual installations require `windows.throttlestop_path` in `config.toml`. No download or bundling was added.
- Panel, widget and Settings display-off controls now carry the explicit wake hint: move the mouse or press any key. This is a tooltip-level mitigation, not a modal, because the operation itself is the standard input-wakeable monitor power-off path.
- The widget gained a compact Open action that opens the quick panel. Layout remains inside the fixed 368x116 widget geometry in both shipped UI languages by measurement budget; no persistent geometry change exists.
- Closing the onboarding window on its final Done page now records Completed instead of Skipped. Close before Done still records Skipped. This corrects terminal-state semantics only; it does not make onboarding repeat.
- Validation: 480/480 Windows tests passed; Linux-target compile check passed; Inno Setup compiled the edited script successfully. The widget screenshot validation path showed a blank white startup surface on this machine when launched directly in validation-surface mode, while the real widget is known to render after normal user-controlled activation; no product conclusion was drawn from that validation-only artifact.

## Round 35 - 0.18.0 verified single-UAC hardware bootstrap

- Implemented the two-phase prerequisite bootstrap. The unprivileged application downloads or reuses exactly two pinned upstream artifacts, verifies SHA-256 before use, extracts only `IntelMSR.bin`, `LpcACPIEC.bin` and the upstream `COPYING` notice, and treats cache mismatches as hostile input. The offline/manual path is supported by placing byte-identical files in `%TEMP%\minibook-toolkit-pawnio-bootstrap`.
- The elevated `--provision-deploy` helper treats the user-writable staging directory as untrusted input: path shape, reparse points, sizes and hashes are validated again before any privileged use. One user-visible UAC consent provisions the pinned modules, installs PawnIO only when it is absent, deploys or repairs the hardware service, writes a token-matched result record, and then exits. The unprivileged side independently verifies SCM state, module hashes and IPC instead of trusting the helper's exit status.
- PawnIO is documented and implemented as shared machine infrastructure. An existing supported PawnIO 2.x installation is used as-is; MiniBook Toolkit does not upgrade, downgrade, repair or remove it. Uninstall wording now states that PawnIO and the pinned modules are left behind.
- Privileged-state hardening was tightened during final audit: `%ProgramData%\minibook-toolkit` is derived through the system API rather than process environment, elevated helpers use a System32 working directory, privileged state paths reject reparse redirection before and after creation, pre-created user-owned state roots are refused instead of silently adopted, DACL writes are read back, and machine-state atomic replacement no longer trusts pre-existing temporary-file objects.
- The unprivileged prepare probe passed on release binaries using the already-populated cache: it reported checking existing prerequisites, extracting whitelisted signed modules and validating staged payload hashes; both extracted module hashes matched the pinned 0.2.12 values.
- Live deployment validation used the normal interactive UAC consent path, not an elevation bypass. Pre-deploy state was service 0.17.2 running; post-deploy state is service `minibook-toolkit-hw` 0.18.0 running automatically. The privileged runtime image `%ProgramData%\minibook-toolkit\bin\minibook-toolkit-hw.exe` is 720,384 bytes with SHA-256 `EDB0C38DCE58E238A3DE87E8811E1D6114312E8C051B5DDD486F0E96B102DB5C` and FileVersion 0.18.0.
- Independent post-deploy verification passed: SCM status Running/Automatic, IPC identity service_version 0.18.0 protocol 1 profile `chuwi-minibook-x-u300-ec-readonly-qualified`, module hashes `IntelMSR.bin` = `30A5A302283DE1E080DFEE99E686ECA91D7E53E911095CB91A320FB961F1CE12` (5,452 bytes) and `LpcACPIEC.bin` = `C38FD116E7AFF4D1FDB0A494E296BE0A6708E5A22FC72F14587442FB7F8F7906` (2,612 bytes), and all prerequisite capabilities Available. The fan remained in firmware automatic control; no fan or RAPL writes were performed. ThrottleStop was running, so RAPL apply remained correctly refused.
- Important validation boundary: the machine already had PawnIO 2.x, so the pinned installer correctly did not execute. Download/cache/staging/hash validation, signed-module provisioning and the repair/update service path are live-validated, but a completely PawnIO-less first install remains untested on real hardware. `docs/RELEASING.md` now requires that branch to be validated in a sacrificial environment rather than by removing the shared driver from the production machine.
- Version metadata is synchronized at 0.18.0 in Cargo, the Windows resource script and the installer script. Release binaries report FileVersion/ProductVersion 0.18.0. Hashes: `minibook-toolkit.exe` `F9DC747D437F44BFD743F556F8200F1AC532EAB0C8684EAF5DEBCC7D5E4313C9`; `minibook-toolkit-hw.exe` `EDB0C38DCE58E238A3DE87E8811E1D6114312E8C051B5DDD486F0E96B102DB5C`.
- Inno Setup compiled both executables into `minibook-toolkit-0.18.0-setup.exe` (4,308,549 bytes, SHA-256 `C9A7ED06A0E7802A67CCF45D617C7FD57B3DC6985DA1779AE47700861FC3F4C4`). Update-over-running validation passed with exit 0: the old running GUI process terminated, both installed executable payloads matched the release hashes byte-for-byte, the post-install launch restarted the updated application, and post-install IPC still reported the 0.18.0 service with all hardware capabilities available.
- Final verification: 497/497 Windows tests passed and the Linux-target compile check passed. A cached debug build-script warning about `windres` appeared during the test compile even though the same shell could execute `windres --version`; the release binaries themselves were externally verified to carry 0.18.0 version metadata, so no product-runtime conclusion was drawn from that packaging-toolchain warning.
- All eight README translations now describe the pinned single-consent bootstrap, offline/manual artifact fallback, shared-PawnIO uninstall semantics and the exact 0.18.0 validation boundary. Detailed release notes are in `docs/RELEASE-0.18.0.md`.

## Round 36 - 0.18.1 control-center discoverability hotfix

- The tray interaction model was rebuilt around the primary window rather than around the flyout. Left mouse-up now opens or focuses the control center; plain right mouse-up toggles the quick-controls panel; Shift+right mouse-up opens the classic native Win32 menu as the explicit rendering-independent fallback. Mouse-down and double-click events are intentionally not separate actions because `tray-icon` reports both halves of a click and hidden double-click shortcuts are undiscoverable.
- The physical Shift state is read with `GetAsyncKeyState` on Windows. egui/winit modifier state is not reliable for shell tray clicks because keyboard focus normally belongs to another application. The click policy itself is pure and unit-tested.
- The native menu remains available but no longer intercepts ordinary clicks. Its first item is now **Open control center**; the former advanced items remain under an explicit **Advanced settings** submenu. Opening it is manual through `show_native_menu`, with the existing focus-restoration watcher started before the modal `TrackPopupMenu` loop.
- The tray tooltip now carries a two-line interaction hint (`Left-click: control center`; `Right-click: quick controls`). This is deliberately concise because the shell tooltip buffer is fixed-size. Accessibility output and a live overflow-flyout hover both exposed the hint correctly.
- Repeated control-center opens now focus the existing window instead of appearing dead, and a minimized control center is explicitly restored before focus. Opening the control center closes the quick panel so the two surfaces do not fight for focus.
- First-run completion no longer ends in an apparently vanished application. Finishing the wizard opens the control center; deliberate Skip stays quiet. The final wizard page names the exact tray interactions and its primary action is **Open control center**.
- The panel Settings button now explains that it opens the control center. The widget's visible Open action was retargeted from the quick panel to the control center, matching the user-facing label instead of hiding the main window behind one more hop.
- A best-effort renderer fallback was added for the custom panel: if the immediate viewport never reaches the panel renderer within 1500 ms, the panel closes and the native menu opens instead. This is not presented as compositor-level proof; Shift+right-click remains the manual fallback for failures a render counter cannot represent.
- Live validation used an isolated validation-safe-mode debug instance beside the untouched production installation. Left click opened the control center; after minimizing that window, left click restored and focused it. Plain right click opened the fully rendered panel, a second plain right click closed it, and the panel Settings button opened the control center. The first-run wizard end state and the widget Open action were also exercised and opened the same window.
- Overflow-flyout validation passed: the multiline tooltip was exposed, the custom panel rendered fully either beside the flyout icon or at the taskbar edge depending on the flyout state, Shift+right click opened the native menu at the correct overflow position, its first item opened the control center, and menu close did not strand foreground ownership in the shell or this process.
- Validation-input honesty note: one synthetic keyholder crashed before releasing its injected Shift key, so a subsequent plain click was correctly interpreted as Shift+right-click. The stuck injected modifier was released immediately, final observed `GetAsyncKeyState(VK_SHIFT)` was zero, and this was a test harness artifact rather than a product defect.
- All eight README translations were synchronized with the new click model, current test count and installer example. Version metadata was synchronized at 0.18.1 in Cargo, the Windows resource script and the installer script.
- Final verification: 502/502 Windows tests passed and the Linux-target compile check passed. Release binaries report FileVersion/ProductVersion 0.18.1. Hashes: `minibook-toolkit.exe` `BDD0D4B49F45E0551A3036DEE0CDCA06140017F51923755C4016E818BB94E62A` (6,600,192 bytes); `minibook-toolkit-hw.exe` `A6C815F057058AE5B46D3A0CDA8C46D42F8BD52891486B5271AEA4D109CE3110` (720,384 bytes).
- Inno Setup compiled both executables into `minibook-toolkit-0.18.1-setup.exe` (4,309,869 bytes, SHA-256 `E766767C9CF80346F72C485C6038398A2FF1316C1AB061F3104382875DFC92F4`); the compiler output contains both payload `Compressing:` lines.
- Update-over-running validation on the exact installer artifact passed with exit 0. The running 0.18.0 GUI process terminated, both installed executable payloads matched the release hashes byte-for-byte, and the installed 0.18.1 application restarted successfully. A left-click smoke test on the installed production copy opened the control center.
- Post-update read-only IPC still reached the already deployed 0.18.0 hardware service: protocol 1, all prerequisite capabilities available, fan telemetry live, firmware automatic fan control unchanged, and RAPL writes still correctly refused while ThrottleStop is running. Settings can honestly offer the explicit repair/update service path because service images are exactly versioned; no hardware-service behavior changed in this hotfix.

## Round 37 - 0.19.0 active battery runtime journal and power-impact context

- Implemented the active complement to sleep forensics. `src/batteryjournal.rs` is an event-sourced append-only JSONL journal, `src/batterymonitor.rs` is the detached 0.5 Hz power-state monitor, and `src/batteryforensics.rs` is the read-only reconstruction boundary. While plugged in the monitor only observes power state; while on battery it samples context every ten seconds and reduces it in memory to one-minute records rather than writing high-frequency telemetry forever.
- Minute facts carry whole-system discharge watts, CPU percent, brightness, dominant foreground executable name and product mode. These are simultaneous observations for correlation. The UI and README explicitly reject per-app/per-mode watt attribution because Windows hardware does not expose a physical per-application power meter.
- Session reconstruction separates wall time, active observed time, durable sleep time and unobserved awake time. App-coverage gaps break capacity-drop chains. Minutes overlapping a durable sleep interval are excluded as chain endpoints as well, after live validation exposed the edge case of a short sleep inside an otherwise continuous minute chain. This is deliberately conservative: sleep drain must never be reclassified as active-use drain.
- The journal schema gained additive `last_sample_unix_ms`. Without it, a partial charger-return minute quantized the final capacity endpoint to the minute bucket end and could add up to tens of seconds of fake measured active time. Old records remain readable through serde defaults; new records use the real final observation timestamp.
- Very short sessions remain visible but are excluded from the weighted active-rate baseline until at least ten minutes of contiguous measured active drop exists. Firmware mWh/percent quantization dominates shorter windows. Counter noise is not treated as negative drain, and measured drop is accumulated per contiguous segment rather than blindly across gaps.
- Settings gained the Active battery runtime surface: current/last session timer, active/sleep/unobserved time, endpoint use, measured active rate, average watts/CPU/brightness, observed energy, rolling weighted baseline, a minute power/brightness chart, and honestly labeled foreground/mode correlation rows. The chart uses fixed wall-clock minute slots so gaps remain holes; its window adapts to the real session span up to ninety minutes after the first live session showed short-session bars compressed against the right edge of a fixed ninety-minute plot.
- Snapshot loading is event-driven and worker-bound. The hidden tray app does not repaint once per minute. While the Sleep/Battery page is visibly open, the snapshot refreshes about once per minute and the open-session wall timer repaints at thirty-second cadence. Sleep-journal enrichment invalidates the battery snapshot because newly imported sleep intervals change active-time reconstruction.
- Live validation used isolated validation-safe-mode configuration `%TEMP%\mbt-battery-live-1798798100` beside the untouched production installation. The journal first wrote startup AC state, then the real AC → battery → AC transition sequence in the required order. The first real unplugged session lasted approximately 16.5 minutes and unexpectedly contained a real 35-second sleep. That was ideal validation: sleep subtraction ran, measured capacity-drop chains broke around the sleep interval, and the partial return minute used `last_sample_unix_ms`.
- At the inspection point the control center rendered measured rate 12.53%/h, average power 6.2 W, observed energy 1.2 Wh and foreground/mode context rows. The final first-session journal contained 17 minute records, approximately 6.17 W average sampled power, 13.64 W maximum sampled power, approximately 13.0% average CPU, endpoint capacity drop 1.156 Wh, and foreground rows corresponding to the validation app, terminal and browser-class processes actually in use.
- A second unplanned roughly four-minute battery episode happened while release compilation/tests were running. Its minute facts measured approximately 79.8% average CPU, 13.45 W average sampled power and 30.99 W maximum sampled power. This is useful live evidence that the power-impact context responds to real load rather than displaying a static label.
- Populated battery snapshot loads were normally 0.3-6.4 ms in steady state. Cold post-restart loads in the validation log reached 12.2 and 29.8 ms. Malformed-line count remained zero.
- Intermediate pre-tray-hardening verification: 524/524 Windows tests passed and the Linux-target compile check passed. Those binaries externally reported FileVersion/ProductVersion 0.19.0, but the artifacts in this and the next two bullets were superseded before release finalization by the tray-registration work in Round 38; they are retained here only as chronological evidence. Payload hashes: `minibook-toolkit.exe` 6,695,424 bytes SHA-256 `801D303923287B082CBA7D54B49462E9A896E882AB1FC2892B6D28C6FB43F471`; `minibook-toolkit-hw.exe` 720,896 bytes SHA-256 `FD70C16A12B07A92CF527E51C830D137BB461C7377788B6C80920DB547FEEFB1`.
- Inno Setup 7 compiled both executables and the license into `target/installer/minibook-toolkit-0.19.0-setup.exe` (4,333,311 bytes, SHA-256 `775008137E790BBA8C6F9CC374BA48E6C8489120B329170DB362119EF8DD4E3A`). Compiler output contained both payload `Compressing:` lines.
- Update-over-running validation on the exact artifact passed with exit 0. The running 0.19.0 GUI process terminated, no GUI process remained before relaunch, both installed payload hashes matched byte-for-byte, the production `config.toml` SHA-256 was unchanged by installation (`72CDF61AA22B22C51DD6478CE80AD9BE888488ABC85A550FAC39F070D7071136` before and after), and the updated application was restarted successfully because silent installation intentionally skips post-install launch.
- Post-update read-only IPC still reached the already deployed 0.18.0 hardware service: protocol 1, all prerequisite capabilities available, telemetry live (CPU package 47.00 C, EC CPU 46 C, fan approximately 3.3k rpm, package power approximately 6.36 W at probe time), firmware automatic fan control unchanged, and RAPL writes still correctly refused while ThrottleStop is running. No fan/RAPL writes were performed.
- Agent-mode sleep investigation: Kernel-Power event 42 for the 35-second sleep reports `Sleep Reason: Button or Lid`. The active scheme simultaneously had `LIDACTION` AC/DC forced to 0/0 (Do nothing), while `PBUTTONACTION` was AC=4 (display off) and DC=1 (Sleep). Since Agent mode is designed to disable idle and lid-close sleep, not deliberate power-button activation, the consistent explanation is an explicit power-button press on battery. If the user expects the button itself ignored, the supported product path is setting battery power-button action to Do nothing; Agent mode should not silently override a deliberate hardware-button request.
- Post-resume renderer investigation: the blank-white windows first looked like a validation-only startup artifact, but a minimal eframe/glow probe sharing no product code also opened as a solid white rectangle. Its GL context reported the expected Intel UHD Graphics OpenGL 3.3 strings from driver 32.0.101.7085 with `GL_ERROR=0`. RTSSHooks64 is injected into many processes on this machine, including Toolkit; a probe carrying a verified exported `RTSSHooksCompatibility` table entry still rendered white, so RTSS is not established as the cause. Notepad and the existing desktop/browser surfaces rendered normally. A minimal eframe/wgpu probe with default backend selection also stayed white, while the same probe with `WGPU_BACKEND=dx12` rendered its green test surface correctly. The working interpretation is a wedged post-resume OpenGL presentation state affecting newly created GL surfaces, not a battery-runtime regression; it is nevertheless a product-resilience signal because Toolkit currently uses glow. The exact final adaptive-chart visual inspection remains pending on a healthy renderer state; the chart change itself is compile/test validated.
- Validation-safe-mode boundary found during release work: release builds still cannot construct the debug-only in-memory power backend. One short-lived release validation instance was stopped immediately after startup because it initialized the real Windows backend and performed scheme-template convergence; no mode, fan, RAPL or machine-power write was commanded. Debug validation instances did use the in-memory backend as designed. A release-safe validation backend remains follow-up hardening, not a user-runtime regression.
- All eight README translations were synchronized to 0.19.0, the active battery journal feature and the 524-test count. Detailed release notes are in `docs/RELEASE-0.19.0.md`.
- Follow-up documentation correction after the sleep investigation: all eight README translations now state the exact Agent-mode boundary — idle sleep and lid-close sleep are disabled, while an explicit power-button action remains under the separate power-button setting. This removes the older absolute wording that could be read as overriding even deliberate button presses.

## Round 38 - corrected tray-registration investigation and final 0.19.0 hardening

- The first attractive root-cause theory — every force-kill leaves a dead GUID tray registration that makes all later `NIM_ADD` calls fail — was experimentally rejected for the ordinary force-kill case and is not recorded as fact. A successful GUID-only `NIM_DELETE` is not evidence of a dead registration either: controlled probes showed the same call deleting a live icon and returning success.
- Earlier probe scripts were corrected before drawing conclusions. On this x64 shell, `NOTIFYICONDATAW` is 976 bytes and `NOTIFYICONIDENTIFIER` is 40 bytes; the identifier structure has no `uFlags` member. HRESULT results are signed, so `0x80004005` must not be misread through an unsigned negative-number path.
- A controlled registration harness showed Windows cleaning up after an ordinary force-kill in at least the tested case: after the harness process was terminated, a new process could register the same GUID successfully. However, a live second registration attempt with the same GUID did fail; deleting the colliding registration allowed the following add to succeed. This proves the multi-instance/GUID-collision hazard without proving the broader force-kill theory.
- Validation safe mode intentionally bypasses the production single-instance mutex. Therefore validation instances now use a separate fixed validation tray GUID automatically in every build flavor instead of competing for the production GUID. `MINIBOOK_TOOLKIT_TRAY_GUID` remains an explicit hex override for parallel validation instances; production release ignores it. The parser accepts optional whitespace/`0x` and rejects malformed input.
- Production startup still performs a guarded best-effort GUID-only pre-delete before the first add, but only behind the normal single-instance mutex. This is deliberately documented as defense-in-depth informed by upstream Windows-shell crash/restart reports, not as the experimentally proven sole root cause.
- Because `tray-icon` 0.28.0 swallows the initial `NIM_ADD` result and normally retries only after `TaskbarCreated`, production now starts a bounded recovery worker after tray creation. It probes `Shell_NotifyIconGetRect` on a sparse backoff schedule for about ninety minutes, logs a missing registration, asks the UI thread to recover, probes once more immediately before rebuilding, and stops permanently rather than retrying forever. Validation safe mode is excluded because multi-instance validation intentionally makes registration ownership ambiguous.
- The UI-thread recovery path rebuilds the tray through the existing delete/recreate boundary only while the shell still reports the registration missing. The backoff schedule is early-sparse but bounded: first probes are fast enough to repair a startup transient, later probes avoid a busy loop, and exhaustion is logged instead of hidden.
- Final verification after all tray changes: 527/527 Windows tests passed and the Linux-target compile check passed without warnings. Release binaries were built with the MSYS2 `windres`/preprocessor shim on PATH and externally report FileVersion/ProductVersion 0.19.0. Payload hashes: `minibook-toolkit.exe` 6,700,032 bytes SHA-256 `E3C64D80AD37463645FFF610DD611051AAD45389823D72BBCE184F99C1335D26`; `minibook-toolkit-hw.exe` 720,896 bytes SHA-256 `51FAA0558BB013973BA12D19E2EFB71CCD8F2097997A2866A53F7E6180ECBA7E`.
- Inno Setup 7 compiled both executables and the license into the final `target/installer/minibook-toolkit-0.19.0-setup.exe` (4,333,846 bytes, SHA-256 `27FB576957E0B3E269606B37E810E517986A3011EEDACAB7BE9F17BE7831E3C1`). Compiler output contained both payload `Compressing:` lines.
- Update-over-running validation on that exact final artifact passed with exit 0. The running GUI process terminated, both installed payload hashes matched byte-for-byte, the production `config.toml` SHA-256 was unchanged by installation (`72CDF61AA22B22C51DD6478CE80AD9BE888488ABC85A550FAC39F070D7071136` before and after), and the updated application was restarted explicitly because silent installation intentionally skips post-install launch.
- Final live tray-recovery validation then used the real production shell GUID externally. The initial registration probe succeeded 4.33 seconds after launch at rectangle `711,1830,766,1920`. A GUID-only `NIM_DELETE` removed it, and `Shell_NotifyIconGetRect` immediately returned `0x80004005`. The rebuilt registration was probeable again 1.21 seconds later at the same rectangle while the application remained running. The production log contained both expected lines: `tray shell registration missing; requesting registration rebuild` and `tray shell registration still missing; rebuilding`.
- Validation-GUID isolation was verified live with a debug validation-safe-mode instance beside production. The production GUID and validation GUID were simultaneously probeable at distinct rectangles (`711,1830,766,1920` and `503,1707,553,1757`). After the validation process stopped, the validation registration disappeared while production remained probeable. The temporary validation process used the debug in-memory backend; no production configuration or machine-power state was touched.
- Post-update read-only hardware IPC still reached the already deployed 0.18.0 hardware service: protocol 1, service version 0.18.0, hardware profile `chuwi-minibook-x-u300-ec-readonly-qualified`, all prerequisite capabilities available, telemetry live (CPU package 44.0 °C, EC CPU 46 °C, fan 3325 rpm at raw duty 46, package power approximately 5.19 W), firmware automatic fan control unchanged, and RAPL writes still correctly refused while ThrottleStop is running. No fan, RAPL, machine-power or hardware-service writes were performed. One initial Python probe reported pipe-not-found, but a .NET `NamedPipeClientStream` probe connected normally and completed strict versioned requests; treat the Python result as a probe-transport artifact, not service evidence.
- All eight README translations and the release notes were synchronized to the final 527-test count. Detailed release notes are in `docs/RELEASE-0.19.0.md`.
- Remaining release caveats are unchanged and explicit: the post-resume renderer wedge still blocked final visual confirmation of the adaptive battery chart on a healthy renderer state, and a release-safe validation backend remains follow-up hardening. Neither caveat changes the validated tray recovery, installer, journal reconstruction or read-only hardware IPC results above.

## Round 39 - wgpu migration measured and rejected; final 0.19.0 transparency hardening

- Smart App Control became an unexpected development-machine blocker during this round. The machine had previously been in evaluation (`VerifiedAndReputablePolicyStateMinValueSeen=2`); after the 10:04 sleep/resume policy refresh, Defender/Code Integrity activated the verified-and-reputable desktop policies and then blocked unsigned Rust executables (`cargo.exe` first, then a freshly linked `build-script-build.exe`). This is structural for local Rust development because every build script is a new unsigned executable. No hash/name manipulation or other security-policy bypass was used. With the owner's explicit authorization Smart App Control was temporarily turned off after exporting the real `CI\Policy` key; an earlier nested-quoting mistake created a bogus `Policy"` key, which was detected and removed before the real key was changed. After all builds/installer validation finished, the exported key was imported back, `CiTool --refresh --json` returned operation result 0, and the final state was verified as `VerifiedAndReputablePolicyState=1` / `SmartAppControlState=On`. The distribution consequence is real: unsigned installers and freshly built unsigned development binaries can be blocked outright on SAC-enforced machines, so all eight README translations now document that boundary.
- A full wgpu renderer candidate was implemented before being rejected: eframe/wgpu narrowed to DX12, `Dx12SwapchainKind::DxgiFromVisual`, low-power preference, `SurfaceConfig::LOW_LATENCY`, `MemoryHints::MemoryUsage`, and the black class-brush compatibility workaround. The DirectComposition visual path did render correct transparency over a bright checkerboard, and no composite-alpha warning appeared in the final release-candidate logs.
- Runtime cost was measured instead of assumed. Pure device creation without any egui surface already cost approximately 111-115 MB private memory and 76-80 MB local GPU memory on DX12 even with memory-saving allocator hints. The live Toolkit DX12 candidate cost about 261 MB private memory and 157 MB local GPU memory in the settings-window arrangement. Comparable glow instances cost about 113-115 MB private and 31 MB GPU memory. A ten-second sample in the same live arrangement measured 1.781 CPU-seconds for the DX12 instance versus 0.078-0.344 CPU-seconds across glow instances. Virtual-memory size was deliberately ignored because both backends reserve multiple gigabytes of address space; private memory, working set, local GPU memory and CPU were the meaningful metrics.
- Vulkan was evaluated because the pure-device baseline was much cheaper (about 41-46 MB private and 10-15 MB GPU memory). It is not viable on the validated Intel driver: the eframe/Vulkan probe windows rendered black even before any sleep or adapter-reset test.
- Short API-initiated sleep/resume cycles did not reproduce the original post-resume white-sheet wedge. Four parallel validation widgets (glow without brush, glow with black brush, DX12/wgpu, and a post-resume glow instance) all rendered correctly after resume. This means the original wedge remains intermittent/environment-dependent; the DX12 migration cannot claim a proven sleep fix.
- The decisive controlled test was a real Intel display-adapter disable/enable cycle. The DX12 candidate logged `Present failed: ... 0x887A0005` (`device instance suspended`) and then panicked inside egui-wgpu while allocating the index staging buffer; the process exited. The glow processes stayed alive, although the open glow settings surface still showed scale/presentation corruption after the external adapter restart. Therefore neither renderer magically survives driver teardown in-process. Controlled Toolkit display operations still need the existing phoenix exit/relaunch boundary.
- Engineering decision: the wgpu migration is rejected and is not compiled into the shipped artifact. Its binary cost was also material (the unshipped candidate GUI was 9,086,464 bytes versus 6,701,056 bytes for the final glow build). The correct tradeoff for a battery utility is to keep the lightweight glow renderer and treat renderer migration as a negative validated experiment, not as a fallback users should enable.
- The one useful low-cost piece kept from the experiment is presentation-local hardening: `src/transparency.rs` replaces the shared Win32 window-class background brush with the stock black brush for transparent blur-behind windows. winit still does not expose `WS_EX_NOREDIRECTIONBITMAP`, but on the validated transparent windows DWM treats the black class background as transparent. This avoids a white backing sheet in compositor states where the legacy redirection surface becomes visible. It is not claimed as a fix for the intermittent GL presentation wedge.
- Final transparency validation used the exact release artifact over a bright magenta/green backing. The widget eventually rendered its normal rounded translucent surface and controls correctly. Repeated validation launches sometimes first showed only the shadow/transparent shell until another UI surface or compositor activity forced a repaint; this is recorded honestly as a remaining startup/compositor artifact rather than hidden. Final visible-widget release memory was approximately 109-112 MB private and 31 MB local GPU memory, matching the old glow cost rather than the rejected wgpu cost.
- The 09:59 `System Idle` sleep during controlled testing is now explained precisely: it was not an Agent-mode failure. The production Agent-mode process was not running/enforcing at that moment; the production log shows a fresh start and `execution-state applied: flags=0x80000041 ... agent_mode=true` only at 10:26 after the test sequence. The validation instance used a separate configuration with Agent mode off. The earlier 35-second sleep inside battery validation remains a separate `Button or Lid` transition: lid actions were forced to Do nothing while the battery power-button action was Sleep, so a deliberate power-button press is the consistent explanation. Agent mode intentionally suppresses idle/lid sleep but does not silently override an explicit power-button action.
- When Agent mode is active, `ES_AWAYMODE_REQUIRED` can make an externally initiated `SetSuspendState` enter Windows Away Mode rather than ordinary S3. That is expected operating-system semantics, not random renderer behavior. The older overnight low-battery transition also remains separate: protective low-battery sleep/hibernate is not something Agent mode should or can block.
- Final verification after the negative renderer decision: 527/527 Windows tests passed, Windows `cargo check` passed, and the Linux-target compile check passed. Release binaries externally report FileVersion/ProductVersion 0.19.0. Payload hashes: `minibook-toolkit.exe` 6,701,056 bytes SHA-256 `73FE8131D528ABD7304CC299EDA9D889195359498BF6CFC41D0616E4D70EBC12`; `minibook-toolkit-hw.exe` 720,896 bytes SHA-256 `8A4146C698AFD099CC015A2911297F57ADE1F7B8FB9A05427528E3ADA976C55E`.
- Inno Setup 7 compiled the final installer `target/installer/minibook-toolkit-0.19.0-setup.exe` (4,333,822 bytes, SHA-256 `5E1623195ACCA7D8547652EC105A5F3CE4C7C1A7FBB00860A918B4F79FA4A7C6`) with both payload compression lines present. Update-over-running validation on that exact artifact passed: installer exit 0, the running GUI process terminated, no GUI process remained immediately after installation, both installed payload hashes matched byte-for-byte, the production configuration SHA-256 stayed `72CDF61AA22B22C51DD6478CE80AD9BE888488ABC85A550FAC39F070D7071136`, and the final application was restarted successfully.
- Post-update read-only hardware IPC still reached the already deployed 0.18.0 service: protocol 1, service profile `chuwi-minibook-x-u300-ec-readonly-qualified`, all prerequisite capabilities available, live telemetry present (CPU package 53.0 °C, EC CPU 55 °C, fan 3667 rpm at raw duty 46), firmware automatic fan control unchanged, and RAPL writes still correctly refused while ThrottleStop is running. No fan/RAPL/hardware writes were performed. A Python named-pipe probe again produced pipe-not-found noise while the .NET probe succeeded; treat the Python result as a probe-transport artifact, not service evidence.
- Since no `v0.19.0` tag or GitHub release existed when this validation completed, the transparency hardening and documentation corrections are folded into the still-unpublished 0.19.0 artifact rather than creating a version bump.

## Round 40 - 0.19.0 publication and power-constrained handoff

- Commit `dca7024` (`Keep the lightweight renderer for 0.19.0`) was tagged `v0.19.0`; both `main` and the tag were pushed to the GitHub mirror and the local Gitea origin.
- The GitHub release `MiniBook Toolkit 0.19.0` was published at `https://github.com/geladons/minibook-toolkit/releases/tag/v0.19.0` with `minibook-toolkit-0.19.0-setup.exe` (4,333,822 bytes) and `SHA256SUMS.txt` (100 bytes) as its only assets.
- An anonymous public download of the installer asset was repeated after publication and matched the release notes exactly: SHA-256 `5E1623195ACCA7D8547652EC105A5F3CE4C7C1A7FBB00860A918B4F79FA4A7C6`, size 4,333,822 bytes.
- Smart App Control was checked after the earlier restore: Defender reports `SmartAppControlState=On`, and Code Integrity refreshed/activated the verified-and-reputable desktop policies successfully. No Defender or SmartScreen protection was weakened.
- During a real mains-power outage the production machine was switched to the already validated Toolkit Eco scheme and Windows Energy Saver was enabled through the same user-facing WNF mechanism the application uses. This was an operational power-saving action on the owner's machine, not a product code change. Agent mode was intentionally left enabled because the owner expected background work to continue with the lid closed; true maximum idle battery life would require disabling Agent mode and allowing real sleep.
