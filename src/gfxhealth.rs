//! Graphics-driver health analysis — the display-specific half of the
//! Driver Hub.
//!
//! Why this exists (round 12, hard-earned): the MiniBook X internal panel is
//! not a standard eDP panel. Probe evidence on the U300 development machine:
//! the panel exposes a synthetic placeholder EDID (vendor `MS_`, product
//! `0000`, year 2002, no real detailed timings) and the output technology is
//! the generic-internal class — consistent with a MIPI-DSI panel driven from
//! firmware/VBT timings rather than EDID-described modes. Community
//! documentation (ishad0w/minibookx-ctl, CHUWI forum) independently confirms:
//!
//! * panel initialization is a driver/firmware handshake with a documented
//!   readiness race — failed initialization produces persistent corruption
//!   until the panel is reinitialized;
//! * Windows Update graphics drivers have repeatedly broken the display on
//!   this machine family; CHUWI/ODM-shipped customized drivers exist for
//!   earlier generations specifically to work around a hardware
//!   incompatibility;
//! * Windows Update silently replaces the graphics driver unless the
//!   `ExcludeWUDriversInQualityUpdate` policy is set.
//!
//! This module turns that knowledge into a verdict the UI can render: the
//! live driver facts (already collected by `devhealth`'s enrichment stage),
//! the machine's protection state, and hedged, honest guidance. Nothing here
//! downloads, installs or removes drivers — the spec boundary stands: the
//! product diagnoses and navigates, installation stays with the user.

use crate::devhealth::{self, DeviceScan, Health};

/// Live facts about the installed graphics driver, distilled from the scan.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GfxDriverFacts {
    pub version: String,
    /// Raw driver date string as WMI reported it. Format varies (`MMDDYYYY`
    /// integers, ISO-ish strings); the analysis parses what it can and keeps
    /// the raw string for display either way.
    pub date_raw: String,
    pub provider: String,
    pub inf: String,
    pub device_name: String,
}

/// Whether Windows Update is blocked from replacing device drivers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WuDriverBlock {
    /// `ExcludeWUDriversInQualityUpdate = 1` — driver flights cannot silently
    /// replace the graphics stack.
    Blocked,
    /// Policy absent or zero — Windows Update can swap the graphics driver
    /// at any time, which is exactly how the documented MiniBook X display
    /// regressions arrived on user machines.
    NotBlocked,
    /// Policy unreadable (permissions/platform) — honest unknown.
    Unknown,
}

/// What kind of panel this machine's internal display appears to be.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PanelClass {
    /// Synthetic Intel placeholder EDID (`MS_0000`) — the MIPI-DSI /
    /// firmware-driven class where driver behavior during panel
    /// initialization is critical. This is the documented risk class.
    SyntheticFirmwareDriven,
    /// A panel with a real vendor EDID — standard behavior.
    Standard,
    /// No internal panel identified (external-only or detection failed).
    Unknown,
}

/// Overall risk verdict for the graphics-driver/panel pairing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum RiskLevel {
    /// Nothing indicates elevated risk beyond the baseline education.
    Baseline,
    /// Machine is in the sensitive panel class but protections are in place
    /// and the driver is not freshly replaced — awareness level.
    Caution,
    /// Concrete exposure: sensitive panel plus unprotected Windows Update
    /// channel, or a very fresh driver on the sensitive panel class.
    Elevated,
}

/// Machine-readable note keys; the i18n layer maps them to sentences.
/// Ordered by importance — the UI renders at most the first few.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoteKey {
    /// The panel-class education: firmware-driven panel, driver-sensitive
    /// initialization, generic-driver regression history.
    PanelSensitiveEducation,
    /// Windows Update is not blocked — the silent-replacement exposure.
    WuNotBlocked,
    /// Windows Update blocking is in place — positive confirmation.
    WuBlockedOk,
    /// The installed driver build is very recent — freshly released drivers
    /// are exactly the population the documented regressions came from;
    /// display problems starting recently deserve a driver-timeline check.
    DriverVeryFresh,
    /// The installed driver is mature — past the early-regression window.
    DriverMatureOk,
    /// No graphics driver facts could be collected — scan still enriching or
    /// the adapter is in a degraded state.
    FactsMissing,
}

/// The full analysis result the UI renders.
#[derive(Debug, Clone)]
pub struct GfxHealthReport {
    pub facts: Option<GfxDriverFacts>,
    pub wu_block: WuDriverBlock,
    pub panel: PanelClass,
    pub risk: RiskLevel,
    pub notes: Vec<NoteKey>,
    /// Driver age in days when the date parsed — feeds the freshness note
    /// and is displayed for transparency.
    pub driver_age_days: Option<i64>,
}

/// How young a driver build must be (in days) to count as "very fresh".
/// Rationale: regression reports for the documented MiniBook X incidents
/// clustered within weeks of the Windows Update flight; six weeks covers
/// the documented window with margin.
pub const FRESH_DRIVER_DAYS: i64 = 45;

/// Parse the graphics-driver build number out of a version string.
/// Intel graphics versions are `major.minor.branch.build` with the build
/// being the monotonically increasing release counter (7095 > 6987).
/// Returns the build when the shape matches.
pub fn parse_build(version: &str) -> Option<u32> {
    let parts: Vec<&str> = version.split('.').collect();
    if parts.len() >= 4 {
        parts[3].trim().parse().ok()
    } else {
        None
    }
}

/// Parse a WMI-ish driver date into days-before-`now_days` (unix epoch
/// days). Accepted shapes observed in the field: `YYYYMMDD000000.000000+000`
/// (CIM datetime), `MM/DD/YYYY` (INF-style), bare `YYYYMMDD`. Returns `None`
/// when nothing parses — display falls back to the raw string.
pub fn driver_age_days(date_raw: &str, now_unix_secs: i64) -> Option<i64> {
    let (y, m, d) = parse_date_parts(date_raw)?;
    let days = days_from_civil(y, m, d)?;
    let now_days = now_unix_secs.div_euclid(86_400);
    Some(now_days - days)
}

fn parse_date_parts(raw: &str) -> Option<(i64, u32, u32)> {
    let trimmed = raw.trim();
    // CIM datetime: YYYYMMDD.......
    if trimmed.len() >= 8 && trimmed.as_bytes()[..8].iter().all(|b| b.is_ascii_digit()) {
        let y: i64 = trimmed[0..4].parse().ok()?;
        let m: u32 = trimmed[4..6].parse().ok()?;
        let d: u32 = trimmed[6..8].parse().ok()?;
        if (1..=12).contains(&m) && (1..=31).contains(&d) {
            return Some((y, m, d));
        }
    }
    // INF-style MM/DD/YYYY
    if trimmed.len() >= 8 && trimmed.as_bytes().get(2) == Some(&b'/') {
        let parts: Vec<&str> = trimmed.split('/').collect();
        if parts.len() == 3 {
            let m: u32 = parts[0].parse().ok()?;
            let d: u32 = parts[1].parse().ok()?;
            let y: i64 = parts[2].get(0..4)?.parse().ok()?;
            if (1..=12).contains(&m) && (1..=31).contains(&d) {
                return Some((y, m, d));
            }
        }
    }
    None
}

/// Days since unix epoch for a civil date — Howard Hinnant's algorithm,
/// integer-only. Returns None for absurd years (garbage-in protection).
fn days_from_civil(y: i64, m: u32, d: u32) -> Option<i64> {
    if !(1970..=2200).contains(&y) {
        return None;
    }
    let y_adj = if m <= 2 { y - 1 } else { y };
    let era = y_adj.div_euclid(400);
    let yoe = y_adj - era * 400;
    let mp = ((m + 9) % 12) as i64;
    let doy = (153 * mp + 2) / 5 + (d as i64) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    Some(era * 146_097 + doe - 719_468)
}

/// Extract the graphics driver facts from a completed scan, using the same
/// curated role patterns as the Driver Hub so both views agree about which
/// device is the GPU.
pub fn extract_facts(scan: &DeviceScan) -> Option<GfxDriverFacts> {
    let role = crate::driverdb::ROLES.iter().find(|r| r.slug == "graphics")?;
    let node = scan
        .devices
        .iter()
        .filter(|n| !matches!(devhealth::classify(n.problem_code), Health::NotPresent))
        .filter(|n| {
            role.patterns
                .iter()
                .any(|p| devhealth::node_matches_pattern(n, p))
        })
        .max_by_key(|n| n.device_id.len())?;
    let meta = node.driver.clone()?;
    Some(GfxDriverFacts {
        version: meta.version,
        date_raw: meta.date,
        provider: meta.provider,
        inf: meta.inf,
        device_name: node.name.clone(),
    })
}

/// Classify the internal panel from its instance id. The synthetic Intel
/// placeholder (`MS_0000`) is the fingerprint of the firmware-driven class:
/// probe-verified on the U300 development machine round 12, matching the
/// community documentation for the MiniBook X family.
pub fn classify_panel(active_panel_instance: Option<&str>) -> PanelClass {
    match active_panel_instance {
        Some(id) if id.to_ascii_uppercase().starts_with("MS_0000\\") => {
            PanelClass::SyntheticFirmwareDriven
        }
        Some(_) => PanelClass::Standard,
        None => PanelClass::Unknown,
    }
}

/// The core verdict. Pure function — every input injected for testability.
pub fn analyze(
    facts: Option<GfxDriverFacts>,
    wu_block: WuDriverBlock,
    panel: PanelClass,
    now_unix_secs: i64,
) -> GfxHealthReport {
    let driver_age_days = facts
        .as_ref()
        .and_then(|f| driver_age_days(&f.date_raw, now_unix_secs));
    let mut notes = Vec::with_capacity(4);
    let mut risk = RiskLevel::Baseline;

    if panel == PanelClass::SyntheticFirmwareDriven {
        notes.push(NoteKey::PanelSensitiveEducation);
        risk = RiskLevel::Caution;
    }

    match wu_block {
        WuDriverBlock::NotBlocked => {
            notes.push(NoteKey::WuNotBlocked);
            if panel == PanelClass::SyntheticFirmwareDriven {
                risk = RiskLevel::Elevated;
            }
        }
        WuDriverBlock::Blocked => notes.push(NoteKey::WuBlockedOk),
        WuDriverBlock::Unknown => {}
    }

    if facts.is_none() {
        notes.push(NoteKey::FactsMissing);
    } else if let Some(age) = driver_age_days {
        if age <= FRESH_DRIVER_DAYS {
            notes.push(NoteKey::DriverVeryFresh);
            // A fresh driver on the sensitive panel class is the exact
            // regression shape documented in the field — elevate even when
            // Windows Update is already blocked (the block only prevents
            // future replacements, not the one that already landed).
            if panel == PanelClass::SyntheticFirmwareDriven {
                risk = RiskLevel::Elevated;
            }
        } else {
            notes.push(NoteKey::DriverMatureOk);
        }
    }

    GfxHealthReport {
        facts,
        wu_block,
        panel,
        risk,
        notes,
        driver_age_days,
    }
}

/// Read the Windows Update driver-exclusion policy. HKLM reads need no
/// elevation; the write side is a deliberate user action elsewhere.
#[cfg(windows)]
pub fn read_wu_driver_block() -> WuDriverBlock {
    use winreg::enums::HKEY_LOCAL_MACHINE;
    use winreg::RegKey;
    let result = RegKey::predef(HKEY_LOCAL_MACHINE)
        .open_subkey("SOFTWARE\\Policies\\Microsoft\\Windows\\WindowsUpdate")
        .and_then(|k| k.get_value::<u32, _>("ExcludeWUDriversInQualityUpdate"));
    match result {
        Ok(1) => WuDriverBlock::Blocked,
        Ok(_) => WuDriverBlock::NotBlocked,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => WuDriverBlock::NotBlocked,
        Err(_) => WuDriverBlock::Unknown,
    }
}

#[cfg(not(windows))]
pub fn read_wu_driver_block() -> WuDriverBlock {
    WuDriverBlock::Unknown
}

/// Convenience: run the full analysis against live machine state. The scan
/// comes from the caller because the devices page already performs one —
/// reusing it avoids a duplicate WMI round-trip.
pub fn analyze_live(scan: &DeviceScan) -> GfxHealthReport {
    let facts = extract_facts(scan);
    let wu = read_wu_driver_block();
    let panel_instance = crate::displayunlock::active_panel_instance();
    let panel = classify_panel(panel_instance.as_deref());
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    analyze(facts, wu, panel, now)
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: i64 = 1_766_793_600; // 2025-12-27T00:00:00Z

    fn facts_with(version: &str, date: &str) -> GfxDriverFacts {
        GfxDriverFacts {
            version: version.to_owned(),
            date_raw: date.to_owned(),
            provider: "Intel Corporation".to_owned(),
            inf: "iigd_dch.inf".to_owned(),
            device_name: "Intel UHD Graphics".to_owned(),
        }
    }

    #[test]
    fn parse_build_reads_fourth_component() {
        assert_eq!(parse_build("32.0.101.7095"), Some(7095));
        assert_eq!(parse_build("32.0.101.6987"), Some(6987));
        assert_eq!(parse_build("31.0.101.5448"), Some(5448));
        assert_eq!(parse_build("garbage"), None);
        assert_eq!(parse_build("32.0.101"), None);
    }

    #[test]
    fn cim_datetime_parses() {
        // 2025-11-23 is 34 days before NOW (2025-12-27).
        assert_eq!(driver_age_days("20251123000000.000000+000", NOW), Some(34));
    }

    #[test]
    fn inf_style_date_parses() {
        assert_eq!(driver_age_days("07/29/2025", NOW), Some(151));
    }

    #[test]
    fn garbage_date_is_none() {
        assert_eq!(driver_age_days("", NOW), None);
        assert_eq!(driver_age_days("unknown", NOW), None);
        assert_eq!(driver_age_days("99999999", NOW), None);
    }

    #[test]
    fn civil_days_sanity() {
        // 1970-01-01 is exactly the epoch.
        assert_eq!(days_from_civil(1970, 1, 1), Some(0));
        // 2000-02-29 — a leap day that must exist.
        assert!(days_from_civil(2000, 2, 29).is_some());
        // Absurd years rejected.
        assert_eq!(days_from_civil(1800, 1, 1), None);
    }

    #[test]
    fn synthetic_panel_detected() {
        assert_eq!(
            classify_panel(Some("MS_0000\\4&370263ed&0&UID8388713")),
            PanelClass::SyntheticFirmwareDriven
        );
    }

    #[test]
    fn real_edid_panel_is_standard() {
        assert_eq!(
            classify_panel(Some("BOE0000\\4&1234&0&UID1")),
            PanelClass::Standard
        );
        assert_eq!(classify_panel(None), PanelClass::Unknown);
    }

    #[test]
    fn sensitive_panel_plus_open_wu_is_elevated() {
        let report = analyze(
            Some(facts_with("32.0.101.6987", "20250729000000.000000+000")),
            WuDriverBlock::NotBlocked,
            PanelClass::SyntheticFirmwareDriven,
            NOW,
        );
        assert_eq!(report.risk, RiskLevel::Elevated);
        assert!(report.notes.contains(&NoteKey::PanelSensitiveEducation));
        assert!(report.notes.contains(&NoteKey::WuNotBlocked));
        assert!(report.notes.contains(&NoteKey::DriverMatureOk));
    }

    #[test]
    fn fresh_driver_on_sensitive_panel_is_elevated_even_when_blocked() {
        // The exact round-12 field shape: WU-blocked machine but the fresh
        // driver already landed before the block — protection cannot undo it.
        let report = analyze(
            Some(facts_with("32.0.101.7095", "20251123000000.000000+000")),
            WuDriverBlock::Blocked,
            PanelClass::SyntheticFirmwareDriven,
            NOW,
        );
        assert_eq!(report.risk, RiskLevel::Elevated);
        assert!(report.notes.contains(&NoteKey::DriverVeryFresh));
        assert!(report.notes.contains(&NoteKey::WuBlockedOk));
    }

    #[test]
    fn mature_driver_blocked_sensitive_panel_is_caution() {
        let report = analyze(
            Some(facts_with("32.0.101.6987", "20250729000000.000000+000")),
            WuDriverBlock::Blocked,
            PanelClass::SyntheticFirmwareDriven,
            NOW,
        );
        assert_eq!(report.risk, RiskLevel::Caution);
    }

    #[test]
    fn standard_panel_stays_baseline() {
        let report = analyze(
            Some(facts_with("32.0.101.6987", "20250729000000.000000+000")),
            WuDriverBlock::Blocked,
            PanelClass::Standard,
            NOW,
        );
        assert_eq!(report.risk, RiskLevel::Baseline);
    }

    #[test]
    fn missing_facts_is_noted() {
        let report = analyze(
            None,
            WuDriverBlock::Unknown,
            PanelClass::Unknown,
            NOW,
        );
        assert!(report.notes.contains(&NoteKey::FactsMissing));
        assert_eq!(report.risk, RiskLevel::Baseline);
    }
}
