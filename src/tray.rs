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

/// Effective shell identity. Release builds always use the fixed product GUID.
/// Debug builds accept a hex override strictly as a development/validation
/// hook so a dev instance can coexist with an installed production instance
/// without fighting over the same shell registration; the override is ignored
/// entirely in release binaries.
pub(crate) fn effective_tray_icon_guid() -> u128 {
    #[cfg(debug_assertions)]
    {
        if let Ok(text) = std::env::var("MINIBOOK_TOOLKIT_TRAY_GUID") {
            let hex = text
                .trim()
                .trim_start_matches("0x")
                .trim_start_matches("0X");
            if let Ok(value) = u128::from_str_radix(hex, 16) {
                return value;
            }
        }
    }
    TRAY_ICON_GUID
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum TrayCommand {
    SetMode(Mode),
    RefreshMode,
    /// Left click on the tray icon toggles the flyout panel (round-6 primary
    /// UX surface, replacing the click-to-refresh pattern).
    TogglePanel,
    ClosePanel,
    ToggleWidget,
    ShowWidget,
    OpenSettings,
    ToggleAutostart,
    ToggleAgentMode,
    ToggleKeepScreenOn,
    DisplayOffNow,
    SetPowerButtonAction(PowerButtonAction),
    ConfigureThrottleStop,
    OpenConfig,
    /// Right button pressed on the tray icon: the native menu is about to
    /// open. Triggers the focus-restoration watcher.
    TrayRightClick,
    /// Physical pixel rect of the tray icon as delivered with the click
    /// event â€” fallback anchor for the panel.
    TrayLeftClickRect { x: f64, y: f64, w: f64, h: f64 },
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
        let settings_menu = Submenu::new(strings.settings_title, true);
        settings_menu
            .append(&open_settings_item)
            .map_err(|err| format!("build settings menu: {err}"))?;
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
            &eco_item as &dyn tray_icon::menu::IsMenuItem,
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
        let tooltip = match mode {
            Some(mode) => format!("minibook-toolkit â€” {mode}"),
            None => format!("minibook-toolkit â€” {}", strings.mode_custom),
        };
        let tray = TrayIconBuilder::new()
            .with_menu(Box::new(self.menu))
            .with_tooltip(tooltip)
            .with_icon(self.icon)
            // Round-6 interaction model: LEFT click owns the flyout panel, so
            // the native menu must NOT open on left clicks. tray-icon defaults
            // `menu_on_left_click` to true â€” with it, every left click entered
            // the modal TrackPopupMenu nested loop and the panel never stood
            // a chance (measured in round-6 validation: popup window #32768
            // appeared instead of the panel, focus stranding on the invisible
            // tray window). The right-click menu is unaffected and remains the
            // power-user fallback.
            .with_menu_on_left_click(false)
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

    /// Delete+add cycle of the tray registration. On Windows this is required
    /// even for mode refreshes (see `update_mode`); on every platform it is
    /// the only correct way to rebuild menu item strings after a language
    /// change, because the shell/tray protocol has no string-update path.
    /// Uses only platform-neutral machinery, so it is compiled everywhere â€”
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
            Some(mode) => format!("minibook-toolkit â€” {mode}"),
            None => format!("minibook-toolkit â€” {}", strings.mode_custom),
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
    install_event_handlers(egui_ctx, command_sender);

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
                button: MouseButton::Left,
                button_state,
                rect,
                position,
                ..
            } => {
                if let Ok(sender) = tray_sender.lock() {
                    let _ = sender.send(TrayCommand::TrayLeftClickRect {
                        x: rect.position.x,
                        y: rect.position.y,
                        w: rect.size.width as f64,
                        h: rect.size.height as f64,
                    });
                    let _ = position;
                }
                // tray-icon raises `Click` for BOTH WM_LBUTTONDOWN and
                // WM_LBUTTONUP â€” acting on both toggles the panel open and
                // instantly closed within a single physical click. Measured
                // in round-6 validation: the anchor was resolved and then the
                // panel was gone before its first frame. Windows tray
                // convention is to react on mouse-up, so exactly one toggle
                // per physical click survives.
                if button_state == MouseButtonState::Up {
                    Some(TrayCommand::TogglePanel)
                } else {
                    None
                }
            }
            TrayIconEvent::Click {
                button: MouseButton::Right,
                button_state,
                ..
            } => {
                // Same down/up double-event shape as the left click: one
                // focus watcher per physical click, not two.
                if button_state == MouseButtonState::Up {
                    Some(TrayCommand::TrayRightClick)
                } else {
                    None
                }
            }
            TrayIconEvent::DoubleClick {
                button: MouseButton::Left,
                ..
            } => Some(TrayCommand::ShowWidget),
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
