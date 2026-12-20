use crate::icon_render::render_mode_icon;
use crate::mode::Mode;
use std::sync::{mpsc, Arc, Mutex};
use tray_icon::menu::{CheckMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem, Submenu};
use tray_icon::{Icon, MouseButton, TrayIcon, TrayIconBuilder, TrayIconEvent};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayCommand {
    SetMode(Mode),
    RefreshMode,
    ToggleWidget,
    ShowWidget,
    ToggleAutostart,
    OpenConfig,
    About,
    Exit,
}

pub struct TrayController {
    tray: TrayIcon,
    eco_item: CheckMenuItem,
    normal_item: CheckMenuItem,
    max_item: CheckMenuItem,
    widget_item: CheckMenuItem,
    autostart_item: CheckMenuItem,
    // Keep the whole menu tree alive explicitly. On some backends menu objects
    // are reference-counted platform resources rather than plain values.
    #[allow(dead_code)]
    settings_menu: Submenu,
}

impl TrayController {
    pub fn update_mode(&self, mode: Mode) -> Result<(), String> {
        self.eco_item.set_checked(mode == Mode::Eco);
        self.normal_item.set_checked(mode == Mode::Normal);
        self.max_item.set_checked(mode == Mode::Max);
        let rgba = render_mode_icon(mode, 32);
        let icon = Icon::from_rgba(rgba, 32, 32).map_err(|err| format!("build tray icon: {err}"))?;
        self.tray
            .set_icon(Some(icon))
            .map_err(|err| format!("update tray icon: {err}"))?;
        self.tray
            .set_tooltip(Some(format!("power-mode — {mode}")))
            .map_err(|err| format!("update tray tooltip: {err}"))?;
        Ok(())
    }

    pub fn update_widget_state(&self, visible: bool) {
        self.widget_item.set_checked(visible);
    }

    pub fn update_autostart_state(&self, enabled: bool) {
        self.autostart_item.set_checked(enabled);
    }
}

pub fn create_tray(
    egui_ctx: eframe::egui::Context,
    initial_mode: Mode,
    widget_visible: bool,
    autostart_enabled: bool,
    command_sender: mpsc::Sender<TrayCommand>,
) -> Result<TrayController, String> {
    install_event_handlers(egui_ctx, command_sender);

    let menu = Menu::new();
    let eco_item = CheckMenuItem::with_id(
        "mode.eco",
        Mode::Eco.menu_hint(),
        true,
        initial_mode == Mode::Eco,
        None,
    );
    let normal_item = CheckMenuItem::with_id(
        "mode.normal",
        Mode::Normal.menu_hint(),
        true,
        initial_mode == Mode::Normal,
        None,
    );
    let max_item = CheckMenuItem::with_id(
        "mode.max",
        Mode::Max.menu_hint(),
        true,
        initial_mode == Mode::Max,
        None,
    );
    let widget_item = CheckMenuItem::with_id(
        "widget.toggle",
        "Show widget",
        true,
        widget_visible,
        None,
    );

    let autostart_item = CheckMenuItem::with_id(
        "settings.autostart",
        "Start with operating system",
        true,
        autostart_enabled,
        None,
    );
    let open_config_item = MenuItem::with_id("settings.open_config", "Open configuration…", true, None);
    let settings_menu = Submenu::new("Settings", true);
    settings_menu
        .append(&autostart_item)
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
        &widget_item,
        &settings_menu,
        &about_item,
        &PredefinedMenuItem::separator(),
        &exit_item,
    ] {
        menu.append(item)
            .map_err(|err| format!("build tray menu: {err}"))?;
    }

    let rgba = render_mode_icon(initial_mode, 32);
    let icon = Icon::from_rgba(rgba, 32, 32).map_err(|err| format!("build tray icon: {err}"))?;
    let tray = TrayIconBuilder::new()
        .with_menu(Box::new(menu))
        .with_tooltip(format!("power-mode — {initial_mode}"))
        .with_icon(icon)
        // Fixed per-application identity. It is not a secret or machine-specific value.
        .with_guid(0x6a6e39f4a3a947f2b74a8d7680bb51d1)
        .build()
        .map_err(|err| format!("create tray icon: {err}"))?;

    Ok(TrayController {
        tray,
        eco_item,
        normal_item,
        max_item,
        widget_item,
        autostart_item,
        settings_menu,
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
        let command = match event.id.as_ref() {
            "mode.eco" => Some(TrayCommand::SetMode(Mode::Eco)),
            "mode.normal" => Some(TrayCommand::SetMode(Mode::Normal)),
            "mode.max" => Some(TrayCommand::SetMode(Mode::Max)),
            "widget.toggle" => Some(TrayCommand::ToggleWidget),
            "settings.autostart" => Some(TrayCommand::ToggleAutostart),
            "settings.open_config" => Some(TrayCommand::OpenConfig),
            "app.about" => Some(TrayCommand::About),
            "app.exit" => Some(TrayCommand::Exit),
            _ => None,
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
