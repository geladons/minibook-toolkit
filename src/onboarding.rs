//! First-run onboarding wizard.
//!
//! The wizard is deliberately small and honest: it introduces what MiniBook
//! Toolkit is (and what it is not), runs the same read-only device scan the
//! Driver Hub uses, exposes the two consequential first-run recommendations
//! (sleep-to-hibernate protection and the optional privileged hardware
//! service), then gets out of the way. It never installs drivers, never
//! changes hardware behind the user's back, and every terminal outcome is
//! persisted so the wizard is truly one-shot.

use crate::app::ToolkitApp;
use crate::config::OnboardingStatus;
use crate::theme;
use eframe::egui::{self, Align2, Color32, FontId, Pos2, Vec2};
use std::time::Duration;

pub(crate) const ONBOARDING_VIEWPORT_ID: &str = "minibook-toolkit-onboarding";
pub(crate) const ONBOARDING_SIZE: [f32; 2] = [620.0, 560.0];
const FOOTER_HEIGHT: f32 = 58.0;

/// Wizard pages in their mandated order. Keep the order explicit and pure:
/// onboarding is a state machine, not a pile of button-index accidents.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OnboardingStep {
    Welcome,
    Devices,
    Recommendations,
    Done,
}

impl OnboardingStep {
    pub const ALL: [Self; 4] = [
        Self::Welcome,
        Self::Devices,
        Self::Recommendations,
        Self::Done,
    ];

    pub fn index(self) -> usize {
        Self::ALL.iter().position(|step| *step == self).unwrap_or(0)
    }

    pub fn next(self) -> Option<Self> {
        Self::ALL.get(self.index() + 1).copied()
    }

    pub fn back(self) -> Option<Self> {
        self.index()
            .checked_sub(1)
            .and_then(|index| Self::ALL.get(index).copied())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WizardInput {
    Next,
    Back,
    Skip,
    Finish,
    Close,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WizardOutcome {
    Continue,
    Complete(OnboardingStatus),
}

/// Pure navigation/terminal-state machine. UI code supplies input events;
/// persistence is an app-shell concern. This separation is what lets the
/// one-shot contract be tested without standing up an egui window.
#[derive(Debug, Clone)]
pub struct WizardFlow {
    step: OnboardingStep,
}

impl Default for WizardFlow {
    fn default() -> Self {
        Self {
            step: OnboardingStep::Welcome,
        }
    }
}

impl WizardFlow {
    pub fn step(&self) -> OnboardingStep {
        self.step
    }

    pub fn handle(&mut self, input: WizardInput) -> WizardOutcome {
        match input {
            WizardInput::Next => {
                if let Some(next) = self.step.next() {
                    self.step = next;
                    WizardOutcome::Continue
                } else {
                    WizardOutcome::Complete(OnboardingStatus::Completed)
                }
            }
            WizardInput::Back => {
                if let Some(back) = self.step.back() {
                    self.step = back;
                }
                WizardOutcome::Continue
            }
            WizardInput::Finish => {
                if self.step == OnboardingStep::Done {
                    WizardOutcome::Complete(OnboardingStatus::Completed)
                } else {
                    // A finish control must never be reachable before the final
                    // page; if a future UI bug produces the input anyway, the
                    // one-shot state must not be written falsely.
                    WizardOutcome::Continue
                }
            }
            WizardInput::Skip => WizardOutcome::Complete(OnboardingStatus::Skipped),
            WizardInput::Close => {
                if self.step == OnboardingStep::Done {
                    WizardOutcome::Complete(OnboardingStatus::Completed)
                } else {
                    WizardOutcome::Complete(OnboardingStatus::Skipped)
                }
            }
        }
    }
}

/// Whether startup should open the wizard automatically. A migrated install
/// is not fresh even when its old config naturally lacks the additive
/// onboarding field. `InProgress` resumes regardless of freshness: it is
/// crash/interruption recovery, not a repeated first run.
pub fn should_auto_open(fresh_install: bool, status: OnboardingStatus) -> bool {
    status == OnboardingStatus::InProgress
        || (fresh_install && status == OnboardingStatus::NotStarted)
}

pub(crate) struct OnboardingState {
    flow: WizardFlow,
    opened_at: std::time::Instant,
    save_error_visible: bool,
    focus_requested: bool,
}

impl OnboardingState {
    fn new() -> Self {
        Self {
            flow: WizardFlow::default(),
            opened_at: std::time::Instant::now(),
            save_error_visible: false,
            focus_requested: true,
        }
    }
}

impl ToolkitApp {
    /// Open the wizard, either automatically on a genuine first run or
    /// manually from Settings → About. Marking it in-progress first is the
    /// crash-safe half of the one-shot contract: a process death mid-wizard
    /// resumes once instead of silently looking like completion.
    pub(crate) fn open_onboarding(&mut self) {
        if let Some(state) = self.onboarding.as_mut() {
            state.focus_requested = true;
        } else {
            self.onboarding = Some(OnboardingState::new());
        }
        self.store.config.onboarding.status = OnboardingStatus::InProgress;
        let _ = self.save_config();
        // Both scans are explicitly user-visible work caused by the wizard,
        // single-flight, and terminating. Starting them here means the fast
        // device data is normally ready by the time the user reaches page 2.
        self.request_device_scan();
        self.request_hw_snapshot();
        // The sleep recommendation is hardware-dependent too: hibernation
        // usability and the S3/S0 sleep model are read-only capability facts.
        // The snapshot worker is single-flight and terminating, exactly like
        // the device scan, so first-run insight does not become a hidden poll.
        self.refresh_sleep_snapshot();
    }

    /// Persist a terminal wizard outcome. If the durable write fails the
    /// window stays open and the in-memory status returns to InProgress:
    /// pretending completion without persistence would repeat the wizard on
    /// the next launch, which is exactly the bug this state exists to kill.
    pub(crate) fn finish_onboarding(&mut self, terminal: OnboardingStatus) {
        self.store.config.onboarding.status = terminal;
        if self.save_config() {
            self.onboarding = None;
            // First-run completion must not end in an apparently vanished
            // application. The control center opens once through the normal
            // deferred cross-viewport path; a deliberate Skip remains quiet.
            if terminal == OnboardingStatus::Completed {
                self.open_settings_clicked = true;
            }
        } else {
            self.store.config.onboarding.status = OnboardingStatus::InProgress;
            if let Some(state) = self.onboarding.as_mut() {
                state.save_error_visible = true;
            }
        }
    }

    pub fn show_onboarding_viewport(&mut self, ctx: &egui::Context) {
        if self.onboarding.is_none() {
            return;
        }
        let strings = crate::i18n::strings(self.lang);
        let (work, _icon) = self.tray_work_area(ctx);
        let (center, size, min_size) =
            crate::panel::document_layout(work, ONBOARDING_SIZE, [540.0, 470.0]);
        let builder = egui::ViewportBuilder::default()
            .with_title(strings.onboarding_title)
            .with_inner_size(size)
            .with_min_inner_size(min_size)
            .with_resizable(true)
            .with_decorations(true)
            .with_transparent(false)
            .with_taskbar(true)
            .with_position(center)
            .with_visible(true);
        let fresh = self
            .onboarding
            .as_ref()
            .is_some_and(|state| state.opened_at.elapsed() < Duration::from_millis(500));
        let focus_requested = self
            .onboarding
            .as_ref()
            .is_some_and(|state| state.focus_requested);
        ctx.show_viewport_immediate(
            egui::ViewportId::from_hash_of(ONBOARDING_VIEWPORT_ID),
            builder,
            |ui, _class| {
                self.render_onboarding(ui);
            },
        );
        if fresh {
            ctx.send_viewport_cmd_to(
                egui::ViewportId::from_hash_of(ONBOARDING_VIEWPORT_ID),
                egui::ViewportCommand::OuterPosition(center),
            );
        }
        if focus_requested {
            // Opening/re-entering the wizard is always an explicit product
            // transition (first launch or the About button), so taking focus
            // is correct. Clear after issuing the command; this is not a
            // repeated focus grab.
            ctx.send_viewport_cmd_to(
                egui::ViewportId::from_hash_of(ONBOARDING_VIEWPORT_ID),
                egui::ViewportCommand::Focus,
            );
            if let Some(state) = self.onboarding.as_mut() {
                state.focus_requested = false;
            }
        }
    }

    fn render_onboarding(&mut self, ui: &mut egui::Ui) {
        let strings = crate::i18n::strings(self.lang);
        let mut input = None;
        if ui.input(|input| input.viewport().close_requested())
            || ui.input(|input| input.key_pressed(egui::Key::Escape))
        {
            input = Some(WizardInput::Close);
        }

        let full = ui.max_rect();
        ui.painter().rect_filled(full, 0.0, Color32::from_rgb(24, 28, 36));
        // Subtle top accent band: the wizard is a first-run product surface,
        // not another gray document window. It stays outside interactive
        // controls and uses the unified product accent.
        let accent_rect = egui::Rect::from_min_size(full.min, Vec2::new(full.width(), 3.0));
        ui.painter().rect_filled(accent_rect, 0.0, theme::ui_accent());

        let footer_rect = egui::Rect::from_min_max(
            Pos2::new(full.min.x, full.max.y - FOOTER_HEIGHT),
            full.max,
        );
        let content_rect = egui::Rect::from_min_max(
            full.min,
            Pos2::new(full.max.x, full.max.y - FOOTER_HEIGHT),
        );

        let mut content_ui = ui.new_child(egui::UiBuilder::new().max_rect(content_rect));
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(&mut content_ui, |ui| {
                ui.add_space(14.0);
                ui.horizontal(|ui| {
                    ui.add_space(24.0);
                    ui.vertical(|ui| {
                        ui.set_width(content_rect.width() - 48.0);
                        self.render_onboarding_step(ui);
                        ui.add_space(10.0);
                    });
                });
            });

        // Footer separator and progress/navigation row.
        ui.painter().line_segment(
            [
                Pos2::new(footer_rect.min.x, footer_rect.min.y + 0.5),
                Pos2::new(footer_rect.max.x, footer_rect.min.y + 0.5),
            ],
            egui::Stroke::new(1.0, Color32::from_rgba_unmultiplied(255, 255, 255, 18)),
        );
        let mut footer_ui = ui.new_child(
            egui::UiBuilder::new().max_rect(footer_rect.shrink2(Vec2::new(20.0, 10.0))),
        );
        let step = self
            .onboarding
            .as_ref()
            .map(|state| state.flow.step())
            .unwrap_or(OnboardingStep::Welcome);
        footer_ui.horizontal(|ui| {
            if step != OnboardingStep::Done {
                if ui
                    .add(egui::Button::new(strings.onboarding_skip).min_size(Vec2::new(78.0, 28.0)))
                    .clicked()
                {
                    input = Some(WizardInput::Skip);
                }
            } else {
                ui.label(
                    egui::RichText::new(strings.onboarding_close_means_skip)
                        .size(9.5)
                        .color(theme::text_faint()),
                );
            }

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let primary_label = if step == OnboardingStep::Done {
                    strings.onboarding_finish
                } else {
                    strings.onboarding_next
                };
                let primary = egui::Button::new(
                    egui::RichText::new(primary_label).color(Color32::WHITE),
                )
                .fill(theme::ui_accent().gamma_multiply(0.82))
                .min_size(Vec2::new(92.0, 28.0));
                if ui.add(primary).clicked() {
                    input = Some(if step == OnboardingStep::Done {
                        WizardInput::Finish
                    } else {
                        WizardInput::Next
                    });
                }
                if step.back().is_some() {
                    if ui
                        .add(egui::Button::new(strings.onboarding_back).min_size(Vec2::new(78.0, 28.0)))
                        .clicked()
                    {
                        input = Some(WizardInput::Back);
                    }
                }
                // Compact step dots: shape redundancy for progress without a
                // noisy "1 of 4" label competing with the buttons.
                ui.add_space(10.0);
                // The footer itself is right-to-left so the primary action
                // anchors to the right. Allocate dots in reverse therefore:
                // the visual order still reads Welcome → Devices →
                // Recommendations → Done left-to-right.
                for dot_step in OnboardingStep::ALL.iter().rev().copied() {
                    let active = dot_step == step;
                    let done = dot_step.index() < step.index();
                    let color = if active {
                        theme::ui_accent()
                    } else if done {
                        theme::ui_accent().gamma_multiply(0.55)
                    } else {
                        Color32::from_rgba_unmultiplied(255, 255, 255, 42)
                    };
                    let (rect, _) = ui.allocate_exact_size(Vec2::new(10.0, 10.0), egui::Sense::hover());
                    ui.painter().circle_filled(rect.center(), if active { 4.0 } else { 3.0 }, color);
                }
            });
        });

        if let Some(input) = input {
            let outcome = self
                .onboarding
                .as_mut()
                .map(|state| state.flow.handle(input));
            if let Some(WizardOutcome::Complete(status)) = outcome {
                self.finish_onboarding(status);
            }
        }
    }

    fn render_onboarding_step(&mut self, ui: &mut egui::Ui) {
        let strings = crate::i18n::strings(self.lang);
        let step = self
            .onboarding
            .as_ref()
            .map(|state| state.flow.step())
            .unwrap_or(OnboardingStep::Welcome);
        match step {
            OnboardingStep::Welcome => self.render_onboarding_welcome(ui),
            OnboardingStep::Devices => self.render_onboarding_devices(ui),
            OnboardingStep::Recommendations => self.render_onboarding_recommendations(ui),
            OnboardingStep::Done => {
                onboarding_heading(ui, strings.onboarding_done_headline, 22.0);
                onboarding_body(ui, strings.onboarding_done_body);
                ui.add_space(12.0);
                onboarding_feature(
                    ui,
                    strings.onboarding_done_point_tray,
                    theme::mode_accent(crate::mode::Mode::Normal),
                );
                onboarding_feature(
                    ui,
                    strings.onboarding_done_point_panel,
                    theme::mode_accent(crate::mode::Mode::Eco),
                );
                onboarding_feature(
                    ui,
                    strings.onboarding_done_point_settings,
                    theme::mode_accent(crate::mode::Mode::Max),
                );
                ui.add_space(12.0);
                onboarding_note(ui, strings.onboarding_done_settings_note);
            }
        }
        if self
            .onboarding
            .as_ref()
            .is_some_and(|state| state.save_error_visible)
        {
            ui.add_space(8.0);
            ui.label(
                egui::RichText::new(strings.onboarding_save_error)
                    .size(10.5)
                    .color(Color32::from_rgb(235, 120, 90)),
            );
        }
    }

    fn render_onboarding_welcome(&mut self, ui: &mut egui::Ui) {
        let strings = crate::i18n::strings(self.lang);
        onboarding_heading(ui, strings.onboarding_welcome_headline, 23.0);
        onboarding_body(ui, strings.onboarding_welcome_body);
        ui.add_space(12.0);
        onboarding_feature(
            ui,
            strings.onboarding_welcome_point_power,
            Color32::from_rgb(88, 160, 230),
        );
        onboarding_feature(
            ui,
            strings.onboarding_welcome_point_sleep,
            Color32::from_rgb(126, 200, 132),
        );
        onboarding_feature(
            ui,
            strings.onboarding_welcome_point_devices,
            Color32::from_rgb(218, 182, 84),
        );
        ui.add_space(14.0);
        onboarding_mode_strip(ui, strings);
        ui.add_space(12.0);
        onboarding_note(ui, strings.onboarding_welcome_honesty);
    }

    fn render_onboarding_devices(&mut self, ui: &mut egui::Ui) {
        let strings = crate::i18n::strings(self.lang);
        onboarding_heading(ui, strings.onboarding_devices_headline, 21.0);
        onboarding_body(ui, strings.onboarding_devices_body);
        ui.add_space(8.0);

        if self.device_scan_loading && self.device_scan.is_none() {
            ui.label(
                egui::RichText::new(strings.onboarding_devices_scanning)
                    .size(11.5)
                    .color(theme::text_secondary()),
            );
        } else if let Some(scan) = &self.device_scan {
            let problems = scan.problem_devices().count();
            let summary = strings
                .onboarding_devices_summary
                .replace("{total}", &scan.devices.len().to_string())
                .replace("{problems}", &problems.to_string())
                .replace("{disabled}", &scan.disabled_devices().count().to_string());
            ui.label(
                egui::RichText::new(summary)
                    .size(11.0)
                    .color(theme::text_secondary()),
            );
            if self.device_scan_loading || !scan.drivers_enriched {
                ui.label(
                    egui::RichText::new(strings.onboarding_devices_enriching)
                        .size(10.0)
                        .color(theme::text_faint()),
                );
            }
            ui.add_space(8.0);
            let problem_nodes: Vec<&crate::devhealth::DeviceNode> =
                scan.problem_devices().take(2).collect();
            if !problem_nodes.is_empty() {
                // The numeric summary is machine-wide. If a real problem
                // exists outside the curated checklist, hiding it while still
                // counting it would be a quiet contradiction — show the first
                // concrete evidence and let the full Driver Hub carry the rest.
                onboarding_heading(ui, strings.settings_devices_problems_header, 13.0);
                for device in problem_nodes {
                    crate::settings::render_problem_device(ui, device, self.lang);
                }
                ui.add_space(4.0);
            }
            onboarding_heading(ui, strings.settings_devices_expected_header, 13.0);
            let verdicts = crate::driverdb::evaluate(scan);
            for verdict in verdicts.iter().filter(|verdict| verdict.role.user_facing) {
                crate::settings::render_role_row(ui, verdict, self.lang);
            }
        } else if let Some(error) = &self.device_scan_error {
            ui.label(
                egui::RichText::new(
                    strings
                        .onboarding_devices_failed
                        .replace("{error}", error),
                )
                .size(11.0)
                .color(Color32::from_rgb(235, 120, 90)),
            );
        }

        ui.add_space(8.0);
        onboarding_note(ui, strings.onboarding_devices_more);
    }

    fn render_onboarding_recommendations(&mut self, ui: &mut egui::Ui) {
        let strings = crate::i18n::strings(self.lang);
        onboarding_heading(ui, strings.onboarding_recommendations_headline, 21.0);
        onboarding_body(ui, strings.onboarding_recommendations_body);
        ui.add_space(10.0);

        // Sleep guardian recommendation. The default product configuration is
        // already protective on battery; this control exposes that truth and
        // lets the user consciously opt out before the first long sleep.
        onboarding_card(ui, |ui| {
            ui.label(
                egui::RichText::new(strings.onboarding_sleep_title)
                    .size(13.0)
                    .color(theme::text_primary()),
            );
            ui.label(
                egui::RichText::new(strings.onboarding_sleep_body)
                    .size(10.5)
                    .color(theme::text_secondary()),
            );
            ui.add_space(3.0);
            if self.sleep_snapshot_loading && self.sleep_snapshot.is_none() {
                ui.label(
                    egui::RichText::new(strings.onboarding_sleep_caps_checking)
                        .size(9.8)
                        .color(theme::text_faint()),
                );
            } else if let Some(snapshot) = &self.sleep_snapshot {
                let caps = &snapshot.capabilities;
                let sleep_model = if caps.states.s3.is_available() {
                    strings.onboarding_sleep_model_s3
                } else if caps.states.s0_low_power_idle.is_available() {
                    strings.onboarding_sleep_model_s0
                } else {
                    strings.onboarding_sleep_model_unknown
                };
                let hibernate = match caps.hibernation {
                    crate::sleepcap::HibernationStatus::Enabled => {
                        strings.settings_sleep_state_enabled
                    }
                    crate::sleepcap::HibernationStatus::Disabled => {
                        strings.settings_sleep_state_disabled
                    }
                    crate::sleepcap::HibernationStatus::Unsupported => {
                        strings.settings_sleep_state_unsupported
                    }
                    crate::sleepcap::HibernationStatus::Unknown => {
                        strings.settings_sleep_state_unknown
                    }
                };
                ui.label(
                    egui::RichText::new(
                        strings
                            .onboarding_sleep_caps_line
                            .replace("{sleep}", sleep_model)
                            .replace("{hibernate}", hibernate),
                    )
                    .size(9.8)
                    .color(theme::text_faint()),
                );
            }
            ui.add_space(4.0);
            let enabled = self.store.config.hibernate_after_sleep_minutes_ac != 0
                || self.store.config.hibernate_after_sleep_minutes_dc != 0;
            let (alloc_rect, _) = ui.allocate_exact_size(Vec2::new(36.0, 22.0), egui::Sense::hover());
            let switch_rect = egui::Rect::from_min_size(
                alloc_rect.min + Vec2::new(0.0, 1.0),
                Vec2::new(36.0, 20.0),
            );
            let response = theme::paint_switch(ui, switch_rect, enabled, theme::ui_accent());
            response.widget_info(|| {
                egui::WidgetInfo::labeled(
                    egui::Role::Button,
                    ui.is_enabled(),
                    strings.onboarding_sleep_enable,
                )
            });
            ui.painter().text(
                Pos2::new(alloc_rect.max.x + 10.0, alloc_rect.center().y),
                Align2::LEFT_CENTER,
                strings.onboarding_sleep_enable,
                FontId::proportional(11.5),
                theme::text_primary(),
            );
            if response.clicked() {
                if enabled {
                    self.store.config.hibernate_after_sleep_minutes_ac = 0;
                    self.store.config.hibernate_after_sleep_minutes_dc = 0;
                } else {
                    self.store.config.hibernate_after_sleep_minutes_ac = 0;
                    self.store.config.hibernate_after_sleep_minutes_dc = 120;
                }
                self.save_config();
                self.reconfigure_sleep_guardian();
            }
        });
        ui.add_space(10.0);

        // Optional privileged hardware service. The deploy action is explicit
        // and carries one UAC consent; the wizard itself never elevates just
        // by being shown.
        onboarding_card(ui, |ui| {
            ui.label(
                egui::RichText::new(strings.onboarding_hw_title)
                    .size(13.0)
                    .color(theme::text_primary()),
            );
            ui.label(
                egui::RichText::new(strings.onboarding_hw_body)
                    .size(10.5)
                    .color(theme::text_secondary()),
            );
            ui.add_space(5.0);
            if self.hw_snapshot_loading {
                ui.label(
                    egui::RichText::new(strings.onboarding_hw_checking)
                        .size(10.0)
                        .color(theme::text_faint()),
                );
            }
            match self.hw_setup_state.as_ref() {
                Some(crate::hwsetup::ServiceSetupState::Running) => {
                    ui.label(
                        egui::RichText::new(strings.onboarding_hw_running)
                            .size(10.5)
                            .color(Color32::from_rgb(126, 200, 132)),
                    );
                    if let Some(snapshot) = &self.hw_snapshot {
                        let caps = capability_summary(&snapshot.capabilities, strings);
                        if !caps.is_empty() {
                            ui.label(
                                egui::RichText::new(caps)
                                    .size(9.8)
                                    .color(theme::text_secondary()),
                            );
                        }
                    }
                }
                Some(crate::hwsetup::ServiceSetupState::BinaryMissing) => {
                    ui.label(
                        egui::RichText::new(strings.onboarding_hw_binary_missing)
                            .size(10.5)
                            .color(Color32::from_rgb(235, 120, 90)),
                    );
                }
                Some(crate::hwsetup::ServiceSetupState::Unknown(error)) => {
                    ui.label(
                        egui::RichText::new(
                            strings
                                .onboarding_hw_unknown
                                .replace("{error}", error),
                        )
                        .size(10.0)
                        .color(Color32::from_rgb(235, 160, 90)),
                    );
                }
                Some(crate::hwsetup::ServiceSetupState::NotInstalled)
                | Some(crate::hwsetup::ServiceSetupState::Stopped)
                | None => {
                    let installing = self.hw_setup_op_in_progress;
                    let label = if installing {
                        strings.onboarding_hw_installing
                    } else if self.hw_legacy_service_present {
                        strings.settings_hw_migrate_button
                    } else {
                        strings.onboarding_hw_install
                    };
                    if ui
                        .add_enabled(
                            !installing,
                            egui::Button::new(label).min_size(Vec2::new(190.0, 28.0)),
                        )
                        .clicked()
                    {
                        self.hw_setup_op(true);
                    }
                    if installing {
                        if let Some(progress) = self.hw_setup_progress.as_ref() {
                            ui.label(
                                egui::RichText::new(crate::i18n::hw_bootstrap_progress_text(
                                    self.lang, progress,
                                ))
                                .size(9.8)
                                .color(theme::text_secondary()),
                            );
                        }
                    }
                    ui.label(
                        egui::RichText::new(strings.onboarding_hw_optional_note)
                            .size(9.8)
                            .color(theme::text_faint()),
                    );
                }
            }
            if let Some(result) = &self.hw_setup_op_result {
                let (text, ok) = match result {
                    Ok(detail) => (
                        strings.onboarding_hw_installed.replace("{detail}", detail),
                        true,
                    ),
                    Err(error) => (
                        strings.onboarding_hw_install_failed.replace("{error}", error),
                        false,
                    ),
                };
                ui.label(
                    egui::RichText::new(ellipsize(&text, 150))
                        .size(9.8)
                        .color(if ok {
                            theme::text_secondary()
                        } else {
                            Color32::from_rgb(235, 120, 90)
                        }),
                );
            }
        });
    }
}

fn capability_summary(
    capabilities: &crate::hwproto::ServiceCapabilities,
    strings: &crate::i18n::Strings,
) -> String {
    let mut parts = Vec::new();
    if matches!(
        capabilities.rapl_control.state,
        crate::hwproto::CapabilityState::Available
    ) {
        parts.push(strings.onboarding_hw_cap_rapl);
    }
    if matches!(
        capabilities.fan_read.state,
        crate::hwproto::CapabilityState::Available
    ) {
        parts.push(strings.onboarding_hw_cap_fan_read);
    }
    if matches!(
        capabilities.fan_control.state,
        crate::hwproto::CapabilityState::Available
    ) {
        parts.push(strings.onboarding_hw_cap_fan_control);
    }
    if parts.is_empty() {
        return String::new();
    }
    strings
        .onboarding_hw_caps_line
        .replace("{caps}", &parts.join(" · "))
}

/// Static visual mode legend for the welcome page. It is deliberately not
/// interactive — onboarding explains before it asks the user to operate the
/// product — but it gives the otherwise text-heavy first page the same mode
/// identity the panel and widget use.
fn onboarding_mode_strip(ui: &mut egui::Ui, strings: &crate::i18n::Strings) {
    let width = ui.available_width();
    let gap = 8.0;
    let card_w = ((width - gap * 2.0) / 3.0).max(120.0);
    ui.horizontal(|ui| {
        for (index, mode) in crate::mode::Mode::ALL.iter().enumerate() {
            if index > 0 {
                ui.add_space(gap);
            }
            let (rect, _) = ui.allocate_exact_size(Vec2::new(card_w, 64.0), egui::Sense::hover());
            let accent = theme::mode_accent(*mode);
            ui.painter().rect_filled(
                rect,
                8.0,
                Color32::from_rgba_unmultiplied(accent.r(), accent.g(), accent.b(), 20),
            );
            ui.painter().rect_stroke(
                rect.shrink(0.5),
                8.0,
                egui::Stroke::new(
                    1.0,
                    Color32::from_rgba_unmultiplied(accent.r(), accent.g(), accent.b(), 72),
                ),
                egui::StrokeKind::Inside,
            );
            theme::draw_mode_glyph(
                ui.painter(),
                *mode,
                Pos2::new(rect.min.x + 19.0, rect.center().y),
                true,
                1.15,
            );
            let (name, desc) = match *mode {
                crate::mode::Mode::Eco => (strings.mode_eco, strings.mode_eco_desc),
                crate::mode::Mode::Normal => (strings.mode_normal, strings.mode_normal_desc),
                crate::mode::Mode::Max => (strings.mode_max, strings.mode_max_desc),
            };
            ui.painter().text(
                Pos2::new(rect.min.x + 36.0, rect.center().y - 9.0),
                Align2::LEFT_CENTER,
                name,
                FontId::proportional(12.0),
                theme::text_primary(),
            );
            ui.painter().text(
                Pos2::new(rect.min.x + 36.0, rect.center().y + 9.0),
                Align2::LEFT_CENTER,
                desc,
                FontId::proportional(9.4),
                theme::text_secondary(),
            );
        }
    });
}

fn onboarding_heading(ui: &mut egui::Ui, text: &str, size: f32) {
    ui.label(
        egui::RichText::new(text)
            .size(size)
            .strong()
            .color(theme::text_primary()),
    );
    ui.add_space(8.0);
}

fn onboarding_body(ui: &mut egui::Ui, text: &str) {
    ui.label(
        egui::RichText::new(text)
            .size(11.5)
            .color(theme::text_secondary()),
    );
}

fn onboarding_feature(ui: &mut egui::Ui, text: &str, accent: Color32) {
    ui.horizontal(|ui| {
        let (rect, _) = ui.allocate_exact_size(Vec2::new(18.0, 18.0), egui::Sense::hover());
        ui.painter().circle_filled(rect.center(), 4.0, accent);
        ui.label(
            egui::RichText::new(text)
                .size(11.0)
                .color(theme::text_primary()),
        );
    });
    ui.add_space(4.0);
}

/// Shared emphasized explanation box used by the wizard. Unlike the warning
/// box in settings this is neutral blue: first-run honesty is information,
/// not an alarm.
fn onboarding_note(ui: &mut egui::Ui, text: &str) {
    let width = ui.available_width();
    let galley = ui.painter().layout(
        text.to_owned(),
        FontId::proportional(10.5),
        theme::text_secondary(),
        width - 22.0,
    );
    let height = galley.size().y + 16.0;
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, height), egui::Sense::hover());
    ui.painter().rect_filled(
        rect,
        8.0,
        Color32::from_rgba_unmultiplied(88, 160, 230, 18),
    );
    ui.painter().rect_stroke(
        rect.shrink(0.5),
        8.0,
        egui::Stroke::new(1.0, Color32::from_rgba_unmultiplied(88, 160, 230, 58)),
        egui::StrokeKind::Inside,
    );
    ui.painter().galley(
        Pos2::new(rect.min.x + 11.0, rect.min.y + 8.0),
        galley,
        theme::text_secondary(),
    );
}

fn onboarding_card(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui)) {
    let width = ui.available_width();
    egui::Frame::new()
        .fill(theme::card_fill())
        .stroke(egui::Stroke::new(
            1.0,
            Color32::from_rgba_unmultiplied(255, 255, 255, 18),
        ))
        .corner_radius(egui::CornerRadius::same(8))
        .inner_margin(egui::Margin::symmetric(12, 10))
        .show(ui, |ui| {
            ui.set_width(width - 26.0);
            add(ui);
        });
}

fn ellipsize(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        text.to_owned()
    } else {
        let mut out: String = text.chars().take(max_chars.saturating_sub(1)).collect();
        out.push('…');
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wizard_step_order_is_exact() {
        let mut flow = WizardFlow::default();
        assert_eq!(flow.step(), OnboardingStep::Welcome);
        assert_eq!(flow.handle(WizardInput::Next), WizardOutcome::Continue);
        assert_eq!(flow.step(), OnboardingStep::Devices);
        assert_eq!(flow.handle(WizardInput::Next), WizardOutcome::Continue);
        assert_eq!(flow.step(), OnboardingStep::Recommendations);
        assert_eq!(flow.handle(WizardInput::Next), WizardOutcome::Continue);
        assert_eq!(flow.step(), OnboardingStep::Done);
        assert_eq!(
            flow.handle(WizardInput::Next),
            WizardOutcome::Complete(OnboardingStatus::Completed)
        );
    }

    #[test]
    fn back_is_bounded_and_exact() {
        let mut flow = WizardFlow::default();
        assert_eq!(flow.handle(WizardInput::Back), WizardOutcome::Continue);
        assert_eq!(flow.step(), OnboardingStep::Welcome);
        flow.handle(WizardInput::Next);
        flow.handle(WizardInput::Next);
        assert_eq!(flow.step(), OnboardingStep::Recommendations);
        flow.handle(WizardInput::Back);
        assert_eq!(flow.step(), OnboardingStep::Devices);
    }

    #[test]
    fn skip_and_close_are_terminal_as_skipped_before_done() {
        for inputs in [
            vec![],
            vec![WizardInput::Next],
            vec![WizardInput::Next, WizardInput::Next],
        ] {
            for terminal in [WizardInput::Skip, WizardInput::Close] {
                let mut flow = WizardFlow::default();
                for input in &inputs {
                    flow.handle(*input);
                }
                assert_eq!(
                    flow.handle(terminal),
                    WizardOutcome::Complete(OnboardingStatus::Skipped)
                );
            }
        }
    }

    #[test]
    fn close_on_done_records_completion_not_skip() {
        let mut flow = WizardFlow::default();
        for _ in 0..3 {
            flow.handle(WizardInput::Next);
        }
        assert_eq!(flow.step(), OnboardingStep::Done);
        assert_eq!(
            flow.handle(WizardInput::Close),
            WizardOutcome::Complete(OnboardingStatus::Completed)
        );
    }

    #[test]
    fn premature_finish_is_not_a_false_terminal_state() {
        let mut flow = WizardFlow::default();
        assert_eq!(flow.handle(WizardInput::Finish), WizardOutcome::Continue);
        assert_eq!(flow.step(), OnboardingStep::Welcome);
        flow.handle(WizardInput::Next);
        assert_eq!(flow.handle(WizardInput::Finish), WizardOutcome::Continue);
        assert_eq!(flow.step(), OnboardingStep::Devices);
    }

    #[test]
    fn auto_open_only_for_genuine_first_run_or_interrupted_wizard() {
        assert!(should_auto_open(true, OnboardingStatus::NotStarted));
        assert!(!should_auto_open(false, OnboardingStatus::NotStarted));
        assert!(!should_auto_open(true, OnboardingStatus::Completed));
        assert!(!should_auto_open(true, OnboardingStatus::Skipped));
        assert!(should_auto_open(false, OnboardingStatus::InProgress));
        assert!(should_auto_open(true, OnboardingStatus::InProgress));
    }

    #[test]
    fn default_config_does_not_override_first_run_detection() {
        let config = crate::config::Config::default();
        assert_eq!(config.onboarding.status, OnboardingStatus::NotStarted);
        assert!(should_auto_open(true, config.onboarding.status));
        assert!(!should_auto_open(false, config.onboarding.status));
    }
}
