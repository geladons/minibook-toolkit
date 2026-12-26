//! Refresh-trial watchdog — the independent rollback path.
//!
//! The guard is a detached copy of this same binary running in a hidden CLI
//! mode, spawned BEFORE any experimental refresh rate is applied. It knows
//! exactly one fact — the stock mode to restore — and exactly one question —
//! did a keep-file appear before the deadline. Everything else follows:
//!
//! - user confirms → the app writes the keep-file → guard exits quietly
//! - user reverts manually → the app writes the keep-file → guard exits
//! - user does nothing (artifacts, confusion, walked away) → deadline
//!   passes → guard restores the stock mode
//! - the settings app crashes or is killed mid-trial → nobody writes the
//!   keep-file → guard restores the stock mode
//! - the machine hard-crashes → the volatile mode does not survive the
//!   reboot at all (see displayctl), so the guard is not even needed
//!
//! The guard performs no other I/O: no config, no logging infrastructure,
//! no tray, no GUI. Its failure surface is intentionally microscopic.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

pub fn guard_cli_arg() -> &'static str {
    "--refresh-guard"
}

/// How long the trial lasts before the guard restores the stock mode.
/// Matches the Windows-native "keep these display settings?" window the
/// user asked for: long enough to judge the picture, short enough that a
/// striped screen never strands anyone.
pub const TRIAL_TIMEOUT: Duration = Duration::from_secs(15);

/// CLI contract: `--refresh-guard <restore_hz> <timeout_ms> <keep_file>`.
/// Returns the process exit code. This runs before any app startup in
/// main.rs, exactly like the elevated helper entry points.
pub fn run_guard_cli(args: &[String]) -> i32 {
    if args.len() != 5 {
        return 2;
    }
    let restore_hz: u32 = match args[2].parse() {
        Ok(v) => v,
        Err(_) => return 2,
    };
    let timeout_ms: u64 = match args[3].parse() {
        Ok(v) => v,
        Err(_) => return 2,
    };
    let keep_file = PathBuf::from(&args[4]);

    let deadline = Instant::now() + Duration::from_millis(timeout_ms);
    loop {
        if keep_file.exists() {
            // The app handled the outcome — confirmed or manually reverted.
            return 0;
        }
        if Instant::now() >= deadline {
            #[cfg(windows)]
            {
                match crate::displayctl::revert_to_hz(restore_hz) {
                    Ok(()) => return 0,
                    Err(_) => return 3,
                }
            }
            #[cfg(not(windows))]
            {
                let _ = restore_hz;
                return 0;
            }
        }
        std::thread::sleep(Duration::from_millis(200));
    }
}

/// Spawn the detached guard for a trial. Must be called BEFORE applying the
/// experimental mode — the ordering is the whole point: if apply_hz panics,
/// crashes the process or freezes the desktop, the guard is already alive
/// and counting.
///
/// CALLER CONSTRAINT: this re-executes the current binary, so it only works
/// from the real application binary — the one whose main() routes the guard
/// CLI before app startup. Examples and test harnesses must never call this:
/// their binary would re-run its own main instead of the guard, and if that
/// main spawns guards itself the recursion never terminates (measured the
/// hard way in the round-16 smoke test — linear self-replication until
/// killed).
pub fn spawn_guard(restore_hz: u32, keep_file: &Path) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| format!("current_exe: {e}"))?;
    let mut cmd = Command::new(exe);
    cmd.arg(guard_cli_arg())
        .arg(restore_hz.to_string())
        .arg(TRIAL_TIMEOUT.as_millis().to_string())
        .arg(keep_file);
    // Detach fully: the guard must not die with the parent console or be
    // visible in the taskbar. CREATE_NO_WINDOW + DETACHED_PROCESS.
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        const DETACHED_PROCESS: u32 = 0x0000_0008;
        cmd.creation_flags(CREATE_NO_WINDOW | DETACHED_PROCESS);
    }
    cmd.stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    cmd.spawn()
        .map_err(|e| format!("failed to spawn refresh guard: {e}"))?;
    Ok(())
}

/// Neutralize the guard: the trial outcome was handled by the app, so the
/// watchdog must stand down. Idempotent and intentionally trivial — the
/// guard checks for file existence, nothing more.
pub fn neutralize_guard(keep_file: &Path) {
    let _ = std::fs::write(keep_file, b"done");
}

/// Clean up trial artifacts once everything is settled.
pub fn cleanup_keep_file(keep_file: &Path) {
    let _ = std::fs::remove_file(keep_file);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trial_timeout_matches_windows_native_window() {
        // The user asked for the Windows-native 10-15 second confirmation
        // window. We take the top of that range: artifacts on this panel
        // are visually obvious within a second, so the extra time only
        // helps people with genuinely working screens judge them calmly.
        assert_eq!(TRIAL_TIMEOUT, Duration::from_secs(15));
    }
}
