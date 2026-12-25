use super::{powrprof, BackendError, PowerBackend, Result};
use crate::config::WindowsConfig;
use crate::mode::Mode;
use std::process::Command;

const BALANCED_SCHEME: &str = "381b4222-f694-41f0-9685-ff5bb260df2e";

const SUB_PROCESSOR: &str = "54533251-82be-4824-96c1-47b60b740d00";
const PERFBOOSTMODE: &str = "be337238-0d82-4146-a960-4f3749d470c7";
const PROCTHROTTLEMAX: &str = "bc5038f7-23e0-4960-96da-33abaf5935ec";
const PROCTHROTTLEMIN: &str = "893dee8e-2bef-41e0-89c6-b55d0929964c";
const SYSTEM_COOLING_POLICY: &str = "94d3a615-a899-4ac5-ae2b-e4d8f634367f";

const SUB_WIFI: &str = "19cbb8fa-5279-450e-9fac-8a3d5fedd0c1";
const WIFI_POWER_MODE: &str = "12bbebe6-58d6-4636-95bb-3217ef867c1a";

const SUB_VIDEO: &str = "7516b95f-f776-4464-8c53-06167f40cc99";
const VIDEO_IDLE_TIMEOUT: &str = "3c0bc021-c8a8-4e07-a973-6b14cbcb2b7e";
const SUB_SLEEP: &str = "238c9fa8-0aad-41ed-83f4-97be242c8f20";
const STANDBY_IDLE_TIMEOUT: &str = "29f6c1db-86da-48c5-9fdb-f2b67b1f44da";
/// Allow wake timers (`RTCWAKE`). Index 0 = Disable, 1 = Enable,
/// 2 = Important Wake Timers Only. The guardian needs ordinary process-local
/// waitable timers, so index 1 is the only sufficient managed value.
const RTCWAKE: &str = "bd3b718a-0680-4d9d-8ab2-e1d2b4ac806d";
const SUB_DISK: &str = "0012ee47-9041-4b5d-9b77-535fba8b1442";
const DISK_IDLE_TIMEOUT: &str = "6738e2c4-e8a5-4a42-b16a-e040e769756e";

/// PCI Express subgroup and its Link State Power Management setting.
/// Index values documented in the powercfg hidden query: 0 = Off,
/// 1 = Moderate power savings, 2 = Maximum power savings.
const SUB_PCIEXPRESS: &str = "501a4d13-42af-4429-9fd1-a8218c268e20";
const PCIE_ASPM: &str = "ee12f906-d277-404b-b6da-e5fa1a576df5";

/// Display brightness power setting (`VIDEOBRIGHTNESS`/`VIDEONORMALLEVEL`
/// alias family), percent units 0-100. power-mode never writes it unless the
/// user explicitly configures a per-mode override: on modern Windows this is
/// mostly legacy state the system synchronizes from manual brightness.
pub const VIDEO_BRIGHTNESS: &str = "aded5e82-b909-4619-9949-f5d71dac0bcb";

/// Current version of the Eco/Max scheme template content. Bump when the
/// template changes so existing installations re-apply it once:
/// v1 — round 1-5 content (Max left PCIe ASPM at Maximum power savings);
/// v2 — round 6: Max disables ASPM on AC like Ultimate Performance does
///      (validation defect D8), keeping maximum savings on DC.
pub const SCHEME_CONTENT_VERSION: u32 = 2;

pub const SUB_BUTTONS: &str = "4f971e89-eebd-4455-a8de-9e59040e7347";
/// Lid close action. Index 0 = do nothing, 1 = sleep, 2 = hibernate,
/// 3 = shut down. Hidden power setting: only `powercfg /qh` surfaces it,
/// plain `/query` prints nothing for the explicit GUID triple (verified
/// empirically on the round-3 validation machine).
pub const LIDACTION: &str = "5ca83367-6e45-459f-a27b-476b1d01c936";

/// Power button action. The documented powercfg aliases are used for writes
/// because they remain accepted even though this setting is hidden from the
/// control panel; hidden-state readback requires `/qh` rather than plain `/q`.
/// Windows values: 0 = do nothing, 1 = sleep, 2 = hibernate, 3 = shut down,
/// 4 = turn off the display (Windows 11).
const SUB_BUTTONS_ALIAS: &str = "SUB_BUTTONS";
const PBUTTONACTION_ALIAS: &str = "PBUTTONACTION";
pub const PBUTTONACTION: &str = "7648efa3-dd9c-4e3e-b566-50f929386280";

#[derive(Debug, Clone)]
struct SchemeGuids {
    eco: String,
    normal: String,
    max: String,
}

impl SchemeGuids {
    fn for_mode(&self, mode: Mode) -> &str {
        match mode {
            Mode::Eco => &self.eco,
            Mode::Normal => &self.normal,
            Mode::Max => &self.max,
        }
    }
}

pub struct WindowsPowerBackend {
    schemes: SchemeGuids,
}

impl WindowsPowerBackend {
    /// Create missing schemes idempotently. Customized settings are written
    /// only when the scheme GUIDs do not match the values previously recorded
    /// in our config: that is the first-install/self-repair path. On a normal
    /// startup this avoids the former cascade of 26 `powercfg` write processes;
    /// mode switching itself never rewrites scheme contents. `Normal`
    /// intentionally remains a pristine clone of Balanced.
    pub fn initialize(config: &mut WindowsConfig) -> Result<Self> {
        let mut found = scan_powermode_schemes()?;

        // Round-11 rebrand migration, executed before any creation logic:
        // a scheme still carrying its pre-rebrand friendly name is renamed
        // in place. `powercfg /changename` rewrites the display name only —
        // the GUID is untouched, so the active scheme stays active, every
        // backup keyed by GUID in the migrated configuration stays valid,
        // and the user's mode is never disturbed. When the rename itself
        // fails the scheme is used under its legacy name for this run
        // (identity is the GUID, never the string) and the migration is
        // retried on the next startup — honest degradation instead of a
        // forked duplicate scheme.
        for mode in Mode::ALL {
            match plan_scheme_action(&found, mode) {
                SchemeAction::Ready => {}
                SchemeAction::RenameLegacy { guid } => {
                    match run_powercfg(&["/changename", &guid, mode.scheme_name()]) {
                        Ok(_) => {
                            crate::logging::log_line(&format!(
                                "rebrand migration: scheme '{}' renamed to '{}' (GUID preserved)",
                                mode.legacy_scheme_name(),
                                mode.scheme_name()
                            ));
                            found.remove(mode.legacy_scheme_name());
                            found.insert(mode.scheme_name().to_owned(), guid);
                        }
                        Err(err) => {
                            crate::logging::log_line(&format!(
                                "rebrand migration: renaming scheme '{}' failed ({err}); using it under the legacy name this run",
                                mode.legacy_scheme_name()
                            ));
                            // Alias the legacy GUID under the current name so
                            // the rest of initialization is name-agnostic.
                            let legacy_guid = found.get(mode.legacy_scheme_name()).cloned();
                            if let Some(legacy_guid) = legacy_guid {
                                found.insert(mode.scheme_name().to_owned(), legacy_guid);
                            }
                        }
                    }
                }
                SchemeAction::Create => {}
            }
        }

        for mode in Mode::ALL {
            let name = mode.scheme_name();
            if !found.contains_key(name) {
                let guid = duplicate_balanced()?;
                run_powercfg(&["/changename", &guid, name])?;
                found.insert(name.to_owned(), guid);
            }
        }

        let schemes = SchemeGuids {
            eco: take_scheme(&mut found, Mode::Eco)?,
            normal: take_scheme(&mut found, Mode::Normal)?,
            max: take_scheme(&mut found, Mode::Max)?,
        };

        // Template (re)application happens when the scheme identity is first
        // recorded (fresh install/self-repair) or when the template version
        // moved forward underneath an existing installation. Without the
        // version mechanism a corrected template would never reach machines
        // that already had the schemes (validation defect D8).
        let template_stale = config.scheme_content_version.unwrap_or(0) < SCHEME_CONTENT_VERSION;
        if !stored_scheme_matches(config.eco_scheme.as_deref(), &schemes.eco) || template_stale {
            configure_eco(&schemes.eco)?;
        }
        if !stored_scheme_matches(config.max_scheme.as_deref(), &schemes.max) || template_stale {
            configure_max(&schemes.max)?;
        }
        if template_stale {
            crate::logging::log_line(&format!(
                "scheme template updated to v{SCHEME_CONTENT_VERSION} (was v{})",
                config.scheme_content_version.unwrap_or(0)
            ));
        }

        config.eco_scheme = Some(schemes.eco.clone());
        config.normal_scheme = Some(schemes.normal.clone());
        config.max_scheme = Some(schemes.max.clone());
        config.scheme_content_version = Some(SCHEME_CONTENT_VERSION);

        Ok(Self { schemes })
    }

    /// Exact mode matching: the active legacy scheme GUID must be one of the
    /// three PowerMode schemes. Everything else — including stock Balanced,
    /// which deliberately looks like Normal — is `None` (custom/foreign).
    ///
    /// Rounds 1-5 mapped well-known stock schemes onto the nearest mode as a
    /// first-run convenience. Independent validation (defects D1/D6) proved
    /// this dishonest: Balanced is not byte-identical to PowerMode Normal,
    /// and after an external scheme change the tray kept claiming a mode the
    /// machine was not in. The UI now shows foreign states as Custom.
    fn exact_mode(&self) -> Option<Mode> {
        let guid_lower = powrprof::get_active_scheme()
            .map(|guid| guid.to_string())
            .ok()?;
        self.mode_for_guid(&guid_lower)
    }

    /// Exact GUID-to-mode lookup, also used by the app for watcher-reported
    /// scheme GUIDs.
    pub fn mode_for_guid(&self, guid_lower: &str) -> Option<Mode> {
        if guid_lower == self.schemes.eco {
            Some(Mode::Eco)
        } else if guid_lower == self.schemes.normal {
            Some(Mode::Normal)
        } else if guid_lower == self.schemes.max {
            Some(Mode::Max)
        } else {
            None
        }
    }

    /// Scheme GUID of one mode, for display/effective-state logic.
    pub fn scheme_guid(&self, mode: Mode) -> &str {
        self.schemes.for_mode(mode)
    }
}

impl PowerBackend for WindowsPowerBackend {
    fn get_mode(&self) -> Option<Mode> {
        self.exact_mode()
    }

    fn set_mode(&self, mode: Mode) -> Result<()> {
        let wanted = self.schemes.for_mode(mode).to_owned();
        let scheme_guid = powrprof::Guid::parse(&wanted).map_err(BackendError::from)?;

        // The latency-critical activation uses the documented in-process Win32
        // API. Retain `powercfg /setactive` as a defensive fallback: on a normal
        // Windows 11 machine it never runs, but it preserves the round-1 behavior
        // if the FFI call itself is unavailable or rejected.
        let scheme_started = std::time::Instant::now();
        let scheme_result = match powrprof::set_active_scheme(scheme_guid) {
            Ok(()) => Ok(()),
            Err(direct_err) => run_powercfg(&["/setactive", &wanted])
                .map(|_| ())
                .map_err(|process_err| {
                    format!(
                        "PowerSetActiveScheme failed: {direct_err}; powercfg fallback failed: {process_err}"
                    )
                }),
        };
        let scheme_ms = scheme_started.elapsed().as_secs_f64() * 1000.0;

        // The modern Windows 11 slider is independent state. It complements the
        // legacy scheme rather than replacing it, and both AC/DC branches are
        // written for consistent behavior when the charger state changes.
        let overlay_started = std::time::Instant::now();
        let overlay_result = powrprof::set_user_configured_power_mode(mode);
        let overlay_ms = overlay_started.elapsed().as_secs_f64() * 1000.0;
        crate::logging::log_line(&format!(
            "set_mode({mode}) phase timing: scheme={scheme_ms:.1} ms overlay(ac+dc)={overlay_ms:.1} ms"
        ));

        let mut errors = Vec::new();
        if let Err(err) = scheme_result {
            errors.push(format!("legacy scheme activation: {err}"));
        }
        if let Err(err) = overlay_result {
            errors.push(format!("power mode overlay: {err}"));
        }
        if errors.is_empty() {
            Ok(())
        } else {
            Err(BackendError::from(errors.join("; ")))
        }
    }
}

fn stored_scheme_matches(stored: Option<&str>, actual: &str) -> bool {
    stored.is_some_and(|stored| stored.eq_ignore_ascii_case(actual))
}

fn take_scheme(
    found: &mut std::collections::HashMap<String, String>,
    mode: Mode,
) -> Result<String> {
    found
        .remove(mode.scheme_name())
        .map(|guid| guid.to_ascii_lowercase())
        .ok_or_else(|| {
            BackendError::from(format!(
                "{} disappeared from powercfg /list",
                mode.scheme_name()
            ))
        })
}

/// What initialization must do for one mode's scheme, derived purely from
/// the scanned friendly names. Kept pure so the upgrade-migration policy is
/// unit-testable without a machine.
#[derive(Debug, Clone, PartialEq, Eq)]
enum SchemeAction {
    /// The scheme exists under its current name — nothing to do.
    Ready,
    /// The scheme exists only under its pre-rebrand name: rename in place,
    /// preserving the GUID.
    RenameLegacy { guid: String },
    /// No scheme under either identity: duplicate Balanced and customize.
    Create,
}

fn plan_scheme_action(
    found: &std::collections::HashMap<String, String>,
    mode: Mode,
) -> SchemeAction {
    if found.contains_key(mode.scheme_name()) {
        return SchemeAction::Ready;
    }
    if let Some(guid) = found.get(mode.legacy_scheme_name()) {
        return SchemeAction::RenameLegacy {
            guid: guid.clone(),
        };
    }
    SchemeAction::Create
}

fn scan_powermode_schemes() -> Result<std::collections::HashMap<String, String>> {
    let output = run_powercfg(&["/list"])?;
    let mut result = std::collections::HashMap::new();
    for line in output.lines() {
        for mode in Mode::ALL {
            // Both naming families are indexed: the current one for normal
            // operation and the pre-rebrand one so the migration planner can
            // see upgradable schemes. They never collide textually.
            for name in [mode.scheme_name(), mode.legacy_scheme_name()] {
                if line.contains(name) {
                    if let Some(guid) = extract_guid(line) {
                        result.entry(name.to_owned()).or_insert(guid);
                    }
                }
            }
        }
    }
    Ok(result)
}

fn duplicate_balanced() -> Result<String> {
    let output = run_powercfg(&["/duplicatescheme", BALANCED_SCHEME])?;
    let guids = extract_guids(&output);
    guids.last().cloned().ok_or_else(|| {
        BackendError::from(format!(
            "could not parse duplicated power scheme GUID from powercfg output: {output:?}"
        ))
    })
}

/// Write both supply branches of the display-brightness power setting for one
/// scheme. Only invoked when the user configures an explicit per-mode
/// override; power-mode never manages brightness on its own (validation
/// defect D7: the user must see and control any brightness policy).
pub fn write_brightness(scheme: &str, percent: u32) -> Result<()> {
    let clamped = percent.min(100);
    set_ac_dc(scheme, SUB_VIDEO, VIDEO_BRIGHTNESS, clamped, clamped)
}

/// Read the display-brightness AC/DC indices of one scheme, for settings UI
/// and diagnostics.
pub fn read_brightness(scheme: &str) -> Result<(u32, u32)> {
    let output = run_powercfg(&["/qh", scheme, SUB_VIDEO, VIDEO_BRIGHTNESS])?;
    parse_power_setting_indices(&output).ok_or_else(|| {
        BackendError::from(format!(
            "could not parse brightness indices for scheme {scheme} from powercfg /qh output: {output:?}"
        ))
    })
}

/// Write both supply branches of the standby (sleep-after) idle timeout for
/// one scheme, in seconds. Used by agent mode's never-sleep half (validation
/// defect D2): LIDACTION alone never covered ordinary idle sleep.
pub fn write_standby_idle(scheme: &str, ac: u32, dc: u32) -> Result<()> {
    set_ac_dc(scheme, SUB_SLEEP, STANDBY_IDLE_TIMEOUT, ac, dc)
}

/// Read the standby idle timeout AC/DC indices of one scheme.
pub fn read_standby_idle(scheme: &str) -> Result<(u32, u32)> {
    let output = run_powercfg(&["/qh", scheme, SUB_SLEEP, STANDBY_IDLE_TIMEOUT])?;
    parse_power_setting_indices(&output).ok_or_else(|| {
        BackendError::from(format!(
            "could not parse STANDBYIDLE indices for scheme {scheme} from powercfg /qh output: {output:?}"
        ))
    })
}

fn configure_eco(scheme: &str) -> Result<()> {
    // Hardware-verified on the target Intel U300 machine: PERFBOOSTMODE=0 caps
    // full-load frequency at roughly base clock. Keep max state at 100%; the
    // boost switch is the mechanism, not an artificial throughput cap.
    set_both(scheme, SUB_PROCESSOR, PERFBOOSTMODE, 0, 0)?;
    set_both(scheme, SUB_PROCESSOR, PROCTHROTTLEMIN, 5, 5)?;
    set_both(scheme, SUB_PROCESSOR, PROCTHROTTLEMAX, 100, 100)?;
    set_both(scheme, SUB_WIFI, WIFI_POWER_MODE, 3, 3)?;
    set_both(scheme, SUB_PROCESSOR, SYSTEM_COOLING_POLICY, 0, 0)?;

    // Conservative Eco timeouts, in seconds: quick enough to matter on battery,
    // deliberately less annoying on AC.
    set_ac_dc(scheme, SUB_VIDEO, VIDEO_IDLE_TIMEOUT, 300, 180)?;
    set_ac_dc(scheme, SUB_SLEEP, STANDBY_IDLE_TIMEOUT, 900, 600)?;
    set_ac_dc(scheme, SUB_DISK, DISK_IDLE_TIMEOUT, 600, 300)?;
    Ok(())
}

fn configure_max(scheme: &str) -> Result<()> {
    // Aggressive turbo; AC minimum state is pinned at the top of the documented
    // 50-100% range, while DC gets 50% so the mode is aggressive but not absurd.
    set_both(scheme, SUB_PROCESSOR, PERFBOOSTMODE, 2, 2)?;
    set_ac_dc(scheme, SUB_PROCESSOR, PROCTHROTTLEMIN, 100, 50)?;
    set_both(scheme, SUB_PROCESSOR, PROCTHROTTLEMAX, 100, 100)?;
    set_both(scheme, SUB_WIFI, WIFI_POWER_MODE, 0, 0)?;
    set_both(scheme, SUB_PROCESSOR, SYSTEM_COOLING_POLICY, 1, 1)?;
    // Round-6 template correction (validation defect D8): a mode labeled
    // "full performance" must not leave PCIe link state power management at
    // Maximum power savings on AC. Ultimate Performance uses Off/Maximum for
    // AC/DC; Max now mirrors exactly that.
    set_ac_dc(scheme, SUB_PCIEXPRESS, PCIE_ASPM, 0, 2)?;
    Ok(())
}

fn set_both(scheme: &str, subgroup: &str, setting: &str, ac: u32, dc: u32) -> Result<()> {
    set_ac_dc(scheme, subgroup, setting, ac, dc)
}

fn set_ac_dc(scheme: &str, subgroup: &str, setting: &str, ac: u32, dc: u32) -> Result<()> {
    run_powercfg(&[
        "/setacvalueindex",
        scheme,
        subgroup,
        setting,
        &ac.to_string(),
    ])?;
    run_powercfg(&[
        "/setdcvalueindex",
        scheme,
        subgroup,
        setting,
        &dc.to_string(),
    ])?;
    Ok(())
}

/// GUID string of the currently active legacy scheme through the direct FFI,
/// for worker-thread use without a powercfg subprocess.
pub fn active_scheme_guid_string() -> Result<String> {
    powrprof::get_active_scheme()
        .map(|guid| guid.to_string())
        .map_err(BackendError::from)
}

/// Read the lid close action AC/DC indices of one scheme through the hidden-
/// settings query. Every powercfg subprocess inherits the centralized
/// `CREATE_NO_WINDOW` flag via `run_powercfg`, so this helper is safe to call
/// from power worker threads without ever flashing a console.
pub fn read_lid_action(scheme: &str) -> Result<(u32, u32)> {
    let output = run_powercfg(&["/qh", scheme, SUB_BUTTONS, LIDACTION])?;
    parse_power_setting_indices(&output).ok_or_else(|| {
        BackendError::from(format!(
            "could not parse LIDACTION indices for scheme {scheme} from powercfg /qh output: {output:?}"
        ))
    })
}

/// Write both supply branches of the lid close action for one scheme.
/// The caller is responsible for reactivating the active scheme afterwards;
/// writes to inactive schemes apply the next time they become active.
pub fn write_lid_action(scheme: &str, ac: u32, dc: u32) -> Result<()> {
    set_ac_dc(scheme, SUB_BUTTONS, LIDACTION, ac, dc)
}

/// Write one supply branch of the lid close action. Round 7 manages AC and
/// DC independently (separate user selects): a branch set to "system
/// default" is never written, so this single-branch primitive is the honest
/// write path — the untouched branch keeps whatever the system/user had.
pub fn write_lid_action_ac(scheme: &str, ac: u32) -> Result<()> {
    run_powercfg(&["/setacvalueindex", scheme, SUB_BUTTONS, LIDACTION, &ac.to_string()])?;
    Ok(())
}

/// Write the DC supply branch of the lid close action; see
/// [`write_lid_action_ac`] for why single-branch writes exist.
pub fn write_lid_action_dc(scheme: &str, dc: u32) -> Result<()> {
    run_powercfg(&["/setdcvalueindex", scheme, SUB_BUTTONS, LIDACTION, &dc.to_string()])?;
    Ok(())
}

/// Read the power-button action AC/DC indices of one scheme. Plain `/query`
/// prints only the scheme header for this hidden setting on Windows 11; `/qh`
/// is the documented hidden-settings query and is what power-mode validates.
pub fn read_power_button_action(scheme: &str) -> Result<(u32, u32)> {
    let output = run_powercfg(&["/qh", scheme, SUB_BUTTONS_ALIAS, PBUTTONACTION_ALIAS])?;
    parse_power_setting_indices(&output).ok_or_else(|| {
        BackendError::from(format!(
            "could not parse PBUTTONACTION indices for scheme {scheme} from powercfg /qh output: {output:?}"
        ))
    })
}

/// Write both supply branches of the power-button action for one scheme using
/// the documented powercfg aliases. The caller reactivates the active scheme
/// after the batch so the new value applies immediately.
pub fn write_power_button_action(scheme: &str, ac: u32, dc: u32) -> Result<()> {
    set_ac_dc(scheme, SUB_BUTTONS_ALIAS, PBUTTONACTION_ALIAS, ac, dc)
}

/// Write one supply branch of the power-button action. Round 7 manages the
/// branches independently; system-default branches are never written.
pub fn write_power_button_action_ac(scheme: &str, ac: u32) -> Result<()> {
    run_powercfg(&["/setacvalueindex", scheme, SUB_BUTTONS_ALIAS, PBUTTONACTION_ALIAS, &ac.to_string()])?;
    Ok(())
}

/// Write the DC supply branch of the power-button action.
pub fn write_power_button_action_dc(scheme: &str, dc: u32) -> Result<()> {
    run_powercfg(&["/setdcvalueindex", scheme, SUB_BUTTONS_ALIAS, PBUTTONACTION_ALIAS, &dc.to_string()])?;
    Ok(())
}

/// Read RTCWAKE (allow wake timers) AC/DC indices for one scheme. `/qh` is
/// required for the same reason as the other hidden power settings.
pub fn read_wake_timer_setting(scheme: &str) -> Result<(u32, u32)> {
    let output = run_powercfg(&["/qh", scheme, SUB_SLEEP, RTCWAKE])?;
    parse_power_setting_indices(&output).ok_or_else(|| {
        BackendError::from(format!(
            "could not parse RTCWAKE indices for scheme {scheme} from powercfg /qh output: {output:?}"
        ))
    })
}

/// Write both RTCWAKE branches for one scheme. Callers write exactly the
/// converged mixed state (managed branch = 1, unmanaged branch = original)
/// so partial AC/DC guardian policies remain representable with one backup.
pub fn write_wake_timer_setting(scheme: &str, ac: u32, dc: u32) -> Result<()> {
    set_ac_dc(scheme, SUB_SLEEP, RTCWAKE, ac, dc)
}

/// True when the scheme GUID is still present in `powercfg /list`. Restore
/// paths use this to treat a user-deleted scheme as trivially restored
/// instead of retrying impossible writes forever.
pub fn scheme_exists(scheme: &str) -> Result<bool> {
    let output = run_powercfg(&["/list"])?;
    Ok(output
        .to_ascii_lowercase()
        .contains(&scheme.to_ascii_lowercase()))
}

/// Re-assert the currently active scheme so power setting writes performed
/// after the original activation take effect immediately. The direct FFI
/// round trip is the same documented call `powercfg /setactive` wraps;
/// `SCHEME_CURRENT` remains as the defensive subprocess fallback.
pub fn reactivate_active_scheme() -> Result<()> {
    let active = powrprof::get_active_scheme().map_err(BackendError::from)?;
    match powrprof::set_active_scheme(active) {
        Ok(()) => Ok(()),
        Err(direct_err) => run_powercfg(&["/setactive", "SCHEME_CURRENT"])
            .map(|_| ())
            .map_err(|process_err| {
                BackendError::from(format!(
                    "PowerSetActiveScheme re-assert failed: {direct_err}; powercfg fallback failed: {process_err}"
                ))
            }),
    }
}

/// Parse the AC/DC hex values of a targeted `powercfg /qh` power-setting
/// query. The shared parser uses powercfg's stable value shape and AC-then-DC
/// ordering rather than localized row labels; this matters for RTCWAKE and
/// lid/power-button backups on non-English Windows installations.
fn parse_power_setting_indices(text: &str) -> Option<(u32, u32)> {
    crate::powercfgparse::parse_setting_indices(text)
}

fn run_powercfg(args: &[&str]) -> Result<String> {
    let mut command = Command::new("powercfg.exe");
    command.args(args);
    crate::process::hide_console_window(&mut command);
    let output = command
        .output()
        .map_err(|err| BackendError::from(format!("failed to start powercfg.exe: {err}")))?;
    let mut text = String::from_utf8_lossy(&output.stdout).into_owned();
    if !output.stderr.is_empty() {
        if !text.ends_with('\n') && !text.is_empty() {
            text.push('\n');
        }
        text.push_str(&String::from_utf8_lossy(&output.stderr));
    }
    if !output.status.success() {
        return Err(BackendError::from(format!(
            "powercfg {} failed with {}: {}",
            args.join(" "),
            output.status,
            text.trim()
        )));
    }
    Ok(text)
}

fn extract_guid(text: &str) -> Option<String> {
    extract_guids(text).into_iter().next()
}

fn extract_guids(text: &str) -> Vec<String> {
    let bytes = text.as_bytes();
    let mut result = Vec::new();
    if bytes.len() < 36 {
        return result;
    }
    for start in 0..=bytes.len() - 36 {
        let candidate = &bytes[start..start + 36];
        if candidate[8] != b'-'
            || candidate[13] != b'-'
            || candidate[18] != b'-'
            || candidate[23] != b'-'
        {
            continue;
        }
        if candidate
            .iter()
            .enumerate()
            .all(|(index, byte)| matches!(index, 8 | 13 | 18 | 23) || byte.is_ascii_hexdigit())
        {
            result.push(String::from_utf8_lossy(candidate).to_ascii_lowercase());
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scheme_planner_prefers_current_name() {
        let mut found = std::collections::HashMap::new();
        found.insert("MiniBook Toolkit Eco".to_owned(), "guid-new".to_owned());
        found.insert("PowerMode Eco".to_owned(), "guid-legacy".to_owned());
        // Both present (a foreign re-creation edge): the current identity
        // wins and no migration is planned — never destroy a scheme.
        assert_eq!(
            plan_scheme_action(&found, Mode::Eco),
            SchemeAction::Ready
        );
    }

    #[test]
    fn scheme_planner_migrates_legacy_only_installations() {
        let mut found = std::collections::HashMap::new();
        found.insert("PowerMode Normal".to_owned(), "05923c5a-bfc7-4f71-baf5-387e5a00c534".to_owned());
        assert_eq!(
            plan_scheme_action(&found, Mode::Normal),
            SchemeAction::RenameLegacy {
                guid: "05923c5a-bfc7-4f71-baf5-387e5a00c534".to_owned()
            }
        );
    }

    #[test]
    fn scheme_planner_creates_only_when_neither_identity_exists() {
        let found = std::collections::HashMap::new();
        assert_eq!(plan_scheme_action(&found, Mode::Max), SchemeAction::Create);
    }

    #[test]
    fn legacy_and_current_scheme_names_never_collide_textually() {
        // The scanner matches by substring; a false-positive collision
        // between the two families would silently fork user schemes.
        for mode in Mode::ALL {
            assert!(!mode.scheme_name().contains(mode.legacy_scheme_name()));
            assert!(!mode.legacy_scheme_name().contains(mode.scheme_name()));
        }
    }

    #[test]
    fn extracts_lowercase_guid() {
        let text =
            "Power Scheme GUID: DC9C4BA4-DDAE-4F9C-B6E4-FD78293D3B15  (Ultimate Performance)";
        assert_eq!(
            extract_guid(text).as_deref(),
            Some("dc9c4ba4-ddae-4f9c-b6e4-fd78293d3b15")
        );
    }

    #[test]
    fn rejects_guid_like_text_with_bad_hex() {
        assert!(extract_guid("zzzzzzzz-f694-41f0-9685-ff5bb260df2e").is_none());
    }

    #[test]
    fn parses_lid_indices_from_qh_output() {
        let text = "Power Scheme GUID: 05923c5a-bfc7-4f71-baf5-387e5a00c534  (PowerMode Eco)\r\n  \
                    Subgroup GUID: 4f971e89-eebd-4455-a8de-9e59040e7347  (Power buttons and lid)\r\n    \
                    Power Setting GUID: 5ca83367-6e45-459f-a27b-476b1d01c936  (Lid close action)\r\n      \
                    Possible Setting Index: 000\r\n      \
                    Possible Setting Friendly Name: Do nothing\r\n      \
                    Possible Setting Index: 001\r\n      \
                    Possible Setting Friendly Name: Sleep\r\n    \
                    Current AC Power Setting Index: 0x00000001\r\n    \
                    Current DC Power Setting Index: 0x00000000\r\n";
        assert_eq!(parse_power_setting_indices(text), Some((1, 0)));
    }

    #[test]
    fn lid_indices_parser_rejects_missing_lines() {
        assert_eq!(parse_power_setting_indices("nothing relevant"), None);
        assert_eq!(
            parse_power_setting_indices("Current AC Power Setting Index: 0x00000001"),
            None
        );
    }

    #[test]
    fn power_setting_indices_parser_is_label_localization_independent() {
        let text = "localized AC row: 0x00000001\r\nlocalized DC row: 0x00000000\r\n";
        assert_eq!(parse_power_setting_indices(text), Some((1, 0)));
    }

    #[test]
    fn stored_scheme_match_is_case_insensitive_and_requires_presence() {
        assert!(stored_scheme_matches(
            Some("AAAAAAAA-AAAA-AAAA-AAAA-AAAAAAAAAAAA"),
            "aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa"
        ));
        assert!(!stored_scheme_matches(
            None,
            "aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa"
        ));
        assert!(!stored_scheme_matches(
            Some("bbbbbbbb-bbbb-bbbb-bbbb-bbbbbbbbbbbb"),
            "aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa"
        ));
    }
}
