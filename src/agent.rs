//! Agent-mode lid-close and idle-sleep orchestration.
//!
//! The execution-state half of agent mode lives in [`crate::execstate`] and
//! is applied in-process. This module owns the persistent halves: lid close
//! is a hardware button that execution-state requests cannot intercept, and
//! the ordinary idle sleep timer keeps running while a power request only
//! delays it, so agent mode rewrites two settings in every power scheme the
//! product can activate — plus a foreign active scheme, so the protection is
//! real even when the machine is currently outside the PowerMode schemes:
//!
//! * `LIDACTION` (lid close action) -> 0 = do nothing;
//! * `STANDBYIDLE` (sleep-after idle timeout) -> 0 = never.
//!
//! The STANDBYIDLE half was added in round 6 after independent validation
//! (defect D2) showed that the "never sleep" promise was contradicted by the
//! untouched 1800/900 second idle timeouts still visible in Windows Settings.
//!
//! Crash safety is the central design constraint. The operations form a small
//! state machine held in the user configuration:
//!
//! ```text
//! enable:  capture originals -> merge into config backups -> write zeros -> reactivate
//! disable: write backup values back -> reactivate -> clear backups on success
//! ```
//!
//! Invariants that make every interruption recoverable:
//!
//! * Backup entries are merged before any write happens and are never
//!   overwritten once present, so the backups always describe the state
//!   before agent mode first engaged — never our own zeros.
//! * Zeros are written exactly to the schemes present in the backup, i.e. only
//!   to schemes whose original values are known and restorable.
//! * Startup convergence: `agent_mode = true` re-runs the enable chain
//!   (idempotent), and a non-empty backup with `agent_mode = false` means an
//!   interrupted restore, which is then completed.
//!
//! All powercfg work happens on short-lived worker threads through
//! `run_powercfg`'s centralized `CREATE_NO_WINDOW` spawn path; the UI thread
//! only orchestrates.

use std::collections::BTreeMap;

/// Target schemes for the agent rewrite: every configured PowerMode scheme
/// plus the currently active scheme when it is a foreign one. Duplicates are
/// removed while preserving a deterministic order (configured schemes first,
/// foreign active last) so worker behavior and logs are reproducible.
pub fn target_schemes(configured: &[String], active_scheme: &str) -> Vec<String> {
    let active = active_scheme.to_ascii_lowercase();
    let mut result: Vec<String> = Vec::new();
    for scheme in configured {
        let lower = scheme.to_ascii_lowercase();
        if !result.contains(&lower) {
            result.push(lower);
        }
    }
    if !active.is_empty() && !result.contains(&active) {
        result.push(active);
    }
    result
}

/// Merge freshly captured values into the backup without overwriting existing
/// entries. Returns how many entries were newly inserted. Existing entries are
/// the pre-agent originals; re-captured values could already be our own zeros
/// after a crash, so overwriting is never correct.
pub fn merge_backup(
    backup: &mut BTreeMap<String, [u32; 2]>,
    captured: &BTreeMap<String, [u32; 2]>,
) -> usize {
    let mut inserted = 0;
    for (scheme, values) in captured {
        if !backup.contains_key(scheme) {
            backup.insert(scheme.clone(), *values);
            inserted += 1;
        }
    }
    inserted
}

/// Captured pre-agent values of both persistent settings for every readable
/// target scheme. A scheme missing from one of the maps could not be read and
/// is therefore never written for that setting.
pub struct CaptureResult {
    pub lid: BTreeMap<String, [u32; 2]>,
    pub sleep: BTreeMap<String, [u32; 2]>,
    pub errors: Vec<String>,
}

/// Worker entry point for the capture phase: resolve the target scheme list
/// (configured PowerMode schemes plus a foreign active scheme) and read all
/// of their LIDACTION and STANDBYIDLE values. Runs entirely off the UI thread.
#[cfg(windows)]
pub fn capture_phase(configured: &[String]) -> CaptureResult {
    use crate::backend::windows as win;

    let active = win::active_scheme_guid_string().unwrap_or_default();
    let targets = target_schemes(configured, &active);
    capture_agent_values(&targets)
}

/// Worker phase: read the current LIDACTION and STANDBYIDLE values of every
/// target scheme. Schemes that fail to read are skipped — never written
/// later — because a value that cannot be captured cannot be restored.
#[cfg(windows)]
pub fn capture_agent_values(schemes: &[String]) -> CaptureResult {
    use crate::backend::windows as win;

    let mut result = CaptureResult {
        lid: BTreeMap::new(),
        sleep: BTreeMap::new(),
        errors: Vec::new(),
    };
    for scheme in schemes {
        match win::read_lid_action(scheme) {
            Ok((ac, dc)) => {
                result.lid.insert(scheme.clone(), [ac, dc]);
            }
            Err(err) => {
                result.errors.push(format!("read LIDACTION of {scheme}: {err}"));
            }
        }
        match win::read_standby_idle(scheme) {
            Ok((ac, dc)) => {
                result.sleep.insert(scheme.clone(), [ac, dc]);
            }
            Err(err) => {
                result
                    .errors
                    .push(format!("read STANDBYIDLE of {scheme}: {err}"));
            }
        }
    }
    result
}

/// Worker phase: write LIDACTION "do nothing" (0) and STANDBYIDLE "never" (0)
/// to every given scheme and reactivate the active scheme so the new values
/// apply immediately. Writing is restricted to backup-covered schemes by the
/// caller; both AC and DC branches are written so behavior survives
/// charger-state changes.
#[cfg(windows)]
pub fn apply_agent_zeros(schemes: &[String]) -> Result<(), String> {
    use crate::backend::windows as win;

    let mut errors = Vec::new();
    for scheme in schemes {
        if let Err(err) = win::write_lid_action(scheme, 0, 0) {
            errors.push(format!("write LIDACTION=0 to {scheme}: {err}"));
        }
        if let Err(err) = win::write_standby_idle(scheme, 0, 0) {
            errors.push(format!("write STANDBYIDLE=0 to {scheme}: {err}"));
        }
    }
    if let Err(err) = win::reactivate_active_scheme() {
        errors.push(format!("reactivate active scheme: {err}"));
    }
    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors.join("; "))
    }
}

/// Worker phase: write the backed-up original values back. Schemes the user
/// deleted in the meantime count as trivially restored — there is nothing
/// left to restore into — and are reported separately so the caller can drop
/// their backup entries as well. The union of both backup maps is covered so
/// a partially captured original never strands a zero.
#[cfg(windows)]
pub fn restore_agent_values(
    lid_backup: &BTreeMap<String, [u32; 2]>,
    sleep_backup: &BTreeMap<String, [u32; 2]>,
) -> (Result<(), String>, Vec<String>) {
    use crate::backend::windows as win;

    let mut schemes: Vec<String> = lid_backup.keys().cloned().collect();
    for scheme in sleep_backup.keys() {
        if !schemes.contains(scheme) {
            schemes.push(scheme.clone());
        }
    }

    let mut errors = Vec::new();
    let mut vanished = Vec::new();
    for scheme in &schemes {
        match win::scheme_exists(scheme) {
            Ok(false) => {
                vanished.push(scheme.clone());
                continue;
            }
            Err(err) => {
                errors.push(format!("check existence of {scheme}: {err}"));
                continue;
            }
            Ok(true) => {}
        }
        if let Some(values) = lid_backup.get(scheme) {
            if let Err(err) = win::write_lid_action(scheme, values[0], values[1]) {
                errors.push(format!("restore LIDACTION of {scheme}: {err}"));
            }
        }
        if let Some(values) = sleep_backup.get(scheme) {
            if let Err(err) = win::write_standby_idle(scheme, values[0], values[1]) {
                errors.push(format!("restore STANDBYIDLE of {scheme}: {err}"));
            }
        }
    }
    if let Err(err) = win::reactivate_active_scheme() {
        errors.push(format!("reactivate active scheme: {err}"));
    }
    let result = if errors.is_empty() {
        Ok(())
    } else {
        Err(errors.join("; "))
    };
    (result, vanished)
}

#[cfg(not(windows))]
fn unsupported() -> String {
    "lid close action control is not implemented on this platform".to_owned()
}

#[cfg(not(windows))]
pub fn capture_phase(configured: &[String]) -> CaptureResult {
    capture_agent_values(configured)
}

#[cfg(not(windows))]
pub fn capture_agent_values(schemes: &[String]) -> CaptureResult {
    let _ = schemes;
    CaptureResult {
        lid: BTreeMap::new(),
        sleep: BTreeMap::new(),
        errors: vec![unsupported()],
    }
}

#[cfg(not(windows))]
pub fn apply_agent_zeros(schemes: &[String]) -> Result<(), String> {
    let _ = schemes;
    Err(unsupported())
}

#[cfg(not(windows))]
pub fn restore_agent_values(
    lid_backup: &BTreeMap<String, [u32; 2]>,
    sleep_backup: &BTreeMap<String, [u32; 2]>,
) -> (Result<(), String>, Vec<String>) {
    let _ = (lid_backup, sleep_backup);
    (Err(unsupported()), Vec::new())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn guid(name: &str) -> String {
        name.to_ascii_lowercase()
    }

    #[test]
    fn targets_are_configured_schemes_plus_foreign_active() {
        let configured = vec![guid("aaaa"), guid("bbbb"), guid("cccc")];
        assert_eq!(
            target_schemes(&configured, "dddd"),
            vec![guid("aaaa"), guid("bbbb"), guid("cccc"), guid("dddd")]
        );
    }

    #[test]
    fn active_powermode_scheme_is_not_duplicated() {
        let configured = vec![guid("aaaa"), guid("bbbb"), guid("cccc")];
        let targets = target_schemes(&configured, "BBBB");
        assert_eq!(targets, vec![guid("aaaa"), guid("bbbb"), guid("cccc")]);
    }

    #[test]
    fn targets_tolerate_duplicates_and_case_differences() {
        let configured = vec![guid("AAAA"), guid("aaaa")];
        assert_eq!(target_schemes(&configured, ""), vec![guid("aaaa")]);
    }

    #[test]
    fn merge_never_overwrites_existing_backup_entries() {
        let mut backup = BTreeMap::new();
        backup.insert(guid("aaaa"), [1, 1]);
        let mut captured = BTreeMap::new();
        captured.insert(guid("aaaa"), [0, 0]);
        captured.insert(guid("bbbb"), [2, 1]);
        let inserted = merge_backup(&mut backup, &captured);
        assert_eq!(inserted, 1);
        assert_eq!(backup[&guid("aaaa")], [1, 1]);
        assert_eq!(backup[&guid("bbbb")], [2, 1]);
    }
}
