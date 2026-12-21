use crate::backend::PowerBackend;
use crate::config::ConfigStore;
use crate::mode::Mode;
use crate::power_button::PowerButtonAction;
use crate::tray::{create_tray, TrayCommand, TrayController};
use crate::widget::{show_widget, WidgetAction, WidgetState, ABOUT_SIZE, WIDGET_SIZE};
use eframe::egui;
use std::collections::BTreeMap;
use std::sync::{mpsc, Arc};
use std::thread;
use std::time::{Duration, Instant};

enum BackendEvent {
    SwitchFinished {
        mode: Mode,
        result: Result<(), String>,
        elapsed: Duration,
        /// Energy-saver preference application for this switch. Ran on the
        /// same worker thread immediately after a successful backend switch;
        /// None when the switch itself failed (a mode that never engaged must
        /// not touch energy saver) or when the preference is `none`.
        energy_saver: Option<crate::energysaver::ApplyReport>,
    },
    RefreshFinished {
        mode: Mode,
        revision: u64,
    },
    /// First phase of the agent-mode enable chain: original LIDACTION values
    /// read from every target scheme. Must reach the config backup before any
    /// zero is written, so the apply phase is spawned only here.
    LidCaptureFinished {
        captured: BTreeMap<String, [u32; 2]>,
        errors: Vec<String>,
    },
    /// Second phase of the enable chain: zeros written, active scheme
    /// reactivated. This completes the logical enable operation.
    LidApplyFinished {
        result: Result<(), String>,
        elapsed: Duration,
    },
    /// Agent-mode disable operation: original values written back.
    LidRestoreFinished {
        result: Result<(), String>,
        vanished: Vec<String>,
        elapsed: Duration,
    },
    /// First phase of a power-button apply chain. `action` is the operation's
    /// target, not necessarily the latest config value if the user clicked
    /// again while powercfg was running.
    PowerButtonCaptureFinished {
        action: PowerButtonAction,
        captured: BTreeMap<String, [u32; 2]>,
        errors: Vec<String>,
    },
    PowerButtonApplyFinished {
        action: PowerButtonAction,
        result: Result<(), String>,
        elapsed: Duration,
    },
    PowerButtonRestoreFinished {
        result: Result<(), String>,
        vanished: Vec<String>,
        elapsed: Duration,
    },
    /// Elevated ThrottleStop helper completed (or failed before/during
    /// elevation). The operation is asynchronous because UAC consent and the
    /// stop/patch/restart protocol must never block UI input.
    ThrottleStopConfigureFinished {
        result: Result<crate::throttlestop::ConfigureReport, String>,
        elapsed: Duration,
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
    /// One LIDACTION worker chain at a time. Rapid toggles need no queue of
    /// their own: `config.agent_mode` always holds the latest user intent and
    /// the completion handler simply compares it with the finished operation.
    lid_op_in_progress: bool,
    /// One PBUTTONACTION worker chain at a time. As with lid operations, the
    /// latest user intent lives in config and completion handlers converge to it.
    power_button_op_in_progress: bool,
    /// ThrottleStop companion configuration is idempotent but potentially
    /// waits on UAC and process restart, so concurrent invocations are refused.
    throttlestop_op_in_progress: bool,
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
            store.config.agent_mode,
            store.config.keep_screen_on,
            store.config.power_button_action,
            tx,
        )?;
        // winit/Windows can physically show a newly created window even when the
        // initial builder flag requested it hidden, while eframe's logical state
        // believes it is invisible and skips normal painting. Reasserting the
        // state after startup avoids that mismatch and is harmless when the
        // builder already honored it.
        cc.egui_ctx
            .send_viewport_cmd(egui::ViewportCommand::Visible(store.config.show_widget));
        // The initial window geometry suffers the same builder unreliability:
        // on this Windows/winit combination the requested inner size and
        // position are dropped during creation, so the window appears at a
        // Windows-chosen default placement covering most of the screen (the
        // translucent plate then dims the whole desktop). Reassert both after
        // startup. The size is additionally re-asserted on every logic pass
        // while the widget is visible — the window is fixed-size by design,
        // so reassertion can never fight the user — while the position is
        // asserted only once here because the user can drag the widget
        // afterwards and the drag persistence owns it from then on.
        cc.egui_ctx
            .send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(
                WIDGET_SIZE[0],
                WIDGET_SIZE[1],
            )));
        if let (Some(x), Some(y)) = (store.config.widget_x, store.config.widget_y) {
            if x.is_finite() && y.is_finite() && x.abs() < 100_000.0 && y.abs() < 100_000.0 {
                cc.egui_ctx
                    .send_viewport_cmd(egui::ViewportCommand::OuterPosition(egui::pos2(x, y)));
            }
        }

        let mut status_message = backend_error
            .as_ref()
            .map(|err| format!("Backend unavailable: {err}"));
        if let Some(warning) = store.load_warning() {
            crate::logging::log_line(warning);
            status_message = Some(warning.to_owned());
        }

        let mut app = Self {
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
            lid_op_in_progress: false,
            power_button_op_in_progress: false,
            throttlestop_op_in_progress: false,
            status_message,
            exit_requested: false,
        };
        app.reassert_power_toggles_at_startup();
        Ok(app)
    }

    /// Startup re-assertion of the two independent power toggles. The
    /// execution-state half is dynamic and dies with the process, so it is
    /// re-applied on this (long-lived UI) thread at every start. The
    /// persistent LIDACTION half converges through the same worker machinery
    /// the toggles use: enabled agent mode rewrites and re-captures
    /// idempotently, while a leftover backup with agent mode off means an
    /// interrupted restore that is completed now.
    fn reassert_power_toggles_at_startup(&mut self) {
        if self.store.config.agent_mode || self.store.config.keep_screen_on {
            if let Err(err) = crate::execstate::apply(
                self.store.config.agent_mode,
                self.store.config.keep_screen_on,
            ) {
                self.status_message = Some(format!("Power assertions unavailable: {err}"));
            }
        }
        self.start_lid_op();
        self.start_power_button_op();
    }

    fn process_command(&mut self, ctx: &egui::Context, command: TrayCommand) {
        match command {
            TrayCommand::SetMode(mode) => self.apply_mode(mode),
            TrayCommand::RefreshMode => self.refresh_mode(),
            TrayCommand::ToggleWidget => self.set_widget_visible(ctx, !self.widget.visible),
            TrayCommand::ShowWidget => self.set_widget_visible(ctx, true),
            TrayCommand::ToggleAutostart => self.toggle_autostart(),
            TrayCommand::ToggleAgentMode => self.set_agent_mode(!self.store.config.agent_mode),
            TrayCommand::ToggleKeepScreenOn => {
                self.set_keep_screen_on(!self.store.config.keep_screen_on)
            }
            TrayCommand::DisplayOffNow => self.display_off_now(),
            TrayCommand::SetPowerButtonAction(action) => self.set_power_button_action(action),
            TrayCommand::ConfigureThrottleStop => self.configure_throttlestop(),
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
        // Captured now, on the UI thread that owns the config: the worker only
        // receives the immutable decision. Applying the preference is part of
        // this one switch — never a continuous enforcement.
        let es_preference = self.store.config.modes.preference_for(mode);
        let thread_name = format!("power-mode-switch-{mode}");
        let spawn_result = thread::Builder::new().name(thread_name).spawn(move || {
            let started = Instant::now();
            let result = backend.set_mode(mode).map_err(|err| err.to_string());
            let elapsed = started.elapsed();
            // The mode must actually have engaged before its energy-saver
            // preference is meaningful. A failed switch touches nothing.
            let energy_saver = if result.is_ok() {
                Some(crate::energysaver::apply_preference(es_preference))
            } else {
                None
            };
            let _ = tx.send(BackendEvent::SwitchFinished {
                mode,
                result,
                elapsed,
                energy_saver,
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
                energy_saver,
            } => {
                self.switch_in_progress = false;
                match result {
                    Ok(()) => {
                        self.current_mode = mode;
                        if let Some(report) = &energy_saver {
                            // `Unsupported` is the documented Linux inert path
                            // and needs no per-switch noise; every other
                            // outcome — including the deliberate NotManaged of
                            // a `none` preference — is positive evidence in
                            // the log.
                            if report.outcome != crate::energysaver::ApplyOutcome::Unsupported {
                                crate::logging::log_line(&format!(
                                    "energy saver preference for {mode}: {}",
                                    report.describe()
                                ));
                            }
                        }
                        let hook_result =
                            crate::hooks::run_for_mode(&self.store.config.hooks, mode);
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
            BackendEvent::LidCaptureFinished { captured, errors } => {
                for err in &errors {
                    crate::logging::log_line(&format!("lid capture: {err}"));
                }
                let inserted = crate::agent::merge_backup(
                    &mut self.store.config.windows.agent_lid_backup,
                    &captured,
                );
                crate::logging::log_line(&format!(
                    "lid capture: {} schemes read, {inserted} new backup entries",
                    captured.len()
                ));
                self.save_config();
                // The apply phase writes zeros exactly to backup-covered
                // schemes: never to a scheme whose original value is unknown.
                let schemes: Vec<String> = self
                    .store
                    .config
                    .windows
                    .agent_lid_backup
                    .keys()
                    .cloned()
                    .collect();
                if schemes.is_empty() {
                    self.lid_op_in_progress = false;
                    let message =
                        "Agent mode: no lid values could be captured; schemes untouched".to_owned();
                    crate::logging::log_line(&message);
                    self.status_message = Some(message);
                    self.continue_lid_ops_if_needed(true);
                } else {
                    self.spawn_lid_apply(schemes);
                }
            }
            BackendEvent::LidApplyFinished { result, elapsed } => {
                self.lid_op_in_progress = false;
                match &result {
                    Ok(()) => {
                        crate::logging::log_line(&format!(
                            "agent mode lid apply finished in {:.1} ms",
                            elapsed.as_secs_f64() * 1000.0
                        ));
                        self.status_message =
                            Some("Agent mode on — no sleep, lid close ignored".to_owned());
                    }
                    Err(err) => {
                        crate::logging::log_line(&format!("lid apply failed: {err}"));
                        self.status_message = Some(format!("Agent mode lid writes failed: {err}"));
                    }
                }
                self.continue_lid_ops_if_needed(true);
            }
            BackendEvent::LidRestoreFinished {
                result,
                vanished,
                elapsed,
            } => {
                self.lid_op_in_progress = false;
                for scheme in &vanished {
                    crate::logging::log_line(&format!(
                        "lid restore: scheme {scheme} no longer exists; dropping backup entry"
                    ));
                    self.store.config.windows.agent_lid_backup.remove(scheme);
                }
                match &result {
                    Ok(()) => {
                        self.store.config.windows.agent_lid_backup.clear();
                        crate::logging::log_line(&format!(
                            "agent mode lid restore finished in {:.1} ms; backup cleared",
                            elapsed.as_secs_f64() * 1000.0
                        ));
                        self.status_message =
                            Some("Agent mode off — lid action restored".to_owned());
                    }
                    Err(err) => {
                        // The backup is deliberately kept: the next startup's
                        // convergence logic retries the incomplete restore.
                        crate::logging::log_line(&format!("lid restore incomplete: {err}"));
                        self.status_message = Some(format!("Lid restore incomplete: {err}"));
                    }
                }
                self.save_config();
                self.continue_lid_ops_if_needed(false);
            }
            BackendEvent::PowerButtonCaptureFinished {
                action,
                captured,
                errors,
            } => {
                for err in &errors {
                    crate::logging::log_line(&format!("power-button capture: {err}"));
                }
                let inserted = crate::power_button::merge_backup(
                    &mut self.store.config.windows.power_button_backup,
                    &captured,
                );
                crate::logging::log_line(&format!(
                    "power-button capture for {}: {} schemes read, {inserted} new backup entries",
                    action.menu_label(),
                    captured.len()
                ));
                self.save_config();
                // Apply only to backup-covered schemes. A setting whose original
                // value could not be captured is never written, because it could
                // not be restored by System default later.
                let schemes: Vec<String> = self
                    .store
                    .config
                    .windows
                    .power_button_backup
                    .keys()
                    .cloned()
                    .collect();
                if schemes.is_empty() {
                    self.power_button_op_in_progress = false;
                    let message =
                        "Power button action: no values could be captured; schemes untouched"
                            .to_owned();
                    crate::logging::log_line(&message);
                    self.status_message = Some(message);
                    self.continue_power_button_ops_if_needed(action);
                } else {
                    self.spawn_power_button_apply(schemes, action);
                }
            }
            BackendEvent::PowerButtonApplyFinished {
                action,
                result,
                elapsed,
            } => {
                self.power_button_op_in_progress = false;
                match &result {
                    Ok(()) => {
                        crate::logging::log_line(&format!(
                            "power-button action '{}' apply finished in {:.1} ms",
                            action.menu_label(),
                            elapsed.as_secs_f64() * 1000.0
                        ));
                        self.status_message =
                            Some(format!("Power button action: {}", action.menu_label()));
                    }
                    Err(err) => {
                        crate::logging::log_line(&format!("power-button apply failed: {err}"));
                        self.status_message = Some(format!("Power button writes failed: {err}"));
                    }
                }
                self.continue_power_button_ops_if_needed(action);
            }
            BackendEvent::PowerButtonRestoreFinished {
                result,
                vanished,
                elapsed,
            } => {
                self.power_button_op_in_progress = false;
                for scheme in &vanished {
                    crate::logging::log_line(&format!(
                        "power-button restore: scheme {scheme} no longer exists; dropping backup entry"
                    ));
                    self.store.config.windows.power_button_backup.remove(scheme);
                }
                match &result {
                    Ok(()) => {
                        self.store.config.windows.power_button_backup.clear();
                        crate::logging::log_line(&format!(
                            "power-button restore finished in {:.1} ms; backup cleared",
                            elapsed.as_secs_f64() * 1000.0
                        ));
                        self.status_message =
                            Some("Power button action: system default restored".to_owned());
                    }
                    Err(err) => {
                        // Keep the backup for the next startup convergence retry.
                        crate::logging::log_line(&format!(
                            "power-button restore incomplete: {err}"
                        ));
                        self.status_message =
                            Some(format!("Power button restore incomplete: {err}"));
                    }
                }
                self.save_config();
                self.continue_power_button_ops_if_needed(PowerButtonAction::SystemDefault);
            }
            BackendEvent::ThrottleStopConfigureFinished { result, elapsed } => {
                self.throttlestop_op_in_progress = false;
                match result {
                    Ok(report) => {
                        crate::logging::log_line(&format!(
                            "throttlestop companion finished in {:.1} ms; exe={} ini={} Options1..4 before={:?} after={:?} changed={} stopped={} restarted={}",
                            elapsed.as_secs_f64() * 1000.0,
                            report.exe_path.display(),
                            report.ini_path.display(),
                            report.before,
                            report.after,
                            report.changed,
                            report.stopped_count,
                            report.restarted
                        ));
                        self.status_message = Some(if report.changed {
                            "ThrottleStop configured for invisible start".to_owned()
                        } else {
                            "ThrottleStop already configured for invisible start".to_owned()
                        });
                    }
                    Err(err) => {
                        crate::logging::log_line(&format!(
                            "throttlestop companion failed after {:.1} ms: {err}",
                            elapsed.as_secs_f64() * 1000.0
                        ));
                        self.status_message =
                            Some(format!("ThrottleStop configuration failed: {err}"));
                    }
                }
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
        ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(
            size[0], size[1],
        )));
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

    fn set_agent_mode(&mut self, enabled: bool) {
        self.store.config.agent_mode = enabled;
        self.save_config();
        // Dynamic half first: instant, in-process and automatically released
        // with the process. It must run on this long-lived UI thread rather
        // than on a power worker — execution-state is per-thread state.
        let apply_result = crate::execstate::apply(enabled, self.store.config.keep_screen_on);
        if let Some(tray) = &mut self.tray {
            tray.update_agent_mode_state(enabled);
        }
        self.status_message = Some(match (enabled, &apply_result) {
            (true, Ok(())) => "Agent mode on — no sleep, lid close ignored".to_owned(),
            (false, Ok(())) => "Agent mode off — restoring lid action".to_owned(),
            (_, Err(err)) => format!("Agent mode: execution-state failed: {err}"),
        });
        // Persistent half: LIDACTION writes through powercfg on a worker thread.
        self.start_lid_op();
    }

    fn set_keep_screen_on(&mut self, enabled: bool) {
        self.store.config.keep_screen_on = enabled;
        self.save_config();
        // Pure execution-state feature: no persistent writes exist to revert.
        let apply_result = crate::execstate::apply(self.store.config.agent_mode, enabled);
        if let Some(tray) = &mut self.tray {
            tray.update_keep_screen_on_state(enabled);
        }
        self.status_message = Some(match (enabled, &apply_result) {
            (true, Ok(())) => "Keep screen on".to_owned(),
            (false, Ok(())) => "Screen timeout restored".to_owned(),
            (_, Err(err)) => format!("Keep screen on: execution-state failed: {err}"),
        });
    }

    fn display_off_now(&mut self) {
        match crate::execstate::turn_off_display_now() {
            Ok(()) => self.status_message = Some("Display powering off".to_owned()),
            Err(err) => {
                self.status_message = Some(format!("Cannot power off display: {err}"));
                crate::logging::log_line(&format!("display-off failed: {err}"));
            }
        }
    }

    fn set_power_button_action(&mut self, action: PowerButtonAction) {
        self.store.config.power_button_action = action;
        self.save_config();
        if let Some(tray) = &mut self.tray {
            tray.update_power_button_action(action);
        }
        self.status_message = Some(if action == PowerButtonAction::SystemDefault {
            "Power button action: restoring system default…".to_owned()
        } else {
            format!("Power button action: applying {}…", action.menu_label())
        });
        crate::logging::log_line(&format!(
            "power-button action selection changed to '{}'",
            action.menu_label()
        ));
        self.start_power_button_op();
    }

    /// Start the one-shot ThrottleStop companion operation. The worker owns
    /// the whole synchronous sequence because ShellExecute `runas` can itself
    /// wait for UAC consent; the egui thread must remain responsive regardless.
    fn configure_throttlestop(&mut self) {
        if self.throttlestop_op_in_progress {
            self.status_message =
                Some("ThrottleStop configuration is already in progress".to_owned());
            return;
        }
        self.throttlestop_op_in_progress = true;
        self.status_message = Some(
            "ThrottleStop: approve the elevation prompt to configure invisible start…".to_owned(),
        );
        crate::logging::log_line("throttlestop companion requested");

        let override_path = self.store.config.windows.throttlestop_path.clone();
        let tx = self.backend_tx.clone();
        let egui_ctx = self.egui_ctx.clone();
        let spawn_result = thread::Builder::new()
            .name("power-mode-throttlestop".to_owned())
            .spawn(move || {
                let started = Instant::now();
                let result =
                    crate::throttlestop::configure_with_elevation(override_path.as_deref());
                let elapsed = started.elapsed();
                let _ = tx.send(BackendEvent::ThrottleStopConfigureFinished { result, elapsed });
                egui_ctx.request_repaint();
            });
        if let Err(err) = spawn_result {
            self.throttlestop_op_in_progress = false;
            crate::logging::log_line(&format!("throttlestop worker spawn failed: {err}"));
            self.status_message =
                Some(format!("ThrottleStop configuration could not start: {err}"));
        }
    }

    /// Start the PBUTTONACTION worker chain matching the current config intent.
    /// Non-default actions capture originals before writing; System default is
    /// a restore operation. There is no separate click queue: completion
    /// handlers compare the finished operation's target with the latest config
    /// and immediately start the next operation when they differ.
    fn start_power_button_op(&mut self) {
        if self.power_button_op_in_progress {
            return;
        }
        let action = self.store.config.power_button_action;
        if action == PowerButtonAction::SystemDefault
            && self.store.config.windows.power_button_backup.is_empty()
        {
            return;
        }
        self.power_button_op_in_progress = true;
        if action == PowerButtonAction::SystemDefault {
            self.spawn_power_button_restore();
        } else {
            let configured = configured_scheme_guids(&self.store.config.windows);
            let targets = crate::power_button::target_schemes(&configured);
            let tx = self.backend_tx.clone();
            let egui_ctx = self.egui_ctx.clone();
            let spawn_result = thread::Builder::new()
                .name("power-mode-button-capture".to_owned())
                .spawn(move || {
                    let (captured, errors) = crate::power_button::capture_values(&targets);
                    let _ = tx.send(BackendEvent::PowerButtonCaptureFinished {
                        action,
                        captured,
                        errors,
                    });
                    egui_ctx.request_repaint();
                });
            if let Err(err) = spawn_result {
                self.power_button_op_in_progress = false;
                crate::logging::log_line(&format!(
                    "power-button capture worker spawn failed: {err}"
                ));
                self.status_message = Some(format!("Power button capture could not start: {err}"));
            }
        }
    }

    fn spawn_power_button_apply(&mut self, schemes: Vec<String>, action: PowerButtonAction) {
        let tx = self.backend_tx.clone();
        let egui_ctx = self.egui_ctx.clone();
        let spawn_result = thread::Builder::new()
            .name("power-mode-button-apply".to_owned())
            .spawn(move || {
                let started = Instant::now();
                let result = crate::power_button::apply_action(&schemes, action);
                let elapsed = started.elapsed();
                let _ = tx.send(BackendEvent::PowerButtonApplyFinished {
                    action,
                    result,
                    elapsed,
                });
                egui_ctx.request_repaint();
            });
        if let Err(err) = spawn_result {
            self.power_button_op_in_progress = false;
            crate::logging::log_line(&format!("power-button apply worker spawn failed: {err}"));
            self.status_message = Some(format!("Power button apply could not start: {err}"));
        }
    }

    fn spawn_power_button_restore(&mut self) {
        let backup = self.store.config.windows.power_button_backup.clone();
        let tx = self.backend_tx.clone();
        let egui_ctx = self.egui_ctx.clone();
        let spawn_result = thread::Builder::new()
            .name("power-mode-button-restore".to_owned())
            .spawn(move || {
                let started = Instant::now();
                let (result, vanished) = crate::power_button::restore_values(&backup);
                let elapsed = started.elapsed();
                let _ = tx.send(BackendEvent::PowerButtonRestoreFinished {
                    result,
                    vanished,
                    elapsed,
                });
                egui_ctx.request_repaint();
            });
        if let Err(err) = spawn_result {
            self.power_button_op_in_progress = false;
            crate::logging::log_line(&format!("power-button restore worker spawn failed: {err}"));
            self.status_message = Some(format!("Power button restore could not start: {err}"));
        }
    }

    fn continue_power_button_ops_if_needed(&mut self, finished_action: PowerButtonAction) {
        if self.store.config.power_button_action != finished_action {
            self.start_power_button_op();
        }
    }

    /// Start the persistent LIDACTION worker chain matching the current
    /// `config.agent_mode` intent, unless one is already running. There is no
    /// separate toggle queue: the completion handler re-reads the config,
    /// so rapid toggles converge on the latest intent automatically.
    fn start_lid_op(&mut self) {
        if self.lid_op_in_progress {
            return;
        }
        let enabled = self.store.config.agent_mode;
        if !enabled && self.store.config.windows.agent_lid_backup.is_empty() {
            // Already converged: agent mode off and nothing left to restore.
            return;
        }
        self.lid_op_in_progress = true;
        if enabled {
            let configured = configured_scheme_guids(&self.store.config.windows);
            let tx = self.backend_tx.clone();
            let egui_ctx = self.egui_ctx.clone();
            let spawn_result = thread::Builder::new()
                .name("power-mode-lid-capture".to_owned())
                .spawn(move || {
                    let (captured, errors) = crate::agent::capture_phase(&configured);
                    let _ = tx.send(BackendEvent::LidCaptureFinished { captured, errors });
                    egui_ctx.request_repaint();
                });
            if let Err(err) = spawn_result {
                self.lid_op_in_progress = false;
                crate::logging::log_line(&format!("lid capture worker spawn failed: {err}"));
                self.status_message =
                    Some(format!("Agent mode lid capture could not start: {err}"));
            }
        } else {
            self.spawn_lid_restore();
        }
    }

    fn spawn_lid_apply(&mut self, schemes: Vec<String>) {
        let tx = self.backend_tx.clone();
        let egui_ctx = self.egui_ctx.clone();
        let spawn_result = thread::Builder::new()
            .name("power-mode-lid-apply".to_owned())
            .spawn(move || {
                let started = Instant::now();
                let result = crate::agent::apply_lid_nothing(&schemes);
                let elapsed = started.elapsed();
                let _ = tx.send(BackendEvent::LidApplyFinished { result, elapsed });
                egui_ctx.request_repaint();
            });
        if let Err(err) = spawn_result {
            self.lid_op_in_progress = false;
            crate::logging::log_line(&format!("lid apply worker spawn failed: {err}"));
            self.status_message = Some(format!("Agent mode lid apply could not start: {err}"));
        }
    }

    fn spawn_lid_restore(&mut self) {
        let backup = self.store.config.windows.agent_lid_backup.clone();
        let tx = self.backend_tx.clone();
        let egui_ctx = self.egui_ctx.clone();
        let spawn_result = thread::Builder::new()
            .name("power-mode-lid-restore".to_owned())
            .spawn(move || {
                let started = Instant::now();
                let (result, vanished) = crate::agent::restore_lid_values(&backup);
                let elapsed = started.elapsed();
                let _ = tx.send(BackendEvent::LidRestoreFinished {
                    result,
                    vanished,
                    elapsed,
                });
                egui_ctx.request_repaint();
            });
        if let Err(err) = spawn_result {
            self.lid_op_in_progress = false;
            crate::logging::log_line(&format!("lid restore worker spawn failed: {err}"));
            self.status_message = Some(format!("Lid action restore could not start: {err}"));
        }
    }

    /// After a lid operation chain completes, the system materializes the
    /// operation's target — not necessarily the latest user intent. When they
    /// differ the opposite operation starts immediately; otherwise the state
    /// has converged.
    fn continue_lid_ops_if_needed(&mut self, finished_enable: bool) {
        if self.store.config.agent_mode != finished_enable {
            self.start_lid_op();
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
                crate::logging::log_line(&format!(
                    "open config failed for {}: {err}",
                    path.display()
                ));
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
            // The widget window is fixed-size by design (the about panel swaps
            // between the two known sizes). Re-asserting the target size on
            // every logic pass is a cheap self-healing guard: the initial
            // creation size is unreliable on Windows/winit and display or DPI
            // changes can resize the window behind egui's back. This can never
            // fight the user because the window is not user-resizable.
            let size = if self.widget.about_open {
                ABOUT_SIZE
            } else {
                WIDGET_SIZE
            };
            ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(
                size[0], size[1],
            )));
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
            self.store.config.agent_mode,
            self.store.config.keep_screen_on,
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
                WidgetAction::ToggleAgentMode => {
                    let next = !self.store.config.agent_mode;
                    self.set_agent_mode(next);
                }
                WidgetAction::ToggleKeepScreenOn => {
                    let next = !self.store.config.keep_screen_on;
                    self.set_keep_screen_on(next);
                }
                WidgetAction::DisplayOffNow => self.display_off_now(),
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

/// Scheme GUIDs currently recorded for the three PowerMode schemes. Missing
/// entries (backend initialization never completed) are simply absent; the
/// lid orchestration still covers a foreign active scheme in that case.
fn configured_scheme_guids(windows: &crate::config::WindowsConfig) -> Vec<String> {
    [
        &windows.eco_scheme,
        &windows.normal_scheme,
        &windows.max_scheme,
    ]
    .into_iter()
    .flatten()
    .cloned()
    .collect()
}
