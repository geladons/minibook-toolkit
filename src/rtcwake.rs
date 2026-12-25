//! Crash-safe RTCWAKE (allow wake timers) convergence for the sleep guardian.
//!
//! Windows can block ordinary process-local wake timers independently on AC
//! and DC. The validation machine shipped with AC=enabled/DC=disabled, which
//! makes battery escalation impossible until the DC branch is enabled. This
//! module treats that as managed system state with the same state-machine
//! invariant as the round-7 power writers:
//!
//! ```text
//! enable:  capture originals -> merge into config backup -> save config -> write converged values
//! disable: write backup values back -> clear backup only after success
//! ```
//!
//! Entries are never overwritten once captured. Writes are restricted to
//! backup-covered schemes, so a scheme whose original value is unknown is
//! never mutated. Partial guardian policies converge to a mixed state: the
//! managed branch becomes 1 (Enable) while the unmanaged branch is written
//! back to its original value. The backup is cleared only when both guardian
//! thresholds are zero and the full restore succeeds.

use std::collections::BTreeMap;

use crate::sleepguardian::GuardianThresholds;

/// RTCWAKE index 1: Enable. Index 2 (important timers only) is not assumed to
/// include application waitable timers; the validation machine's working AC
/// path uses index 1, and the guardian must not guess otherwise.
pub const RTCWAKE_ENABLE: u32 = 1;

/// Converged AC/DC values for one scheme given its captured original values.
/// A zero threshold means that branch is not managed and returns to the
/// original user/system value; a nonzero threshold requires ordinary wake
/// timers and therefore index 1.
pub fn desired_values(
    thresholds: GuardianThresholds,
    original: [u32; 2],
) -> [u32; 2] {
    [
        if thresholds.ac_minutes == 0 {
            original[0]
        } else {
            RTCWAKE_ENABLE
        },
        if thresholds.dc_minutes == 0 {
            original[1]
        } else {
            RTCWAKE_ENABLE
        },
    ]
}

/// True when at least one branch requires guardian wake timers.
pub fn guardian_needs_timers(thresholds: GuardianThresholds) -> bool {
    thresholds.ac_minutes != 0 || thresholds.dc_minutes != 0
}

/// Captured originals for every readable target scheme. A scheme absent from
/// `values` is never written by the apply phase.
pub struct CaptureResult {
    pub values: BTreeMap<String, [u32; 2]>,
    pub errors: Vec<String>,
}

/// Worker capture phase: target all MiniBook Toolkit schemes plus a foreign active
/// scheme, exactly like agent mode. The guardian must still work if the user
/// is temporarily outside a product scheme; backup/restore makes that write
/// recoverable rather than a hidden permanent foreign mutation.
#[cfg(windows)]
pub fn capture_phase(configured: &[String]) -> CaptureResult {
    use crate::backend::windows as win;

    let active = win::active_scheme_guid_string().unwrap_or_default();
    let targets = crate::agent::target_schemes(configured, &active);
    capture_values(&targets)
}

#[cfg(windows)]
pub fn capture_values(schemes: &[String]) -> CaptureResult {
    use crate::backend::windows as win;

    let mut result = CaptureResult {
        values: BTreeMap::new(),
        errors: Vec::new(),
    };
    for scheme in schemes {
        match win::read_wake_timer_setting(scheme) {
            Ok((ac, dc)) => {
                result.values.insert(scheme.clone(), [ac, dc]);
            }
            Err(err) => result
                .errors
                .push(format!("read RTCWAKE of {scheme}: {err}")),
        }
    }
    result
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ApplyReport {
    pub written: usize,
    pub already_correct: usize,
}

/// Worker apply phase. `backup` is authoritative for original values; the
/// caller must already have merged and persisted it. `current` is the capture
/// snapshot used only to skip idempotent writes. Unknown current state does
/// not block writing because the backup itself is the crash-safety boundary.
#[cfg(windows)]
pub fn apply_values(
    backup: &BTreeMap<String, [u32; 2]>,
    thresholds: GuardianThresholds,
    current: &BTreeMap<String, [u32; 2]>,
) -> Result<ApplyReport, String> {
    use crate::backend::windows as win;

    let mut errors = Vec::new();
    let mut written = 0;
    let mut already_correct = 0;
    for (scheme, original) in backup {
        let wanted = desired_values(thresholds, *original);
        if current.get(scheme) == Some(&wanted) {
            already_correct += 1;
            continue;
        }
        match win::write_wake_timer_setting(scheme, wanted[0], wanted[1]) {
            Ok(()) => written += 1,
            Err(err) => errors.push(format!(
                "write RTCWAKE={wanted:?} to {scheme}: {err}"
            )),
        }
    }
    if written > 0 {
        if let Err(err) = win::reactivate_active_scheme() {
            errors.push(format!("reactivate active scheme: {err}"));
        }
    }
    if errors.is_empty() {
        Ok(ApplyReport {
            written,
            already_correct,
        })
    } else {
        Err(errors.join("; "))
    }
}

/// Worker restore phase. User-deleted schemes count as trivially restored and
/// are returned separately so the caller can drop their backup entries.
#[cfg(windows)]
pub fn restore_values(
    backup: &BTreeMap<String, [u32; 2]>,
) -> (Result<(), String>, Vec<String>) {
    use crate::backend::windows as win;

    let mut errors = Vec::new();
    let mut vanished = Vec::new();
    let mut wrote_any = false;
    for (scheme, values) in backup {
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
        match win::write_wake_timer_setting(scheme, values[0], values[1]) {
            Ok(()) => wrote_any = true,
            Err(err) => errors.push(format!("restore RTCWAKE of {scheme}: {err}")),
        }
    }
    if wrote_any {
        if let Err(err) = win::reactivate_active_scheme() {
            errors.push(format!("reactivate active scheme: {err}"));
        }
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
    "RTCWAKE power-scheme management is implemented only on Windows".to_owned()
}

#[cfg(not(windows))]
pub fn capture_phase(configured: &[String]) -> CaptureResult {
    capture_values(configured)
}

#[cfg(not(windows))]
pub fn capture_values(schemes: &[String]) -> CaptureResult {
    let _ = schemes;
    CaptureResult {
        values: BTreeMap::new(),
        errors: vec![unsupported()],
    }
}

#[cfg(not(windows))]
pub fn apply_values(
    backup: &BTreeMap<String, [u32; 2]>,
    thresholds: GuardianThresholds,
    current: &BTreeMap<String, [u32; 2]>,
) -> Result<ApplyReport, String> {
    let _ = (backup, thresholds, current);
    Err(unsupported())
}

#[cfg(not(windows))]
pub fn restore_values(
    backup: &BTreeMap<String, [u32; 2]>,
) -> (Result<(), String>, Vec<String>) {
    let _ = backup;
    (Err(unsupported()), Vec::new())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn desired_values_manage_only_nonzero_branches() {
        let values = desired_values(
            GuardianThresholds {
                ac_minutes: 0,
                dc_minutes: 120,
            },
            [2, 0],
        );
        assert_eq!(values, [2, RTCWAKE_ENABLE]);

        let values = desired_values(
            GuardianThresholds {
                ac_minutes: 30,
                dc_minutes: 0,
            },
            [0, 2],
        );
        assert_eq!(values, [RTCWAKE_ENABLE, 2]);
    }

    #[test]
    fn desired_values_restore_originals_when_fully_disabled() {
        let values = desired_values(
            GuardianThresholds {
                ac_minutes: 0,
                dc_minutes: 0,
            },
            [2, 0],
        );
        assert_eq!(values, [2, 0]);
    }

    #[test]
    fn timer_requirement_is_branch_independent() {
        assert!(!guardian_needs_timers(GuardianThresholds {
            ac_minutes: 0,
            dc_minutes: 0,
        }));
        assert!(guardian_needs_timers(GuardianThresholds {
            ac_minutes: 1,
            dc_minutes: 0,
        }));
        assert!(guardian_needs_timers(GuardianThresholds {
            ac_minutes: 0,
            dc_minutes: 1,
        }));
    }
}
