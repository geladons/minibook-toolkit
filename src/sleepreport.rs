//! User-requested detailed power reports.
//!
//! `powercfg /sleepstudy` and `/energy` are diagnostic, read-only system
//! reports. They are generated only after an explicit button click, never as
//! background polling. Sleep Study is Modern-Standby-only: on machines where
//! classic capability probing positively proves that S0 Low Power Idle is
//! unavailable, its absence is an expected platform boundary and is reported
//! as such. An unknown probe is different: the read-only report is attempted
//! and powercfg's own success/failure becomes the honest evidence.

use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReportOutcome {
    Generated { path: PathBuf },
    /// Stable machine-readable unsupported outcome. Explanation is localized
    /// by the UI rather than baked into backend data as English prose.
    SkippedUnsupported,
    Failed { error: String },
}

impl ReportOutcome {
    pub fn generated_path(&self) -> Option<&Path> {
        match self {
            Self::Generated { path } => Some(path),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DetailedReportResult {
    pub output_dir: PathBuf,
    pub sleepstudy: ReportOutcome,
    pub energy: ReportOutcome,
    pub opened: Vec<PathBuf>,
    pub open_errors: Vec<String>,
}

fn unix_time_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_millis() as i64)
        .unwrap_or(0)
}

/// Deterministic path shape, separated for tests. Unix milliseconds avoid
/// locale-dependent date formatting and characters invalid in Windows paths.
pub fn report_paths(output_dir: &Path, nonce: i64) -> (PathBuf, PathBuf) {
    (
        output_dir.join(format!("sleepstudy-{nonce}.html")),
        output_dir.join(format!("energy-{nonce}.html")),
    )
}

#[cfg(windows)]
fn run_powercfg(args: &[&str]) -> Result<String, String> {
    let mut command = std::process::Command::new("powercfg.exe");
    command.args(args);
    crate::process::hide_console_window(&mut command);
    let output = command
        .output()
        .map_err(|err| format!("spawn powercfg {:?}: {err}", args))?;
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    if output.status.success() {
        Ok(stdout)
    } else {
        Err(format!(
            "powercfg {:?} exited with {}: {}{}",
            args,
            output.status,
            stdout.trim(),
            stderr.trim()
        ))
    }
}

#[cfg(windows)]
fn generate_one(kind: &str, path: &Path, extra: &[&str]) -> Result<(), String> {
    let path_text = path.display().to_string();
    let mut args = vec![kind, "/output", &path_text];
    args.extend(extra.iter().copied());
    run_powercfg(&args)?;
    if path.is_file() {
        Ok(())
    } else {
        Err(format!(
            "powercfg {kind} returned success but did not create {}",
            path.display()
        ))
    }
}

#[cfg(not(windows))]
fn generate_one(kind: &str, path: &Path, extra: &[&str]) -> Result<(), String> {
    let _ = (path, extra);
    Err(format!("powercfg {kind} exists only on Windows"))
}

#[cfg(windows)]
fn open_report(path: &Path) -> Result<(), String> {
    use core::ffi::c_void;

    #[link(name = "shell32")]
    extern "system" {
        fn ShellExecuteW(
            hwnd: *mut c_void,
            operation: *const u16,
            file: *const u16,
            parameters: *const u16,
            directory: *const u16,
            show_command: i32,
        ) -> isize;
    }

    fn wide(value: &str) -> Vec<u16> {
        value.encode_utf16().chain(std::iter::once(0)).collect()
    }

    let operation = wide("open");
    let file = wide(&path.display().to_string());
    const SW_SHOWNORMAL: i32 = 1;
    let result = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            operation.as_ptr(),
            file.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            SW_SHOWNORMAL,
        )
    };
    if result <= 32 {
        Err(format!(
            "ShellExecuteW open failed for {} with code {result}",
            path.display()
        ))
    } else {
        Ok(())
    }
}

#[cfg(not(windows))]
fn open_report(path: &Path) -> Result<(), String> {
    std::process::Command::new("xdg-open")
        .arg(path)
        .spawn()
        .map(|_| ())
        .map_err(|err| format!("xdg-open {}: {err}", path.display()))
}

/// Generate the user-requested reports. Energy tracing is shortened to five
/// seconds so the action feels like a report command rather than a minute-long
/// unexplained hang; powercfg still performs real kernel power diagnostics.
/// This function never changes power settings.
#[cfg_attr(not(windows), allow(unused_mut))]
/// `sleepstudy_support` is tri-state evidence rather than a bare boolean:
/// `Some(true)` means Modern Standby was positively detected, `Some(false)`
/// means it was positively absent, and `None` means detection itself is
/// unknown. Unknown still attempts the read-only report instead of claiming
/// the platform is unsupported.
pub fn generate_detailed_reports(
    config_dir: &Path,
    sleepstudy_support: Option<bool>,
) -> Result<DetailedReportResult, String> {
    let nonce = unix_time_ms();
    let output_dir = config_dir.join("reports");
    std::fs::create_dir_all(&output_dir)
        .map_err(|err| format!("create {}: {err}", output_dir.display()))?;
    let (sleepstudy_path, energy_path) = report_paths(&output_dir, nonce);

    let sleepstudy_attempted = sleepstudy_support != Some(false);
    let mut sleepstudy = if sleepstudy_attempted {
        match generate_one("/sleepstudy", &sleepstudy_path, &[]) {
            Ok(()) => ReportOutcome::Generated {
                path: sleepstudy_path.clone(),
            },
            Err(error) => ReportOutcome::Failed { error },
        }
    } else {
        ReportOutcome::SkippedUnsupported
    };

    let mut energy = match generate_one("/energy", &energy_path, &["/duration", "5"]) {
        Ok(()) => ReportOutcome::Generated {
            path: energy_path.clone(),
        },
        Err(error) => ReportOutcome::Failed { error },
    };

    // powercfg's report generation may need administrative ETW privileges on
    // some Windows builds while succeeding unelevated on others. Try the cheap
    // unelevated path first; only an actual failure asks for consent. The
    // elevated helper is minibook-toolkit itself (GUI subsystem, no console flash)
    // and receives no caller-controlled output path.
    #[cfg(windows)]
    {
        let retry_sleepstudy =
            sleepstudy_attempted && matches!(sleepstudy, ReportOutcome::Failed { .. });
        let retry_energy = matches!(energy, ReportOutcome::Failed { .. });
        if retry_sleepstudy || retry_energy {
            // A failed direct powercfg invocation can still leave a partial or
            // empty HTML artifact. Do not mistake that artifact for elevated
            // success; remove it before the helper regenerates the same
            // nonce-derived path.
            if retry_sleepstudy {
                let _ = std::fs::remove_file(&sleepstudy_path);
            }
            if retry_energy {
                let _ = std::fs::remove_file(&energy_path);
            }
            let elevated_result = crate::sleepremediate::run_detailed_reports_with_elevation(
                &output_dir,
                retry_sleepstudy,
                retry_energy,
                nonce,
            );
            // File presence is the real success boundary. The helper returns
            // Err when either requested report fails, but it may still have
            // generated the other one; recognize that partial success instead
            // of leaving a valid HTML report hidden behind a failure string.
            if retry_sleepstudy && sleepstudy_path.is_file() {
                sleepstudy = ReportOutcome::Generated {
                    path: sleepstudy_path.clone(),
                };
            }
            if retry_energy && energy_path.is_file() {
                energy = ReportOutcome::Generated {
                    path: energy_path.clone(),
                };
            }
            if let Err(err) = elevated_result {
                if let ReportOutcome::Failed { error } = &mut sleepstudy {
                    if retry_sleepstudy {
                        error.push_str(&format!("; elevated retry: {err}"));
                    }
                }
                if let ReportOutcome::Failed { error } = &mut energy {
                    if retry_energy {
                        error.push_str(&format!("; elevated retry: {err}"));
                    }
                }
            }
        }
    }

    let mut opened = Vec::new();
    let mut open_errors = Vec::new();
    for path in [sleepstudy.generated_path(), energy.generated_path()]
        .into_iter()
        .flatten()
    {
        match open_report(path) {
            Ok(()) => opened.push(path.to_path_buf()),
            Err(err) => open_errors.push(err),
        }
    }

    Ok(DetailedReportResult {
        output_dir,
        sleepstudy,
        energy,
        opened,
        open_errors,
    })
}

/// Human-readable stable status keys plus details. Translation/prose belongs
/// to the UI, but logs need a compact machine-facing summary.
pub fn outcome_summary(outcome: &ReportOutcome) -> String {
    match outcome {
        ReportOutcome::Generated { path } => format!("generated:{}", path.display()),
        ReportOutcome::SkippedUnsupported => "skipped:unsupported".to_owned(),
        ReportOutcome::Failed { error } => format!("failed:{error}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn report_paths_are_html_and_nonce_unique() {
        let dir = Path::new("reports");
        let (study, energy) = report_paths(dir, 1234);
        assert_eq!(study, dir.join("sleepstudy-1234.html"));
        assert_eq!(energy, dir.join("energy-1234.html"));
        assert_ne!(study, energy);
    }

    #[test]
    fn outcome_generated_path_is_present_only_for_success() {
        let generated = ReportOutcome::Generated {
            path: PathBuf::from("x.html"),
        };
        assert_eq!(generated.generated_path(), Some(Path::new("x.html")));
        assert_eq!(ReportOutcome::SkippedUnsupported.generated_path(), None);
        assert_eq!(
            ReportOutcome::Failed {
                error: "bad".to_owned()
            }
            .generated_path(),
            None
        );
    }
}
