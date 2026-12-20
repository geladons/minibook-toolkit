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
    let mut process = Command::new("cmd.exe");
    #[cfg(windows)]
    process.args(["/C", command]);
    #[cfg(not(windows))]
    let mut process = Command::new("/bin/sh");
    #[cfg(not(windows))]
    process.args(["-c", command]);

    crate::process::hide_console_window(&mut process);
    let spawn_result = process.spawn();

    spawn_result
        .map(|_child| ())
        .map_err(|err| format!("failed to start {mode} hook {command:?}: {err}"))
}
