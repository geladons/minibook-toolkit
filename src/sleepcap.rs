//! Sleep capability detection — the feature-detection foundation for the
//! community-support direction.
//!
//! This module deliberately probes **capabilities**, never device names. The
//! hardware identity is collected only as diagnostic telemetry for support
//! reports; no behavior branches on "MiniBook" or any other model string.
//! Every feature consumes the structured capability report and degrades
//! honestly when a capability is absent or unknown.
//!
//! Empirical constraints baked into the design:
//!
//! * `powercfg /a` has no machine-readable mode. The parser therefore uses
//!   the stable two-section shape of the output plus technical tokens (`S3`,
//!   `S0 Low Power Idle`) rather than assuming English section headers.
//!   Human-facing state names are recognized for several languages, but an
//!   unrecognized localization is reported as Unknown instead of being
//!   guessed.
//! * Hibernate has three distinct meanings that must not be conflated:
//!   firmware/platform support, Windows enablement, and current usability.
//!   `powercfg /a` reports usability; the reason text distinguishes
//!   "disabled" from "unsupported" on canonical English systems.
//! * Fast Startup capability comes from `/a`. Its local on/off state is the
//!   HKLM `HiberbootEnabled` DWORD, while Microsoft's documented "Require use
//!   of fast startup" ADMX policy can force the behavior on independently.
//!   Both inputs are read-only here; changing the local value belongs to the
//!   consented elevated remediation path.
//! * RTCWAKE (Allow wake timers) is part of capabilities because an
//!   auto-hibernate guardian is impossible when the active power scheme
//!   forbids wake timers on the current supply branch.

use std::collections::BTreeMap;

/// GUIDs are language-independent and stable across Windows versions. They
/// are therefore preferred over localized powercfg aliases in machine logic.
#[cfg(windows)]
const SUB_SLEEP_GUID: &str = "238c9fa8-0aad-41ed-83f4-97be242c8f20";
const RTCWAKE_GUID: &str = "bd3b718a-0680-4d9d-8ab2-e1d2b4ac806d";

/// Tri-state capability result. Unknown is deliberately distinct from
/// unsupported: detection failure must never trigger risky remediation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum CapabilityState {
    Available,
    Unavailable,
    Unknown,
}

impl CapabilityState {
    pub fn is_available(self) -> bool {
        self == Self::Available
    }
}

/// Sleep states whose availability matters to minibook-toolkit. S1/S2 are tracked
/// for completeness because `powercfg /a` reports them, but product logic
/// cares about S3 vs S0 Low Power Idle.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SleepStateKind {
    S1,
    S2,
    S3,
    S0LowPowerIdle,
    Hibernate,
    FastStartup,
    HybridSleep,
}

/// Parsed `powercfg /a` report. Reasons are keyed by state and preserved in
/// English/localized form for diagnostics only; logic never parses them
/// except for the canonical hibernate-disabled phrase documented below.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SleepStates {
    pub s1: CapabilityState,
    pub s2: CapabilityState,
    pub s3: CapabilityState,
    pub s0_low_power_idle: CapabilityState,
    pub hibernate: CapabilityState,
    pub fast_startup: CapabilityState,
    pub hybrid_sleep: CapabilityState,
    pub unavailable_reasons: BTreeMap<SleepStateKind, String>,
}

impl Default for SleepStates {
    fn default() -> Self {
        Self {
            s1: CapabilityState::Unknown,
            s2: CapabilityState::Unknown,
            s3: CapabilityState::Unknown,
            s0_low_power_idle: CapabilityState::Unknown,
            hibernate: CapabilityState::Unknown,
            fast_startup: CapabilityState::Unknown,
            hybrid_sleep: CapabilityState::Unknown,
            unavailable_reasons: BTreeMap::new(),
        }
    }
}

impl SleepStates {
    pub fn get(&self, kind: SleepStateKind) -> CapabilityState {
        match kind {
            SleepStateKind::S1 => self.s1,
            SleepStateKind::S2 => self.s2,
            SleepStateKind::S3 => self.s3,
            SleepStateKind::S0LowPowerIdle => self.s0_low_power_idle,
            SleepStateKind::Hibernate => self.hibernate,
            SleepStateKind::FastStartup => self.fast_startup,
            SleepStateKind::HybridSleep => self.hybrid_sleep,
        }
    }

    fn set(&mut self, kind: SleepStateKind, state: CapabilityState) {
        match kind {
            SleepStateKind::S1 => self.s1 = state,
            SleepStateKind::S2 => self.s2 = state,
            SleepStateKind::S3 => self.s3 = state,
            SleepStateKind::S0LowPowerIdle => self.s0_low_power_idle = state,
            SleepStateKind::Hibernate => self.hibernate = state,
            SleepStateKind::FastStartup => self.fast_startup = state,
            SleepStateKind::HybridSleep => self.hybrid_sleep = state,
        }
    }

    pub fn any_sleep_state(&self) -> bool {
        self.s3.is_available() || self.s0_low_power_idle.is_available()
    }
}

/// Windows hibernation usability. `Disabled` means the platform can usually
/// hibernate but the OS feature is off; `Unsupported` means the platform or
/// configuration reports it as unavailable for another reason.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HibernationStatus {
    Enabled,
    Disabled,
    Unsupported,
    Unknown,
}

/// Current power-action configuration of the active legacy scheme. These
/// are raw Windows indices, not product enums, so detection remains truthful
/// even when foreign values appear.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ActivePowerActions {
    pub lid_ac: Option<u32>,
    pub lid_dc: Option<u32>,
    pub power_button_ac: Option<u32>,
    pub power_button_dc: Option<u32>,
}

/// RTCWAKE values of the active scheme: 0 disable, 1 enable, 2 important
/// wake timers only. `None` means detection failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct WakeTimerSettings {
    pub ac: Option<u32>,
    pub dc: Option<u32>,
}

impl WakeTimerSettings {
    pub fn allows_ordinary_timers(&self, on_ac: bool) -> Option<bool> {
        let value = if on_ac { self.ac } else { self.dc }?;
        Some(value == 1)
    }
}

/// Diagnostic hardware identity. This is telemetry, never a behavior key.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct HardwareIdentity {
    pub manufacturer: Option<String>,
    pub model: Option<String>,
}

/// Full sleep-related capability snapshot available to feature logic and UI.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SleepCapabilities {
    pub states: SleepStates,
    pub hibernation: HibernationStatus,
    pub fast_startup_enabled: Option<bool>,
    /// Whether the documented ADMX policy "Require use of fast startup"
    /// forces Fast Startup on. `Some(false)` means the policy was verified
    /// absent/disabled; `None` means the policy probe itself failed.
    pub fast_startup_policy_forced_on: Option<bool>,
    /// Whether HKLM Control\\Power\\PlatformAoAcOverride exists. `None` means
    /// the registry probe itself failed, distinct from a verified absent value.
    pub aoac_override_present: Option<bool>,
    /// DWORD value when present. Kept separate from `present` because absence
    /// is itself the rollback state for the S0ix remediation.
    pub aoac_override_value: Option<u32>,
    pub wake_timers: WakeTimerSettings,
    pub active_scheme: Option<String>,
    pub active_actions: ActivePowerActions,
    pub battery_present: Option<bool>,
    pub hardware: HardwareIdentity,
    pub probe_errors: Vec<String>,
    pub windows_platform: bool,
}

impl SleepCapabilities {
    pub fn classic_s3(&self) -> bool {
        self.states.s3.is_available()
    }

    pub fn modern_standby(&self) -> bool {
        self.states.s0_low_power_idle.is_available()
    }

    pub fn hibernate_usable(&self) -> bool {
        self.hibernation == HibernationStatus::Enabled
    }

    /// Fast Startup setting after the documented force-on policy override.
    /// This is still only the control state: hibernation must also be usable
    /// for hybrid shutdown to work. If the policy probe failed, a local `on`
    /// remains meaningful because every possible policy outcome still leaves
    /// the setting on; local `off` is then honestly unknown.
    pub fn fast_startup_effective_enabled(&self) -> Option<bool> {
        match self.fast_startup_policy_forced_on {
            Some(true) => Some(true),
            Some(false) => self.fast_startup_enabled,
            None => match self.fast_startup_enabled {
                Some(true) => Some(true),
                _ => None,
            },
        }
    }

    /// Intrinsic requirements for automatic hibernation escalation. This
    /// method deliberately excludes RTCWAKE because minibook-toolkit manages that
    /// power-setting state through its backup/restore convergence path.
    pub fn auto_hibernate_blockers(&self) -> Vec<AutoHibernateBlocker> {
        let mut blockers = Vec::new();
        if !self.windows_platform {
            blockers.push(AutoHibernateBlocker::WindowsOnly);
        }
        if !self.states.any_sleep_state() {
            blockers.push(AutoHibernateBlocker::NoSleepState);
        }
        match self.hibernation {
            HibernationStatus::Enabled => {}
            HibernationStatus::Disabled => blockers.push(AutoHibernateBlocker::HibernateDisabled),
            HibernationStatus::Unsupported => {
                blockers.push(AutoHibernateBlocker::HibernateUnsupported)
            }
            HibernationStatus::Unknown => blockers.push(AutoHibernateBlocker::HibernateUnknown),
        }
        match self.battery_present {
            Some(true) => {}
            Some(false) => blockers.push(AutoHibernateBlocker::NoBattery),
            None => blockers.push(AutoHibernateBlocker::BatteryUnknown),
        }
        blockers
    }

    /// Operational blockers for the user's actual threshold policy. In
    /// addition to intrinsic capabilities, a nonzero AC/DC threshold requires
    /// the **current** scheme's matching RTCWAKE branch to be exactly 1:
    /// Windows treats 0 as disabled and 2 as important-timers-only, while the
    /// guardian uses an ordinary process timer. minibook-toolkit normally converges
    /// that value automatically; surfacing a wrong/unknown value here is the
    /// honest failure signal when convergence or a foreign-scheme change
    /// prevents it.
    pub fn operational_auto_hibernate_blockers(
        &self,
        thresholds: crate::sleepguardian::GuardianThresholds,
    ) -> Vec<AutoHibernateBlocker> {
        let mut blockers = self.auto_hibernate_blockers();
        if self.windows_platform {
            if thresholds.ac_minutes != 0 {
                match self.wake_timers.allows_ordinary_timers(true) {
                    Some(true) => {}
                    Some(false) => blockers.push(AutoHibernateBlocker::WakeTimerAcBlocked),
                    None => blockers.push(AutoHibernateBlocker::WakeTimerAcUnknown),
                }
            }
            if thresholds.dc_minutes != 0 {
                match self.wake_timers.allows_ordinary_timers(false) {
                    Some(true) => {}
                    Some(false) => blockers.push(AutoHibernateBlocker::WakeTimerDcBlocked),
                    None => blockers.push(AutoHibernateBlocker::WakeTimerDcUnknown),
                }
            }
        }
        blockers
    }

    /// Tri-state evidence for `powercfg /sleepstudy` support: `Some(true)`
    /// means S0 Low Power Idle was positively detected, `Some(false)` means it
    /// was positively absent, and `None` means the probe itself is unknown.
    /// The distinction matters because unsupported may be explained without a
    /// report attempt, while unknown must never be relabeled as unsupported.
    pub fn sleepstudy_supported(&self) -> Option<bool> {
        match self.states.s0_low_power_idle {
            CapabilityState::Available => Some(true),
            CapabilityState::Unavailable => Some(false),
            CapabilityState::Unknown => None,
        }
    }

    /// The PlatformAoAcOverride remediation is relevant only on machines that
    /// have S0 Low Power Idle but lack classic S3. On this round's S3 machine
    /// the path exists in code but is correctly not offered.
    pub fn aoac_override_relevant(&self) -> bool {
        self.modern_standby() && !self.classic_s3()
    }
}

/// Stable machine-facing blockers. UI strings translate these; tests assert
/// exact combinations without depending on prose.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AutoHibernateBlocker {
    WindowsOnly,
    NoSleepState,
    HibernateDisabled,
    HibernateUnsupported,
    HibernateUnknown,
    NoBattery,
    BatteryUnknown,
    WakeTimerAcBlocked,
    WakeTimerDcBlocked,
    WakeTimerAcUnknown,
    WakeTimerDcUnknown,
}

fn leading_whitespace_count(line: &str) -> usize {
    line.chars()
        .take_while(|ch| *ch == ' ' || *ch == '\t')
        .count()
}

fn classify_sleep_line(line: &str) -> Option<SleepStateKind> {
    let lower = line.trim().to_lowercase();
    // Technical standby tokens are stable even in localized powercfg output.
    // Order matters: S0/S3 must be checked before the generic word "standby".
    if lower.contains("s0 low power idle") {
        return Some(SleepStateKind::S0LowPowerIdle);
    }
    if lower.contains("(s1)") {
        return Some(SleepStateKind::S1);
    }
    if lower.contains("(s2)") {
        return Some(SleepStateKind::S2);
    }
    if lower.contains("(s3)") {
        return Some(SleepStateKind::S3);
    }

    // Human-facing names are localized. Recognize the canonical English set
    // and the most common community languages; unknown localizations remain
    // Unknown rather than being guessed.
    let hibernate_names = [
        "hibernate",
        "hibernation",
        "гибернация",
        "ruhezustand",
        "veille prolongée",
        "hibernación",
    ];
    if hibernate_names.iter().any(|name| lower.contains(name)) {
        return Some(SleepStateKind::Hibernate);
    }
    let fast_startup_names = [
        "fast startup",
        "быстрый запуск",
        "schnellstart",
        "démarrage rapide",
        "inicio rápido",
    ];
    if fast_startup_names.iter().any(|name| lower.contains(name)) {
        return Some(SleepStateKind::FastStartup);
    }
    let hybrid_names = [
        "hybrid sleep",
        "гибридный сон",
        "hybrider energiesparmodus",
        "veille hybride",
        "suspensión híbrida",
    ];
    if hybrid_names.iter().any(|name| lower.contains(name)) {
        return Some(SleepStateKind::HybridSleep);
    }
    None
}

/// Parse `powercfg /a` without assuming localized section headers. The
/// command's stable structure is: first a top-level available-states header,
/// then a top-level unavailable-states header. State entries are indented by
/// exactly four columns; reason lines are indented deeper. This structural
/// parse keeps S3/S0 detection localization-independent for the technical
/// tokens that matter most.
pub fn parse_powercfg_a(text: &str) -> SleepStates {
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Section {
        Before,
        Available,
        Unavailable,
    }

    let mut states = SleepStates::default();
    let mut section = Section::Before;
    let mut current: Option<SleepStateKind> = None;
    let mut saw_second_header = false;

    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let indent = leading_whitespace_count(line);
        if indent == 0 {
            // The first top-level line opens the available section; the next
            // one opens unavailable. This deliberately avoids matching the
            // English sentence text.
            if !saw_second_header {
                if section == Section::Before {
                    section = Section::Available;
                } else {
                    section = Section::Unavailable;
                    saw_second_header = true;
                }
            }
            current = None;
            continue;
        }

        if line.starts_with("    ") && indent == 4 {
            if let Some(kind) = classify_sleep_line(line) {
                let state = match section {
                    Section::Available => CapabilityState::Available,
                    Section::Unavailable => CapabilityState::Unavailable,
                    Section::Before => CapabilityState::Unknown,
                };
                states.set(kind, state);
                current = Some(kind);
            } else {
                current = None;
            }
        } else if line.starts_with('\t') || indent > 4 {
            if section == Section::Unavailable {
                if let Some(kind) = current {
                    let entry = states.unavailable_reasons.entry(kind).or_default();
                    if !entry.is_empty() {
                        entry.push(' ');
                    }
                    entry.push_str(trimmed);
                }
            }
        }
    }
    states
}

/// Derive hibernation usability. The disabled/unsupported split uses the
/// canonical English reason when present; without that evidence an
/// unavailable hibernate is conservatively Unsupported rather than something
/// remediation should blindly toggle.
pub fn hibernation_status(states: &SleepStates) -> HibernationStatus {
    match states.hibernate {
        CapabilityState::Available => HibernationStatus::Enabled,
        CapabilityState::Unavailable => {
            let reason = states
                .unavailable_reasons
                .get(&SleepStateKind::Hibernate)
                .map(|value| value.to_ascii_lowercase())
                .unwrap_or_default();
            if reason.contains("has not been enabled") || reason.contains("not been enabled") {
                HibernationStatus::Disabled
            } else {
                HibernationStatus::Unsupported
            }
        }
        CapabilityState::Unknown => HibernationStatus::Unknown,
    }
}

/// Combine `/a` usability with the registry policy state. Modern Windows keeps
/// `HibernateEnabledDefault` under Control\\Power and creates explicit
/// `HibernateEnabled` when hibernation is turned off; unlike the localized
/// "has not been enabled" sentence, that zero is language-independent. A
/// positive registry policy does **not** by itself prove usability, because
/// firmware or another platform blocker can still make `/a` unavailable.
pub fn hibernation_status_with_policy(
    states: &SleepStates,
    policy_enabled: Option<bool>,
) -> HibernationStatus {
    let parsed = hibernation_status(states);
    if parsed == HibernationStatus::Enabled {
        return HibernationStatus::Enabled;
    }
    if policy_enabled == Some(false) {
        return HibernationStatus::Disabled;
    }
    parsed
}

/// Parse RTCWAKE AC/DC indices from targeted `powercfg /qh` output. The
/// setting GUID anchors the relevant region without localized labels; the
/// shared scalar parser then uses powercfg's stable AC-then-DC hex-value
/// ordering. If a whole subgroup rather than a single setting is ever passed,
/// parsing stops before the next foreign GUID-shaped row instead of leaking
/// values from another setting.
pub fn parse_wake_timer_qh(text: &str) -> Option<(u32, u32)> {
    let lower = text.to_ascii_lowercase();
    let start = lower.find(RTCWAKE_GUID)?;
    let region = &text[start..];
    let mut scoped = String::new();
    for (index, line) in region.lines().enumerate() {
        if index != 0 {
            if let Some(guid) = crate::powercfgparse::extract_guid(line) {
                if !guid.eq_ignore_ascii_case(RTCWAKE_GUID) {
                    break;
                }
            }
        }
        scoped.push_str(line);
        scoped.push('\n');
    }
    crate::powercfgparse::parse_setting_indices(&scoped)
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

/// Read the language-independent hibernation policy values. `HibernateEnabled`
/// is the explicit override; when absent, `HibernateEnabledDefault` is the
/// effective default. Both are read-only probes here — changes belong to the
/// consented elevated `powercfg /hibernate` helper.
#[cfg(windows)]
pub(crate) fn read_hibernate_policy_enabled(errors: &mut Vec<String>) -> Option<bool> {
    use winreg::enums::HKEY_LOCAL_MACHINE;
    use winreg::RegKey;

    let key = match RegKey::predef(HKEY_LOCAL_MACHINE)
        .open_subkey(r"SYSTEM\CurrentControlSet\Control\Power")
    {
        Ok(key) => key,
        Err(err) => {
            errors.push(format!("open HKLM Control\\Power for hibernate policy probe: {err}"));
            return None;
        }
    };
    match key.get_value::<u32, _>("HibernateEnabled") {
        Ok(value) => Some(value != 0),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            match key.get_value::<u32, _>("HibernateEnabledDefault") {
                Ok(value) => Some(value != 0),
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => None,
                Err(err) => {
                    errors.push(format!("read HibernateEnabledDefault: {err}"));
                    None
                }
            }
        }
        Err(err) => {
            errors.push(format!("read HibernateEnabled: {err}"));
            None
        }
    }
}

#[cfg(windows)]
fn read_fast_startup_enabled(errors: &mut Vec<String>) -> Option<bool> {
    use winreg::enums::HKEY_LOCAL_MACHINE;
    use winreg::RegKey;

    match RegKey::predef(HKEY_LOCAL_MACHINE)
        .open_subkey(r"SYSTEM\CurrentControlSet\Control\Session Manager\Power")
        .and_then(|key| key.get_value::<u32, _>("HiberbootEnabled"))
    {
        Ok(value) => Some(value != 0),
        Err(err) => {
            errors.push(format!("read HiberbootEnabled: {err}"));
            None
        }
    }
}

/// Probe Microsoft's documented ADMX-backed "Require use of fast startup"
/// policy. Absence and an explicit zero both mean that the local setting is
/// used; only a nonzero policy value is a force-on override. Probe errors are
/// kept distinct because a hidden override must not be mistaken for absence.
#[cfg(windows)]
pub(crate) fn read_fast_startup_policy_forced_on(errors: &mut Vec<String>) -> Option<bool> {
    use winreg::enums::HKEY_LOCAL_MACHINE;
    use winreg::RegKey;

    let key = match RegKey::predef(HKEY_LOCAL_MACHINE)
        .open_subkey(r"Software\Policies\Microsoft\Windows\System")
    {
        Ok(key) => key,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Some(false),
        Err(err) => {
            errors.push(format!("open HKLM Windows System policy key for HiberbootEnabled: {err}"));
            return None;
        }
    };
    match key.get_value::<u32, _>("HiberbootEnabled") {
        Ok(value) => Some(value != 0),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Some(false),
        Err(err) => {
            errors.push(format!("read policy HiberbootEnabled: {err}"));
            None
        }
    }
}

#[cfg(windows)]
fn read_aoac_override(errors: &mut Vec<String>) -> (Option<bool>, Option<u32>) {
    use winreg::enums::HKEY_LOCAL_MACHINE;
    use winreg::RegKey;

    let key = match RegKey::predef(HKEY_LOCAL_MACHINE)
        .open_subkey(r"SYSTEM\CurrentControlSet\Control\Power")
    {
        Ok(key) => key,
        Err(err) => {
            errors.push(format!(
                "open HKLM Control\\Power for PlatformAoAcOverride probe: {err}"
            ));
            return (None, None);
        }
    };
    match key.get_value::<u32, _>("PlatformAoAcOverride") {
        Ok(value) => (Some(true), Some(value)),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => (Some(false), None),
        Err(err) => {
            errors.push(format!("read PlatformAoAcOverride: {err}"));
            (None, None)
        }
    }
}

#[cfg(windows)]
fn read_hardware_identity(errors: &mut Vec<String>) -> HardwareIdentity {
    use winreg::enums::HKEY_LOCAL_MACHINE;
    use winreg::RegKey;

    let key =
        match RegKey::predef(HKEY_LOCAL_MACHINE).open_subkey(r"HARDWARE\DESCRIPTION\System\BIOS") {
            Ok(key) => key,
            Err(err) => {
                errors.push(format!("open hardware BIOS identity key: {err}"));
                return HardwareIdentity::default();
            }
        };
    let manufacturer = key.get_value::<String, _>("SystemManufacturer").ok();
    let model = key.get_value::<String, _>("SystemProductName").ok();
    if manufacturer.is_none() && model.is_none() {
        errors.push("hardware BIOS identity values absent".to_owned());
    }
    HardwareIdentity {
        manufacturer,
        model,
    }
}

/// Probe the live Windows machine. Every subsystem failure is isolated into
/// `probe_errors`: partial truth is more useful than no report, and unknown
/// is safer than a false negative.
#[cfg(windows)]
pub fn probe() -> SleepCapabilities {
    let mut errors = Vec::new();
    let states = match run_powercfg(&["/a"]) {
        Ok(output) => parse_powercfg_a(&output),
        Err(err) => {
            errors.push(format!("powercfg /a: {err}"));
            SleepStates::default()
        }
    };
    let hibernate_policy = read_hibernate_policy_enabled(&mut errors);
    let hibernation = hibernation_status_with_policy(&states, hibernate_policy);
    let fast_startup_enabled = read_fast_startup_enabled(&mut errors);
    let fast_startup_policy_forced_on = read_fast_startup_policy_forced_on(&mut errors);
    let (aoac_override_present, aoac_override_value) = read_aoac_override(&mut errors);
    let hardware = read_hardware_identity(&mut errors);
    let active_scheme = crate::backend::windows::active_scheme_guid_string().ok();
    if active_scheme.is_none() {
        errors.push("active power scheme GUID unavailable".to_owned());
    }

    let mut active_actions = ActivePowerActions::default();
    let mut wake_timers = WakeTimerSettings::default();
    if let Some(scheme) = active_scheme.as_deref() {
        match crate::backend::windows::read_lid_action(scheme) {
            Ok((ac, dc)) => {
                active_actions.lid_ac = Some(ac);
                active_actions.lid_dc = Some(dc);
            }
            Err(err) => errors.push(format!("read active LIDACTION: {err}")),
        }
        match crate::backend::windows::read_power_button_action(scheme) {
            Ok((ac, dc)) => {
                active_actions.power_button_ac = Some(ac);
                active_actions.power_button_dc = Some(dc);
            }
            Err(err) => errors.push(format!("read active PBUTTONACTION: {err}")),
        }
        match run_powercfg(&["/qh", scheme, SUB_SLEEP_GUID, RTCWAKE_GUID]) {
            Ok(output) => match parse_wake_timer_qh(&output) {
                Some((ac, dc)) => {
                    wake_timers.ac = Some(ac);
                    wake_timers.dc = Some(dc);
                }
                None => errors.push("RTCWAKE values not found in powercfg /qh output".to_owned()),
            },
            Err(err) => errors.push(format!("read RTCWAKE settings: {err}")),
        }
    }

    let battery_present = crate::sysmon::read_battery().map(|battery| battery.present);

    SleepCapabilities {
        states,
        hibernation,
        fast_startup_enabled,
        fast_startup_policy_forced_on,
        aoac_override_present,
        aoac_override_value,
        wake_timers,
        active_scheme,
        active_actions,
        battery_present,
        hardware,
        probe_errors: errors,
        windows_platform: true,
    }
}

/// Non-Windows honest unsupported snapshot. Linux compilation remains part of
/// the quality matrix even though the guardian itself is Windows-only.
#[cfg(not(windows))]
pub fn probe() -> SleepCapabilities {
    SleepCapabilities {
        states: SleepStates::default(),
        hibernation: HibernationStatus::Unknown,
        fast_startup_enabled: None,
        fast_startup_policy_forced_on: None,
        aoac_override_present: None,
        aoac_override_value: None,
        wake_timers: WakeTimerSettings::default(),
        active_scheme: None,
        active_actions: ActivePowerActions::default(),
        battery_present: crate::sysmon::read_battery().map(|battery| battery.present),
        hardware: HardwareIdentity::default(),
        probe_errors: vec!["sleep capability probing is implemented only on Windows".to_owned()],
        windows_platform: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn minibook_s3_fixture_parses_available_and_unavailable_states() {
        let parsed = parse_powercfg_a(include_str!("../tests/fixtures/powercfg-a-s3-minibook.txt"));
        assert_eq!(parsed.s3, CapabilityState::Available);
        assert_eq!(parsed.hibernate, CapabilityState::Available);
        assert_eq!(parsed.fast_startup, CapabilityState::Available);
        assert_eq!(parsed.s0_low_power_idle, CapabilityState::Unavailable);
        assert_eq!(parsed.s1, CapabilityState::Unavailable);
        assert_eq!(parsed.s2, CapabilityState::Unavailable);
        assert_eq!(parsed.hybrid_sleep, CapabilityState::Unavailable);
        assert!(parsed.any_sleep_state());
        assert!(parsed.s3.is_available());
        assert!(!parsed.s0_low_power_idle.is_available());
        assert!(parsed
            .unavailable_reasons
            .get(&SleepStateKind::S1)
            .is_some_and(|reason| reason.contains("firmware")));
    }

    #[test]
    fn s0ix_fixture_parses_inverse_landscape() {
        let parsed = parse_powercfg_a(include_str!(
            "../tests/fixtures/powercfg-a-s0ix-synthetic.txt"
        ));
        assert_eq!(parsed.s0_low_power_idle, CapabilityState::Available);
        assert_eq!(parsed.s3, CapabilityState::Unavailable);
        assert_eq!(parsed.hibernate, CapabilityState::Available);
        assert_eq!(parsed.fast_startup, CapabilityState::Available);
        assert!(parsed.any_sleep_state());
        assert!(parsed.s0_low_power_idle.is_available());
        assert!(!parsed.s3.is_available());
    }

    #[test]
    fn unicode_state_names_lowercase_correctly() {
        assert_eq!(
            classify_sleep_line("    Гибернация"),
            Some(SleepStateKind::Hibernate)
        );
        assert_eq!(
            classify_sleep_line("    Быстрый запуск"),
            Some(SleepStateKind::FastStartup)
        );
    }

    #[test]
    fn parser_uses_structure_not_english_headers() {
        // Same two-section shape with invented localized headers. Technical Sx
        // tokens must still classify correctly; unrecognized human names may
        // remain unknown by design.
        let text = "Zustände verfügbar:\n    Standby (S3)\n\nZustände nicht verfügbar:\n    Standby (S0 Low Power Idle)\n        firmware\n";
        let parsed = parse_powercfg_a(text);
        assert_eq!(parsed.s3, CapabilityState::Available);
        assert_eq!(parsed.s0_low_power_idle, CapabilityState::Unavailable);
    }

    #[test]
    fn hibernate_disabled_reason_is_distinct_from_unsupported() {
        let mut states = SleepStates::default();
        states.hibernate = CapabilityState::Unavailable;
        states.unavailable_reasons.insert(
            SleepStateKind::Hibernate,
            "Hibernation has not been enabled.".to_owned(),
        );
        assert_eq!(hibernation_status(&states), HibernationStatus::Disabled);

        states.unavailable_reasons.insert(
            SleepStateKind::Hibernate,
            "The system firmware does not support hibernation.".to_owned(),
        );
        assert_eq!(hibernation_status(&states), HibernationStatus::Unsupported);
    }

    #[test]
    fn registry_policy_disambiguates_localized_disabled_reason() {
        let mut states = SleepStates::default();
        states.hibernate = CapabilityState::Unavailable;
        states.unavailable_reasons.insert(
            SleepStateKind::Hibernate,
            "localized sentence the parser does not know".to_owned(),
        );
        assert_eq!(
            hibernation_status_with_policy(&states, Some(false)),
            HibernationStatus::Disabled
        );
        assert_eq!(
            hibernation_status_with_policy(&states, Some(true)),
            HibernationStatus::Unsupported
        );

        states.hibernate = CapabilityState::Available;
        assert_eq!(
            hibernation_status_with_policy(&states, Some(false)),
            HibernationStatus::Enabled
        );
    }

    fn capable_caps() -> SleepCapabilities {
        let mut states = SleepStates::default();
        states.s3 = CapabilityState::Available;
        SleepCapabilities {
            states,
            hibernation: HibernationStatus::Enabled,
            fast_startup_enabled: Some(true),
            fast_startup_policy_forced_on: Some(false),
            aoac_override_present: Some(false),
            aoac_override_value: None,
            wake_timers: WakeTimerSettings {
                ac: Some(1),
                dc: Some(1),
            },
            active_scheme: Some("scheme".to_owned()),
            active_actions: ActivePowerActions::default(),
            battery_present: Some(true),
            hardware: HardwareIdentity::default(),
            probe_errors: Vec::new(),
            windows_platform: true,
        }
    }

    #[test]
    fn sleepstudy_support_is_tri_state_not_a_false_negative() {
        let mut caps = capable_caps();
        assert_eq!(caps.sleepstudy_supported(), None);
        caps.states.s0_low_power_idle = CapabilityState::Unavailable;
        assert_eq!(caps.sleepstudy_supported(), Some(false));
        caps.states.s0_low_power_idle = CapabilityState::Available;
        assert_eq!(caps.sleepstudy_supported(), Some(true));
    }

    #[test]
    fn fast_startup_policy_override_changes_effective_control_state() {
        let mut caps = capable_caps();
        caps.fast_startup_enabled = Some(false);
        caps.fast_startup_policy_forced_on = Some(false);
        assert_eq!(caps.fast_startup_effective_enabled(), Some(false));

        caps.fast_startup_policy_forced_on = Some(true);
        assert_eq!(caps.fast_startup_effective_enabled(), Some(true));

        caps.fast_startup_policy_forced_on = None;
        assert_eq!(caps.fast_startup_effective_enabled(), None);
        caps.fast_startup_enabled = Some(true);
        assert_eq!(caps.fast_startup_effective_enabled(), Some(true));
    }

    #[test]
    fn operational_blockers_require_exact_ordinary_timer_policy_only_for_enabled_branches() {
        let thresholds = crate::sleepguardian::GuardianThresholds {
            ac_minutes: 0,
            dc_minutes: 120,
        };
        let mut caps = capable_caps();
        assert!(caps
            .operational_auto_hibernate_blockers(thresholds)
            .is_empty());

        // Important-timers-only (2) is not sufficient for the guardian's
        // ordinary process-local waitable timer.
        caps.wake_timers.dc = Some(2);
        assert_eq!(
            caps.operational_auto_hibernate_blockers(thresholds),
            vec![AutoHibernateBlocker::WakeTimerDcBlocked]
        );

        // A zero AC threshold means an unreadable AC value is irrelevant.
        caps.wake_timers.ac = None;
        caps.wake_timers.dc = Some(1);
        assert!(caps
            .operational_auto_hibernate_blockers(thresholds)
            .is_empty());

        let both = crate::sleepguardian::GuardianThresholds {
            ac_minutes: 30,
            dc_minutes: 120,
        };
        assert_eq!(
            caps.operational_auto_hibernate_blockers(both),
            vec![AutoHibernateBlocker::WakeTimerAcUnknown]
        );
    }

    #[test]
    fn wake_timer_parser_reads_guid_scoped_indices() {
        let text = "  Power Setting GUID: bd3b718a-0680-4d9d-8ab2-e1d2b4ac806d  (Allow wake timers)\n    Current AC Power Setting Index: 0x00000001\n    Current DC Power Setting Index: 0x00000000\n";
        assert_eq!(parse_wake_timer_qh(text), Some((1, 0)));
    }

    #[test]
    fn wake_timer_parser_rejects_missing_or_malformed_values() {
        assert_eq!(parse_wake_timer_qh("no such guid"), None);
        let malformed = "bd3b718a-0680-4d9d-8ab2-e1d2b4ac806d\nCurrent AC Power Setting Index: potato\nCurrent DC Power Setting Index: 0x00000000\n";
        assert_eq!(parse_wake_timer_qh(malformed), None);
    }

    #[test]
    fn wake_timer_parser_survives_localized_value_labels() {
        let text = "  Power Setting GUID: bd3b718a-0680-4d9d-8ab2-e1d2b4ac806d  (localized name)\n    localized AC row: 0x00000001\n    localized DC row: 0x00000000\n";
        assert_eq!(parse_wake_timer_qh(text), Some((1, 0)));
    }

    #[test]
    fn wake_timer_parser_does_not_leak_next_setting_values() {
        let text = "  Power Setting GUID: bd3b718a-0680-4d9d-8ab2-e1d2b4ac806d  (localized name)\n    localized AC row: 0x00000001\n    localized DC row: 0x00000000\n  Power Setting GUID: 29f6c1db-86da-48c5-9fdb-f2b67b1f44da  (other)\n    localized AC row: 0x00000002\n    localized DC row: 0x00000002\n";
        assert_eq!(parse_wake_timer_qh(text), Some((1, 0)));
    }

    #[test]
    fn auto_hibernate_blockers_are_capability_driven() {
        let base = SleepCapabilities {
            states: SleepStates::default(),
            hibernation: HibernationStatus::Enabled,
            fast_startup_enabled: None,
            fast_startup_policy_forced_on: None,
            aoac_override_present: Some(false),
            aoac_override_value: None,
            wake_timers: WakeTimerSettings::default(),
            active_scheme: None,
            active_actions: ActivePowerActions::default(),
            battery_present: Some(true),
            hardware: HardwareIdentity::default(),
            probe_errors: Vec::new(),
            windows_platform: true,
        };
        assert_eq!(
            base.auto_hibernate_blockers(),
            vec![AutoHibernateBlocker::NoSleepState]
        );
        let mut good = base.clone();
        good.states.s3 = CapabilityState::Available;
        assert!(good.auto_hibernate_blockers().is_empty());
        good.hibernation = HibernationStatus::Disabled;
        assert_eq!(
            good.auto_hibernate_blockers(),
            vec![AutoHibernateBlocker::HibernateDisabled]
        );

        let mut unknown_battery = base.clone();
        unknown_battery.states.s3 = CapabilityState::Available;
        unknown_battery.battery_present = None;
        assert_eq!(
            unknown_battery.auto_hibernate_blockers(),
            vec![AutoHibernateBlocker::BatteryUnknown]
        );
    }

    #[test]
    fn ordinary_timer_permission_requires_exact_enable_index() {
        let settings = WakeTimerSettings {
            ac: Some(1),
            dc: Some(0),
        };
        assert_eq!(settings.allows_ordinary_timers(true), Some(true));
        assert_eq!(settings.allows_ordinary_timers(false), Some(false));
        let important_only = WakeTimerSettings {
            ac: Some(2),
            dc: Some(2),
        };
        assert_eq!(important_only.allows_ordinary_timers(false), Some(false));
        let unknown = WakeTimerSettings::default();
        assert_eq!(unknown.allows_ordinary_timers(false), None);
    }
}
