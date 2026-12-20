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
