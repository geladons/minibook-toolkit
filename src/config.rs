use crate::mode::Mode;
use crate::power_button::PowerButtonAction;
use serde::{Deserialize, Serialize};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

/// Write a complete replacement candidate and flush its data before the
/// atomic rename. A process crash is already safe without this because the
/// kernel cache survives the process, but rollback backups must also survive
/// the abrupt power/reset failures that power software is specifically meant
/// to recover from.
fn write_synced(path: &Path, text: &str) -> Result<(), String> {
    let mut file = OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .open(path)
        .map_err(|err| format!("open {} for write: {err}", path.display()))?;
    file.write_all(text.as_bytes())
        .map_err(|err| format!("write {}: {err}", path.display()))?;
    file.sync_data()
        .map_err(|err| format!("flush {}: {err}", path.display()))
}

const APP_DIR: &str = "minibook-toolkit";
/// Round-11 rebrand: the pre-migration configuration directory name. The
/// migration itself lives in `migrate.rs`; this constant exists so the
/// fallback-read and the migrator can never disagree about the name.
pub(crate) const LEGACY_APP_DIR: &str = "power-mode";
const CONFIG_FILE: &str = "config.toml";

/// Per-mode energy-saver preference. The product applies it exactly once when
/// the user switches into the mode and then deliberately leaves the system
/// state alone: a manual energy-saver flip afterwards is the user's right and
/// is never overwritten until the next mode switch.
///
/// Windows-only in effect. The values parse on every platform so the same
/// config file can be shared, but Linux has no system energy-saver surface
/// and the preference is documented as inert there.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum EnergySaverPreference {
    /// Switching into the mode turns the system energy saver on.
    On,
    /// Switching into the mode turns the system energy saver off.
    Off,
    /// The mode does not touch the system energy saver at all.
    None,
}

/// UI language selection. `Auto` follows the operating-system display
/// language (Russian maps to RU, everything else to EN); the explicit values
/// are a user override. Parsed on every platform so config files are
/// portable; only Windows has a system-locale detection implementation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Language {
    Auto,
    Ru,
    En,
}

impl Default for Language {
    fn default() -> Self {
        Self::Auto
    }
}

/// Energy-saver preferences of one power mode. The field is optional in TOML
/// so a present-but-empty `[modes.eco]` table cannot accidentally erase the
/// documented per-mode default; resolution happens in
/// [`ModePreferences::preference_for`].
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ModeEnergySaver {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub es_preference: Option<EnergySaverPreference>,
    /// Optional per-mode display-brightness override written into the mode's
    /// power scheme (both AC and DC branches), percent 0-100. `None` means
    /// power-mode does not manage scheme brightness at all: the value Windows
    /// itself keeps in the scheme is left alone. This is deliberately opt-in —
    /// on modern Windows the brightness power setting is mostly legacy state
    /// synchronized from the user's manual brightness, so overriding it is a
    /// power-user feature, not a default behavior.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub brightness: Option<u32>,
}

/// The three per-mode energy-saver preference slots. `Default` populates the
/// documented product defaults explicitly (eco = on, normal = none, max = off)
/// so freshly written config files show the effective values instead of
/// leaving the user to guess them.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(default)]
pub struct ModePreferences {
    pub eco: ModeEnergySaver,
    pub normal: ModeEnergySaver,
    pub max: ModeEnergySaver,
}

impl Default for ModePreferences {
    fn default() -> Self {
        Self {
            eco: ModeEnergySaver {
                es_preference: Some(EnergySaverPreference::On),
                brightness: None,
            },
            normal: ModeEnergySaver {
                es_preference: Some(EnergySaverPreference::None),
                brightness: None,
            },
            max: ModeEnergySaver {
                es_preference: Some(EnergySaverPreference::Off),
                brightness: None,
            },
        }
    }
}

impl ModePreferences {
    /// Mutable access to one mode's preference slot, for settings edits.
    pub fn slot_mut(&mut self, mode: Mode) -> &mut ModeEnergySaver {
        match mode {
            Mode::Eco => &mut self.eco,
            Mode::Normal => &mut self.normal,
            Mode::Max => &mut self.max,
        }
    }

    /// Read access to one mode's preference slot.
    pub fn slot(&self, mode: Mode) -> &ModeEnergySaver {
        match mode {
            Mode::Eco => &self.eco,
            Mode::Normal => &self.normal,
            Mode::Max => &self.max,
        }
    }
}

impl ModePreferences {
    /// Documented per-mode default when the user has not written a preference.
    pub fn default_preference(mode: Mode) -> EnergySaverPreference {
        match mode {
            Mode::Eco => EnergySaverPreference::On,
            Mode::Normal => EnergySaverPreference::None,
            Mode::Max => EnergySaverPreference::Off,
        }
    }

    /// Effective preference for a mode: the user's configured value when
    /// present, otherwise the documented per-mode default.
    pub fn preference_for(&self, mode: Mode) -> EnergySaverPreference {
        let slot = match mode {
            Mode::Eco => &self.eco,
            Mode::Normal => &self.normal,
            Mode::Max => &self.max,
        };
        slot.es_preference
            .unwrap_or_else(|| Self::default_preference(mode))
    }
}

/// User-tunable RAPL power-limit profile for one mode, in plain integer
/// units. Validation happens at the use site against the exact IPC bounds:
/// a hand-edited out-of-range value must disable that mode's apply with a
/// visible explanation rather than be silently clamped into a hardware write
/// the user never asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RaplProfileConfig {
    pub pl1_mw: u32,
    pub pl2_mw: u32,
    pub pl1_tau_ms: u32,
    pub pl2_tau_ms: u32,
}

impl RaplProfileConfig {
    pub fn to_wire(&self) -> crate::hwproto::RaplProfileWire {
        crate::hwproto::RaplProfileWire {
            pl1_mw: self.pl1_mw,
            pl2_mw: self.pl2_mw,
            pl1_tau_ms: self.pl1_tau_ms,
            pl2_tau_ms: self.pl2_tau_ms,
        }
    }

    pub fn validate(&self) -> Result<(), String> {
        self.to_wire()
            .validate()
            .map_err(|error| error.to_string())
    }
}

/// Hardware-control configuration. The master enable is deliberately
/// default-off: the first write to machine silicon must be a deliberate
/// user decision, and the controlled live validation on the MiniBook is
/// performed with this flag flipped explicitly. Per-mode defaults derive
/// from the phase-1 live measurement (PL1 20000 mW tau ~1750 ms, PL2
/// 40000 mW — captured while ThrottleStop was running, so possibly
/// ThrottleStop-applied rather than factory firmware; they are starting
/// points, not truths).
/// User-facing fan intent. Mirrors the wire protocol's named policy classes
/// exactly; raw duty is deliberately not representable in the user config,
/// the IPC schema or anywhere above the controller itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum FanModeConfig {
    Auto,
    Quiet,
    Balanced,
    Performance,
    /// Round-12 advanced control: a user-shaped two-anchor curve in the
    /// product's canonical units — whole degrees Celsius and the raw EC
    /// duty byte exactly as the panel displays it ("duty 46/255"). One
    /// scale everywhere, no conversion ambiguity. Validation against the
    /// engineering envelope happens at the wire boundary in the
    /// controller; the config layer stores intent, not verdicts.
    Custom {
        low_temp_c: i32,
        low_duty_raw: u8,
        high_temp_c: i32,
        high_duty_raw: u8,
    },
    /// Round-12 advanced control: fixed duty hold, raw byte units.
    Manual { duty_raw: u8 },
}


impl Default for FanModeConfig {
    fn default() -> Self {
        Self::Auto
    }
}

impl FanModeConfig {
    pub fn to_wire(self) -> crate::hwproto::FanModeWire {
        match self {
            Self::Auto => crate::hwproto::FanModeWire::Auto,
            Self::Quiet => crate::hwproto::FanModeWire::Quiet,
            Self::Balanced => crate::hwproto::FanModeWire::Balanced,
            Self::Performance => crate::hwproto::FanModeWire::Performance,
            Self::Custom {
                low_temp_c,
                low_duty_raw,
                high_temp_c,
                high_duty_raw,
            } => crate::hwproto::FanModeWire::Custom {
                low_temp_centic: low_temp_c * 100,
                low_duty: low_duty_raw,
                high_temp_centic: high_temp_c * 100,
                high_duty: high_duty_raw,
            },
            Self::Manual { duty_raw } => crate::hwproto::FanModeWire::Manual { duty: duty_raw },
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct HardwareConfig {
    pub rapl_control_enabled: bool,
    pub rapl_eco: RaplProfileConfig,
    pub rapl_normal: RaplProfileConfig,
    pub rapl_max: RaplProfileConfig,
    /// Per-mode fan intent, applied atomically with every mode switch and
    /// re-asserted at application startup exactly like the RAPL enforcement:
    /// the service does not remember user intent across restarts by design,
    /// so the UI-side owner re-applies it. `Auto` in a mode means firmware
    /// automatic — an explicit release when power-mode currently owns manual
    /// control, and a no-op otherwise. When every mode is `Auto` the fan IPC
    /// is never sent at all: the feature is fully off and the firmware owns
    /// the fan exactly as if power-mode did not exist.
    pub fan_eco: FanModeConfig,
    pub fan_normal: FanModeConfig,
    pub fan_max: FanModeConfig,
}

impl Default for HardwareConfig {
    fn default() -> Self {
        Self {
            rapl_control_enabled: false,
            rapl_eco: RaplProfileConfig {
                pl1_mw: 8_000,
                pl2_mw: 15_000,
                pl1_tau_ms: 28_000,
                pl2_tau_ms: 10,
            },
            rapl_normal: RaplProfileConfig {
                pl1_mw: 20_000,
                pl2_mw: 40_000,
                pl1_tau_ms: 1_750,
                pl2_tau_ms: 10,
            },
            rapl_max: RaplProfileConfig {
                pl1_mw: 25_000,
                pl2_mw: 45_000,
                pl1_tau_ms: 28_000,
                pl2_tau_ms: 10,
            },
            fan_eco: FanModeConfig::Auto,
            fan_normal: FanModeConfig::Auto,
            fan_max: FanModeConfig::Auto,
        }
    }
}

impl HardwareConfig {
    pub fn profile_for(&self, mode: Mode) -> RaplProfileConfig {
        match mode {
            Mode::Eco => self.rapl_eco,
            Mode::Normal => self.rapl_normal,
            Mode::Max => self.rapl_max,
        }
    }

    pub fn profile_mut(&mut self, mode: Mode) -> &mut RaplProfileConfig {
        match mode {
            Mode::Eco => &mut self.rapl_eco,
            Mode::Normal => &mut self.rapl_normal,
            Mode::Max => &mut self.rapl_max,
        }
    }

    pub fn fan_for(&self, mode: Mode) -> FanModeConfig {
        match mode {
            Mode::Eco => self.fan_eco,
            Mode::Normal => self.fan_normal,
            Mode::Max => self.fan_max,
        }
    }

    pub fn fan_mut(&mut self, mode: Mode) -> &mut FanModeConfig {
        match mode {
            Mode::Eco => &mut self.fan_eco,
            Mode::Normal => &mut self.fan_normal,
            Mode::Max => &mut self.fan_max,
        }
    }

    /// Whether any mode carries a non-automatic fan intent. This is the
    /// feature's effective enable: with every mode on `Auto` no fan IPC is
    /// ever sent — not even releases — because nothing was ever engaged and
    /// firmware automatic is already the correct end state.
    pub fn any_fan_control(&self) -> bool {
        Mode::ALL
            .iter()
            .any(|mode| self.fan_for(*mode) != FanModeConfig::Auto)
    }
}

/// Which live-data items the panel and widget render. Every item defaults
/// to true (the round-6 behavior); users disable clutter, not features.
/// Applied at render time on every frame, so settings changes are live
/// without any window re-creation.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(default)]
pub struct DisplayItems {
    /// Battery charge percent in the panel battery line and the widget's
    /// compact status row. The battery icon itself stays — it is the
    /// affordance, not data clutter.
    pub battery_percent: bool,
    /// Charge/discharge power in watts (`SYSTEM_BATTERY_STATE.Rate`,
    /// firmware estimate — see `sysmon` for the honest machine measurements).
    pub watts: bool,
    /// Remaining-runtime prognosis (`h:mm left`) in the panel battery line.
    pub time_remaining: bool,
    /// CPU busy percent.
    pub cpu_load: bool,
    /// CPU frequency readback.
    pub cpu_freq: bool,
    /// Detailed battery capacity/wear/cycle facts when the firmware exposes
    /// them. This is read-only WMI/kernel telemetry, not charge control.
    pub battery_details: bool,
    /// GPU engine utilization and shared-memory usage through documented PDH
    /// counters. GPU frequency is not shown because Windows exposes no
    /// supported generic instantaneous clock counter on this machine class.
    pub gpu: bool,
    /// Physical memory usage.
    pub memory: bool,
    /// Effective-state summary in the panel header (effective overlay plus
    /// energy-saver engagement).
    pub effective_state: bool,
    /// Hardware-service telemetry row (package temperature/power, fan) in
    /// the panel. The row renders only when the service is reachable and
    /// actually reports data — an unreachable service hides the row rather
    /// than showing permanent "unavailable" clutter.
    pub hardware_telemetry: bool,
}

impl Default for DisplayItems {
    fn default() -> Self {
        Self {
            battery_percent: true,
            watts: true,
            time_remaining: true,
            cpu_load: true,
            cpu_freq: true,
            battery_details: true,
            gpu: true,
            memory: true,
            effective_state: true,
            hardware_telemetry: true,
        }
    }
}

impl DisplayItems {
    /// True when at least one battery-summary data item is enabled. Detailed
    /// health/cycle facts are panel-only and deliberately do not force the
    /// compact widget's battery segment to appear by themselves.
    pub fn any_battery_item(&self) -> bool {
        self.battery_percent || self.watts || self.time_remaining
    }

    /// True when at least one CPU-line item is enabled.
    pub fn any_cpu_item(&self) -> bool {
        self.cpu_load || self.cpu_freq
    }
}

/// Durable onboarding lifecycle. Only terminal outcomes matter across
/// restarts: `InProgress` means the user closed the process mid-wizard and
/// the wizard may resume once; `Completed`/`Skipped` are both one-shot
/// terminal states and never auto-open again.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OnboardingStatus {
    NotStarted,
    InProgress,
    Completed,
    Skipped,
}

impl Default for OnboardingStatus {
    fn default() -> Self {
        Self::NotStarted
    }
}

/// Refresh-ladder trial outcomes (round 16), additive schema-9 section.
/// Machine-specific knowledge: whether this particular panel unit tolerates
/// a rate is a manufacturing lottery, so the memory of which rates the user
/// already confirmed or rejected lives here rather than being re-tested.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct DisplayUnlockConfig {
    /// Rates the user explicitly confirmed working after a visible trial.
    pub confirmed_rates: Vec<u32>,
    /// Rates the user reverted from manually — the panel showed artifacts
    /// or the user disliked the result; do not suggest re-testing these.
    pub rejected_rates: Vec<u32>,
    /// The timing family the installed override was generated with —
    /// only "factory" installs are permitted now; legacy values remain
    /// readable for cleanup decisions. Empty before the first installation.
    /// Tracked because trial outcomes are family-scoped knowledge: a rate
    /// that artifacted under one geometry may scan clean under the other —
    /// switching families resets the outcome memory so the ladder stops
    /// prejudging rates that were never tried in the new geometry.
    pub installed_family: String,
    /// The family the user should try first on the next installation —
    /// defaults to factory, the only installable family.
    pub preferred_family: String,
    /// The opt-in startup rate: 60 means the tray re-applies the
    /// user-confirmed factory 60 Hz once at each sign-in through
    /// `boot_rate()`'s full eligibility check — never on the raw value
    /// alone. Zero means session-only: the machine boots stock and no
    /// automatic re-apply happens. Written only through the explicit
    /// "at Toolkit startup" confirmation, never as a side effect of a
    /// trial.
    pub boot_hz: u32,
}

impl Default for DisplayUnlockConfig {
    fn default() -> Self {
        Self {
            confirmed_rates: Vec::new(),
            rejected_rates: Vec::new(),
            installed_family: String::new(),
            preferred_family: "factory".to_owned(),
            boot_hz: 0,
        }
    }
}

impl DisplayUnlockConfig {
    pub fn mark_confirmed(&mut self, hz: u32) {
        if !self.confirmed_rates.contains(&hz) {
            self.confirmed_rates.push(hz);
        }
        self.rejected_rates.retain(|r| *r != hz);
    }

    pub fn mark_rejected(&mut self, hz: u32) {
        if !self.rejected_rates.contains(&hz) {
            self.rejected_rates.push(hz);
        }
        self.confirmed_rates.retain(|r| *r != hz);
        // A rejected rate may never stay flashed — the pin dies with the
        // verdict regardless of what boot_rate() would have said.
        if self.boot_hz == hz {
            self.boot_hz = 0;
        }
    }

    pub fn is_confirmed(&self, hz: u32) -> bool {
        self.confirmed_rates.contains(&hz)
    }

    pub fn is_rejected(&self, hz: u32) -> bool {
        self.rejected_rates.contains(&hz)
    }

    /// The rate the tray may re-assert at logon — Some(60) only when the
    /// whole chain still attests the approved installation: the pin names
    /// 60, the installed override is the factory family, the user visibly
    /// confirmed 60 on this unit, and no rejection ever revoked it.
    pub fn boot_rate(&self) -> Option<u32> {
        (self.boot_hz == 60
            && self.installed_family == "factory"
            && self.is_confirmed(60)
            && !self.is_rejected(60))
        .then_some(60)
    }

    /// Forget the installation entirely: pin, family and every verdict.
    /// Used when the override is removed — nothing about the install
    /// should keep steering the product once it no longer exists.
    pub fn clear_installation(&mut self) {
        self.boot_hz = 0;
        self.installed_family.clear();
        self.confirmed_rates.clear();
        self.rejected_rates.clear();
    }

    /// Record an installation round for a family: resets outcome memory
    /// and the boot pin when the family actually changes, since prior
    /// verdicts — and any pin — belonged to different geometry.
    pub fn note_installation(&mut self, family: &str) {
        if self.installed_family != family {
            self.installed_family = family.to_owned();
            self.confirmed_rates.clear();
            self.rejected_rates.clear();
            self.boot_hz = 0;
        }
    }

    /// Confirm a completed factory 60 Hz trial: records the factory
    /// installation and the 60 Hz confirmation, and — only when the user
    /// opted in — the startup pin. `at_startup == false` keeps the trial
    /// session-only (boot_hz = 0).
    pub fn confirm_factory_trial(&mut self, at_startup: bool) {
        self.note_installation("factory");
        self.mark_confirmed(60);
        self.boot_hz = if at_startup { 60 } else { 0 };
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct OnboardingConfig {
    pub status: OnboardingStatus,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub schema_version: u32,
    pub autostart: bool,
    pub show_widget: bool,
    /// Optional override for users who explicitly want the widget above other
    /// windows. The default is false because the widget is a small desktop
    /// utility, not a modal overlay.
    pub widget_always_on_top: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub widget_x: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub widget_y: Option<f32>,
    /// Agent mode: the system must not sleep — neither on idle nor on lid
    /// close — so GUI and headless agents keep working with the display off.
    /// Persisted so the assertion is re-applied at every application start.
    pub agent_mode: bool,
    /// Keep screen on: the display never powers down on idle. Independent of
    /// agent mode; combined on top of it when both are enabled.
    pub keep_screen_on: bool,
    /// Legacy combined power-button action (rounds 4-6). Deserialized only
    /// for the schema-2 migration that copies it into the per-branch fields;
    /// never serialized again. Remove once the round-7 release line is the
    /// oldest supported upgrade source.
    #[serde(skip_serializing)]
    pub power_button_action: PowerButtonAction,
    /// Power-button action when on AC power. `SystemDefault` means this
    /// branch is not managed and whatever the system/user set survives.
    pub power_button_action_ac: PowerButtonAction,
    /// Power-button action when on battery; independent since round 7 — the
    /// Windows-native granularity the product previously lacked (spec
    /// skeptic finding: Windows manages AC/DC separately, power-mode did not).
    pub power_button_action_dc: PowerButtonAction,
    /// Native lid-close action on AC power. Valid values exclude display-off:
    /// powercfg rejects LIDACTION index 4 as malformed (measured round 7).
    pub lid_action_ac: crate::lid::NativeLidAction,
    /// Native lid-close action on DC power.
    pub lid_action_dc: crate::lid::NativeLidAction,
    /// App-side custom lid-close behavior. Any non-default value forces the
    /// native setting to do-nothing (backup/restore pattern) so actions never
    /// stack — see `lid.rs` for the resolver.
    pub lid_custom_action: crate::lid::LidCustomAction,
    /// Target mode slug for the `SwitchMode` custom lid action.
    pub lid_custom_mode: String,
    /// Shell command for the `RunCommand` custom lid action. Runs through
    /// the same console-less `cmd /C` path as mode hooks.
    pub lid_custom_command: String,
    pub modes: ModePreferences,
    /// Hardware control (round-9): RAPL per-mode power limits with the
    /// master enable default-off. Applied atomically with mode switches
    /// through the privileged hardware service when enabled.
    pub hardware: HardwareConfig,
    pub windows: WindowsConfig,
    pub hooks: Hooks,
    /// UI language: auto / ru / en. Auto resolves against the OS display
    /// language at runtime.
    pub language: Language,
    /// Widget/panel background opacity in the range 0.3-1.0. Values outside
    /// the range are clamped at use sites rather than rejected so a hand-edited
    /// config never breaks startup.
    pub widget_opacity: f32,
    /// Which live-data items the panel and widget render (round-7 feature).
    pub display: DisplayItems,
    /// Sleep guardian escalation threshold on AC, minutes after suspend.
    /// Zero means never escalate on AC. The default is zero because an
    /// AC-connected sleeping machine is not consuming the battery the guardian
    /// exists to protect.
    pub hibernate_after_sleep_minutes_ac: u32,
    /// Sleep guardian escalation threshold on battery, minutes after suspend.
    /// Zero disables battery escalation. The round-8 product default is 120:
    /// long enough not to fight normal use, short enough to bound severe S3
    /// drain instead of letting an overnight sleep empty the battery.
    pub hibernate_after_sleep_minutes_dc: u32,
    /// Global hotkey configuration (round 10). Additive schema-6 section;
    /// the master switch defaults on but every binding defaults empty, so
    /// an upgraded install captures zero keys until the user binds them.
    pub hotkeys: HotkeysConfig,
    /// Per-application power automation (round 10, phase 5). Additive
    /// schema-7 section; the master switch defaults OFF — automation
    /// changing power modes without an explicit opt-in would violate the
    /// whitelist principle the feature is built on.
    pub automation: AutomationConfig,
    /// First-run wizard lifecycle (round 11). Additive schema-8 section.
    /// Missing data means NotStarted, but the one-shot launch decision also
    /// requires `fresh_install`, so upgraded installations without this field
    /// never see the wizard merely because their old config predates it.
    pub onboarding: OnboardingConfig,
    /// Refresh-rate unlock trial memory (round 16). Additive schema-9
    /// section; empty vecs are the missing-data default, meaning no rate
    /// has been confirmed or rejected yet.
    pub display_unlock: DisplayUnlockConfig,
}

/// Current config schema version. Version 2 introduced per-branch power
/// button/lid actions, custom lid actions and the unified lid backup;
/// the load-time migration copies round 4-6 values forward. Version 3 adds
/// the round-8 sleep guardian thresholds; because both are additive fields
/// with product defaults, no data migration beyond the version marker is
/// required. Version 4 adds the sleep-remediation backup slots; they are
/// additive optional values, so loading a round-8 schema-3 file needs no data
/// migration beyond the marker. Version 5 adds the round-9 hardware-control
/// section; it is additive with product defaults (`rapl_control_enabled`
/// defaults false), so loading a schema-4 file needs no data migration
/// beyond the marker. Version 6 adds the round-10 hotkeys section; it is
/// additive with zero-capture defaults, so loading a schema-5 file needs
/// no data migration beyond the marker. Version 7 adds the round-10
/// per-app automation section; it is additive with a disabled-empty
/// default, so loading a schema-6 file needs no data migration beyond
/// the marker. Version 8 adds the round-11 onboarding lifecycle; it is
/// additive with `not_started` as the missing-data default and requires no
/// migration beyond the marker.
/// Version 9 adds the round-16 display-unlock trial memory; it is additive
/// with empty-vec defaults, so loading a schema-8 file needs no data
/// migration beyond the marker.
pub const SCHEMA_VERSION: u32 = 9;

impl Default for Config {
    fn default() -> Self {
        Self {
            schema_version: SCHEMA_VERSION,
            autostart: true,
            show_widget: false,
            widget_always_on_top: false,
            widget_x: None,
            widget_y: None,
            agent_mode: false,
            keep_screen_on: false,
            power_button_action: PowerButtonAction::SystemDefault,
            power_button_action_ac: PowerButtonAction::SystemDefault,
            power_button_action_dc: PowerButtonAction::SystemDefault,
            lid_action_ac: crate::lid::NativeLidAction::SystemDefault,
            lid_action_dc: crate::lid::NativeLidAction::SystemDefault,
            lid_custom_action: crate::lid::LidCustomAction::SystemDefault,
            lid_custom_mode: "normal".to_owned(),
            lid_custom_command: String::new(),
            modes: ModePreferences::default(),
            hardware: HardwareConfig::default(),
            windows: WindowsConfig::default(),
            hooks: Hooks::default(),
            language: Language::Auto,
            widget_opacity: 0.93,
            display: DisplayItems::default(),
            hibernate_after_sleep_minutes_ac: 0,
            hibernate_after_sleep_minutes_dc: 120,
            hotkeys: HotkeysConfig::default(),
            automation: AutomationConfig::default(),
            onboarding: OnboardingConfig::default(),
            display_unlock: DisplayUnlockConfig::default(),
        }
    }
}

impl Config {
    /// Schema-2 migration, applied once at load when the file predates
    /// round 7. Two data moves:
    ///
    /// * the combined legacy power-button action becomes both branches —
    ///   rounds 4-6 wrote both branches identically, so this is exact;
    /// * `agent_lid_backup` entries merge into the unified `lid_backup`
    ///   without overwriting (agent mode's lid half moved into the lid
    ///   resolver; the backups describe the same pre-management originals).
    pub fn migrate_schema(&mut self, file_version: u32) {
        if file_version >= 2 {
            return;
        }
        if self.power_button_action != PowerButtonAction::SystemDefault
            && self.power_button_action_ac == PowerButtonAction::SystemDefault
            && self.power_button_action_dc == PowerButtonAction::SystemDefault
        {
            self.power_button_action_ac = self.power_button_action;
            self.power_button_action_dc = self.power_button_action;
        }
        let legacy_lid = std::mem::take(&mut self.windows.agent_lid_backup);
        for (scheme, values) in legacy_lid {
            self.windows.lid_backup.entry(scheme).or_insert(values);
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct WindowsConfig {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub eco_scheme: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub normal_scheme: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_scheme: Option<String>,
    /// Original LIDACTION (lid close action) AC/DC values captured per scheme
    /// GUID before agent mode rewrote them to "do nothing". The map is keyed
    /// by scheme GUID rather than mode so a foreign active scheme covered by
    /// agent mode is restored just like the three PowerMode schemes. Entries
    /// are never overwritten once captured: they describe the state before
    /// agent mode first engaged, and re-capturing after our own writes would
    /// mistake our zeros for user data. The map is empty when agent mode has
    /// never run or after a completed restore, so a non-empty map with
    /// `agent_mode = false` means an interrupted restore that startup
    /// convergence re-completes.
    #[serde(skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub agent_lid_backup: std::collections::BTreeMap<String, [u32; 2]>,
    /// Original LIDACTION AC/DC values captured per scheme before the unified
    /// lid resolver first managed the setting (round 7). Covers all three
    /// writers — agent mode's never-sleep zeros, custom lid actions and the
    /// native per-branch configuration — because they share the single
    /// underlying setting. Round 4-6 `agent_lid_backup` entries migrate here
    /// at load. Same never-overwrite and startup-convergence invariants as
    /// the other backup maps.
    #[serde(skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub lid_backup: std::collections::BTreeMap<String, [u32; 2]>,
    /// Original PBUTTONACTION (power button action) AC/DC values captured per
    /// PowerMode scheme before the product first managed that setting. The same
    /// never-overwrite and startup-convergence invariants as `agent_lid_backup`
    /// apply. Empty means either the feature has never run or a restore has
    /// completed successfully.
    #[serde(skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub power_button_backup: std::collections::BTreeMap<String, [u32; 2]>,
    /// Original STANDBYIDLE (sleep-after idle timeout) AC/DC values captured
    /// per scheme before agent mode rewrote them to zero (never sleep). Same
    /// backup/restore and startup-convergence invariants as
    /// `agent_lid_backup`: merged before writes, never overwritten, cleared
    /// only after a completed restore. Validation defect D2: without this,
    /// agent mode's "never sleep" promise was contradicted by the 1800/900 s
    /// idle sleep timeouts still visible in the schemes.
    #[serde(skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub agent_sleep_backup: std::collections::BTreeMap<String, [u32; 2]>,
    /// Original RTCWAKE (allow wake timers) AC/DC values captured per scheme
    /// before the sleep guardian first managed the setting. Entries are merged
    /// before any write, never overwritten, and cleared only after a complete
    /// restore — the same crash/interruption invariant as the other power
    /// backups. A non-empty map with both guardian thresholds at zero means an
    /// interrupted restore that startup convergence completes.
    #[serde(skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub rtcwake_backup: std::collections::BTreeMap<String, [u32; 2]>,
    /// Original hibernation enabled state captured before the user-consented
    /// remediation changed it. `None` means no backup exists. The backup is
    /// written before elevation starts and cleared only after successful
    /// rollback, so a crash cannot erase rollback knowledge.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub remediation_hibernate_original_enabled: Option<bool>,
    /// Original Fast Startup (`HiberbootEnabled`) state before power-mode's
    /// consented write. Same backup/rollback lifecycle as hibernation.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub remediation_fast_startup_original_enabled: Option<bool>,
    /// Whether the backup describes a PlatformAoAcOverride value that existed.
    /// Both this and the value being `None` means no backup. `Some(false)` plus
    /// no value is a real backup whose original state was registry absence.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub remediation_aoac_original_present: Option<bool>,
    /// Original PlatformAoAcOverride DWORD when it existed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub remediation_aoac_original_value: Option<u32>,
    /// Version marker of the power-scheme template content written by backend
    /// initialization. When the product improves the Eco/Max templates (for
    /// example the round-6 PCIe ASPM correction in Max), this version is
    /// bumped and existing installations re-apply the template once. Absent
    /// (or lower) means the scheme content predates the current template.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scheme_content_version: Option<u32>,
    /// Optional explicit path to ThrottleStop.exe. When absent the companion
    /// scans the per-user winget package directory. This is only a detection
    /// override; power-mode never downloads or bundles ThrottleStop.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub throttlestop_path: Option<String>,
}

impl WindowsConfig {
    /// Outer `Some` means a PlatformAoAcOverride backup exists; the inner
    /// value is the exact original registry state (`None` = value absent).
    /// Invalid partial combinations degrade to no backup rather than risking
    /// a wrong rollback write.
    pub fn remediation_aoac_backup(&self) -> Option<Option<u32>> {
        match (self.remediation_aoac_original_present, self.remediation_aoac_original_value) {
            (Some(false), None) => Some(None),
            (Some(true), Some(value)) => Some(Some(value)),
            _ => None,
        }
    }

    pub fn set_remediation_aoac_backup(&mut self, original: Option<u32>) {
        self.remediation_aoac_original_present = Some(original.is_some());
        self.remediation_aoac_original_value = original;
    }

    pub fn clear_remediation_aoac_backup(&mut self) {
        self.remediation_aoac_original_present = None;
        self.remediation_aoac_original_value = None;
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Hooks {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub on_eco: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub on_normal: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub on_max: String,
}

/// Global hotkey configuration (round 10). Every action is a free-form spec
/// string ("ctrl+alt+1"); empty means unbound. Validation happens at the
/// use site through `hotkeys::parse_binding`: a hand-edited invalid spec
/// disables exactly that one binding with a visible explanation rather
/// than being silently interpreted. The master `enabled` switch defaults
/// true but every binding defaults empty, so out of the box literally no
/// key is captured — binding a key is always a deliberate user decision
/// (global hotkeys are system-wide by nature and must never surprise).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct HotkeysConfig {
    pub enabled: bool,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub cycle_modes: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub mode_eco: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub mode_normal: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub mode_max: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub display_off: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub fan_override: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub open_panel: String,
}

impl Default for HotkeysConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            cycle_modes: String::new(),
            mode_eco: String::new(),
            mode_normal: String::new(),
            mode_max: String::new(),
            display_off: String::new(),
            fan_override: String::new(),
            open_panel: String::new(),
        }
    }
}

impl HotkeysConfig {
    /// Configured spec string of one action, keyed by the stable slug.
    pub fn binding_for(&self, action: crate::hotkeys::HotkeyAction) -> &str {
        use crate::hotkeys::HotkeyAction as H;
        match action {
            H::CycleModes => &self.cycle_modes,
            H::ModeEco => &self.mode_eco,
            H::ModeNormal => &self.mode_normal,
            H::ModeMax => &self.mode_max,
            H::DisplayOff => &self.display_off,
            H::FanOverride => &self.fan_override,
            H::OpenPanel => &self.open_panel,
        }
    }

    /// Mutable access for settings writes.
    pub fn binding_mut(&mut self, action: crate::hotkeys::HotkeyAction) -> &mut String {
        use crate::hotkeys::HotkeyAction as H;
        match action {
            H::CycleModes => &mut self.cycle_modes,
            H::ModeEco => &mut self.mode_eco,
            H::ModeNormal => &mut self.mode_normal,
            H::ModeMax => &mut self.mode_max,
            H::DisplayOff => &mut self.display_off,
            H::FanOverride => &mut self.fan_override,
            H::OpenPanel => &mut self.open_panel,
        }
    }

    /// Per-action parse states in fixed UI order. This is the single input
    /// both the registration builder and the settings conflict display
    /// consume, so the two can never disagree.
    pub fn parse_states(
        &self,
    ) -> Vec<(crate::hotkeys::HotkeyAction, crate::hotkeys::BindingState)> {
        crate::hotkeys::HotkeyAction::ALL
            .iter()
            .map(|action| {
                (
                    *action,
                    crate::hotkeys::parse_binding(self.binding_for(*action)),
                )
            })
            .collect()
    }

    /// The effective registration set: empty when the master switch is off,
    /// otherwise valid non-conflicting bindings only. The second return
    /// element lists actions dropped as internal duplicates (first wins).
    pub fn effective_bindings(
        &self,
    ) -> (Vec<crate::hotkeys::Binding>, Vec<crate::hotkeys::HotkeyAction>) {
        if !self.enabled {
            return (Vec::new(), Vec::new());
        }
        crate::hotkeys::build_registration_set(&self.parse_states())
    }
}

/// One raw automation rule as stored in TOML (round 10, phase 5). `mode`
/// is a slug string rather than a typed enum so a hand-edited typo cannot
/// fail the whole config parse — validation happens at the use site and
/// drops exactly the broken rule with an explanation, same discipline as
/// the hotkey specs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AutomationRuleConfig {
    pub process: String,
    pub mode: String,
}

/// Per-application automation configuration. `enabled` defaults FALSE:
/// automation silently changing power modes on a machine where the user
/// never opted in would violate the whitelist principle the feature is
/// built on — even though it can only ever act through the user's own
/// explicit rules.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AutomationConfig {
    pub enabled: bool,
    pub rules: Vec<AutomationRuleConfig>,
}

impl Default for AutomationConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            rules: Vec::new(),
        }
    }
}

impl AutomationConfig {
    /// The validated, normalized rule set the automaton consumes. Invalid
    /// entries (empty/path-bearing process names, unknown mode slugs) are
    /// dropped — never silently reinterpreted — and reported in the second
    /// return element as human-readable lines so the settings UI can show
    /// exactly which rule was rejected and why. Duplicate process names
    /// collapse first-wins, the same deterministic policy hotkeys use.
    pub fn effective_rules(&self) -> (Vec<crate::appautomate::AutomationRule>, Vec<String>) {
        let mut rules = Vec::new();
        let mut rejected = Vec::new();
        let mut seen: Vec<String> = Vec::new();
        for raw in &self.rules {
            let process = match crate::appautomate::validate_process_name(&raw.process) {
                Ok(process) => process,
                Err(reason) => {
                    rejected.push(format!("'{}': {reason}", raw.process));
                    continue;
                }
            };
            let mode = match crate::mode::Mode::from_slug(&raw.mode) {
                Some(mode) => mode,
                None => {
                    rejected.push(format!(
                        "'{}': unknown mode '{}' (use eco, normal or max)",
                        raw.process, raw.mode
                    ));
                    continue;
                }
            };
            if seen.contains(&process) {
                rejected.push(format!(
                    "'{}': duplicate rule — the first entry wins",
                    raw.process
                ));
                continue;
            }
            seen.push(process.clone());
            rules.push(crate::appautomate::AutomationRule { process, mode });
        }
        (rules, rejected)
    }
}

pub struct ConfigStore {
    pub config: Config,
    path: PathBuf,
    load_warning: Option<String>,
    /// True when no configuration file existed at load time — the definition
    /// of a first run. The first-run wizard keys off exactly this flag: an
    /// upgraded installation's migrated configuration means the machine is
    /// not a first run and the wizard stays silent, while a brand-new install
    /// (or a deliberate config deletion) gets the onboarding exactly once.
    fresh_install: bool,
}

impl ConfigStore {
    pub fn load() -> Self {
        // Round-11 rebrand migration runs before the first read: an upgraded
        // user's legacy configuration must be in place to be seen at all.
        // The outcome is logged by the caller (logging itself writes into
        // the config directory, so it cannot run earlier).
        let migration = crate::migrate::migrate_legacy_config_dir();
        let path = default_config_path();
        // The legacy fallback is part of the migration contract, not a second
        // configuration source in normal operation: it is consulted only when
        // the move could not deliver config.toml (typically an IO failure).
        // A debug-override development instance must never read production's
        // legacy directory, so it receives no fallback candidate at all.
        #[cfg(debug_assertions)]
        let legacy_path = if config_dir_override().is_some() {
            None
        } else {
            Some(legacy_config_dir().join(CONFIG_FILE))
        };
        #[cfg(not(debug_assertions))]
        let legacy_path = Some(legacy_config_dir().join(CONFIG_FILE));
        Self::load_impl(path, legacy_path, migration)
    }

    /// Load the configuration after the rebrand migration has had its chance.
    /// `legacy_path` is the exact pre-rebrand config candidate when fallback
    /// reading is permitted for this instance. Splitting the filesystem
    /// dependency at this boundary is what lets the migration-correctness
    /// tests prove the first-run and fallback contracts on temporary trees
    /// without touching the machine's real `%APPDATA%`.
    fn load_impl(
        path: PathBuf,
        legacy_path: Option<PathBuf>,
        migration: crate::migrate::Migration,
    ) -> Self {
        let target_existed = path.is_file();
        let legacy_exists = legacy_path.as_ref().is_some_and(|legacy| legacy.is_file());
        let read_path = if target_existed {
            path.clone()
        } else if let Some(legacy) = legacy_path.as_ref().filter(|_| legacy_exists) {
            legacy.clone()
        } else {
            path.clone()
        };
        // First-run detection is about the machine's installation state, not
        // merely the existence of the new file: a pre-rebrand config — even a
        // corrupt or unreadable one — proves that this is an upgrade and the
        // onboarding wizard must stay silent.
        let fresh_install = !(target_existed || legacy_exists);
        let mut warning = None;
        if !target_existed && legacy_exists {
            crate::logging::log_line(&format!(
                "rebrand migration: reading legacy config fallback {}",
                read_path.display()
            ));
        }
        let config = match fs::read_to_string(&read_path) {
            Ok(text) => match toml::from_str::<Config>(&text) {
                Ok(mut config) => {
                    let file_version = config.schema_version;
                    config.migrate_schema(file_version);
                    config.schema_version = SCHEMA_VERSION;
                    config
                }
                Err(err) => {
                    let backup = read_path.with_extension("toml.bad");
                    let _ = fs::rename(&read_path, &backup);
                    warning = Some(format!(
                        "invalid TOML in {} ({err}); backed up to {} and started with defaults",
                        read_path.display(),
                        backup.display()
                    ));
                    Config::default()
                }
            },
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Config::default(),
            Err(err) => {
                warning = Some(format!(
                    "could not read {} ({err}); using in-memory defaults",
                    read_path.display()
                ));
                Config::default()
            }
        };

        if !matches!(migration, crate::migrate::Migration::NotNeeded) {
            crate::logging::log_line(&format!("rebrand migration: {migration}"));
        }
        let store = Self {
            config,
            path,
            load_warning: warning,
            fresh_install,
        };
        // Create a complete, commented-by-example file on first run. This makes
        // the zero-configuration promise concrete without forcing users to learn TOML.
        // When the legacy fallback was read, this same write completes the
        // config-file migration at the target path without overwriting anything:
        // the write only happens because no target config exists by definition.
        if !store.path.exists() {
            if let Err(err) = store.save() {
                crate::logging::log_line(&format!("initial config save failed: {err}"));
            }
        }
        store
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Whether this load is the machine's first run of the product: no
    /// configuration file existed (post-migration) when the store was read.
    pub fn is_fresh_install(&self) -> bool {
        self.fresh_install
    }

    pub fn load_warning(&self) -> Option<&str> {
        self.load_warning.as_deref()
    }

    pub fn save(&self) -> Result<(), String> {
        let parent = self
            .path
            .parent()
            .ok_or_else(|| format!("config path {} has no parent", self.path.display()))?;
        fs::create_dir_all(parent).map_err(|err| format!("create {}: {err}", parent.display()))?;

        let mut text = toml::to_string_pretty(&self.config)
            .map_err(|err| format!("serialize config: {err}"))?;
        if !text.contains("MiniBook Toolkit configuration") {
            text = format!(
                "# MiniBook Toolkit configuration\n\
                 # Hooks are optional shell commands run after entering a mode.\n\
                 # Example: on_max = \"C\\\\Tools\\\\cooling-profile.cmd high\"\n\n{text}"
            );
        }

        let tmp = self.path.with_extension("toml.tmp");
        write_synced(&tmp, &text)?;
        // Rust's Windows rename uses MoveFileExW with replacement enabled and
        // Unix rename is naturally atomic when source and target share a
        // directory. Do not delete the target first: that would create a
        // crash window in which the entire rollback backup/config is absent.
        fs::rename(&tmp, &self.path)
            .map_err(|err| format!("move {} to {}: {err}", tmp.display(), self.path.display()))
    }
}

/// Debug-only validation escape hatch: when an absolute override path is
/// set, the instance is a development/test instance by definition and must
/// never touch the production installation's directories — in particular
/// the legacy-config migration is disabled entirely. The pre-rebrand
/// `POWER_MODE_CONFIG_DIR` spelling stays accepted so round ≤10 validation
/// harnesses keep working against debug builds.
/// Debug-only validation safe mode. When enabled, startup must not perform
/// machine-global power/autostart writes; the backend selection honors the
/// same flag. This exists so documentation screenshots and UI validation can
/// run beside a production installation without touching it. Round 20 lifted
/// the debug-only gate deliberately: the variable is explicit opt-in
/// isolation, and validating release binaries is exactly what the
/// production-shaped flow requires. The round-20 incident proved the cost of
/// the gate — a release dev instance launched without isolation rewrote the
/// production Run key to its own path.
pub fn validation_safe_mode() -> bool {
    std::env::var_os("MINIBOOK_TOOLKIT_VALIDATION_SAFE_MODE").is_some_and(|value| value == "1")
}

pub(crate) fn config_dir_override() -> Option<PathBuf> {
    for var in ["MINIBOOK_TOOLKIT_CONFIG_DIR", "POWER_MODE_CONFIG_DIR"] {
        if let Some(value) = std::env::var_os(var) {
            let path = PathBuf::from(value);
            if path.is_absolute() {
                return Some(path);
            }
        }
    }
    None
}

pub fn default_config_dir() -> PathBuf {
    // Validation isolation escape hatch — honored in every build flavor
    // since round 20 (see validation_safe_mode for the reasoning). Without
    // it a validating release instance would share the production config,
    // trial verdicts and all, with the installed instance.
    if let Some(path) = config_dir_override() {
        return path;
    }
    dirs::config_dir()
        .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")))
        .join(APP_DIR)
}

/// Where the pre-rebrand product kept its configuration. Migration reads
/// (and moves) this directory exactly once per machine; see `migrate.rs`.
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn legacy_config_dir() -> PathBuf {
    dirs::config_dir()
        .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")))
        .join(LEGACY_APP_DIR)
}

pub fn default_config_path() -> PathBuf {
    default_config_dir().join(CONFIG_FILE)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn automation_defaults_disabled_and_empty() {
        let cfg = Config::default();
        assert!(!cfg.automation.enabled, "automation is opt-in by principle");
        assert!(cfg.automation.rules.is_empty());
    }

    #[test]
    fn automation_effective_rules_drop_invalid_with_explanations() {
        let config = AutomationConfig {
            enabled: true,
            rules: vec![
                AutomationRuleConfig {
                    process: "game.exe".to_owned(),
                    mode: "max".to_owned(),
                },
                AutomationRuleConfig {
                    process: String::new(),
                    mode: "eco".to_owned(),
                },
                AutomationRuleConfig {
                    process: r"C:\games\game.exe".to_owned(),
                    mode: "max".to_owned(),
                },
                AutomationRuleConfig {
                    process: "browser.exe".to_owned(),
                    mode: "ludicrous".to_owned(),
                },
                AutomationRuleConfig {
                    process: "GAME.EXE".to_owned(),
                    mode: "eco".to_owned(),
                },
            ],
        };
        let (rules, rejected) = config.effective_rules();
        assert_eq!(rules.len(), 1, "only the fully valid rule survives");
        assert_eq!(rules[0].process, "game.exe");
        assert_eq!(rules[0].mode, Mode::Max);
        assert_eq!(rejected.len(), 4, "every invalid rule is explained");
        assert!(rejected.iter().any(|line| line.contains("duplicate")));
        assert!(rejected.iter().any(|line| line.contains("unknown mode")));
    }

    #[test]
    fn automation_mode_slugs_roundtrip() {
        for mode in Mode::ALL {
            assert_eq!(Mode::from_slug(mode.slug()), Some(mode));
        }
        assert_eq!(Mode::from_slug(" MAX "), Some(Mode::Max));
        assert_eq!(Mode::from_slug(""), None);
        assert_eq!(Mode::from_slug("turbo"), None);
    }

    #[test]
    fn automation_rules_serialize_as_toml_array() {
        let mut cfg = Config::default();
        cfg.automation.enabled = true;
        cfg.automation.rules.push(AutomationRuleConfig {
            process: "game.exe".to_owned(),
            mode: "max".to_owned(),
        });
        let text = toml::to_string_pretty(&cfg).unwrap();
        assert!(text.contains("[automation]"), "section exists: {text}");
        let parsed: Config = toml::from_str(&text).unwrap();
        assert_eq!(parsed.automation, cfg.automation);
    }

    #[test]
    fn defaults_are_zero_config_and_autostart_enabled() {
        let cfg = Config::default();
        assert!(cfg.autostart);
        assert!(!cfg.show_widget);
        assert!(!cfg.widget_always_on_top);
        assert_eq!(cfg.schema_version, SCHEMA_VERSION);
    }

    #[test]
    fn save_replaces_an_existing_config_without_a_missing_file_window() {
        let unique = format!(
            "power-mode-config-save-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        let dir = std::env::temp_dir().join(unique);
        let path = dir.join("config.toml");
        let mut store = ConfigStore {
            config: Config::default(),
            path: path.clone(),
            load_warning: None,
            fresh_install: false,
        };
        store.save().unwrap();
        assert!(path.is_file());
        store.config.hibernate_after_sleep_minutes_dc = 45;
        store.save().unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        let parsed: Config = toml::from_str(&text).unwrap();
        assert_eq!(parsed.hibernate_after_sleep_minutes_dc, 45);
        assert!(!dir.join("config.toml.tmp").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn partial_toml_uses_defaults() {
        let cfg: Config = toml::from_str("show_widget = true\n").unwrap();
        assert!(cfg.show_widget);
        assert!(cfg.autostart);
        assert!(!cfg.widget_always_on_top);
        assert!(cfg.windows.eco_scheme.is_none());
    }

    fn migration_test_tree(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "minibook-toolkit-config-migration-test-{}-{}-{}",
            name,
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write_file(path: &Path, text: &str) {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        std::fs::write(path, text).unwrap();
    }

    const UPGRADE_CONFIG: &str = r#"schema_version = 7
hibernate_after_sleep_minutes_dc = 45

[windows.lid_backup]
"guid-eco" = [1, 0]
"#;

    #[test]
    fn migrated_tree_config_is_upgrade_not_first_run_and_preserves_backups() {
        let root = migration_test_tree("migrated");
        let legacy = root.join("power-mode");
        let target = root.join("minibook-toolkit");
        write_file(&legacy.join("config.toml"), UPGRADE_CONFIG);
        write_file(&legacy.join("sleep-journal.jsonl"), "{\"type\":\"sleep\"}\n");
        write_file(&legacy.join("power-mode.log"), "legacy log\n");

        let outcome = crate::migrate::migrate_tree(&legacy, &target, &[("power-mode.log", "minibook-toolkit.log")]);
        assert_eq!(outcome, crate::migrate::Migration::MovedWhole);
        let store = ConfigStore::load_impl(
            target.join("config.toml"),
            Some(legacy.join("config.toml")),
            outcome,
        );
        assert!(
            !store.is_fresh_install(),
            "a migrated power-mode installation must never see first-run onboarding"
        );
        assert_eq!(store.config.hibernate_after_sleep_minutes_dc, 45);
        assert_eq!(
            store.config.windows.lid_backup.get("guid-eco"),
            Some(&[1, 0]),
            "crash-recovery backups embedded in the config survive the move byte-semantically"
        );
        assert_eq!(
            std::fs::read_to_string(target.join("sleep-journal.jsonl")).unwrap(),
            "{\"type\":\"sleep\"}\n"
        );
        assert!(target.join("minibook-toolkit.log").exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn legacy_fallback_reads_config_when_move_failed_and_completes_target_file() {
        let root = migration_test_tree("fallback");
        let legacy = root.join("power-mode");
        let target = root.join("minibook-toolkit");
        write_file(&legacy.join("config.toml"), UPGRADE_CONFIG);

        let store = ConfigStore::load_impl(
            target.join("config.toml"),
            Some(legacy.join("config.toml")),
            crate::migrate::Migration::Failed("simulated IO failure".to_owned()),
        );
        assert!(
            !store.is_fresh_install(),
            "fallback detection is still an upgrade, never a first run"
        );
        assert_eq!(store.config.hibernate_after_sleep_minutes_dc, 45);
        assert!(
            target.join("config.toml").is_file(),
            "the first save lands the fallback-read configuration at the new identity"
        );
        assert!(
            legacy.join("config.toml").is_file(),
            "fallback never destroys the source it had to read"
        );
        let saved = std::fs::read_to_string(target.join("config.toml")).unwrap();
        let parsed: Config = toml::from_str(&saved).unwrap();
        assert_eq!(parsed.windows.lid_backup.get("guid-eco"), Some(&[1, 0]));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn genuinely_missing_config_is_the_only_first_run() {
        let root = migration_test_tree("fresh");
        let target = root.join("minibook-toolkit");
        let store = ConfigStore::load_impl(
            target.join("config.toml"),
            Some(root.join("power-mode").join("config.toml")),
            crate::migrate::Migration::NotNeeded,
        );
        assert!(store.is_fresh_install());
        assert!(target.join("config.toml").is_file());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn hardware_control_is_default_off_with_measured_starting_points() {
        let cfg = Config::default();
        assert!(!cfg.hardware.rapl_control_enabled);
        // Defaults derive from the phase-1 live measurement; provenance is
        // documented on the struct, values here pin them against drift.
        assert_eq!(cfg.hardware.rapl_normal.pl1_mw, 20_000);
        assert_eq!(cfg.hardware.rapl_normal.pl2_mw, 40_000);
        assert_eq!(cfg.hardware.rapl_eco.pl1_mw, 8_000);
        assert_eq!(cfg.hardware.rapl_max.pl2_mw, 45_000);
        for mode in [Mode::Eco, Mode::Normal, Mode::Max] {
            assert!(cfg.hardware.profile_for(mode).validate().is_ok());
        }
    }

    #[test]
    fn schema4_file_without_hardware_section_loads_with_feature_disabled() {
        // The additive schema-5 section must not break existing installs and
        // must never silently enable hardware writes on upgrade.
        let cfg: Config = toml::from_str("schema_version = 4
show_widget = true
").unwrap();
        assert!(!cfg.hardware.rapl_control_enabled);
        assert_eq!(cfg.hardware.rapl_normal.pl1_mw, 20_000);
    }

    #[test]
    fn partial_hardware_section_fills_missing_profiles_with_defaults() {
        let text = "schema_version = 5
[hardware]
rapl_control_enabled = true
[hardware.rapl_eco]
pl1_mw = 6000
pl2_mw = 12000
pl1_tau_ms = 28000
pl2_tau_ms = 10
";
        let cfg: Config = toml::from_str(text).unwrap();
        assert!(cfg.hardware.rapl_control_enabled);
        assert_eq!(cfg.hardware.rapl_eco.pl1_mw, 6_000);
        assert_eq!(cfg.hardware.rapl_normal.pl1_mw, 20_000);
    }

    #[test]
    fn invalid_profile_values_are_validation_errors_not_silent_clamps() {
        let mut cfg = Config::default();
        let profile = cfg.hardware.profile_mut(Mode::Eco);
        profile.pl1_mw = 500; // below the 1000 mW IPC floor
        assert!(cfg.hardware.profile_for(Mode::Eco).validate().is_err());
        let profile = cfg.hardware.profile_mut(Mode::Max);
        profile.pl1_mw = 50_000;
        profile.pl2_mw = 40_000; // inverted: PL1 must not exceed PL2
        assert!(cfg.hardware.profile_for(Mode::Max).validate().is_err());
    }

    #[test]
    fn hotkeys_default_enabled_but_capture_nothing() {
        let cfg = Config::default();
        assert!(cfg.hotkeys.enabled);
        let (bindings, dropped) = cfg.hotkeys.effective_bindings();
        assert!(bindings.is_empty(), "out of the box no key may be captured");
        assert!(dropped.is_empty());
    }

    #[test]
    fn schema5_file_without_hotkeys_loads_with_zero_capture() {
        // Additive schema-6 section: existing installs must not suddenly
        // capture keys after upgrading.
        let cfg: Config = toml::from_str("schema_version = 5\nshow_widget = true\n").unwrap();
        assert!(cfg.hotkeys.enabled);
        assert!(cfg.hotkeys.effective_bindings().0.is_empty());
    }

    #[test]
    fn hotkeys_roundtrip_through_toml_exactly() {
        let mut cfg = Config::default();
        cfg.hotkeys.cycle_modes = "ctrl+alt+m".to_owned();
        cfg.hotkeys.mode_max = "ctrl+alt+3".to_owned();
        let text = toml::to_string(&cfg).unwrap();
        let parsed: Config = toml::from_str(&text).unwrap();
        assert_eq!(parsed.hotkeys, cfg.hotkeys);
        let (bindings, dropped) = parsed.hotkeys.effective_bindings();
        assert_eq!(bindings.len(), 2);
        assert!(dropped.is_empty());
    }

    #[test]
    fn disabled_master_switch_yields_empty_registration() {
        let mut cfg = Config::default();
        cfg.hotkeys.enabled = false;
        cfg.hotkeys.mode_eco = "ctrl+alt+1".to_owned();
        assert!(cfg.hotkeys.effective_bindings().0.is_empty());
    }

    #[test]
    fn invalid_hand_edit_is_per_binding_not_fatal() {
        let mut cfg = Config::default();
        cfg.hotkeys.mode_eco = "ctrl+hyperx".to_owned();
        cfg.hotkeys.mode_max = "ctrl+alt+3".to_owned();
        let states = cfg.hotkeys.parse_states();
        let eco = states
            .iter()
            .find(|(action, _)| *action == crate::hotkeys::HotkeyAction::ModeEco)
            .unwrap();
        assert!(matches!(eco.1, crate::hotkeys::BindingState::Invalid(_)));
        // The valid sibling still registers — one bad line kills nothing else.
        let (bindings, _) = cfg.hotkeys.effective_bindings();
        assert_eq!(bindings.len(), 1);
        assert_eq!(bindings[0].action, crate::hotkeys::HotkeyAction::ModeMax);
    }

    #[test]
    fn hardware_config_roundtrips_exactly_through_toml() {
        let cfg = Config::default();
        let text = toml::to_string(&cfg).unwrap();
        let parsed: Config = toml::from_str(&text).unwrap();
        assert_eq!(parsed.hardware, cfg.hardware);
    }

    #[test]
    fn sleep_guardian_defaults_match_round8_product_policy() {
        let cfg = Config::default();
        assert_eq!(cfg.hibernate_after_sleep_minutes_ac, 0);
        assert_eq!(cfg.hibernate_after_sleep_minutes_dc, 120);
    }

    #[test]
    fn sleep_guardian_defaults_survive_schema2_upgrade_file() {
        // Additive round-8 fields must not become zero just because an
        // existing round-7 config does not mention them. In particular the
        // battery threshold is the product default 120 minutes, while zero is
        // reserved for an explicit user choice.
        let cfg: Config = toml::from_str("schema_version = 2\nshow_widget = true\n").unwrap();
        assert_eq!(cfg.hibernate_after_sleep_minutes_ac, 0);
        assert_eq!(cfg.hibernate_after_sleep_minutes_dc, 120);
    }

    #[test]
    fn power_toggles_default_off_and_backup_empty() {
        let cfg = Config::default();
        assert!(!cfg.agent_mode);
        assert!(!cfg.keep_screen_on);
        assert_eq!(cfg.power_button_action, PowerButtonAction::SystemDefault);
        assert!(cfg.windows.agent_lid_backup.is_empty());
        assert!(cfg.windows.power_button_backup.is_empty());
    }

    #[test]
    fn lid_backup_survives_toml_roundtrip() {
        // Round-7 shape: per-branch actions and the unified lid backup are
        // the serialized truth; the legacy combined action never serializes.
        let mut cfg = Config::default();
        cfg.agent_mode = true;
        cfg.windows
            .lid_backup
            .insert("05923c5a-bfc7-4f71-baf5-387e5a00c534".to_owned(), [1, 1]);
        cfg.windows
            .lid_backup
            .insert("dc9c4ba4-ddae-4f9c-b6e4-fd78293d3b15".to_owned(), [2, 0]);
        cfg.power_button_action_ac = PowerButtonAction::DisplayOff;
        cfg.power_button_action_dc = PowerButtonAction::Hibernate;
        cfg.windows
            .power_button_backup
            .insert("05923c5a-bfc7-4f71-baf5-387e5a00c534".to_owned(), [4, 1]);
        let text = toml::to_string_pretty(&cfg).unwrap();
        let parsed: Config = toml::from_str(&text).unwrap();
        assert!(parsed.agent_mode);
        assert!(!parsed.keep_screen_on);
        assert_eq!(
            parsed.power_button_action_ac,
            PowerButtonAction::DisplayOff
        );
        assert_eq!(
            parsed.power_button_action_dc,
            PowerButtonAction::Hibernate
        );
        assert_eq!(
            parsed.windows.power_button_backup["05923c5a-bfc7-4f71-baf5-387e5a00c534"],
            [4, 1]
        );
        assert_eq!(
            parsed.windows.lid_backup["05923c5a-bfc7-4f71-baf5-387e5a00c534"],
            [1, 1]
        );
        assert_eq!(
            parsed.windows.lid_backup["dc9c4ba4-ddae-4f9c-b6e4-fd78293d3b15"],
            [2, 0]
        );
    }

    #[test]
    fn schema1_combined_action_migrates_to_both_branches() {
        // Round 4-6 wrote both branches identically through the combined
        // field, so copying it forward is exact.
        let mut cfg: Config = toml::from_str(
            "schema_version = 1\npower_button_action = \"sleep\"\n",
        )
        .unwrap();
        assert_eq!(cfg.power_button_action, PowerButtonAction::Sleep);
        assert_eq!(cfg.power_button_action_ac, PowerButtonAction::SystemDefault);
        cfg.migrate_schema(1);
        assert_eq!(cfg.power_button_action_ac, PowerButtonAction::Sleep);
        assert_eq!(cfg.power_button_action_dc, PowerButtonAction::Sleep);
    }

    #[test]
    fn schema1_agent_lid_backup_migrates_without_overwrite() {
        let mut cfg: Config = toml::from_str(
            "schema_version = 1\n\
             [windows.agent_lid_backup]\n\
             aaaa = [1, 1]\n\
             bbbb = [2, 0]\n\
             [windows.lid_backup]\n\
             aaaa = [9, 9]\n",
        )
        .unwrap();
        cfg.migrate_schema(1);
        // Pre-existing unified entries win (never-overwrite invariant);
        // the rest of the legacy map moves across wholesale.
        assert_eq!(cfg.windows.lid_backup["aaaa"], [9, 9]);
        assert_eq!(cfg.windows.lid_backup["bbbb"], [2, 0]);
        assert!(cfg.windows.agent_lid_backup.is_empty());
    }

    #[test]
    fn schema2_files_skip_migration() {
        let mut cfg: Config = toml::from_str(
            "schema_version = 2\npower_button_action = \"sleep\"\n",
        )
        .unwrap();
        cfg.migrate_schema(2);
        // The legacy field is deliberately ignored at version 2: branches
        // are the truth and a stale legacy line must not resurrect.
        assert_eq!(cfg.power_button_action_ac, PowerButtonAction::SystemDefault);
        assert_eq!(cfg.power_button_action_dc, PowerButtonAction::SystemDefault);
    }

    #[test]
    fn legacy_power_button_action_never_serializes() {
        let mut cfg = Config::default();
        cfg.power_button_action = PowerButtonAction::Sleep;
        let text = toml::to_string_pretty(&cfg).unwrap();
        // Exact-key check: the per-branch keys end in _ac/_dc, so a bare
        // "power_button_action =" match means the legacy key leaked.
        assert!(!text.contains("power_button_action ="), "{text}");
        assert!(text.contains("power_button_action_ac = \"system_default\""), "{text}");
    }

    #[test]
    fn aoac_remediation_backup_distinguishes_absent_original_from_no_backup() {
        let mut windows = WindowsConfig::default();
        assert_eq!(windows.remediation_aoac_backup(), None);

        windows.set_remediation_aoac_backup(None);
        assert_eq!(windows.remediation_aoac_backup(), Some(None));
        windows.clear_remediation_aoac_backup();
        assert_eq!(windows.remediation_aoac_backup(), None);

        windows.set_remediation_aoac_backup(Some(7));
        assert_eq!(windows.remediation_aoac_backup(), Some(Some(7)));
    }

    #[test]
    fn remediation_backup_slots_survive_toml_roundtrip() {
        let mut cfg = Config::default();
        cfg.windows.remediation_hibernate_original_enabled = Some(false);
        cfg.windows.remediation_fast_startup_original_enabled = Some(true);
        cfg.windows.set_remediation_aoac_backup(None);
        let text = toml::to_string_pretty(&cfg).unwrap();
        let parsed: Config = toml::from_str(&text).unwrap();
        assert_eq!(parsed.windows.remediation_hibernate_original_enabled, Some(false));
        assert_eq!(parsed.windows.remediation_fast_startup_original_enabled, Some(true));
        assert_eq!(parsed.windows.remediation_aoac_backup(), Some(None));
    }

    #[test]
    fn empty_backup_is_not_serialized() {
        let cfg = Config::default();
        let text = toml::to_string_pretty(&cfg).unwrap();
        assert!(!text.contains("agent_lid_backup"));
        assert!(!text.contains("lid_backup"));
        assert!(!text.contains("power_button_backup"));
        assert!(text.contains("agent_mode = false"));
        assert!(text.contains("keep_screen_on = false"));
        assert!(text.contains("power_button_action_ac = \"system_default\""));
    }

    #[test]
    fn energy_saver_defaults_match_product_design() {
        let cfg = Config::default();
        assert_eq!(
            cfg.modes.preference_for(crate::mode::Mode::Eco),
            EnergySaverPreference::On
        );
        assert_eq!(
            cfg.modes.preference_for(crate::mode::Mode::Normal),
            EnergySaverPreference::None
        );
        assert_eq!(
            cfg.modes.preference_for(crate::mode::Mode::Max),
            EnergySaverPreference::Off
        );
    }

    #[test]
    fn energy_saver_defaults_serialize_visibly() {
        let text = toml::to_string_pretty(&Config::default()).unwrap();
        assert!(text.contains("[modes.eco]"), "{text}");
        assert!(text.contains("[modes.normal]"), "{text}");
        assert!(text.contains("[modes.max]"), "{text}");
        assert!(text.contains("es_preference = \"on\""), "{text}");
        assert!(text.contains("es_preference = \"none\""), "{text}");
        assert!(text.contains("es_preference = \"off\""), "{text}");
    }

    #[test]
    fn missing_modes_table_uses_documented_defaults() {
        let cfg: Config = toml::from_str("show_widget = true\n").unwrap();
        assert_eq!(
            cfg.modes.preference_for(crate::mode::Mode::Eco),
            EnergySaverPreference::On
        );
        assert_eq!(
            cfg.modes.preference_for(crate::mode::Mode::Max),
            EnergySaverPreference::Off
        );
    }

    #[test]
    fn empty_mode_table_falls_back_to_per_mode_default() {
        // A present-but-empty table must not silently erase the documented
        // per-mode default: the user wrote nothing about energy saver.
        let cfg: Config = toml::from_str("[modes.eco]\n").unwrap();
        assert_eq!(
            cfg.modes.preference_for(crate::mode::Mode::Eco),
            EnergySaverPreference::On
        );
    }

    #[test]
    fn explicit_energy_saver_overrides_are_respected() {
        let text = "[modes.eco]\nes_preference = \"none\"\n\
                    [modes.normal]\nes_preference = \"on\"\n\
                    [modes.max]\nes_preference = \"on\"\n";
        let cfg: Config = toml::from_str(text).unwrap();
        assert_eq!(
            cfg.modes.preference_for(crate::mode::Mode::Eco),
            EnergySaverPreference::None
        );
        assert_eq!(
            cfg.modes.preference_for(crate::mode::Mode::Normal),
            EnergySaverPreference::On
        );
        assert_eq!(
            cfg.modes.preference_for(crate::mode::Mode::Max),
            EnergySaverPreference::On
        );
    }

    #[test]
    fn unknown_energy_saver_value_is_rejected() {
        let result = toml::from_str::<Config>("[modes.eco]\nes_preference = \"sometimes\"\n");
        assert!(result.is_err());
    }

    #[test]
    fn display_items_default_all_enabled() {
        let cfg = Config::default();
        assert!(cfg.display.battery_percent);
        assert!(cfg.display.watts);
        assert!(cfg.display.time_remaining);
        assert!(cfg.display.cpu_load);
        assert!(cfg.display.cpu_freq);
        assert!(cfg.display.battery_details);
        assert!(cfg.display.gpu);
        assert!(cfg.display.memory);
        assert!(cfg.display.effective_state);
        assert!(cfg.display.any_battery_item());
        assert!(cfg.display.any_cpu_item());
    }

    #[test]
    fn display_items_missing_table_defaults_to_all_enabled() {
        let cfg: Config = toml::from_str("show_widget = true\n").unwrap();
        assert!(cfg.display.watts);
        assert!(cfg.display.effective_state);
    }

    #[test]
    fn display_items_partial_table_keeps_defaults_elsewhere() {
        let cfg: Config = toml::from_str("[display]\nwatts = false\n").unwrap();
        assert!(!cfg.display.watts);
        assert!(cfg.display.battery_percent);
        assert!(cfg.display.cpu_load);
        assert!(cfg.display.any_battery_item());
    }

    #[test]
    fn display_items_line_helpers_reflect_combinations() {
        let mut items = DisplayItems::default();
        items.battery_percent = false;
        items.time_remaining = false;
        // watts still on -> battery line still has content
        assert!(items.any_battery_item());
        items.watts = false;
        assert!(!items.any_battery_item());
        items.cpu_load = false;
        items.cpu_freq = false;
        assert!(!items.any_cpu_item());
    }

    #[test]
    fn display_items_survive_toml_roundtrip_visibly() {
        let mut cfg = Config::default();
        cfg.display.watts = false;
        cfg.display.cpu_freq = false;
        let text = toml::to_string_pretty(&cfg).unwrap();
        assert!(text.contains("[display]"), "{text}");
        assert!(text.contains("watts = false"), "{text}");
        let parsed: Config = toml::from_str(&text).unwrap();
        assert!(!parsed.display.watts);
        assert!(!parsed.display.cpu_freq);
        assert!(parsed.display.battery_percent);
    }

    #[test]
    fn energy_saver_preferences_survive_toml_roundtrip() {
        let mut cfg = Config::default();
        cfg.modes.normal.es_preference = Some(EnergySaverPreference::Off);
        let text = toml::to_string_pretty(&cfg).unwrap();
        let parsed: Config = toml::from_str(&text).unwrap();
        assert_eq!(
            parsed.modes.preference_for(crate::mode::Mode::Normal),
            EnergySaverPreference::Off
        );
        assert_eq!(
            parsed.modes.preference_for(crate::mode::Mode::Eco),
            EnergySaverPreference::On
        );
    }

    #[test]
    fn hardware_fan_per_mode_mapping_and_enable_gate_are_exact() {
        let mut hw = HardwareConfig::default();
        assert!(!hw.any_fan_control());
        assert_eq!(hw.fan_for(Mode::Eco), FanModeConfig::Auto);
        assert_eq!(hw.fan_for(Mode::Normal), FanModeConfig::Auto);
        assert_eq!(hw.fan_for(Mode::Max), FanModeConfig::Auto);
        *hw.fan_mut(Mode::Eco) = FanModeConfig::Quiet;
        assert!(hw.any_fan_control());
        assert_eq!(hw.fan_for(Mode::Eco), FanModeConfig::Quiet);
        assert_eq!(hw.fan_for(Mode::Normal), FanModeConfig::Auto);
        *hw.fan_mut(Mode::Max) = FanModeConfig::Performance;
        assert_eq!(hw.fan_for(Mode::Max), FanModeConfig::Performance);
    }

    #[test]
    fn hardware_legacy_global_fan_key_is_tolerated_not_fatal() {
        // Round-9 dev builds persisted a global `fan_mode` key. The per-mode
        // schema replaced it; the old key must degrade silently rather than
        // failing the whole config load for early adopters.
        let text = "[hardware]
fan_mode = \"Quiet\"
fan_eco = \"Balanced\"
";
        let parsed: Config = toml::from_str(text).expect("legacy key must not be fatal");
        assert_eq!(parsed.hardware.fan_eco, FanModeConfig::Balanced);
        assert_eq!(parsed.hardware.fan_normal, FanModeConfig::Auto);
    }

    #[test]
    fn hardware_profiles_default_valid_against_ipc_bounds() {
        let hw = HardwareConfig::default();
        for mode in Mode::ALL {
            hw.profile_for(mode)
                .validate()
                .unwrap_or_else(|error| panic!("default profile for {mode} must pass IPC validation: {error}"));
        }
    }

    #[test]
    fn hardware_fan_intent_survives_toml_roundtrip_per_mode() {
        let mut cfg = Config::default();
        *cfg.hardware.fan_mut(Mode::Eco) = FanModeConfig::Quiet;
        *cfg.hardware.fan_mut(Mode::Normal) = FanModeConfig::Balanced;
        let text = toml::to_string(&cfg).expect("serialize");
        let parsed: Config = toml::from_str(&text).expect("parse");
        assert_eq!(parsed.hardware.fan_eco, FanModeConfig::Quiet);
        assert_eq!(parsed.hardware.fan_normal, FanModeConfig::Balanced);
        assert_eq!(parsed.hardware.fan_max, FanModeConfig::Auto);
    }

    /// Boot eligibility is the whole attestation chain: a flashed pin
    /// alone is never enough — the factory install, the visible
    /// confirmation and the absence of rejection must all hold.
    #[test]
    fn display_unlock_boot_rate_requires_the_full_chain() {
        let mut unlock = DisplayUnlockConfig::default();
        assert_eq!(unlock.boot_rate(), None, "nothing flashed");

        unlock.boot_hz = 60;
        assert_eq!(unlock.boot_rate(), None, "no factory install recorded");
        unlock.installed_family = "exact".to_owned();
        assert_eq!(unlock.boot_rate(), None, "legacy family is not factory");
        unlock.installed_family = "factory".to_owned();
        assert_eq!(unlock.boot_rate(), None, "60 not confirmed on this unit");
        unlock.mark_confirmed(60);
        assert_eq!(unlock.boot_rate(), Some(60));
        unlock.mark_rejected(60);
        assert_eq!(unlock.boot_rate(), None, "rejected rate is never eligible");
    }

    #[test]
    fn display_unlock_boot_rate_rejects_malformed_pins() {
        // Only 60 may ever be flashed; other rates are ineligible even when
        // confirmed under the factory install.
        let mut unlock = DisplayUnlockConfig {
            boot_hz: 50,
            installed_family: "factory".to_owned(),
            ..Default::default()
        };
        unlock.mark_confirmed(50);
        assert_eq!(unlock.boot_rate(), None);
        unlock.boot_hz = 75;
        unlock.mark_confirmed(75);
        assert_eq!(unlock.boot_rate(), None);
    }

    /// Rejection kills the pin itself, not just boot_rate()'s view of it —
    /// a rate that artifacted must not resurrect on a later confirmation.
    #[test]
    fn display_unlock_rejection_clears_the_flash_pin() {
        let mut unlock = DisplayUnlockConfig {
            boot_hz: 60,
            installed_family: "factory".to_owned(),
            ..Default::default()
        };
        unlock.mark_confirmed(60);
        assert_eq!(unlock.boot_rate(), Some(60));
        unlock.mark_rejected(60);
        assert_eq!(unlock.boot_hz, 0, "pin must die with the rejection");
        assert_eq!(unlock.boot_rate(), None);
    }

    /// A family change means a different override — verdicts and the boot
    /// pin of the previous geometry must not bleed into the new install.
    #[test]
    fn display_unlock_family_change_resets_verdicts_and_pin() {
        let mut unlock = DisplayUnlockConfig::default();
        unlock.note_installation("factory");
        unlock.mark_confirmed(60);
        unlock.mark_rejected(75);
        unlock.boot_hz = 60;
        unlock.note_installation("factory"); // same family: memory kept
        assert_eq!(unlock.boot_hz, 60);
        assert!(unlock.is_confirmed(60));
        unlock.note_installation("exact"); // family change: full reset
        assert_eq!(unlock.boot_hz, 0);
        assert!(unlock.confirmed_rates.is_empty());
        assert!(unlock.rejected_rates.is_empty());
        assert_eq!(unlock.boot_rate(), None);
    }

    #[test]
    fn display_unlock_clear_installation_forgets_everything() {
        let mut unlock = DisplayUnlockConfig {
            boot_hz: 60,
            installed_family: "factory".to_owned(),
            ..Default::default()
        };
        unlock.mark_confirmed(60);
        unlock.mark_rejected(75);
        unlock.clear_installation();
        assert_eq!(unlock.boot_hz, 0);
        assert!(unlock.installed_family.is_empty());
        assert!(unlock.confirmed_rates.is_empty());
        assert!(unlock.rejected_rates.is_empty());
        assert_eq!(unlock.boot_rate(), None);
    }

    /// The session-vs-pin split of a completed trial: "this session"
    /// confirms the rate without pinning anything to startup, while
    /// "at Toolkit startup" confirms AND pins — and only the pin makes
    /// the rate boot-eligible.
    #[test]
    fn display_unlock_confirm_factory_trial_session_vs_pin() {
        let mut session = DisplayUnlockConfig::default();
        session.confirm_factory_trial(false);
        assert_eq!(session.installed_family, "factory");
        assert!(session.is_confirmed(60));
        assert_eq!(session.boot_hz, 0, "session-only trial must not pin");
        assert_eq!(session.boot_rate(), None, "no pin — nothing at sign-in");

        let mut pinned = DisplayUnlockConfig::default();
        pinned.confirm_factory_trial(true);
        assert!(pinned.is_confirmed(60));
        assert_eq!(pinned.boot_hz, 60);
        assert_eq!(pinned.boot_rate(), Some(60));

        // A session confirmation after a pinned one clears the pin —
        // the user's last explicit choice wins.
        pinned.confirm_factory_trial(false);
        assert_eq!(pinned.boot_hz, 0);
        assert_eq!(pinned.boot_rate(), None);
        assert!(pinned.is_confirmed(60), "confirmation itself survives");
    }

}
