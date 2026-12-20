use crate::backend::PowerBackend;
use crate::config::ConfigStore;
use crate::mode::Mode;
use crate::tray::{create_tray, TrayCommand, TrayController};
use crate::widget::{show_widget, WidgetAction, WidgetState, ABOUT_SIZE, WIDGET_SIZE};
use eframe::egui;
use std::sync::mpsc;
use std::time::{Duration, Instant};

pub struct PowerModeApp {
    store: ConfigStore,
    backend: Option<Box<dyn PowerBackend>>,
    backend_error: Option<String>,
    tray: Option<TrayController>,
    rx: mpsc::Receiver<TrayCommand>,
    current_mode: Mode,
    widget: WidgetState,
    status_message: Option<String>,
    exit_requested: bool,
}

impl PowerModeApp {
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        store: ConfigStore,
        backend_result: Result<Box<dyn PowerBackend>, String>,
    ) -> Result<Self, String> {
        cc.egui_ctx.set_visuals(egui::Visuals::dark());
        let (backend, backend_error) = match backend_result {
            Ok(backend) => (Some(backend), None),
            Err(err) => (None, Some(err)),
        };
        let current_mode = backend
            .as_ref()
            .map(|backend| backend.get_mode())
            .unwrap_or(Mode::Normal);

        let (tx, rx) = mpsc::channel();
        let tray = create_tray(
            cc.egui_ctx.clone(),
            current_mode,
            store.config.show_widget,
            store.config.autostart,
            tx,
        )?;
        // winit/Windows can physically show a newly created window even when the
        // initial builder flag requested it hidden, while eframe's logical state
        // believes it is invisible and skips normal painting. Reasserting the
        // state after startup avoids that mismatch and is harmless when the
        // builder already honored it.
        cc.egui_ctx
            .send_viewport_cmd(egui::ViewportCommand::Visible(store.config.show_widget));

        let mut status_message = backend_error
            .as_ref()
            .map(|err| format!("Backend unavailable: {err}"));
        if let Some(warning) = store.load_warning() {
            crate::logging::log_line(warning);
            status_message = Some(warning.to_owned());
        }

        Ok(Self {
            widget: WidgetState::new(store.config.show_widget),
            store,
            backend,
            backend_error,
            tray: Some(tray),
            rx,
            current_mode,
            status_message,
            exit_requested: false,
        })
    }

    fn process_command(&mut self, ctx: &egui::Context, command: TrayCommand) {
        match command {
            TrayCommand::SetMode(mode) => self.apply_mode(mode),
            TrayCommand::RefreshMode => self.refresh_mode(),
            TrayCommand::ToggleWidget => self.set_widget_visible(ctx, !self.widget.visible),
            TrayCommand::ShowWidget => self.set_widget_visible(ctx, true),
            TrayCommand::ToggleAutostart => self.toggle_autostart(),
            TrayCommand::OpenConfig => self.open_config(),
            TrayCommand::About => {
                self.widget.about_open = true;
                self.set_widget_visible(ctx, true);
                self.resize_window(ctx);
            }
            TrayCommand::Exit => self.request_exit(ctx),
        }
    }

    fn apply_mode(&mut self, mode: Mode) {
        let Some(backend) = &self.backend else {
            let err = self
                .backend_error
                .clone()
                .unwrap_or_else(|| "backend is not initialized".to_owned());
            self.status_message = Some(format!("Cannot switch: {err}"));
            return;
        };

        match backend.set_mode(mode) {
            Ok(()) => {
                self.current_mode = backend.get_mode();
                let hook_result = crate::hooks::run_for_mode(&self.store.config.hooks, mode);
                let mut message = format!("{} mode active", self.current_mode);
                if let Err(err) = hook_result {
                    message.push_str(&format!("; hook failed: {err}"));
                    crate::logging::log_line(&format!("hook failure: {err}"));
                }
                crate::logging::log_line(&format!("switched to {} mode", self.current_mode));
                self.status_message = Some(message);
                self.update_tray_mode();
            }
            Err(err) => {
                let message = format!("Could not switch to {mode}: {err}");
                crate::logging::log_line(&message);
                self.status_message = Some(message);
                self.refresh_mode();
            }
        }
    }

    fn refresh_mode(&mut self) {
        if let Some(backend) = &self.backend {
            let detected = backend.get_mode();
            if detected != self.current_mode {
                self.current_mode = detected;
            }
            self.update_tray_mode();
        }
    }

    fn update_tray_mode(&mut self) {
        if let Some(tray) = &mut self.tray {
            if let Err(err) = tray.update_mode(self.current_mode) {
                crate::logging::log_line(&err);
            }
        }
    }

    fn set_widget_visible(&mut self, ctx: &egui::Context, visible: bool) {
        if self.widget.visible == visible {
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(visible));
            return;
        }
        if !visible {
            self.flush_pending_widget_position();
            self.widget.about_open = false;
        }
        self.widget.visible = visible;
        self.store.config.show_widget = visible;
        self.save_config();
        if let Some(tray) = &mut self.tray {
            tray.update_widget_state(visible);
        }
        ctx.send_viewport_cmd(egui::ViewportCommand::Visible(visible));
        if visible {
            self.resize_window(ctx);
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        }
    }

    fn resize_window(&self, ctx: &egui::Context) {
        let size = if self.widget.about_open {
            ABOUT_SIZE
        } else {
            WIDGET_SIZE
        };
        ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(size[0], size[1])));
    }

    fn toggle_autostart(&mut self) {
        let wanted = !self.store.config.autostart;
        match crate::autostart::set_enabled(wanted) {
            Ok(()) => {
                self.store.config.autostart = wanted;
                self.save_config();
                self.status_message = Some(if wanted {
                    "Autostart enabled".to_owned()
                } else {
                    "Autostart disabled".to_owned()
                });
            }
            Err(err) => {
                crate::logging::log_line(&format!("autostart update failed: {err}"));
                self.status_message = Some(format!("Autostart update failed: {err}"));
            }
        }
        if let Some(tray) = &mut self.tray {
            tray.update_autostart_state(self.store.config.autostart);
        }
    }

    fn open_config(&mut self) {
        self.save_config();
        let path = self.store.path().to_path_buf();
        #[cfg(windows)]
        let result = std::process::Command::new("notepad.exe").arg(&path).spawn();
        #[cfg(not(windows))]
        let result = std::process::Command::new("xdg-open").arg(&path).spawn();
        match result {
            Ok(_) => self.status_message = Some("Configuration opened".to_owned()),
            Err(err) => {
                self.status_message = Some(format!("Could not open config: {err}"));
                crate::logging::log_line(&format!("open config failed for {}: {err}", path.display()));
            }
        }
    }

    fn request_exit(&mut self, ctx: &egui::Context) {
        self.flush_pending_widget_position();
        self.save_config();
        self.exit_requested = true;
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    }

    fn save_config(&self) {
        if let Err(err) = self.store.save() {
            crate::logging::log_line(&format!("config save failed: {err}"));
        }
    }

    fn track_widget_position(&mut self, ctx: &egui::Context) {
        let pos = ctx.input(|input| input.viewport().outer_rect.map(|rect| rect.min));
        if let Some(pos) = pos {
            if self.widget.last_outer_pos != Some(pos) {
                self.widget.last_outer_pos = Some(pos);
                self.widget.pending_position_save = Some((pos, Instant::now()));
                ctx.request_repaint_after(Duration::from_millis(700));
            }
        }
        if let Some((pos, since)) = self.widget.pending_position_save {
            if since.elapsed() >= Duration::from_millis(700) {
                self.store.config.widget_x = Some(pos.x.round());
                self.store.config.widget_y = Some(pos.y.round());
                self.widget.pending_position_save = None;
                self.save_config();
            }
        }
    }

    fn flush_pending_widget_position(&mut self) {
        if let Some((pos, _)) = self.widget.pending_position_save.take() {
            self.store.config.widget_x = Some(pos.x.round());
            self.store.config.widget_y = Some(pos.y.round());
        }
    }
}

impl eframe::App for PowerModeApp {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        let close_requested = ctx.input(|input| input.viewport().close_requested());
        if close_requested && !self.exit_requested {
            // Closing the frameless widget means "back to tray", not process exit.
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.set_widget_visible(ctx, false);
        }

        while let Ok(command) = self.rx.try_recv() {
            self.process_command(ctx, command);
        }
        self.track_widget_position(ctx);
        if self.widget.visible {
            // The spec permits cheap monitoring every 5-10 seconds. This is the
            // only periodic wake-up and solely covers shell-modal drag completion,
            // which does not reliably generate a final repaint event on Windows.
            ctx.request_repaint_after(Duration::from_secs(5));
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let config_path = self.store.path().display().to_string();
        let actions = show_widget(
            ui,
            self.current_mode,
            self.status_message.as_deref(),
            self.widget.about_open,
            &config_path,
        );
        let ctx = ui.ctx().clone();
        for action in actions {
            match action {
                WidgetAction::SetMode(mode) => self.apply_mode(mode),
                WidgetAction::Hide => self.set_widget_visible(&ctx, false),
                WidgetAction::StartDrag => {
                    ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag);
                    // Windows performs the actual move in a modal shell/winit drag
                    // operation. By the time it returns this timer is already due,
                    // producing the frame that observes and persists the final position.
                    ctx.request_repaint_after(Duration::from_millis(500));
                }
                WidgetAction::CloseAbout => {
                    self.widget.about_open = false;
                    self.resize_window(&ctx);
                }
            }
        }
    }

    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        egui::Color32::TRANSPARENT.to_normalized_gamma_f32()
    }

    fn persist_egui_memory(&self) -> bool {
        false
    }
}

impl Drop for PowerModeApp {
    fn drop(&mut self) {
        self.flush_pending_widget_position();
        self.save_config();
    }
}
