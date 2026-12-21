use crate::icon_render::render_mode_icon;
use crate::mode::Mode;
use crate::power_button::PowerButtonAction;
use std::sync::{mpsc, Arc, Mutex};
use tray_icon::menu::{CheckMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem, Submenu};
use tray_icon::{Icon, MouseButton, TrayIcon, TrayIconBuilder, TrayIconEvent};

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
fn effective_tray_icon_guid() -> u128 {
    #[cfg(debug_assertions)]
    {
        if let Ok(text) = std::env::var("POWER_MODE_TRAY_GUID") {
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayCommand {
    SetMode(Mode),
    RefreshMode,
    ToggleWidget,
    ShowWidget,
    ToggleAutostart,
    ToggleAgentMode,
    ToggleKeepScreenOn,
    DisplayOffNow,
    SetPowerButtonAction(PowerButtonAction),
    ConfigureThrottleStop,
    OpenConfig,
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
    power_button_items: [CheckMenuItem; 5],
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
    power_button_items: [CheckMenuItem; 5],
    #[allow(dead_code)]
    power_button_menu: Submenu,
    #[allow(dead_code)]
    throttlestop_item: MenuItem,
    #[allow(dead_code)]
    settings_menu: Submenu,
}

impl PreparedTray {
    fn build(
        mode: Mode,
        widget_visible: bool,
        autostart_enabled: bool,
        agent_mode: bool,
        keep_screen_on: bool,
        power_button_action: PowerButtonAction,
    ) -> Result<Self, String> {
        let menu = Menu::new();
        let eco_item = CheckMenuItem::with_id(
            "mode.eco",
            Mode::Eco.menu_hint(),
            true,
            mode == Mode::Eco,
            None,
        );
        let normal_item = CheckMenuItem::with_id(
            "mode.normal",
            Mode::Normal.menu_hint(),
            true,
            mode == Mode::Normal,
            None,
        );
        let max_item = CheckMenuItem::with_id(
            "mode.max",
            Mode::Max.menu_hint(),
            true,
            mode == Mode::Max,
            None,
        );
        let agent_item = CheckMenuItem::with_id(
            "power.agent_mode",
            "Agent mode — never sleep, ignore lid close",
            true,
            agent_mode,
            None,
        );
        let screen_item = CheckMenuItem::with_id(
            "power.keep_screen_on",
            "Keep screen on",
            true,
            keep_screen_on,
            None,
        );
        let display_off_item =
            MenuItem::with_id("power.display_off", "Turn off display now", true, None);
        let widget_item =
            CheckMenuItem::with_id("widget.toggle", "Show widget", true, widget_visible, None);

        let autostart_item = CheckMenuItem::with_id(
            "settings.autostart",
            "Start with operating system",
            true,
            autostart_enabled,
            None,
        );
        let open_config_item =
            MenuItem::with_id("settings.open_config", "Open configuration…", true, None);
        let power_button_items = PowerButtonAction::ALL.map(|action| {
            CheckMenuItem::with_id(
                action.menu_id(),
                action.menu_label(),
                cfg!(windows),
                action == power_button_action,
                None,
            )
        });
        let power_button_menu = Submenu::new("Power button action", cfg!(windows));
        for item in &power_button_items {
            power_button_menu
                .append(item)
                .map_err(|err| format!("build power button menu: {err}"))?;
        }
        let throttlestop_item = MenuItem::with_id(
            "settings.configure_throttlestop",
            "Configure ThrottleStop for invisible start",
            cfg!(windows),
            None,
        );
        let settings_menu = Submenu::new("Settings", true);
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

        let about_item = MenuItem::with_id("app.about", "About power-mode", true, None);
        let exit_item = MenuItem::with_id("app.exit", "Exit", true, None);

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

        let rgba = render_mode_icon(mode, 32);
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
    fn register(self, mode: Mode) -> Result<TrayParts, String> {
        let tray = TrayIconBuilder::new()
            .with_menu(Box::new(self.menu))
            .with_tooltip(format!("power-mode — {mode}"))
            .with_icon(self.icon)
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
    mode: Mode,
    widget_visible: bool,
    autostart_enabled: bool,
    agent_mode: bool,
    keep_screen_on: bool,
    power_button_action: PowerButtonAction,
}

impl TrayController {
    /// Reflect `mode` in the tray: checked menu items, icon image and tooltip
    /// text.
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
    pub fn update_mode(&mut self, mode: Mode) -> Result<(), String> {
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

    #[cfg(windows)]
    fn recreate(&mut self, mode: Mode) -> Result<(), String> {
        // Build everything fallible first; the current registration is still
        // fully intact at this point.
        let prepared = PreparedTray::build(
            mode,
            self.widget_visible,
            self.autostart_enabled,
            self.agent_mode,
            self.keep_screen_on,
            self.power_button_action,
        )?;
        // Remove the old registration before re-adding the same GUID. Taking
        // the parts out drops the tray icon, which issues NIM_DELETE.
        drop(self.parts.take());
        let parts = prepared.register(mode)?;
        self.parts = Some(parts);
        self.mode = mode;
        Ok(())
    }

    #[cfg(not(windows))]
    fn update_mode_in_place(&mut self, mode: Mode) -> Result<(), String> {
        let parts = self.parts.as_mut().expect("tray parts present");
        parts.eco_item.set_checked(mode == Mode::Eco);
        parts.normal_item.set_checked(mode == Mode::Normal);
        parts.max_item.set_checked(mode == Mode::Max);
        let rgba = render_mode_icon(mode, 32);
        let icon =
            Icon::from_rgba(rgba, 32, 32).map_err(|err| format!("build tray icon: {err}"))?;
        parts
            .tray
            .set_icon(Some(icon))
            .map_err(|err| format!("update tray icon: {err}"))?;
        parts
            .tray
            .set_tooltip(Some(format!("power-mode — {mode}")))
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

    pub fn update_power_button_action(&mut self, action: PowerButtonAction) {
        self.power_button_action = action;
        if let Some(parts) = &self.parts {
            for (item, item_action) in parts
                .power_button_items
                .iter()
                .zip(PowerButtonAction::ALL.iter())
            {
                item.set_checked(*item_action == action);
            }
        }
    }
}

pub fn create_tray(
    egui_ctx: eframe::egui::Context,
    initial_mode: Mode,
    widget_visible: bool,
    autostart_enabled: bool,
    agent_mode: bool,
    keep_screen_on: bool,
    power_button_action: PowerButtonAction,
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
    )?;
    let parts = prepared.register(initial_mode)?;

    Ok(TrayController {
        parts: Some(parts),
        mode: initial_mode,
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
            TrayIconEvent::Click { .. } => Some(TrayCommand::RefreshMode),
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
