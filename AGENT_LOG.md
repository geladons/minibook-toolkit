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

This section is completed with exact final measurements below; entries marked pending were not yet facts when the surrounding design notes were written.

- `cargo check` on Windows GNU: success after fixing a tray menu reference-type compile error. PowerShell reported exit-code noise because cargo writes progress to stderr, but rustc output ended with `Finished`.
- Windows release build: pending final confirmation.
- Linux `cargo check --target x86_64-unknown-linux-gnu`: pending.
- Unit tests: pending.
- Runtime tray/menu/widget validation: pending.
- Binary size and idle RAM/CPU measurements: pending.
- Final Eco-vs-Max acceptance measurement: pending.
- Autostart registry entry: pending final runtime verification.
- Full reboot/relogin autostart test: not performed unless updated here.

## Deviations and known limitations

- No driver/MSR/service implementation was added; this follows the spec rather than being a deviation.
- Detection of non-`PowerMode *` pre-existing schemes is heuristic for display only.
- Linux runtime behavior is not hardware-tested in this workspace.
- No reboot was performed during development unless the validation section above is updated.
