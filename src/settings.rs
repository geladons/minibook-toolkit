//! Settings window — the round-6 GUI replacement for hand-edited TOML.
//!
//! A decorated, taskbar-visible child viewport opened from the panel or the
//! tray menu. Every control applies immediately: it mutates the config,
//! persists it and kicks the same worker machinery the tray menu uses. The
//! config file remains the source of truth; manual edits are picked up by
//! the watcher-driven reload in the app layer, never silently overwritten.
//!
//! Sections: General, Modes, Power button, Agent mode & display, Widget,
//! ThrottleStop companion, Hooks, About.

use crate::app::{ToolkitApp, SleepRemediationStatusKind};
use crate::config::EnergySaverPreference;
use crate::mode::Mode;
use crate::power_button::PowerButtonAction;
use crate::theme;
use eframe::egui::{self, Align2, Color32, FontId, Pos2, Vec2};

pub const SETTINGS_SIZE: [f32; 2] = [800.0, 620.0];
pub const SETTINGS_VIEWPORT_ID: &str = "settings";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Section {
    General,
    Modes,
    PowerButton,
    SleepBattery,
    Hardware,
    Display,
    Devices,
    Hotkeys,
    Automation,
    AgentDisplay,
    Widget,
    ThrottleStop,
    Hooks,
    About,
}

/// The armed two-click display action. Install and remove are the
/// elevated override operations; the trial is the guard-orchestrated
/// 60 Hz experiment. All three close the application — the caution copy
/// says so, which is why the two-click pattern extends to the trial.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PendingDisplayAction {
    Apply,
    Remove,
    Trial,
}

pub struct SettingsState {
    pub open: bool,
    pub section: Section,
    /// Text-input mirrors of the hook fields. egui text edits own their
    /// buffers; the config is written on every change, so these exist purely
    /// as widget state.
    pub hook_eco: String,
    pub hook_normal: String,
    pub hook_max: String,
    pub hooks_initialized: bool,
    /// Persistent brightness edit buffers per mode (Eco/Normal/Max order):
    /// egui text edits must own stable state across frames, they cannot be
    /// re-derived from config on every pass without destroying input.
    /// Empty string means unmanaged.
    pub brightness_edits: [String; 3],
    /// Persistent edit buffer for the custom lid-close command (round 7):
    /// same ownership constraint as the hook fields — egui text edits must
    /// own stable state across frames.
    pub lid_command_edit: String,
    /// Per-row process-name edit mirrors for the automation rules (round 10
    /// phase 5). Committed to config on focus loss / Enter only — half-typed
    /// names must never reach the disk or the live rule set. Resynced from
    /// config whenever the row count diverges (add/remove/external edit).
    pub automation_process_edits: Vec<String>,
    /// Hotkey capture state: which action is currently recording a combo.
    /// While set, global registration is suspended so the old binding cannot
    /// fire into the settings window mid-edit; resumed on completion,
    /// cancel or window close.
    pub hotkey_capture: Option<crate::hotkeys::HotkeyAction>,
    /// Persistent capture error feedback (unsupported key / missing
    /// modifier). Written on each erroneous keypress because input events
    /// are per-frame but the explanation must survive keyless frames;
    /// cleared when a capture starts, succeeds or is cancelled.
    pub hotkey_capture_error: Option<String>,
    /// When the window was opened. Creation-time positions are unreliable on
    /// this Windows/winit pair (measured with the widget in round 6: builder
    /// positions are dropped, the window materializes at the (102,102)
    /// cascade artifact), so the centered target position is re-asserted
    /// across the first frames after opening.
    pub opened_at: std::time::Instant,
    /// Round-15 live dashboard cache: cheap sysmon reads sampled at most
    /// once per second while the settings window is open, so the machine
    /// status card breathes instead of showing frozen digits. CPU percent
    /// is delta-based and needs the stateful sampler.
    pub live_sampled_at: Option<std::time::Instant>,
    pub live_battery: Option<crate::sysmon::BatteryStatus>,
    pub live_cpu_percent: Option<f32>,
    pub live_cpu_mhz: Option<u32>,
    pub live_cpu_sampler: crate::sysmon::CpuSampler,
    /// Round-15 thermal history ring: newest-last CPU-package temperatures
    /// sampled off the same hardware-snapshot cadence, feeding the fan
    /// card's sparkline — the panel proved this is the difference between
    /// digits and instrumentation. Capacity matches the panel's 90 samples.
    pub live_temp_history: std::collections::VecDeque<f32>,
    /// Display page caches, refreshed on section entry and after every
    /// operation — never per-frame, because the underlying reads are
    /// registry, sysinfo and topology queries.
    pub display_status: Option<crate::displayunlock::OverrideStatus>,
    /// Live panel signal from the display topology: the page's headline
    /// rate/geometry and the clone/extended gate come from this.
    pub display_signal: Option<Result<crate::displayctl::PanelSignal, String>>,
    /// Cached `require_stock_panel` verdict — the write-eligibility gate.
    /// Calling it per frame would run sysinfo+topology every repaint.
    pub display_eligible: Option<Result<(), String>>,
    /// Whether the registry override bytes verify as the toolkit's own
    /// factory pair (stricter than `status.override_present`).
    pub display_factory_active: bool,
    /// Two-click arming for the destructive-or-exiting actions: the user
    /// clicked the named action once; the card now shows caution +
    /// Cancel/Confirm in its place. Cleared whenever the section changes.
    pub display_pending: Option<PendingDisplayAction>,
    /// Last elevated-operation failure, kept visible until the next try.
    pub display_op_error: Option<String>,
}

/// Remove the UI-side elevated job directory after its terminal result:
/// the job file, the result file, the helper's `.log` and the (then
/// empty) directory — never a recursive delete.
fn cleanup_ui_job_dir(job_path: &std::path::Path) {
    crate::displayunlock::cleanup_job(job_path);
    let _ = std::fs::remove_file(job_path.with_extension("log"));
    if let Some(dir) = job_path.parent() {
        let _ = std::fs::remove_dir(dir);
    }
}

impl SettingsState {
    pub fn new() -> Self {
        Self {
            open: true,
            section: Section::General,
            hook_eco: String::new(),
            hook_normal: String::new(),
            hook_max: String::new(),
            hooks_initialized: false,
            brightness_edits: [String::new(), String::new(), String::new()],
            lid_command_edit: String::new(),
            automation_process_edits: Vec::new(),
            hotkey_capture: None,
            hotkey_capture_error: None,
            opened_at: std::time::Instant::now(),
            live_sampled_at: None,
            live_battery: None,
            live_cpu_percent: None,
            live_cpu_mhz: None,
            live_cpu_sampler: crate::sysmon::CpuSampler::default(),
            live_temp_history: std::collections::VecDeque::with_capacity(90),
            display_status: None,
            display_signal: None,
            display_eligible: None,
            display_factory_active: false,
            display_pending: None,
            display_op_error: None,
        }
    }

    pub fn initialize_brightness(&mut self, modes: &crate::config::ModePreferences) {
        for (index, mode) in Mode::ALL.iter().enumerate() {
            self.brightness_edits[index] = match modes.slot(*mode).brightness {
                Some(value) => value.to_string(),
                None => String::new(),
            };
        }
    }
}

impl ToolkitApp {
    pub fn open_settings(&mut self) {
        let mut state = SettingsState::new();
        state.hook_eco = self.store.config.hooks.on_eco.clone();
        state.hook_normal = self.store.config.hooks.on_normal.clone();
        state.hook_max = self.store.config.hooks.on_max.clone();
        state.hooks_initialized = true;
        state.initialize_brightness(&self.store.config.modes);
        state.lid_command_edit = self.store.config.lid_custom_command.clone();
        state.automation_process_edits = self
            .store
            .config
            .automation
            .rules
            .iter()
            .map(|rule| rule.process.clone())
            .collect();
        self.settings = Some(state);
        // The Sleep section consumes the same immutable snapshot as the panel.
        // Loading starts only because a window is actually open.
        self.refresh_sleep_snapshot();
        self.refresh_battery_snapshot();
        // Honest ThrottleStop detection the moment the window opens: the
        // probe is a few in-process file-existence checks (no subprocess, no
        // elevation), so running it synchronously costs microseconds. A
        // configure-result status is never overwritten.
        if self.throttlestop_status.is_none() && !self.throttlestop_op_in_progress {
            let strings = crate::i18n::strings(self.lang);
            let override_path = self.store.config.windows.throttlestop_path.clone();
            self.throttlestop_status = Some(
                match crate::throttlestop::detect_install(override_path.as_deref()) {
                    Ok(install) => format!(
                        "{} {}",
                        strings.settings_ts_detected_at,
                        install.exe_path.display()
                    ),
                    Err(_) => strings.settings_ts_not_detected.to_owned(),
                },
            );
        }
    }

    pub fn close_settings(&mut self, ctx: &egui::Context) {
        // Display operations never run in-process anymore — the phoenix
        // design exits the whole application before they begin — so no
        // close-time guards exist for them here.
        // A window closing mid-capture must resume global registration —
        // the capture state dies with the window, so the suspended hotkeys
        // would otherwise stay dead for the rest of the session.
        if self
            .settings
            .as_ref()
            .is_some_and(|state| state.hotkey_capture.is_some())
        {
            self.suspend_hotkeys_for_capture(false);
        }
        self.settings = None;
        ctx.send_viewport_cmd_to(
            egui::ViewportId::from_hash_of(SETTINGS_VIEWPORT_ID),
            egui::ViewportCommand::Visible(false),
        );
    }

    pub fn show_settings_viewport(&mut self, ctx: &egui::Context) {
        if self.settings.is_none() {
            return;
        }
        let strings = crate::i18n::strings(self.lang);
        // Center inside the usable work area of the tray-icon monitor,
        // capped to the room a decorated window actually has — a document
        // window appears where the user expects it, never larger than the
        // screen it opens on.
        let (work, _icon) = self.tray_work_area(ctx);
        let (center, size, min_size) =
            crate::panel::document_layout(work, SETTINGS_SIZE, [520.0, 420.0]);
        let builder = egui::ViewportBuilder::default()
            .with_title(strings.settings_title)
            .with_inner_size(size)
            .with_min_inner_size(min_size)
            .with_resizable(true)
            .with_decorations(true)
            .with_transparent(false)
            .with_taskbar(true)
            .with_position(center)
            .with_visible(true);

        let fresh = self
            .settings
            .as_ref()
            .map(|state| state.opened_at.elapsed() < std::time::Duration::from_millis(500))
            .unwrap_or(false);

        ctx.show_viewport_immediate(
            egui::ViewportId::from_hash_of(SETTINGS_VIEWPORT_ID),
            builder,
            |ui, _class| {
                self.render_settings(ui);
            },
        );

        if fresh {
            ctx.send_viewport_cmd_to(
                egui::ViewportId::from_hash_of(SETTINGS_VIEWPORT_ID),
                egui::ViewportCommand::OuterPosition(center),
            );
        }
    }

    fn render_settings(&mut self, ui: &mut egui::Ui) {
        let strings = crate::i18n::strings(self.lang);

        // Close requested through the window chrome (X button): egui reports
        // it as a viewport close event; honor it by hiding — never exit.
        let close_requested = ui.input(|input| input.viewport().close_requested());
        if close_requested {
            self.settings_close_requested = true;
        }

        // Round-15 live visuals: the window breathes at 1 Hz while open.
        // Cheap one-shot sysmon reads ride the cadence directly; the
        // hardware-service snapshot is re-requested on the same clock the
        // panel already uses while visible. Everything degrades to a
        // quieter static rendering when data is missing — never invented.
        {
            let now = std::time::Instant::now();
            let stale = self
                .settings
                .as_ref()
                .and_then(|state| state.live_sampled_at)
                .is_none_or(|sampled| now.duration_since(sampled) >= std::time::Duration::from_millis(900));
            if stale {
                let battery = crate::sysmon::read_battery();
                let cpu_mhz = crate::sysmon::read_cpu_mhz();
                if let Some(state) = self.settings.as_mut() {
                    state.live_cpu_percent = state.live_cpu_sampler.sample().map(|f| f * 100.0);
                    state.live_battery = battery;
                    state.live_cpu_mhz = cpu_mhz;
                    state.live_sampled_at = Some(now);
                }
                if !self.hw_snapshot_loading {
                    self.settings_actions.push(SettingsAction::RequestHwSnapshot);
                }
                if let Some(centic) = self
                    .hw_snapshot
                    .as_ref()
                    .and_then(|snapshot| snapshot.fan.temperature_centic)
                {
                    if let Some(state) = self.settings.as_mut() {
                        if state.live_temp_history.len() >= 90 {
                            state.live_temp_history.pop_front();
                        }
                        state.live_temp_history.push_back(centic as f32 / 100.0);
                    }
                }
            }
        }
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(1000));

        // The settings window has a solid dark surface: it is a document,
        // not a HUD.
        ui.painter().rect_filled(
            ui.max_rect(),
            0.0,
            Color32::from_rgb(26, 29, 37),
        );

        // Grouped navigation (round 14 visual overhaul): the flat 13-item
        // list scanned as noise. Tesla-service-mode grouping gives the rail
        // a hierarchy without restructuring any section content.
        let groups: [(Option<&str>, &[(Section, &str)]); 5] = [
            (None, &[(Section::General, strings.settings_section_general)]),
            (
                Some(strings.nav_group_power),
                &[
                    (Section::Modes, strings.settings_section_modes),
                    (Section::PowerButton, strings.settings_section_power_button),
                    (Section::SleepBattery, strings.settings_section_sleep),
                ],
            ),
            (
                Some(strings.nav_group_hardware),
                &[
                    (Section::Hardware, strings.settings_section_hardware),
                    (Section::Display, strings.settings_section_display),
                    (Section::Devices, strings.settings_section_devices),
                    (Section::ThrottleStop, strings.settings_section_throttlestop),
                ],
            ),
            (
                Some(strings.nav_group_input),
                &[
                    (Section::Hotkeys, strings.settings_section_hotkeys),
                    (Section::Hooks, strings.settings_section_hooks),
                ],
            ),
            (
                Some(strings.nav_group_application),
                &[
                    (Section::Automation, strings.settings_section_automation),
                    (Section::AgentDisplay, strings.settings_section_agent),
                    (Section::Widget, strings.settings_section_widget),
                    (Section::About, strings.settings_section_about),
                ],
            ),
        ];

        let full = ui.max_rect();
        let current_section = self.settings.as_ref().map(|s| s.section).unwrap_or(Section::General);
        let mut picked = None;
        // Compact layout: below 640 logical points the side rail becomes a
        // grouped top ComboBox so the content keeps the full window width.
        let narrow = full.width() < 640.0;
        let content_top = if narrow {
            let nav_rect = egui::Rect::from_min_size(full.min, Vec2::new(full.width(), 46.0));
            let mut nav_ui =
                ui.new_child(egui::UiBuilder::new().max_rect(nav_rect.shrink2(Vec2::new(14.0, 8.0))));
            nav_ui.horizontal(|ui| {
                let current_label = groups
                    .iter()
                    .flat_map(|(_, items)| items.iter())
                    .find(|(section, _)| *section == current_section)
                    .map(|(_, label)| *label)
                    .unwrap_or(strings.settings_section_general);
                egui::ComboBox::from_id_salt("settings-nav")
                    .selected_text(egui::RichText::new(current_label).size(13.0))
                    .show_ui(ui, |ui| {
                        for (group_label, items) in groups.iter() {
                            if let Some(group_label) = group_label {
                                ui.label(
                                    egui::RichText::new(group_label.to_uppercase())
                                        .size(10.0)
                                        .strong()
                                        .color(theme::text_secondary()),
                                );
                            }
                            for (section, label) in items.iter().copied() {
                                if ui
                                    .selectable_label(section == current_section, label)
                                    .clicked()
                                {
                                    picked = Some(section);
                                }
                            }
                            ui.separator();
                        }
                    });
            });
            nav_rect.max.y
        } else {
            // 190 px rail, independently scrollable so a short window never
            // clips the navigation itself.
            let rail = egui::Rect::from_min_size(full.min, Vec2::new(190.0, full.height()));
            ui.painter().rect_filled(rail, 0.0, Color32::from_rgb(21, 24, 31));
            let mut rail_ui =
                ui.new_child(egui::UiBuilder::new().max_rect(rail.shrink2(Vec2::new(10.0, 10.0))));
            egui::ScrollArea::vertical()
                .id_salt("settings-rail")
                .auto_shrink([false, false])
                .show(&mut rail_ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    for (group_label, items) in groups.iter() {
                        if let Some(group_label) = group_label {
                            ui.add_space(9.0);
                            ui.label(
                                egui::RichText::new(group_label.to_uppercase())
                                    .size(10.0)
                                    .strong()
                                    .color(theme::text_secondary()),
                            );
                            ui.add_space(3.0);
                        }
                        for (section, label) in items.iter().copied() {
                            let selected = section == current_section;
                            let (rect, response) = ui.allocate_exact_size(
                                Vec2::new(ui.available_width(), 28.0),
                                egui::Sense::click(),
                            );
                            if selected {
                                ui.painter().rect_filled(
                                    rect,
                                    6.0,
                                    theme::ui_accent().gamma_multiply(0.22),
                                );
                                // Shape redundancy for selection: the accent
                                // spine stays visible even where the subtle
                                // fill reads poorly.
                                ui.painter().rect_filled(
                                    egui::Rect::from_min_size(
                                        rect.min,
                                        Vec2::new(3.0, rect.height()),
                                    ),
                                    2.0,
                                    theme::ui_accent().gamma_multiply(1.2),
                                );
                            } else if response.is_pointer_button_down_on() {
                                ui.painter().rect_filled(
                                    rect,
                                    6.0,
                                    theme::ui_accent().gamma_multiply(0.14),
                                );
                            } else if response.hovered() {
                                ui.painter().rect_filled(rect, 6.0, theme::card_fill_hover());
                            }
                            ui.painter().text(
                                Pos2::new(rect.min.x + 11.0, rect.center().y),
                                Align2::LEFT_CENTER,
                                label,
                                FontId::proportional(13.0),
                                if selected {
                                    theme::text_primary()
                                } else {
                                    theme::text_secondary()
                                },
                            );
                            response.widget_info(|| {
                                egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), label)
                            });
                            if response.clicked() {
                                picked = Some(section);
                            }
                            ui.add_space(1.0);
                        }
                    }
                });
            full.min.y
        };
        if let Some(section) = picked {
            self.navigate_settings_section(section);
        }

        let content_rect = if narrow {
            egui::Rect::from_min_max(Pos2::new(full.min.x, content_top), full.max)
        } else {
            egui::Rect::from_min_max(Pos2::new(full.min.x + 190.0, full.min.y), full.max)
        };
        // Round-24 readability: cap the document column. Full-bleed settings
        // text on a wide window reads as a stretched ribbon with dead space;
        // every OS settings surface converged on a bounded measure.
        let capped_width = content_rect.width().min(660.0);
        let centered = egui::Rect::from_min_size(
            content_rect.min,
            Vec2::new(capped_width, content_rect.height()),
        );
        let mut content_ui =
            ui.new_child(egui::UiBuilder::new().max_rect(centered.shrink2(Vec2::new(18.0, 14.0))));
        // Section-scoped scroll positions: every section keeps its own
        // offset instead of inheriting wherever the previous one left off.
        egui::ScrollArea::vertical()
            .id_salt(("settings-scroll", current_section))
            .show(&mut content_ui, |ui| {
                let section = self.settings.as_ref().map(|s| s.section).unwrap_or(Section::General);
                match section {
                    Section::General => self.render_settings_general(ui),
                    Section::Modes => self.render_settings_modes(ui),
                    Section::PowerButton => self.render_settings_power_button(ui),
                    Section::SleepBattery => self.render_settings_sleep(ui),
                    Section::Hardware => self.render_settings_hardware(ui),
                    Section::Display => self.render_settings_display(ui),
                    Section::Devices => self.render_settings_devices(ui),
                    Section::Hotkeys => self.render_settings_hotkeys(ui),
                    Section::Automation => self.render_settings_automation(ui),
                    Section::AgentDisplay => self.render_settings_agent(ui),
                    Section::Widget => self.render_settings_widget(ui),
                    Section::ThrottleStop => self.render_settings_throttlestop(ui),
                    Section::Hooks => self.render_settings_hooks(ui),
                    Section::About => self.render_settings_about(ui),
                }
            });

        // The decorated window repaints only on events; text input and the
        // rail already generate those. No periodic repaint here.
    }

    // ---------------------------------------------------------------------
    // Sections
    // ---------------------------------------------------------------------

    /// The one place section changes happen: leaving any section closes an
    /// armed two-click confirm, and re-entering the display page
    /// invalidates its caches so the page re-reads live state rather than
    /// trusting stale facts. While a helper op or a trial is live the
    /// display page owns them — its frames are the only poller, so
    /// navigation away is refused entirely.
    fn navigate_settings_section(&mut self, section: Section) {
        let Some(state) = self.settings.as_mut() else {
            return;
        };
        if state.section == section {
            return;
        }
        state.display_pending = None;
        state.section = section;
        if section == Section::Display {
            state.display_status = None;
            state.display_signal = None;
            state.display_eligible = None;
        }
    }

    fn render_settings_general(&mut self, ui: &mut egui::Ui) {
        let strings = crate::i18n::strings(self.lang);
        heading(ui, strings.settings_section_general);

        // Round-15 machine status dashboard — the Tesla Vehicle-Info move:
        // the home section opens on what the machine IS doing, live, before
        // any setting. Data rides the 1 Hz settings cadence; every cell
        // degrades independently and nothing is invented. The accent edge
        // follows the active power mode.
        {
            let battery = self.settings.as_ref().and_then(|state| state.live_battery);
            let cpu_percent = self.settings.as_ref().and_then(|state| state.live_cpu_percent);
            let cpu_mhz = self.settings.as_ref().and_then(|state| state.live_cpu_mhz);
            let fan = self.hw_snapshot.as_ref().map(|snapshot| snapshot.fan.clone());
            let effective_mode = self.effective_mode;
            let switching_to = self.switching_to;
            let accent = effective_mode.or(switching_to).map(theme::mode_accent);
            settings_card_accent(ui, accent, |ui| {
                paint_machine_status(
                    ui,
                    strings,
                    effective_mode,
                    switching_to,
                    battery,
                    cpu_percent,
                    cpu_mhz,
                    fan,
                );
            });
        }

        // Honest telemetry state: an unreachable service or a missing
        // snapshot gets a warning that leads somewhere; a snapshot still in
        // flight gets a quiet loading line instead of alarm.
        let hw_missing = self.hw_snapshot.is_none()
            && !self.hw_snapshot_loading
            && self.hw_snapshot_error.is_some();
        let hw_loading = self.hw_snapshot.is_none() && self.hw_snapshot_loading;
        let agent_on = self.store.config.agent_mode;
        if hw_missing || hw_loading || agent_on {
            settings_card(ui, |ui| {
                if hw_loading {
                    ui.label(
                        egui::RichText::new(strings.ov_hw_loading)
                            .size(11.0)
                            .color(theme::text_secondary()),
                    );
                }
                if hw_missing {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(
                            egui::RichText::new(strings.ov_hw_missing)
                                .size(11.0)
                                .color(Color32::from_rgb(235, 170, 90)),
                        );
                        if ui
                            .link(egui::RichText::new(strings.settings_section_hardware).size(11.0))
                            .clicked()
                        {
                            self.navigate_settings_section(Section::Hardware);
                        }
                    });
                }
                if agent_on {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(
                            egui::RichText::new(strings.ov_agent_lid_notice)
                                .size(11.0)
                                .color(theme::text_secondary()),
                        );
                        if ui
                            .link(egui::RichText::new(strings.settings_section_agent).size(11.0))
                            .clicked()
                        {
                            self.navigate_settings_section(Section::AgentDisplay);
                        }
                    });
                }
            });
        }

        // Section shortcuts: the three destinations a returning user most
        // often opens the window for.
        settings_card(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                for (section, label) in [
                    (Section::Hardware, strings.settings_section_hardware),
                    (Section::Display, strings.settings_section_display),
                    (Section::Modes, strings.settings_section_modes),
                ] {
                    if ui.link(egui::RichText::new(label).size(11.5)).clicked() {
                        self.navigate_settings_section(section);
                    }
                    ui.add_space(10.0);
                }
            });
        });

        settings_card(ui, |ui| {
            let mut autostart = self.store.config.autostart;
            let response = checkbox(ui, &mut autostart, strings.settings_autostart);
            if response {
                self.toggle_autostart();
            }
            caption(ui, strings.settings_autostart_desc);
        });

        settings_card(ui, |ui| {
            ui.label(egui::RichText::new(strings.settings_language).color(theme::text_primary()));
            let current = self.store.config.language;
            let auto_label = strings.settings_language_auto;
            let selected_text = match current {
                crate::config::Language::Auto => auto_label,
                crate::config::Language::Ru => "Русский",
                crate::config::Language::En => "English",
            };
            let mut chosen = None;
            egui::ComboBox::from_id_salt("language-combo")
                .selected_text(selected_text)
                .show_ui(ui, |ui| {
                    for (value, label) in [
                        (crate::config::Language::Auto, auto_label),
                        (crate::config::Language::Ru, "Русский"),
                        (crate::config::Language::En, "English"),
                    ] {
                        if ui.selectable_label(current == value, label).clicked() {
                            chosen = Some(value);
                        }
                    }
                });
            if let Some(language) = chosen {
                self.settings_actions.push(SettingsAction::SetLanguage(language));
            }
        });
    }

    fn render_settings_modes(&mut self, ui: &mut egui::Ui) {
        let strings = crate::i18n::strings(self.lang);
        heading(ui, strings.settings_section_modes);
        caption(ui, strings.settings_modes_intro);
        ui.add_space(4.0);
        // Honesty documentation (validation defect D6): the user must know the
        // schemes are custom, not stock, and what that implies.
        note_box(ui, strings.settings_modes_honesty_note);
        ui.add_space(8.0);

        for mode in Mode::ALL {
            let name = match mode {
                Mode::Eco => strings.mode_eco,
                Mode::Normal => strings.mode_normal,
                Mode::Max => strings.mode_max,
            };
            // Round-15 visual hierarchy: the active mode's card carries the
            // accent as a left hairline over a faintly tinted ground — the
            // Tesla drive-mode idiom, where the engaged mode reads at a
            // glance instead of hiding behind identical cards.
            let is_active = self.effective_mode == Some(mode);
            let accent = theme::mode_accent(mode).gamma_multiply(1.3);
            let fan_label = match self.store.config.hardware.fan_for(mode) {
                crate::config::FanModeConfig::Auto => strings.fan_mode_auto,
                crate::config::FanModeConfig::Quiet => strings.fan_mode_quiet,
                crate::config::FanModeConfig::Balanced => strings.fan_mode_balanced,
                crate::config::FanModeConfig::Performance => strings.fan_mode_performance,
                crate::config::FanModeConfig::Custom { .. } => strings.fan_mode_custom,
                crate::config::FanModeConfig::Manual { .. } => strings.fan_mode_manual,
            };
            settings_card_accent(ui, is_active.then_some(accent), |ui| {
            ui.horizontal(|ui| {
                let (dot_rect, _) = ui.allocate_exact_size(Vec2::new(8.0, 8.0), egui::Sense::hover());
                ui.painter().circle_filled(dot_rect.center(), 4.0, theme::mode_accent(mode).gamma_multiply(1.3));
                ui.label(
                    egui::RichText::new(name)
                        .size(14.5)
                        .strong()
                        .color(theme::mode_accent(mode).gamma_multiply(1.3)),
                );
            });
            // Fan-policy cross-link: the per-mode fan policy lives in the
            // Hardware section, but its effect is part of what this mode IS.
            // Surfacing it here turns three identical cards into three
            // distinguishable machine behaviors. Quiet line, no control —
            // the control stays in Hardware where the telemetry is.
            ui.horizontal(|ui| {
                ui.label(
                    egui::RichText::new(strings.settings_modes_fan_line)
                        .size(10.0)
                        .color(theme::text_secondary()),
                );
                ui.label(
                    egui::RichText::new(fan_label)
                        .size(10.0)
                        .color(theme::text_primary()),
                );
            });
            ui.add_space(2.0);

            // es_preference dropdown
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new(strings.settings_es_label).color(theme::text_secondary()).size(11.5));
                let pref = self.store.config.modes.preference_for(mode);
                let label_of = |pref: EnergySaverPreference| match pref {
                    EnergySaverPreference::On => strings.settings_es_on,
                    EnergySaverPreference::Off => strings.settings_es_off,
                    EnergySaverPreference::None => strings.settings_es_none,
                };
                let mut chosen = None;
                egui::ComboBox::from_id_salt(("es-pref", mode.slug()))
                    .selected_text(label_of(pref))
                    .width(130.0)
                    .show_ui(ui, |ui| {
                        for value in [
                            EnergySaverPreference::On,
                            EnergySaverPreference::Off,
                            EnergySaverPreference::None,
                        ] {
                            if ui.selectable_label(pref == value, label_of(value)).clicked() {
                                chosen = Some(value);
                            }
                        }
                    });
                if let Some(value) = chosen {
                    self.settings_actions.push(SettingsAction::SetEsPreference(mode, value));
                }
            });

            // brightness override — persistent edit buffers live in the
            // settings state; applying on every completed keystroke batch is
            // deliberate (immediate-apply product rule).
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new(strings.settings_brightness_label).color(theme::text_secondary()).size(11.5));
                let index = match mode {
                    Mode::Eco => 0,
                    Mode::Normal => 1,
                    Mode::Max => 2,
                };
                let Some(state) = self.settings.as_mut() else { return };
                let buffer = &mut state.brightness_edits[index];
                let before = buffer.clone();
                let edit = egui::TextEdit::singleline(buffer)
                    .desired_width(130.0)
                    .hint_text(strings.settings_brightness_unmanaged);
                let response = ui.add(edit);
                let buffer_now = &self.settings.as_ref().unwrap().brightness_edits[index];
                if *buffer_now != before || response.lost_focus() {
                    let trimmed = buffer_now.trim();
                    let effective = if trimmed.is_empty() {
                        None
                    } else {
                        trimmed.parse::<u32>().ok().map(|v| v.min(100))
                    };
                    if effective != self.store.config.modes.slot(mode).brightness {
                        self.settings_actions
                            .push(SettingsAction::SetBrightness(mode, effective));
                    }
                }
                if self.store.config.modes.slot(mode).brightness.is_some()
                    && ui.small_button("×").clicked()
                {
                    self.settings_actions.push(SettingsAction::SetBrightness(mode, None));
                    if let Some(state) = self.settings.as_mut() {
                        state.brightness_edits[index].clear();
                    }
                }
            });
            });
        }
        caption(ui, strings.settings_es_explained);
        ui.add_space(2.0);
        caption(ui, strings.settings_brightness_explained);
    }

    fn render_settings_power_button(&mut self, ui: &mut egui::Ui) {
        let strings = crate::i18n::strings(self.lang);
        heading(ui, strings.settings_section_power_button);
        caption(ui, strings.settings_pb_intro);
        ui.add_space(4.0);
        note_box(ui, strings.settings_pb_warning);
        ui.add_space(8.0);

        // Round 7: per-branch combo boxes — the Windows-native granularity
        // the radio group never expressed. Every change applies immediately
        // through the backup/apply worker chain.
        let pb_labels: [(PowerButtonAction, &str); 6] = [
            (PowerButtonAction::SystemDefault, strings.pb_system_default),
            (PowerButtonAction::DoNothing, strings.pb_do_nothing),
            (PowerButtonAction::DisplayOff, strings.pb_display_off),
            (PowerButtonAction::Sleep, strings.pb_sleep),
            (PowerButtonAction::Hibernate, strings.pb_hibernate),
            (PowerButtonAction::ShutDown, strings.pb_shut_down),
        ];
        settings_card(ui, |ui| {
        for ac_branch in [true, false] {
            let mut current = if ac_branch {
                self.store.config.power_button_action_ac
            } else {
                self.store.config.power_button_action_dc
            };
            let row_label = if ac_branch {
                strings.settings_pb_plugged_in
            } else {
                strings.settings_pb_on_battery
            };
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new(row_label).color(theme::text_primary()));
                egui::ComboBox::from_id_salt(if ac_branch { "pb-ac" } else { "pb-dc" })
                    .selected_text(
                        pb_labels
                            .iter()
                            .find(|(action, _)| *action == current)
                            .map(|(_, label)| *label)
                            .unwrap_or(strings.pb_system_default),
                    )
                    .show_ui(ui, |ui| {
                        for (action, label) in pb_labels {
                            ui.selectable_value(&mut current, action, label);
                        }
                    });
            });
            let stored = if ac_branch {
                self.store.config.power_button_action_ac
            } else {
                self.store.config.power_button_action_dc
            };
            if current != stored {
                self.settings_actions
                    .push(SettingsAction::SetPowerButtonBranch(ac_branch, current));
            }
        }
        });
        ui.add_space(6.0);

        // --- native lid-close actions (round 7, feature 3a) -----------------
        // Same per-branch shape as the power button, minus display-off:
        // powercfg rejects LIDACTION index 4 as malformed (measured).
        settings_card(ui, |ui| {
        subheading(ui, strings.settings_lid_header);
        caption(ui, strings.settings_lid_intro);
        ui.add_space(4.0);
        if crate::lid::force_nothing(
            self.store.config.agent_mode,
            self.store.config.lid_custom_action,
        ) {
            note_box(ui, strings.settings_lid_native_hidden_note);
            ui.add_space(4.0);
        }
        let native_labels: [(crate::lid::NativeLidAction, &str); 5] = [
            (crate::lid::NativeLidAction::SystemDefault, strings.pb_system_default),
            (crate::lid::NativeLidAction::DoNothing, strings.pb_do_nothing),
            (crate::lid::NativeLidAction::Sleep, strings.pb_sleep),
            (crate::lid::NativeLidAction::Hibernate, strings.pb_hibernate),
            (crate::lid::NativeLidAction::ShutDown, strings.pb_shut_down),
        ];
        for ac_branch in [true, false] {
            let mut current = if ac_branch {
                self.store.config.lid_action_ac
            } else {
                self.store.config.lid_action_dc
            };
            let row_label = if ac_branch {
                strings.settings_pb_plugged_in
            } else {
                strings.settings_pb_on_battery
            };
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new(row_label).color(theme::text_primary()));
                egui::ComboBox::from_id_salt(if ac_branch { "lid-ac" } else { "lid-dc" })
                    .selected_text(
                        native_labels
                            .iter()
                            .find(|(action, _)| *action == current)
                            .map(|(_, label)| *label)
                            .unwrap_or(strings.pb_system_default),
                    )
                    .show_ui(ui, |ui| {
                        for (action, label) in native_labels {
                            ui.selectable_value(&mut current, action, label);
                        }
                    });
            });
            let stored = if ac_branch {
                self.store.config.lid_action_ac
            } else {
                self.store.config.lid_action_dc
            };
            if current != stored {
                self.settings_actions
                    .push(SettingsAction::SetLidBranch(ac_branch, current));
            }
        }
        });
        ui.add_space(6.0);

        // --- custom lid-close behavior (round 7, feature 3b) -----------------
        settings_card(ui, |ui| {
        subheading(ui, strings.settings_lid_custom_header);
        caption(ui, strings.settings_lid_custom_intro);
        ui.add_space(4.0);
        let custom_labels: [(crate::lid::LidCustomAction, &str); 6] = [
            (
                crate::lid::LidCustomAction::SystemDefault,
                strings.lid_custom_system_default,
            ),
            (crate::lid::LidCustomAction::DoNothing, strings.lid_custom_do_nothing),
            (
                crate::lid::LidCustomAction::CycleModes,
                strings.lid_custom_cycle_modes,
            ),
            (
                crate::lid::LidCustomAction::SwitchMode,
                strings.lid_custom_switch_mode,
            ),
            (
                crate::lid::LidCustomAction::RunCommand,
                strings.lid_custom_run_command,
            ),
            (
                crate::lid::LidCustomAction::DisplayOff,
                strings.lid_custom_display_off,
            ),
        ];
        let mut custom = self.store.config.lid_custom_action;
        egui::ComboBox::from_id_salt("lid-custom")
            .selected_text(
                custom_labels
                    .iter()
                    .find(|(action, _)| *action == custom)
                    .map(|(_, label)| *label)
                    .unwrap_or(strings.lid_custom_system_default),
            )
            .show_ui(ui, |ui| {
                for (action, label) in custom_labels {
                    ui.selectable_value(&mut custom, action, label);
                }
            });
        if custom != self.store.config.lid_custom_action {
            self.settings_actions
                .push(SettingsAction::SetLidCustomAction(custom));
        }

        // Conditional parameter controls for the two parameterized actions.
        if self.store.config.lid_custom_action == crate::lid::LidCustomAction::SwitchMode {
            ui.horizontal(|ui| {
                ui.label(
                    egui::RichText::new(strings.settings_lid_mode_label)
                        .color(theme::text_primary()),
                );
                let mut slug = self.store.config.lid_custom_mode.clone();
                egui::ComboBox::from_id_salt("lid-custom-mode")
                    .selected_text(slug_label(&slug, strings))
                    .show_ui(ui, |ui| {
                        for mode in Mode::ALL {
                            if ui
                                .selectable_label(
                                    slug == mode.slug(),
                                    localized_mode_name(mode, strings),
                                )
                                .clicked()
                            {
                                slug = mode.slug().to_owned();
                            }
                        }
                    });
                if slug != self.store.config.lid_custom_mode {
                    self.settings_actions
                        .push(SettingsAction::SetLidCustomMode(slug));
                }
            });
        }
        if self.store.config.lid_custom_action == crate::lid::LidCustomAction::RunCommand {
            ui.horizontal(|ui| {
                ui.label(
                    egui::RichText::new(strings.settings_lid_command_label)
                        .color(theme::text_primary()),
                );
                if let Some(state) = self.settings.as_mut() {
                    let response = ui.add(
                        egui::TextEdit::singleline(&mut state.lid_command_edit)
                            .desired_width(320.0),
                    );
                    if response.changed() {
                        let command = state.lid_command_edit.clone();
                        self.settings_actions
                            .push(SettingsAction::SetLidCustomCommand(command));
                    }
                }
            });
        }
        ui.add_space(4.0);
        caption(ui, strings.settings_lid_precedence_note);
        });
    }


    /// Round-37 active-battery runtime surface. The immutable snapshot is
    /// cloned once per frame; rendering itself performs no journal or system
    /// reads. The open-session wall timer advances from its durable start
    /// timestamp, while measurement denominators remain snapshot-truth rather
    /// than being fake-refreshed in the UI.
    fn render_battery_runtime_section(
        &mut self,
        ui: &mut egui::Ui,
        strings: &crate::i18n::Strings,
    ) {
        // While this visible page is open, refresh durable minute facts about
        // once per minute. Hidden/tray operation never performs this work; the
        // timer itself repaints at half-minute cadence without journal parsing.
        let now_ms = unix_time_ms();
        let stale = self
            .battery_snapshot
            .as_ref()
            .is_some_and(|snapshot| now_ms - snapshot.loaded_unix_ms >= 60_000);
        if stale && !self.battery_snapshot_loading {
            self.refresh_battery_snapshot();
        }
        if self
            .battery_snapshot
            .as_ref()
            .and_then(|snapshot| snapshot.current_session.as_ref())
            .is_some()
        {
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_secs(30));
        }
        let snapshot = self.battery_snapshot.clone();
        let load_error = self.battery_snapshot_error.clone();
        let loading = self.battery_snapshot_loading;

        settings_card(ui, |ui| {
            subheading(ui, strings.settings_battery_runtime_header);
            if let Some(error) = load_error.as_deref() {
                ui.label(
                    egui::RichText::new(format!("{}: {error}", strings.settings_battery_error))
                        .size(11.0)
                        .color(Color32::from_rgb(235, 120, 90)),
                );
                return;
            }
            let Some(snapshot) = snapshot.as_ref() else {
                caption(
                    ui,
                    if loading {
                        strings.settings_battery_loading
                    } else {
                        strings.settings_battery_no_sessions
                    },
                );
                return;
            };
            if snapshot.sessions_total == 0 {
                caption(ui, strings.settings_battery_no_sessions);
                return;
            }

            let shown_session = snapshot
                .current_session
                .as_ref()
                .or(snapshot.last_completed_session.as_ref());
            let Some(session) = shown_session else {
                caption(ui, strings.settings_battery_no_sessions);
                return;
            };

            if session.open {
                let since_ms = (unix_time_ms() - session.start_unix_ms).max(0);
                ui.label(
                    egui::RichText::new(format!(
                        "{} · {}",
                        strings.settings_battery_current_on_battery,
                        battery_duration_text(since_ms, strings)
                    ))
                    .size(24.0)
                    .strong()
                    .color(theme::text_primary()),
                );
                caption(
                    ui,
                    &format!(
                        "{}: {}",
                        strings.settings_battery_since_unplug,
                        battery_duration_text(since_ms, strings)
                    ),
                );
            } else {
                ui.label(
                    egui::RichText::new(format!(
                        "{} · {}",
                        strings.settings_battery_last_session,
                        battery_duration_text(session.wall_ms, strings)
                    ))
                    .size(18.0)
                    .strong()
                    .color(theme::text_primary()),
                );
            }
            ui.add_space(5.0);

            egui::Grid::new("battery_runtime_facts")
                .num_columns(2)
                .spacing([16.0, 5.0])
                .show(ui, |ui| {
                    let row = |ui: &mut egui::Ui, label: &str, value: String| {
                        ui.label(
                            egui::RichText::new(label)
                                .size(11.0)
                                .color(theme::text_secondary()),
                        );
                        ui.label(
                            egui::RichText::new(value)
                                .size(11.0)
                                .color(theme::text_primary()),
                        );
                        ui.end_row();
                    };
                    row(
                        ui,
                        strings.settings_battery_active_time,
                        battery_duration_text(session.active_observed_ms, strings),
                    );
                    row(
                        ui,
                        strings.settings_battery_sleep_time,
                        battery_duration_text(session.sleep_ms, strings),
                    );
                    row(
                        ui,
                        strings.settings_battery_unobserved_time,
                        battery_duration_text(session.unobserved_awake_ms, strings),
                    );
                    row(
                        ui,
                        strings.settings_battery_used,
                        battery_used_text(session),
                    );
                    row(
                        ui,
                        strings.settings_battery_active_rate,
                        session
                            .active_percent_per_hour
                            .map(|rate| format!("{rate:.2}%/h"))
                            .unwrap_or_else(|| "—".to_owned()),
                    );
                    row(
                        ui,
                        strings.settings_battery_avg_power,
                        session
                            .avg_discharge_w
                            .map(|watts| format!("{watts:.1} W"))
                            .unwrap_or_else(|| "—".to_owned()),
                    );
                    row(
                        ui,
                        strings.settings_display_cpu_load,
                        session
                            .avg_cpu_percent
                            .map(|cpu| format!("{cpu:.0}%"))
                            .unwrap_or_else(|| "—".to_owned()),
                    );
                    row(
                        ui,
                        strings.panel_quick_brightness,
                        session
                            .avg_brightness_percent
                            .map(|brightness| format!("{brightness:.0}%"))
                            .unwrap_or_else(|| "—".to_owned()),
                    );
                    row(
                        ui,
                        strings.settings_battery_observed_energy,
                        session
                            .observed_energy_wh
                            .map(|wh| format!("{wh:.1} Wh"))
                            .unwrap_or_else(|| "—".to_owned()),
                    );
                });

            if let Some(rate) = snapshot.rolling.weighted_active_percent_per_hour {
                ui.add_space(4.0);
                ui.label(
                    egui::RichText::new(format!(
                        "{}: {rate:.2}%/h · {}: {}",
                        strings.settings_battery_rolling_rate,
                        strings.settings_battery_measured_sessions,
                        snapshot.rolling.measured_sessions
                    ))
                    .size(11.0)
                    .color(theme::text_primary()),
                );
            }
            ui.add_space(3.0);
            caption(ui, strings.settings_battery_coverage_note);
            if session.start_approximate {
                caption(ui, strings.settings_battery_approximate_start);
            }
            if session.end_approximate {
                caption(ui, strings.settings_battery_approximate_end);
            }
        });

        let Some(snapshot) = snapshot.as_ref() else {
            return;
        };
        if snapshot.sessions_total == 0 {
            return;
        }
        let context_session = snapshot
            .current_session
            .as_ref()
            .or(snapshot.last_completed_session.as_ref());
        settings_card(ui, |ui| {
            subheading(ui, strings.settings_battery_power_impact_header);
            caption(ui, strings.settings_battery_power_impact_note);
            ui.add_space(5.0);
            if let Some(session) = context_session {
                if session.minutes.len() >= 2 {
                    paint_battery_power_chart(ui, strings, &session.minutes);
                } else {
                    caption(ui, strings.settings_battery_no_timeline);
                }
            } else {
                caption(ui, strings.settings_battery_no_power_context);
            }

            if !snapshot.foreground.is_empty() {
                ui.add_space(7.0);
                ui.label(
                    egui::RichText::new(strings.settings_battery_foreground_header)
                        .size(11.5)
                        .strong()
                        .color(theme::text_primary()),
                );
                let total_ms: i64 = snapshot.foreground.iter().map(|stat| stat.observed_ms).sum();
                for stat in snapshot.foreground.iter().take(4) {
                    let share = if total_ms > 0 {
                        stat.observed_ms as f64 * 100.0 / total_ms as f64
                    } else {
                        0.0
                    };
                    let watts = stat
                        .avg_discharge_w
                        .map(|value| format!("{value:.1} W"))
                        .unwrap_or_else(|| "—".to_owned());
                    let cpu = stat
                        .avg_cpu_percent
                        .map(|value| format!("{value:.0}%"))
                        .unwrap_or_else(|| "—".to_owned());
                    let brightness = stat
                        .avg_brightness_percent
                        .map(|value| format!("{value:.0}%"))
                        .unwrap_or_else(|| "—".to_owned());
                    ui.label(
                        egui::RichText::new(format!(
                            "{} — {} ({share:.0}%) · {} {} · {} {} · {} {}",
                            stat.label,
                            battery_duration_text(stat.observed_ms, strings),
                            strings.settings_battery_avg_power,
                            watts,
                            strings.settings_display_cpu_load,
                            cpu,
                            strings.panel_quick_brightness,
                            brightness
                        ))
                        .size(10.5)
                        .color(theme::text_secondary()),
                    );
                }
            }

            if !snapshot.modes.is_empty() {
                ui.add_space(7.0);
                ui.label(
                    egui::RichText::new(strings.settings_battery_modes_header)
                        .size(11.5)
                        .strong()
                        .color(theme::text_primary()),
                );
                let total_ms: i64 = snapshot.modes.iter().map(|stat| stat.observed_ms).sum();
                for stat in snapshot.modes.iter().take(4) {
                    let share = if total_ms > 0 {
                        stat.observed_ms as f64 * 100.0 / total_ms as f64
                    } else {
                        0.0
                    };
                    let watts = stat
                        .avg_discharge_w
                        .map(|value| format!("{value:.1} W"))
                        .unwrap_or_else(|| "—".to_owned());
                    let label = match stat.label.as_str() {
                        "eco" => strings.mode_eco,
                        "normal" => strings.mode_normal,
                        "max" => strings.mode_max,
                        other => other,
                    };
                    ui.label(
                        egui::RichText::new(format!(
                            "{} — {} ({share:.0}%) · {} {}",
                            label,
                            battery_duration_text(stat.observed_ms, strings),
                            strings.settings_battery_avg_power,
                            watts
                        ))
                        .size(10.5)
                        .color(theme::text_secondary()),
                    );
                }
            }

            if snapshot.foreground.is_empty() && snapshot.modes.is_empty() {
                caption(ui, strings.settings_battery_no_power_context);
            }
        });
    }

    fn render_settings_sleep(&mut self, ui: &mut egui::Ui) {
        use crate::sleepremediate::{OperationAvailability, RemediationArea, RemediationOperation};

        let strings = crate::i18n::strings(self.lang);
        heading(ui, strings.settings_section_sleep);
        caption(ui, strings.settings_sleep_intro);
        ui.add_space(4.0);
        note_box(ui, strings.settings_sleep_data_note);
        ui.add_space(4.0);
        note_box(ui, strings.settings_sleep_hardware_limits);
        ui.add_space(8.0);

        self.render_battery_runtime_section(ui, strings);

        // Snapshot cloning is deliberate and cheap: at most eight UI sessions
        // plus capability structs. It keeps this render free of long-lived
        // borrows while buttons mutate app state and spawn workers.
        let snapshot = self.sleep_snapshot.clone();
        let remediation_busy = self.sleep_remediation_in_progress.is_some();

        let Some(snapshot) = snapshot.as_ref() else {
            if let Some(error) = self.sleep_snapshot_error.as_deref() {
                ui.label(
                    egui::RichText::new(format!("{}: {error}", strings.settings_sleep_error))
                        .size(11.0)
                        .color(Color32::from_rgb(235, 120, 90)),
                );
            } else {
                caption(ui, strings.settings_sleep_loading);
            }
            ui.add_space(10.0);
            self.render_sleep_report_controls(ui, strings);
            return;
        };

        settings_card(ui, |ui| {
            let average = snapshot
                .stats
                .weighted_percent_per_hour
                .map(|value| format!("{value:.2}%/h"))
                .unwrap_or_else(|| strings.panel_sleep_average_unknown.to_owned());
            ui.label(
                egui::RichText::new(format!(
                    "{}: {average} · {}: {}/{} · {}: {}",
                    strings.settings_sleep_weighted_average,
                    strings.settings_sleep_included_sessions,
                    snapshot.stats.included_sessions,
                    snapshot.stats.total_sessions,
                    strings.settings_sleep_no_measured_drop,
                    snapshot.stats.no_measured_drop_sessions
                ))
                .size(11.0)
                .color(theme::text_primary()),
            );
            if snapshot.stats.no_measured_drop_sessions > 0 {
                caption(ui, strings.settings_sleep_quantization_note);
            }
            // Round-15 drain visual: per-session bars replace the invisible
            // arithmetic behind the weighted average. Every bar is one real
            // measured sleep session — the same assess_drain the aggregate
            // uses, so chart and digits can never disagree.
            // Newest-first journal order: collect the newest fourteen
            // measured sessions, then reverse so bars run oldest → newest
            // left → right, the direction time reads.
            let mut measured: Vec<(f64, bool)> = Vec::new();
            for session in snapshot.recent_sessions.iter() {
                if let Some(measurement) = crate::sleepjournal::assess_drain(session) {
                    if measurement.ac_powered || measurement.direction == crate::sleepjournal::DrainDirection::Charge {
                        continue;
                    }
                    let quantized_zero = measurement.direction == crate::sleepjournal::DrainDirection::NoMeasuredDrop;
                    measured.push((measurement.percent_per_hour, quantized_zero));
                }
                if measured.len() >= 14 {
                    break;
                }
            }
            measured.reverse();
            if !measured.is_empty() {
                ui.add_space(6.0);
                paint_sleep_drain_chart(ui, strings, &measured);
            }
        });
        ui.add_space(4.0);

        // --- guardian thresholds ------------------------------------------------
        settings_card(ui, |ui| {
        subheading(ui, strings.settings_sleep_thresholds_header);
        for ac_branch in [true, false] {
            let mut minutes = if ac_branch {
                self.store.config.hibernate_after_sleep_minutes_ac
            } else {
                self.store.config.hibernate_after_sleep_minutes_dc
            };
            let label = if ac_branch {
                strings.settings_sleep_ac_label
            } else {
                strings.settings_sleep_dc_label
            };
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new(label).color(theme::text_primary()).size(11.5));
                let response = ui.add(
                    egui::DragValue::new(&mut minutes)
                        .range(0..=1440)
                        .speed(1.0)
                        .suffix(format!(" {}", strings.settings_sleep_minutes_suffix)),
                );
                if response.changed() {
                    if ac_branch {
                        self.store.config.hibernate_after_sleep_minutes_ac = minutes;
                    } else {
                        self.store.config.hibernate_after_sleep_minutes_dc = minutes;
                    }
                    crate::logging::log_line(&format!(
                        "sleep guardian {} threshold changed to {minutes} min",
                        if ac_branch { "AC" } else { "battery" }
                    ));
                    self.reconfigure_sleep_guardian();
                }
            });
        }
        caption(ui, strings.settings_sleep_never_hint);
        {
            let blockers = snapshot
                .capabilities
                .operational_auto_hibernate_blockers(crate::sleepguardian::GuardianThresholds {
                    ac_minutes: self.store.config.hibernate_after_sleep_minutes_ac,
                    dc_minutes: self.store.config.hibernate_after_sleep_minutes_dc,
                });
            if !blockers.is_empty() {
                ui.add_space(4.0);
                ui.label(
                    egui::RichText::new(strings.settings_sleep_guardian_blockers)
                        .size(11.0)
                        .color(Color32::from_rgb(235, 170, 90)),
                );
                for blocker in blockers {
                    ui.label(
                        egui::RichText::new(format!("• {}", blocker_text(blocker, strings)))
                            .size(10.5)
                            .color(theme::text_secondary()),
                    );
                }
            }
        }
        });
        ui.add_space(4.0);

        // --- capabilities and remediation ----------------------------------------
        settings_card(ui, |ui| {
        subheading(ui, strings.settings_sleep_capabilities_header);
        let caps = &snapshot.capabilities;
        if !caps.probe_errors.is_empty() {
            ui.label(
                egui::RichText::new(strings.settings_sleep_probe_errors)
                    .size(10.5)
                    .color(Color32::from_rgb(235, 170, 90)),
            );
            for error in caps.probe_errors.iter().take(4) {
                ui.label(
                    egui::RichText::new(error)
                        .size(9.5)
                        .color(theme::text_faint()),
                );
            }
            if caps.probe_errors.len() > 4 {
                caption(ui, "…");
            }
            ui.add_space(6.0);
        }

        // Hibernation: one-click enable when disabled, exact rollback when a
        // minibook-toolkit backup exists. Disabling hibernation is never offered as
        // a "fix"; it exists only as rollback of our enable write.
        let hibernate_state = match caps.hibernation {
            crate::sleepcap::HibernationStatus::Enabled => strings.settings_sleep_state_enabled,
            crate::sleepcap::HibernationStatus::Disabled => strings.settings_sleep_state_disabled,
            crate::sleepcap::HibernationStatus::Unsupported => strings.settings_sleep_state_unsupported,
            crate::sleepcap::HibernationStatus::Unknown => strings.settings_sleep_state_unknown,
        };
        ui.horizontal(|ui| {
            ui.label(
                egui::RichText::new(format!(
                    "{}: {hibernate_state}",
                    strings.settings_sleep_hibernation_label
                ))
                .size(11.5)
                .color(theme::text_primary()),
            );
            let availability = crate::sleepremediate::availability(caps, RemediationOperation::HibernateOn);
            if availability == OperationAvailability::Available {
                let button = ui.add_enabled(
                    !remediation_busy,
                    egui::Button::new(strings.settings_sleep_enable_hibernate),
                );
                if button.clicked() {
                    self.start_sleep_remediation_forward(RemediationArea::Hibernate);
                }
            }
            if self
                .store
                .config
                .windows
                .remediation_hibernate_original_enabled
                .is_some()
            {
                let rollback = ui.add_enabled(
                    !remediation_busy,
                    egui::Button::new(strings.settings_sleep_rollback),
                );
                if rollback.clicked() {
                    self.start_sleep_remediation_rollback(RemediationArea::Hibernate);
                }
            }
        });
        ui.add_space(6.0);

        // Fast Startup is a real toggle in both directions unless the
        // administrator force-on policy owns it. Whichever way the user writes,
        // the pre-write value is backed up first; rollback restores that exact
        // local value rather than guessing a factory default.
        let fast_state = match caps.fast_startup_effective_enabled() {
            Some(true) => strings.settings_sleep_state_enabled,
            Some(false) => strings.settings_sleep_state_disabled,
            None => strings.settings_sleep_state_unknown,
        };
        ui.horizontal(|ui| {
            ui.label(
                egui::RichText::new(format!(
                    "{}: {fast_state}",
                    strings.settings_sleep_fast_startup_label
                ))
                .size(11.5)
                .color(theme::text_primary()),
            );
            if let Some(enabled) = caps.fast_startup_effective_enabled() {
                let (operation, label) = if enabled {
                    (
                        RemediationOperation::FastStartupOff,
                        strings.settings_sleep_fast_startup_off,
                    )
                } else {
                    (
                        RemediationOperation::FastStartupOn,
                        strings.settings_sleep_fast_startup_on,
                    )
                };
                let availability = crate::sleepremediate::availability(caps, operation);
                if availability == OperationAvailability::Available {
                    let button = ui.add_enabled(!remediation_busy, egui::Button::new(label));
                    if button.clicked() {
                        self.start_sleep_remediation_operation(RemediationArea::FastStartup, operation);
                    }
                }
            }
            if self
                .store
                .config
                .windows
                .remediation_fast_startup_original_enabled
                .is_some()
            {
                let rollback = ui.add_enabled(
                    !remediation_busy,
                    egui::Button::new(strings.settings_sleep_rollback),
                );
                if rollback.clicked() {
                    self.start_sleep_remediation_rollback(RemediationArea::FastStartup);
                }
            }
        });
        caption(ui, strings.settings_sleep_fast_startup_explain);
        if caps.fast_startup_policy_forced_on == Some(true) {
            caption(ui, strings.settings_sleep_fast_startup_policy);
        }
        ui.add_space(8.0);

        // PlatformAoAcOverride is detection-gated. On this round's classic-S3
        // machine the control is intentionally absent and the reason is visible.
        if caps.aoac_override_relevant() {
            let aoac_state = match (caps.aoac_override_present, caps.aoac_override_value) {
                (Some(true), Some(value)) => format!("{} ({value})", strings.settings_sleep_state_present),
                (Some(false), _) => strings.settings_sleep_state_absent.to_owned(),
                _ => strings.settings_sleep_state_unknown.to_owned(),
            };
            ui.horizontal(|ui| {
                ui.label(
                    egui::RichText::new(format!(
                        "{}: {aoac_state}",
                        strings.settings_sleep_aoac_label
                    ))
                    .size(11.5)
                    .color(theme::text_primary()),
                );
                let availability = crate::sleepremediate::availability(
                    caps,
                    RemediationOperation::AoAcOverrideApply,
                );
                if availability == OperationAvailability::Available {
                    let button = ui.add_enabled(
                        !remediation_busy,
                        egui::Button::new(strings.settings_sleep_apply_aoac),
                    );
                    if button.clicked() {
                        self.start_sleep_remediation_forward(RemediationArea::AoAcOverride);
                    }
                }
                if self.store.config.windows.remediation_aoac_backup().is_some() {
                    let rollback = ui.add_enabled(
                        !remediation_busy,
                        egui::Button::new(strings.settings_sleep_rollback),
                    );
                    if rollback.clicked() {
                        self.start_sleep_remediation_rollback(RemediationArea::AoAcOverride);
                    }
                }
            });
            note_box(ui, strings.settings_sleep_aoac_explain);
        } else {
            ui.label(
                egui::RichText::new(format!(
                    "{}: {}",
                    strings.settings_sleep_aoac_label, strings.settings_sleep_aoac_not_needed
                ))
                .size(10.5)
                .color(theme::text_faint()),
            );
        }
        if remediation_busy {
            ui.label(
                egui::RichText::new(strings.settings_sleep_in_progress)
                    .size(10.5)
                    .color(Color32::from_rgb(126, 190, 235)),
            );
        }
        if !remediation_busy {
            if let Some(status) = self.sleep_remediation_status.as_ref() {
                use crate::sleepremediate::RemediationArea;
                let area_label = match status.area {
                    RemediationArea::Hibernate => strings.settings_sleep_hibernation_label,
                    RemediationArea::FastStartup => strings.settings_sleep_fast_startup_label,
                    RemediationArea::AoAcOverride => strings.settings_sleep_aoac_label,
                };
                let outcome = match status.kind {
                    SleepRemediationStatusKind::AlreadySatisfied => {
                        strings.settings_sleep_already_satisfied
                    }
                    SleepRemediationStatusKind::Completed => strings.settings_sleep_operation_done,
                    SleepRemediationStatusKind::Failed => strings.settings_sleep_operation_failed,
                };
                let rollback_suffix = if status.rollback {
                    format!(" ({})", strings.settings_sleep_rollback_state)
                } else {
                    String::new()
                };
                let color = match status.kind {
                    SleepRemediationStatusKind::Failed => Color32::from_rgb(232, 100, 100),
                    _ => theme::text_faint(),
                };
                ui.label(
                    egui::RichText::new(format!("{area_label}: {outcome}{rollback_suffix}"))
                        .size(10.0)
                        .color(color),
                );
                if !status.detail.is_empty() {
                    ui.label(
                        egui::RichText::new(&status.detail)
                            .size(9.5)
                            .color(theme::text_faint()),
                    );
                }
            }
        }
        });
        ui.add_space(4.0);

        self.render_sleep_report_controls(ui, strings);
        ui.add_space(4.0);

        // --- sessions -------------------------------------------------------------
        settings_card(ui, |ui| {
        subheading(ui, strings.settings_sleep_recent_header);
        if snapshot.recent_sessions.is_empty() {
            caption(ui, strings.panel_sleep_no_sessions);
        } else {
            for session in snapshot.recent_sessions.iter() {
                ui.label(
                    egui::RichText::new(detailed_sleep_session_line(session, strings))
                        .color(theme::text_secondary())
                        .font(FontId::monospace(10.2)),
                );
            }
        }
        if let Some(error) = snapshot.event_import_error.as_deref() {
            ui.label(
                egui::RichText::new(strings.settings_sleep_event_import_unavailable)
                    .size(10.0)
                    .color(Color32::from_rgb(235, 150, 90)),
            );
            ui.label(
                egui::RichText::new(error)
                    .size(9.5)
                    .color(theme::text_faint()),
            );
        }
        });
        ui.add_space(4.0);

        // --- raw Windows wake diagnostics ------------------------------------------
        settings_card(ui, |ui| {
        subheading(ui, strings.settings_sleep_wake_diagnostics_header);
        let mut any_diagnostics = false;
        if let Some(text) = snapshot.wake_diagnostics.lastwake_text.as_deref() {
            any_diagnostics = true;
            egui::CollapsingHeader::new(strings.settings_sleep_lastwake)
                .id_salt("sleep-lastwake")
                .show(ui, |ui| {
                    ui.label(
                        egui::RichText::new(text)
                            .color(theme::text_secondary())
                            .font(FontId::monospace(10.0)),
                    );
                });
        }
        if let Some(text) = snapshot.wake_diagnostics.waketimers_text.as_deref() {
            any_diagnostics = true;
            egui::CollapsingHeader::new(strings.settings_sleep_waketimers)
                .id_salt("sleep-waketimers")
                .show(ui, |ui| {
                    ui.label(
                        egui::RichText::new(text)
                            .color(theme::text_secondary())
                            .font(FontId::monospace(10.0)),
                    );
                });
        }
        if let Some(text) = snapshot.wake_diagnostics.wake_armed_devices_text.as_deref() {
            any_diagnostics = true;
            egui::CollapsingHeader::new(strings.settings_sleep_wake_armed_devices)
                .id_salt("sleep-wake-armed-devices")
                .show(ui, |ui| {
                    ui.label(
                        egui::RichText::new(text)
                            .color(theme::text_secondary())
                            .font(FontId::monospace(10.0)),
                    );
                });
        }
        for error in &snapshot.wake_diagnostics.errors {
            ui.label(
                egui::RichText::new(error)
                    .size(10.0)
                    .color(Color32::from_rgb(235, 150, 90)),
            );
        }
        if !any_diagnostics && snapshot.wake_diagnostics.errors.is_empty() {
            caption(ui, strings.settings_sleep_no_wake_diagnostics);
        }
        });
    }

    fn render_sleep_report_controls(&mut self, ui: &mut egui::Ui, strings: &crate::i18n::Strings) {
        settings_card(ui, |ui| {
        subheading(ui, strings.settings_sleep_report_button);
        if self.detailed_report_in_progress {
            ui.label(
                egui::RichText::new(strings.settings_sleep_report_in_progress)
                    .size(11.0)
                    .color(Color32::from_rgb(126, 190, 235)),
            );
        } else if ui.button(strings.settings_sleep_report_button).clicked() {
            self.generate_detailed_sleep_report();
        }
        match self.detailed_report_result.as_ref() {
            None => caption(ui, strings.settings_sleep_report_notrun),
            Some(Err(err)) => {
                ui.label(
                    egui::RichText::new(format!(
                        "{}: {err}",
                        strings.settings_sleep_report_failed
                    ))
                    .size(10.5)
                    .color(Color32::from_rgb(235, 120, 90)),
                );
            }
            Some(Ok(report)) => {
                ui.label(
                    egui::RichText::new(format!(
                        "{}: {}",
                        strings.settings_sleep_report_output,
                        report.output_dir.display()
                    ))
                    .size(10.0)
                    .color(theme::text_faint()),
                );
                for (name, outcome) in [
                    ("SleepStudy", &report.sleepstudy),
                    ("Energy", &report.energy),
                ] {
                    ui.label(
                        egui::RichText::new(format!("{name}: {}", report_outcome_text(outcome, strings)))
                            .size(10.2)
                            .color(theme::text_secondary()),
                    );
                }
                if !report.opened.is_empty() {
                    ui.label(
                        egui::RichText::new(format!(
                            "{}: {}",
                            strings.settings_sleep_report_opened,
                            report.opened.len()
                        ))
                        .size(10.0)
                        .color(theme::text_faint()),
                    );
                }
                for error in &report.open_errors {
                    ui.label(
                        egui::RichText::new(error)
                            .size(10.0)
                            .color(Color32::from_rgb(235, 150, 90)),
                    );
                }
            }
        }
        });
    }

    /// Global hotkeys section (round 10, phase 2). Rows are the fixed action
    /// set; capture records ctrl/alt/shift from the key event while the Win
    /// modifier is an explicit per-row toggle applied to the stored binding
    /// (egui/winit cannot report the Windows key as a held modifier, and
    /// win-combos would snap the settings window mid-capture — the toggle
    /// is the honest UX, not a workaround hidden from the user).
    fn render_settings_hotkeys(&mut self, ui: &mut egui::Ui) {
        let strings = crate::i18n::strings(self.lang);
        heading(ui, strings.settings_section_hotkeys);

        if !crate::hotkeys::platform_supported() {
            caption(ui, strings.settings_hotkeys_unsupported);
            return;
        }
        caption(ui, strings.settings_hotkeys_intro);
        ui.add_space(6.0);

        // Master switch. Off unregisters everything; the bindings themselves
        // stay stored so re-enabling restores exactly what the user had.
        settings_card(ui, |ui| {
            let mut enabled = self.store.config.hotkeys.enabled;
            if checkbox(ui, &mut enabled, strings.settings_hotkeys_enabled) {
                self.settings_actions.push(SettingsAction::SetHotkeysEnabled(enabled));
            }
        });

        // Capture input processing happens BEFORE row rendering so the key
        // event is consumed in the same frame regardless of row positions.
        // Errors persist in settings state (they must survive keyless frames)
        // and never end the capture — a mis-pressed finger adjustment is not
        // a cancel. Only a valid combo or Escape ends recording.
        let mut capture_done: Option<(crate::hotkeys::HotkeyAction, String)> = None;
        let mut capture_cancel = false;
        if let Some(action) = self.settings.as_ref().and_then(|s| s.hotkey_capture) {
            let events = ui.input(|input| input.events.clone());
            for event in &events {
                let egui::Event::Key {
                    key,
                    pressed: true,
                    modifiers,
                    ..
                } = event
                else {
                    continue;
                };
                if *key == egui::Key::Escape {
                    capture_cancel = true;
                    break;
                }
                let Some(code) = egui_key_to_hotkey(*key) else {
                    // Modifier-only presses produce no egui Key events at
                    // all, so any key event reaching here is a real key —
                    // just possibly one outside the supported set.
                    if let Some(state) = self.settings.as_mut() {
                        state.hotkey_capture_error =
                            Some(strings.settings_hotkeys_capture_unsupported_key.to_owned());
                    }
                    continue;
                };
                if !modifiers.ctrl && !modifiers.alt && !modifiers.shift {
                    if let Some(state) = self.settings.as_mut() {
                        state.hotkey_capture_error =
                            Some(strings.settings_hotkeys_capture_need_modifier.to_owned());
                    }
                    continue;
                }
                // Win is deliberately not captured here (see section docs);
                // it starts false and the per-row toggle adds it afterwards.
                let spec = crate::hotkeys::HotkeySpec {
                    ctrl: modifiers.ctrl,
                    alt: modifiers.alt,
                    shift: modifiers.shift,
                    win: false,
                    key: code,
                };
                capture_done = Some((action, spec.to_spec_string()));
                break;
            }
            if capture_done.is_some() || capture_cancel {
                if let Some(state) = self.settings.as_mut() {
                    state.hotkey_capture = None;
                    state.hotkey_capture_error = None;
                }
                self.settings_actions.push(SettingsAction::SetHotkeyCapture(false));
            }
            if let Some((action, spec_string)) = capture_done {
                self.settings_actions
                    .push(SettingsAction::SetHotkeyBinding(action, spec_string));
            }
        }

        // Parse truth once: rows, conflict detection and the registration
        // builder all consume the same states, so the UI can never disagree
        // with what actually registers.
        let parsed = self.store.config.hotkeys.parse_states();
        let valid_specs: Vec<(crate::hotkeys::HotkeyAction, crate::hotkeys::HotkeySpec)> = parsed
            .iter()
            .filter_map(|(action, state)| match state {
                crate::hotkeys::BindingState::Valid(spec) => Some((*action, *spec)),
                _ => None,
            })
            .collect();
        let duplicate_groups = crate::hotkeys::find_duplicates(&valid_specs);

        settings_card(ui, |ui| {
        for (action, state) in &parsed {
            let action = *action;
            let label = hotkey_action_label(action, strings);
            ui.horizontal(|ui| {
                ui.label(
                    egui::RichText::new(label)
                        .size(11.5)
                        .color(theme::text_primary()),
                );
            });
            ui.horizontal(|ui| {
                // Binding display: canonical spec text, or the dim unbound
                // marker. Invalid hand-edits render their raw string so the
                // user sees exactly what the file contains.
                let display = match state {
                    crate::hotkeys::BindingState::Unbound => {
                        strings.settings_hotkeys_unbound.to_owned()
                    }
                    crate::hotkeys::BindingState::Valid(spec) => spec.to_spec_string(),
                    crate::hotkeys::BindingState::Invalid(_) => {
                        self.store.config.hotkeys.binding_for(action).to_owned()
                    }
                };
                let color = match state {
                    crate::hotkeys::BindingState::Unbound => theme::text_faint(),
                    crate::hotkeys::BindingState::Valid(_) => theme::text_primary(),
                    crate::hotkeys::BindingState::Invalid(_) => {
                        Color32::from_rgb(235, 120, 90)
                    }
                };
                // Valid bindings render as physical keycaps — the visual
                // language of what the fingers actually do. Unbound/invalid
                // states keep the quiet text chip: there are no keys to draw.
                if let crate::hotkeys::BindingState::Valid(spec) = state {
                    let spec_string = spec.to_spec_string();
                    let width = keycap_row_width(ui.painter(), &spec_string);
                    let (rect, _) = ui.allocate_exact_size(Vec2::new(width.max(150.0), 22.0), egui::Sense::hover());
                    paint_keycap_row(ui.painter(), rect.min, &spec_string);
                } else {
                    let (rect, _) = ui.allocate_exact_size(Vec2::new(150.0, 22.0), egui::Sense::hover());
                    ui.painter().rect_filled(rect, 5.0, theme::card_fill());
                    ui.painter().text(
                        Pos2::new(rect.min.x + 8.0, rect.center().y),
                        Align2::LEFT_CENTER,
                        display,
                        FontId::proportional(11.0),
                        color,
                    );
                }

                // Win toggle: flips the win bit of the stored binding in
                // place. Disabled when unbound — a modifier alone is never
                // a binding. The toggle reads and rewrites through the same
                // parse/serialize core, so the result is always canonical.
                if let crate::hotkeys::BindingState::Valid(spec) = state {
                    let win_label = strings.settings_hotkeys_win_key;
                    let galley = ui.painter().layout_no_wrap(
                        win_label.to_owned(),
                        FontId::proportional(10.5),
                        theme::text_primary(),
                    );
                    let width = galley.size().x + 12.0;
                    let (win_rect, win_response) =
                        ui.allocate_exact_size(Vec2::new(width, 22.0), egui::Sense::click());
                    let fill = if spec.win {
                        Color32::from_rgba_unmultiplied(88, 130, 200, 84)
                    } else if win_response.hovered() {
                        theme::card_fill_hover()
                    } else {
                        theme::card_fill()
                    };
                    ui.painter().rect_filled(win_rect, 5.0, fill);
                    theme::paint_pressed_overlay(
                        ui.painter(),
                        win_rect,
                        5.0,
                        win_response.is_pointer_button_down_on(),
                    );
                    ui.painter().text(
                        win_rect.center(),
                        Align2::CENTER_CENTER,
                        win_label,
                        FontId::proportional(10.5),
                        if spec.win { theme::text_primary() } else { theme::text_secondary() },
                    );
                    win_response.widget_info(|| {
                        egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), win_label)
                    });
                    if win_response.clicked() {
                        let mut updated = *spec;
                        updated.win = !updated.win;
                        self.settings_actions.push(SettingsAction::SetHotkeyBinding(
                            action,
                            updated.to_spec_string(),
                        ));
                    }
                }

                let capturing = self
                    .settings
                    .as_ref()
                    .is_some_and(|s| s.hotkey_capture == Some(action));
                let record_label = if capturing {
                    strings.settings_hotkeys_recording
                } else {
                    strings.settings_hotkeys_record
                };
                if theme::ghost_button(ui, record_label, None, 70.0).clicked() && !capturing {
                    if let Some(state) = self.settings.as_mut() {
                        state.hotkey_capture = Some(action);
                    }
                    self.settings_actions.push(SettingsAction::SetHotkeyCapture(true));
                }
                if !matches!(state, crate::hotkeys::BindingState::Unbound) {
                    if theme::ghost_button(ui, strings.settings_hotkeys_clear, None, 54.0).clicked() {
                        self.settings_actions.push(SettingsAction::SetHotkeyBinding(
                            action,
                            String::new(),
                        ));
                    }
                }
            });

            // Row-level honesty lines: capture errors, invalid specs,
            // internal duplicates, external registration conflicts.
            let capturing_this = self
                .settings
                .as_ref()
                .is_some_and(|s| s.hotkey_capture == Some(action));
            if capturing_this {
                if let Some(error) = self
                    .settings
                    .as_ref()
                    .and_then(|s| s.hotkey_capture_error.as_ref())
                {
                    ui.label(
                        egui::RichText::new(error.as_str())
                            .size(10.5)
                            .color(Color32::from_rgb(235, 120, 90)),
                    );
                }
            }
            if let crate::hotkeys::BindingState::Invalid(error) = state {
                ui.label(
                    egui::RichText::new(format!("{} {error}", strings.settings_hotkeys_invalid))
                        .size(10.5)
                        .color(Color32::from_rgb(235, 120, 90)),
                );
            }
            for group in &duplicate_groups {
                if group.contains(&action) {
                    let others: Vec<&str> = group
                        .iter()
                        .filter(|other| **other != action)
                        .map(|other| hotkey_action_label(*other, strings))
                        .collect();
                    ui.label(
                        egui::RichText::new(format!(
                            "{} {}",
                            strings.settings_hotkeys_conflict,
                            others.join(", ")
                        ))
                        .size(10.5)
                        .color(Color32::from_rgb(235, 190, 90)),
                    );
                }
            }
            if let Some((_, Err(error))) = self
                .hotkey_registration
                .iter()
                .find(|(registered, _)| *registered == action)
            {
                ui.label(
                    egui::RichText::new(error.as_str())
                        .size(10.5)
                        .color(Color32::from_rgb(235, 120, 90)),
                );
            }
            if action == crate::hotkeys::HotkeyAction::FanOverride {
                ui.label(
                    egui::RichText::new(strings.settings_hotkeys_fan_note)
                        .size(10.5)
                        .color(theme::text_faint()),
                );
            }
            ui.add_space(6.0);
        }
        });
    }

    /// Per-app automation section (round 10, phase 5). The honest contract
    /// is spelled out in the intro string itself: whitelist-only rules,
    /// transition-only action, manual override always wins, baseline
    /// restore on disengage. The live status line shows exactly what the
    /// automaton currently believes — idle, engaged (which process) or
    /// manually overridden (which process) — so the machine behavior is
    /// never a mystery the user has to guess at.
    fn render_settings_automation(&mut self, ui: &mut egui::Ui) {
        let strings = crate::i18n::strings(self.lang);
        heading(ui, strings.settings_section_automation);

        if !cfg!(windows) {
            caption(ui, strings.settings_automation_unsupported);
            return;
        }
        caption(ui, strings.settings_automation_intro);
        ui.add_space(6.0);

        settings_card(ui, |ui| {
        let mut enabled = self.store.config.automation.enabled;
        if checkbox(ui, &mut enabled, strings.settings_automation_enabled) {
            self.settings_actions
                .push(SettingsAction::SetAutomationEnabled(enabled));
        }
        ui.add_space(6.0);

        // Live automaton state — direct reads, zero caching, always exact.
        let status_text = if !self.store.config.automation.enabled {
            strings.settings_automation_state_disabled.to_owned()
        } else if let Some(engagement) = self.automation_automaton.engagement() {
            format!(
                "{} {} → {}",
                strings.settings_automation_state_engaged,
                engagement.process,
                localized_mode_name(engagement.applied, strings)
            )
        } else if let Some(suppressed) = self.automation_automaton.suppressed() {
            format!(
                "{} {}",
                strings.settings_automation_state_overridden, suppressed
            )
        } else {
            strings.settings_automation_state_idle.to_owned()
        };
        ui.horizontal(|ui| {
            ui.label(
                egui::RichText::new(status_text)
                    .size(11.0)
                    .color(theme::text_faint()),
            );
        });
        });

        settings_card(ui, |ui| {
        ui.horizontal(|ui| {
            ui.label(
                egui::RichText::new(strings.settings_automation_col_process)
                    .size(10.5)
                    .color(theme::text_faint()),
            );
        });

        // Rule rows. Text edits commit on focus loss or Enter through the
        // per-row mirrors; mode combos write directly.
        let rule_count = self.store.config.automation.rules.len();
        if let Some(state) = self.settings.as_mut() {
            if state.automation_process_edits.len() != rule_count {
                state.automation_process_edits = self
                    .store
                    .config
                    .automation
                    .rules
                    .iter()
                    .map(|rule| rule.process.clone())
                    .collect();
            }
        }
        let mut remove_index: Option<usize> = None;
        for index in 0..rule_count {
            ui.horizontal(|ui| {
                let committed = {
                    let Some(state) = self.settings.as_mut() else {
                        return;
                    };
                    let Some(buffer) = state.automation_process_edits.get_mut(index) else {
                        return;
                    };
                    let response = ui.add_sized(
                        [170.0, 20.0],
                        egui::TextEdit::singleline(buffer)
                            .hint_text(strings.settings_automation_process_hint)
                            .font(egui::TextStyle::Monospace),
                    );
                    // Focus loss commits (Enter included); per-keystroke writes
                    // never happen because half-typed names are not real rules.
                    if response.lost_focus() && !buffer.trim().is_empty() {
                        Some(buffer.trim().to_owned())
                    } else {
                        None
                    }
                };
                if let Some(process) = committed {
                    self.settings_actions
                        .push(SettingsAction::SetAutomationRuleProcess(index, process));
                }

                // Mode combo straight from the stored rule (invalid stored
                // slugs render as Normal visually but are inert in the
                // validated rule set — the rejected list explains).
                let stored = self.store.config.automation.rules[index].mode.clone();
                let current_mode = Mode::from_slug(&stored).unwrap_or(Mode::Normal);
                let mut chosen = current_mode;
                egui::ComboBox::from_id_salt(("automation-mode", index))
                    .selected_text(localized_mode_name(current_mode, strings))
                    .show_ui(ui, |ui| {
                        for mode in Mode::ALL {
                            ui.selectable_value(
                                &mut chosen,
                                mode,
                                localized_mode_name(mode, strings),
                            );
                        }
                    });
                if chosen != current_mode {
                    self.settings_actions
                        .push(SettingsAction::SetAutomationRuleMode(index, chosen));
                }

                if ui
                    .add(egui::Button::new(egui::RichText::new("×").size(13.0)))
                    .clicked()
                {
                    remove_index = Some(index);
                }
            });
        }
        if let Some(index) = remove_index {
            self.settings_actions
                .push(SettingsAction::RemoveAutomationRule(index));
        }

        ui.add_space(4.0);
        if ui.button(strings.settings_automation_add_rule).clicked() {
            self.settings_actions.push(SettingsAction::AddAutomationRule);
        }

        // Validation fallout, honestly enumerated: rules that parse but do
        // not validate never silently apply — and never silently vanish.
        let (_, rejected) = self.store.config.automation.effective_rules();
        if !rejected.is_empty() {
            ui.add_space(6.0);
            ui.label(
                egui::RichText::new(strings.settings_automation_rejected)
                    .size(10.5)
                    .color(Color32::from_rgb(235, 120, 90)),
            );
            for line in rejected {
                ui.label(
                    egui::RichText::new(line)
                        .size(10.5)
                        .color(Color32::from_rgb(235, 120, 90)),
                );
            }
        }
        });
    }

    fn render_settings_agent(&mut self, ui: &mut egui::Ui) {
        let strings = crate::i18n::strings(self.lang);
        heading(ui, strings.settings_section_agent);

        settings_card(ui, |ui| {
        let mut agent = self.store.config.agent_mode;
        if checkbox(ui, &mut agent, strings.settings_agent_mode) {
            let next = !self.store.config.agent_mode;
            self.set_agent_mode(next);
        }
        caption(ui, strings.settings_agent_desc);
        ui.add_space(8.0);

        let mut keep = self.store.config.keep_screen_on;
        if checkbox(ui, &mut keep, strings.settings_keep_screen) {
            let next = !self.store.config.keep_screen_on;
            self.set_keep_screen_on(next);
        }
        caption(ui, strings.settings_keep_screen_desc);
        ui.add_space(8.0);

        if ui
            .button(strings.settings_display_off_now)
            .on_hover_text(strings.display_off_wake_hint)
            .clicked()
        {
            self.display_off_now();
        }
        });
    }

    fn render_settings_widget(&mut self, ui: &mut egui::Ui) {
        let strings = crate::i18n::strings(self.lang);
        heading(ui, strings.settings_section_widget);

        // Round-15 live widget preview: the real `show_widget` render path
        // embedded read-only, fed by the same 1 Hz live cache as the
        // machine dashboard. Display-item toggles below re-shape this
        // preview on the very next frame — configuration surfaces should
        // show the thing being configured, not describe it. Actions the
        // replica produces are deliberately dropped: this is a mirror of
        // the widget, not a second control surface for mode switching.
        {
            let live = crate::widget::WidgetLive {
                battery: self.settings.as_ref().and_then(|state| state.live_battery),
                cpu_percent: self.settings.as_ref().and_then(|state| state.live_cpu_percent),
                cpu_mhz: self.settings.as_ref().and_then(|state| state.live_cpu_mhz),
            };
            let effective_mode = self.effective_mode;
            let agent = self.store.config.agent_mode;
            let keep = self.store.config.keep_screen_on;
            let opacity = self.store.config.widget_opacity;
            let display = self.store.config.display;
            settings_card(ui, |ui| {
                caption(ui, strings.settings_widget_preview);
                ui.add_space(4.0);
                let size = Vec2::new(crate::widget::WIDGET_SIZE[0], crate::widget::WIDGET_SIZE[1]);
                let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
                let mut preview_ui = ui.new_child(egui::UiBuilder::new().max_rect(rect));
                let _dropped_actions = crate::widget::show_widget(
                    &mut preview_ui,
                    effective_mode,
                    agent,
                    keep,
                    None,
                    false,
                    "",
                    strings,
                    opacity,
                    &live,
                    display,
                );
            });
        }

        settings_card(ui, |ui| {
        let mut visible = self.widget.visible;
        if checkbox(ui, &mut visible, strings.settings_widget_visible) {
            self.toggle_widget_clicked = true;
        }
        ui.add_space(4.0);

        let mut on_top = self.store.config.widget_always_on_top;
        if checkbox(ui, &mut on_top, strings.settings_widget_on_top) {
            self.settings_actions.push(SettingsAction::ToggleWidgetOnTop);
        }
        ui.add_space(8.0);

        ui.label(egui::RichText::new(strings.settings_widget_opacity).color(theme::text_primary()));
        let mut opacity = self.store.config.widget_opacity;
        if ui
            .add(egui::Slider::new(&mut opacity, 0.3..=1.0).fixed_decimals(2))
            .changed()
        {
            self.settings_actions.push(SettingsAction::SetOpacity(opacity));
        }
        });
        ui.add_space(4.0);

        // --- display-item customization (round 7, feature 2) ---------------
        // Every toggle is live-applied: panel and widget rendering read the
        // config on every frame, and the panel window shrinks/grows with the
        // remaining content. Direct config mutation plus save — no window or
        // worker involvement, so no deferred action is needed.
        settings_card(ui, |ui| {
        subheading(ui, strings.settings_display_items_header);
        ui.add_space(4.0);
        let rows: [(bool, &'static str); 10] = [
            (
                self.store.config.display.battery_percent,
                strings.settings_display_battery_percent,
            ),
            (
                self.store.config.display.watts,
                strings.settings_display_watts,
            ),
            (
                self.store.config.display.time_remaining,
                strings.settings_display_time_remaining,
            ),
            (
                self.store.config.display.cpu_load,
                strings.settings_display_cpu_load,
            ),
            (
                self.store.config.display.cpu_freq,
                strings.settings_display_cpu_freq,
            ),
            (
                self.store.config.display.battery_details,
                strings.settings_display_battery_details,
            ),
            (
                self.store.config.display.gpu,
                strings.settings_display_gpu,
            ),
            (
                self.store.config.display.memory,
                strings.settings_display_memory,
            ),
            (
                self.store.config.display.effective_state,
                strings.settings_display_effective_state,
            ),
            (
                self.store.config.display.hardware_telemetry,
                strings.settings_display_hardware,
            ),
        ];
        let mut changed = false;
        // Fixed-order rows: the index IS the field identity, no matching needed.
        for (index, (value, label)) in rows.into_iter().enumerate() {
            let mut v = value;
            if checkbox(ui, &mut v, label) {
                let display = &mut self.store.config.display;
                match index {
                    0 => display.battery_percent = v,
                    1 => display.watts = v,
                    2 => display.time_remaining = v,
                    3 => display.cpu_load = v,
                    4 => display.cpu_freq = v,
                    5 => display.battery_details = v,
                    6 => display.gpu = v,
                    7 => display.memory = v,
                    8 => display.effective_state = v,
                    _ => display.hardware_telemetry = v,
                }
                changed = true;
            }
        }
        if changed {
            self.save_config();
        }
        ui.add_space(4.0);
        caption(ui, strings.settings_display_watts_note);
        });
    }

    fn render_settings_hardware(&mut self, ui: &mut egui::Ui) {
        let strings = crate::i18n::strings(self.lang);
        heading(ui, strings.settings_section_hardware);
        caption(ui, strings.settings_hw_intro);
        ui.add_space(6.0);

        // First visit triggers exactly one snapshot query; afterwards either
        // data or an honest error exists, so this never becomes a poll.
        let needs_initial_query = self.hw_snapshot.is_none()
            && self.hw_snapshot_error.is_none()
            && !self.hw_snapshot_loading;
        if needs_initial_query {
            self.settings_actions.push(SettingsAction::RequestHwSnapshot);
        }

        // --- system specification sheet ------------------------------------
        // Static machine identity, deliberately the first card on the page:
        // every control below acts on THIS machine, so the machine introduces
        // itself first. Collected once per settings session — the facts are
        // boot-static except storage free space, which a page re-enter
        // refreshes cheaply.
        if self.sysinfo_cache.is_none() {
            self.sysinfo_cache = Some(crate::sysinfo::collect());
        }
        if let Some(info) = self.sysinfo_cache.clone() {
            settings_card(ui, |ui| {
                subheading(ui, strings.settings_hw_sysinfo_header);
                egui::Grid::new("sysinfo_spec_grid")
                    .num_columns(2)
                    .spacing([14.0, 5.0])
                    .show(ui, |ui| {
                        let row = |ui: &mut egui::Ui, label: &str, value: String| {
                            if value.is_empty() {
                                return;
                            }
                            ui.label(
                                egui::RichText::new(label)
                                    .size(11.0)
                                    .color(theme::text_secondary()),
                            );
                            ui.label(
                                egui::RichText::new(value)
                                    .size(11.0)
                                    .color(theme::text_primary()),
                            );
                            ui.end_row();
                        };
                        let machine = format!(
                            "{} {}",
                            info.machine_manufacturer.trim(),
                            info.machine_product.trim()
                        )
                        .trim()
                        .to_owned();
                        row(ui, strings.settings_hw_sys_machine, machine);
                        let cpu_threads = if matches!(self.lang, crate::i18n::Lang::Ru) {
                            format!("{} {}", info.logical_processors, crate::i18n::ru_threads(info.logical_processors))
                        } else {
                            format!("{} threads", info.logical_processors)
                        };
                        let cpu = if info.cpu_brand.is_empty() {
                            String::new()
                        } else if info.logical_processors > 0 {
                            format!("{} · {cpu_threads}", info.cpu_brand)
                        } else {
                            info.cpu_brand.clone()
                        };
                        row(ui, strings.settings_hw_sys_cpu, cpu);
                        let memory = if info.ram_total_bytes > 0 {
                            format!("{} GB", crate::sysinfo::format_gb(info.ram_total_bytes))
                        } else {
                            String::new()
                        };
                        row(ui, strings.settings_hw_sys_memory, memory);
                        let gpu = if info.gpu.description.is_empty() {
                            String::new()
                        } else if info.gpu.driver_version.is_empty() {
                            info.gpu.description.clone()
                        } else {
                            format!(
                                "{} · {} ({})",
                                info.gpu.description, info.gpu.driver_version, info.gpu.driver_date
                            )
                        };
                        row(ui, strings.settings_hw_sys_graphics, gpu);
                        let bios = if info.bios_version.is_empty() {
                            String::new()
                        } else {
                            let vendor = if info.bios_vendor.is_empty() {
                                String::new()
                            } else {
                                format!("{} ", info.bios_vendor.trim())
                            };
                            let date = if info.bios_date.is_empty() {
                                String::new()
                            } else {
                                format!(" ({})", info.bios_date)
                            };
                            format!("{vendor}{}{date}", info.bios_version.trim())
                        };
                        row(ui, strings.settings_hw_sys_bios, bios);
                        let windows = if info.windows_product.is_empty() {
                            String::new()
                        } else {
                            let edition = if info.windows_display_version.is_empty() {
                                info.windows_product.clone()
                            } else {
                                format!("{} {}", info.windows_product, info.windows_display_version)
                            };
                            if info.windows_build.is_empty() {
                                edition
                            } else {
                                format!("{edition} · {}", info.windows_build)
                            }
                        };
                        row(ui, strings.settings_hw_sys_windows, windows);
                        let display = info.display_mode.map_or(String::new(), |(w, h, hz)| {
                            format!("{w}×{h} @ {hz} Hz")
                        });
                        row(ui, strings.settings_hw_sys_display, display);
                        for volume in &info.volumes {
                            row(
                                ui,
                                strings.settings_hw_sys_storage,
                                format!(
                                    "{} {} GB · {} GB {}",
                                    volume.letter,
                                    crate::sysinfo::format_gb(volume.total_bytes),
                                    crate::sysinfo::format_gb(volume.free_bytes),
                                    strings.settings_hw_sys_free
                                ),
                            );
                        }
                    });
            });
            ui.add_space(10.0);
        }

        // --- service deployment card --------------------------------------
        // Two truths are rendered separately because they mean different
        // things: the SCM deployment state (installed? running?) and the
        // operational pipe reachability. Controls degrade on BOTH, per the
        // pure policy in hwsetup.
        let pipe_reachable = self.hw_snapshot.is_some();
        let setup_state = self.hw_setup_state.clone();
        let controls_on = setup_state
            .as_ref()
            .is_some_and(|state| crate::hwsetup::controls_enabled(state, pipe_reachable));

        settings_card(ui, |ui| {
        subheading(ui, strings.settings_hw_service_header);
        let state_text = match &setup_state {
            Some(state) => state.to_string(),
            None => "…".to_owned(),
        };
        let pipe_text = if pipe_reachable {
            strings.settings_hw_service_present.to_owned()
        } else if let Some(error) = &self.hw_snapshot_error {
            format!("{} ({error})", strings.settings_hw_service_unreachable)
        } else {
            strings.settings_hw_service_unreachable.to_owned()
        };
        ui.horizontal(|ui| {
            ui.label(
                egui::RichText::new(format!("{state_text} · {pipe_text}"))
                    .size(11.0)
                    .color(if pipe_reachable {
                        Color32::from_rgb(126, 200, 132)
                    } else {
                        theme::text_secondary()
                    }),
            );
            if ui
                .small_button(strings.settings_hw_refresh)
                .clicked()
            {
                self.settings_actions.push(SettingsAction::RequestHwSnapshot);
            }
        });

        if let Some(snapshot) = self.hw_snapshot.as_ref() {
            if snapshot.identity.service_version != env!("CARGO_PKG_VERSION")
                || snapshot.identity.protocol_version != crate::hwproto::PROTOCOL_VERSION
            {
                let text = strings
                    .settings_hw_version_mismatch
                    .replace("{service}", &snapshot.identity.service_version)
                    .replace("{app}", env!("CARGO_PKG_VERSION"));
                ui.label(
                    egui::RichText::new(text)
                        .size(10.0)
                        .color(Color32::from_rgb(235, 175, 90)),
                );
            }
        }

        // BinaryMissing is a deployment fact the user cannot fix from here —
        // render it as an explanation, never as a button.
        if matches!(setup_state, Some(crate::hwsetup::ServiceSetupState::BinaryMissing)) {
            ui.label(
                egui::RichText::new(strings.settings_hw_binary_missing)
                    .size(10.0)
                    .color(Color32::from_rgb(235, 120, 90)),
            );
        }

        // Rebrand migration truth. A legacy registration is never silently
        // ignored: it cannot serve this version, and deployment is the only
        // elevated moment that can remove it safely. When present, migration
        // is the primary action even if the new service is already running —
        // deploy is deliberately also the repair/update path.
        if self.hw_legacy_service_present {
            ui.label(
                egui::RichText::new(strings.settings_hw_legacy_warning)
                    .size(10.0)
                    .color(Color32::from_rgb(235, 175, 90)),
            );
        }

        // Action row: the base SCM lifecycle policy, plus an explicit
        // repair/update deploy when the service is already running. A legacy
        // registration makes deploy/migrate meaningful in every SCM state
        // because it is the rebrand repair path.
        if self.hw_setup_op_in_progress {
            caption(ui, strings.settings_hw_working);
            if let Some(progress) = self.hw_setup_progress.as_ref() {
                caption(
                    ui,
                    crate::i18n::hw_bootstrap_progress_text(self.lang, progress),
                );
            }
        } else if self.hw_legacy_service_present {
            if ui.button(strings.settings_hw_migrate_button).clicked() {
                self.settings_actions.push(SettingsAction::DeployHwService);
            }
            caption(ui, strings.settings_hw_deploy_consent);
        } else {
            match setup_state.as_ref().map(crate::hwsetup::offered_action) {
                Some(crate::hwsetup::SetupAction::Deploy) => {
                    ui.horizontal(|ui| {
                        if ui.button(strings.settings_hw_deploy_button).clicked() {
                            self.settings_actions.push(SettingsAction::DeployHwService);
                        }
                        // A stopped-but-installed service may also be removed
                        // directly — partial deployments must not require a
                        // start-then-remove roundtrip.
                        if matches!(setup_state, Some(crate::hwsetup::ServiceSetupState::Stopped))
                            && ui.small_button(strings.settings_hw_remove_button).clicked()
                        {
                            self.settings_actions.push(SettingsAction::RemoveHwService);
                        }
                    });
                    caption(ui, strings.settings_hw_deploy_consent);
                }
                Some(crate::hwsetup::SetupAction::RemoveOnly) => {
                    ui.horizontal(|ui| {
                        if ui.button(strings.settings_hw_repair_button).clicked() {
                            self.settings_actions.push(SettingsAction::DeployHwService);
                        }
                        if ui.button(strings.settings_hw_remove_button).clicked() {
                            self.settings_actions.push(SettingsAction::RemoveHwService);
                        }
                    });
                    caption(ui, strings.settings_hw_repair_consent);
                    caption(ui, strings.settings_hw_remove_consent);
                }
                _ => {}
            }
        }
        if let Some(result) = &self.hw_setup_op_result {
            let (text, ok) = match result {
                Ok(detail) => (detail.clone(), true),
                Err(error) => (error.clone(), false),
            };
            ui.label(
                egui::RichText::new(ellipsize_str(&text, 130))
                    .size(10.0)
                    .color(if ok {
                        theme::text_secondary()
                    } else {
                        Color32::from_rgb(235, 120, 90)
                    }),
            );
        }
        ui.add_space(6.0);

        // Degradation truth for everything below: both halves must hold.
        if !controls_on {
            ui.label(
                egui::RichText::new(strings.settings_hw_controls_inactive)
                    .size(10.0)
                    .color(theme::text_faint()),
            );
            ui.add_space(4.0);
        }

        });
        ui.add_space(4.0);

        // --- fan control ----------------------------------------------------
        settings_card(ui, |ui| {
        subheading(ui, strings.settings_hw_fan_header);
        // Live fan state first — the Tesla-service-mode ordering: what the
        // hardware is doing now precedes what you can do about it. Round 15
        // upgrades the hero digits into the panel's visual language: big
        // readouts plus a live temperature sparkline fed by the settings
        // telemetry ring, so the card shows the machine's thermal story,
        // not just its latest digit.
        if let Some(snapshot) = &self.hw_snapshot {
            let fan = snapshot.fan.clone();
            let history: Vec<f32> = self
                .settings
                .as_ref()
                .map(|state| state.live_temp_history.iter().copied().collect())
                .unwrap_or_default();
            paint_fan_cluster(ui, strings, &fan, &history);
            ui.add_space(4.0);
        }
        // Mandatory dossier warning: visible in the control surface itself,
        // never hidden in a EULA. Rendered whenever manual modes exist —
        // which is always, because the user can click one right here.
        ui.label(
            egui::RichText::new(strings.settings_hw_fan_warning)
                .size(10.0)
                .color(Color32::from_rgb(235, 175, 90)),
        );
        ui.add_space(4.0);
        let fan_modes = [
            (crate::config::FanModeConfig::Auto, strings.fan_mode_auto),
            (crate::config::FanModeConfig::Quiet, strings.fan_mode_quiet),
            (crate::config::FanModeConfig::Balanced, strings.fan_mode_balanced),
            (crate::config::FanModeConfig::Performance, strings.fan_mode_performance),
        ];
        // Per-mode fan intent: each minibook-toolkit carries its own fan mode,
        // applied atomically at every mode switch and re-asserted at startup.
        // Editing the currently active minibook-toolkit additionally applies right
        // now (the app layer decides; the UI just records intent).
        ui.add_enabled_ui(controls_on, |ui| {
            for power_mode in Mode::ALL {
                let mode_name = match power_mode {
                    Mode::Eco => strings.mode_eco,
                    Mode::Normal => strings.mode_normal,
                    Mode::Max => strings.mode_max,
                };
                let current = self.store.config.hardware.fan_for(power_mode);
                // Round-14 redesign: one disciplined row per power mode —
                // fixed-width label column, uniform dropdown — replaces the
                // wrapped pill cloud that read as visual noise. The seeds
                // for the advanced shapes are unchanged.
                let custom_seed = crate::config::FanModeConfig::Custom {
                    low_temp_c: 50,
                    low_duty_raw: 38,
                    high_temp_c: 75,
                    high_duty_raw: 74,
                };
                let manual_seed = crate::config::FanModeConfig::Manual { duty_raw: 46 };
                let label_for = |fan_mode: crate::config::FanModeConfig| -> &'static str {
                    if fan_mode_same_variant(fan_mode, crate::config::FanModeConfig::Auto) {
                        strings.fan_mode_auto
                    } else if fan_mode_same_variant(fan_mode, crate::config::FanModeConfig::Quiet) {
                        strings.fan_mode_quiet
                    } else if fan_mode_same_variant(fan_mode, crate::config::FanModeConfig::Balanced) {
                        strings.fan_mode_balanced
                    } else if fan_mode_same_variant(fan_mode, crate::config::FanModeConfig::Performance) {
                        strings.fan_mode_performance
                    } else if matches!(fan_mode, crate::config::FanModeConfig::Custom { .. }) {
                        strings.fan_mode_custom
                    } else {
                        strings.fan_mode_manual
                    }
                };
                ui.horizontal(|ui| {
                    // 86px: the Russian mode name "Нормальный" measures ~78px
                    // at 12px — the round-14 RU-locale validation catch.
                    let (label_rect, _) = ui.allocate_exact_size(
                        Vec2::new(86.0, 22.0),
                        egui::Sense::hover(),
                    );
                    ui.painter().text(
                        label_rect.left_center(),
                        Align2::LEFT_CENTER,
                        mode_name,
                        FontId::proportional(12.0),
                        theme::text_primary(),
                    );
                    let mut chosen = None;
                    egui::ComboBox::from_id_salt(("fan-mode", power_mode.slug()))
                        .selected_text(
                            egui::RichText::new(label_for(current)).size(12.0),
                        )
                        .width(150.0)
                        .show_ui(ui, |ui| {
                            for (fan_mode, label) in fan_modes {
                                if ui
                                    .selectable_label(fan_mode_same_variant(current, fan_mode), label)
                                    .clicked()
                                    && !fan_mode_same_variant(current, fan_mode)
                                {
                                    chosen = Some(fan_mode);
                                }
                            }
                            for (seed, label) in [
                                (custom_seed, strings.fan_mode_custom),
                                (manual_seed, strings.fan_mode_manual),
                            ] {
                                if ui
                                    .selectable_label(fan_mode_same_variant(current, seed), label)
                                    .clicked()
                                    && !fan_mode_same_variant(current, seed)
                                {
                                    chosen = Some(seed);
                                }
                            }
                        });
                    if let Some(fan_mode) = chosen {
                        self.settings_actions.push(SettingsAction::SetFanMode(power_mode, fan_mode));
                    }
                });
                // Inline editors: the curve graph for Custom, the hold
                // slider for Manual. Editor mutations write through the
                // same SettingsAction path as preset selection — intent is
                // uniform, the app layer applies.
                match current {
                    crate::config::FanModeConfig::Custom {
                        low_temp_c,
                        low_duty_raw,
                        high_temp_c,
                        high_duty_raw,
                    } => {
                        if let Some(updated) = fan_curve_editor(
                            ui,
                            strings,
                            power_mode,
                            (low_temp_c, low_duty_raw, high_temp_c, high_duty_raw),
                        ) {
                            self.settings_actions.push(SettingsAction::SetFanMode(
                                power_mode,
                                crate::config::FanModeConfig::Custom {
                                    low_temp_c: updated.0,
                                    low_duty_raw: updated.1,
                                    high_temp_c: updated.2,
                                    high_duty_raw: updated.3,
                                },
                            ));
                        }
                    }
                    crate::config::FanModeConfig::Manual { duty_raw } => {
                        ui.horizontal(|ui| {
                            ui.label(
                                egui::RichText::new(strings.fan_manual_duty_label)
                                    .size(10.0)
                                    .color(theme::text_secondary()),
                            );
                            let mut value = duty_raw;
                            // The slider's range IS the validated write
                            // envelope — the honest contract, not a subset
                            // the user must discover by error.
                            if ui
                                .add(
                                    egui::Slider::new(
                                        &mut value,
                                        crate::hwqual::MIN_VALIDATED_FAN_DUTY
                                            ..=crate::hwqual::MAX_VALIDATED_FAN_DUTY,
                                    )
                                    .suffix("/255"),
                                )
                                .changed()
                            {
                                self.settings_actions.push(SettingsAction::SetFanMode(
                                    power_mode,
                                    crate::config::FanModeConfig::Manual { duty_raw: value },
                                ));
                            }
                        });
                    }
                    _ => {}
                }
            }
        });
        // Platform contention semantics: validated live in round 4 — the
        // protection chain releases rather than fighting foreign writes.
        ui.label(
            egui::RichText::new(strings.settings_hw_fan_contention)
                .size(9.5)
                .color(theme::text_faint()),
        );
        // Apply outcome reporting: verified detail or honest failure, never
        // silent either way.
        if self.hw_fan_apply_in_progress {
            caption(ui, strings.settings_hw_fan_applying);
        } else if let Some((mode, result)) = &self.hw_fan_apply_result {
            let text = match result {
                Ok(detail) => format!("{mode:?}: {} — {detail}", strings.settings_hw_fan_applied),
                Err(error) => format!("{mode:?}: {} — {error}", strings.settings_hw_fan_failed),
            };
            let color = if result.is_ok() {
                theme::text_secondary()
            } else {
                Color32::from_rgb(235, 120, 90)
            };
            ui.label(egui::RichText::new(ellipsize_str(&text, 110)).size(10.5).color(color));
        }
        // Supervised recovery
        if let Some(snapshot) = &self.hw_snapshot {
            let fan = &snapshot.fan;
            // Supervised recovery: visible only when foreign/unknown manual
            // ownership actually exists — a permanent button for a rare
            // recovery path would be clutter that invites curiosity clicks.
            if fan.control_state == crate::hwproto::FanControlState::ForeignOrUnknownManual
                || fan.control_state == crate::hwproto::FanControlState::RecoveryPending
            {
                ui.add_space(4.0);
                caption(ui, strings.settings_hw_recovery_confirm_hint);
                let armed = self
                    .hw_recovery_armed_until
                    .is_some_and(|until| std::time::Instant::now() < until);
                let label = if armed {
                    strings.settings_hw_recovery_armed
                } else {
                    strings.settings_hw_recovery_button
                };
                if ui.button(label).clicked() {
                    self.settings_actions.push(SettingsAction::ClickSupervisedRecovery);
                }
                if let Some(result) = &self.hw_recovery_result {
                    let text = match result {
                        Ok(detail) => format!("{}: {detail}", strings.settings_hw_recovery_done),
                        Err(error) => format!("{}: {error}", strings.settings_hw_fan_failed),
                    };
                    ui.label(
                        egui::RichText::new(ellipsize_str(&text, 110))
                            .size(10.5)
                            .color(theme::text_secondary()),
                    );
                }
            }
        }
        ui.add_space(10.0);

        });
        ui.add_space(4.0);

        // --- RAPL power limits ------------------------------------------------
        settings_card(ui, |ui| {
        subheading(ui, strings.settings_hw_rapl_header);
        ui.add_enabled_ui(controls_on, |ui| {
            let mut rapl_enabled = self.store.config.hardware.rapl_control_enabled;
            if checkbox(ui, &mut rapl_enabled, strings.settings_hw_rapl_enable) {
                self.settings_actions
                    .push(SettingsAction::SetRaplControlEnabled(rapl_enabled));
            }
        });
        caption(ui, strings.settings_hw_rapl_note);
        // Live conflict honesty: validated refusal semantics deserve a
        // visible indicator, not just an error after the fact.
        if self
            .hw_snapshot
            .as_ref()
            .is_some_and(|snapshot| snapshot.capabilities.throttlestop_active)
        {
            ui.label(
                egui::RichText::new(strings.settings_hw_ts_conflict)
                    .size(10.0)
                    .color(Color32::from_rgb(235, 175, 90)),
            );
        }
        ui.add_space(4.0);

        for mode in Mode::ALL {
            let mode_name = match mode {
                Mode::Eco => strings.mode_eco,
                Mode::Normal => strings.mode_normal,
                Mode::Max => strings.mode_max,
            };
            ui.label(
                egui::RichText::new(mode_name)
                    .size(11.5)
                    .color(theme::text_secondary()),
            );
            let mut profile = self.store.config.hardware.profile_for(mode);
            let mut changed = false;
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new(strings.settings_hw_rapl_pl1).size(10.5).color(theme::text_faint()));
                // UI edits in whole watts; config persists milliwatts. The
                // ranges mirror the IPC validation bounds exactly, so an
                // edited profile can never fail service-side validation.
                let mut pl1_w = profile.pl1_mw / 1000;
                if ui.add(egui::DragValue::new(&mut pl1_w).range(1..=45).speed(0.5)).changed() {
                    profile.pl1_mw = pl1_w * 1000;
                    changed = true;
                }
                ui.label(egui::RichText::new(strings.settings_hw_unit_watt).size(10.5).color(theme::text_faint()));
                ui.label(egui::RichText::new(strings.settings_hw_rapl_pl2).size(10.5).color(theme::text_faint()));
                let mut pl2_w = profile.pl2_mw / 1000;
                if ui.add(egui::DragValue::new(&mut pl2_w).range(1..=60).speed(0.5)).changed() {
                    profile.pl2_mw = pl2_w * 1000;
                    changed = true;
                }
                ui.label(egui::RichText::new(strings.settings_hw_unit_watt).size(10.5).color(theme::text_faint()));
            });
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new(strings.settings_hw_rapl_tau1).size(10.5).color(theme::text_faint()));
                let mut tau1 = profile.pl1_tau_ms;
                if ui.add(egui::DragValue::new(&mut tau1).range(1..=120000).speed(100.0)).changed() {
                    profile.pl1_tau_ms = tau1;
                    changed = true;
                }
                ui.label(egui::RichText::new(strings.settings_hw_unit_ms).size(10.5).color(theme::text_faint()));
                ui.label(egui::RichText::new(strings.settings_hw_rapl_tau2).size(10.5).color(theme::text_faint()));
                let mut tau2 = profile.pl2_tau_ms;
                if ui.add(egui::DragValue::new(&mut tau2).range(1..=120000).speed(10.0)).changed() {
                    profile.pl2_tau_ms = tau2;
                    changed = true;
                }
                ui.label(egui::RichText::new(strings.settings_hw_unit_ms).size(10.5).color(theme::text_faint()));
            });
            if changed {
                // PL1 must never exceed PL2 — clamp the smaller side up in
                // the user's favor rather than rejecting the edit.
                if profile.pl1_mw > profile.pl2_mw {
                    profile.pl2_mw = profile.pl1_mw;
                }
                self.settings_actions
                    .push(SettingsAction::SetRaplProfile(mode, profile));
            }
            // Per-mode sane-defaults restore: pure config operation, visibly
            // separate from any hardware write.
            if ui
                .small_button(strings.settings_hw_rapl_defaults)
                .clicked()
            {
                self.settings_actions
                    .push(SettingsAction::ResetRaplProfileDefaults(mode));
            }
            ui.add_space(4.0);
        }

        // --- explicit stock reset -------------------------------------------
        // The user's undo for every limit write minibook-toolkit has ever made.
        // Distinct from profile editing: this is a hardware operation right
        // now, verified by the service's own readback chain.
        ui.add_space(4.0);
        ui.add_enabled_ui(controls_on, |ui| {
            if ui
                .button(strings.settings_hw_rapl_reset_stock)
                .clicked()
            {
                self.settings_actions.push(SettingsAction::ResetRaplToStock);
            }
        });
        if self.hw_rapl_reset_in_progress {
            caption(ui, strings.settings_hw_fan_applying);
        } else if let Some(result) = &self.hw_rapl_reset_result {
            let (text, ok) = match result {
                Ok(detail) => (format!("{} — {detail}", strings.settings_hw_fan_applied), true),
                Err(error) => (format!("{} — {error}", strings.settings_hw_fan_failed), false),
            };
            ui.label(
                egui::RichText::new(ellipsize_str(&text, 130))
                    .size(10.0)
                    .color(if ok {
                        theme::text_secondary()
                    } else {
                        Color32::from_rgb(235, 120, 90)
                    }),
            );
        }
        });
    }

    /// Round-10 Driver Hub: live device health against the curated MiniBook
    /// expectation table. Read-only diagnosis — scanning runs on workers,
    /// the render consumes immutable snapshots exactly like the sleep sections.
    // ---------------------------------------------------------------------
    // ---------------------------------------------------------------------
    // Display page: the factory 60 Hz profile — install, trial, startup pin
    // ---------------------------------------------------------------------

    /// Re-read every cached display fact: registry status, live topology
    /// signal, write eligibility and whether the stored override bytes are
    /// the toolkit's own factory pair. Called on section entry and after
    /// each operation — never per frame.
    fn refresh_display_status(&mut self) {
        let signal = crate::displayctl::panel_signal();
        let status = crate::displayunlock::status();
        let eligible = crate::displayctl::require_stock_panel();
        let factory_active = crate::displayunlock::factory_override_active();
        // The driver version rendered on the card must re-collect too —
        // the operation this page just ran can change it.
        self.sysinfo_cache = None;
        if let Some(state) = self.settings.as_mut() {
            state.display_signal = Some(signal);
            state.display_status = Some(status);
            state.display_eligible = Some(eligible);
            state.display_factory_active = factory_active;
        }
    }

    /// Config writes that belong to the display surface, with rollback:
    /// the change is applied, saved, and reverted in memory if saving
    /// fails — the file stays the truth, and a failed save must never
    /// leave the UI believing a write it cannot prove.
    fn save_display_change(
        &mut self,
        change: impl FnOnce(&mut crate::config::DisplayUnlockConfig),
    ) -> bool {
        let old = self.store.config.display_unlock.clone();
        change(&mut self.store.config.display_unlock);
        if self.save_config() {
            return true;
        }
        self.store.config.display_unlock = old;
        if let Some(s) = self.settings.as_mut() {
            s.display_op_error = Some(crate::i18n::strings(self.lang).disp_save_error.to_owned());
        }
        false
    }

    /// Begin the 60 Hz trial. Order is the whole safety story: the guard
    /// process must exist and be counting BEFORE the mode changes, so even
    /// a crash inside apply_hz leaves the rollback armed. spawn_guard
    /// itself blocks on the child's readiness token, so "armed" is proven
    /// rather than hoped for.
    fn start_display_trial(&mut self, ctx: &egui::Context) {
        // Live re-validation at click time — nothing cached counts here:
        // the 60 mode must enumerate in a FRESH status read.
        let ready = crate::displayctl::require_stock_panel().is_ok()
            && crate::displayunlock::factory_override_active()
            && crate::displayunlock::status().enumerated_rates.contains(&60);
        if !ready {
            if let Some(state) = self.settings.as_mut() {
                state.display_op_error =
                    Some(crate::i18n::strings(self.lang).disp_unavailable.to_owned());
            }
            self.refresh_display_status();
            return;
        }
        // A prior boot pin must be gone — and the removal must have saved —
        // before the trial begins; an unconfirmed trial cannot inherit a pin.
        if self.store.config.display_unlock.boot_hz != 0
            && !self.save_display_change(|c| c.boot_hz = 0)
        {
            return;
        }
        let keep_file =
            crate::refreshguard::keep_marker_path(crate::refreshguard::next_id());
        // The guard is the orchestrator: it applies 60 Hz itself, owns the
        // native countdown window (which cannot die with this process's GL
        // context), writes the outcome file and relaunches the toolkit.
        // Everything after a successful spawn is exit-shaped: this process
        // must be gone before the mode write it cannot survive.
        let lang = crate::i18n::lang_code(self.lang);
        match crate::refreshguard::spawn_guard(50, &keep_file, lang) {
            Ok(()) => {}
            Err(err) => {
                if let Some(state) = self.settings.as_mut() {
                    state.display_op_error = Some(err);
                }
                return;
            }
        }
        if let Some(state) = self.settings.as_mut() {
            state.display_op_error = None;
        }
        self.request_exit_reason(ctx, "phoenix exit: 60 Hz trial guard armed");
    }

    /// Stock recovery outside the trial: the boot pin is cleared BEFORE
    /// the mode is touched (a pinned restore must never survive a
    /// deliberate return to stock), then volatile 50 Hz applies and is
    /// verified — an explicit return to stock ends every convergence.
    fn return_to_stock_50(&mut self, ctx: &egui::Context) {
        // The pin dies first, through a checked save: a pinned restore must
        // never survive a deliberate return to stock, and a config that
        // cannot persist fails closed before the mode is touched.
        if self.store.config.display_unlock.boot_hz != 0
            && !self.save_display_change(|c| c.boot_hz = 0)
        {
            return;
        }
        // Display-mode writes are potentially lethal to this process's GL
        // context — the write runs in a detached worker after the app has
        // exited; the worker then relaunches the toolkit.
        match crate::phoenix::spawn_display_write_worker(50) {
            Ok(()) => {
                if let Some(state) = self.settings.as_mut() {
                    state.display_op_error = None;
                }
                self.request_exit_reason(ctx, "phoenix exit: return-to-stock worker armed");
            }
            Err(err) => {
                if let Some(state) = self.settings.as_mut() {
                    state.display_op_error = Some(err);
                }
            }
        }
    }

    /// Launch the elevated override operation (one UAC consent) after the
    /// two-click confirm. Any prior pin/installation memory is cleared
    /// first — through a checked save, so a config that cannot persist
    /// fails closed before privilege is ever spent.
    fn start_display_op(
        &mut self,
        ctx: &egui::Context,
        operation: crate::displayunlock::OverrideOperation,
    ) {
        if crate::config::validation_safe_mode() {
            return;
        }
        if !self.save_display_change(|c| c.clear_installation()) {
            return;
        }
        let job_dir = std::env::temp_dir().join(format!(
            "mbt-edidop-{}-{}",
            std::process::id(),
            crate::refreshguard::next_id()
        ));
        let _ = std::fs::create_dir_all(&job_dir);
        let job_path = job_dir.join("job.txt");
        crate::displayunlock::cleanup_job(&job_path);
        // The only payload the helper accepts is the literal "factory".
        if let Err(err) = crate::displayunlock::write_job_file(&job_path, operation, "factory") {
            if let Some(state) = self.settings.as_mut() {
                state.display_pending = None;
                state.display_op_error = Some(err);
            }
            return;
        }
        if let Err(err) = crate::displayunlock::launch_elevated_helper(&job_path) {
            cleanup_ui_job_dir(&job_path);
            if let Some(state) = self.settings.as_mut() {
                state.display_pending = None;
                state.display_op_error = Some(err);
            }
            return;
        }
        // The driver restart inside the helper kills this process's GL
        // context — the app exits now and the watcher relaunches it after
        // the helper reaches its terminal state. A watcher that cannot
        // spawn means no relaunch path: stay alive and say so honestly.
        if let Err(err) = crate::phoenix::spawn_watcher(&job_path) {
            if let Some(state) = self.settings.as_mut() {
                state.display_pending = None;
                state.display_op_error = Some(format!(
                    "{} — {}",
                    err,
                    crate::i18n::strings(self.lang).disp_reopen_note
                ));
            }
            return;
        }
        if let Some(state) = self.settings.as_mut() {
            state.display_pending = None;
            state.display_op_error = None;
        }
        self.request_exit_reason(ctx, "phoenix exit: elevated display helper launched");
    }

    fn render_settings_display(&mut self, ui: &mut egui::Ui) {
        let strings = crate::i18n::strings(self.lang);
        heading(ui, strings.settings_section_display);
        caption(ui, strings.disp_intro);

        // Section entry refresh: the first render with an empty cache
        // performs the discovery.
        if self
            .settings
            .as_ref()
            .map(|s| s.display_status.is_none() || s.display_signal.is_none())
            .unwrap_or(true)
        {
            self.refresh_display_status();
        }

        let op_error = self
            .settings
            .as_ref()
            .and_then(|s| s.display_op_error.clone());
        // --- signal status card -----------------------------------------
        let signal = self
            .settings
            .as_ref()
            .and_then(|s| s.display_signal.clone());
        let status = self
            .settings
            .as_ref()
            .and_then(|s| s.display_status.clone());
        let eligible = self
            .settings
            .as_ref()
            .and_then(|s| s.display_eligible.clone());
        let factory_active = self
            .settings
            .as_ref()
            .map(|s| s.display_factory_active)
            .unwrap_or(false);
        let pending = self.settings.as_ref().and_then(|s| s.display_pending);

        let solo = signal
            .as_ref()
            .and_then(|s| s.as_ref().ok())
            .is_some_and(|s| s.solo());

        // Driver version for the status card rides the shared sysinfo
        // cache — collected once, not per frame.
        if self.sysinfo_cache.is_none() {
            self.sysinfo_cache = Some(crate::sysinfo::collect());
        }

        settings_card(ui, |ui| {
            match &signal {
                Some(Ok(sig)) => {
                    ui.horizontal(|ui| {
                        ui.vertical(|ui| {
                            ui.label(
                                egui::RichText::new(format!("{} Hz", sig.hz))
                                    .size(26.0)
                                    .strong()
                                    .color(theme::text_primary()),
                            );
                            ui.label(
                                egui::RichText::new(strings.disp_rate_label)
                                    .size(10.0)
                                    .color(theme::text_faint()),
                            );
                        });
                        ui.add_space(18.0);
                        ui.vertical(|ui| {
                            ui.label(
                                egui::RichText::new(format!("{}×{}", sig.width, sig.height))
                                    .size(14.0)
                                    .color(theme::text_primary()),
                            );
                            ui.label(
                                egui::RichText::new(strings.disp_signal_label)
                                    .size(10.0)
                                    .color(theme::text_faint()),
                            );
                            if let Some(version) = self
                                .sysinfo_cache
                                .as_ref()
                                .map(|info| info.gpu.driver_version.clone())
                                .filter(|v| !v.is_empty())
                            {
                                ui.label(
                                    egui::RichText::new(format!(
                                        "{} {}",
                                        strings.disp_driver_label, version
                                    ))
                                    .size(10.0)
                                    .color(theme::text_faint()),
                                );
                            }
                        });
                        ui.with_layout(
                            egui::Layout::right_to_left(egui::Align::Center),
                            |ui| {
                                if ui.button(strings.disp_refresh).clicked() {
                                    self.refresh_display_status();
                                }
                            },
                        );
                    });
                    ui.add_space(2.0);
                    egui::CollapsingHeader::new(strings.disp_signal_details)
                        .id_salt("disp-signal-details")
                        .default_open(false)
                        .show(ui, |ui| {
                            ui.label(
                                egui::RichText::new(
                                    strings
                                        .disp_signal_totals
                                        .replace("{w}", &sig.total_width.to_string())
                                        .replace("{h}", &sig.total_height.to_string())
                                        .replace(
                                            "{mhz}",
                                            &format!("{:.2}", sig.pixel_hz as f64 / 1_000_000.0),
                                        ),
                                )
                                .size(10.5)
                                .color(theme::text_secondary()),
                            );
                        });
                    if !sig.solo() {
                        ui.add_space(4.0);
                        ui.label(
                            egui::RichText::new(strings.disp_multi_screen)
                                .size(11.0)
                                .color(Color32::from_rgb(235, 170, 90)),
                        );
                    }
                }
                Some(Err(err)) => {
                    ui.label(
                        egui::RichText::new(strings.disp_status_unreadable)
                            .color(theme::text_primary()),
                    );
                    ui.label(
                        egui::RichText::new(ellipsize_str(err, 160))
                            .size(10.5)
                            .color(theme::text_secondary()),
                    );
                    if ui.button(strings.disp_refresh).clicked() {
                        self.refresh_display_status();
                    }
                }
                None => {
                    caption(ui, strings.disp_working);
                }
            }
        });

        if let Some(err) = op_error {
            settings_card(ui, |ui| {
                ui.label(
                    egui::RichText::new(ellipsize_str(&err, 200))
                        .color(Color32::from_rgb(235, 170, 90))
                        .small(),
                );
            });
        }

        let writes_allowed = !crate::config::validation_safe_mode();
        let boot_hz = self.store.config.display_unlock.boot_hz;
        let confirmed_60 = self.store.config.display_unlock.is_confirmed(60);
        let override_present = status
            .as_ref()
            .map(|s| s.override_present)
            .unwrap_or(false);

        // --- profile card: install / trial / remove ---------------------
        // "Installed/not installed" is only ever claimed about the
        // toolkit's OWN verified bytes: a missing panel or an override we
        // cannot byte-verify reads as unverified, never as our profile.
        let profile_unverified = status
            .as_ref()
            .map(|s| s.panel_instance.is_none())
            .unwrap_or(true)
            || (override_present && !factory_active);
        settings_card(ui, |ui| {
            let (label, color) = if profile_unverified {
                (
                    strings.disp_profile_unverified,
                    Color32::from_rgb(235, 170, 90),
                )
            } else if override_present {
                (strings.disp_profile_state_on, theme::text_primary())
            } else {
                (strings.disp_profile_state_off, theme::text_primary())
            };
            ui.label(egui::RichText::new(label).color(color));
            ui.add_space(4.0);
            ui.label(
                egui::RichText::new(strings.disp_profile_note)
                    .size(11.0)
                    .color(theme::text_secondary()),
            );
            ui.add_space(4.0);
            ui.label(
                egui::RichText::new(strings.disp_restart_note)
                    .size(10.5)
                    .color(theme::text_faint()),
            );
            ui.add_space(8.0);

            // Two-click UAC operations: the named action arms an inline
            // caution; Cancel/Confirm sit below it — never re-using the
            // clicked position.
            if let Some(op) = pending {
                ui.label(
                    egui::RichText::new(match op {
                        PendingDisplayAction::Apply => strings.disp_install_caution,
                        PendingDisplayAction::Remove => strings.disp_remove_caution,
                        PendingDisplayAction::Trial => strings.disp_trial_caution,
                    })
                    .size(11.0)
                    .color(Color32::from_rgb(235, 170, 90)),
                );
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    if ui.button(strings.disp_cancel).clicked() {
                        if let Some(state) = self.settings.as_mut() {
                            state.display_pending = None;
                        }
                    }
                    if ui.button(strings.disp_confirm).clicked() {
                        let ctx = ui.ctx().clone();
                        match op {
                            PendingDisplayAction::Apply => self.start_display_op(
                                &ctx,
                                crate::displayunlock::OverrideOperation::Apply,
                            ),
                            PendingDisplayAction::Remove => self.start_display_op(
                                &ctx,
                                crate::displayunlock::OverrideOperation::Remove,
                            ),
                            PendingDisplayAction::Trial => self.start_display_trial(&ctx),
                        }
                    }
                });
                return;
            }

            let can_install = writes_allowed
                && solo
                && eligible.as_ref().is_some_and(|e| e.is_ok())
                && !override_present
                && status
                    .as_ref()
                    .is_some_and(|s| s.panel_instance.is_some());
            let can_trial = writes_allowed
                && solo
                && eligible.as_ref().is_some_and(|e| e.is_ok())
                && factory_active
                && status
                    .as_ref()
                    .is_some_and(|s| s.enumerated_rates.contains(&60));
            // Removal is recovery: it stays possible while cloned or on an
            // unreadable panel — the helper only touches registry bytes it
            // recognizes. The caution text carries the driver-restart note.
            let can_remove = writes_allowed && override_present;

            if !can_install && !override_present && writes_allowed && solo {
                if let Some(Err(err)) = &eligible {
                    ui.label(
                        egui::RichText::new(ellipsize_str(err, 160))
                            .size(10.5)
                            .color(theme::text_faint()),
                    );
                    ui.add_space(4.0);
                }
            }

            ui.horizontal_wrapped(|ui| {
                if !override_present {
                    if ui
                        .add_enabled(can_install, egui::Button::new(strings.disp_install))
                        .clicked()
                    {
                        if let Some(state) = self.settings.as_mut() {
                            state.display_pending = Some(PendingDisplayAction::Apply);
                        }
                    }
                } else {
                    if ui
                        .add_enabled(can_trial, egui::Button::new(strings.disp_trial_button))
                        .clicked()
                    {
                        if let Some(state) = self.settings.as_mut() {
                            state.display_pending = Some(PendingDisplayAction::Trial);
                        }
                    }
                    ui.label(
                        egui::RichText::new(strings.disp_experimental_badge)
                            .size(10.0)
                            .color(theme::text_faint()),
                    );
                    if ui
                        .add_enabled(can_remove, egui::Button::new(strings.disp_remove))
                        .clicked()
                    {
                        if let Some(state) = self.settings.as_mut() {
                            state.display_pending = Some(PendingDisplayAction::Remove);
                        }
                    }
                }
            });

            if override_present
                && status.as_ref().is_some_and(|s| {
                    !s.enumerated_rates.is_empty()
                        && s.enumerated_rates.iter().all(|r| *r == 50)
                })
            {
                ui.add_space(4.0);
                ui.label(
                    egui::RichText::new(strings.disp_rates_missing)
                        .size(11.0)
                        .color(Color32::from_rgb(235, 170, 90)),
                );
            }
        });

        // --- startup pin: config-only, only for a proven 60 -------------
        // A pin is only offerable from a verified, non-rejected trial of
        // OUR factory installation — never from cached state alone.
        let verified_trial = self.store.config.display_unlock.installed_family == "factory"
            && confirmed_60
            && !self.store.config.display_unlock.is_rejected(60);
        let pinned = boot_hz == 60;
        let live_factory_60 = solo
            && signal
                .as_ref()
                .and_then(|s| s.as_ref().ok())
                .is_some_and(|s| s.factory_at(60));
        let can_enable_pin =
            writes_allowed && verified_trial && live_factory_60 && factory_active;
        // The card is shown whenever there is a pin to lift or a verified
        // trial that could be pinned — with the checkbox disabled it still
        // shows the honest "off" state instead of vanishing entirely.
        if pinned || boot_hz != 0 || verified_trial {
            settings_card(ui, |ui| {
                let mut want = pinned || boot_hz != 0;
                // Unpin is always possible — even when the live conditions
                // that would allow pinning are gone.
                let enabled = want || can_enable_pin;
                let mut toggled = false;
                ui.add_enabled_ui(enabled, |ui| {
                    toggled = checkbox(ui, &mut want, strings.disp_startup_label);
                });
                if toggled {
                    if want {
                        // Toggling on re-verifies live at click time — the
                        // rendered gate may be a frame stale.
                        let still_valid = crate::displayctl::panel_signal()
                            .is_ok_and(|s| s.solo() && s.factory_at(60))
                            && crate::displayunlock::factory_override_active()
                            && verified_trial;
                        if still_valid {
                            self.save_display_change(|c| c.boot_hz = 60);
                        } else if let Some(state) = self.settings.as_mut() {
                            state.display_op_error =
                                Some(strings.disp_unavailable.to_owned());
                        }
                    } else {
                        self.save_display_change(|c| c.boot_hz = 0);
                    }
                    self.refresh_display_status();
                }
                caption(ui, strings.disp_startup_note);
            });
        }

        // --- recovery ----------------------------------------------------
        settings_card(ui, |ui| {
            subheading(ui, strings.disp_recovery_header);
            ui.label(
                egui::RichText::new(strings.disp_recovery_note)
                    .size(11.0)
                    .color(theme::text_secondary()),
            );
            ui.add_space(6.0);
            let can_return_50 = writes_allowed
                && solo
                && signal
                    .as_ref()
                    .and_then(|s| s.as_ref().ok())
                    .is_some_and(|s| !s.factory_at(50));
            if ui
                .add_enabled(can_return_50, egui::Button::new(strings.disp_return_50))
                .clicked()
            {
                let ctx = ui.ctx().clone();
                self.return_to_stock_50(&ctx);
            }
        });
    }

    fn render_settings_devices(&mut self, ui: &mut egui::Ui) {
        let strings = crate::i18n::strings(self.lang);
        heading(ui, strings.settings_section_devices);
        caption(ui, strings.settings_devices_intro);
        ui.add_space(6.0);

        // First visit triggers exactly one scan; afterwards data or an honest
        // error exists, so this never becomes a poll (same contract as the
        // hardware service snapshot).
        let needs_initial_scan = self.device_scan.is_none()
            && self.device_scan_error.is_none()
            && !self.device_scan_loading;
        if needs_initial_scan {
            self.settings_actions.push(SettingsAction::RequestDeviceScan);
        }

        // Platform honest degradation first: on non-Windows the scan itself
        // is a documented unsupported surface.
        if !cfg!(windows) {
            ui.label(
                egui::RichText::new(strings.settings_devices_unsupported)
                    .size(11.0)
                    .color(theme::text_secondary()),
            );
            return;
        }

        // Summary + rescan row.
        settings_card(ui, |ui| {
        ui.horizontal(|ui| {
            if self.device_scan_loading {
                ui.label(
                    egui::RichText::new(strings.settings_devices_scanning)
                        .size(11.0)
                        .color(theme::text_secondary()),
                );
            } else if let Some(scan) = &self.device_scan {
                let problems = scan.problem_devices().count();
                let summary = strings
                    .settings_devices_summary
                    .replace("{total}", &scan.devices.len().to_string())
                    .replace("{problems}", &problems.to_string())
                    .replace("{disabled}", &scan.disabled_devices().count().to_string())
                    .replace("{phantom}", &scan.phantom_count().to_string());
                ui.label(egui::RichText::new(summary).size(11.0).color(theme::text_secondary()));
                if !scan.drivers_enriched {
                    ui.label(
                        egui::RichText::new(strings.settings_devices_enriching)
                            .size(10.0)
                            .color(theme::text_faint()),
                    );
                }
            } else if let Some(error) = &self.device_scan_error {
                ui.label(
                    egui::RichText::new(
                        strings.settings_devices_scan_failed.replace("{error}", error),
                    )
                    .size(11.0)
                    .color(Color32::from_rgb(235, 120, 90)),
                );
            }
            if !self.device_scan_loading && ui.button(strings.settings_devices_rescan).clicked() {
                self.settings_actions.push(SettingsAction::RequestDeviceScan);
            }
        });
        });

        let Some(scan) = &self.device_scan else {
            return;
        };

        // --- graphics driver & panel health ----------------------------------
        // The single most important health signal on this machine family:
        // the firmware-driven panel makes the graphics driver load-bearing
        // for display correctness (round-12 probe evidence + community
        // documentation). Rendered first deliberately.
        settings_card(ui, |ui| {
        if let Some(report) = &self.gfx_report {
            render_gfx_health_card(ui, report, self.lang);
        } else {
            caption(ui, strings.settings_devices_enriching);
        }
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            let fetching = self.gfx_fetch_in_progress;
            if ui
                .add_enabled(!fetching, egui::Button::new(strings.settings_gfx_fetch_button))
                .clicked()
            {
                self.settings_actions.push(SettingsAction::FetchStableGfxDriver);
            }
            if fetching {
                let progress_text = match self.gfx_fetch_progress {
                    Some((done, Some(total))) if total > 0 => strings
                        .settings_gfx_fetch_progress_known
                        .replace("{pct}", &(done * 100 / total.max(1)).to_string())
                        .replace("{mb}", &(done / 1_048_576).to_string()),
                    Some((done, _)) => strings
                        .settings_gfx_fetch_progress_unknown
                        .replace("{mb}", &(done / 1_048_576).to_string()),
                    None => strings.settings_gfx_fetch_starting.to_owned(),
                };
                caption(ui, &progress_text);
            }
        });
        if let Some(result) = &self.gfx_fetch_result {
            let (text, ok) = match result {
                Ok(path) => (strings.settings_gfx_fetch_done.replace("{path}", path), true),
                Err(error) => (strings.settings_gfx_fetch_failed.replace("{error}", error), false),
            };
            ui.label(
                egui::RichText::new(ellipsize_str(&text, 110))
                    .size(10.0)
                    .color(if ok {
                        theme::text_secondary()
                    } else {
                        Color32::from_rgb(235, 120, 90)
                    }),
            );
        }
        // --- round-24 factory channel: CHUWI support portal by machine serial ---
        ui.add_space(2.0);
        ui.horizontal(|ui| {
            let fetching = self.factory_fetch_in_progress;
            if ui
                .add_enabled(!fetching, egui::Button::new(strings.settings_factory_fetch_button))
                .clicked()
            {
                self.settings_actions.push(SettingsAction::FetchFactoryPackage);
            }
            if fetching {
                let progress_text = match self.factory_fetch_progress {
                    Some((done, Some(total))) if total > 0 => strings
                        .settings_gfx_fetch_progress_known
                        .replace("{pct}", &(done * 100 / total.max(1)).to_string())
                        .replace("{mb}", &(done / 1_048_576).to_string()),
                    Some((done, _)) => strings
                        .settings_gfx_fetch_progress_unknown
                        .replace("{mb}", &(done / 1_048_576).to_string()),
                    None => strings.settings_gfx_fetch_starting.to_owned(),
                };
                caption(ui, &progress_text);
            }
        });
        if let Some(result) = &self.factory_fetch_result {
            let (text, ok) = match result {
                Ok(path) => (strings.settings_gfx_fetch_done.replace("{path}", path), true),
                Err(error) => (strings.settings_gfx_fetch_failed.replace("{error}", error), false),
            };
            ui.label(
                egui::RichText::new(ellipsize_str(&text, 110))
                    .size(10.0)
                    .color(if ok {
                        theme::text_secondary()
                    } else {
                        Color32::from_rgb(235, 120, 90)
                    }),
            );
        }
        });
        ui.add_space(4.0);

        // --- problem devices -------------------------------------------------
        settings_card(ui, |ui| {
        subheading(ui, strings.settings_devices_problems_header);
        let problems: Vec<&crate::devhealth::DeviceNode> = scan.problem_devices().collect();
        if problems.is_empty() {
            caption(ui, strings.settings_devices_no_problems);
        }
        for device in &problems {
            render_problem_device(ui, device, self.lang);
        }
        let disabled: Vec<&crate::devhealth::DeviceNode> = scan.disabled_devices().collect();
        if !disabled.is_empty() {
            ui.add_space(2.0);
            caption(ui, strings.settings_devices_disabled_header);
            for device in disabled.iter().take(6) {
                ui.label(
                    egui::RichText::new(format!("• {}", device.name))
                        .size(10.0)
                        .color(theme::text_faint()),
                );
            }
        }
        });
        ui.add_space(4.0);

        // --- expected hardware checklist ---------------------------------------
        settings_card(ui, |ui| {
        subheading(ui, strings.settings_devices_expected_header);
        let verdicts = crate::driverdb::evaluate(scan);
        for verdict in &verdicts {
            render_role_row(ui, verdict, self.lang);
        }
        });
        ui.add_space(4.0);

        // --- clean-install order guide -----------------------------------------
        // Static curated knowledge: helps users who already downloaded the
        // official packages themselves. Strictly text — minibook-toolkit never
        // installs or verifies third-party packages (spec boundary).
        settings_card(ui, |ui| {
        subheading(ui, strings.settings_devices_order_header);
        ui.label(
            egui::RichText::new(strings.settings_devices_order_body)
                .size(10.0)
                .color(theme::text_secondary()),
        );
        ui.add_space(8.0);

        // --- export ------------------------------------------------------------
        ui.horizontal(|ui| {
            let exporting = self.device_export_in_progress;
            if ui
                .add_enabled(!exporting, egui::Button::new(strings.settings_devices_export))
                .clicked()
            {
                self.settings_actions.push(SettingsAction::ExportDeviceReport);
            }
            if exporting {
                caption(ui, strings.settings_devices_exporting);
            }
        });
        if let Some(result) = &self.device_export_result {
            let (text, ok) = match result {
                Ok(path) => (
                    strings.settings_devices_export_done.replace("{path}", path),
                    true,
                ),
                Err(error) => (
                    strings.settings_devices_export_failed.replace("{error}", error),
                    false,
                ),
            };
            ui.label(
                egui::RichText::new(ellipsize_str(&text, 110))
                    .size(10.0)
                    .color(if ok {
                        theme::text_secondary()
                    } else {
                        Color32::from_rgb(235, 120, 90)
                    }),
            );
        }
        });
    }

    fn render_settings_throttlestop(&mut self, ui: &mut egui::Ui) {
        let strings = crate::i18n::strings(self.lang);
        heading(ui, strings.settings_section_throttlestop);
        caption(ui, strings.settings_ts_desc);
        ui.add_space(6.0);
        settings_card(ui, |ui| {
        let status = if self.throttlestop_op_in_progress {
            "…".to_owned()
        } else {
            self.throttlestop_status.clone().unwrap_or_else(|| strings.settings_ts_status_unknown.to_owned())
        };
        ui.label(egui::RichText::new(status).size(11.5).color(theme::text_secondary()));
        ui.add_space(6.0);
        if ui.button(strings.settings_ts_configure).clicked() {
            self.configure_throttlestop();
        }
        });
        ui.add_space(8.0);
        settings_card(ui, |ui| {
            ui.label(
                egui::RichText::new(strings.settings_ts_install_hint)
                    .size(11.0)
                    .color(theme::text_secondary()),
            );
            ui.add(
                egui::Label::new(
                    egui::RichText::new(strings.settings_ts_winget_command)
                        .monospace()
                        .size(11.0)
                        .color(theme::text_primary()),
                )
                .selectable(true),
            );
            ui.add_space(4.0);
            ui.label(
                egui::RichText::new(strings.settings_ts_manual_hint)
                    .size(10.0)
                    .color(theme::text_faint()),
            );
        });
    }

    fn render_settings_hooks(&mut self, ui: &mut egui::Ui) {
        let strings = crate::i18n::strings(self.lang);
        heading(ui, strings.settings_section_hooks);
        caption(ui, strings.settings_hooks_intro);
        ui.add_space(8.0);

        let Some(state) = self.settings.as_mut() else { return };
        settings_card(ui, |ui| {
        let rows = [
            (strings.settings_hook_eco, Mode::Eco),
            (strings.settings_hook_normal, Mode::Normal),
            (strings.settings_hook_max, Mode::Max),
        ];
        for (label, mode) in rows {
            ui.label(egui::RichText::new(label).color(theme::text_secondary()).size(11.5));
            let buffer = match mode {
                Mode::Eco => &mut state.hook_eco,
                Mode::Normal => &mut state.hook_normal,
                Mode::Max => &mut state.hook_max,
            };
            let response = ui.add(
                egui::TextEdit::singleline(buffer)
                    .desired_width(f32::INFINITY)
                    .font(egui::TextStyle::Monospace),
            );
            if response.changed() {
                let value = match mode {
                    Mode::Eco => state.hook_eco.clone(),
                    Mode::Normal => state.hook_normal.clone(),
                    Mode::Max => state.hook_max.clone(),
                };
                self.settings_actions.push(SettingsAction::SetHook(mode, value));
            }
            // Cheap syntax validation: hooks run through cmd /C, so unmatched
            // quotes are the classic breakage. Warn, never block.
            let text = match mode {
                Mode::Eco => &state.hook_eco,
                Mode::Normal => &state.hook_normal,
                Mode::Max => &state.hook_max,
            };
            if text.chars().filter(|c| *c == '"').count() % 2 == 1 {
                ui.label(
                    egui::RichText::new(strings.settings_hooks_invalid)
                        .size(10.5)
                        .color(Color32::from_rgb(235, 120, 90)),
                );
            }
            ui.add_space(6.0);
        }
        });
    }

    fn render_settings_about(&mut self, ui: &mut egui::Ui) {
        let strings = crate::i18n::strings(self.lang);
        heading(ui, strings.settings_section_about);
        // Round-15 identity sheet — the Tesla vehicle-info parallel: the
        // product/machine identity rendered as a disciplined spec sheet
        // (caps labels left, values right, hairline separators) instead of
        // loose prose lines. Every row is a cheap available truth.
        let service_connected = self.hw_snapshot.is_some();
        // The machine name comes from sysinfo, not a baked-in string —
        // the About page reports what the product actually runs on.
        if self.sysinfo_cache.is_none() {
            self.sysinfo_cache = Some(crate::sysinfo::collect());
        }
        let machine_name = self
            .sysinfo_cache
            .as_ref()
            .map(|info| {
                let product = info.machine_product.trim();
                if product.is_empty() {
                    "—".to_owned()
                } else {
                    product.to_owned()
                }
            })
            .unwrap_or_else(|| "—".to_owned());
        // Config path: the default location is rendered as the %APPDATA%
        // form so the account name stays out of screenshots; a custom path
        // still shows in full.
        let config_path = {
            let actual = self.store.path().to_path_buf();
            let default = std::env::var_os("APPDATA")
                .map(|appdata| {
                    std::path::PathBuf::from(appdata)
                        .join("minibook-toolkit")
                        .join("config.toml")
                });
            if default.as_ref().is_some_and(|d| d == &actual) {
                r"%APPDATA%\minibook-toolkit\config.toml".to_owned()
            } else {
                actual.display().to_string()
            }
        };
        settings_card(ui, |ui| {
        ui.label(
            egui::RichText::new(format!("MiniBook Toolkit {}", env!("CARGO_PKG_VERSION")))
                .size(16.0)
                .color(theme::text_primary()),
        );
        ui.label(egui::RichText::new(strings.settings_about_license).color(theme::text_secondary()).size(11.5));
        ui.add_space(8.0);

        let rows: [(String, String, Color32); 3] = [
            (
                strings.settings_about_machine.to_uppercase(),
                machine_name,
                theme::text_primary(),
            ),
            (
                strings.settings_about_service.to_uppercase(),
                if service_connected {
                    strings.settings_hw_service_present.to_owned()
                } else {
                    strings.settings_about_not_connected.to_owned()
                },
                if service_connected {
                    Color32::from_rgb(126, 200, 132)
                } else {
                    theme::text_secondary()
                },
            ),
            (
                strings.settings_about_config_path.to_uppercase(),
                config_path,
                theme::text_secondary(),
            ),
        ];
        for (index, (label, value, color)) in rows.into_iter().enumerate() {
            if index > 0 {
                ui.add_space(4.0);
                ui.painter().hline(
                    ui.min_rect().min.x..=ui.min_rect().max.x,
                    ui.cursor().top(),
                    egui::Stroke::new(1.0, Color32::from_rgba_unmultiplied(255, 255, 255, 14)),
                );
                ui.add_space(4.0);
            }
            ui.label(
                egui::RichText::new(label)
                    .size(8.5)
                    .color(crate::viz::label_color()),
            );
            // Values wrap — a long name or path must never be clipped.
            ui.add(
                egui::Label::new(egui::RichText::new(value).size(11.0).color(color)).wrap(),
            );
        }

        ui.add_space(6.0);
        ui.label(
            egui::RichText::new(strings.settings_about_tagline)
                .size(10.5)
                .color(theme::text_faint()),
        );
        });
        settings_card(ui, |ui| {
        subheading(ui, strings.settings_about_author_header);
        ui.horizontal(|ui| {
            ui.label(
                egui::RichText::new("geladons")
                    .size(12.0)
                    .color(theme::text_primary()),
            );
            ui.hyperlink_to(
                egui::RichText::new("github.com/geladons").size(11.0),
                "https://github.com/geladons",
            );
        });
        ui.label(
            egui::RichText::new(strings.settings_about_author_note)
                .size(10.0)
                .color(theme::text_faint()),
        );
        });
        settings_card(ui, |ui| {
        if ui.button(strings.onboarding_rerun_button).clicked() {
            self.settings_actions.push(SettingsAction::RunOnboardingWizard);
        }
        ui.label(
            egui::RichText::new(strings.onboarding_rerun_note)
                .size(10.0)
                .color(theme::text_faint()),
        );
        });
    }
}

/// Round-15 keycap row: a hotkey binding rendered as physical keys, not as
/// the storage string "ctrl+alt+1". Each token gets its own keycap — a
/// rounded cap with a lit top edge and shaded bottom edge, the physical-key
/// depth cue — and the caps sit adjacent without plus signs because the
/// clustering itself reads as "pressed together". Returns the width drawn
/// so the row can allocate exactly once.
fn keycap_row_width(painter: &egui::Painter, spec: &str) -> f32 {
    let mut width = 0.0;
    for token in spec.split('+') {
        let label = keycap_label(token);
        let galley = painter.layout_no_wrap(label.clone(), FontId::proportional(10.5), theme::text_primary());
        width += (galley.size().x + 14.0).max(26.0) + 3.0;
    }
    width - 3.0
}

fn keycap_label(token: &str) -> String {
    match token {
        "ctrl" => "Ctrl".to_owned(),
        "alt" => "Alt".to_owned(),
        "shift" => "Shift".to_owned(),
        "win" => "Win".to_owned(),
        other => other.to_uppercase(),
    }
}

fn paint_keycap_row(painter: &egui::Painter, top_left: Pos2, spec: &str) {
    let mut x = top_left.x;
    for token in spec.split('+') {
        let label = keycap_label(token);
        let font = FontId::proportional(10.5);
        let galley = painter.layout_no_wrap(label, font.clone(), theme::text_primary());
        let width = (galley.size().x + 14.0).max(26.0);
        let rect = egui::Rect::from_min_size(Pos2::new(x, top_left.y), Vec2::new(width, 22.0));
        // Cap body, then the depth cue: lit top edge, shaded bottom edge.
        painter.rect_filled(rect, 4.5, Color32::from_rgb(46, 50, 62));
        painter.hline(
            rect.min.x + 3.0..=rect.max.x - 3.0,
            rect.min.y + 0.75,
            egui::Stroke::new(1.0, Color32::from_rgba_unmultiplied(255, 255, 255, 34)),
        );
        painter.hline(
            rect.min.x + 3.0..=rect.max.x - 3.0,
            rect.max.y - 0.75,
            egui::Stroke::new(1.0, Color32::from_rgba_unmultiplied(0, 0, 0, 90)),
        );
        painter.galley(rect.center() - galley.size() / 2.0, galley, theme::text_primary());
        x += width + 3.0;
    }
}

/// Round-15 sleep drain bar chart: one bar per measured session, oldest
/// left. Height scales to the worst session with a 1 %/h floor so quiet
/// machines are not inflated into looking dramatic; the scale ceiling is
/// labeled honestly. Quantized-zero sessions (the battery percent never
/// moved — the counter resolution, not magic) render as thin baseline
/// marks, visually distinct from measured drain.

fn unix_time_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_millis() as i64)
        .unwrap_or(0)
}

/// Compact human duration for battery-runtime facts. Rounds to the nearest
/// minute because the journal itself is minute-granular; sub-minute precision
/// would look more authoritative than the measurement is.
fn battery_duration_text(ms: i64, strings: &crate::i18n::Strings) -> String {
    if ms <= 0 {
        return format!("0 {}", strings.time_min_short);
    }
    if ms < 60_000 {
        return format!("<1 {}", strings.time_min_short);
    }
    let minutes = ((ms + 30_000) / 60_000).max(1);
    let hours = minutes / 60;
    let rest = minutes % 60;
    if hours > 0 {
        format!("{} {} {} {}", hours, strings.time_h_short, rest, strings.time_min_short)
    } else {
        format!("{} {}", minutes, strings.time_min_short)
    }
}

fn battery_used_text(session: &crate::batteryjournal::BatterySession) -> String {
    let mut parts = Vec::new();
    if let Some(points) = session
        .capacity_percent_points
        .or(session.drained_percent_points)
    {
        parts.push(format!("{points:.1}%"));
    }
    if let Some(mwh) = session.drained_mwh {
        parts.push(format!("{:.1} Wh", mwh as f64 / 1000.0));
    }
    if parts.is_empty() {
        "—".to_owned()
    } else {
        parts.join(" · ")
    }
}

/// Minute-level whole-system discharge-power bars with a dim brightness
/// overlay. Bars are intentionally per recorded minute rather than a fake
/// continuous wall-clock plot: gaps in observation remain absent from the
/// source data instead of being interpolated into a pretty lie.
fn paint_battery_power_chart(
    ui: &mut egui::Ui,
    strings: &crate::i18n::Strings,
    minutes: &[crate::batteryjournal::MinuteFacts],
) {
    let width = ui.available_width();
    let height = 86.0;
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, height), egui::Sense::hover());
    let painter = ui.painter();
    let chart_top = rect.min.y + 18.0;
    let chart_height = 54.0;
    let baseline_y = chart_top + chart_height;

    // Fixed wall-clock minute slots. Missing buckets remain empty instead of
    // being compressed away: a sleep/app-coverage hole must look like a hole.
    // The width itself adapts to the session span; otherwise a real fifteen-minute
    // run would be compressed into the rightmost sixth of an empty ninety-minute plot.
    let Some(earliest_start) = minutes.iter().map(|minute| minute.start_unix_ms).min() else {
        return;
    };
    let Some(latest_start) = minutes.iter().map(|minute| minute.start_unix_ms).max() else {
        return;
    };
    const MAX_WINDOW_MINUTES: i64 = 90;
    let window_minutes_count = ((latest_start - earliest_start) / crate::batteryjournal::MINUTE_MS + 1)
        .clamp(1, MAX_WINDOW_MINUTES);
    let window_start = latest_start - (window_minutes_count - 1) * crate::batteryjournal::MINUTE_MS;
    let window_minutes: Vec<&crate::batteryjournal::MinuteFacts> = minutes
        .iter()
        .filter(|minute| minute.start_unix_ms >= window_start)
        .collect();
    let max_watts = window_minutes
        .iter()
        .filter_map(|minute| minute.avg_discharge_mw)
        .map(|mw| f64::from(mw) / 1000.0)
        .fold(1.0_f64, f64::max);

    painter.text(
        Pos2::new(rect.min.x, rect.min.y + 2.0),
        Align2::LEFT_TOP,
        strings.settings_battery_chart_caption.to_uppercase(),
        FontId::proportional(8.5),
        crate::viz::label_color(),
    );
    painter.text(
        Pos2::new(rect.max.x, rect.min.y + 2.0),
        Align2::RIGHT_TOP,
        format!("{max_watts:.1} W"),
        FontId::proportional(8.5),
        theme::text_secondary(),
    );

    let count = window_minutes_count as f32;
    let slot = width / count;
    let bar_width = (slot * 0.58).clamp(2.0, 10.0);
    let mut brightness_segments: Vec<Vec<Pos2>> = Vec::new();
    let mut previous_slot_index: Option<i64> = None;
    for minute in window_minutes {
        let slot_index = ((minute.start_unix_ms - window_start) / crate::batteryjournal::MINUTE_MS)
            .clamp(0, window_minutes_count - 1);
        let center_x = rect.min.x + slot * (slot_index as f32 + 0.5);
        if let Some(mw) = minute.avg_discharge_mw {
            let watts = f64::from(mw) / 1000.0;
            let fraction = (watts / max_watts).clamp(0.02, 1.0) as f32;
            let bar_height = chart_height * fraction;
            let color = if watts < 8.0 {
                Color32::from_rgb(126, 200, 132)
            } else if watts < 15.0 {
                Color32::from_rgb(235, 175, 90)
            } else {
                Color32::from_rgb(235, 120, 90)
            };
            painter.rect_filled(
                egui::Rect::from_min_size(
                    Pos2::new(center_x - bar_width / 2.0, baseline_y - bar_height),
                    Vec2::new(bar_width, bar_height),
                ),
                2.0,
                color,
            );
        }
        if let Some(brightness) = minute.avg_brightness_percent {
            let fraction = (brightness / 100.0).clamp(0.0, 1.0);
            let point = Pos2::new(center_x, baseline_y - chart_height * fraction * 0.48);
            let contiguous = previous_slot_index.is_some_and(|previous| slot_index == previous + 1);
            if !contiguous {
                brightness_segments.push(Vec::new());
            }
            if let Some(segment) = brightness_segments.last_mut() {
                segment.push(point);
            }
            previous_slot_index = Some(slot_index);
        } else {
            previous_slot_index = None;
        }
    }
    for segment in brightness_segments {
        if segment.len() >= 2 {
            painter.add(egui::Shape::line(
                segment,
                egui::Stroke::new(1.2, Color32::from_rgba_unmultiplied(130, 170, 235, 150)),
            ));
        } else if let Some(point) = segment.first().copied() {
            painter.circle_filled(point, 1.4, Color32::from_rgba_unmultiplied(130, 170, 235, 150));
        }
    }
    painter.hline(
        rect.min.x..=rect.max.x,
        baseline_y,
        egui::Stroke::new(1.0, Color32::from_rgba_unmultiplied(255, 255, 255, 26)),
    );
}

fn paint_sleep_drain_chart(
    ui: &mut egui::Ui,
    strings: &crate::i18n::Strings,
    sessions: &[(f64, bool)],
) {
    let width = ui.available_width();
    let height = 74.0;
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, height), egui::Sense::hover());
    let painter = ui.painter();

    let chart_top = rect.min.y + 16.0;
    let chart_height = 44.0;
    let baseline_y = chart_top + chart_height;

    let max_rate = sessions
        .iter()
        .map(|(rate, _)| *rate)
        .fold(1.0_f64, f64::max);

    // Scale caption at top right — the viewer must know what full height means.
    painter.text(
        Pos2::new(rect.max.x, rect.min.y + 2.0),
        Align2::RIGHT_TOP,
        format!("{max_rate:.1}%/h"),
        FontId::proportional(8.5),
        theme::text_secondary(),
    );
    painter.text(
        Pos2::new(rect.min.x, rect.min.y + 2.0),
        Align2::LEFT_TOP,
        strings.settings_sleep_chart_caption.to_uppercase(),
        FontId::proportional(8.5),
        crate::viz::label_color(),
    );

    let count = sessions.len();
    let slot = width / count as f32;
    let bar_width = (slot * 0.55).clamp(4.0, 22.0);
    for (index, (rate, quantized_zero)) in sessions.iter().enumerate() {
        let center_x = rect.min.x + slot * (index as f32 + 0.5);
        if *quantized_zero {
            // Flat baseline tick: measured nothing within counter resolution.
            painter.rect_filled(
                egui::Rect::from_center_size(
                    Pos2::new(center_x, baseline_y - 1.5),
                    Vec2::new(bar_width, 3.0),
                ),
                1.5,
                Color32::from_rgba_unmultiplied(255, 255, 255, 46),
            );
        } else {
            let fraction = (rate / max_rate).clamp(0.02, 1.0) as f32;
            let bar_height = chart_height * fraction;
            let color = if *rate < 1.0 {
                Color32::from_rgb(126, 200, 132)
            } else if *rate < 2.5 {
                Color32::from_rgb(235, 175, 90)
            } else {
                Color32::from_rgb(235, 120, 90)
            };
            painter.rect_filled(
                egui::Rect::from_min_size(
                    Pos2::new(center_x - bar_width / 2.0, baseline_y - bar_height),
                    Vec2::new(bar_width, bar_height),
                ),
                2.0,
                color,
            );
        }
    }
    // Baseline hairline.
    painter.hline(
        rect.min.x..=rect.max.x,
        baseline_y,
        egui::Stroke::new(1.0, Color32::from_rgba_unmultiplied(255, 255, 255, 26)),
    );
}

/// Round-15 fan telemetry cluster: three big readouts in the viz idiom
/// (temperature in the thermal scale, rpm, duty) over a live temperature
/// sparkline, then the diagnostic detail as one quiet line. The sparkline
/// is the card's protagonist — thermal behavior is a story over minutes,
/// and digits cannot tell it.
fn paint_fan_cluster(
    ui: &mut egui::Ui,
    strings: &crate::i18n::Strings,
    fan: &crate::hwproto::FanState,
    temp_history: &[f32],
) {
    use crate::viz;

    let width = ui.available_width();
    let height = 108.0;
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, height), egui::Sense::hover());
    let painter = ui.painter();
    let left = rect.min.x;

    let celsius = fan.temperature_centic.map(|centic| centic as f32 / 100.0);
    let thermal = celsius.map(viz::thermal_color).unwrap_or(theme::text_secondary());

    // --- three readouts across the top ------------------------------------
    let grid_top = rect.min.y + 4.0;
    let cell = width / 3.0;
    viz::paint_big_readout(
        painter,
        left + cell * 0.5,
        grid_top,
        &celsius.map_or_else(|| "—".to_owned(), |c| format!("{c:.0}")),
        "°C",
        strings.settings_stat_temp,
        thermal,
    );
    viz::paint_big_readout(
        painter,
        left + cell * 1.5,
        grid_top,
        &fan.rpm.map_or_else(|| "—".to_owned(), |r| r.to_string()),
        strings.unit_rpm,
        strings.settings_stat_fan,
        theme::text_primary(),
    );
    viz::paint_big_readout(
        painter,
        left + cell * 2.5,
        grid_top,
        &fan.duty_raw.map_or_else(|| "—".to_owned(), |d| d.to_string()),
        "/255",
        strings.panel_hw_fan_duty_label,
        theme::text_primary(),
    );

    // --- temperature sparkline --------------------------------------------
    let spark_rect = egui::Rect::from_min_size(
        Pos2::new(left, rect.min.y + 62.0),
        Vec2::new(width, 34.0),
    );
    viz::paint_sparkline(painter, spark_rect, temp_history, thermal);

    // --- quiet diagnostic detail ------------------------------------------
    painter.text(
        Pos2::new(left, rect.max.y - 8.0),
        Align2::LEFT_CENTER,
        ellipsize_str(&fan.detail, 110),
        FontId::proportional(9.0),
        theme::text_secondary(),
    );
}

/// Round-15 machine status dashboard — the Tesla Vehicle-Info idiom
/// translated to what this machine can honestly report: a mode badge, then
/// four live big-readout cells sharing the panel's viz primitives, then the
/// battery proportion bar with the power-flow fact at its right end. Every
/// cell degrades independently to an em-dash; nothing is invented and no
/// snapshot failure is hidden.
fn paint_machine_status(
    ui: &mut egui::Ui,
    strings: &crate::i18n::Strings,
    effective_mode: Option<Mode>,
    switching_to: Option<Mode>,
    battery: Option<crate::sysmon::BatteryStatus>,
    cpu_percent: Option<f32>,
    cpu_mhz: Option<u32>,
    fan: Option<crate::hwproto::FanState>,
) {
    use crate::viz;

    let width = ui.available_width();
    // Below 410 pt the four readouts squeeze into unreadability — reflow to
    // a 2×2 grid; the card grows by one cell row.
    let narrow = width < 410.0;
    let cols = if narrow { 2.0 } else { 4.0 };
    let height = if narrow { 176.0 } else { 128.0 };
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, height), egui::Sense::hover());
    let painter = ui.painter();
    let left = rect.min.x;

    // --- mode badge row ---------------------------------------------------
    let badge_y = rect.min.y + 10.0;
    let (badge_text, badge_color) = if let Some(mode) = switching_to.or(effective_mode) {
        let name = match mode {
            Mode::Eco => strings.mode_eco,
            Mode::Normal => strings.mode_normal,
            Mode::Max => strings.mode_max,
        };
        (name, theme::mode_accent(mode).gamma_multiply(1.3))
    } else {
        (strings.mode_custom, theme::text_secondary())
    };
    painter.circle_filled(Pos2::new(left + 4.0, badge_y + 5.0), 4.0, badge_color);
    painter.text(
        Pos2::new(left + 14.0, badge_y),
        Align2::LEFT_TOP,
        badge_text,
        FontId::proportional(12.5),
        badge_color,
    );
    // Machine status caption, right-aligned — the card's title living in
    // the same row as the badge keeps the grid below visually dominant.
    painter.text(
        Pos2::new(rect.max.x, badge_y + 1.0),
        Align2::RIGHT_TOP,
        strings.settings_status_header.to_uppercase(),
        FontId::proportional(8.5),
        viz::label_color(),
    );

    // --- big-readout cells: 1×4 wide, 2×2 narrow --------------------------
    let grid_top = rect.min.y + 30.0;
    let cell = width / cols;
    let cell_center = |index: usize| -> Pos2 {
        let (row, col) = (index / cols as usize, index % cols as usize);
        Pos2::new(
            left + cell * (col as f32 + 0.5),
            grid_top + row as f32 * 48.0,
        )
    };

    // battery
    let batt_present = battery.is_some_and(|b| b.present);
    let batt_pct = battery.and_then(|b| b.percent);
    let c0 = cell_center(0);
    viz::paint_big_readout(
        painter,
        c0.x,
        c0.y,
        &batt_pct.map_or_else(|| "—".to_owned(), |p| p.to_string()),
        "%",
        strings.settings_stat_battery,
        if batt_present { theme::text_primary() } else { theme::text_secondary() },
    );

    // cpu load
    let c1 = cell_center(1);
    viz::paint_big_readout(
        painter,
        c1.x,
        c1.y,
        &cpu_percent.map_or_else(|| "—".to_owned(), |p| format!("{p:.0}")),
        "%",
        strings.panel_cpu,
        theme::text_primary(),
    );

    // cpu temperature — thermal color scale shared with the panel
    let celsius = fan
        .as_ref()
        .and_then(|fan| fan.temperature_centic)
        .map(|centic| centic as f32 / 100.0);
    let c2 = cell_center(2);
    viz::paint_big_readout(
        painter,
        c2.x,
        c2.y,
        &celsius.map_or_else(|| "—".to_owned(), |c| format!("{c:.0}")),
        "°C",
        strings.settings_stat_temp,
        celsius.map(viz::thermal_color).unwrap_or(theme::text_secondary()),
    );

    // fan rpm
    let rpm = fan.as_ref().and_then(|fan| fan.rpm);
    let c3 = cell_center(3);
    viz::paint_big_readout(
        painter,
        c3.x,
        c3.y,
        &rpm.map_or_else(|| "—".to_owned(), |r| r.to_string()),
        strings.unit_rpm,
        strings.settings_stat_fan,
        theme::text_primary(),
    );

    // --- battery proportion bar with power flow ----------------------------
    let bar_y = rect.min.y + height - 24.0;
    if batt_present {
        let fill = batt_pct.unwrap_or(0) as f32 / 100.0;
        let flow = battery.and_then(|b| {
            b.rate_mw.map(|rate| {
                let watts = rate.abs() as f32 / 1000.0;
                let state_word = if b.charging {
                    strings.panel_battery_charging
                } else {
                    strings.panel_battery_on_battery
                };
                format!("{state_word} · {watts:.1} W")
            })
        }).unwrap_or_else(|| {
            let state_word = if battery.is_some_and(|b| b.charging) {
                strings.panel_battery_charging
            } else {
                strings.panel_battery_on_battery
            };
            state_word.to_owned()
        });
        // The bar yields to the measured power text — never the reverse.
        let flow_width = painter
            .layout_no_wrap(flow.clone(), FontId::proportional(9.5), theme::text_secondary())
            .size()
            .x;
        let bar_rect = egui::Rect::from_min_size(
            Pos2::new(left, bar_y),
            Vec2::new((width - flow_width - 10.0).max(40.0), 5.0),
        );
        let bar_color = if battery.is_some_and(|b| b.charging) {
            Color32::from_rgb(126, 200, 132)
        } else {
            theme::ui_accent()
        };
        viz::paint_proportion_bar(painter, bar_rect, fill, bar_color);
        painter.text(
            Pos2::new(rect.max.x, bar_y - 1.0),
            Align2::RIGHT_CENTER,
            flow,
            FontId::proportional(9.5),
            theme::text_secondary(),
        );
    }

    // Fan duty context as a quiet addition under its own cell — the label
    // already says FAN; duty completes the story without another digit row.
    if let Some(duty) = fan.as_ref().and_then(|fan| fan.duty_raw) {
        painter.text(
            Pos2::new(c3.x, c3.y + 42.0),
            Align2::CENTER_TOP,
            format!("{} {duty}/255", strings.panel_hw_fan_duty_label),
            FontId::proportional(8.0),
            viz::label_color(),
        );
    }
    // CPU frequency rides the CPU cell the same way.
    if let Some(mhz) = cpu_mhz {
        painter.text(
            Pos2::new(c1.x, c1.y + 42.0),
            Align2::CENTER_TOP,
            format!("{:.1} GHz", mhz as f32 / 1000.0),
            FontId::proportional(8.0),
            viz::label_color(),
        );
    }
}

/// Variant-identity comparison for fan intents: Custom/Manual carry
/// parameters, so equality must not depend on the payload — the selector
/// shows which SHAPE is active, not which exact numbers.
fn fan_mode_same_variant(a: crate::config::FanModeConfig, b: crate::config::FanModeConfig) -> bool {
    use crate::config::FanModeConfig::*;
    matches!(
        (a, b),
        (Auto, Auto)
            | (Quiet, Quiet)
            | (Balanced, Balanced)
            | (Performance, Performance)
            | (Custom { .. }, Custom { .. })
            | (Manual { .. }, Manual { .. })
    )
}

/// Round-12 visual fan curve editor: a temperature→duty graph with two
/// draggable anchors. The validated write envelope (hwqual constants) is the
/// highlighted band; everything outside is visibly dimmed because the
/// hardware contract does not yet reach there. Dragging clamps into the
/// envelope and enforces the monotonicity/ordering rules the controller
/// validates — the UI cannot produce a curve the service would refuse.
/// Returns the updated anchors once, at drag release (no per-frame intent
/// spam; the in-progress shape lives in egui memory for painting only).
fn fan_curve_editor(
    ui: &mut egui::Ui,
    strings: &crate::i18n::Strings,
    power_mode: Mode,
    committed: (i32, u8, i32, u8),
) -> Option<(i32, u8, i32, u8)> {
    use egui::{Pos2, Sense, Vec2};

    const TEMP_MIN: f32 = 30.0;
    const TEMP_MAX: f32 = 95.0;
    const DUTY_MAX: f32 = 100.0;
    const ENVELOPE_LO: f32 = crate::hwqual::MIN_VALIDATED_FAN_DUTY as f32;
    const ENVELOPE_HI: f32 = crate::hwqual::MAX_VALIDATED_FAN_DUTY as f32;

    let width = ui.available_width().min(330.0);
    let height = 148.0f32;
    let margin_left = 30.0f32;
    let margin_bottom = 27.0f32;
    let margin_top = 6.0f32;
    let margin_right = 8.0f32;

    let (canvas_id, canvas_rect) = ui.allocate_space(Vec2::new(width, height));
    let _ = canvas_id;
    let response = ui.interact(canvas_rect, ui.scope_id().with(("fan_curve", power_mode)), Sense::drag());
    let painter = ui.painter_at(canvas_rect);

    let plot = egui::Rect::from_min_max(
        Pos2::new(canvas_rect.min.x + margin_left, canvas_rect.min.y + margin_top),
        Pos2::new(canvas_rect.max.x - margin_right, canvas_rect.max.y - margin_bottom),
    );
    let temp_to_x = |temp_c: f32| {
        plot.min.x + (temp_c - TEMP_MIN) / (TEMP_MAX - TEMP_MIN) * plot.width()
    };
    let duty_to_y = |duty: f32| plot.max.y - duty / DUTY_MAX * plot.height();
    let x_to_temp = |x: f32| {
        TEMP_MIN + (x - plot.min.x) / plot.width() * (TEMP_MAX - TEMP_MIN)
    };
    let y_to_duty = |y: f32| (plot.max.y - y) / plot.height() * DUTY_MAX;

    // Validated envelope band + dimmed outer regions: the write contract
    // made visible rather than documented.
    painter.rect_filled(plot, 3.0, Color32::from_rgb(24, 26, 38));
    let band = egui::Rect::from_min_max(
        Pos2::new(plot.min.x, duty_to_y(ENVELOPE_HI)),
        Pos2::new(plot.max.x, duty_to_y(ENVELOPE_LO)),
    );
    painter.rect_filled(band, 0.0, Color32::from_rgb(32, 44, 42));

    // Grid ticks: temperature every 10 °C on the x axis, duty envelope
    // bounds on the y axis.
    for temp in [40.0f32, 50.0, 60.0, 70.0, 80.0, 90.0] {
        let x = temp_to_x(temp);
        painter.line_segment(
            [Pos2::new(x, plot.min.y), Pos2::new(x, plot.max.y)],
            egui::Stroke::new(0.5, Color32::from_rgb(44, 48, 66)),
        );
        painter.text(
            Pos2::new(x, plot.max.y + 2.0),
            egui::Align2::CENTER_TOP,
            format!("{temp:.0}"),
            egui::FontId::proportional(7.5),
            theme::text_faint(),
        );
    }
    painter.text(
        Pos2::new(plot.max.x, plot.max.y + 2.0),
        egui::Align2::RIGHT_TOP,
        strings.fan_curve_temp_axis,
        egui::FontId::proportional(7.5),
        theme::text_faint(),
    );
    for duty in [ENVELOPE_LO, ENVELOPE_HI] {
        let y = duty_to_y(duty);
        painter.text(
            Pos2::new(plot.min.x - 3.0, y),
            egui::Align2::RIGHT_CENTER,
            format!("{duty:.0}"),
            egui::FontId::proportional(7.5),
            theme::text_faint(),
        );
    }
    painter.text(
        Pos2::new(plot.min.x - 3.0, plot.min.y),
        egui::Align2::RIGHT_TOP,
        strings.fan_curve_duty_axis,
        egui::FontId::proportional(7.0),
        theme::text_faint(),
    );

    // In-progress drag state: which anchor is held, and the work-in-progress
    // curve painted while dragging. Committed config is the source of truth
    // whenever no drag is active.
    let memory_id = ui.scope_id().with(("fan_curve_drag", power_mode));
    let mut memory = ui.memory_mut(|memory| {
        memory
            .data
            .get_temp::<(usize, (i32, u8, i32, u8))>(memory_id)
    });
    let effective = memory.map(|(_, curve)| curve).unwrap_or(committed);

    if response.drag_started() {
        if let Some(pointer) = response.interact_pointer_pos() {
            let low_pos = Pos2::new(
                temp_to_x(effective.0 as f32),
                duty_to_y(effective.1 as f32),
            );
            let high_pos = Pos2::new(
                temp_to_x(effective.2 as f32),
                duty_to_y(effective.3 as f32),
            );
            let anchor = if pointer.distance(low_pos) <= pointer.distance(high_pos) {
                0usize
            } else {
                1usize
            };
            memory = Some((anchor, effective));
        }
    }

    let mut released_value = None;
    if response.dragged() {
        if let (Some((anchor, mut curve)), Some(pointer)) = (memory, response.interact_pointer_pos()) {
            let temp = x_to_temp(pointer.x).clamp(TEMP_MIN, TEMP_MAX).round() as i32;
            let duty = y_to_duty(pointer.y).clamp(ENVELOPE_LO, ENVELOPE_HI).round() as u8;
            if anchor == 0 {
                // Low anchor: temperature stays at least 3 °C under the
                // high anchor; duty never exceeds the high anchor's — the
                // monotonicity rule enforced at the pixel level.
                curve.0 = temp.min(curve.2 - 3);
                curve.1 = duty.min(curve.3);
            } else {
                curve.2 = temp.max(curve.0 + 3);
                curve.3 = duty.max(curve.1);
            }
            memory = Some((anchor, curve));
            ui.memory_mut(|mem| mem.data.insert_temp(memory_id, (anchor, curve)));
        }
    }
    if response.drag_stopped() {
        // Release frame: commit the final shape exactly once. egui reports
        // dragged()=false on this frame, so this must live outside the
        // dragging branch.
        if let Some((_, curve)) = memory {
            released_value = Some(curve);
        }
        ui.memory_mut(|mem| mem.data.remove::<(usize, (i32, u8, i32, u8))>(memory_id));
    } else if !response.dragged() && memory.is_some() {
        // Drag interrupted without a release frame (pointer lost, window
        // focus change) — drop the in-progress shape honestly rather than
        // committing a half-finished edit.
        ui.memory_mut(|mem| mem.data.remove::<(usize, (i32, u8, i32, u8))>(memory_id));
    }

    let (low_t, low_d, high_t, high_d) = effective;
    let low_pos = Pos2::new(temp_to_x(low_t as f32), duty_to_y(low_d as f32));
    let high_pos = Pos2::new(temp_to_x(high_t as f32), duty_to_y(high_d as f32));

    // Flat extension segments to the plot edges, then the interpolation
    // line — the curve exactly as the controller evaluates it.
    let curve_color = Color32::from_rgb(112, 170, 220);
    painter.line_segment(
        [Pos2::new(plot.min.x, low_pos.y), low_pos],
        egui::Stroke::new(1.2, curve_color),
    );
    painter.line_segment([low_pos, high_pos], egui::Stroke::new(1.6, curve_color));
    painter.line_segment(
        [high_pos, Pos2::new(plot.max.x, high_pos.y)],
        egui::Stroke::new(1.2, curve_color),
    );

    // Anchors with value captions.
    for (pos, temp, duty) in [(low_pos, low_t, low_d), (high_pos, high_t, high_d)] {
        painter.circle_filled(pos, 6.0, curve_color);
        painter.circle_stroke(pos, 6.0, egui::Stroke::new(1.5, Color32::WHITE));
        painter.text(
            Pos2::new(pos.x, pos.y - 9.0),
            egui::Align2::CENTER_BOTTOM,
            format!("{temp}° · {duty}"),
            egui::FontId::proportional(8.0),
            theme::text_primary(),
        );
    }

    painter.text(
        Pos2::new(plot.min.x, canvas_rect.max.y - 2.0),
        egui::Align2::LEFT_BOTTOM,
        strings.fan_curve_envelope_note,
        egui::FontId::proportional(7.5),
        theme::text_faint(),
    );

    released_value
}

/// Actions the settings UI defers to the app shell because applying them
/// touches windows, workers or tray state outside the settings viewport.
#[derive(Debug, Clone)]
pub enum SettingsAction {
    /// Per-mode fan intent: which minibook-toolkit, which fan mode for it.
    SetFanMode(Mode, crate::config::FanModeConfig),
    SetRaplControlEnabled(bool),
    SetRaplProfile(Mode, crate::config::RaplProfileConfig),
    /// Explicit hardware-service snapshot refresh trigger (section visit,
    /// manual refresh button). Never a periodic poll.
    RequestHwSnapshot,
    /// One click of the two-click supervised recovery confirmation flow.
    ClickSupervisedRecovery,
    /// User-consented hardware service deployment (one UAC prompt inside).
    DeployHwService,
    /// User-consented hardware service removal (one UAC prompt inside).
    RemoveHwService,
    /// Explicit reset of machine power limits to the captured stock baseline.
    ResetRaplToStock,
    /// Restore one mode's profile fields to the product's sane defaults.
    /// Pure config operation — no hardware traffic of its own; the new
    /// values apply at the next mode switch like any other edit.
    ResetRaplProfileDefaults(Mode),
    SetLanguage(crate::config::Language),
    SetEsPreference(Mode, EnergySaverPreference),
    SetBrightness(Mode, Option<u32>),
    SetPowerButton(PowerButtonAction),
    /// Round 7 per-branch power-button selection; bool is true for AC.
    SetPowerButtonBranch(bool, PowerButtonAction),
    /// Round 7 per-branch native lid action selection; bool is true for AC.
    SetLidBranch(bool, crate::lid::NativeLidAction),
    SetLidCustomAction(crate::lid::LidCustomAction),
    SetLidCustomMode(String),
    SetLidCustomCommand(String),
    ToggleWidgetOnTop,
    SetOpacity(f32),
    SetHook(Mode, String),
    /// Device-health scan trigger (section visit, manual rescan). Never a poll.
    RequestDeviceScan,
    /// Export the driver-hub report for forum help posts.
    ExportDeviceReport,
    /// Round-23: download the curated known-stable graphics driver from the
    /// Microsoft Update Catalog (SHA-256 verified). Download only — the
    /// install step is a separate consented action.
    FetchStableGfxDriver,
    FetchFactoryPackage,
    /// Re-open the first-run wizard from About. This is an explicit manual
    /// re-entry: the automatic one-shot lifecycle remains terminal, while the
    /// wizard itself again resumes as in-progress until completed/skipped.
    RunOnboardingWizard,
    /// Master enable of the global hotkey feature.
    SetHotkeysEnabled(bool),
    /// Write one action's binding string (empty clears). Rebinding happens
    /// inside the app handler; invalid strings can only come from hand
    /// edits, never from capture — capture produces canonical specs.
    SetHotkeyBinding(crate::hotkeys::HotkeyAction, String),
    /// Capture lifecycle: true suspends global registration while recording,
    /// false resumes it. Suspend/resume ride the same rebind channel.
    SetHotkeyCapture(bool),
    /// Master enable of the per-app automation (round 10, phase 5).
    SetAutomationEnabled(bool),
    /// Append one empty rule row (process empty, mode Normal) for the user
    /// to fill in. The empty process fails validation and is inert until
    /// the user types a real name — adding a row never activates anything.
    AddAutomationRule,
    RemoveAutomationRule(usize),
    /// Committed process text for one row (on focus loss / Enter, never
    /// per keystroke — half-typed names must not hit the disk).
    SetAutomationRuleProcess(usize, String),
    SetAutomationRuleMode(usize, Mode),
}

/// Localized label of a hotkey action — fixed mapping over the action enum.
fn hotkey_action_label(
    action: crate::hotkeys::HotkeyAction,
    strings: &crate::i18n::Strings,
) -> &'static str {
    use crate::hotkeys::HotkeyAction as H;
    match action {
        H::CycleModes => strings.hotkey_action_cycle_modes,
        H::ModeEco => strings.hotkey_action_mode_eco,
        H::ModeNormal => strings.hotkey_action_mode_normal,
        H::ModeMax => strings.hotkey_action_mode_max,
        H::DisplayOff => strings.hotkey_action_display_off,
        H::FanOverride => strings.hotkey_action_fan_override,
        H::OpenPanel => strings.hotkey_action_open_panel,
    }
}

/// egui-key to hotkey-key mapping for capture. Only the supported capture
/// set maps; everything else (Tab, Enter, Backspace, browser/media keys...)
/// is an honest unsupported-key error rather than a mis-binding.
fn egui_key_to_hotkey(key: egui::Key) -> Option<crate::hotkeys::KeyCode> {
    use crate::hotkeys::KeyCode as K;
    Some(match key {
        egui::Key::A => K::A, egui::Key::B => K::B, egui::Key::C => K::C,
        egui::Key::D => K::D, egui::Key::E => K::E, egui::Key::F => K::F,
        egui::Key::G => K::G, egui::Key::H => K::H, egui::Key::I => K::I,
        egui::Key::J => K::J, egui::Key::K => K::K, egui::Key::L => K::L,
        egui::Key::M => K::M, egui::Key::N => K::N, egui::Key::O => K::O,
        egui::Key::P => K::P, egui::Key::Q => K::Q, egui::Key::R => K::R,
        egui::Key::S => K::S, egui::Key::T => K::T, egui::Key::U => K::U,
        egui::Key::V => K::V, egui::Key::W => K::W, egui::Key::X => K::X,
        egui::Key::Y => K::Y, egui::Key::Z => K::Z,
        egui::Key::Num0 => K::Digit0, egui::Key::Num1 => K::Digit1,
        egui::Key::Num2 => K::Digit2, egui::Key::Num3 => K::Digit3,
        egui::Key::Num4 => K::Digit4, egui::Key::Num5 => K::Digit5,
        egui::Key::Num6 => K::Digit6, egui::Key::Num7 => K::Digit7,
        egui::Key::Num8 => K::Digit8, egui::Key::Num9 => K::Digit9,
        egui::Key::F1 => K::F1, egui::Key::F2 => K::F2, egui::Key::F3 => K::F3,
        egui::Key::F4 => K::F4, egui::Key::F5 => K::F5, egui::Key::F6 => K::F6,
        egui::Key::F7 => K::F7, egui::Key::F8 => K::F8, egui::Key::F9 => K::F9,
        egui::Key::F10 => K::F10, egui::Key::F11 => K::F11, egui::Key::F12 => K::F12,
        egui::Key::Space => K::Space,
        egui::Key::ArrowUp => K::ArrowUp,
        egui::Key::ArrowDown => K::ArrowDown,
        egui::Key::ArrowLeft => K::ArrowLeft,
        egui::Key::ArrowRight => K::ArrowRight,
        egui::Key::Home => K::Home,
        egui::Key::End => K::End,
        egui::Key::PageUp => K::PageUp,
        egui::Key::PageDown => K::PageDown,
        egui::Key::Insert => K::Insert,
        egui::Key::Delete => K::Delete,
        _ => return None,
    })
}

/// Localized display name of a mode — the same mapping the modes section
/// and panel use, factored out for the custom-lid picker.
fn localized_mode_name(mode: Mode, strings: &crate::i18n::Strings) -> &'static str {
    match mode {
        Mode::Eco => strings.mode_eco,
        Mode::Normal => strings.mode_normal,
        Mode::Max => strings.mode_max,
    }
}

/// Display label for a mode slug in the custom-lid mode picker. Falls back
/// to the raw slug for unknown values — honest rather than silent.
fn slug_label(slug: &str, strings: &crate::i18n::Strings) -> String {
    Mode::ALL
        .iter()
        .copied()
        .find(|mode| mode.slug() == slug)
        .map(|mode| localized_mode_name(mode, strings).to_owned())
        .unwrap_or_else(|| slug.to_owned())
}

fn blocker_text(
    blocker: crate::sleepcap::AutoHibernateBlocker,
    strings: &crate::i18n::Strings,
) -> &'static str {
    use crate::sleepcap::AutoHibernateBlocker;
    match blocker {
        AutoHibernateBlocker::WindowsOnly => strings.sleep_blocker_windows_only,
        AutoHibernateBlocker::NoSleepState => strings.sleep_blocker_no_sleep,
        AutoHibernateBlocker::HibernateDisabled => strings.sleep_blocker_hibernate_disabled,
        AutoHibernateBlocker::HibernateUnsupported => strings.sleep_blocker_hibernate_unsupported,
        AutoHibernateBlocker::HibernateUnknown => strings.sleep_blocker_hibernate_unknown,
        AutoHibernateBlocker::NoBattery => strings.sleep_blocker_no_battery,
        AutoHibernateBlocker::BatteryUnknown => strings.sleep_blocker_battery_unknown,
        AutoHibernateBlocker::WakeTimerAcBlocked => strings.sleep_blocker_rtcwake_ac_blocked,
        AutoHibernateBlocker::WakeTimerDcBlocked => strings.sleep_blocker_rtcwake_dc_blocked,
        AutoHibernateBlocker::WakeTimerAcUnknown => strings.sleep_blocker_rtcwake_ac_unknown,
        AutoHibernateBlocker::WakeTimerDcUnknown => strings.sleep_blocker_rtcwake_dc_unknown,
    }
}

fn report_outcome_text(
    outcome: &crate::sleepreport::ReportOutcome,
    strings: &crate::i18n::Strings,
) -> String {
    match outcome {
        crate::sleepreport::ReportOutcome::Generated { path } => path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.display().to_string()),
        crate::sleepreport::ReportOutcome::SkippedUnsupported => format!(
            "{} — {}",
            strings.settings_sleep_report_skipped, strings.settings_sleep_report_sleepstudy_unsupported
        ),
        crate::sleepreport::ReportOutcome::Failed { error } => {
            format!("{} — {error}", strings.settings_sleep_report_failed)
        }
    }
}

fn detailed_sleep_session_line(
    session: &crate::sleepjournal::SleepSession,
    strings: &crate::i18n::Strings,
) -> String {
    let mut parts = vec![
        crate::sleepforensics::format_unix_ms_utc(session.sleep_unix_ms),
        crate::panel::sleep_duration_text(session.duration_ms(), strings),
    ];
    if let Some(measurement) = crate::sleepjournal::assess_drain(session) {
        parts.push(crate::panel::drain_measurement_text(
            &measurement,
            strings,
            true,
        ));
    } else {
        parts.push(format!("{} —", strings.panel_sleep_lost));
    }
    parts.push(crate::panel::wake_source_text(session, strings));
    if crate::sleepforensics::is_hibernate_session(session) {
        parts.push(strings.panel_sleep_hibernate.to_owned());
    }
    parts.join(" · ")
}


/// One problem-device card: name, humanized CM code, missing-driver shape,
/// instance id and driver metadata when the enrichment stage filled it in.
pub(crate) fn render_problem_device(ui: &mut egui::Ui, device: &crate::devhealth::DeviceNode, lang: crate::i18n::Lang) {
    ui.vertical(|ui| {
        ui.horizontal_wrapped(|ui| {
            ui.label(
                egui::RichText::new(&device.name)
                    .size(11.0)
                    .strong()
                    .color(Color32::from_rgb(235, 160, 90)),
            );
            ui.label(
                egui::RichText::new(format!("CM {}", device.problem_code))
                    .size(10.0)
                    .color(theme::text_faint()),
            );
        });
        if let Some(key) = crate::devhealth::problem_code_key(device.problem_code) {
            if let Some(text) = crate::i18n::cm_explanation(lang, key) {
                ui.label(
                    egui::RichText::new(text)
                        .size(10.0)
                        .color(theme::text_secondary()),
                );
            }
        }
        if device.service.is_empty() {
            let strings = crate::i18n::strings(lang);
            ui.label(
                egui::RichText::new(strings.settings_devices_no_driver_service)
                    .size(10.0)
                    .color(Color32::from_rgb(235, 120, 90)),
            );
        }
        if let Some(driver) = &device.driver {
            let strings = crate::i18n::strings(lang);
            let line = strings
                .settings_devices_driver_line
                .replace("{ver}", &driver.version)
                .replace("{date}", &driver.date)
                .replace("{provider}", &driver.provider);
            ui.label(
                egui::RichText::new(line).size(9.5).color(theme::text_faint()),
            );
        }
        ui.label(
            egui::RichText::new(ellipsize_str(&device.device_id, 90))
                .size(9.0)
                .color(theme::text_faint()),
        );
    });
    ui.add_space(3.0);
}

#[derive(Debug, Clone, Copy)]
enum RoleStatusGlyph {
    Working,
    Problem,
    Disabled,
    NotFound,
}

/// Small vector status marks for driver-health rows. Unicode dingbats are
/// not reliable across the exact font/fallback combination egui ends up
/// using on Windows (the round-11 wizard capture rendered them as tofu), so
/// these four states are drawn geometry like the rest of the product icons.
fn paint_role_status_glyph(ui: &mut egui::Ui, glyph: RoleStatusGlyph, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(14.0, 14.0), egui::Sense::hover());
    let painter = ui.painter();
    let stroke = egui::Stroke::new(1.7, color);
    match glyph {
        RoleStatusGlyph::Working => {
            painter.line_segment(
                [
                    Pos2::new(rect.min.x + 3.0, rect.center().y + 0.8),
                    Pos2::new(rect.center().x - 0.7, rect.max.y - 3.4),
                ],
                stroke,
            );
            painter.line_segment(
                [
                    Pos2::new(rect.center().x - 0.7, rect.max.y - 3.4),
                    Pos2::new(rect.max.x - 2.2, rect.min.y + 3.0),
                ],
                stroke,
            );
        }
        RoleStatusGlyph::Problem => {
            let a = Pos2::new(rect.center().x, rect.min.y + 1.6);
            let b = Pos2::new(rect.min.x + 1.7, rect.max.y - 1.9);
            let c = Pos2::new(rect.max.x - 1.7, rect.max.y - 1.9);
            painter.line_segment([a, b], stroke);
            painter.line_segment([b, c], stroke);
            painter.line_segment([c, a], stroke);
            painter.line_segment(
                [
                    Pos2::new(rect.center().x, rect.min.y + 5.2),
                    Pos2::new(rect.center().x, rect.center().y + 1.7),
                ],
                stroke,
            );
            painter.circle_filled(
                Pos2::new(rect.center().x, rect.max.y - 4.0),
                0.9,
                color,
            );
        }
        RoleStatusGlyph::Disabled => {
            painter.circle_stroke(rect.center(), 5.0, stroke);
            painter.line_segment(
                [
                    Pos2::new(rect.min.x + 3.2, rect.max.y - 3.2),
                    Pos2::new(rect.max.x - 3.2, rect.min.y + 3.2),
                ],
                stroke,
            );
        }
        RoleStatusGlyph::NotFound => {
            painter.text(
                rect.center(),
                Align2::CENTER_CENTER,
                "?",
                FontId::proportional(11.0),
                color,
            );
        }
    }
}

/// One curated-role checklist row: status icon, localized role name, the
/// Round-12 graphics-driver health card — the panel-critical driver signal
/// rendered at the top of the devices page. Pure presentation over
/// `gfxhealth::analyze_live`; all analysis logic lives in the module.
pub(crate) fn render_gfx_health_card(ui: &mut egui::Ui, report: &crate::gfxhealth::GfxHealthReport, lang: crate::i18n::Lang) {
    let strings = crate::i18n::strings(lang);

    subheading(ui, strings.settings_gfx_header);

    // Driver facts line — same shape the role rows use so the page reads
    // uniformly.
    if let Some(facts) = &report.facts {
        let line = strings
            .settings_devices_driver_line
            .replace("{ver}", &facts.version)
            .replace("{date}", &facts.date_raw)
            .replace("{provider}", &facts.provider);
        ui.label(egui::RichText::new(line).size(10.5).color(theme::text_secondary()));
        if let Some(age) = report.driver_age_days {
            ui.label(
                egui::RichText::new(strings.settings_gfx_age_line.replace("{days}", &age.to_string()))
                    .size(9.5)
                    .color(theme::text_faint()),
            );
        }
    }

    // Risk verdict — color-coded like the role statuses.
    let (risk_text, risk_color) = match report.risk {
        crate::gfxhealth::RiskLevel::Baseline => (
            strings.settings_gfx_risk_baseline,
            Color32::from_rgb(126, 200, 132),
        ),
        crate::gfxhealth::RiskLevel::Caution => (
            strings.settings_gfx_risk_caution,
            Color32::from_rgb(235, 175, 90),
        ),
        crate::gfxhealth::RiskLevel::Elevated => (
            strings.settings_gfx_risk_elevated,
            Color32::from_rgb(235, 120, 90),
        ),
    };
    ui.label(egui::RichText::new(risk_text).size(10.5).color(risk_color));
    ui.add_space(2.0);

    // Notes in priority order — the education first, then the machine state.
    for note in &report.notes {
        let text = match note {
            crate::gfxhealth::NoteKey::PanelSensitiveEducation => strings.settings_gfx_note_panel_sensitive,
            crate::gfxhealth::NoteKey::WuNotBlocked => strings.settings_gfx_note_wu_open,
            crate::gfxhealth::NoteKey::WuBlockedOk => strings.settings_gfx_note_wu_blocked,
            crate::gfxhealth::NoteKey::DriverVeryFresh => strings.settings_gfx_note_driver_fresh,
            crate::gfxhealth::NoteKey::DriverMatureOk => strings.settings_gfx_note_driver_mature,
            crate::gfxhealth::NoteKey::FactsMissing => strings.settings_gfx_note_facts_missing,
        };
        let color = match note {
            crate::gfxhealth::NoteKey::WuNotBlocked | crate::gfxhealth::NoteKey::DriverVeryFresh => {
                Color32::from_rgb(235, 175, 90)
            }
            crate::gfxhealth::NoteKey::WuBlockedOk | crate::gfxhealth::NoteKey::DriverMatureOk => {
                theme::text_secondary()
            }
            _ => theme::text_faint(),
        };
        ui.label(egui::RichText::new(format!("• {text}")).size(9.5).color(color));
    }
    ui.add_space(2.0);
    ui.label(
        egui::RichText::new(strings.settings_gfx_guidance)
            .size(9.5)
            .color(theme::text_faint()),
    );
}

/// device that resolved it, advice plus official source for non-OK states.
pub(crate) fn render_role_row(ui: &mut egui::Ui, verdict: &crate::driverdb::RoleVerdict, lang: crate::i18n::Lang) {
    let strings = crate::i18n::strings(lang);
    // The problem text is owned outside the match so borrowing it into the
    // row never hits conditional-initialization rules.
    let problem_text = match &verdict.status {
        crate::driverdb::RoleStatus::Problem(code) => {
            format!("{} CM{code}", strings.settings_devices_role_problem)
        }
        _ => String::new(),
    };
    let (glyph, status_text, color) = match &verdict.status {
        crate::driverdb::RoleStatus::Working => (
            RoleStatusGlyph::Working,
            strings.settings_devices_role_working,
            Color32::from_rgb(126, 200, 132),
        ),
        crate::driverdb::RoleStatus::Problem(_) => (
            RoleStatusGlyph::Problem,
            problem_text.as_str(),
            Color32::from_rgb(235, 160, 90),
        ),
        crate::driverdb::RoleStatus::Disabled => (
            RoleStatusGlyph::Disabled,
            strings.settings_devices_role_disabled,
            Color32::from_rgb(235, 175, 90),
        ),
        crate::driverdb::RoleStatus::NotFound => (
            RoleStatusGlyph::NotFound,
            strings.settings_devices_role_notfound,
            theme::text_faint(),
        ),
    };
    ui.horizontal_wrapped(|ui| {
        paint_role_status_glyph(ui, glyph, color);
        ui.label(
            egui::RichText::new(crate::i18n::role_name(lang, verdict.role.slug))
                .size(11.0)
                .color(theme::text_secondary()),
        );
        ui.label(egui::RichText::new(status_text).size(10.0).color(color));
        if !matches!(verdict.status, crate::driverdb::RoleStatus::Working) {
            ui.hyperlink_to(
                egui::RichText::new(strings.settings_devices_source_link).size(9.5),
                verdict.role.source_url,
            );
        }
    });
    // Detail lines only for roles needing attention: working hardware needs
    // no explanation, noise would bury the actionable rows.
    if !matches!(verdict.status, crate::driverdb::RoleStatus::Working) {
        let advice = crate::i18n::role_advice(lang, verdict.role.slug);
        if !advice.is_empty() {
            ui.label(
                egui::RichText::new(advice).size(9.5).color(theme::text_faint()),
            );
        }
        if !verdict.device_name.is_empty() {
            ui.label(
                egui::RichText::new(format!("{} · {}", verdict.device_name, verdict.role.driver_name))
                    .size(9.0)
                    .color(theme::text_faint()),
            );
        } else {
            ui.label(
                egui::RichText::new(verdict.role.driver_name)
                    .size(9.0)
                    .color(theme::text_faint()),
            );
        }
        ui.add_space(2.0);
    }
}

/// Round-12 visual language for document surfaces: the panel's card idiom
/// scaled to settings. Logical control groups get the same elevated-fill +
/// generous-padding treatment the quick panel introduced, replacing the
/// flat wall of loose controls with scannable units.
fn settings_card(ui: &mut egui::Ui, add_contents: impl FnOnce(&mut egui::Ui)) {
    settings_card_accent(ui, None, add_contents);
}

/// Card with an optional engagement accent: a hairline on the left edge in
/// the accent color over a barely tinted ground. Round 15 uses it for the
/// active power mode — the Tesla drive-mode idiom, where the engaged state
/// is distinguished by presence, not by a badge shouting "ACTIVE".
fn settings_card_accent(
    ui: &mut egui::Ui,
    accent: Option<Color32>,
    add_contents: impl FnOnce(&mut egui::Ui),
) {
    // Round-24 visibility repair: the card used to sit +3 RGB units over the
    // window surface — present in code, invisible on screen. Windows-11-class
    // separation (+11) plus a hairline edge, inside the same restraint budget:
    // the grouping structure was always there, it is now actually readable.
    let base = Color32::from_rgb(36, 40, 53);
    let fill = accent.map_or(base, |color| {
        let amount = 0.06_f32;
        let inv = 1.0 - amount;
        Color32::from_rgb(
            (base.r() as f32 * inv + color.r() as f32 * amount) as u8,
            (base.g() as f32 * inv + color.g() as f32 * amount) as u8,
            (base.b() as f32 * inv + color.b() as f32 * amount) as u8,
        )
    });
    let frame = egui::Frame::new()
        .fill(fill)
        .stroke(egui::Stroke::new(1.0, Color32::from_rgba_unmultiplied(255, 255, 255, 13)))
        .corner_radius(egui::CornerRadius::same(10))
        .inner_margin(egui::Margin::symmetric(16, 13))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width() - 32.0);
            add_contents(ui);
        });
    if let Some(color) = accent {
        let rect = frame.response.rect;
        let hairline = egui::Rect::from_min_size(
            Pos2::new(rect.min.x + 5.0, rect.min.y + 7.0),
            Vec2::new(2.5, (rect.height() - 14.0).max(4.0)),
        );
        ui.painter().rect_filled(hairline, 1.2, color);
    }
    ui.add_space(10.0);
}

fn subheading(ui: &mut egui::Ui, text: &str) {
    ui.add_space(6.0);
    ui.label(
        egui::RichText::new(text.to_uppercase())
            .size(11.5)
            .strong()
            .color(theme::ui_accent().gamma_multiply(1.35)),
    );
    ui.add_space(5.0);
}

/// Bounded one-line text for dynamic service/hardware detail strings: the
/// settings document must never let a long error escape the layout.
fn ellipsize_str(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        text.to_owned()
    } else {
        let mut out: String = text.chars().take(max_chars.saturating_sub(1)).collect();
        out.push('…');
        out
    }
}

fn heading(ui: &mut egui::Ui, text: &str) {
    ui.add_space(2.0);
    let row = ui.horizontal(|ui| {
        let (spine_rect, _) = ui.allocate_exact_size(Vec2::new(3.5, 17.0), egui::Sense::hover());
        ui.painter().rect_filled(spine_rect, 1.5, theme::ui_accent().gamma_multiply(1.15));
        ui.add_space(2.0);
        ui.label(
            egui::RichText::new(text)
                .size(20.0)
                .strong()
                .color(theme::text_primary()),
        );
    });
    let _ = row;
    ui.add_space(10.0);
}

fn caption(ui: &mut egui::Ui, text: &str) {
    ui.label(
        egui::RichText::new(text)
            .size(12.0)
            .color(theme::text_secondary()),
    );
}

/// Quiet honesty note — round-14 redesign. The round-13 amber box made every
/// piece of documentation compete with the controls for attention; stacked
/// boxes turned sections into manual pages. Tesla-service-mode restraint:
/// truths are stated as calm dimmed lines, present but never shouting. The
/// hairline leading rule keeps the note visually anchored to its section.
fn note_box(ui: &mut egui::Ui, text: &str) {
    let width = ui.available_width();
    let galley = ui.painter().layout(
        text.to_owned(),
        FontId::proportional(10.5),
        theme::text_faint(),
        width - 14.0,
    );
    let height = galley.size().y + 6.0;
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, height), egui::Sense::hover());
    ui.painter().line_segment(
        [
            Pos2::new(rect.min.x + 1.0, rect.min.y + 5.0),
            Pos2::new(rect.min.x + 1.0, rect.min.y + height - 5.0),
        ],
        egui::Stroke::new(1.5, theme::text_faint().gamma_multiply(0.6)),
    );
    ui.painter().galley(Pos2::new(rect.min.x + 9.0, rect.min.y + 3.0), galley, theme::text_faint());
    ui.add_space(3.0);
}

/// Custom dark-theme checkbox consistent with the rest of the visual
/// language; returns true when clicked (the caller applies the change, so
/// the config — not the widget — owns truth).
fn checkbox(ui: &mut egui::Ui, value: &mut bool, label: &str) -> bool {
    let mut clicked = false;
    ui.horizontal(|ui| {
        // `paint_switch` only paints — it never allocates layout space, so
        // without `allocate_exact_size` the label lands on top of the track
        // (measured in round-6 visual validation: "Start with operating
        // system" rendered across the switch). Allocate first, then paint
        // into the allocation.
        let (alloc_rect, _) = ui.allocate_exact_size(Vec2::new(36.0, 22.0), egui::Sense::hover());
        let switch_rect = egui::Rect::from_min_size(
            alloc_rect.min + Vec2::new(0.0, 1.0),
            Vec2::new(36.0, 20.0),
        );
        let response = theme::paint_switch(ui, switch_rect, *value, Color32::from_rgb(92, 148, 224));
        response.widget_info(|| {
            egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), label)
        });
        if response.clicked() {
            *value = !*value;
            clicked = true;
        }
        ui.add_space(6.0);
        // The label is part of the toggle affordance — it is clickable and
        // wraps instead of truncating on narrow layouts.
        let label_response = ui.add(
            egui::Label::new(egui::RichText::new(label).color(theme::text_primary()))
                .wrap()
                .sense(egui::Sense::click()),
        );
        if label_response.clicked() {
            *value = !*value;
            clicked = true;
        }
    });
    clicked
}
