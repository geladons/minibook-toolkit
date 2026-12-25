//! Consented, elevated sleep-remediation operations.
//!
//! Every operation in this module is small, explicit and reversible. The UI
//! never silently enables hibernation, flips Fast Startup or writes
//! `PlatformAoAcOverride`: the user clicks a labeled button, the app persists
//! the pre-change backup first, and only then a short-lived copy of this same
//! executable is launched through ShellExecute `runas` (normal UAC consent —
//! no bypass, service or token manipulation).
//!
//! The helper job is a closed operation enum, not a shell command. Even if an
//! unprivileged process tampers with the temporary job file, the elevated
//! helper cannot be turned into an arbitrary command runner; it can only
//! perform one of these already user-visible power remediation writes.
//!
//! Crash safety comes from ordering in the app layer:
//!
//! ```text
//! read current state -> persist backup -> run elevated write -> verify/read back
//! rollback: write backup -> clear backup only after success
//! ```
//!
//! A crash therefore leaves enough state to offer the correct rollback rather
//! than erasing knowledge of the original setting.

use serde::{Deserialize, Serialize};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

const HELPER_ARG: &str = "--sleep-remediation-helper";

/// Closed set of low-level operations the elevated helper can execute.
/// Restore variants carry the exact original state captured before the first
/// write; the helper does not read or trust minibook-toolkit's user config.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum RemediationOperation {
    HibernateOn,
    HibernateOff,
    FastStartupOn,
    FastStartupOff,
    /// Write DWORD PlatformAoAcOverride = 0. This is only offered when feature
    /// detection reports S0 Low Power Idle without classic S3; it is not a
    /// universal performance tweak.
    AoAcOverrideApply,
    /// Restore the exact pre-write registry state. `None` means the value did
    /// not exist originally and is deleted; `Some(value)` restores that DWORD.
    AoAcOverrideRestore(Option<u32>),
    /// Generate read-only powercfg HTML diagnostics inside the job's own
    /// directory. Only booleans and the parent-generated numeric nonce cross
    /// the elevation boundary — never an arbitrary output path.
    GenerateDetailedReports {
        sleepstudy: bool,
        energy: bool,
        nonce: i64,
    },
}

/// Product-facing remediation areas. Keeping this separate from the closed
/// helper operation prevents localized UI labels or rollback payloads from
/// becoming control-flow identity.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum RemediationArea {
    Hibernate,
    FastStartup,
    AoAcOverride,
}

impl RemediationArea {
    pub fn forward_operation(self) -> RemediationOperation {
        match self {
            Self::Hibernate => RemediationOperation::HibernateOn,
            Self::FastStartup => RemediationOperation::FastStartupOff,
            Self::AoAcOverride => RemediationOperation::AoAcOverrideApply,
        }
    }

    pub fn stable_label(self) -> &'static str {
        match self {
            Self::Hibernate => "hibernate",
            Self::FastStartup => "fast_startup",
            Self::AoAcOverride => "aoac_override",
        }
    }
}

impl RemediationOperation {
    pub fn stable_label(self) -> &'static str {
        match self {
            Self::HibernateOn => "hibernate_on",
            Self::HibernateOff => "hibernate_off",
            Self::FastStartupOn => "fast_startup_on",
            Self::FastStartupOff => "fast_startup_off",
            Self::AoAcOverrideApply => "aoac_override_apply",
            Self::AoAcOverrideRestore(_) => "aoac_override_restore",
            Self::GenerateDetailedReports { .. } => "generate_detailed_reports",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemediationReport {
    pub operation: RemediationOperation,
    pub detail: String,
    pub verified: bool,
}

fn sanitize_field(value: &str) -> String {
    value.replace(['\r', '\n'], " ")
}

fn write_key_value_file(path: &Path, pairs: &[(String, String)]) -> Result<(), String> {
    let mut text = String::new();
    for (key, value) in pairs {
        text.push_str(key);
        text.push('=');
        text.push_str(&sanitize_field(value));
        text.push('\n');
    }
    // Append `.tmp` to the complete file name rather than replacing the
    // protocol extension: job and result files share one directory, and the
    // helper result must never reuse the job file's temporary name.
    let mut tmp_os = path.as_os_str().to_os_string();
    tmp_os.push(".tmp");
    let tmp = PathBuf::from(tmp_os);
    let mut file = fs::OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .open(&tmp)
        .map_err(|err| format!("open {} for write: {err}", tmp.display()))?;
    file.write_all(text.as_bytes())
        .map_err(|err| format!("write {}: {err}", tmp.display()))?;
    file.sync_data()
        .map_err(|err| format!("flush {}: {err}", tmp.display()))?;
    drop(file);
    // Rust's Windows rename uses replacement semantics and Unix rename is
    // naturally atomic within one directory. Removing the target first would
    // reintroduce a missing-result window for no benefit.
    fs::rename(&tmp, path)
        .map_err(|err| format!("move {} to {}: {err}", tmp.display(), path.display()))
}

fn read_key_value_file(path: &Path) -> Result<std::collections::BTreeMap<String, String>, String> {
    let text = fs::read_to_string(path).map_err(|err| format!("read {}: {err}", path.display()))?;
    let mut result = std::collections::BTreeMap::new();
    for line in text.lines() {
        if let Some((key, value)) = line.split_once('=') {
            result.insert(key.to_owned(), value.to_owned());
        }
    }
    Ok(result)
}

fn operation_pairs(operation: RemediationOperation) -> Vec<(String, String)> {
    let mut pairs = vec![("operation".to_owned(), operation.stable_label().to_owned())];
    match operation {
        RemediationOperation::AoAcOverrideRestore(value) => pairs.push((
            "aoac_restore".to_owned(),
            match value {
                Some(value) => format!("value:{value}"),
                None => "absent".to_owned(),
            },
        )),
        RemediationOperation::GenerateDetailedReports {
            sleepstudy,
            energy,
            nonce,
        } => {
            pairs.push((
                "report_sleepstudy".to_owned(),
                (sleepstudy as u32).to_string(),
            ));
            pairs.push(("report_energy".to_owned(), (energy as u32).to_string()));
            pairs.push(("report_nonce".to_owned(), nonce.to_string()));
        }
        _ => {}
    }
    pairs
}

fn parse_operation(
    values: &std::collections::BTreeMap<String, String>,
) -> Result<RemediationOperation, String> {
    let operation = values
        .get("operation")
        .ok_or_else(|| "helper job/result missing operation line".to_owned())?;
    match operation.as_str() {
        "hibernate_on" => Ok(RemediationOperation::HibernateOn),
        "hibernate_off" => Ok(RemediationOperation::HibernateOff),
        "fast_startup_on" => Ok(RemediationOperation::FastStartupOn),
        "fast_startup_off" => Ok(RemediationOperation::FastStartupOff),
        "aoac_override_apply" => Ok(RemediationOperation::AoAcOverrideApply),
        "generate_detailed_reports" => {
            let parse_flag = |key: &str| -> Result<bool, String> {
                match values.get(key).map(String::as_str) {
                    Some("1") => Ok(true),
                    Some("0") => Ok(false),
                    other => Err(format!("invalid {key} flag {other:?}")),
                }
            };
            let nonce_text = values
                .get("report_nonce")
                .ok_or_else(|| "report job missing report_nonce line".to_owned())?;
            let nonce = nonce_text
                .parse::<i64>()
                .map_err(|err| format!("parse report_nonce {nonce_text:?}: {err}"))?;
            if nonce <= 0 {
                return Err(format!("invalid nonpositive report_nonce {nonce}"));
            }
            Ok(RemediationOperation::GenerateDetailedReports {
                sleepstudy: parse_flag("report_sleepstudy")?,
                energy: parse_flag("report_energy")?,
                nonce,
            })
        }
        "aoac_override_restore" => {
            let restore = values
                .get("aoac_restore")
                .ok_or_else(|| "AoAc restore job missing aoac_restore line".to_owned())?;
            if restore == "absent" {
                Ok(RemediationOperation::AoAcOverrideRestore(None))
            } else if let Some(number) = restore.strip_prefix("value:") {
                let value = number
                    .parse::<u32>()
                    .map_err(|err| format!("parse AoAc restore DWORD {number:?}: {err}"))?;
                Ok(RemediationOperation::AoAcOverrideRestore(Some(value)))
            } else {
                Err(format!("unknown aoac_restore encoding {restore:?}"))
            }
        }
        other => Err(format!("unknown remediation operation {other:?}")),
    }
}

/// Write the closed-operation helper job. This is parent-side setup only; no
/// system state changes here.
pub fn write_job_file(
    job_path: &Path,
    result_path: &Path,
    operation: RemediationOperation,
) -> Result<(), String> {
    let mut pairs = operation_pairs(operation);
    pairs.push(("result".to_owned(), result_path.display().to_string()));
    write_key_value_file(job_path, &pairs)
}

fn result_path_for_job(job_path: &Path) -> PathBuf {
    job_path.with_extension("result")
}

fn read_job_file(job_path: &Path) -> Result<(RemediationOperation, PathBuf), String> {
    let values = read_key_value_file(job_path)?;
    let operation = parse_operation(&values)?;
    let result = values
        .get("result")
        .ok_or_else(|| "helper job missing result line".to_owned())?;
    let result = PathBuf::from(result);
    // The result path is protocol-derived, not job-controlled. Keeping the
    // line in the file makes the contract explicit, but the elevated helper
    // refuses any redirection: otherwise a writable job file could become an
    // arbitrary privileged file-write primitive even though operations are
    // closed.
    let expected = result_path_for_job(job_path);
    if result != expected {
        return Err(format!(
            "helper job result path {} does not match derived {}",
            result.display(),
            expected.display()
        ));
    }
    Ok((operation, result))
}

fn write_terminal_result(
    result_path: &Path,
    status: &str,
    operation: RemediationOperation,
    detail: &str,
    verified: bool,
) {
    let mut pairs = operation_pairs(operation);
    pairs.extend([
        ("status".to_owned(), status.to_owned()),
        ("detail".to_owned(), detail.to_owned()),
        (
            "verified".to_owned(),
            if verified { "1" } else { "0" }.to_owned(),
        ),
    ]);
    if let Err(err) = write_key_value_file(result_path, &pairs) {
        let fallback = format!(
            "status=error\noperation={}\ndetail=could not write detailed result: {}\nverified=0\n",
            operation.stable_label(),
            sanitize_field(&err)
        );
        let _ = fs::write(result_path, fallback);
    }
}

/// Parse one terminal helper result. `Ok(None)` means the helper has started
/// but not completed; callers keep waiting.
pub fn parse_terminal_result(
    result_path: &Path,
) -> Result<Option<Result<RemediationReport, String>>, String> {
    let values = read_key_value_file(result_path)?;
    let status = values
        .get("status")
        .ok_or_else(|| format!("{} has no status line", result_path.display()))?;
    if status == "running" {
        return Ok(None);
    }
    let operation = parse_operation(&values)?;
    let detail = values.get("detail").cloned().unwrap_or_default();
    if status == "error" {
        return Ok(Some(Err(detail)));
    }
    if status != "ok" {
        return Err(format!("unknown helper result status {status:?}"));
    }
    Ok(Some(Ok(RemediationReport {
        operation,
        detail,
        verified: values.get("verified").is_some_and(|value| value == "1"),
    })))
}

/// Exact original machine state needed to construct the reversible helper
/// operation. Registry absence is information, not a missing value: the outer
/// enum records that capture succeeded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RemediationOriginal {
    Boolean(bool),
    RegistryValue(Option<u32>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PrepareOutcome {
    /// The desired state is already the machine state. No elevation, write or
    /// backup churn is needed.
    AlreadySatisfied,
    /// Elevation is useful and this exact original must be persisted first.
    WriteNeeded(RemediationOriginal),
}

/// Availability is intentionally coarse and machine-readable. The settings UI
/// owns localized explanation prose; backend code must not guess languages.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OperationAvailability {
    Available,
    AlreadySatisfied,
    PrerequisitesUnknown,
    /// A system administrator policy owns the requested effective state, so
    /// writing the user's local setting would be misleading or ineffective.
    PolicyBlocked,
    NotApplicableToHardware,
}

pub fn availability(
    caps: &crate::sleepcap::SleepCapabilities,
    operation: RemediationOperation,
) -> OperationAvailability {
    match operation {
        RemediationOperation::HibernateOn | RemediationOperation::HibernateOff => {
            if caps.hibernation == crate::sleepcap::HibernationStatus::Unsupported {
                return OperationAvailability::NotApplicableToHardware;
            }
            let enabled = match caps.hibernation {
                crate::sleepcap::HibernationStatus::Enabled => Some(true),
                crate::sleepcap::HibernationStatus::Disabled => Some(false),
                crate::sleepcap::HibernationStatus::Unsupported => unreachable!(),
                crate::sleepcap::HibernationStatus::Unknown => None,
            };
            let Some(enabled) = enabled else {
                return OperationAvailability::PrerequisitesUnknown;
            };
            let wanted = operation == RemediationOperation::HibernateOn;
            if enabled == wanted {
                OperationAvailability::AlreadySatisfied
            } else {
                OperationAvailability::Available
            }
        }
        RemediationOperation::FastStartupOn | RemediationOperation::FastStartupOff => {
            let Some(policy_forced_on) = caps.fast_startup_policy_forced_on else {
                return OperationAvailability::PrerequisitesUnknown;
            };
            if policy_forced_on {
                // Microsoft's ADMX policy is force-on only. Under it the local
                // DWORD remains backup-worthy but cannot make hybrid shutdown
                // effective-off, so offering a forward disable write would be
                // a false promise.
                return if operation == RemediationOperation::FastStartupOn {
                    OperationAvailability::AlreadySatisfied
                } else {
                    OperationAvailability::PolicyBlocked
                };
            }
            let Some(enabled) = caps.fast_startup_enabled else {
                return OperationAvailability::PrerequisitesUnknown;
            };
            let wanted = operation == RemediationOperation::FastStartupOn;
            if enabled == wanted {
                OperationAvailability::AlreadySatisfied
            } else {
                OperationAvailability::Available
            }
        }
        RemediationOperation::AoAcOverrideApply => {
            if !caps.aoac_override_relevant() {
                return OperationAvailability::NotApplicableToHardware;
            }
            if caps.aoac_override_present.is_none() {
                return OperationAvailability::PrerequisitesUnknown;
            }
            if caps.aoac_override_value == Some(0) {
                OperationAvailability::AlreadySatisfied
            } else {
                OperationAvailability::Available
            }
        }
        // Rollback availability is decided by the persisted backup, not by
        // hardware support: even after a firmware/capability change the exact
        // registry restore remains meaningful.
        RemediationOperation::AoAcOverrideRestore(_) => OperationAvailability::Available,
        // Report generation is an internal helper operation, not a settings
        // remediation row; availability is therefore trivial here.
        RemediationOperation::GenerateDetailedReports { .. } => OperationAvailability::Available,
    }
}

/// Capture the pre-write original for a forward remediation. This pure mapping
/// is deliberately separate from the elevated write: the app persists it before
/// ShellExecute `runas` starts.
pub fn prepare_operation(
    caps: &crate::sleepcap::SleepCapabilities,
    operation: RemediationOperation,
) -> Result<PrepareOutcome, String> {
    match availability(caps, operation) {
        OperationAvailability::AlreadySatisfied => return Ok(PrepareOutcome::AlreadySatisfied),
        OperationAvailability::PrerequisitesUnknown => {
            return Err("current power capability state could not be read reliably".to_owned())
        }
        OperationAvailability::PolicyBlocked => {
            return Err(
                "Fast Startup is forced on by the system administrator policy; writing the local value cannot disable it"
                    .to_owned(),
            )
        }
        OperationAvailability::NotApplicableToHardware => {
            return Err(
                "this remediation does not apply to the detected hardware sleep model".to_owned(),
            )
        }
        OperationAvailability::Available => {}
    }
    match operation {
        RemediationOperation::HibernateOn | RemediationOperation::HibernateOff => {
            let enabled = caps.hibernation == crate::sleepcap::HibernationStatus::Enabled;
            Ok(PrepareOutcome::WriteNeeded(RemediationOriginal::Boolean(
                enabled,
            )))
        }
        RemediationOperation::FastStartupOn | RemediationOperation::FastStartupOff => {
            let enabled = caps
                .fast_startup_enabled
                .ok_or_else(|| "HiberbootEnabled state is unknown".to_owned())?;
            Ok(PrepareOutcome::WriteNeeded(RemediationOriginal::Boolean(
                enabled,
            )))
        }
        RemediationOperation::AoAcOverrideApply => {
            let original = if caps.aoac_override_present == Some(true) {
                Some(caps.aoac_override_value.ok_or_else(|| {
                    "PlatformAoAcOverride exists but its DWORD value is unknown".to_owned()
                })?)
            } else {
                None
            };
            Ok(PrepareOutcome::WriteNeeded(
                RemediationOriginal::RegistryValue(original),
            ))
        }
        RemediationOperation::AoAcOverrideRestore(_) => Err(
            "rollback operations already carry their exact original; no fresh capture is needed"
                .to_owned(),
        ),
        RemediationOperation::GenerateDetailedReports { .. } => Err(
            "report generation is not a state-changing remediation and needs no backup".to_owned(),
        ),
    }
}

/// Reverse helper operation for one captured original. This is a pure mapping,
/// unit-tested independently of elevation.
pub fn rollback_operation(
    forward: RemediationOperation,
    original: RemediationOriginal,
) -> Result<RemediationOperation, String> {
    match (forward, original) {
        (RemediationOperation::HibernateOn, RemediationOriginal::Boolean(true)) => {
            Ok(RemediationOperation::HibernateOn)
        }
        (RemediationOperation::HibernateOn, RemediationOriginal::Boolean(false)) => {
            Ok(RemediationOperation::HibernateOff)
        }
        (RemediationOperation::FastStartupOn, RemediationOriginal::Boolean(true)) => {
            Ok(RemediationOperation::FastStartupOn)
        }
        (RemediationOperation::FastStartupOn, RemediationOriginal::Boolean(false)) => {
            Ok(RemediationOperation::FastStartupOff)
        }
        (RemediationOperation::FastStartupOff, RemediationOriginal::Boolean(true)) => {
            Ok(RemediationOperation::FastStartupOn)
        }
        (RemediationOperation::FastStartupOff, RemediationOriginal::Boolean(false)) => {
            Ok(RemediationOperation::FastStartupOff)
        }
        (RemediationOperation::AoAcOverrideApply, RemediationOriginal::RegistryValue(value)) => {
            Ok(RemediationOperation::AoAcOverrideRestore(value))
        }
        _ => Err(format!(
            "no rollback mapping for {} with original {original:?}",
            forward.stable_label()
        )),
    }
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
fn hiberboot_key() -> Result<winreg::RegKey, String> {
    use winreg::enums::HKEY_LOCAL_MACHINE;
    winreg::RegKey::predef(HKEY_LOCAL_MACHINE)
        .create_subkey(r"SYSTEM\CurrentControlSet\Control\Session Manager\Power")
        .map(|(key, _)| key)
        .map_err(|err| format!("open HKLM Session Manager\\Power for write: {err}"))
}

#[cfg(windows)]
fn power_key() -> Result<winreg::RegKey, String> {
    use winreg::enums::HKEY_LOCAL_MACHINE;
    winreg::RegKey::predef(HKEY_LOCAL_MACHINE)
        .create_subkey(r"SYSTEM\CurrentControlSet\Control\Power")
        .map(|(key, _)| key)
        .map_err(|err| format!("open HKLM Control\\Power for write: {err}"))
}

#[cfg(windows)]
fn read_hiberboot() -> Result<bool, String> {
    use winreg::enums::HKEY_LOCAL_MACHINE;
    winreg::RegKey::predef(HKEY_LOCAL_MACHINE)
        .open_subkey(r"SYSTEM\CurrentControlSet\Control\Session Manager\Power")
        .and_then(|key| key.get_value::<u32, _>("HiberbootEnabled"))
        .map(|value| value != 0)
        .map_err(|err| format!("read HiberbootEnabled verification: {err}"))
}

#[cfg(windows)]
fn write_hiberboot(enabled: bool) -> Result<(), String> {
    hiberboot_key()?
        .set_value::<u32, _>("HiberbootEnabled", &(enabled as u32))
        .map_err(|err| format!("write HiberbootEnabled={}: {err}", enabled as u32))
}

#[cfg(windows)]
fn read_aoac_override() -> Result<Option<u32>, String> {
    use winreg::enums::HKEY_LOCAL_MACHINE;
    let key = winreg::RegKey::predef(HKEY_LOCAL_MACHINE)
        .open_subkey(r"SYSTEM\CurrentControlSet\Control\Power")
        .map_err(|err| format!("open HKLM Control\\Power for verification: {err}"))?;
    match key.get_value::<u32, _>("PlatformAoAcOverride") {
        Ok(value) => Ok(Some(value)),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(format!("read PlatformAoAcOverride verification: {err}")),
    }
}

#[cfg(windows)]
fn write_aoac_override(value: Option<u32>) -> Result<(), String> {
    let key = power_key()?;
    match value {
        Some(value) => key
            .set_value::<u32, _>("PlatformAoAcOverride", &value)
            .map_err(|err| format!("write PlatformAoAcOverride={value}: {err}")),
        None => match key.delete_value("PlatformAoAcOverride") {
            Ok(()) => Ok(()),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(err) => Err(format!("delete PlatformAoAcOverride: {err}")),
        },
    }
}

#[cfg(windows)]
fn verify_operation(operation: RemediationOperation) -> Result<String, String> {
    match operation {
        RemediationOperation::HibernateOn | RemediationOperation::HibernateOff => {
            let output = run_powercfg(&["/a"])?;
            let states = crate::sleepcap::parse_powercfg_a(&output);
            let mut policy_errors = Vec::new();
            let policy = crate::sleepcap::read_hibernate_policy_enabled(&mut policy_errors);
            let status = crate::sleepcap::hibernation_status_with_policy(&states, policy);
            let wanted_enabled = operation == RemediationOperation::HibernateOn;
            let actual_enabled = status == crate::sleepcap::HibernationStatus::Enabled;
            if actual_enabled == wanted_enabled {
                Ok(format!(
                    "hibernation verified {}",
                    if actual_enabled {
                        "enabled"
                    } else {
                        "disabled"
                    }
                ))
            } else {
                Err(format!(
                    "hibernate write returned success but powercfg /a now reports {status:?}"
                ))
            }
        }
        RemediationOperation::FastStartupOn | RemediationOperation::FastStartupOff => {
            let wanted = operation == RemediationOperation::FastStartupOn;
            let actual = read_hiberboot()?;
            if actual == wanted {
                Ok(format!("HiberbootEnabled verified as {}", actual as u32))
            } else {
                Err(format!(
                    "HiberbootEnabled verification mismatch: wanted {wanted}, got {actual}"
                ))
            }
        }
        RemediationOperation::AoAcOverrideApply => match read_aoac_override()? {
            Some(0) => Ok("PlatformAoAcOverride verified as 0; reboot required".to_owned()),
            other => Err(format!(
                "PlatformAoAcOverride verification mismatch: wanted Some(0), got {other:?}"
            )),
        },
        RemediationOperation::AoAcOverrideRestore(original) => {
            let actual = read_aoac_override()?;
            if actual == original {
                Ok("PlatformAoAcOverride original registry state verified".to_owned())
            } else {
                Err(format!(
                    "PlatformAoAcOverride verification mismatch: wanted {original:?}, got {actual:?}"
                ))
            }
        }
        RemediationOperation::GenerateDetailedReports { .. } => Err(
            "detailed report generation is verified by output-file presence, not registry state"
                .to_owned(),
        ),
    }
}

/// Execute one closed remediation operation. This function is called only in
/// the elevated helper process, never speculatively by the UI.
#[cfg(windows)]
pub fn perform_operation(operation: RemediationOperation) -> Result<String, String> {
    match operation {
        RemediationOperation::HibernateOn => {
            run_powercfg(&["/hibernate", "on"])?;
        }
        RemediationOperation::HibernateOff => {
            run_powercfg(&["/hibernate", "off"])?;
        }
        RemediationOperation::FastStartupOn => write_hiberboot(true)?,
        RemediationOperation::FastStartupOff => write_hiberboot(false)?,
        RemediationOperation::AoAcOverrideApply => write_aoac_override(Some(0))?,
        RemediationOperation::AoAcOverrideRestore(original) => write_aoac_override(original)?,
        RemediationOperation::GenerateDetailedReports { .. } => {
            return Err(
                "detailed report generation requires the helper job directory context".to_owned(),
            )
        }
    }
    verify_operation(operation)
}

#[cfg(not(windows))]
pub fn perform_operation(operation: RemediationOperation) -> Result<String, String> {
    let _ = operation;
    Err("sleep remediation operations are implemented only on Windows".to_owned())
}

#[cfg(windows)]
fn detailed_report_paths(dir: &Path, nonce: i64) -> (PathBuf, PathBuf) {
    (
        dir.join(format!("sleepstudy-{nonce}.html")),
        dir.join(format!("energy-{nonce}.html")),
    )
}

#[cfg(windows)]
fn generate_report_file(kind: &str, path: &Path, extra: &[&str]) -> Result<(), String> {
    let path_text = path.display().to_string();
    let mut args = vec![kind, "/output", path_text.as_str()];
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

/// Report generation inside the elevated helper. Output names derive only
/// from the validated numeric nonce and the job directory, so job-file content
/// cannot redirect privileged writes outside the user-selected report area.
#[cfg(windows)]
fn perform_detailed_reports_in_dir(
    output_dir: &Path,
    sleepstudy: bool,
    energy: bool,
    nonce: i64,
) -> Result<String, String> {
    let (sleepstudy_path, energy_path) = detailed_report_paths(output_dir, nonce);
    let mut generated = Vec::new();
    let mut errors = Vec::new();
    if sleepstudy {
        match generate_report_file("/sleepstudy", &sleepstudy_path, &[]) {
            Ok(()) => generated.push(sleepstudy_path.display().to_string()),
            Err(err) => errors.push(format!("sleepstudy: {err}")),
        }
    }
    if energy {
        match generate_report_file("/energy", &energy_path, &["/duration", "5"]) {
            Ok(()) => generated.push(energy_path.display().to_string()),
            Err(err) => errors.push(format!("energy: {err}")),
        }
    }
    if errors.is_empty() {
        Ok(if generated.is_empty() {
            "no detailed reports requested".to_owned()
        } else {
            format!("generated {} report file(s)", generated.len())
        })
    } else {
        Err(errors.join("; "))
    }
}

#[cfg(not(windows))]
fn perform_detailed_reports_in_dir(
    output_dir: &Path,
    sleepstudy: bool,
    energy: bool,
    nonce: i64,
) -> Result<String, String> {
    let _ = (output_dir, sleepstudy, energy, nonce);
    Err("powercfg detailed reports exist only on Windows".to_owned())
}

/// Entry point of the elevated helper copy. Like the ThrottleStop helper this
/// returns before application startup: no tray, no config write, no eframe.
pub fn run_helper_cli(job_path: &Path) -> i32 {
    let (operation, result_path) = match read_job_file(job_path) {
        Ok(values) => values,
        Err(err) => {
            eprintln!("minibook-toolkit sleep remediation helper: {err}");
            return 2;
        }
    };
    write_terminal_result(&result_path, "running", operation, "helper started", false);

    let outcome = match operation {
        RemediationOperation::GenerateDetailedReports {
            sleepstudy,
            energy,
            nonce,
        } => {
            let output_dir = job_path
                .parent()
                .ok_or_else(|| "helper job path has no parent directory".to_owned());
            output_dir
                .and_then(|dir| perform_detailed_reports_in_dir(dir, sleepstudy, energy, nonce))
        }
        other => perform_operation(other),
    };

    match outcome {
        Ok(detail) => {
            write_terminal_result(&result_path, "ok", operation, &detail, true);
            0
        }
        Err(detail) => {
            write_terminal_result(&result_path, "error", operation, &detail, false);
            1
        }
    }
}

pub fn helper_cli_arg() -> &'static str {
    HELPER_ARG
}

#[cfg(windows)]
fn wide_null(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(std::iter::once(0)).collect()
}

#[cfg(windows)]
fn shell_execute_error_message(code: isize) -> String {
    let explanation = match code {
        0 => "out of memory or resources",
        2 => "file not found",
        3 => "path not found",
        5 => "access denied",
        8 => "out of memory",
        26 => "sharing violation",
        27 => "incomplete or invalid file association",
        28 => "DDE timeout",
        29 => "DDE transaction failed",
        30 => "DDE busy",
        31 => "no association for the file type",
        32 => "DLL not found",
        1155 => "no application associated with the file",
        1223 => "the user canceled the UAC elevation prompt",
        _ => "ShellExecuteW failed",
    };
    format!("{explanation} (ShellExecuteW code {code})")
}

#[cfg(windows)]
pub fn launch_elevated_helper(job_path: &Path) -> Result<(), String> {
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

    let job_text = job_path.display().to_string();
    if job_text.contains('"') {
        return Err(format!(
            "helper job path {job_text} contains a quote and cannot be passed safely"
        ));
    }
    let exe = std::env::current_exe()
        .map_err(|err| format!("determine current minibook-toolkit executable path: {err}"))?;
    let params = format!("{} \"{}\"", HELPER_ARG, job_text);
    let operation = wide_null("runas");
    let file = wide_null(&exe.display().to_string());
    let parameters = wide_null(&params);
    const SW_HIDE: i32 = 0;
    let result = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            operation.as_ptr(),
            file.as_ptr(),
            parameters.as_ptr(),
            std::ptr::null(),
            SW_HIDE,
        )
    };
    if result <= 32 {
        return Err(shell_execute_error_message(result));
    }
    Ok(())
}

/// Complete parent-side operation. Must be called on a worker thread: UAC
/// consent and registry/powercfg verification are intentionally synchronous.
#[cfg(windows)]
pub fn run_with_elevation(operation: RemediationOperation) -> Result<RemediationReport, String> {
    use std::time::{SystemTime, UNIX_EPOCH};

    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis())
        .unwrap_or(0);
    let unique = format!("minibook-toolkit-sleepfix-{}-{nonce}", std::process::id());
    let job_path = std::env::temp_dir().join(format!("{unique}.job"));
    let result_path = std::env::temp_dir().join(format!("{unique}.result"));

    write_job_file(&job_path, &result_path, operation)?;
    if let Err(err) = launch_elevated_helper(&job_path) {
        let _ = fs::remove_file(&job_path);
        let _ = fs::remove_file(&result_path);
        return Err(err);
    }

    wait_for_helper_result(&job_path, &result_path)
}

#[cfg(windows)]
fn wait_for_helper_result(
    job_path: &Path,
    result_path: &Path,
) -> Result<RemediationReport, String> {
    use std::time::{Duration, Instant};

    let deadline = Instant::now() + Duration::from_secs(45);
    loop {
        if result_path.exists() {
            match parse_terminal_result(result_path) {
                Ok(Some(outcome)) => {
                    let _ = fs::remove_file(job_path);
                    let _ = fs::remove_file(result_path);
                    return outcome;
                }
                Ok(None) => {}
                Err(err) => {
                    let _ = fs::remove_file(job_path);
                    let _ = fs::remove_file(result_path);
                    return Err(err);
                }
            }
        }
        if Instant::now() >= deadline {
            let _ = fs::remove_file(job_path);
            let _ = fs::remove_file(result_path);
            return Err(
                "elevated sleep remediation helper did not produce a result within 45 s; it may have failed to start or been closed before completion"
                    .to_owned(),
            );
        }
        std::thread::sleep(Duration::from_millis(200));
    }
}

/// Run only the needed read-only powercfg report generators through the
/// windowless elevated helper. Output names are numeric-nonce-derived and the
/// helper writes them strictly beside its job file in `output_dir`.
#[cfg(windows)]
pub fn run_detailed_reports_with_elevation(
    output_dir: &Path,
    sleepstudy: bool,
    energy: bool,
    nonce: i64,
) -> Result<RemediationReport, String> {
    std::fs::create_dir_all(output_dir)
        .map_err(|err| format!("create {}: {err}", output_dir.display()))?;
    let job_path = output_dir.join(format!("minibook-toolkit-report-{nonce}.job"));
    let result_path = result_path_for_job(&job_path);
    let operation = RemediationOperation::GenerateDetailedReports {
        sleepstudy,
        energy,
        nonce,
    };
    write_job_file(&job_path, &result_path, operation)?;
    if let Err(err) = launch_elevated_helper(&job_path) {
        let _ = fs::remove_file(&job_path);
        let _ = fs::remove_file(&result_path);
        return Err(err);
    }
    wait_for_helper_result(&job_path, &result_path)
}

#[cfg(not(windows))]
pub fn run_detailed_reports_with_elevation(
    output_dir: &Path,
    sleepstudy: bool,
    energy: bool,
    nonce: i64,
) -> Result<RemediationReport, String> {
    let _ = (output_dir, sleepstudy, energy, nonce);
    Err("elevated detailed reports are only implemented on Windows".to_owned())
}

#[cfg(not(windows))]
pub fn run_with_elevation(operation: RemediationOperation) -> Result<RemediationReport, String> {
    let _ = operation;
    Err("sleep remediation is only implemented on Windows".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sleepcap::{CapabilityState, HibernationStatus, SleepCapabilities, SleepStates};

    fn caps() -> SleepCapabilities {
        SleepCapabilities {
            states: SleepStates::default(),
            hibernation: HibernationStatus::Disabled,
            fast_startup_enabled: Some(true),
            fast_startup_policy_forced_on: Some(false),
            aoac_override_present: Some(false),
            aoac_override_value: None,
            wake_timers: Default::default(),
            active_scheme: None,
            active_actions: Default::default(),
            battery_present: Some(true),
            hardware: Default::default(),
            probe_errors: Vec::new(),
            windows_platform: true,
        }
    }

    #[test]
    fn operation_labels_are_stable_machine_keys() {
        assert_eq!(
            RemediationOperation::HibernateOn.stable_label(),
            "hibernate_on"
        );
        assert_eq!(
            RemediationOperation::FastStartupOff.stable_label(),
            "fast_startup_off"
        );
        assert_eq!(
            RemediationOperation::AoAcOverrideRestore(Some(7)).stable_label(),
            "aoac_override_restore"
        );
    }

    #[test]
    fn job_roundtrip_preserves_closed_operation_and_result_path() {
        let unique = format!(
            "minibook-toolkit-remediation-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        let dir = std::env::temp_dir().join(unique);
        std::fs::create_dir_all(&dir).unwrap();
        let job = dir.join("job.job");
        let result = result_path_for_job(&job);
        write_job_file(
            &job,
            &result,
            RemediationOperation::AoAcOverrideRestore(Some(42)),
        )
        .unwrap();
        let parsed = read_job_file(&job).unwrap();
        assert_eq!(
            parsed.0,
            RemediationOperation::AoAcOverrideRestore(Some(42))
        );
        assert_eq!(parsed.1, result);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn report_operation_roundtrip_preserves_flags_and_nonce() {
        let operation = RemediationOperation::GenerateDetailedReports {
            sleepstudy: true,
            energy: false,
            nonce: 12345,
        };
        let mut values = std::collections::BTreeMap::new();
        for (key, value) in operation_pairs(operation) {
            values.insert(key, value);
        }
        assert_eq!(parse_operation(&values), Ok(operation));
    }

    #[test]
    fn redirected_result_path_is_rejected() {
        let unique = format!(
            "minibook-toolkit-remediation-redirection-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        let dir = std::env::temp_dir().join(unique);
        std::fs::create_dir_all(&dir).unwrap();
        let job = dir.join("job.job");
        write_job_file(
            &job,
            &dir.join("attacker-controlled-result"),
            RemediationOperation::FastStartupOff,
        )
        .unwrap();
        assert!(read_job_file(&job).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn terminal_result_roundtrip_preserves_report() {
        let unique = format!(
            "minibook-toolkit-remediation-result-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        let dir = std::env::temp_dir().join(unique);
        std::fs::create_dir_all(&dir).unwrap();
        let result_path = dir.join("result");
        write_terminal_result(
            &result_path,
            "ok",
            RemediationOperation::FastStartupOff,
            "verified off",
            true,
        );
        let parsed = parse_terminal_result(&result_path)
            .unwrap()
            .unwrap()
            .unwrap();
        assert_eq!(parsed.operation, RemediationOperation::FastStartupOff);
        assert_eq!(parsed.detail, "verified off");
        assert!(parsed.verified);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn prepare_captures_original_only_when_write_is_needed() {
        let mut caps = caps();
        assert_eq!(
            prepare_operation(&caps, RemediationOperation::HibernateOn),
            Ok(PrepareOutcome::WriteNeeded(RemediationOriginal::Boolean(
                false
            )))
        );
        assert_eq!(
            prepare_operation(&caps, RemediationOperation::FastStartupOff),
            Ok(PrepareOutcome::WriteNeeded(RemediationOriginal::Boolean(
                true
            )))
        );

        caps.hibernation = HibernationStatus::Enabled;
        assert_eq!(
            prepare_operation(&caps, RemediationOperation::HibernateOn),
            Ok(PrepareOutcome::AlreadySatisfied)
        );
    }

    #[test]
    fn fast_startup_force_on_policy_blocks_forward_disable() {
        let mut caps = caps();
        assert_eq!(
            availability(&caps, RemediationOperation::FastStartupOff),
            OperationAvailability::Available
        );

        caps.fast_startup_policy_forced_on = Some(true);
        assert_eq!(
            availability(&caps, RemediationOperation::FastStartupOn),
            OperationAvailability::AlreadySatisfied
        );
        assert_eq!(
            availability(&caps, RemediationOperation::FastStartupOff),
            OperationAvailability::PolicyBlocked
        );
        assert!(prepare_operation(&caps, RemediationOperation::FastStartupOff)
            .expect_err("policy-blocked write must not be prepared")
            .contains("administrator policy"));

        caps.fast_startup_policy_forced_on = None;
        assert_eq!(
            availability(&caps, RemediationOperation::FastStartupOff),
            OperationAvailability::PrerequisitesUnknown
        );
    }

    #[test]
    fn aoac_apply_is_available_only_for_s0ix_without_s3() {
        let mut caps = caps();
        assert_eq!(
            availability(&caps, RemediationOperation::AoAcOverrideApply),
            OperationAvailability::NotApplicableToHardware
        );

        caps.states.s0_low_power_idle = CapabilityState::Available;
        caps.states.s3 = CapabilityState::Unavailable;
        assert_eq!(
            availability(&caps, RemediationOperation::AoAcOverrideApply),
            OperationAvailability::Available
        );
        assert_eq!(
            prepare_operation(&caps, RemediationOperation::AoAcOverrideApply),
            Ok(PrepareOutcome::WriteNeeded(
                RemediationOriginal::RegistryValue(None)
            ))
        );

        caps.states.s3 = CapabilityState::Available;
        assert_eq!(
            availability(&caps, RemediationOperation::AoAcOverrideApply),
            OperationAvailability::NotApplicableToHardware
        );
    }

    #[test]
    fn rollback_mapping_preserves_registry_absence() {
        assert_eq!(
            rollback_operation(
                RemediationOperation::FastStartupOff,
                RemediationOriginal::Boolean(true)
            ),
            Ok(RemediationOperation::FastStartupOn)
        );
        assert_eq!(
            rollback_operation(
                RemediationOperation::AoAcOverrideApply,
                RemediationOriginal::RegistryValue(None)
            ),
            Ok(RemediationOperation::AoAcOverrideRestore(None))
        );
        assert!(rollback_operation(
            RemediationOperation::HibernateOn,
            RemediationOriginal::RegistryValue(None)
        )
        .is_err());
    }

    #[test]
    fn malformed_restore_encoding_is_rejected_not_executed() {
        let mut values = std::collections::BTreeMap::new();
        values.insert("operation".to_owned(), "aoac_override_restore".to_owned());
        values.insert("aoac_restore".to_owned(), "surprise-shell-text".to_owned());
        assert!(parse_operation(&values).is_err());
        values.insert("operation".to_owned(), "rm -rf /".to_owned());
        assert!(parse_operation(&values).is_err());
    }
}
