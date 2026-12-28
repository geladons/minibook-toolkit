//! Refresh-trial watchdog — the independent rollback path.
//!
//! The guard is a detached copy of this same binary running in a hidden CLI
//! mode, spawned BEFORE any experimental refresh rate is applied. It knows
//! exactly one fact — the stock mode to restore — and exactly one question —
//! did a keep-file appear before the deadline. Everything else follows:
//!
//! - user confirms → the app writes the keep-file → guard sees it, deletes
//!   it itself, and exits quietly
//! - user reverts manually → same marker path → guard exits
//! - user does nothing (artifacts, confusion, walked away) → deadline
//!   passes → guard restores the stock mode
//! - the settings app crashes or is killed mid-trial → nobody writes the
//!   keep-file → guard restores the stock mode
//!
//! The keep-file protocol is one-directional on purpose: the caller WRITES
//! the marker and never deletes it; the guard CONSUMES it. Deleting from
//! the caller side raced the guard's poll — a marker that existed for only
//! a fraction of a polling interval could be missed entirely, letting a
//! confirmed trial get reverted at the deadline. Once written, the marker
//! survives until the guard removes it (or the temp directory does).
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

/// Process-unique id for keep markers and helper job dirs. Process-global
/// so a marker name is never reused across settings-window recreation.
pub fn next_id() -> u64 {
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

/// The canonical keep-marker path for a trial: a DIRECT child of the
/// system temp directory with the only name shape the guard will ever
/// consume.
pub fn keep_marker_path(id: u64) -> PathBuf {
    std::env::temp_dir().join(format!(
        "mbt-refresh-keep-{}-{}",
        std::process::id(),
        id
    ))
}

/// Whether `path` has the keep-marker name and location shape — a direct
/// child of the temp directory named `mbt-refresh-keep-<pid>-<id>`.
/// Checked separately from contents: the CLI validates shape before the
/// marker exists, contents only when consuming.
fn is_keep_marker_path(path: &Path) -> bool {
    if path.parent() != Some(std::env::temp_dir().as_path()) {
        return false;
    }
    let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
        return false;
    };
    let Some(rest) = name.strip_prefix("mbt-refresh-keep-") else {
        return false;
    };
    let mut parts = rest.split('-');
    let numeric = |part: Option<&str>| {
        part.is_some_and(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
    };
    numeric(parts.next()) && numeric(parts.next()) && parts.next().is_none()
}

/// Whether `path` is a consumable keep-marker — the right shape AND
/// containing exactly the bytes `done`. The guard deletes nothing else:
/// this is a CLI-facing path, and a child of temp with an arbitrary name
/// must never be removable by a command-line argument.
fn is_valid_keep_marker(path: &Path) -> bool {
    is_keep_marker_path(path) && std::fs::read(path).map(|b| b == b"done").unwrap_or(false)
}

/// CLI contract: `--refresh-guard <restore_hz> <timeout_ms> <keep_file>`.
/// Returns the process exit code. This runs before any app startup in
/// main.rs, exactly like the elevated helper entry points.
pub fn run_guard_cli(args: &[String]) -> i32 {
    if args.len() != 5 {
        return 2;
    }
    let keep_file = PathBuf::from(&args[4]);
    // Path shape first: this process may end up DELETING files at this
    // path, so anything that is not the guard's own name in its own
    // directory is refused before any other work happens.
    if !is_keep_marker_path(&keep_file) {
        return 2;
    }
    let restore_hz: u32 = match args[2].parse() {
        Ok(v) => v,
        Err(_) => return 2,
    };
    // The guard restores the stock recovery mode and nothing else —
    // arming for any other rate would invert the safety contract.
    if restore_hz != 50 {
        return 2;
    }
    let timeout_ms: u64 = match args[3].parse() {
        Ok(v) => v,
        Err(_) => return 2,
    };
    if !(1..=60000).contains(&timeout_ms) {
        return 2;
    }

    // Readiness handshake: the parent treats "armed" as proven only when
    // this token appears, so a stale token would fake arming — create_new
    // fails closed on it. The guard alone removes both its own files.
    let ready = keep_file.with_extension("ready");
    let Ok(token) = std::fs::File::create_new(&ready) else {
        return 2;
    };
    drop(token);

    let deadline = Instant::now() + Duration::from_millis(timeout_ms);
    loop {
        if is_valid_keep_marker(&keep_file) {
            // The app handled the outcome — confirmed or manually
            // reverted. Consume the validated marker ourselves: the
            // caller never deletes it, so a stale keep-file can never
            // outlive the guard that owns it.
            let _ = std::fs::remove_file(&keep_file);
            let _ = std::fs::remove_file(&ready);
            return 0;
        }
        if Instant::now() >= deadline {
            let _ = std::fs::remove_file(&ready);
            #[cfg(test)]
            {
                return 3;
            }
            #[cfg(not(test))]
            {
                // A modeset is only earned when the experimental rate is
                // measurably live: if the parent never completed the
                // handshake, or 50 Hz / another topology is already in
                // place, there is nothing to restore.
                if !crate::displayctl::panel_signal().is_ok_and(|s| s.solo() && s.hz == 60) {
                    return 3;
                }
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
    if restore_hz != 50 {
        return Err("the refresh guard only restores the stock 50 Hz mode".to_owned());
    }
    if !is_keep_marker_path(keep_file) {
        return Err("keep marker path is not the guard's own name shape".to_owned());
    }
    let ready = keep_file.with_extension("ready");
    // A lingering marker or ready token means a previous guard may still
    // own this path — refuse instead of racing it. The parent NEVER
    // deletes either file; the guard owns them end to end.
    if keep_file.try_exists().unwrap_or(true) || ready.try_exists().unwrap_or(true) {
        return Err("a stale guard marker already exists at the keep path".to_owned());
    }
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
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("failed to spawn refresh guard: {e}"))?;
    // Readiness handshake: "armed" is proven by the guard's own ready
    // token, not by a successful spawn. If the handshake cannot complete,
    // write the keep marker ourselves — a live-but-unconfirmed guard then
    // consumes it and exits instead of reverting a trial that never ran.
    let wait = Instant::now();
    while wait.elapsed() < Duration::from_secs(2) {
        let ready_now = ready.is_file();
        if let Some(exit) = child.try_wait().map_err(|e| e.to_string())? {
            return Err(format!("refresh guard exited before arming: {exit}"));
        }
        if ready_now {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let _ = neutralize_guard(keep_file);
    Err("refresh guard did not confirm readiness".to_owned())
}

/// Neutralize the guard: the trial outcome was handled by the app, so the
/// watchdog must stand down. Returns the marker write result — a failed
/// write means the guard is STILL ARMED and will revert at the deadline,
/// which the caller must be able to see rather than have swallowed.
///
/// `keep_file` must come from `keep_marker_path` — the guard consumes
/// only that exact name shape and content. Callers must NOT delete the
/// marker afterwards: the guard consumes it itself. Deleting it here is
/// what created the missable-window race this protocol replaced.
pub fn neutralize_guard(keep_file: &Path) -> Result<(), String> {
    std::fs::write(keep_file, b"done")
        .map_err(|e| format!("write guard marker {}: {e}", keep_file.display()))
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

    /// The marker protocol end-to-end with a PRE-EXISTING valid marker
    /// and an unexpired deadline: the guard must validate it, delete it
    /// AND its readiness token itself, and exit 0 without ever reaching
    /// the mode-restore branch.
    #[test]
    fn display_guard_consumes_a_preexisting_marker() {
        let keep = keep_marker_path(u64::from(line!()));
        let ready = keep.with_extension("ready");
        std::fs::write(&keep, b"done").unwrap();
        let args = vec![
            "minibook-toolkit".to_owned(),
            guard_cli_arg().to_owned(),
            "50".to_owned(),
            "60000".to_owned(), // unexpired: the deadline branch is unreachable
            keep.display().to_string(),
        ];
        assert_eq!(run_guard_cli(&args), 0);
        assert!(!keep.exists(), "the guard must consume the marker itself");
        assert!(!ready.exists(), "the guard must remove its ready token");
        let _ = std::fs::remove_file(&keep);
        let _ = std::fs::remove_file(&ready);
    }

    /// The CLI refuses malformed keep paths and out-of-range timeouts
    /// before it creates anything: the guard's delete surface is exactly
    /// its own marker shape in the temp directory.
    #[test]
    fn guard_cli_refuses_malformed_arguments() {
        let good = keep_marker_path(u64::from(line!()));
        // Wrong name shape (a sibling temp file with a foreign name).
        let bad_name = std::env::temp_dir()
            .join(format!("mbt-refresh-other-{}-{}", std::process::id(), line!()));
        // Wrong parent (a subdirectory of temp).
        let dir = std::env::temp_dir().join(format!("mbt-cli-{}-{}", std::process::id(), line!()));
        std::fs::create_dir_all(&dir).unwrap();
        let bad_parent = dir.join(format!("mbt-refresh-keep-{}-1", std::process::id()));
        for path in [&bad_name, &bad_parent] {
            let args = vec![
                "minibook-toolkit".to_owned(),
                guard_cli_arg().to_owned(),
                "50".to_owned(),
                "60000".to_owned(),
                path.display().to_string(),
            ];
            assert_eq!(run_guard_cli(&args), 2, "path {} must be refused", path.display());
        }
        // Refusals happen before the ready token: nothing may be left.
        for path in [&bad_name, &bad_parent] {
            assert!(!path.with_extension("ready").exists());
        }
        let _ = std::fs::remove_dir_all(&dir);
        // Timeouts outside 1..=60000 ms are not armable.
        for timeout in ["0", "60001", "-5", "nope"] {
            let args = vec![
                "minibook-toolkit".to_owned(),
                guard_cli_arg().to_owned(),
                "50".to_owned(),
                timeout.to_owned(),
                good.display().to_string(),
            ];
            assert_eq!(run_guard_cli(&args), 2, "timeout {timeout} must be refused");
        }
        assert!(!good.with_extension("ready").exists());
    }

    /// spawn_guard refuses a path that is already owned: a stale keep
    /// marker or a stale ready token both mean a previous guard may still
    /// be alive there — and the refusal must happen before any spawn.
    #[test]
    fn spawn_guard_refuses_stale_marker_paths() {
        let keep = keep_marker_path(u64::from(line!()) + 1000);
        std::fs::write(&keep, b"done").unwrap();
        let err = spawn_guard(50, &keep).unwrap_err();
        assert!(err.contains("stale"), "unexpected error: {err}");
        let _ = std::fs::remove_file(&keep);

        let keep = keep_marker_path(u64::from(line!()) + 1000);
        std::fs::write(keep.with_extension("ready"), b"").unwrap();
        let err = spawn_guard(50, &keep).unwrap_err();
        assert!(err.contains("stale"), "unexpected error: {err}");
        let _ = std::fs::remove_file(keep.with_extension("ready"));

        // A foreign-shaped path is refused the same way.
        let foreign = std::env::temp_dir()
            .join(format!("mbt-refresh-other-{}-{}", std::process::id(), line!()));
        assert!(spawn_guard(50, &foreign).is_err());
    }

    /// The consume predicate refuses everything that is not the canonical
    /// marker: wrong parent, wrong name shape, wrong content. The guard
    /// must never delete an arbitrary file a CLI argument points at.
    #[test]
    fn invalid_markers_are_never_consumed() {
        // Right name, wrong content.
        let bad_content = keep_marker_path(u64::from(line!()));
        std::fs::write(&bad_content, b"nope").unwrap();
        assert!(!is_valid_keep_marker(&bad_content));
        let _ = std::fs::remove_file(&bad_content);
        // Right content, wrong name shape.
        let bad_name = std::env::temp_dir()
            .join(format!("mbt-refresh-other-{}-{}", std::process::id(), line!()));
        std::fs::write(&bad_name, b"done").unwrap();
        assert!(!is_valid_keep_marker(&bad_name));
        let _ = std::fs::remove_file(&bad_name);
        // Right name, wrong parent (a subdirectory of temp).
        let dir = std::env::temp_dir().join(format!("mbt-guard-{}-{}", std::process::id(), line!()));
        std::fs::create_dir_all(&dir).unwrap();
        let nested = dir.join(format!("mbt-refresh-keep-{}-1", std::process::id()));
        std::fs::write(&nested, b"done").unwrap();
        assert!(!is_valid_keep_marker(&nested));
        let _ = std::fs::remove_dir_all(&dir);
        // Valid shape validates.
        let good = keep_marker_path(u64::from(line!()));
        std::fs::write(&good, b"done").unwrap();
        assert!(is_valid_keep_marker(&good));
        let _ = std::fs::remove_file(&good);
    }

    /// The guard restores only the stock 50 Hz mode — any other rate
    /// exits immediately, before the poll loop ever runs.
    #[test]
    fn guard_refuses_to_restore_non_stock_rates() {
        for hz in ["60", "75", "90", "0"] {
            let args = vec![
                "minibook-toolkit".to_owned(),
                guard_cli_arg().to_owned(),
                hz.to_owned(),
                "60000".to_owned(),
                keep_marker_path(u64::from(line!())).display().to_string(),
            ];
            assert_eq!(run_guard_cli(&args), 2, "restore_hz {hz} must be refused");
        }
        assert!(spawn_guard(60, &keep_marker_path(u64::from(line!()))).is_err());
    }

    /// neutralize_guard reports write failures instead of swallowing them:
    /// a silent failure would leave the guard armed with the caller
    /// believing it stood down.
    #[test]
    fn neutralize_guard_surfaces_write_errors() {
        let good = keep_marker_path(u64::from(line!()));
        neutralize_guard(&good).expect("marker write must succeed");
        assert!(good.exists());
        let _ = std::fs::remove_file(&good);
        // A path whose parent does not exist cannot be written — that must
        // come back as an error, not a silent no-op.
        let bad = std::env::temp_dir()
            .join(format!("mbt-guard-missing-{}-{}", std::process::id(), line!()))
            .join("keep.marker");
        assert!(neutralize_guard(&bad).is_err());
    }
}
