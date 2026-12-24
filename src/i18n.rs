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
    pub panel_gpu: &'static str,
    pub panel_memory: &'static str,
    pub panel_battery_health: &'static str,
    pub panel_wear_label: &'static str,
    pub panel_cycles_label: &'static str,
    pub panel_shared_memory_label: &'static str,
    pub panel_unavailable: &'static str,
    pub unit_gb: &'static str,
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
    pub panel_sleep_guardian_blocked: &'static str,
    pub panel_sleep_activations: &'static str,
    pub panel_sleep_saved_estimate: &'static str,
    pub panel_sleep_estimate_unknown: &'static str,
    pub panel_sleep_no_sessions: &'static str,
    pub panel_sleep_hibernate: &'static str,
    pub panel_sleep_wake_power_mode: &'static str,
    pub panel_sleep_wake_unknown: &'static str,
    pub panel_sleep_lost: &'static str,
    pub panel_sleep_no_measured_drop: &'static str,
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
    pub settings_section_hardware: &'static str,
    pub settings_section_devices: &'static str,

    // -- hardware service / fan / RAPL settings (round 9) ------------------------
    pub settings_hw_intro: &'static str,
    pub settings_hw_service_unreachable: &'static str,
    pub settings_hw_service_present: &'static str,
    pub settings_hw_fan_header: &'static str,
    pub settings_hw_fan_warning: &'static str,
    pub settings_hw_fan_state_label: &'static str,
    pub settings_hw_fan_applying: &'static str,
    pub settings_hw_fan_applied: &'static str,
    pub settings_hw_fan_failed: &'static str,
    pub fan_mode_auto: &'static str,
    pub fan_mode_quiet: &'static str,
    pub fan_mode_balanced: &'static str,
    pub fan_mode_performance: &'static str,
    pub settings_hw_recovery_button: &'static str,
    pub settings_hw_recovery_confirm_hint: &'static str,
    pub settings_hw_recovery_armed: &'static str,
    pub settings_hw_recovery_done: &'static str,
    pub settings_hw_service_header: &'static str,
    pub settings_hw_deploy_button: &'static str,
    pub settings_hw_remove_button: &'static str,
    pub settings_hw_deploy_consent: &'static str,
    pub settings_hw_remove_consent: &'static str,
    pub settings_hw_working: &'static str,
    pub settings_hw_controls_inactive: &'static str,
    pub settings_hw_binary_missing: &'static str,
    pub settings_hw_fan_contention: &'static str,
    pub settings_hw_ts_conflict: &'static str,
    pub settings_hw_rapl_reset_stock: &'static str,
    pub settings_hw_rapl_defaults: &'static str,
    pub settings_hw_rapl_header: &'static str,
    pub settings_hw_rapl_enable: &'static str,
    pub settings_hw_rapl_note: &'static str,
    pub settings_hw_rapl_pl1: &'static str,
    pub settings_hw_rapl_pl2: &'static str,
    pub settings_hw_rapl_tau1: &'static str,
    pub settings_hw_rapl_tau2: &'static str,
    pub settings_hw_unit_watt: &'static str,
    pub settings_hw_unit_ms: &'static str,
    pub panel_hw_cpu_package: &'static str,
    pub panel_hw_fan_label: &'static str,
    pub unit_rpm: &'static str,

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
    pub settings_sleep_weighted_average: &'static str,
    pub settings_sleep_included_sessions: &'static str,
    pub settings_sleep_no_measured_drop: &'static str,
    pub settings_sleep_quantization_note: &'static str,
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
    pub sleep_blocker_rtcwake_ac_blocked: &'static str,
    pub sleep_blocker_rtcwake_dc_blocked: &'static str,
    pub sleep_blocker_rtcwake_ac_unknown: &'static str,
    pub sleep_blocker_rtcwake_dc_unknown: &'static str,
    pub settings_sleep_capabilities_header: &'static str,
    pub settings_sleep_probe_errors: &'static str,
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
    pub settings_sleep_fast_startup_policy: &'static str,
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
    pub settings_sleep_event_import_unavailable: &'static str,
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
    pub settings_display_battery_details: &'static str,
    pub settings_display_gpu: &'static str,
    pub settings_display_memory: &'static str,
    pub settings_display_effective_state: &'static str,
    pub settings_display_hardware: &'static str,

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
    pub status_sleep_guardian_backup_save_failed: &'static str,
    pub status_sleep_remediation_in_progress: &'static str,
    pub status_sleep_remediation_completed: &'static str,
    pub status_sleep_remediation_rollback_completed: &'static str,
    pub status_sleep_remediation_failed: &'static str,
    pub status_sleep_remediation_start_failed: &'static str,
    pub status_sleep_remediation_backup_save_failed: &'static str,
    pub status_detailed_report_in_progress: &'static str,
    pub status_detailed_report_generated: &'static str,
    pub status_detailed_report_failed: &'static str,

    // -- driver hub / device health settings (round 10) --------------------------
    pub settings_devices_intro: &'static str,
    pub settings_devices_scanning: &'static str,
    pub settings_devices_enriching: &'static str,
    pub settings_devices_rescan: &'static str,
    /// Parameterized: {total} {problems} {disabled} {phantom}.
    pub settings_devices_summary: &'static str,
    pub settings_devices_problems_header: &'static str,
    pub settings_devices_no_problems: &'static str,
    pub settings_devices_disabled_header: &'static str,
    pub settings_devices_expected_header: &'static str,
    pub settings_devices_role_notfound: &'static str,
    pub settings_devices_role_working: &'static str,
    pub settings_devices_role_problem: &'static str,
    pub settings_devices_role_disabled: &'static str,
    /// Parameterized: {ver} {date} {provider}.
    pub settings_devices_driver_line: &'static str,
    pub settings_devices_no_driver_service: &'static str,
    pub settings_devices_export: &'static str,
    /// Parameterized: {path}.
    pub settings_devices_export_done: &'static str,
    /// Parameterized: {error}.
    pub settings_devices_export_failed: &'static str,
    /// Parameterized: {error}.
    pub settings_devices_scan_failed: &'static str,
    pub settings_devices_unsupported: &'static str,
    pub settings_devices_source_link: &'static str,
    pub settings_devices_exporting: &'static str,
    pub settings_devices_order_header: &'static str,
    pub settings_devices_order_body: &'static str,
}


// ---------------------------------------------------------------------------
// Keyed lookup tables (round 10 driver hub). These are indexed by machine
// keys rather than being flat fields, so they live outside `Strings` while
// following the same both-languages-in-one-place rule.
// ---------------------------------------------------------------------------

/// Human explanation of a CM_PROB problem code, localized. Covers the codes
/// the pain map actually produces on MiniBook-class machines plus the common
/// Windows set; unknown codes return None and the UI renders the raw number.
pub fn cm_explanation(lang: Lang, key: &str) -> Option<&'static str> {
    let table: &[(&str, &str, &str)] = &[
        // key, EN, RU
        ("cm1", "The device is not configured correctly. Usually a broken or mismatched driver install.", "Устройство настроено неправильно. Обычно сломанная или неподходящая установка драйвера."),
        ("cm3", "The driver for this device might be corrupted, or the system is low on memory.", "Драйвер устройства повреждён или системе не хватает памяти."),
        ("cm9", "The device firmware did not report complete identification.", "Прошивка устройства не сообщила полную идентификацию."),
        ("cm10", "The device cannot start. The driver loaded but the hardware refused — the classic I2C touchpad/digitizer failure on MiniBook after wrong driver packs.", "Устройство не может запуститься. Драйвер загружен, но оборудование отказало — классический отказ I2C-тачпада/дигитайзера MiniBook после неправильных драйвер-паков."),
        ("cm12", "Not enough free resources. Firmware/BIOS resource conflict, often after missing chipset drivers.", "Недостаточно свободных ресурсов. Конфликт ресурсов прошивки/BIOS, часто из-за отсутствующих драйверов чипсета."),
        ("cm14", "The device cannot work properly until the computer is restarted.", "Устройство не заработает правильно до перезагрузки компьютера."),
        ("cm18", "The drivers for this device need to be reinstalled.", "Драйверы этого устройства нужно переустановить."),
        ("cm19", "The registry entry for this device is damaged.", "Запись реестра для этого устройства повреждена."),
        ("cm21", "Windows is removing this device.", "Windows удаляет это устройство."),
        ("cm22", "The device is disabled.", "Устройство отключено."),
        ("cm24", "The device is not present, not working properly, or does not have all its drivers installed.", "Устройство отсутствует, работает неправильно или не все его драйверы установлены."),
        ("cm28", "The drivers for this device are not installed — the signature state after a clean Windows install.", "Драйверы этого устройства не установлены — характерное состояние после чистой установки Windows."),
        ("cm29", "The device is disabled in firmware. Check BIOS settings (locked-down MiniBook BIOS rarely exposes this).", "Устройство отключено в прошивке. Проверьте настройки BIOS (залоченный BIOS MiniBook редко это показывает)."),
        ("cm31", "Windows cannot load the driver for this device.", "Windows не может загрузить драйвер этого устройства."),
        ("cm32", "The driver is disabled by policy or safe-mode state.", "Драйвер отключён политикой или состоянием безопасного режима."),
        ("cm33", "The driver service could not start because of a translation failure.", "Служба драйвера не смогла запуститься из-за ошибки трансляции."),
        ("cm34", "The device needs manual configuration of resources.", "Устройству требуется ручная настройка ресурсов."),
        ("cm37", "Windows cannot initialize the device driver (entry point failure).", "Windows не может инициализировать драйвер устройства (сбой точки входа)."),
        ("cm39", "The driver file is missing or corrupted.", "Файл драйвера отсутствует или повреждён."),
        ("cm41", "A driver was loaded for a device that has been removed.", "Драйвер загружен для уже удалённого устройства."),
        ("cm43", "The device reported a failure/reset — the hardware itself answered with an error.", "Устройство сообщило о сбое/сбросе — само оборудование ответило ошибкой."),
        ("cm44", "The device was stopped by an application or service.", "Устройство остановлено приложением или службой."),
        ("cm45", "Currently not present — normal for unplugged peripherals, not a defect.", "Сейчас отсутствует — нормально для отключённой периферии, не дефект."),
        ("cm47", "The device is prepared for safe removal.", "Устройство подготовлено к безопасному извлечению."),
        ("cm48", "The driver is blocked from loading by Windows policy.", "Загрузка драйвера заблокирована политикой Windows."),
        ("cm49", "The driver stack is damaged or incomplete.", "Стек драйверов повреждён или неполон."),
        ("cm50", "The device cannot start because of an untrusted driver signing state.", "Устройство не может запуститься из-за недоверенной подписи драйвера."),
        ("cm51", "The device is waiting for a parent device to start.", "Устройство ожидает запуска родительского устройства."),
        ("cm52", "The driver is not digitally signed — blocked by signature enforcement.", "Драйвер не имеет цифровой подписи — заблокирован проверкой подписи."),
        ("cm54", "The device failed a restart during power state transition.", "Устройство не перезапустилось при переходе состояния питания."),
    ];
    table
        .iter()
        .find(|(k, _, _)| *k == key)
        .map(|(_, en, ru)| if lang == Lang::Ru { *ru } else { *en })
}

/// Localized display name of a curated device role.
pub fn role_name(lang: Lang, slug: &str) -> &'static str {
    let table: &[(&str, &str, &str)] = &[
        ("touchpad", "Touchpad", "Тачпад"),
        ("touchscreen", "Touchscreen digitizer", "Сенсорный экран"),
        ("accelerometer", "G-sensor / accelerometer", "G-сенсор / акселерометр"),
        ("audio", "Audio codec (Realtek/SST)", "Аудиокодек (Realtek/SST)"),
        ("wifi", "Wi-Fi adapter", "Wi-Fi адаптер"),
        ("bluetooth", "Bluetooth adapter", "Bluetooth адаптер"),
        ("camera", "Webcam", "Веб-камера"),
        ("i2c_host", "I2C host controllers (Intel Serial IO)", "Хост-контроллеры I2C (Intel Serial IO)"),
        ("graphics", "GPU (Intel UHD)", "Графика (Intel UHD)"),
        ("chipset", "Chipset / platform devices", "Чипсет / платформенные устройства"),
    ];
    table
        .iter()
        .find(|(k, _, _)| *k == slug)
        .map(|(_, en, ru)| if lang == Lang::Ru { *ru } else { *en })
        .unwrap_or("—")
}

/// Localized advice for a curated role: what the owner of a MiniBook needs to
/// know when this device is broken or missing after a clean install.
pub fn role_advice(lang: Lang, slug: &str) -> &'static str {
    let table: &[(&str, &str, &str)] = &[
        (
            "touchpad",
            "The touchpad rides on the Intel Serial IO I2C host. If I2C host controllers are broken, the touchpad dies with them — fix Serial IO first, the pad itself needs no vendor driver.",
            "Тачпад работает через хост Intel Serial IO I2C. Если хост-контроллеры I2C сломаны, тачпад умирает вместе с ними — сначала чините Serial IO, самому тачпаду вендорный драйвер не нужен.",
        ),
        (
            "touchscreen",
            "Inbox HID usually drives the digitizer, but MiniBook revisions differ and wrong community packs have irreversibly broken touch before. Prefer Windows Update / the official update catalog over forum rar archives.",
            "Обычно дигитайзер обслуживает встроенный HID, но ревизии MiniBook различаются, а неправильные пакеты с форумов уже необратимо ломали тачскрин. Предпочитайте Windows Update / официальный каталог обновлений архивам с форумов.",
        ),
        (
            "accelerometer",
            "Without this driver auto-rotation and tablet-mode sensing die. MEMSIC/Bosch sensor drivers ship in the vendor package set; Microsoft Update Catalog often carries them too.",
            "Без этого драйвера умирают автоповорот экрана и определение режима планшета. Драйверы MEMSIC/Bosch идут в вендорском наборе; каталог Microsoft Update тоже часто их содержит.",
        ),
        (
            "audio",
            "Realtek codec behind Intel SST: BOTH the SST bus driver and the Realtek codec driver are required. Install Intel SST first — a codec without its bus is the classic no-audio state.",
            "Кодек Realtek за шиной Intel SST: нужны ОБА драйвера — шины SST и кодека. Сначала ставьте Intel SST — кодек без шины это классическое состояние «нет звука».",
        ),
        (
            "wifi",
            "Intel wireless drivers are freely available from Intel's official download center — never take them from repack sites.",
            "Драйверы беспроводных адаптеров Intel свободно доступны в официальном центре загрузки Intel — никогда не берите их с сайтов-перепаковщиков.",
        ),
        (
            "bluetooth",
            "Intel Bluetooth rides the same USB bus as the wireless card; the official Intel package covers it.",
            "Intel Bluetooth работает на той же USB-шине, что и беспроводная карта; официальный пакет Intel покрывает его.",
        ),
        (
            "camera",
            "UVC cameras are inbox-supported. If the camera is missing entirely, suspect a cable/BIOS state rather than a driver.",
            "UVC-камеры поддерживаются встроенно. Если камера отсутствует полностью, подозревайте шлейф/состояние BIOS, а не драйвер.",
        ),
        (
            "i2c_host",
            "Intel Serial IO is the backbone for touchpad, touchscreen and sensors. On a clean install this is the FIRST driver to install — most input-device chaos is just missing Serial IO.",
            "Intel Serial IO — основа для тачпада, тачскрина и сенсоров. После чистой установки это ПЕРВЫЙ драйвер для установки — большинство хаоса с устройствами ввода это просто отсутствующий Serial IO.",
        ),
        (
            "graphics",
            "Intel's official graphics driver covers Alder Lake-N/Jasper Lake UHD. The generic Microsoft Basic Display Adapter works but kills brightness control and video acceleration.",
            "Официальный графический драйвер Intel покрывает UHD Alder Lake-N/Jasper Lake. Generic Microsoft Basic Display Adapter работает, но убивает управление яркостью и видеоускорение.",
        ),
        (
            "chipset",
            "The Intel Chipset INF utility names platform devices; Dynamic Tuning (DTT) shapes thermal behavior. Missing DTT is invisible but changes fan/throttle characteristics.",
            "Intel Chipset INF utility именует платформенные устройства; Dynamic Tuning (DTT) формирует термическое поведение. Отсутствующий DTT незаметен, но меняет характеристики вентилятора/троттлинга.",
        ),
    ];
    table
        .iter()
        .find(|(k, _, _)| *k == slug)
        .map(|(_, en, ru)| if lang == Lang::Ru { *ru } else { *en })
        .unwrap_or("")
}

#[cfg(test)]
mod lookup_tests {
    use super::*;

    #[test]
    fn every_curated_role_has_both_language_texts() {
        for role in crate::driverdb::ROLES {
            for lang in [Lang::En, Lang::Ru] {
                assert_ne!(role_name(lang, role.slug), "—", "role {} missing name", role.slug);
                assert!(!role_advice(lang, role.slug).is_empty(), "role {} missing advice", role.slug);
            }
        }
    }

    #[test]
    fn cm_table_covers_every_named_key() {
        // devhealth publishes machine keys for a fixed code set; every one
        // must resolve in both languages or the UI would print a bare number.
        for code in [1u32, 3, 9, 10, 12, 14, 18, 19, 21, 22, 24, 28, 29, 31, 32, 33, 34, 37, 39, 41, 43, 44, 45, 47, 48, 49, 50, 51, 52, 54] {
            if let Some(key) = crate::devhealth::problem_code_key(code) {
                for lang in [Lang::En, Lang::Ru] {
                    assert!(cm_explanation(lang, key).is_some(), "cm {} / {} missing", code, key);
                }
            }
        }
    }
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
    panel_gpu: "GPU",
    panel_memory: "Memory",
    panel_battery_health: "Battery health",
    panel_wear_label: "wear",
    panel_cycles_label: "cycles",
    panel_shared_memory_label: "shared",
    panel_unavailable: "unavailable",
    unit_gb: "GB",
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
    panel_sleep_guardian_blocked: "blocked",
    panel_sleep_activations: "activations",
    panel_sleep_saved_estimate: "est. saved",
    panel_sleep_estimate_unknown: "savings unknown",
    panel_sleep_no_sessions: "No completed sleep sessions measured yet.",
    panel_sleep_hibernate: "hibernate",
    panel_sleep_wake_power_mode: "power-mode timer",
    panel_sleep_wake_unknown: "unknown wake source",
    panel_sleep_lost: "lost",
    panel_sleep_no_measured_drop: "no measured drop",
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
    settings_section_hardware: "Hardware",
    settings_section_devices: "Devices",

    settings_hw_intro: "Direct hardware control is performed by the privileged power-mode-hw service through a signed driver. Everything here is verified by readback and fails closed; unsupported machines simply report it.",
    settings_hw_service_unreachable: "hardware service is unreachable — telemetry and controls are inactive. The service is installed and started separately, elevated.",
    settings_hw_service_present: "hardware service connected",
    settings_hw_fan_header: "Fan control",
    settings_hw_fan_warning: "Manual fan control bypasses the automatic EC curve. If the service or system hangs, the fan can remain in its last state, including off; critical suspend or sudden power loss may leave no time to return to automatic. CPU throttling reduces the risk but does not replace the fan. Do not run parallel fan/EC tools, and do not disable the recovery service.",
    settings_hw_fan_state_label: "State",
    settings_hw_fan_applying: "applying…",
    settings_hw_fan_applied: "applied",
    settings_hw_fan_failed: "failed",
    fan_mode_auto: "Auto (firmware)",
    fan_mode_quiet: "Quiet",
    fan_mode_balanced: "Balanced",
    fan_mode_performance: "Performance",
    settings_hw_recovery_button: "Supervised recovery",
    settings_hw_recovery_confirm_hint: "Clears foreign or unknown manual fan ownership. Confirm only if no other fan-control tool is active.",
    settings_hw_recovery_armed: "Click again within 5 s to confirm recovery",
    settings_hw_recovery_done: "recovery finished",
    settings_hw_service_header: "Hardware service",
    settings_hw_deploy_button: "Install and start service",
    settings_hw_remove_button: "Remove service",
    settings_hw_deploy_consent: "One elevation prompt installs and starts the privileged service. It owns all hardware writes, restores everything on shutdown, and can be removed here at any time.",
    settings_hw_remove_consent: "One elevation prompt stops and uninstalls the service. Hardware is returned to automatic/stock first; ownership evidence under ProgramData is preserved for honest recovery.",
    settings_hw_working: "working — approve the elevation prompt…",
    settings_hw_controls_inactive: "Controls are inactive because the service is unreachable. Deploy it above; monitoring continues wherever read-only access works.",
    settings_hw_binary_missing: "power-mode-hw.exe was not found next to power-mode — the installation is incomplete, so hardware control is unavailable.",
    settings_hw_fan_contention: "Manual control holds while the platform allows it. If firmware or another tool reasserts the fan, power-mode releases immediately and reports instead of fighting — re-engaging is safe.",
    settings_hw_ts_conflict: "ThrottleStop is running: power-limit writes are refused until it is closed or its power-limit control is disabled.",
    settings_hw_rapl_reset_stock: "Reset machine limits to stock now",
    settings_hw_rapl_defaults: "defaults",
    settings_hw_rapl_header: "CPU power limits (RAPL)",
    settings_hw_rapl_enable: "Apply per-mode power limits when switching modes",
    settings_hw_rapl_note: "Limits are verified by readback and restored to stock on service shutdown. Writes are refused while ThrottleStop is running.",
    settings_hw_rapl_pl1: "PL1 sustained",
    settings_hw_rapl_pl2: "PL2 burst",
    settings_hw_rapl_tau1: "PL1 window",
    settings_hw_rapl_tau2: "PL2 window",
    settings_hw_unit_watt: "W",
    settings_hw_unit_ms: "ms",
    panel_hw_cpu_package: "CPU package",
    panel_hw_fan_label: "fan",
    unit_rpm: "rpm",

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
    settings_sleep_weighted_average: "Weighted drain",
    settings_sleep_included_sessions: "included sessions",
    settings_sleep_no_measured_drop: "unchanged endpoints",
    settings_sleep_quantization_note: "Unchanged capacity endpoints are quantization-limited evidence; they do not prove zero drain.",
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
    sleep_blocker_rtcwake_ac_blocked: "the current power scheme does not allow ordinary wake timers while plugged in",
    sleep_blocker_rtcwake_dc_blocked: "the current power scheme does not allow ordinary wake timers on battery",
    sleep_blocker_rtcwake_ac_unknown: "the current scheme's plugged-in wake-timer policy could not be read",
    sleep_blocker_rtcwake_dc_unknown: "the current scheme's battery wake-timer policy could not be read",
    settings_sleep_capabilities_header: "Detected sleep capabilities",
    settings_sleep_probe_errors: "Some capability probes failed; unknowns are not proof of absence:",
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
    settings_sleep_fast_startup_policy: "The administrator policy \"Require use of fast startup\" is enabled. power-mode will not pretend that writing the local value can turn Fast Startup off; an existing backup can still restore that local value exactly.",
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
    settings_sleep_event_import_unavailable: "Power-Troubleshooter history import is unavailable; the existing live journal is still shown",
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
    settings_display_battery_details: "Battery capacity, wear and cycle count",
    settings_display_gpu: "GPU load and shared memory",
    settings_display_memory: "Memory usage",
    settings_display_effective_state: "Effective state in the panel header",
    settings_display_hardware: "CPU package and fan (hardware service)",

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
    status_sleep_guardian_backup_save_failed: "Sleep guardian could not persist the wake-timer backup; schemes left untouched",
    status_sleep_remediation_in_progress: "Sleep remediation is already in progress",
    status_sleep_remediation_completed: "Sleep remediation completed",
    status_sleep_remediation_rollback_completed: "Sleep remediation rollback completed",
    status_sleep_remediation_failed: "Sleep remediation failed",
    status_sleep_remediation_start_failed: "Sleep remediation could not start",
    status_sleep_remediation_backup_save_failed: "the original-state backup could not be saved, so the write was refused",
    status_detailed_report_in_progress: "Detailed sleep report is already being generated",
    status_detailed_report_generated: "Detailed sleep report generated",
    status_detailed_report_failed: "Detailed sleep report failed",

    settings_devices_intro: "Live view of this machine's devices: what works, what is broken after a clean install, and where each driver officially comes from. Nothing is downloaded or installed here — power-mode navigates and diagnoses, installation stays with you and Windows.",
    settings_devices_scanning: "Scanning devices…",
    settings_devices_enriching: "loading driver details…",
    settings_devices_rescan: "Rescan",
    settings_devices_summary: "{total} devices · {problems} with problems · {disabled} disabled · {phantom} not present",
    settings_devices_problems_header: "Problem devices",
    settings_devices_no_problems: "No device reports a driver problem.",
    settings_devices_disabled_header: "Disabled devices (usually intentional)",
    settings_devices_expected_header: "Expected MiniBook X hardware",
    settings_devices_role_notfound: "not found",
    settings_devices_role_working: "working",
    settings_devices_role_problem: "problem",
    settings_devices_role_disabled: "disabled",
    settings_devices_driver_line: "driver {ver} · {date} · {provider}",
    settings_devices_no_driver_service: "no driver attached — the classic missing-driver shape",
    settings_devices_export: "Export report",
    settings_devices_export_done: "Report written to {path}",
    settings_devices_export_failed: "Export failed: {error}",
    settings_devices_scan_failed: "Scan failed: {error}",
    settings_devices_unsupported: "Device health scanning is Windows-specific (WMI/PnP). On Linux use the distribution's own mature tooling — duplicating it is not this product's value.",
    settings_devices_source_link: "official source",
    settings_devices_exporting: "exporting…",
    settings_devices_order_header: "Install order for a clean setup",
    settings_devices_order_body: "If you already downloaded official driver packages yourself, install in this order — dependencies flow downward: 1. Intel Chipset INF → 2. Intel Serial IO (touchpad/touchscreen/sensors live behind it) → 3. Intel graphics → 4. Intel SST audio bus, then Realtek codec → 5. Intel Wi-Fi + Bluetooth → 6. G-sensor (MEMSIC/Bosch) → 7. Dynamic Tuning (DTT). Reboot between steps when asked. Never install unsigned repacks from file hosters: touchscreen revisions differ and wrong packs have caused irreversible damage.",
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
    panel_gpu: "ГП",
    panel_memory: "Память",
    panel_battery_health: "Состояние батареи",
    panel_wear_label: "износ",
    panel_cycles_label: "циклы",
    panel_shared_memory_label: "общая",
    panel_unavailable: "нет данных",
    unit_gb: "ГБ",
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
    panel_sleep_guardian_blocked: "заблокирован",
    panel_sleep_activations: "срабатываний",
    panel_sleep_saved_estimate: "оценка сэкономлено",
    panel_sleep_estimate_unknown: "экономия неизвестна",
    panel_sleep_no_sessions: "Завершённые сессии сна ещё не измерены.",
    panel_sleep_hibernate: "гибернация",
    panel_sleep_wake_power_mode: "таймер power-mode",
    panel_sleep_wake_unknown: "источник пробуждения неизвестен",
    panel_sleep_lost: "потеряно",
    panel_sleep_no_measured_drop: "нет измеримой потери",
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
    settings_section_hardware: "Оборудование",
    settings_section_devices: "Устройства",

    settings_hw_intro: "Прямое управление оборудованием выполняет привилегированная служба power-mode-hw через подписанный драйвер. Все записи проверяются чтением и завершаются безопасно; на неподдерживаемых машинах честно сообщается об этом.",
    settings_hw_service_unreachable: "служба оборудования недоступна — телеметрия и управление неактивны. Служба устанавливается и запускается отдельно, с повышением прав.",
    settings_hw_service_present: "служба оборудования подключена",
    settings_hw_fan_header: "Управление вентилятором",
    settings_hw_fan_warning: "Ручное управление вентилятором обходит автоматическую кривую EC. Если служба или система зависнет, вентилятор может остаться в последнем состоянии, включая выключенное; critical suspend или внезапная потеря питания также может не оставить времени на возврат в автоматический режим. Троттлинг ЦП снижает риск, но не заменяет вентилятор. Не запускайте параллельные утилиты управления вентилятором/EC и не отключайте службу восстановления.",
    settings_hw_fan_state_label: "Состояние",
    settings_hw_fan_applying: "применяется…",
    settings_hw_fan_applied: "применено",
    settings_hw_fan_failed: "ошибка",
    fan_mode_auto: "Авто (прошивка)",
    fan_mode_quiet: "Тихий",
    fan_mode_balanced: "Сбалансированный",
    fan_mode_performance: "Производительный",
    settings_hw_recovery_button: "Контролируемое восстановление",
    settings_hw_recovery_confirm_hint: "Снимает чужое или неизвестное ручное управление вентилятором. Подтверждайте, только если никакая другая утилита управления вентилятором не активна.",
    settings_hw_recovery_armed: "Нажмите ещё раз в течение 5 с для подтверждения",
    settings_hw_recovery_done: "восстановление завершено",
    settings_hw_service_header: "Служба управления оборудованием",
    settings_hw_deploy_button: "Установить и запустить службу",
    settings_hw_remove_button: "Удалить службу",
    settings_hw_deploy_consent: "Один запрос повышения прав установит и запустит привилегированную службу. Она владеет всеми записями в оборудование, восстанавливает всё при остановке и может быть удалена здесь в любой момент.",
    settings_hw_remove_consent: "Один запрос повышения прав остановит и удалит службу. Оборудование сначала возвращается в автоматический/стоковый режим; данные о владении в ProgramData сохраняются для честного восстановления.",
    settings_hw_working: "выполняется — подтвердите запрос повышения прав…",
    settings_hw_controls_inactive: "Управление неактивно: служба недоступна. Установите её выше; мониторинг работает везде, где возможен доступ только на чтение.",
    settings_hw_binary_missing: "power-mode-hw.exe не найден рядом с power-mode — установка неполная, управление оборудованием недоступно.",
    settings_hw_fan_contention: "Ручное управление держится, пока платформа позволяет. Если прошивка или другой инструмент перехватывает вентилятор, power-mode немедленно отпускает управление и сообщает, а не борется — повторное включение безопасно.",
    settings_hw_ts_conflict: "Запущен ThrottleStop: запись лимитов мощности отклоняется, пока он не закрыт или его управление лимитами не отключено.",
    settings_hw_rapl_reset_stock: "Вернуть стоковые лимиты машины",
    settings_hw_rapl_defaults: "по умолчанию",
    settings_hw_rapl_header: "Лимиты мощности ЦП (RAPL)",
    settings_hw_rapl_enable: "Применять лимиты мощности при переключении режимов",
    settings_hw_rapl_note: "Лимиты проверяются чтением и восстанавливаются к стоковым при остановке службы. Запись отклоняется, пока запущен ThrottleStop.",
    settings_hw_rapl_pl1: "PL1 длительный",
    settings_hw_rapl_pl2: "PL2 кратковременный",
    settings_hw_rapl_tau1: "Окно PL1",
    settings_hw_rapl_tau2: "Окно PL2",
    settings_hw_unit_watt: "Вт",
    settings_hw_unit_ms: "мс",
    panel_hw_cpu_package: "CPU package",
    panel_hw_fan_label: "вентилятор",
    unit_rpm: "об/мин",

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
    settings_sleep_weighted_average: "Взвешенный разряд",
    settings_sleep_included_sessions: "учтённые сессии",
    settings_sleep_no_measured_drop: "неизменные отсчёты",
    settings_sleep_quantization_note: "Неизменные значения ёмкости ограничены квантованием датчика; они не доказывают нулевой разряд.",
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
    sleep_blocker_rtcwake_ac_blocked: "текущая схема питания не разрешает обычные таймеры пробуждения от сети",
    sleep_blocker_rtcwake_dc_blocked: "текущая схема питания не разрешает обычные таймеры пробуждения от батареи",
    sleep_blocker_rtcwake_ac_unknown: "не удалось прочитать политику таймеров пробуждения от сети для текущей схемы",
    sleep_blocker_rtcwake_dc_unknown: "не удалось прочитать политику таймеров пробуждения от батареи для текущей схемы",
    settings_sleep_capabilities_header: "Обнаруженные возможности сна",
    settings_sleep_probe_errors: "Часть проверок возможностей завершилась ошибкой; неизвестное состояние не доказывает отсутствие функции:",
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
    settings_sleep_fast_startup_policy: "Включена административная политика «Требовать использование быстрого запуска». power-mode не будет делать вид, что запись локального значения может отключить быстрый запуск; существующая резервная копия по-прежнему может точно восстановить локальное значение.",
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
    settings_sleep_event_import_unavailable: "Импорт истории Power-Troubleshooter недоступен; показан существующий живой журнал",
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
    settings_display_battery_details: "Ёмкость, износ и циклы батареи",
    settings_display_gpu: "Загрузка ГП и общая память",
    settings_display_memory: "Использование памяти",
    settings_display_effective_state: "Эффективное состояние в заголовке панели",
    settings_display_hardware: "CPU package и вентилятор (служба оборудования)",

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
    status_sleep_guardian_backup_save_failed: "Страж сна не смог сохранить резервную копию таймеров; схемы не изменены",
    status_sleep_remediation_in_progress: "Исправление параметров сна уже выполняется",
    status_sleep_remediation_completed: "Исправление параметров сна завершено",
    status_sleep_remediation_rollback_completed: "Откат исправления параметров сна завершён",
    status_sleep_remediation_failed: "Исправление параметров сна не выполнено",
    status_sleep_remediation_start_failed: "Не удалось запустить исправление параметров сна",
    status_sleep_remediation_backup_save_failed: "не удалось сохранить резервную копию исходного состояния, поэтому запись отменена",
    status_detailed_report_in_progress: "Подробный отчёт о сне уже создаётся",
    status_detailed_report_generated: "Подробный отчёт о сне создан",
    status_detailed_report_failed: "Не удалось создать подробный отчёт о сне",

    settings_devices_intro: "Живое состояние устройств этой машины: что работает, что сломано после чистой установки и откуда официально берётся каждый драйвер. Здесь ничего не скачивается и не устанавливается — power-mode навигатор и диагност, установка остаётся за вами и Windows.",
    settings_devices_scanning: "Сканирование устройств…",
    settings_devices_enriching: "загрузка сведений о драйверах…",
    settings_devices_rescan: "Повторить",
    settings_devices_summary: "Устройств: {total} · с проблемами: {problems} · отключено: {disabled} · отсутствуют: {phantom}",
    settings_devices_problems_header: "Проблемные устройства",
    settings_devices_no_problems: "Ни одно устройство не сообщает о проблеме с драйвером.",
    settings_devices_disabled_header: "Отключённые устройства (обычно намеренно)",
    settings_devices_expected_header: "Ожидаемое оборудование MiniBook X",
    settings_devices_role_notfound: "не найдено",
    settings_devices_role_working: "работает",
    settings_devices_role_problem: "проблема",
    settings_devices_role_disabled: "отключено",
    settings_devices_driver_line: "драйвер {ver} · {date} · {provider}",
    settings_devices_no_driver_service: "драйвер не привязан — классическая картина отсутствующего драйвера",
    settings_devices_export: "Экспорт отчёта",
    settings_devices_export_done: "Отчёт записан в {path}",
    settings_devices_export_failed: "Ошибка экспорта: {error}",
    settings_devices_scan_failed: "Ошибка сканирования: {error}",
    settings_devices_unsupported: "Диагностика устройств — специфична для Windows (WMI/PnP). В Linux используйте зрелые штатные инструменты дистрибутива — дублирование не является ценностью этого продукта.",
    settings_devices_source_link: "официальный источник",
    settings_devices_exporting: "экспорт…",
    settings_devices_order_header: "Порядок установки после чистой системы",
    settings_devices_order_body: "Если вы уже сами скачали официальные пакеты драйверов, устанавливайте в этом порядке — зависимости идут сверху вниз: 1. Intel Chipset INF → 2. Intel Serial IO (тачпад/тачскрин/сенсоры живут за ним) → 3. Графика Intel → 4. Аудиошина Intel SST, затем кодек Realtek → 5. Intel Wi-Fi + Bluetooth → 6. G-сенсор (MEMSIC/Bosch) → 7. Dynamic Tuning (DTT). Перезагружайтесь между шагами, когда просят. Никогда не ставьте неподписанные перепаковки с файлохостингов: ревизии тачскринов различаются, и чужие пакеты уже наносили необратимый урон.",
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
