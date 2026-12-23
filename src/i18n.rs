//! UI localization: full Russian and English string tables.
//!
//! Language resolution: `auto` follows the operating-system display language
//! (Russian and its regional variants map to RU; everything else maps to EN),
//! explicit `ru`/`en` are user overrides. Detection uses the documented
//! `GetUserDefaultUILanguage` — the UI language of the current user, exactly
//! what a consumer application should follow.
//!
//! Every user-visible string in the panel, widget, settings window, tray menu
//! and tooltip lives in [`Strings`]; adding a string means adding it in both
//! languages in one place. Formatting placeholders use simple `{n}`-style
//! replacement helpers rather than positional format! so translations can
//! reorder freely for the few parameterized strings.

use crate::config::Language;

/// Resolved concrete language.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lang {
    Ru,
    En,
}

/// Resolve the effective language from config + OS. Pure function except for
/// the documented OS-locale read on Windows in Auto mode.
pub fn resolve(configured: Language) -> Lang {
    match configured {
        Language::Ru => Lang::Ru,
        Language::En => Lang::En,
        Language::Auto => detect_system_language(),
    }
}

#[cfg(windows)]
fn detect_system_language() -> Lang {
    #[link(name = "kernel32")]
    extern "system" {
        fn GetUserDefaultUILanguage() -> u16;
    }
    let langid = unsafe { GetUserDefaultUILanguage() };
    // Primary language identifier is the low 10 bits; LANG_RUSSIAN = 0x19.
    if langid & 0x3ff == 0x19 {
        Lang::Ru
    } else {
        Lang::En
    }
}

#[cfg(not(windows))]
fn detect_system_language() -> Lang {
    // Best-effort POSIX locale environment scan; English is the safe default.
    for var in ["LC_ALL", "LC_MESSAGES", "LANG"] {
        if let Ok(value) = std::env::var(var) {
            let lower = value.to_ascii_lowercase();
            if lower.starts_with("ru") {
                return Lang::Ru;
            }
            if !lower.is_empty() && !lower.starts_with("c") {
                return Lang::En;
            }
        }
    }
    Lang::En
}

/// The complete UI string table. Keep field order roughly matching the UI
/// layout order so translations are easy to review side by side.
pub struct Strings {
    // -- modes --------------------------------------------------------------
    pub mode_eco: &'static str,
    pub mode_normal: &'static str,
    pub mode_max: &'static str,
    pub mode_eco_desc: &'static str,
    pub mode_normal_desc: &'static str,
    pub mode_max_desc: &'static str,
    /// Tray-menu labels with the one-line essence.
    pub menu_eco: &'static str,
    pub menu_normal: &'static str,
    pub menu_max: &'static str,
    /// Shown instead of a mode when the active scheme is not ours.
    pub mode_custom: &'static str,

    // -- tray menu ----------------------------------------------------------
    pub menu_agent_mode: &'static str,
    pub menu_keep_screen_on: &'static str,
    pub menu_display_off: &'static str,
    pub menu_show_widget: &'static str,
    pub menu_settings: &'static str,
    pub menu_open_settings: &'static str,
    pub menu_autostart: &'static str,
    pub menu_power_button: &'static str,
    pub menu_configure_ts: &'static str,
    pub menu_open_config: &'static str,
    pub menu_about: &'static str,
    pub menu_exit: &'static str,

    // -- power button actions -------------------------------------------------
    pub pb_system_default: &'static str,
    pub pb_do_nothing: &'static str,
    pub pb_display_off: &'static str,
    pub pb_sleep: &'static str,
    pub pb_hibernate: &'static str,
    pub pb_shut_down: &'static str,
    pub settings_pb_plugged_in: &'static str,
    pub settings_pb_on_battery: &'static str,

    // -- lid actions (round 7) ----------------------------------------------------
    pub settings_lid_header: &'static str,
    pub settings_lid_intro: &'static str,
    pub settings_lid_custom_header: &'static str,
    pub settings_lid_custom_intro: &'static str,
    pub lid_custom_system_default: &'static str,
    pub lid_custom_do_nothing: &'static str,
    pub lid_custom_cycle_modes: &'static str,
    pub lid_custom_switch_mode: &'static str,
    pub lid_custom_run_command: &'static str,
    pub lid_custom_display_off: &'static str,
    pub settings_lid_mode_label: &'static str,
    pub settings_lid_command_label: &'static str,
    pub settings_lid_precedence_note: &'static str,
    pub settings_lid_native_hidden_note: &'static str,

    // -- panel ----------------------------------------------------------------
    pub panel_title: &'static str,
    pub panel_switching: &'static str,
    pub panel_es_on: &'static str,
    pub panel_es_off: &'static str,
    pub panel_overlay_efficiency: &'static str,
    pub panel_overlay_balanced: &'static str,
    pub panel_overlay_performance: &'static str,
    pub panel_battery_charging: &'static str,
    pub panel_battery_on_battery: &'static str,
    pub panel_battery_time_remaining: &'static str,
    pub panel_watts_charging: &'static str,
    pub panel_watts_consumption: &'static str,
    pub panel_cpu: &'static str,
    pub panel_settings_button: &'static str,
    pub panel_widget_button: &'static str,
    pub panel_display_off_button: &'static str,
    pub panel_agent_mode: &'static str,
    pub panel_keep_screen_on: &'static str,
    pub panel_es_forced_note: &'static str,

    // -- panel sleep guardian (round 8) -----------------------------------------
    pub panel_sleep_title: &'static str,
    pub panel_sleep_loading: &'static str,
    pub panel_sleep_no_data: &'static str,
    pub panel_sleep_average_label: &'static str,
    pub panel_sleep_average_unknown: &'static str,
    pub panel_sleep_guardian_label: &'static str,
    pub panel_sleep_guardian_off: &'static str,
    pub panel_sleep_guardian_active: &'static str,
    pub panel_sleep_activations: &'static str,
    pub panel_sleep_saved_estimate: &'static str,
    pub panel_sleep_estimate_unknown: &'static str,
    pub panel_sleep_no_sessions: &'static str,
    pub panel_sleep_hibernate: &'static str,
    pub panel_sleep_wake_power_mode: &'static str,
    pub panel_sleep_wake_unknown: &'static str,
    pub panel_sleep_lost: &'static str,
    pub time_h_short: &'static str,
    pub time_min_short: &'static str,

    // -- widget -----------------------------------------------------------------
    pub widget_agent: &'static str,
    pub widget_screen: &'static str,
    pub widget_display_off: &'static str,
    pub widget_drag_hint: &'static str,

    // -- settings window ---------------------------------------------------------
    pub settings_title: &'static str,
    pub settings_section_general: &'static str,
    pub settings_section_modes: &'static str,
    pub settings_section_power_button: &'static str,
    pub settings_section_sleep: &'static str,
    pub settings_section_agent: &'static str,
    pub settings_section_widget: &'static str,
    pub settings_section_throttlestop: &'static str,
    pub settings_section_hooks: &'static str,
    pub settings_section_about: &'static str,

    pub settings_language: &'static str,
    pub settings_language_auto: &'static str,
    pub settings_autostart: &'static str,
    pub settings_autostart_desc: &'static str,

    pub settings_modes_intro: &'static str,
    pub settings_modes_honesty_note: &'static str,
    pub settings_es_label: &'static str,
    pub settings_es_on: &'static str,
    pub settings_es_off: &'static str,
    pub settings_es_none: &'static str,
    pub settings_es_explained: &'static str,
    pub settings_brightness_label: &'static str,
    pub settings_brightness_unmanaged: &'static str,
    pub settings_brightness_explained: &'static str,

    pub settings_pb_intro: &'static str,
    pub settings_pb_warning: &'static str,

    // -- sleep/battery guardian settings (round 8) -------------------------------
    pub settings_sleep_intro: &'static str,
    pub settings_sleep_data_note: &'static str,
    pub settings_sleep_hardware_limits: &'static str,
    pub settings_sleep_thresholds_header: &'static str,
    pub settings_sleep_ac_label: &'static str,
    pub settings_sleep_dc_label: &'static str,
    pub settings_sleep_minutes_suffix: &'static str,
    pub settings_sleep_never_hint: &'static str,
    pub settings_sleep_guardian_blockers: &'static str,
    pub sleep_blocker_windows_only: &'static str,
    pub sleep_blocker_no_sleep: &'static str,
    pub sleep_blocker_hibernate_disabled: &'static str,
    pub sleep_blocker_hibernate_unsupported: &'static str,
    pub sleep_blocker_hibernate_unknown: &'static str,
    pub sleep_blocker_no_battery: &'static str,
    pub sleep_blocker_battery_unknown: &'static str,
    pub settings_sleep_capabilities_header: &'static str,
    pub settings_sleep_hibernation_label: &'static str,
    pub settings_sleep_fast_startup_label: &'static str,
    pub settings_sleep_aoac_label: &'static str,
    pub settings_sleep_state_enabled: &'static str,
    pub settings_sleep_state_disabled: &'static str,
    pub settings_sleep_state_unknown: &'static str,
    pub settings_sleep_state_unsupported: &'static str,
    pub settings_sleep_state_absent: &'static str,
    pub settings_sleep_state_present: &'static str,
    pub settings_sleep_enable_hibernate: &'static str,
    pub settings_sleep_fast_startup_off: &'static str,
    pub settings_sleep_fast_startup_on: &'static str,
    pub settings_sleep_apply_aoac: &'static str,
    pub settings_sleep_rollback: &'static str,
    pub settings_sleep_in_progress: &'static str,
    pub settings_sleep_operation_done: &'static str,
    pub settings_sleep_operation_failed: &'static str,
    pub settings_sleep_already_satisfied: &'static str,
    pub settings_sleep_rollback_state: &'static str,
    pub settings_sleep_fast_startup_explain: &'static str,
    pub settings_sleep_aoac_explain: &'static str,
    pub settings_sleep_aoac_not_needed: &'static str,
    pub settings_sleep_report_button: &'static str,
    pub settings_sleep_report_in_progress: &'static str,
    pub settings_sleep_report_output: &'static str,
    pub settings_sleep_report_skipped: &'static str,
    pub settings_sleep_report_sleepstudy_unsupported: &'static str,
    pub settings_sleep_report_failed: &'static str,
    pub settings_sleep_report_opened: &'static str,
    pub settings_sleep_report_notrun: &'static str,
    pub settings_sleep_recent_header: &'static str,
    pub settings_sleep_wake_diagnostics_header: &'static str,
    pub settings_sleep_lastwake: &'static str,
    pub settings_sleep_waketimers: &'static str,
    pub settings_sleep_wake_armed_devices: &'static str,
    pub settings_sleep_no_wake_diagnostics: &'static str,
    pub settings_sleep_loading: &'static str,
    pub settings_sleep_error: &'static str,

    pub settings_agent_mode: &'static str,
    pub settings_agent_desc: &'static str,
    pub settings_keep_screen: &'static str,
    pub settings_keep_screen_desc: &'static str,
    pub settings_display_off_now: &'static str,

    pub settings_widget_visible: &'static str,
    pub settings_widget_on_top: &'static str,
    pub settings_widget_opacity: &'static str,

    pub settings_display_items_header: &'static str,
    pub settings_display_battery_percent: &'static str,
    pub settings_display_watts: &'static str,
    pub settings_display_watts_note: &'static str,
    pub settings_display_time_remaining: &'static str,
    pub settings_display_cpu_load: &'static str,
    pub settings_display_cpu_freq: &'static str,
    pub settings_display_effective_state: &'static str,

    pub settings_ts_status_unknown: &'static str,
    pub settings_ts_not_detected: &'static str,
    pub settings_ts_detected_at: &'static str,
    pub settings_ts_configure: &'static str,
    pub settings_ts_desc: &'static str,

    pub settings_hooks_intro: &'static str,
    pub settings_hooks_invalid: &'static str,
    pub settings_hook_eco: &'static str,
    pub settings_hook_normal: &'static str,
    pub settings_hook_max: &'static str,

    pub settings_about_version: &'static str,
    pub settings_about_license: &'static str,
    pub settings_about_config_path: &'static str,
    pub settings_about_close: &'static str,

    // -- status messages ------------------------------------------------------------
    pub status_mode_active: &'static str,
    pub status_switching: &'static str,
    pub status_agent_on: &'static str,
    pub status_agent_off: &'static str,
    pub status_screen_on: &'static str,
    pub status_screen_off: &'static str,
    pub status_sleep_guardian_setup_failed: &'static str,
    pub status_sleep_guardian_restore_incomplete: &'static str,
    pub status_sleep_guardian_capture_start_failed: &'static str,
    pub status_sleep_guardian_setup_start_failed: &'static str,
    pub status_sleep_guardian_restore_start_failed: &'static str,
    pub status_sleep_guardian_no_capture: &'static str,
    pub status_sleep_remediation_in_progress: &'static str,
    pub status_sleep_remediation_completed: &'static str,
    pub status_sleep_remediation_rollback_completed: &'static str,
    pub status_sleep_remediation_failed: &'static str,
    pub status_sleep_remediation_start_failed: &'static str,
    pub status_detailed_report_in_progress: &'static str,
    pub status_detailed_report_generated: &'static str,
    pub status_detailed_report_failed: &'static str,
}

pub fn strings(lang: Lang) -> &'static Strings {
    match lang {
        Lang::En => &EN,
        Lang::Ru => &RU,
    }
}

pub const EN: Strings = Strings {
    mode_eco: "Eco",
    mode_normal: "Normal",
    mode_max: "Max",
    mode_eco_desc: "Quiet and battery-saving",
    mode_normal_desc: "Everyday balance",
    mode_max_desc: "Full performance",
    menu_eco: "Eco — quiet and battery-saving",
    menu_normal: "Normal — everyday balance",
    menu_max: "Max — full performance",
    mode_custom: "Custom",

    menu_agent_mode: "Agent mode — never sleep, ignore lid close",
    menu_keep_screen_on: "Keep screen on",
    menu_display_off: "Turn off display now",
    menu_show_widget: "Show widget",
    menu_settings: "Settings",
    menu_open_settings: "Open settings window",
    menu_autostart: "Start with operating system",
    menu_power_button: "Power button action",
    menu_configure_ts: "Configure ThrottleStop for invisible start",
    menu_open_config: "Open configuration file…",
    menu_about: "About power-mode",
    menu_exit: "Exit",

    pb_system_default: "System default",
    pb_do_nothing: "Do nothing",
    pb_display_off: "Display off",
    pb_sleep: "Sleep",
    pb_hibernate: "Hibernate",
    pb_shut_down: "Shut down",
    settings_pb_plugged_in: "When plugged in",
    settings_pb_on_battery: "When on battery",

    settings_lid_header: "Lid close action (Windows)",
    settings_lid_intro: "What closing the lid does, written into the three PowerMode schemes. Windows has no display-off lid action — powercfg rejects it; use the custom behavior below for that.",
    settings_lid_custom_header: "Custom lid-close behavior (power-mode)",
    settings_lid_custom_intro: "Runs while power-mode is running, on lid close. Anything other than System default forces the Windows lid action above to Do nothing so actions never stack; originals are restored when unmanaged.",
    lid_custom_system_default: "System default — no custom behavior",
    lid_custom_do_nothing: "Do nothing",
    lid_custom_cycle_modes: "Cycle power modes",
    lid_custom_switch_mode: "Switch to specific mode",
    lid_custom_run_command: "Run custom command",
    lid_custom_display_off: "Turn off display",
    settings_lid_mode_label: "Mode",
    settings_lid_command_label: "Command",
    settings_lid_precedence_note: "Note: agent mode also forces the Windows lid action to Do nothing — its never-sleep promise includes lid close. Both protections share one backup and restore cleanly.",
    settings_lid_native_hidden_note: "Windows lid action is currently overridden by agent mode or the custom behavior below.",

    panel_title: "power-mode",
    panel_switching: "Switching…",
    panel_es_on: "Energy Saver on",
    panel_es_off: "Energy Saver off",
    panel_overlay_efficiency: "efficiency",
    panel_overlay_balanced: "balanced",
    panel_overlay_performance: "performance",
    panel_battery_charging: "charging",
    panel_battery_on_battery: "on battery",
    panel_battery_time_remaining: "left",
    panel_watts_charging: "charging",
    panel_watts_consumption: "consumption",
    panel_cpu: "CPU",
    panel_settings_button: "Settings",
    panel_widget_button: "Widget",
    panel_display_off_button: "Display off",
    panel_agent_mode: "Agent mode",
    panel_keep_screen_on: "Keep screen on",
    panel_es_forced_note: "Energy Saver forces efficiency regardless of the selected mode",
    panel_sleep_title: "Sleep",
    panel_sleep_loading: "measuring…",
    panel_sleep_no_data: "no measurements yet",
    panel_sleep_average_label: "avg drain",
    panel_sleep_average_unknown: "unknown",
    panel_sleep_guardian_label: "Guardian",
    panel_sleep_guardian_off: "off",
    panel_sleep_guardian_active: "active",
    panel_sleep_activations: "activations",
    panel_sleep_saved_estimate: "est. saved",
    panel_sleep_estimate_unknown: "savings unknown",
    panel_sleep_no_sessions: "No completed sleep sessions measured yet.",
    panel_sleep_hibernate: "hibernate",
    panel_sleep_wake_power_mode: "power-mode timer",
    panel_sleep_wake_unknown: "unknown wake source",
    panel_sleep_lost: "lost",
    time_h_short: "h",
    time_min_short: "min",

    widget_agent: "Agent",
    widget_screen: "Screen",
    widget_display_off: "Display off",
    widget_drag_hint: "drag here",

    settings_title: "power-mode settings",
    settings_section_general: "General",
    settings_section_modes: "Modes",
    settings_section_power_button: "Power button",
    settings_section_sleep: "Sleep and battery",
    settings_section_agent: "Agent mode and display",
    settings_section_widget: "Panel and widget",
    settings_section_throttlestop: "ThrottleStop",
    settings_section_hooks: "Hooks",
    settings_section_about: "About",

    settings_language: "Language",
    settings_language_auto: "Auto (system)",
    settings_autostart: "Start with operating system",
    settings_autostart_desc: "power-mode starts automatically when you sign in.",

    settings_modes_intro: "Each mode is a custom power scheme owned by power-mode.",
    settings_modes_honesty_note: "Honest note: PowerMode schemes are custom copies, not byte-identical stock Windows schemes — stock Balanced keeps different brightness, and external changes to the system scheme are shown as Custom.",
    settings_es_label: "Energy Saver on switch",
    settings_es_on: "Turn on",
    settings_es_off: "Turn off",
    settings_es_none: "Don't touch",
    settings_es_explained: "Applied once when entering the mode; your manual flips are never overwritten.",
    settings_brightness_label: "Display brightness in scheme",
    settings_brightness_unmanaged: "Not managed",
    settings_brightness_explained: "Windows itself records your manual brightness into schemes. power-mode does not manage brightness unless you set a percent here — then it is written to the mode's scheme for AC and DC.",

    settings_pb_intro: "What pressing the power button does, written into the three PowerMode schemes. Plugged-in and battery are configured independently, like Windows itself.",
    settings_pb_warning: "Warning: a long press always force-powers-off the machine regardless of this setting.",

    settings_sleep_intro: "Measure sleep drain and optionally escalate long sleep into hibernation. Measurements come from real sleep sessions; estimates are labeled as estimates.",
    settings_sleep_data_note: "Sleep Study is a Modern Standby report. This machine's classic-S3 configuration may legitimately have no Sleep Study data; the Energy report is still generated when requested.",
    settings_sleep_hardware_limits: "Hardware boundaries: battery drain while fully shut down and 12 V-only charging are hardware/platform behavior. power-mode can measure and explain them honestly, but software cannot repair them.",
    settings_sleep_thresholds_header: "Automatic hibernation guardian",
    settings_sleep_ac_label: "When plugged in, hibernate after",
    settings_sleep_dc_label: "When on battery, hibernate after",
    settings_sleep_minutes_suffix: "min",
    settings_sleep_never_hint: "0 means never. Hibernation interrupts downloads and computations, so keep 0 for unattended work. power-mode arms its own wake timer when sleep begins and restores the original wake-timer policy when the guardian is fully disabled.",
    settings_sleep_guardian_blockers: "Automatic hibernation is currently blocked by:",
    sleep_blocker_windows_only: "this feature is implemented only on Windows",
    sleep_blocker_no_sleep: "no usable sleep state was detected",
    sleep_blocker_hibernate_disabled: "hibernation is disabled",
    sleep_blocker_hibernate_unsupported: "hibernation is unsupported on this machine",
    sleep_blocker_hibernate_unknown: "hibernation status is unknown",
    sleep_blocker_no_battery: "no battery was detected",
    sleep_blocker_battery_unknown: "battery presence is unknown",
    settings_sleep_capabilities_header: "Detected sleep capabilities",
    settings_sleep_hibernation_label: "Hibernation",
    settings_sleep_fast_startup_label: "Fast Startup",
    settings_sleep_aoac_label: "Modern Standby S0 fix",
    settings_sleep_state_enabled: "enabled",
    settings_sleep_state_disabled: "disabled",
    settings_sleep_state_unknown: "unknown",
    settings_sleep_state_unsupported: "unsupported",
    settings_sleep_state_absent: "not present",
    settings_sleep_state_present: "present",
    settings_sleep_enable_hibernate: "Enable hibernation",
    settings_sleep_fast_startup_off: "Turn Fast Startup off",
    settings_sleep_fast_startup_on: "Turn Fast Startup on",
    settings_sleep_apply_aoac: "Apply S0 fix",
    settings_sleep_rollback: "Roll back",
    settings_sleep_in_progress: "in progress — approve or cancel the elevation prompt",
    settings_sleep_operation_done: "completed and verified",
    settings_sleep_operation_failed: "failed",
    settings_sleep_already_satisfied: "already in the desired state",
    settings_sleep_rollback_state: "rollback",
    settings_sleep_fast_startup_explain: "Fast Startup makes shutdown a hybrid shutdown: part of the kernel state is hibernated instead of the machine fully releasing hardware. Turning it off can make shutdown cleaner and reduce some firmware/power oddities, but boot can be slower. The original value is backed up before any change.",
    settings_sleep_aoac_explain: "Only for machines with S0 Low Power Idle and no classic S3. PlatformAoAcOverride=0 asks firmware to expose classic sleep instead, requires reboot, can fail or reduce sleep battery life on some systems, and is not needed on this machine when classic S3 already exists. The exact prior registry state — including absence — is restorable.",
    settings_sleep_aoac_not_needed: "Not needed: this machine does not expose the S0-only configuration this fix targets.",
    settings_sleep_report_button: "Detailed report",
    settings_sleep_report_in_progress: "Generating reports (about five seconds)…",
    settings_sleep_report_output: "Report files",
    settings_sleep_report_skipped: "skipped",
    settings_sleep_report_sleepstudy_unsupported: "Sleep Study exists only for Modern Standby (S0 Low Power Idle)",
    settings_sleep_report_failed: "failed",
    settings_sleep_report_opened: "opened",
    settings_sleep_report_notrun: "No detailed report has been generated in this session.",
    settings_sleep_recent_header: "Recent sleep sessions",
    settings_sleep_wake_diagnostics_header: "Wake diagnostics",
    settings_sleep_lastwake: "Last wake",
    settings_sleep_waketimers: "Active wake timers",
    settings_sleep_wake_armed_devices: "Devices allowed to wake",
    settings_sleep_no_wake_diagnostics: "Windows returned no wake diagnostic text.",
    settings_sleep_loading: "Loading sleep measurements…",
    settings_sleep_error: "Sleep measurement error",

    settings_agent_mode: "Agent mode",
    settings_agent_desc: "Never sleep: idle sleep timeout and lid-close sleep are disabled in the PowerMode schemes (originals restored when turned off). For headless agents working with the lid closed.",
    settings_keep_screen: "Keep screen on",
    settings_keep_screen_desc: "The display never powers down on idle while this is on.",
    settings_display_off_now: "Turn off display now",

    settings_widget_visible: "Show desktop widget",
    settings_widget_on_top: "Always on top",
    settings_widget_opacity: "Background opacity",

    settings_display_items_header: "Shown in panel and widget",
    settings_display_battery_percent: "Battery percent",
    settings_display_watts: "Charge/discharge power, watts",
    settings_display_watts_note: "Watts are the battery firmware's estimate, updated in steps (every few seconds while charging fast, minutes near full). Not a live system power meter.",
    settings_display_time_remaining: "Time-remaining estimate",
    settings_display_cpu_load: "CPU load",
    settings_display_cpu_freq: "CPU frequency",
    settings_display_effective_state: "Effective state in the panel header",

    settings_ts_status_unknown: "Detection status unknown",
    settings_ts_not_detected: "Not detected on this machine",
    settings_ts_detected_at: "Detected:",
    settings_ts_configure: "Configure for invisible start",
    settings_ts_desc: "Optional companion: makes ThrottleStop start invisibly via an elevated helper. power-mode never downloads or bundles ThrottleStop.",

    settings_hooks_intro: "Optional shell commands run after entering each mode (for OEM tools, fan curves, ThrottleStop profiles).",
    settings_hooks_invalid: "Invalid syntax: unmatched quote",
    settings_hook_eco: "On Eco",
    settings_hook_normal: "On Normal",
    settings_hook_max: "On Max",

    settings_about_version: "Version",
    settings_about_license: "MIT-licensed clean-room implementation",
    settings_about_config_path: "Config file",
    settings_about_close: "Close",

    status_mode_active: "mode active",
    status_switching: "Switching to",
    status_agent_on: "Agent mode on — no sleep, lid close ignored",
    status_agent_off: "Agent mode off — power settings restored",
    status_screen_on: "Keep screen on",
    status_screen_off: "Screen timeout restored",
    status_sleep_guardian_setup_failed: "Sleep guardian wake-timer setup failed",
    status_sleep_guardian_restore_incomplete: "Sleep guardian wake-timer restore incomplete",
    status_sleep_guardian_capture_start_failed: "Sleep guardian wake-timer capture could not start",
    status_sleep_guardian_setup_start_failed: "Sleep guardian wake-timer setup could not start",
    status_sleep_guardian_restore_start_failed: "Sleep guardian wake-timer restore could not start",
    status_sleep_guardian_no_capture: "Sleep guardian could not read wake-timer settings; schemes left untouched",
    status_sleep_remediation_in_progress: "Sleep remediation is already in progress",
    status_sleep_remediation_completed: "Sleep remediation completed",
    status_sleep_remediation_rollback_completed: "Sleep remediation rollback completed",
    status_sleep_remediation_failed: "Sleep remediation failed",
    status_sleep_remediation_start_failed: "Sleep remediation could not start",
    status_detailed_report_in_progress: "Detailed sleep report is already being generated",
    status_detailed_report_generated: "Detailed sleep report generated",
    status_detailed_report_failed: "Detailed sleep report failed",
};

pub const RU: Strings = Strings {
    mode_eco: "Эко",
    mode_normal: "Нормальный",
    mode_max: "Максимум",
    mode_eco_desc: "Тишина и батарея",
    mode_normal_desc: "Баланс на каждый день",
    mode_max_desc: "Полная производительность",
    menu_eco: "Эко — тишина и батарея",
    menu_normal: "Нормальный — баланс на каждый день",
    menu_max: "Максимум — полная производительность",
    mode_custom: "Другая схема",

    menu_agent_mode: "Агент-режим — не спать, игнорировать крышку",
    menu_keep_screen_on: "Не гасить экран",
    menu_display_off: "Выключить экран сейчас",
    menu_show_widget: "Показать виджет",
    menu_settings: "Настройки",
    menu_open_settings: "Открыть окно настроек",
    menu_autostart: "Запускать с системой",
    menu_power_button: "Действие кнопки питания",
    menu_configure_ts: "Настроить невидимый запуск ThrottleStop",
    menu_open_config: "Открыть файл настроек…",
    menu_about: "О программе",
    menu_exit: "Выход",

    pb_system_default: "Системное по умолчанию",
    pb_do_nothing: "Ничего не делать",
    pb_display_off: "Выключить экран",
    pb_sleep: "Сон",
    pb_hibernate: "Гибернация",
    pb_shut_down: "Завершение работы",
    settings_pb_plugged_in: "От сети",
    settings_pb_on_battery: "От батареи",

    settings_lid_header: "Действие при закрытии крышки (Windows)",
    settings_lid_intro: "Что делает закрытие крышки; записывается в три схемы PowerMode. В Windows нет действия «выключить экран» для крышки — powercfg его отклоняет; используйте настраиваемое поведение ниже.",
    settings_lid_custom_header: "Настраиваемое действие крышки (power-mode)",
    settings_lid_custom_intro: "Выполняется при закрытии крышки, пока запущен power-mode. Любой вариант кроме системного принудительно ставит действие Windows выше в «ничего не делать», чтобы действия не складывались; оригиналы восстанавливаются, когда управление снято.",
    lid_custom_system_default: "Системное — без настраиваемого поведения",
    lid_custom_do_nothing: "Ничего не делать",
    lid_custom_cycle_modes: "Переключать режимы по кругу",
    lid_custom_switch_mode: "Переключиться в выбранный режим",
    lid_custom_run_command: "Запустить команду",
    lid_custom_display_off: "Выключить экран",
    settings_lid_mode_label: "Режим",
    settings_lid_command_label: "Команда",
    settings_lid_precedence_note: "Примечание: агент-режим тоже принудительно ставит действие крышки Windows в «ничего не делать» — его обещание «никогда не спать» включает закрытие крышки. Обе защиты делят одну резервную копию и корректно восстанавливаются.",
    settings_lid_native_hidden_note: "Действие крышки Windows сейчас переопределено агент-режимом или настраиваемым поведением ниже.",

    panel_title: "power-mode",
    panel_switching: "Переключение…",
    panel_es_on: "Экономия энергии вкл",
    panel_es_off: "Экономия энергии выкл",
    panel_overlay_efficiency: "эффективность",
    panel_overlay_balanced: "баланс",
    panel_overlay_performance: "производительность",
    panel_battery_charging: "заряжается",
    panel_battery_on_battery: "от батареи",
    panel_battery_time_remaining: "осталось",
    panel_watts_charging: "зарядка",
    panel_watts_consumption: "потребление",
    panel_cpu: "ЦП",
    panel_settings_button: "Настройки",
    panel_widget_button: "Виджет",
    panel_display_off_button: "Экран выкл",
    panel_agent_mode: "Агент-режим",
    panel_keep_screen_on: "Не гасить экран",
    panel_es_forced_note: "Экономия энергии принудительно включает эффективность независимо от выбранного режима",
    panel_sleep_title: "Сон",
    panel_sleep_loading: "измерение…",
    panel_sleep_no_data: "измерений пока нет",
    panel_sleep_average_label: "средний разряд",
    panel_sleep_average_unknown: "неизвестен",
    panel_sleep_guardian_label: "Страж",
    panel_sleep_guardian_off: "выкл",
    panel_sleep_guardian_active: "активен",
    panel_sleep_activations: "срабатываний",
    panel_sleep_saved_estimate: "оценка сэкономлено",
    panel_sleep_estimate_unknown: "экономия неизвестна",
    panel_sleep_no_sessions: "Завершённые сессии сна ещё не измерены.",
    panel_sleep_hibernate: "гибернация",
    panel_sleep_wake_power_mode: "таймер power-mode",
    panel_sleep_wake_unknown: "источник пробуждения неизвестен",
    panel_sleep_lost: "потеряно",
    time_h_short: "ч",
    time_min_short: "мин",

    widget_agent: "Агент",
    widget_screen: "Экран",
    widget_display_off: "Экран выкл",
    widget_drag_hint: "перетаскивать здесь",

    settings_title: "Настройки power-mode",
    settings_section_general: "Общие",
    settings_section_modes: "Режимы",
    settings_section_power_button: "Кнопка питания",
    settings_section_sleep: "Сон и батарея",
    settings_section_agent: "Агент-режим и экран",
    settings_section_widget: "Панель и виджет",
    settings_section_throttlestop: "ThrottleStop",
    settings_section_hooks: "Хуки",
    settings_section_about: "О программе",

    settings_language: "Язык",
    settings_language_auto: "Авто (системный)",
    settings_autostart: "Запускать с системой",
    settings_autostart_desc: "power-mode стартует автоматически при входе в систему.",

    settings_modes_intro: "Каждый режим — это собственная схема питания power-mode.",
    settings_modes_honesty_note: "Честно: схемы PowerMode — это пользовательские копии, а не побайтово точные стоковые схемы Windows — стоковый Balanced имеет другую яркость, а внешняя смена схемы показывается как «Другая схема».",
    settings_es_label: "Экономия энергии при входе",
    settings_es_on: "Включать",
    settings_es_off: "Выключать",
    settings_es_none: "Не трогать",
    settings_es_explained: "Применяется один раз при входе в режим; ваши ручные переключения никогда не перезаписываются.",
    settings_brightness_label: "Яркость экрана в схеме",
    settings_brightness_unmanaged: "Не управляется",
    settings_brightness_explained: "Windows сама записывает вашу ручную яркость в схемы. power-mode не управляет яркостью, пока вы не зададите процент здесь — тогда он записывается в схему режима для сети и батареи.",

    settings_pb_intro: "Что делает нажатие кнопки питания; записывается в три схемы PowerMode. Для сети и батареи настраивается независимо, как в самой Windows.",
    settings_pb_warning: "Внимание: долгое нажатие всегда принудительно выключает компьютер независимо от этой настройки.",

    settings_sleep_intro: "Измерение разряда во сне и необязательная эскалация долгого сна в гибернацию. Используются только реальные сессии сна; оценки явно подписаны как оценки.",
    settings_sleep_data_note: "Sleep Study — отчёт для Modern Standby. На этой машине с классическим S3 отсутствие данных Sleep Study может быть нормой; отчёт Energy всё равно создаётся по запросу.",
    settings_sleep_hardware_limits: "Аппаратные границы: разряд при полном выключении и зарядка только от 12 В — поведение оборудования и платформы. power-mode может честно измерить и объяснить это, но программно исправить нельзя.",
    settings_sleep_thresholds_header: "Страж автоматической гибернации",
    settings_sleep_ac_label: "От сети переводить в гибернацию через",
    settings_sleep_dc_label: "От батареи переводить в гибернацию через",
    settings_sleep_minutes_suffix: "мин",
    settings_sleep_never_hint: "0 означает «никогда». Гибернация прерывает загрузки и вычисления, поэтому для unattended-задач оставьте 0. power-mode ставит собственный таймер пробуждения при входе в сон и восстанавливает исходную политику таймеров, когда страж полностью выключен.",
    settings_sleep_guardian_blockers: "Автоматической гибернации сейчас мешают:",
    sleep_blocker_windows_only: "функция реализована только в Windows",
    sleep_blocker_no_sleep: "не обнаружен пригодный режим сна",
    sleep_blocker_hibernate_disabled: "гибернация отключена",
    sleep_blocker_hibernate_unsupported: "гибернация не поддерживается этой машиной",
    sleep_blocker_hibernate_unknown: "статус гибернации неизвестен",
    sleep_blocker_no_battery: "батарея не обнаружена",
    sleep_blocker_battery_unknown: "наличие батареи неизвестно",
    settings_sleep_capabilities_header: "Обнаруженные возможности сна",
    settings_sleep_hibernation_label: "Гибернация",
    settings_sleep_fast_startup_label: "Быстрый запуск",
    settings_sleep_aoac_label: "Исправление Modern Standby S0",
    settings_sleep_state_enabled: "включено",
    settings_sleep_state_disabled: "отключено",
    settings_sleep_state_unknown: "неизвестно",
    settings_sleep_state_unsupported: "не поддерживается",
    settings_sleep_state_absent: "отсутствует",
    settings_sleep_state_present: "есть",
    settings_sleep_enable_hibernate: "Включить гибернацию",
    settings_sleep_fast_startup_off: "Выключить быстрый запуск",
    settings_sleep_fast_startup_on: "Включить быстрый запуск",
    settings_sleep_apply_aoac: "Применить исправление S0",
    settings_sleep_rollback: "Откатить",
    settings_sleep_in_progress: "выполняется — подтвердите или отмените запрос повышения прав",
    settings_sleep_operation_done: "выполнено и проверено",
    settings_sleep_operation_failed: "не выполнено",
    settings_sleep_already_satisfied: "уже находится в нужном состоянии",
    settings_sleep_rollback_state: "откат",
    settings_sleep_fast_startup_explain: "Быстрый запуск делает завершение работы гибридным: часть состояния ядра гибернируется, а машина не полностью отпускает оборудование. Отключение может сделать выключение чище и уменьшить некоторые аппаратные аномалии питания, но загрузка может стать медленнее. Исходное значение сохраняется перед любым изменением.",
    settings_sleep_aoac_explain: "Только для машин с S0 Low Power Idle без классического S3. PlatformAoAcOverride=0 просит прошивку предоставить классический режим сна, требует перезагрузки, может не сработать или ухудшить разряд во сне на некоторых системах и не нужен, когда классический S3 уже есть. Точное прежнее состояние реестра — включая отсутствие значения — восстанавливается.",
    settings_sleep_aoac_not_needed: "Не требуется: эта машина не имеет S0-only конфигурации, для которой предназначено исправление.",
    settings_sleep_report_button: "Подробный отчёт",
    settings_sleep_report_in_progress: "Создание отчётов (около пяти секунд)…",
    settings_sleep_report_output: "Файлы отчётов",
    settings_sleep_report_skipped: "пропущен",
    settings_sleep_report_sleepstudy_unsupported: "Sleep Study существует только для Modern Standby (S0 Low Power Idle)",
    settings_sleep_report_failed: "ошибка",
    settings_sleep_report_opened: "открыт",
    settings_sleep_report_notrun: "В этой сессии подробный отчёт ещё не создавался.",
    settings_sleep_recent_header: "Последние сессии сна",
    settings_sleep_wake_diagnostics_header: "Диагностика пробуждений",
    settings_sleep_lastwake: "Последнее пробуждение",
    settings_sleep_waketimers: "Активные таймеры пробуждения",
    settings_sleep_wake_armed_devices: "Устройства с разрешением пробуждения",
    settings_sleep_no_wake_diagnostics: "Windows не вернула текст диагностики пробуждений.",
    settings_sleep_loading: "Загрузка измерений сна…",
    settings_sleep_error: "Ошибка измерения сна",

    settings_agent_mode: "Агент-режим",
    settings_agent_desc: "Никогда не спать: таймаут сна и сон при закрытии крышки отключены в схемах PowerMode (оригиналы восстанавливаются при выключении). Для фоновых агентов при закрытой крышке.",
    settings_keep_screen: "Не гасить экран",
    settings_keep_screen_desc: "Экран не выключается по бездействию, пока это включено.",
    settings_display_off_now: "Выключить экран сейчас",

    settings_widget_visible: "Показывать виджет на рабочем столе",
    settings_widget_on_top: "Поверх других окон",
    settings_widget_opacity: "Непрозрачность фона",

    settings_display_items_header: "Показывать в панели и виджете",
    settings_display_battery_percent: "Процент заряда батареи",
    settings_display_watts: "Мощность заряда/разряда, ватты",
    settings_display_watts_note: "Ватты — оценка прошивки батареи, обновляется ступенями (раз в несколько секунд при быстрой зарядке, раз в минуты вблизи полного заряда). Это не живой измеритель мощности системы.",
    settings_display_time_remaining: "Прогноз оставшегося времени",
    settings_display_cpu_load: "Загрузка ЦП",
    settings_display_cpu_freq: "Частота ЦП",
    settings_display_effective_state: "Эффективное состояние в заголовке панели",

    settings_ts_status_unknown: "Статус обнаружения неизвестен",
    settings_ts_not_detected: "Не обнаружен на этом компьютере",
    settings_ts_detected_at: "Обнаружен:",
    settings_ts_configure: "Настроить невидимый запуск",
    settings_ts_desc: "Необязательный компаньон: настраивает невидимый запуск ThrottleStop через привилегированного помощника. power-mode не скачивает и не поставляет ThrottleStop.",

    settings_hooks_intro: "Необязательные shell-команды, выполняемые после входа в режим (OEM-утилиты, кривые вентиляторов, профили ThrottleStop).",
    settings_hooks_invalid: "Ошибка синтаксиса: непарная кавычка",
    settings_hook_eco: "При Эко",
    settings_hook_normal: "При Нормальном",
    settings_hook_max: "При Максимуме",

    settings_about_version: "Версия",
    settings_about_license: "Чистая реализация с нуля под лицензией MIT",
    settings_about_config_path: "Файл настроек",
    settings_about_close: "Закрыть",

    status_mode_active: "режим активен",
    status_switching: "Переключение в",
    status_agent_on: "Агент-режим вкл — без сна, крышка игнорируется",
    status_agent_off: "Агент-режим выкл — настройки восстановлены",
    status_screen_on: "Экран не гаснет",
    status_screen_off: "Таймаут экрана восстановлен",
    status_sleep_guardian_setup_failed: "Стражу сна не удалось настроить таймер пробуждения",
    status_sleep_guardian_restore_incomplete: "Страж сна не полностью восстановил таймеры пробуждения",
    status_sleep_guardian_capture_start_failed: "Не удалось начать чтение состояния таймеров пробуждения",
    status_sleep_guardian_setup_start_failed: "Не удалось запустить настройку таймеров пробуждения",
    status_sleep_guardian_restore_start_failed: "Не удалось запустить восстановление таймеров пробуждения",
    status_sleep_guardian_no_capture: "Страж сна не смог прочитать настройки таймеров; схемы не изменены",
    status_sleep_remediation_in_progress: "Исправление параметров сна уже выполняется",
    status_sleep_remediation_completed: "Исправление параметров сна завершено",
    status_sleep_remediation_rollback_completed: "Откат исправления параметров сна завершён",
    status_sleep_remediation_failed: "Исправление параметров сна не выполнено",
    status_sleep_remediation_start_failed: "Не удалось запустить исправление параметров сна",
    status_detailed_report_in_progress: "Подробный отчёт о сне уже создаётся",
    status_detailed_report_generated: "Подробный отчёт о сне создан",
    status_detailed_report_failed: "Не удалось создать подробный отчёт о сне",
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_languages_cover_every_field() {
        // Compile-time struct equality guarantees both tables are complete;
        // this test pins the non-empty invariant for the visible strings.
        for lang in [Lang::En, Lang::Ru] {
            let s = strings(lang);
            assert!(!s.mode_eco.is_empty());
            assert!(!s.menu_exit.is_empty());
            assert!(!s.panel_title.is_empty());
            assert!(!s.settings_title.is_empty());
            assert!(!s.settings_pb_warning.is_empty());
        }
    }

    #[test]
    fn explicit_language_config_wins() {
        assert_eq!(resolve(Language::Ru), Lang::Ru);
        assert_eq!(resolve(Language::En), Lang::En);
    }
}
