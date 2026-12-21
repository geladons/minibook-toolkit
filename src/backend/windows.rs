use super::{powrprof, BackendError, PowerBackend, Result};
use crate::config::WindowsConfig;
use crate::mode::Mode;
use std::process::Command;

const BALANCED_SCHEME: &str = "381b4222-f694-41f0-9685-ff5bb260df2e";
const POWER_SAVER_SCHEME: &str = "a1841308-3541-4fab-bc81-f71556f20b4a";
const HIGH_PERFORMANCE_SCHEME: &str = "8c5e7fda-e8bf-4a96-9a85-a6e23a8c635c";
const ULTIMATE_PERFORMANCE_SCHEME: &str = "e9a42b02-d5df-448d-aa00-03f14749eb61";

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
const SUB_DISK: &str = "0012ee47-9041-4b5d-9b77-535fba8b1442";
const DISK_IDLE_TIMEOUT: &str = "6738e2c4-e8a5-4a42-b16a-e040e769756e";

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

        if !stored_scheme_matches(config.eco_scheme.as_deref(), &schemes.eco) {
            configure_eco(&schemes.eco)?;
        }
        if !stored_scheme_matches(config.max_scheme.as_deref(), &schemes.max) {
            configure_max(&schemes.max)?;
        }

        config.eco_scheme = Some(schemes.eco.clone());
        config.normal_scheme = Some(schemes.normal.clone());
        config.max_scheme = Some(schemes.max.clone());

        Ok(Self { schemes })
    }
}

impl PowerBackend for WindowsPowerBackend {
    fn get_mode(&self) -> Mode {
        let (guid_lower, display_line) = match powrprof::get_active_scheme() {
            Ok(guid) => {
                let guid_lower = guid.to_string();
                let known = guid_lower == self.schemes.eco
                    || guid_lower == self.schemes.normal
                    || guid_lower == self.schemes.max
                    || matches!(
                        guid_lower.as_str(),
                        BALANCED_SCHEME
                            | POWER_SAVER_SCHEME
                            | HIGH_PERFORMANCE_SCHEME
                            | ULTIMATE_PERFORMANCE_SCHEME
                    );
                if known {
                    (guid_lower, String::new())
                } else {
                    // The direct API deliberately returns only the GUID. Preserve
                    // the old friendly-name heuristic for unknown custom schemes,
                    // but pay the subprocess cost only on that rare path.
                    match active_scheme() {
                        Ok((powercfg_guid, line)) => (powercfg_guid.to_ascii_lowercase(), line),
                        Err(_) => (guid_lower, String::new()),
                    }
                }
            }
            Err(_) => {
                // `PowerGetActiveScheme` exists since Windows Vista, so this is
                // only a defensive fallback for a damaged or very unusual OS.
                let Ok((guid, line)) = active_scheme() else {
                    return Mode::Normal;
                };
                (guid.to_ascii_lowercase(), line)
            }
        };

        if guid_lower == self.schemes.eco {
            return Mode::Eco;
        }
        if guid_lower == self.schemes.normal {
            return Mode::Normal;
        }
        if guid_lower == self.schemes.max {
            return Mode::Max;
        }

        // A machine rarely starts life inside one of our schemes. Infer a useful
        // visual mode for well-known stock schemes instead of leaving the menu
        // unmarked. Every click still performs an explicit switch, so this is a
        // presentation heuristic, not a false claim that the scheme is ours.
        match guid_lower.as_str() {
            BALANCED_SCHEME => return Mode::Normal,
            POWER_SAVER_SCHEME => return Mode::Eco,
            HIGH_PERFORMANCE_SCHEME | ULTIMATE_PERFORMANCE_SCHEME => return Mode::Max,
            _ => {}
        }

        let text = display_line.to_lowercase();
        if text.contains("power saver") || text.contains("energy saver") || text.contains("эконом")
        {
            Mode::Eco
        } else if text.contains("ultimate")
            || text.contains("high performance")
            || text.contains("высокая производительность")
            || text.contains("максимальная производительность")
        {
            Mode::Max
        } else {
            Mode::Normal
        }
    }

    fn set_mode(&self, mode: Mode) -> Result<()> {
        let wanted = self.schemes.for_mode(mode).to_owned();
        let scheme_guid = powrprof::Guid::parse(&wanted).map_err(BackendError::from)?;

        // The latency-critical activation uses the documented in-process Win32
        // API. Retain `powercfg /setactive` as a defensive fallback: on a normal
        // Windows 11 machine it never runs, but it preserves the round-1 behavior
        // if the FFI call itself is unavailable or rejected.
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

        // The modern Windows 11 slider is independent state. It complements the
        // legacy scheme rather than replacing it, and both AC/DC branches are
        // written for consistent behavior when the charger state changes.
        let overlay_result = powrprof::set_user_configured_power_mode(mode);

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

fn scan_powermode_schemes() -> Result<std::collections::HashMap<String, String>> {
    let output = run_powercfg(&["/list"])?;
    let mut result = std::collections::HashMap::new();
    for line in output.lines() {
        for mode in Mode::ALL {
            if line.contains(mode.scheme_name()) {
                if let Some(guid) = extract_guid(line) {
                    result.entry(mode.scheme_name().to_owned()).or_insert(guid);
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

fn active_scheme() -> Result<(String, String)> {
    let output = run_powercfg(&["/getactivescheme"])?;
    let first_line = output.lines().next().unwrap_or_default().to_owned();
    let guid = extract_guid(&first_line).ok_or_else(|| {
        BackendError::from(format!(
            "could not parse active power scheme GUID from powercfg output: {output:?}"
        ))
    })?;
    Ok((guid, first_line))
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

/// Parse the `Current AC/DC Power Setting Index` hex lines of a targeted
/// `powercfg /qh` power-setting query. Possible-value lines are ignored by
/// keying on the exact `Current` prefixes.
fn parse_power_setting_indices(text: &str) -> Option<(u32, u32)> {
    let mut ac = None;
    let mut dc = None;
    for line in text.lines() {
        let trimmed = line.trim();
        if let Some(value) = trimmed.strip_prefix("Current AC Power Setting Index:") {
            ac = parse_hex_index(value.trim());
        } else if let Some(value) = trimmed.strip_prefix("Current DC Power Setting Index:") {
            dc = parse_hex_index(value.trim());
        }
    }
    match (ac, dc) {
        (Some(ac), Some(dc)) => Some((ac, dc)),
        _ => None,
    }
}

fn parse_hex_index(text: &str) -> Option<u32> {
    let hex = text
        .strip_prefix("0x")
        .or_else(|| text.strip_prefix("0X"))?;
    u32::from_str_radix(hex, 16).ok()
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
