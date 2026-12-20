use crate::mode::Mode;
use std::process::Command;

/// Run an optional user hook after the operating-system power mode has already
/// changed. The hook is intentionally a shell command: OEM tools, ThrottleStop,
/// fan curves and other machine-specific integrations are outside the clean-room core.
pub fn run_for_mode(hooks: &crate::config::Hooks, mode: Mode) -> Result<(), String> {
    let command = match mode {
        Mode::Eco => hooks.on_eco.trim(),
        Mode::Normal => hooks.on_normal.trim(),
        Mode::Max => hooks.on_max.trim(),
    };
    if command.is_empty() {
        return Ok(());
    }

    #[cfg(windows)]
    let spawn_result = Command::new("cmd.exe").args(["/C", command]).spawn();
    #[cfg(not(windows))]
    let spawn_result = Command::new("/bin/sh").args(["-c", command]).spawn();

    spawn_result
        .map(|_child| ())
        .map_err(|err| format!("failed to start {mode} hook {command:?}: {err}"))
}
