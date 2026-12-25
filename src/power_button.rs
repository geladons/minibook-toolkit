//! Power-button action orchestration.
//!
//! Windows cannot deliver power-button presses to a userspace application: the
//! press is consumed by the ACPI/power manager, and a long press is an even
//! lower-level embedded-controller force-off. What Windows *does* expose is the
//! per-power-scheme action that the power manager performs after the press.
//! This module owns the crash-safe persistence choreography for that setting.
//!
//! The state machine intentionally mirrors agent mode's LIDACTION handling:
//!
//! ```text
//! non-default action: capture originals -> merge into config backup -> write action -> reactivate
//! system default:      write backup values back -> reactivate -> clear backup on success
//! ```
//!
//! Backup entries are merged before any write and are never overwritten once
//! present. They therefore describe the system state before minibook-toolkit first
//! managed the button, never one of minibook-toolkit's own later values. Writes are
//! limited to the three configured MiniBook Toolkit schemes: the action is per-scheme,
//! so writing all three makes behavior independent of the selected power mode
//! without silently modifying unrelated user schemes.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// User-facing power-button actions supported by the product.
///
/// The numeric indices are Windows' documented `PBUTTONACTION` values.
/// Hibernate (index 2) was verified writeable through powercfg on the round-7
/// machine — unlike the lid close action, `PBUTTONACTION` accepts the full
/// 0–4 range including hibernate and display-off. System Default is a
/// restore/not-managed state rather than a `powercfg` value.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PowerButtonAction {
    SystemDefault,
    DoNothing,
    DisplayOff,
    Sleep,
    Hibernate,
    ShutDown,
}

impl Default for PowerButtonAction {
    fn default() -> Self {
        Self::SystemDefault
    }
}

impl PowerButtonAction {
    pub const ALL: [Self; 6] = [
        Self::SystemDefault,
        Self::DoNothing,
        Self::DisplayOff,
        Self::Sleep,
        Self::Hibernate,
        Self::ShutDown,
    ];

    /// Windows `PBUTTONACTION` index, or None for the restore/not-managed state.
    pub fn windows_index(self) -> Option<u32> {
        match self {
            Self::SystemDefault => None,
            Self::DoNothing => Some(0),
            Self::Sleep => Some(1),
            Self::Hibernate => Some(2),
            Self::DisplayOff => Some(4),
            Self::ShutDown => Some(3),
        }
    }

    pub fn menu_label(self) -> &'static str {
        match self {
            Self::SystemDefault => "System default",
            Self::DoNothing => "Do nothing",
            Self::DisplayOff => "Display off",
            Self::Sleep => "Sleep",
            Self::Hibernate => "Hibernate",
            Self::ShutDown => "Shut down",
        }
    }

    pub fn menu_id(self) -> &'static str {
        match self {
            Self::SystemDefault => "settings.power_button.system_default",
            Self::DoNothing => "settings.power_button.do_nothing",
            Self::DisplayOff => "settings.power_button.display_off",
            Self::Sleep => "settings.power_button.sleep",
            Self::Hibernate => "settings.power_button.hibernate",
            Self::ShutDown => "settings.power_button.shut_down",
        }
    }
}

/// Configured MiniBook Toolkit schemes are the complete write scope for this feature.
/// The list is normalized because backend initialization and TOML overrides
/// can theoretically contain duplicate or differently cased GUIDs.
pub fn target_schemes(configured: &[String]) -> Vec<String> {
    let mut result = Vec::new();
    for scheme in configured {
        let lower = scheme.to_ascii_lowercase();
        if !lower.is_empty() && !result.contains(&lower) {
            result.push(lower);
        }
    }
    result
}

/// Merge freshly captured originals without overwriting existing entries.
/// This is the central crash-safety invariant: once a genuine pre-minibook-toolkit
/// value is known, later captures must never replace it with a value that the
/// application itself wrote.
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

/// Worker phase: read the current PBUTTONACTION values for all target schemes.
/// Schemes that fail to read are skipped, and therefore are never written,
/// because an unknown original cannot be restored.
#[cfg(windows)]
pub fn capture_values(schemes: &[String]) -> (BTreeMap<String, [u32; 2]>, Vec<String>) {
    use crate::backend::windows as win;

    let mut captured = BTreeMap::new();
    let mut errors = Vec::new();
    for scheme in schemes {
        match win::read_power_button_action(scheme) {
            Ok((ac, dc)) => {
                captured.insert(scheme.clone(), [ac, dc]);
            }
            Err(err) => errors.push(format!("read PBUTTONACTION of {scheme}: {err}")),
        }
    }
    (captured, errors)
}

/// True when either supply branch is managed (non-default). The backup/
/// restore state machine treats the setting atomically per scheme: managed
/// captures originals first, fully-unmanaged restores them.
pub fn branches_managed(ac: PowerButtonAction, dc: PowerButtonAction) -> bool {
    ac != PowerButtonAction::SystemDefault || dc != PowerButtonAction::SystemDefault
}

/// Worker phase: write the selected per-branch actions of every backup-
/// covered scheme and reactivate the active scheme. Since round 7 the
/// branches are independent: a branch set to System Default is never
/// written, so the pre-existing system/user value survives there. The
/// restore path still writes both branches back — safe because unmanaged
/// branches never deviated from their backed-up originals.
#[cfg(windows)]
pub fn apply_action_branches(
    schemes: &[String],
    ac: PowerButtonAction,
    dc: PowerButtonAction,
) -> Result<(), String> {
    use crate::backend::windows as win;

    let ac_index = ac.windows_index();
    let dc_index = dc.windows_index();
    if ac_index.is_none() && dc_index.is_none() {
        return Err("system default is a restore operation, not a powercfg index".to_owned());
    }
    let mut errors = Vec::new();
    for scheme in schemes {
        if let Some(index) = ac_index {
            if let Err(err) = win::write_power_button_action_ac(scheme, index) {
                errors.push(format!("write PBUTTONACTION AC={index} to {scheme}: {err}"));
            }
        }
        if let Some(index) = dc_index {
            if let Err(err) = win::write_power_button_action_dc(scheme, index) {
                errors.push(format!("write PBUTTONACTION DC={index} to {scheme}: {err}"));
            }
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

/// Worker phase: write backed-up originals back. User-deleted schemes count
/// as trivially restored and are returned separately so their backup entries
/// can be discarded instead of retried forever.
#[cfg(windows)]
pub fn restore_values(backup: &BTreeMap<String, [u32; 2]>) -> (Result<(), String>, Vec<String>) {
    use crate::backend::windows as win;

    let mut errors = Vec::new();
    let mut vanished = Vec::new();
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
        if let Err(err) = win::write_power_button_action(scheme, values[0], values[1]) {
            errors.push(format!("restore PBUTTONACTION of {scheme}: {err}"));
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
    "power button action control is not implemented on this platform".to_owned()
}

#[cfg(not(windows))]
pub fn capture_values(schemes: &[String]) -> (BTreeMap<String, [u32; 2]>, Vec<String>) {
    let _ = schemes;
    (BTreeMap::new(), vec![unsupported()])
}

#[cfg(not(windows))]
pub fn apply_action_branches(
    schemes: &[String],
    ac: PowerButtonAction,
    dc: PowerButtonAction,
) -> Result<(), String> {
    let _ = (schemes, ac, dc);
    Err(unsupported())
}

#[cfg(not(windows))]
pub fn restore_values(backup: &BTreeMap<String, [u32; 2]>) -> (Result<(), String>, Vec<String>) {
    let _ = backup;
    (Err(unsupported()), Vec::new())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_indices_match_documented_pbuttonaction_values() {
        assert_eq!(PowerButtonAction::SystemDefault.windows_index(), None);
        assert_eq!(PowerButtonAction::DoNothing.windows_index(), Some(0));
        assert_eq!(PowerButtonAction::Sleep.windows_index(), Some(1));
        assert_eq!(PowerButtonAction::Hibernate.windows_index(), Some(2));
        assert_eq!(PowerButtonAction::DisplayOff.windows_index(), Some(4));
        assert_eq!(PowerButtonAction::ShutDown.windows_index(), Some(3));
    }

    #[test]
    fn branches_managed_reflects_either_branch() {
        assert!(!branches_managed(PowerButtonAction::SystemDefault, PowerButtonAction::SystemDefault));
        assert!(branches_managed(PowerButtonAction::SystemDefault, PowerButtonAction::Sleep));
        assert!(branches_managed(PowerButtonAction::Hibernate, PowerButtonAction::SystemDefault));
        assert!(branches_managed(PowerButtonAction::Sleep, PowerButtonAction::Hibernate));
    }

    #[test]
    fn targets_are_lowercase_deduplicated_configured_schemes() {
        let configured = vec![
            "AAAA".to_owned(),
            "bbbb".to_owned(),
            "aaaa".to_owned(),
            "".to_owned(),
        ];
        assert_eq!(target_schemes(&configured), vec!["aaaa", "bbbb"]);
    }

    #[test]
    fn merge_never_overwrites_existing_backup_entries() {
        let mut backup = BTreeMap::new();
        backup.insert("aaaa".to_owned(), [4, 1]);
        let mut captured = BTreeMap::new();
        captured.insert("aaaa".to_owned(), [0, 0]);
        captured.insert("bbbb".to_owned(), [1, 1]);
        assert_eq!(merge_backup(&mut backup, &captured), 1);
        assert_eq!(backup["aaaa"], [4, 1]);
        assert_eq!(backup["bbbb"], [1, 1]);
    }

    #[test]
    fn action_serializes_as_stable_snake_case() {
        #[derive(Serialize, Deserialize)]
        struct Wrapper {
            action: PowerButtonAction,
        }
        let text = toml::to_string_pretty(&Wrapper {
            action: PowerButtonAction::DisplayOff,
        })
        .unwrap();
        assert!(text.contains("action = \"display_off\""));
        let parsed: Wrapper = toml::from_str("action = \"shut_down\"").unwrap();
        assert_eq!(parsed.action, PowerButtonAction::ShutDown);
    }
}
