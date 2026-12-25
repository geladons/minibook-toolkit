//! Build script: Windows version-resource embedding (validation defect D11).
//!
//! Rounds 1-5 shipped an executable with no VERSIONINFO at all — properties
//! showed nothing, and enterprise/consumer tooling could not identify the
//! binary. The resource is compiled from `minibook-toolkit.rc` by the embed-resource
//! crate, which uses `windres` on the GNU target (part of the same MSYS2
//! binutils the linker already requires) and `rc.exe` on MSVC.
//!
//! Deliberate failure policy: if the resource compiler is unavailable the
//! build still succeeds — version metadata is packaging polish, never worth
//! breaking the build. The warning is printed into cargo's output instead.

fn main() {
    // Only Windows targets carry VERSIONINFO resources; other platforms ignore
    // this build script entirely.
    if std::env::var("CARGO_CFG_WINDOWS").is_err() {
        return;
    }
    println!("cargo:rerun-if-changed=minibook-toolkit.rc");

    // Probe the resource compiler first: on GNU `windres` must be on PATH
    // (it ships with the same MSYS2 binutils as `as`/`ld`), on MSVC `rc.exe`
    // comes with the Windows SDK. embed-resource panics on failure, so the
    // probe is what turns a hard build error into a documented degradation.
    //
    // GNU windres additionally needs a C preprocessor for EVERY input, even a
    // macro-free one (it shells out to `gcc -E` unconditionally — measured on
    // binutils 2.45). Machines without a C compiler use the passthrough shim
    // compiled by scripts/setup-windows-build.ps1 into target/tools/rcpp-shim;
    // see scripts/rcpp-shim.rs for the measured invocation contract.
    let target_env = std::env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
    let probe = if target_env == "gnu" { "windres" } else { "rc" };
    let probe_ok = std::process::Command::new(probe)
        .arg("--version")
        .output()
        .map(|output| output.status.success())
        .unwrap_or(false);
    if !probe_ok {
        println!(
            "cargo:warning=resource compiler '{probe}' not found on PATH; building without version metadata (D11 degradation, documented)"
        );
        return;
    }

    // CompilationResult is an enum; `Failed` means windres ran but lost
    // (classically: no usable preprocessor on PATH — GNU windres shells out
    // to `gcc -E` unconditionally). Silence is the worst outcome here, so
    // any non-Ok result becomes a visible cargo warning while the build
    // itself still succeeds, as designed.
    match embed_resource::compile("minibook-toolkit.rc", embed_resource::NONE) {
        embed_resource::CompilationResult::Ok | embed_resource::CompilationResult::NotWindows => {}
        other => {
            println!(
                "cargo:warning=version resource not embedded ({other}); building without version metadata. On the GNU target windres needs a preprocessor — run scripts/setup-windows-build.ps1 and put target/tools/rcpp-shim on PATH (D11 degradation, documented)"
            );
        }
    }
}
