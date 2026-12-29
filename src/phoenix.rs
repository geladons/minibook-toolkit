//! Phoenix machinery — death and rebirth of the application around
//! display operations.
//!
//! The round-30 incident established that the toolkit process cannot
//! survive the display operations it initiates: the Intel GL driver inside
//! the process dies (access violations in igxelpicd64.dll worker threads,
//! twice measured), first freezing rendering and later killing the process
//! outright. No amount of in-process care fixes this — once the driver
//! state is torn down, the process holding GL resources is doomed.
//!
//! The architecture that follows: the application EXITS before any display
//! operation that can kill it, and an independent worker — the refresh
//! guard for trials, the elevated helper plus this watcher for installs —
//! completes the operation and relaunches it. Everything in this module is
//! small, non-GL and paranoid, because it runs exactly when the rest of
//! the machine is least predictable.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// The watcher CLI argument for install/remove operations.
pub fn watcher_cli_arg() -> &'static str {
    "--phoenix-watch"
}

/// Relaunch the application as a detached, unelevated process. Every
/// caller here is itself a detached copy of the same binary — either the
/// refresh guard finishing a trial or the install watcher — so the
/// relaunched instance is an ordinary user-context application start.
/// The single-instance mutex makes a double start harmless: if the user
/// already relaunched the toolkit by hand, the redundant copy exits
/// silently.
pub fn relaunch_app() {
    let Ok(exe) = std::env::current_exe() else {
        crate::logging::log_line("phoenix: relaunch failed — current_exe unreadable");
        return;
    };
    let mut cmd = std::process::Command::new(exe);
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
    match cmd.spawn() {
        Ok(_) => crate::logging::log_line("phoenix: application relaunched"),
        Err(err) => crate::logging::log_line(&format!("phoenix: relaunch spawn failed: {err}")),
    }
}

/// Wait until the process `pid` no longer exists, up to `timeout`.
/// Returns true when the process is confirmed gone. A timeout is not an
/// error for the callers — the trial proceeds either way — but the wait
/// must end somewhere bounded.
#[cfg(windows)]
pub fn wait_for_process_exit(pid: u32, timeout: Duration) -> bool {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Threading::{
        GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
    };
    let start = Instant::now();
    loop {
        let alive = unsafe {
            match OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) {
                Ok(handle) => {
                    let mut code: u32 = 0;
                    let ok = GetExitCodeProcess(handle, &mut code).is_ok();
                    let _ = CloseHandle(handle);
                    // STILL_ACTIVE (259) means running; any other exit code
                    // means terminated. An unreadable exit code is treated
                    // as dead: the process is leaving either way.
                    ok && code == 259
                }
                Err(_) => false,
            }
        };
        if !alive {
            crate::logging::log_line(&format!(
                "phoenix: parent {pid} exited after {:.1}s",
                start.elapsed().as_secs_f32()
            ));
            return true;
        }
        if start.elapsed() >= timeout {
            crate::logging::log_line(&format!(
                "phoenix: parent {pid} still alive after {:.0}s — proceeding anyway",
                timeout.as_secs()
            ));
            return false;
        }
        std::thread::sleep(Duration::from_millis(120));
    }
}

#[cfg(not(windows))]
pub fn wait_for_process_exit(_pid: u32, _timeout: Duration) -> bool {
    true
}

/// Watcher CLI for install/remove operations:
/// `--phoenix-watch <job_path>`. Waits for the elevated helper's terminal
/// result, then relaunches the application. Fast-cancel detection: if the
/// helper never writes its job.log (the user declined the UAC prompt),
/// the application comes back after a short wait instead of the full
/// timeout. Returns the process exit code.
pub fn run_watcher_cli(args: &[String]) -> i32 {
    if args.len() != 3 {
        return 2;
    }
    let job_path = PathBuf::from(&args[2]);
    if !crate::displayunlock::is_job_path_shape(&job_path) {
        return 2;
    }
    crate::logging::log_line(&format!(
        "phoenix watch: waiting for the display operation at {}",
        job_path.display()
    ));
    let start = Instant::now();
    let result_path = crate::displayunlock::result_path_for(&job_path);
    let log_path = job_log_sibling(&job_path);
    // Hard cap: the helper's own worst case is under a minute (driver
    // restart plus verification sleeps); triple it for slow machines and
    // no further — a wedged helper must not strand the application.
    let hard_timeout = Duration::from_secs(180);
    // UAC-cancel detection: the helper writes job.log within its first
    // second; silence beyond this means the prompt was almost certainly
    // declined and no operation is coming.
    let cancel_probe = Duration::from_secs(15);
    loop {
        // Only TERMINAL statuses end the wait: the helper writes a
        // "running" marker early in its ceremony, and relaunching into
        // that window would bring the application's GL context back up
        // exactly in time for the driver restart to kill it — the very
        // fatality this design exists to prevent.
        let terminal = crate::displayunlock::read_result(&job_path)
            .is_some_and(|r| r.status == "ok" || r.status == "error" || r.status == "rolled-back");
        if terminal {
            crate::logging::log_line(&format!(
                "phoenix watch: terminal result after {:.1}s — relaunching",
                start.elapsed().as_secs_f32()
            ));
            relaunch_app();
            return 0;
        }
        if start.elapsed() > cancel_probe && !log_path.exists() && !result_path.exists() {
            crate::logging::log_line(
                "phoenix watch: no helper activity — the elevation was probably declined; relaunching",
            );
            relaunch_app();
            return 0;
        }
        if start.elapsed() >= hard_timeout {
            crate::logging::log_line(
                "phoenix watch: helper timed out without a terminal result — relaunching",
            );
            relaunch_app();
            return 3;
        }
        std::thread::sleep(Duration::from_millis(400));
    }
}

/// The helper's proof-of-life log lives next to the job file.
fn job_log_sibling(job_path: &Path) -> PathBuf {
    job_path.with_file_name("job.log")
}

/// Spawn the detached watcher for an install/remove operation. Called by
/// the application right before it exits for the operation — the watcher
/// is what brings the toolkit back.
pub fn spawn_watcher(job_path: &Path) -> Result<(), String> {
    if !crate::displayunlock::is_job_path_shape(job_path) {
        return Err("phoenix watcher refused a foreign job path shape".to_owned());
    }
    let exe = std::env::current_exe().map_err(|e| format!("current_exe: {e}"))?;
    let mut cmd = std::process::Command::new(exe);
    cmd.arg(watcher_cli_arg()).arg(job_path);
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
        .map_err(|e| format!("failed to spawn the phoenix watcher: {e}"))?;
    Ok(())
}

/// CLI argument for the display-write worker.
pub fn display_write_cli_arg() -> &'static str {
    "--display-write"
}

/// Display-write worker CLI: `--display-write <hz>`. Only the recovery
/// direction exists here — 60 Hz writes belong exclusively to the refresh
/// guard's orchestrated trial, where the revert machinery is armed.
/// Applies the mode volatile, then relaunches the application regardless
/// of the outcome: the user must always get their toolkit back, and the
/// relaunched display page shows the live truth either way.
pub fn run_display_write_cli(args: &[String]) -> i32 {
    if args.len() != 3 {
        return 2;
    }
    let hz: u32 = match args[2].parse() {
        Ok(v) => v,
        Err(_) => return 2,
    };
    if hz != 50 {
        crate::logging::log_line(&format!(
            "phoenix display-write: refused hz={hz} — only the stock 50 recovery exists here"
        ));
        return 2;
    }
    crate::logging::log_line("phoenix display-write: applying stock 50 Hz");
    match crate::displayctl::apply_hz(hz, false) {
        Ok(()) => crate::logging::log_line("phoenix display-write: 50 Hz applied"),
        Err(err) => crate::logging::log_line(&format!(
            "phoenix display-write: apply failed: {err}"
        )),
    }
    relaunch_app();
    0
}

/// Spawn the detached display-write worker. Called by the application
/// right before it exits for a stock-recovery write — the worker performs
/// the mode switch this process cannot survive and brings the toolkit
/// back afterwards.
pub fn spawn_display_write_worker(hz: u32) -> Result<(), String> {
    if hz != 50 {
        return Err("the display-write worker only performs the stock 50 Hz recovery".to_owned());
    }
    let exe = std::env::current_exe().map_err(|e| format!("current_exe: {e}"))?;
    let mut cmd = std::process::Command::new(exe);
    cmd.arg(display_write_cli_arg()).arg(hz.to_string());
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
        .map_err(|e| format!("failed to spawn the display-write worker: {e}"))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The watcher refuses anything but the exact job-path shape — it is
    /// a CLI-facing process that will outlive its parent and must never
    /// act on arbitrary paths.
    #[test]
    fn watcher_refuses_wrong_arg_count() {
        assert_eq!(run_watcher_cli(&["x".to_owned()]), 2);
        assert_eq!(
            run_watcher_cli(&[
                "x".to_owned(),
                "--phoenix-watch".to_owned(),
            ]),
            2
        );
    }
}
