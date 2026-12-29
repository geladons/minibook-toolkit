//! Refresh-trial orchestrator — the independent rollback path and, since
//! the round-30 incident, the owner of the entire trial ceremony.
//!
//! Why the trial moved out of the application process: the app's egui/GL
//! surface cannot survive the display operations the trial performs —
//! measured twice as access violations inside the Intel GL driver's own
//! worker threads. A confirmation dialog that lives in the dying process
//! is unanswerable exactly when it matters. The guard is a detached copy
//! of this same binary running in a hidden CLI mode, spawned BEFORE the
//! application exits for the trial. It knows no GL, no egui, no config —
//! just the mode write, a pure-user32 countdown dialog (the same machinery
//! the Windows shell survives on), and the rollback.
//!
//! Ceremony timeline:
//!   1. the app spawns the guard and exits gracefully;
//!   2. the guard waits for the parent to die (so the mode switch never
//!      races a live GL surface), applies the experimental rate itself,
//!      then shows the native countdown dialog;
//!   3. the user clicks Keep/Revert, closes the window (== revert), or the
//!      deadline fires;
//!   4. the guard reverts unless told to keep, writes a one-line outcome
//!      file the relaunched app converges into config, and relaunches the
//!      app.
//!
//! Failure-shape honesty: if the mode write fails, the outcome says so;
//! if the revert fails, the outcome says THAT — the converging app never
//! has to guess which state the machine is in.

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

/// The canonical trial base path: a DIRECT child of the system temp
/// directory with the only name shape the guard will ever operate on.
/// The base file itself carries no payload — the protocol lives in its
/// `.ready` (handshake) and `.outcome` (result) siblings.
pub fn keep_marker_path(id: u64) -> PathBuf {
    std::env::temp_dir().join(format!(
        "mbt-refresh-keep-{}-{}",
        std::process::id(),
        id
    ))
}

/// Whether `path` has the trial base name and location shape — a direct
/// child of the temp directory named `mbt-refresh-keep-<pid>-<id>`.
/// Checked separately from contents: the CLI validates shape before any
/// file exists, since this process may end up DELETING files at sibling
/// paths and a child of temp with an arbitrary name must never be
/// removable by a command-line argument.
pub fn is_keep_marker_path(path: &Path) -> bool {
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

/// The outcome tokens the guard writes as the first whitespace-separated
/// word of the outcome file. Anything after the first space is detail
/// text for diagnostics.
pub const OUTCOME_KEPT_SESSION: &str = "kept-session";
pub const OUTCOME_KEPT_STARTUP: &str = "kept-startup";
pub const OUTCOME_REVERTED_USER: &str = "reverted-user";
pub const OUTCOME_REVERTED_TIMEOUT: &str = "reverted-timeout";
pub const OUTCOME_REVERT_FAILED: &str = "revert-failed";
pub const OUTCOME_APPLY_FAILED: &str = "apply-failed";

/// CLI contract:
/// `--refresh-guard <restore_hz> <timeout_ms> <base_file> <lang> <parent_pid>`.
/// Returns the process exit code. This runs before any app startup in
/// main.rs, exactly like the elevated helper entry points.
pub fn run_guard_cli(args: &[String]) -> i32 {
    if args.len() != 7 {
        return 2;
    }
    let keep_file = PathBuf::from(&args[4]);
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
    let lang = match args[5].as_str() {
        "ru" => crate::i18n::Lang::Ru,
        "en" => crate::i18n::Lang::En,
        _ => return 2,
    };
    let parent_pid: u32 = match args[6].parse() {
        Ok(v) => v,
        Err(_) => return 2,
    };

    // Readiness handshake: the parent treats "armed" as proven only when
    // this token appears, so a stale token would fake arming — create_new
    // fails closed on it. The guard alone removes its own files.
    let ready = keep_file.with_extension("ready");
    let Ok(token) = std::fs::File::create_new(&ready) else {
        return 2;
    };
    drop(token);
    crate::logging::log_line("refresh guard: armed, waiting for the parent to exit");

    // The mode switch must never race a live GL surface: the parent gets
    // up to ten seconds to finish its graceful exit. A parent still alive
    // after that is NOT a reason to proceed — it means the trial was never
    // properly initiated (the parent only exits when fully committed) or
    // the exit hung, and either way the safe direction is abstention: the
    // user can simply retry. Proceeding against a live parent would
    // reproduce the exact GL-death this design exists to prevent.
    if !crate::phoenix::wait_for_process_exit(parent_pid, Duration::from_secs(10)) {
        crate::logging::log_line(
            "refresh guard: parent still alive after the exit window — trial aborted, no writes",
        );
        cleanup_trial_files(&keep_file);
        return 4;
    }

    // The guard owns the experimental write itself: the application never
    // touches display mode writes at all, so it cannot die inside one.
    let outcome_base = keep_file.with_extension("outcome");
    #[cfg(windows)]
    {
        if let Err(err) = crate::displayctl::apply_hz(60, false) {
            crate::logging::log_line(&format!("refresh guard: 60 Hz apply failed: {err}"));
            let _ = write_outcome(&outcome_base, OUTCOME_APPLY_FAILED, &err);
            cleanup_trial_files(&keep_file);
            crate::phoenix::relaunch_app();
            return 3;
        }
    }
    crate::logging::log_line("refresh guard: 60 Hz applied, showing the native trial dialog");

    // The native countdown dialog — pure user32/GDI, no GL anywhere in
    // this process, so the confirmation UX survives whatever the mode
    // switch does to graphics-driver state elsewhere.
    let strings = crate::i18n::strings(lang);
    let dialog = crate::guardui::GuardStrings {
        title: strings.disp_guard_title.to_owned(),
        question: strings.disp_trial_question.to_owned(),
        countdown: strings.disp_countdown.replace("{s}", "{n}"),
        keep_session: strings.disp_keep_session.to_owned(),
        keep_startup: strings.disp_keep_startup.to_owned(),
        revert: strings.disp_revert_50.to_owned(),
    };
    let choice =
        crate::guardui::run_countdown_dialog(Duration::from_millis(timeout_ms), &dialog);

    match choice {
        crate::guardui::GuardChoice::KeepSession => {
            crate::logging::log_line("refresh guard: trial confirmed for this session");
            let _ = write_outcome(&outcome_base, OUTCOME_KEPT_SESSION, "");
        }
        crate::guardui::GuardChoice::KeepStartup => {
            crate::logging::log_line("refresh guard: trial confirmed with startup pin");
            let _ = write_outcome(&outcome_base, OUTCOME_KEPT_STARTUP, "");
        }
        crate::guardui::GuardChoice::Revert | crate::guardui::GuardChoice::Timeout => {
            let why = if choice == crate::guardui::GuardChoice::Timeout {
                OUTCOME_REVERTED_TIMEOUT
            } else {
                OUTCOME_REVERTED_USER
            };
            // The guard itself applied the mode, so the recovery write is
            // unconditional — no re-proving the experimental state is live.
            // The recovery direction is topology-independent by design: a
            // display attaching mid-trial must never defeat the rollback.
            #[cfg(windows)]
            let result = crate::displayctl::revert_to_hz(restore_hz);
            #[cfg(not(windows))]
            let result: Result<(), String> = Ok(());
            match result {
                Ok(()) => {
                    crate::logging::log_line(&format!(
                        "refresh guard: reverted to {restore_hz} Hz ({why})"
                    ));
                    let _ = write_outcome(&outcome_base, why, "");
                }
                Err(err) => {
                    crate::logging::log_line(&format!(
                        "refresh guard: REVERT FAILED: {err}"
                    ));
                    let _ = write_outcome(&outcome_base, OUTCOME_REVERT_FAILED, &err);
                }
            }
        }
    }

    cleanup_trial_files(&keep_file);
    crate::phoenix::relaunch_app();
    0
}

/// Write the one-line outcome file the converging app reads. Failure is
/// logged but not fatal — the revert already happened or not, the file is
/// only the report.
fn write_outcome(path: &Path, token: &str, detail: &str) -> Result<(), String> {
    let line = if detail.is_empty() {
        format!("{token}\n")
    } else {
        format!("{token} {detail}\n")
    };
    std::fs::write(path, line).map_err(|e| format!("write outcome {}: {e}", path.display()))
}

/// Remove the trial's handshake and base files. The outcome file is NOT
/// removed here — it is the converging app's input and the app owns its
/// deletion.
fn cleanup_trial_files(keep_file: &Path) {
    let _ = std::fs::remove_file(keep_file);
    let _ = std::fs::remove_file(keep_file.with_extension("ready"));
}

/// Spawn the detached guard for a trial. Must be called BEFORE the
/// application exits — the ordering is the whole point: the guard proves
/// it is armed (the readiness token) while the app is still alive to see
/// it, so the trial never begins without a rollback path already in place.
///
/// CALLER CONSTRAINT: this re-executes the current binary, so it only works
/// from the real application binary — the one whose main() routes the guard
/// CLI before app startup. Examples and test harnesses must never call this:
/// their binary would re-run its own main instead of the guard, and if that
/// main spawns guards itself the recursion never terminates (measured the
/// hard way in the round-16 smoke test — linear self-replication until
/// killed).
pub fn spawn_guard(restore_hz: u32, keep_file: &Path, lang: &str) -> Result<(), String> {
    if restore_hz != 50 {
        return Err("the refresh guard only restores the stock 50 Hz mode".to_owned());
    }
    if !is_keep_marker_path(keep_file) {
        return Err("keep marker path is not the guard's own name shape".to_owned());
    }
    if lang != "en" && lang != "ru" {
        return Err("the refresh guard speaks only the app's own languages".to_owned());
    }
    let ready = keep_file.with_extension("ready");
    let outcome = keep_file.with_extension("outcome");
    // Lingering protocol files mean a previous guard may still own this
    // path — refuse instead of racing it. The parent NEVER deletes any of
    // them; the guard owns them end to end.
    if keep_file.try_exists().unwrap_or(true)
        || ready.try_exists().unwrap_or(true)
        || outcome.try_exists().unwrap_or(true)
    {
        return Err("a stale guard marker already exists at the keep path".to_owned());
    }
    let exe = std::env::current_exe().map_err(|e| format!("current_exe: {e}"))?;
    let mut cmd = Command::new(exe);
    cmd.arg(guard_cli_arg())
        .arg(restore_hz.to_string())
        .arg(TRIAL_TIMEOUT.as_millis().to_string())
        .arg(keep_file)
        .arg(lang)
        .arg(std::process::id().to_string());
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
    // token, not by a successful spawn.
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
    Err("refresh guard did not confirm readiness".to_owned())
}

/// Scan the temp directory for unconsumed trial outcome files. Returns
/// (base path, first token, detail) triples for every file with the exact
/// protocol shape — anything else in temp is invisible to this scan.
pub fn scan_outcomes() -> Vec<(PathBuf, String, String)> {
    let temp = std::env::temp_dir();
    let mut found = Vec::new();
    let Ok(entries) = std::fs::read_dir(&temp) else {
        return found;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if !name.ends_with(".outcome") {
            continue;
        }
        // Validate the base shape by stripping the extension — the same
        // strictness the guard itself applies.
        let base_name = name.trim_end_matches(".outcome");
        let base = temp.join(base_name);
        if !is_keep_marker_path(&base) {
            continue;
        }
        let Ok(content) = std::fs::read_to_string(&path) else {
            continue;
        };
        let line = content.trim();
        let (token, detail) = match line.split_once(' ') {
            Some((t, d)) => (t.to_owned(), d.to_owned()),
            None => (line.to_owned(), String::new()),
        };
        found.push((path, token, detail));
    }
    found
}

/// Startup convergence: consume trial outcome files left behind by a
/// guard that finished while the application was dead — by design the
/// common case, since the app exits before the trial even begins. Each
/// outcome file is single-use: consumed and deleted exactly once, so a
/// reboot loop never re-applies a stale verdict. Returns true when the
/// config changed and needs saving.
pub fn converge_trial_outcomes(config: &mut crate::config::DisplayUnlockConfig) -> bool {
    let mut changed = false;
    for (path, token, detail) in scan_outcomes() {
        changed |= apply_outcome_verdict(config, &token, &detail);
        let _ = std::fs::remove_file(&path);
    }
    changed
}

/// Pure verdict application, separated from the filesystem scan so the
/// token-to-config mapping is unit-testable without temp-dir races.
/// Returns true when the verdict mutated the config.
fn apply_outcome_verdict(
    config: &mut crate::config::DisplayUnlockConfig,
    token: &str,
    detail: &str,
) -> bool {
    match token {
        OUTCOME_KEPT_SESSION => {
            config.confirm_factory_trial(false);
            crate::logging::log_line(
                "display convergence: trial kept for the session — 60 Hz confirmed",
            );
            true
        }
        OUTCOME_KEPT_STARTUP => {
            config.confirm_factory_trial(true);
            crate::logging::log_line(
                "display convergence: trial kept with the startup pin — 60 Hz confirmed",
            );
            true
        }
        OUTCOME_REVERTED_USER => {
            config.mark_rejected(60);
            crate::logging::log_line(
                "display convergence: user reverted the trial — 60 Hz marked rejected",
            );
            true
        }
        OUTCOME_REVERTED_TIMEOUT => {
            // An expired trial is neither confirmation nor rejection:
            // the user may simply not have been looking.
            crate::logging::log_line(
                "display convergence: trial expired unanswered — no verdict recorded",
            );
            false
        }
        OUTCOME_REVERT_FAILED => {
            crate::logging::log_line(&format!(
                "display convergence: WARNING — the trial revert itself failed: {detail}"
            ));
            false
        }
        OUTCOME_APPLY_FAILED => {
            crate::logging::log_line(&format!(
                "display convergence: trial never engaged — 60 Hz apply failed: {detail}"
            ));
            false
        }
        other => {
            crate::logging::log_line(&format!(
                "display convergence: unknown outcome token '{other}' — ignored"
            ));
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Outcome files live in the shared machine temp dir, and the converge
    /// path consumes whatever it finds there — so every test that writes
    /// outcome files must serialize against the others, or the consumer
    /// eats a file mid-assertion (measured: parallel runs failed exactly
    /// that way).
    static OUTCOME_IO: std::sync::Mutex<()> = std::sync::Mutex::new(());

    /// The CLI refuses malformed base paths, out-of-range timeouts,
    /// unknown languages and garbage parent pids before it creates
    /// anything: the guard's file surface is exactly its own protocol
    /// shape in the temp directory.
    #[test]
    fn guard_cli_refuses_malformed_arguments() {
        let good = keep_marker_path(u64::from(line!()));
        let good_args = |path: &Path, timeout: &str, lang: &str, pid: &str| {
            vec![
                "minibook-toolkit".to_owned(),
                guard_cli_arg().to_owned(),
                "50".to_owned(),
                timeout.to_owned(),
                path.display().to_string(),
                lang.to_owned(),
                pid.to_owned(),
            ]
        };
        // Wrong arg count — the legacy five-field form is not the protocol.
        assert_eq!(
            run_guard_cli(&good_args(&good, "60000", "en", "1")[..5].to_vec()),
            2
        );
        // Wrong name shape (a sibling temp file with a foreign name).
        let bad_name = std::env::temp_dir().join(format!(
            "mbt-refresh-other-{}-{}",
            std::process::id(),
            line!()
        ));
        assert_eq!(run_guard_cli(&good_args(&bad_name, "60000", "en", "1")), 2);
        // Wrong parent (a subdirectory of temp).
        let dir = std::env::temp_dir().join(format!("mbt-cli-{}-{}", std::process::id(), line!()));
        std::fs::create_dir_all(&dir).unwrap();
        let bad_parent = dir.join(format!("mbt-refresh-keep-{}-1", std::process::id()));
        assert_eq!(run_guard_cli(&good_args(&bad_parent, "60000", "en", "1")), 2);
        let _ = std::fs::remove_dir_all(&dir);
        // Timeouts outside 1..=60000 ms are not armable.
        for timeout in ["0", "60001", "-5", "nope"] {
            assert_eq!(run_guard_cli(&good_args(&good, timeout, "en", "1")), 2);
        }
        // Languages outside the app's own set are not speakable.
        for lang in ["", "fr", "english", "RU"] {
            assert_eq!(run_guard_cli(&good_args(&good, "60000", lang, "1")), 2);
        }
        // Garbage pids are not watchable.
        for pid in ["0x10", "-1", "nope", ""] {
            assert_eq!(run_guard_cli(&good_args(&good, "60000", "en", pid)), 2);
        }
        // The stock restore rate is the only armable one.
        let mut args = good_args(&good, "60000", "en", "1");
        args[2] = "60".to_owned();
        assert_eq!(run_guard_cli(&args), 2);
        // Refusals happen before the ready token: nothing may be left.
        assert!(!good.with_extension("ready").exists());
    }

    /// spawn_guard refuses a path that is already owned: a stale keep
    /// marker, a stale ready token or a stale outcome all mean a previous
    /// guard may still be alive there — and the refusal must happen before
    /// any spawn.
    #[test]
    fn spawn_guard_refuses_stale_marker_paths() {
        let keep = keep_marker_path(u64::from(line!()) + 1000);
        std::fs::write(&keep, b"done").unwrap();
        let err = spawn_guard(50, &keep, "en").unwrap_err();
        assert!(err.contains("stale"), "unexpected error: {err}");
        let _ = std::fs::remove_file(&keep);

        let keep = keep_marker_path(u64::from(line!()) + 1000);
        std::fs::write(keep.with_extension("ready"), b"").unwrap();
        let err = spawn_guard(50, &keep, "en").unwrap_err();
        assert!(err.contains("stale"), "unexpected error: {err}");
        let _ = std::fs::remove_file(keep.with_extension("ready"));

        let keep = keep_marker_path(u64::from(line!()) + 1000);
        std::fs::write(keep.with_extension("outcome"), b"").unwrap();
        let err = spawn_guard(50, &keep, "en").unwrap_err();
        assert!(err.contains("stale"), "unexpected error: {err}");
        let _ = std::fs::remove_file(keep.with_extension("outcome"));

        // A foreign-shaped path is refused the same way.
        let foreign = std::env::temp_dir().join(format!(
            "mbt-refresh-other-{}-{}",
            std::process::id(),
            line!()
        ));
        assert!(spawn_guard(50, &foreign, "en").is_err());
        // And the guard speaks only the app's own languages.
        let keep = keep_marker_path(u64::from(line!()) + 1000);
        assert!(spawn_guard(50, &keep, "fr").is_err());
    }

    /// scan_outcomes parses exactly the protocol files: right shape and
    /// location yield (path, token, detail); foreign names and foreign
    /// parents are invisible.
    #[test]
    fn scan_outcomes_reads_only_the_protocol_shape() {
        let _io = OUTCOME_IO.lock().unwrap();
        let base = keep_marker_path(u64::from(line!()) + 2000);
        let outcome = base.with_extension("outcome");
        std::fs::write(&outcome, b"kept-session\n").unwrap();
        let foreign = std::env::temp_dir().join(format!(
            "mbt-refresh-other-{}-{}.outcome",
            std::process::id(),
            line!()
        ));
        std::fs::write(&foreign, b"kept-session\n").unwrap();
        let found = scan_outcomes();
        let ours: Vec<_> = found.iter().filter(|(p, _, _)| p == &outcome).collect();
        assert_eq!(ours.len(), 1, "exactly our outcome must be found");
        assert_eq!(ours[0].1, "kept-session");
        assert_eq!(ours[0].2, "");
        assert!(
            !found.iter().any(|(p, _, _)| p == &foreign),
            "foreign outcome names must be invisible"
        );
        let _ = std::fs::remove_file(&outcome);
        let _ = std::fs::remove_file(&foreign);
    }

    /// Detail text follows the first space: "apply-failed <detail>" splits
    /// into token + detail, and a bare token yields an empty detail.
    #[test]
    fn scan_outcomes_splits_token_and_detail() {
        let _io = OUTCOME_IO.lock().unwrap();
        let base = keep_marker_path(u64::from(line!()) + 3000);
        let outcome = base.with_extension("outcome");
        std::fs::write(&outcome, b"apply-failed driver rejected (code -5)\n").unwrap();
        let found = scan_outcomes();
        let ours: Vec<_> = found.iter().filter(|(p, _, _)| p == &outcome).collect();
        assert_eq!(ours.len(), 1);
        assert_eq!(ours[0].1, "apply-failed");
        assert_eq!(ours[0].2, "driver rejected (code -5)");
        let _ = std::fs::remove_file(&outcome);
    }

    /// The verdict mapping is exact: each token mutates the config in
    /// precisely its documented way — confirmation with and without the
    /// pin, rejection, or no verdict at all. Pure-function coverage, no
    /// filesystem involvement.
    #[test]
    fn outcome_verdicts_map_to_config_exactly() {
        let mut config = crate::config::DisplayUnlockConfig::default();
        assert!(apply_outcome_verdict(&mut config, OUTCOME_KEPT_STARTUP, ""));
        assert!(config.is_confirmed(60), "kept-startup must confirm 60");
        assert_eq!(config.boot_hz, 60, "kept-startup must pin boot restore");

        let mut config = crate::config::DisplayUnlockConfig::default();
        assert!(apply_outcome_verdict(&mut config, OUTCOME_KEPT_SESSION, ""));
        assert!(config.is_confirmed(60));
        assert_eq!(config.boot_hz, 0, "kept-session must not pin");

        let mut config = crate::config::DisplayUnlockConfig::default();
        assert!(apply_outcome_verdict(&mut config, OUTCOME_REVERTED_USER, ""));
        assert!(config.is_rejected(60), "user revert must reject 60");
        assert!(!config.is_confirmed(60));

        for neutral in [OUTCOME_REVERTED_TIMEOUT, OUTCOME_REVERT_FAILED, OUTCOME_APPLY_FAILED] {
            let mut config = crate::config::DisplayUnlockConfig::default();
            assert!(
                !apply_outcome_verdict(&mut config, neutral, "detail"),
                "{neutral} must not mutate the config"
            );
            assert!(!config.is_rejected(60) && !config.is_confirmed(60));
            assert_eq!(config.boot_hz, 0);
        }

        let mut config = crate::config::DisplayUnlockConfig::default();
        assert!(!apply_outcome_verdict(&mut config, "foreign-token", ""));
    }

    /// The scanning driver consumes outcome files exactly once: applied,
    /// then deleted, so a reboot loop never re-applies a stale verdict.
    #[test]
    fn convergence_consumes_outcome_files() {
        let _io = OUTCOME_IO.lock().unwrap();
        let base = keep_marker_path(u64::from(line!()) + 5000);
        let outcome = base.with_extension("outcome");
        std::fs::write(&outcome, b"reverted-timeout
").unwrap();
        let mut config = crate::config::DisplayUnlockConfig::default();
        let _ = converge_trial_outcomes(&mut config);
        assert!(!outcome.exists(), "consumed outcome file must be deleted");
    }
}
