use crate::i18n::{strings, Lang};
use crate::icon_render::render_mode_icon;
use crate::mode::Mode;
use crate::power_button::PowerButtonAction;
use std::sync::{mpsc, Arc, Mutex};
use tray_icon::menu::{CheckMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem, Submenu};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

/// Fixed per-application tray identity. It is not a secret or machine-specific
/// value. The Windows shell keys the user's notification-area promotion setting
/// on this GUID, so it must remain stable across versions of the application
/// and across the icon re-creations described below.
pub(crate) const TRAY_ICON_GUID: u128 = 0x6a6e39f4a3a947f2b74a8d7680bb51d1;

/// Shared identity for validation instances. Windows GUID registration is not
/// merely per-process: a second live process cannot add the same GUID, and the
/// shell also binds registration state to the registering binary path. A
/// validation instance beside production must therefore never default to the
/// production identity. This fixed validation-only GUID keeps ordinary
/// validation isolated in every build flavor; parallel validation instances
/// still need the explicit override below.
const VALIDATION_TRAY_ICON_GUID: u128 = 0x5f0d3a1c9b2e48f0a6c7d8e9f0a1b2c3;

fn parse_tray_guid_override(text: &str) -> Option<u128> {
    let hex = text
        .trim()
        .trim_start_matches("0x")
        .trim_start_matches("0X");
    u128::from_str_radix(hex, 16).ok()
}

/// Effective shell identity. Production always uses the fixed product GUID.
/// Validation safe mode uses the separate validation GUID in release binaries
/// too: release-shaped validation is exactly the path that otherwise runs
/// beside production and can steal the production shell registration. The hex
/// override remains available to every validation flavor for the rare
/// multi-validation case, and to debug development launches as before; it is
/// ignored in release production binaries.
pub(crate) fn effective_tray_icon_guid() -> u128 {
    let override_value = std::env::var("MINIBOOK_TOOLKIT_TRAY_GUID")
        .ok()
        .and_then(|text| parse_tray_guid_override(&text));
    #[cfg(debug_assertions)]
    if let Some(value) = override_value {
        return value;
    }
    if crate::config::validation_safe_mode() {
        if let Some(value) = override_value {
            return value;
        }
        return VALIDATION_TRAY_ICON_GUID;
    }
    TRAY_ICON_GUID
}

/// Best-effort removal of a previous shell registration before the first add.
///
/// Windows keys a GUID-registered notification icon by the GUID rather than by
/// the current `(hwnd, uID)` pair. Upstream Windows-shell practitioners report
/// that a crash/restart can leave the previous registration attached to the
/// dead process, in which case a plain re-add fails until that registration is
/// deleted. That is not the only possible failure — a live second process or
/// a transiently refusing shell can also make the add fail — so this cleanup
/// is deliberately paired with the bounded recovery worker below rather than
/// treated as a complete explanation.
///
/// The normal production path is protected by the single-instance mutex before
/// it reaches this point, so deleting the fixed GUID here cannot remove a live
/// production peer's icon. Validation safe mode is the deliberate
/// multi-instance exception and must not perform this cleanup.
#[cfg(windows)]
fn predelete_stale_shell_registration(guid: u128) {
    if crate::config::validation_safe_mode() {
        return;
    }
    use windows::Win32::UI::Shell::{Shell_NotifyIconW, NIF_GUID, NIM_DELETE, NOTIFYICONDATAW};

    let data = NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
        uFlags: NIF_GUID,
        guidItem: windows::core::GUID::from_u128(guid),
        ..Default::default()
    };
    let removed = unsafe { Shell_NotifyIconW(NIM_DELETE, &data) }.as_bool();
    if removed {
        crate::logging::log_line("tray startup: removed stale shell registration before re-add");
    }
}

/// Whether the shell can currently locate a registration for this GUID. The
/// API intentionally does not expose ownership. Production relies on the
/// single-instance mutex plus validation-GUID separation; validation recovery
/// is disabled because ownership would be ambiguous there.
#[cfg(windows)]
pub(crate) fn shell_registration_present(guid: u128) -> bool {
    use windows::Win32::UI::Shell::{Shell_NotifyIconGetRect, NOTIFYICONIDENTIFIER};

    let data = NOTIFYICONIDENTIFIER {
        cbSize: std::mem::size_of::<NOTIFYICONIDENTIFIER>() as u32,
        guidItem: windows::core::GUID::from_u128(guid),
        ..Default::default()
    };
    unsafe { Shell_NotifyIconGetRect(&data) }.is_ok()
}

/// Bounded recovery cadence after a missing initial registration. The first
/// probes catch the common Explorer-not-ready/transient shell window quickly;
/// the later sparse probes cover a shell that stays unhealthy through early
/// startup without creating a permanent high-frequency poller. Total runtime
/// is bounded at about ninety minutes. Explorer restart recovery remains event
/// driven through the tray-icon crate's `TaskbarCreated` handler.
#[cfg(windows)]
const REGISTRATION_RECOVERY_DELAYS_SECS: [u64; 12] =
    [1, 3, 8, 15, 30, 60, 120, 300, 600, 900, 1800, 1800];

#[cfg(windows)]
fn spawn_registration_recovery(
    egui_ctx: eframe::egui::Context,
    command_sender: mpsc::Sender<TrayCommand>,
    guid: u128,
) {
    if crate::config::validation_safe_mode() {
        return;
    }
    let spawn_result = std::thread::Builder::new()
        .name("minibook-toolkit-tray-recovery".to_owned())
        .spawn(move || {
            for delay_secs in REGISTRATION_RECOVERY_DELAYS_SECS {
                std::thread::sleep(std::time::Duration::from_secs(delay_secs));
                if shell_registration_present(guid) {
                    return;
                }
                crate::logging::log_line(
                    "tray shell registration missing; requesting registration rebuild",
                );
                if command_sender
                    .send(TrayCommand::RecoverRegistration)
                    .is_err()
                {
                    return;
                }
                egui_ctx.request_repaint();
            }
            crate::logging::log_line(
                "tray shell registration recovery exhausted; tray icon remains unavailable",
            );
        });
    if let Err(err) = spawn_result {
        crate::logging::log_line(&format!("tray recovery worker spawn failed: {err}"));
    }
}

/// Physical Shift state at the instant of the tray click. egui/winit modifier
/// state is unreliable here because the click is delivered to the shell's tray
/// icon while another application usually owns keyboard focus.
#[cfg(windows)]
fn shift_pressed() -> bool {
    #[link(name = "user32")]
    extern "system" {
        fn GetAsyncKeyState(key: i32) -> i16;
    }
    const VK_SHIFT: i32 = 0x10;
    unsafe { (GetAsyncKeyState(VK_SHIFT) as u16) & 0x8000 != 0 }
}

#[cfg(not(windows))]
fn shift_pressed() -> bool {
    false
}

/// The click-to-command policy in one pure function so the interaction model
/// is testable without registering a real shell tray icon. Mouse-down is
/// deliberately ignored: tray-icon reports both down and up, and acting on
/// both would toggle surfaces twice within one physical click.
fn click_command(
    button: MouseButton,
    state: MouseButtonState,
    shift: bool,
) -> Option<TrayCommand> {
    if state != MouseButtonState::Up {
        return None;
    }
    match button {
        MouseButton::Left => Some(TrayCommand::OpenSettings),
        MouseButton::Right if shift => Some(TrayCommand::OpenNativeMenu),
        MouseButton::Right => Some(TrayCommand::TogglePanel),
        _ => None,
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum TrayCommand {
    SetMode(Mode),
    RefreshMode,
    /// Right click on the tray icon toggles the flyout quick-controls panel.
    TogglePanel,
    ClosePanel,
    ToggleWidget,
    /// Left click opens/focuses the main control-center window directly.
    OpenSettings,
    /// Shift+right-click and the panel-render fallback open the native menu.
    OpenNativeMenu,
    ToggleAutostart,
    ToggleAgentMode,
    ToggleKeepScreenOn,
    DisplayOffNow,
    SetPowerButtonAction(PowerButtonAction),
    ConfigureThrottleStop,
    OpenConfig,
    /// Physical pixel rect of the tray icon as delivered with either click
    /// event — fallback anchor for the panel and tray-monitor selection.
    TrayClickRect { x: f64, y: f64, w: f64, h: f64 },
    /// Internal recovery-worker request after the shell reports no registration.
    /// Never represented in a menu.
    RecoverRegistration,
    About,
    Exit,
}

/// Menu items, the native menu and the rendered icon: everything needed for a
/// tray icon except the registered tray icon itself. Construction performs no
/// shell registration, so it can fail before the existing tray state is
/// touched.
struct PreparedTray {
    menu: Menu,
    eco_item: CheckMenuItem,
    normal_item: CheckMenuItem,
    max_item: CheckMenuItem,
    agent_item: CheckMenuItem,
    screen_item: CheckMenuItem,
    widget_item: CheckMenuItem,
    autostart_item: CheckMenuItem,
    power_button_items: [CheckMenuItem; 6],
    power_button_menu: Submenu,
    throttlestop_item: MenuItem,
    settings_menu: Submenu,
    icon: Icon,
}

/// A fully constructed tray registration: the icon itself plus every menu
/// object that must stay alive for the menu to keep working.
struct TrayParts {
    // Keep the whole menu tree alive explicitly. On some backends menu objects
    // are reference-counted platform resources rather than plain values.
    #[allow(dead_code)]
    tray: TrayIcon,
    #[allow(dead_code)]
    eco_item: CheckMenuItem,
    #[allow(dead_code)]
    normal_item: CheckMenuItem,
    #[allow(dead_code)]
    max_item: CheckMenuItem,
    agent_item: CheckMenuItem,
    screen_item: CheckMenuItem,
    widget_item: CheckMenuItem,
    autostart_item: CheckMenuItem,
    power_button_items: [CheckMenuItem; 6],
    #[allow(dead_code)]
    power_button_menu: Submenu,
    #[allow(dead_code)]
    throttlestop_item: MenuItem,
    #[allow(dead_code)]
    settings_menu: Submenu,
}

impl PreparedTray {
    fn build(
        mode: Option<Mode>,
        widget_visible: bool,
        autostart_enabled: bool,
        agent_mode: bool,
        keep_screen_on: bool,
        power_button_action: PowerButtonAction,
        lang: Lang,
    ) -> Result<Self, String> {
        let strings = strings(lang);
        let menu = Menu::new();
        let eco_item = CheckMenuItem::with_id(
            "mode.eco",
            strings.mode_eco,
            true,
            mode == Some(Mode::Eco),
            None,
        );
        let normal_item = CheckMenuItem::with_id(
            "mode.normal",
            strings.mode_normal,
            true,
            mode == Some(Mode::Normal),
            None,
        );
        let max_item = CheckMenuItem::with_id(
            "mode.max",
            strings.mode_max,
            true,
            mode == Some(Mode::Max),
            None,
        );
        let agent_item = CheckMenuItem::with_id(
            "power.agent_mode",
            strings.menu_agent_mode,
            true,
            agent_mode,
            None,
        );
        let screen_item = CheckMenuItem::with_id(
            "power.keep_screen_on",
            strings.menu_keep_screen_on,
            true,
            keep_screen_on,
            None,
        );
        let display_off_item =
            MenuItem::with_id("power.display_off", strings.menu_display_off, true, None);
        let widget_item = CheckMenuItem::with_id(
            "widget.toggle",
            strings.menu_show_widget,
            true,
            widget_visible,
            None,
        );

        let autostart_item = CheckMenuItem::with_id(
            "settings.autostart",
            strings.settings_autostart,
            true,
            autostart_enabled,
            None,
        );
        let open_settings_item =
            MenuItem::with_id("settings.open_window", strings.menu_open_settings, true, None);
        let open_config_item =
            MenuItem::with_id("settings.open_config", strings.menu_open_config, true, None);
        let pb_labels: [(&str, PowerButtonAction); 6] = [
            (strings.pb_system_default, PowerButtonAction::SystemDefault),
            (strings.pb_do_nothing, PowerButtonAction::DoNothing),
            (strings.pb_display_off, PowerButtonAction::DisplayOff),
            (strings.pb_sleep, PowerButtonAction::Sleep),
            (strings.pb_hibernate, PowerButtonAction::Hibernate),
            (strings.pb_shut_down, PowerButtonAction::ShutDown),
        ];
        let power_button_items = PowerButtonAction::ALL.map(|action| {
            let label = pb_labels
                .iter()
                .find(|(_, a)| *a == action)
                .map(|(label, _)| *label)
                .unwrap_or(action.menu_label());
            CheckMenuItem::with_id(
                action.menu_id(),
                label,
                cfg!(windows),
                action == power_button_action,
                None,
            )
        });
        let power_button_menu = Submenu::new(strings.menu_power_button, cfg!(windows));
        for item in &power_button_items {
            power_button_menu
                .append(item)
                .map_err(|err| format!("build power button menu: {err}"))?;
        }
        let throttlestop_item = MenuItem::with_id(
            "settings.configure_throttlestop",
            strings.settings_ts_configure,
            cfg!(windows),
            None,
        );
        let settings_menu = Submenu::new(strings.menu_advanced_settings, true);
        settings_menu
            .append(&autostart_item)
            .map_err(|err| format!("build settings menu: {err}"))?;
        settings_menu
            .append(&power_button_menu)
            .map_err(|err| format!("build settings menu: {err}"))?;
        settings_menu
            .append(&throttlestop_item)
            .map_err(|err| format!("build settings menu: {err}"))?;
        settings_menu
            .append(&open_config_item)
            .map_err(|err| format!("build settings menu: {err}"))?;

        let about_item = MenuItem::with_id("app.about", strings.menu_about, true, None);
        let exit_item = MenuItem::with_id("app.exit", strings.menu_exit, true, None);

        for item in [
            &open_settings_item as &dyn tray_icon::menu::IsMenuItem,
            &PredefinedMenuItem::separator(),
            &eco_item,
            &normal_item,
            &max_item,
            &PredefinedMenuItem::separator(),
            &agent_item,
            &screen_item,
            &display_off_item,
            &PredefinedMenuItem::separator(),
            &widget_item,
            &settings_menu,
            &about_item,
            &PredefinedMenuItem::separator(),
            &exit_item,
        ] {
            menu.append(item)
                .map_err(|err| format!("build tray menu: {err}"))?;
        }

        // The neutral state iconizes honesty: no mode invented, a question
        // mark instead of a wrong colored glyph (validation defect D1).
        let rgba = render_mode_icon_opt(mode, 32);
        let icon =
            Icon::from_rgba(rgba, 32, 32).map_err(|err| format!("build tray icon: {err}"))?;

        Ok(Self {
            menu,
            eco_item,
            normal_item,
            max_item,
            agent_item,
            screen_item,
            widget_item,
            autostart_item,
            power_button_items,
            power_button_menu,
            throttlestop_item,
            settings_menu,
            icon,
        })
    }

    /// Register the tray icon in the shell notification area. The caller must
    /// ensure any previous registration with the same GUID is already gone:
    /// re-adding a duplicate GUID is not a defined operation.
    fn register(self, mode: Option<Mode>, lang: Lang) -> Result<TrayParts, String> {
        let strings = strings(lang);
        let mode_text = match mode {
            Some(mode) => mode.to_string(),
            None => strings.mode_custom.to_owned(),
        };
        let tooltip = format!(
            "MiniBook Toolkit — {mode_text}
{}",
            strings.tray_tooltip_hint
        );
        let tray = TrayIconBuilder::new()
            .with_menu(Box::new(self.menu))
            .with_tooltip(tooltip)
            .with_icon(self.icon)
            // Interaction model: LEFT click owns the main control center and
            // RIGHT click owns the custom quick-controls panel. Neither may
            // enter the native menu's modal TrackPopupMenu loop automatically.
            // tray-icon defaults `menu_on_left_click` to true — with it, every
            // left click historically entered that nested loop and custom UI
            // never stood a chance (measured in round-6 validation: popup
            // window #32768 appeared instead of the panel, focus stranding on
            // the invisible tray window). The native menu still exists as the
            // explicit Shift+right-click/render-fallback surface and is opened
            // manually through `show_native_menu`.
            .with_menu_on_left_click(false)
            .with_menu_on_right_click(false)
            // Fixed per-application identity, see TRAY_ICON_GUID.
            .with_guid(effective_tray_icon_guid())
            .build()
            .map_err(|err| format!("create tray icon: {err}"))?;
        Ok(TrayParts {
            tray,
            eco_item: self.eco_item,
            normal_item: self.normal_item,
            max_item: self.max_item,
            agent_item: self.agent_item,
            screen_item: self.screen_item,
            widget_item: self.widget_item,
            autostart_item: self.autostart_item,
            power_button_items: self.power_button_items,
            power_button_menu: self.power_button_menu,
            throttlestop_item: self.throttlestop_item,
            settings_menu: self.settings_menu,
        })
    }
}

pub struct TrayController {
    // None only transiently inside `recreate` while the old registration is
    // being replaced.
    parts: Option<TrayParts>,
    mode: Option<Mode>,
    lang: Lang,
    widget_visible: bool,
    autostart_enabled: bool,
    agent_mode: bool,
    keep_screen_on: bool,
    power_button_action: PowerButtonAction,
}

impl TrayController {
    /// Manually open the classic native menu at the tray icon. This is a
    /// modal nested Win32 message loop on Windows, so callers start the focus
    /// restoration watcher before invoking it. The menu remains deliberately
    /// available even though right-click now owns the custom panel: it is the
    /// rendering-independent fallback and the power-user surface.
    pub fn show_native_menu(&self) {
        if let Some(parts) = &self.parts {
            parts.tray.show_menu();
        }
    }

    /// Reflect `mode` in the tray: checked menu items, icon image and tooltip
    /// text. `None` is the honest custom/foreign-scheme state.
    ///
    /// On Windows this deliberately re-creates the tray icon instead of
    /// modifying it in place, for two independently verified reasons:
    ///
    /// 1. `tray-icon` up to and including 0.28.0 (latest published; unfixed in
    ///    the upstream `dev` branch) omits the mandatory `NIF_GUID` from the
    ///    `NIM_MODIFY` it sends for `set_tooltip`, so for a GUID-registered
    ///    icon the shell cannot match the icon and the call fails with
    ///    `E_FAIL (os error -2147467259)`. The tooltip never updates.
    /// 2. Even when the modification is delivered correctly (verified with a
    ///    direct `NIF_GUID` `NIM_MODIFY`, and equally with the classic non-GUID
    ///    update path), the Windows 11 26H2 XAML notification area concatenates
    ///    the previous and new tooltip texts in the icon's accessibility name
    ///    instead of replacing it. No `NIM_MODIFY`-based path can produce a
    ///    clean name on that shell. A delete+add cycle can: a re-created icon
    ///    is registered fresh and its accessibility name is exactly the new
    ///    tooltip.
    ///
    /// Re-creation is cheap, user-initiated mode switches are rare, and the
    /// fixed GUID preserves the shell's per-icon settings across the swap.
    /// Non-Windows platforms are unaffected by both defects and keep the
    /// lighter in-place update.
    pub fn update_mode(&mut self, mode: Option<Mode>) -> Result<(), String> {
        if mode == self.mode {
            return Ok(());
        }
        #[cfg(windows)]
        {
            self.recreate(mode)
        }
        #[cfg(not(windows))]
        {
            self.update_mode_in_place(mode)
        }
    }

    /// Rebuild the entire tray registration in a new UI language, preserving
    /// every checked state. Same mechanism as a mode refresh: the shell has
    /// no string-update path for menu items.
    pub fn rebuild_language(&mut self, lang: Lang, mode: Option<Mode>) {
        if lang == self.lang {
            return;
        }
        self.lang = lang;
        let _ = self.recreate(mode);
    }

    /// Rebuild after the startup registration probe found no shell-visible
    /// registration. `tray-icon` intentionally swallows the initial `NIM_ADD`
    /// result so applications can start before Explorer; that design needs an
    /// owner outside the crate when the transient shell window lasts longer
    /// than one startup. The caller performs the authoritative shell probe
    /// immediately before invoking this rebuild.
    pub fn recover_registration(&mut self) -> Result<(), String> {
        self.recreate(self.mode)
    }

    /// Delete+add cycle of the tray registration. On Windows this is required
    /// even for mode refreshes (see `update_mode`); on every platform it is
    /// the only correct way to rebuild menu item strings after a language
    /// change, because the shell/tray protocol has no string-update path.
    /// Uses only platform-neutral machinery, so it is compiled everywhere —
    /// the round-6 linux check caught the stale `#[cfg(windows)]` gate when
    /// `rebuild_language` started calling it unconditionally.
    fn recreate(&mut self, mode: Option<Mode>) -> Result<(), String> {
        // Build everything fallible first; the current registration is still
        // fully intact at this point.
        let prepared = PreparedTray::build(
            mode,
            self.widget_visible,
            self.autostart_enabled,
            self.agent_mode,
            self.keep_screen_on,
            self.power_button_action,
            self.lang,
        )?;
        // Remove the old registration before re-adding the same GUID. Taking
        // the parts out drops the tray icon, which issues NIM_DELETE.
        drop(self.parts.take());
        let parts = prepared.register(mode, self.lang)?;
        self.parts = Some(parts);
        self.mode = mode;
        Ok(())
    }

    #[cfg(not(windows))]
    fn update_mode_in_place(&mut self, mode: Option<Mode>) -> Result<(), String> {
        let parts = self.parts.as_mut().expect("tray parts present");
        parts.eco_item.set_checked(mode == Some(Mode::Eco));
        parts.normal_item.set_checked(mode == Some(Mode::Normal));
        parts.max_item.set_checked(mode == Some(Mode::Max));
        let rgba = render_mode_icon_opt(mode, 32);
        let icon =
            Icon::from_rgba(rgba, 32, 32).map_err(|err| format!("build tray icon: {err}"))?;
        parts
            .tray
            .set_icon(Some(icon))
            .map_err(|err| format!("update tray icon: {err}"))?;
        let strings = strings(self.lang);
        let tooltip = match mode {
            Some(mode) => format!("MiniBook Toolkit — {mode}"),
            None => format!("MiniBook Toolkit — {}", strings.mode_custom),
        };
        parts
            .tray
            .set_tooltip(Some(tooltip))
            .map_err(|err| format!("update tray tooltip: {err}"))?;
        self.mode = mode;
        Ok(())
    }

    pub fn update_widget_state(&mut self, visible: bool) {
        self.widget_visible = visible;
        if let Some(parts) = &self.parts {
            parts.widget_item.set_checked(visible);
        }
    }

    pub fn update_autostart_state(&mut self, enabled: bool) {
        self.autostart_enabled = enabled;
        if let Some(parts) = &self.parts {
            parts.autostart_item.set_checked(enabled);
        }
    }

    pub fn update_agent_mode_state(&mut self, enabled: bool) {
        self.agent_mode = enabled;
        if let Some(parts) = &self.parts {
            parts.agent_item.set_checked(enabled);
        }
    }

    pub fn update_keep_screen_on_state(&mut self, enabled: bool) {
        self.keep_screen_on = enabled;
        if let Some(parts) = &self.parts {
            parts.screen_item.set_checked(enabled);
        }
    }

    /// Update the power-button menu check state. `None` unchecks everything:
    /// since round 7 the branches are configurable independently in the
    /// settings window, and a divergent AC/battery pair has no honest
    /// representation in a single-action menu.
    pub fn update_power_button_action(&mut self, action: Option<PowerButtonAction>) {
        self.power_button_action = action.unwrap_or(PowerButtonAction::SystemDefault);
        if let Some(parts) = &self.parts {
            for (item, item_action) in parts
                .power_button_items
                .iter()
                .zip(PowerButtonAction::ALL.iter())
            {
                item.set_checked(Some(*item_action) == action);
            }
        }
    }
}

pub fn create_tray(
    egui_ctx: eframe::egui::Context,
    initial_mode: Option<Mode>,
    widget_visible: bool,
    autostart_enabled: bool,
    agent_mode: bool,
    keep_screen_on: bool,
    power_button_action: PowerButtonAction,
    lang: Lang,
    command_sender: mpsc::Sender<TrayCommand>,
) -> Result<TrayController, String> {
    install_event_handlers(egui_ctx.clone(), command_sender.clone());
    #[cfg(windows)]
    let shell_guid = effective_tray_icon_guid();
    #[cfg(windows)]
    predelete_stale_shell_registration(shell_guid);

    let prepared = PreparedTray::build(
        initial_mode,
        widget_visible,
        autostart_enabled,
        agent_mode,
        keep_screen_on,
        power_button_action,
        lang,
    )?;
    let parts = prepared.register(initial_mode, lang)?;
    #[cfg(windows)]
    spawn_registration_recovery(egui_ctx, command_sender, shell_guid);

    Ok(TrayController {
        parts: Some(parts),
        mode: initial_mode,
        lang,
        widget_visible,
        autostart_enabled,
        agent_mode,
        keep_screen_on,
        power_button_action,
    })
}

fn install_event_handlers(
    egui_ctx: eframe::egui::Context,
    command_sender: mpsc::Sender<TrayCommand>,
) {
    let shared_sender = Arc::new(Mutex::new(command_sender));

    let menu_sender = Arc::clone(&shared_sender);
    let menu_ctx = egui_ctx.clone();
    MenuEvent::set_event_handler(Some(Arc::new(move |event| {
        let power_button_action = PowerButtonAction::ALL
            .iter()
            .copied()
            .find(|action| event.id.as_ref() == action.menu_id());
        let command = if let Some(action) = power_button_action {
            Some(TrayCommand::SetPowerButtonAction(action))
        } else {
            match event.id.as_ref() {
                "mode.eco" => Some(TrayCommand::SetMode(Mode::Eco)),
                "mode.normal" => Some(TrayCommand::SetMode(Mode::Normal)),
                "mode.max" => Some(TrayCommand::SetMode(Mode::Max)),
                "widget.toggle" => Some(TrayCommand::ToggleWidget),
                "power.agent_mode" => Some(TrayCommand::ToggleAgentMode),
                "power.keep_screen_on" => Some(TrayCommand::ToggleKeepScreenOn),
                "power.display_off" => Some(TrayCommand::DisplayOffNow),
                "settings.autostart" => Some(TrayCommand::ToggleAutostart),
                "settings.configure_throttlestop" => Some(TrayCommand::ConfigureThrottleStop),
                "settings.open_window" => Some(TrayCommand::OpenSettings),
                "settings.open_config" => Some(TrayCommand::OpenConfig),
                "app.about" => Some(TrayCommand::About),
                "app.exit" => Some(TrayCommand::Exit),
                _ => None,
            }
        };
        if let Some(command) = command {
            if let Ok(sender) = menu_sender.lock() {
                let _ = sender.send(command);
            }
            menu_ctx.request_repaint();
        }
    })));

    let tray_sender = Arc::clone(&shared_sender);
    TrayIconEvent::set_event_handler(Some(move |event| {
        let command = match event {
            TrayIconEvent::Click {
                button,
                button_state,
                rect,
                position,
                ..
            } => {
                if matches!(button, MouseButton::Left | MouseButton::Right) {
                    if let Ok(sender) = tray_sender.lock() {
                        let _ = sender.send(TrayCommand::TrayClickRect {
                            x: rect.position.x,
                            y: rect.position.y,
                            w: rect.size.width as f64,
                            h: rect.size.height as f64,
                        });
                        let _ = position;
                    }
                }
                let shift = shift_pressed();
                if crate::config::validation_safe_mode() {
                    crate::logging::log_line(&format!(
                        "validation tray click: button={button:?} state={button_state:?} shift={shift}"
                    ));
                }
                click_command(button, button_state, shift)
            }
            // A double click is not a separate command: the two ordinary
            // left clicks already open/focus the control center, and treating
            // the gesture as a hidden widget shortcut would surprise users.
            _ => None,
        };
        if let Some(command) = command {
            if let Ok(sender) = tray_sender.lock() {
                let _ = sender.send(command);
            }
            egui_ctx.request_repaint();
        }
    }));
}

/// Icon rendering with honesty for the neutral state: exact modes get their
/// colored glyph, the unknown/custom state gets a neutral gear-dot icon so
/// the tray never lies about what the machine runs (validation defect D1).
fn render_mode_icon_opt(mode: Option<Mode>, size: u32) -> Vec<u8> {
    match mode {
        Some(mode) => render_mode_icon(mode, size),
        None => crate::icon_render::render_custom_icon(size),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tray_click_policy_opens_control_center_on_left_up() {
        assert_eq!(
            click_command(MouseButton::Left, MouseButtonState::Up, false),
            Some(TrayCommand::OpenSettings)
        );
        assert_eq!(
            click_command(MouseButton::Left, MouseButtonState::Up, true),
            Some(TrayCommand::OpenSettings)
        );
    }

    #[test]
    fn tray_click_policy_opens_panel_on_plain_right_up() {
        assert_eq!(
            click_command(MouseButton::Right, MouseButtonState::Up, false),
            Some(TrayCommand::TogglePanel)
        );
    }

    #[test]
    fn tray_click_policy_opens_native_menu_on_shift_right_up() {
        assert_eq!(
            click_command(MouseButton::Right, MouseButtonState::Up, true),
            Some(TrayCommand::OpenNativeMenu)
        );
    }

    #[test]
    fn tray_click_policy_ignores_mouse_down_double_events() {
        assert_eq!(
            click_command(MouseButton::Left, MouseButtonState::Down, false),
            None
        );
        assert_eq!(
            click_command(MouseButton::Right, MouseButtonState::Down, false),
            None
        );
    }

    #[test]
    fn validation_tray_identity_is_distinct_from_production() {
        assert_ne!(VALIDATION_TRAY_ICON_GUID, TRAY_ICON_GUID);
    }

    #[test]
    fn tray_guid_override_parser_accepts_hex_and_rejects_garbage() {
        assert_eq!(
            parse_tray_guid_override("0x6a6e39f4a3a947f2b74a8d7680bb51d1"),
            Some(TRAY_ICON_GUID)
        );
        assert_eq!(
            parse_tray_guid_override(" 5f0d3a1c9b2e48f0a6c7d8e9f0a1b2c3 "),
            Some(VALIDATION_TRAY_ICON_GUID)
        );
        assert_eq!(parse_tray_guid_override("not-a-guid"), None);
        assert_eq!(parse_tray_guid_override(""), None);
    }

    #[cfg(windows)]
    #[test]
    fn registration_recovery_backoff_is_early_sparse_and_bounded() {
        assert_eq!(REGISTRATION_RECOVERY_DELAYS_SECS[0], 1);
        assert!(REGISTRATION_RECOVERY_DELAYS_SECS
            .windows(2)
            .all(|pair| pair[1] >= pair[0]));
        let total: u64 = REGISTRATION_RECOVERY_DELAYS_SECS.iter().sum();
        assert!(total <= 2 * 60 * 60 + 60);
    }
}
