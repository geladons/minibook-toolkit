use crate::backend::PowerBackend;
use crate::config::ConfigStore;
use crate::mode::Mode;
use crate::tray::{create_tray, TrayCommand, TrayController};
use crate::widget::{show_widget, WidgetAction, WidgetState, ABOUT_SIZE, WIDGET_SIZE};
use eframe::egui;
use std::sync::{mpsc, Arc};
use std::thread;
use std::time::{Duration, Instant};

enum BackendEvent {
    SwitchFinished {
        mode: Mode,
        result: Result<(), String>,
        elapsed: Duration,
    },
    RefreshFinished {
        mode: Mode,
        revision: u64,
    },
}

pub struct PowerModeApp {
    store: ConfigStore,
    backend: Option<Arc<dyn PowerBackend>>,
    backend_error: Option<String>,
    tray: Option<TrayController>,
    rx: mpsc::Receiver<TrayCommand>,
    backend_tx: mpsc::Sender<BackendEvent>,
    backend_rx: mpsc::Receiver<BackendEvent>,
    egui_ctx: egui::Context,
    switch_in_progress: bool,
    queued_mode: Option<Mode>,
    refresh_in_progress: bool,
    mode_revision: u64,
    current_mode: Mode,
    widget: WidgetState,
    status_message: Option<String>,
    exit_requested: bool,
}

impl PowerModeApp {
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        store: ConfigStore,
        backend_result: Result<Arc<dyn PowerBackend>, String>,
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
        let (backend_tx, backend_rx) = mpsc::channel();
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
            backend_tx,
            backend_rx,
            egui_ctx: cc.egui_ctx.clone(),
            switch_in_progress: false,
            queued_mode: None,
            refresh_in_progress: false,
            mode_revision: 0,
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
        if self.backend.is_none() {
            let err = self
                .backend_error
                .clone()
                .unwrap_or_else(|| "backend is not initialized".to_owned());
            self.status_message = Some(format!("Cannot switch: {err}"));
            return;
        }

        if self.switch_in_progress {
            // Coalesce bursts of clicks instead of racing concurrent writes to
            // the power service. The latest request is the user's final intent.
            self.queued_mode = Some(mode);
            self.status_message = Some(format!("{mode} mode queued"));
            return;
        }
        self.start_mode_switch(mode);
    }

    fn start_mode_switch(&mut self, mode: Mode) {
        let Some(backend) = self.backend.as_ref().map(Arc::clone) else {
            return;
        };
        self.mode_revision = self.mode_revision.wrapping_add(1);
        self.switch_in_progress = true;
        self.status_message = Some(format!("Switching to {mode}…"));

        let tx = self.backend_tx.clone();
        let egui_ctx = self.egui_ctx.clone();
        let thread_name = format!("power-mode-switch-{mode}");
        let spawn_result = thread::Builder::new().name(thread_name).spawn(move || {
            let started = Instant::now();
            let result = backend.set_mode(mode).map_err(|err| err.to_string());
            let elapsed = started.elapsed();
            let _ = tx.send(BackendEvent::SwitchFinished {
                mode,
                result,
                elapsed,
            });
            egui_ctx.request_repaint();
        });
        if let Err(err) = spawn_result {
            self.switch_in_progress = false;
            self.status_message = Some(format!("Could not start switch worker: {err}"));
            crate::logging::log_line(&format!("switch worker spawn failed: {err}"));
        }
    }

    fn refresh_mode(&mut self) {
        let Some(backend) = self.backend.as_ref().map(Arc::clone) else {
            return;
        };
        if self.refresh_in_progress || self.switch_in_progress {
            return;
        }
        self.refresh_in_progress = true;
        let revision = self.mode_revision;
        let tx = self.backend_tx.clone();
        let egui_ctx = self.egui_ctx.clone();
        let spawn_result = thread::Builder::new()
            .name("power-mode-refresh".to_owned())
            .spawn(move || {
                let mode = backend.get_mode();
                let _ = tx.send(BackendEvent::RefreshFinished { mode, revision });
                egui_ctx.request_repaint();
            });
        if let Err(err) = spawn_result {
            self.refresh_in_progress = false;
            crate::logging::log_line(&format!("refresh worker spawn failed: {err}"));
        }
    }

    fn process_backend_event(&mut self, event: BackendEvent) {
        match event {
            BackendEvent::SwitchFinished {
                mode,
                result,
                elapsed,
            } => {
                self.switch_in_progress = false;
                match result {
                    Ok(()) => {
                        self.current_mode = mode;
                        let hook_result = crate::hooks::run_for_mode(&self.store.config.hooks, mode);
                        let mut message = format!("{} mode active", self.current_mode);
                        if let Err(err) = hook_result {
                            message.push_str(&format!("; hook failed: {err}"));
                            crate::logging::log_line(&format!("hook failure: {err}"));
                        }
                        crate::logging::log_line(&format!(
                            "switched to {} mode; backend set_mode elapsed {:.1} ms",
                            self.current_mode,
                            elapsed.as_secs_f64() * 1000.0
                        ));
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

                if let Some(next) = self.queued_mode.take() {
                    self.start_mode_switch(next);
                }
            }
            BackendEvent::RefreshFinished { mode, revision } => {
                self.refresh_in_progress = false;
                // A refresh can overlap the beginning of a user-initiated
                // switch. Dropping stale generations prevents an old external
                // state from briefly overwriting the mode the user just chose.
                if revision != self.mode_revision {
                    return;
                }
                if mode != self.current_mode {
                    self.current_mode = mode;
                }
                self.update_tray_mode();
            }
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
        let mut command = std::process::Command::new("notepad.exe");
        #[cfg(not(windows))]
        let mut command = std::process::Command::new("xdg-open");
        command.arg(&path);
        crate::process::hide_console_window(&mut command);
        let result = command.spawn();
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

        while let Ok(event) = self.backend_rx.try_recv() {
            self.process_backend_event(event);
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
