//! Desktop widget — round-6 redesign (feature 2 of SPEC-R6).
//!
//! Same visual language as the flyout panel: mini mode cards instead of gray
//! buttons, mode glyphs, a compact battery+CPU line, translucent plate with
//! configurable opacity. Preserved behaviors from rounds 1-5: drag-to-move,
//! position persistence, no taskbar slot, fixed geometry
//! (round-5 regression invariant — the window must never cover the screen),
//! about panel as the second fixed size. The drag handle is the whole plate
//! background in round 6 — the rounds 1-5 bottom strip was a 5 px edge zone
//! users could not discover, and egui 0.38's containment hit-testing lets
//! foreground controls keep their clicks while drags fall through.

use crate::config::DisplayItems;
use crate::mode::Mode;
use crate::sysmon::BatteryStatus;
use crate::theme;
use eframe::egui::{self, Align2, Color32, FontId, Pos2, Sense, Stroke, Vec2};

pub const WIDGET_SIZE: [f32; 2] = [368.0, 116.0];
pub const ABOUT_SIZE: [f32; 2] = [400.0, 208.0];

#[derive(Debug, Clone)]
pub struct WidgetState {
    pub visible: bool,
    pub about_open: bool,
    pub last_outer_pos: Option<Pos2>,
    pub pending_position_save: Option<(Pos2, std::time::Instant)>,
    /// When the widget was last made visible. Position commands sent to a
    /// still-hidden window are dropped by the Windows/winit pair (measured
    /// in round-6 validation: the widget reappeared at the creation artifact
    /// position instead of the persisted one), so the target position is
    /// re-asserted on every pass for a short window after each show.
    pub shown_at: Option<std::time::Instant>,
}

impl WidgetState {
    pub fn new(visible: bool) -> Self {
        Self {
            visible,
            about_open: false,
            last_outer_pos: None,
            pending_position_save: None,
            // A startup-visible widget needs the same re-assert treatment:
            // the builder position is creation-time and therefore unreliable
            // on this Windows/winit pair.
            shown_at: if visible {
                Some(std::time::Instant::now())
            } else {
                None
            },
        }
    }
}

/// Live-data snapshot sampled by the app at 1 Hz strictly while the widget
/// is visible; a hidden widget samples nothing and repaints never.
#[derive(Debug, Clone, Copy, Default)]
pub struct WidgetLive {
    pub battery: Option<BatteryStatus>,
    pub cpu_percent: Option<f32>,
    pub cpu_mhz: Option<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WidgetAction {
    SetMode(Mode),
    Hide,
    StartDrag,
    CloseAbout,
    ToggleAgentMode,
    ToggleKeepScreenOn,
    DisplayOffNow,
    OpenControlCenter,
}

pub fn show_widget(
    ui: &mut egui::Ui,
    current_mode: Option<Mode>,
    agent_mode: bool,
    keep_screen_on: bool,
    status_text: Option<&str>,
    about_open: bool,
    config_path: &str,
    strings: &crate::i18n::Strings,
    opacity: f32,
    live: &WidgetLive,
    display: DisplayItems,
) -> Vec<WidgetAction> {
    let mut actions = Vec::new();
    let outer_rect = ui.max_rect();

    // The transparent native window contains this single rounded translucent plate.
    ui.painter()
        .rect_filled(outer_rect, 14.0, theme::plate_color(opacity));
    ui.painter().rect_stroke(
        outer_rect.shrink(0.5),
        14.0,
        Stroke::new(1.0, theme::plate_border()),
        egui::StrokeKind::Inside,
    );

    // The whole plate background is the drag handle. egui's hit testing is
    // containment-based, not paint-order-based: a small click-only widget
    // sitting inside a big drag-sensing rect still receives its clicks while
    // drags fall through to the background (verified against egui 0.38
    // hit_test.rs — the "big background thing" branch, and empirically in
    // round-6 validation: card clicks switch modes, drags anywhere move the
    // window). The rounds 1-5 slim bottom strip existed because of a
    // paint-order misdiagnosis and was effectively undiscoverable (5 px tall
    // at the window edge); the X close button is the single honest close
    // affordance, so the strip's double-click-to-hide shortcut is gone too.
    // `Sense::drag()` only — never click — so the background can never win a
    // click against any foreground control.
    let drag_response = ui.interact(
        outer_rect,
        ui.scope_id().with("widget-background-drag"),
        Sense::drag(),
    );
    if drag_response.drag_started() {
        actions.push(WidgetAction::StartDrag);
    }

    if about_open {
        render_about(ui, outer_rect, config_path, strings, &mut actions);
        return actions;
    }

    // --- mode mini-cards row ---------------------------------------------------
    let cards_top = outer_rect.min.y + 9.0;
    let card_h = 34.0;
    let margin = 10.0;
    let close_w = 26.0;
    let available = outer_rect.width() - margin * 2.0 - close_w - 6.0;
    let card_w = (available - 2.0 * 6.0) / 3.0;
    for (index, mode) in Mode::ALL.iter().enumerate() {
        let x = outer_rect.min.x + margin + index as f32 * (card_w + 6.0);
        let rect = egui::Rect::from_min_size(Pos2::new(x, cards_top), Vec2::new(card_w, card_h));
        let name = match mode {
            Mode::Eco => strings.mode_eco,
            Mode::Normal => strings.mode_normal,
            Mode::Max => strings.mode_max,
        };
        if widget_mode_card(ui, rect, *mode, current_mode == Some(*mode), name) {
            actions.push(WidgetAction::SetMode(*mode));
        }
    }
    // Close button at the row's right end.
    let close_rect = egui::Rect::from_min_size(
        Pos2::new(outer_rect.max.x - margin - close_w + 2.0, cards_top + 4.0),
        Vec2::new(24.0, 24.0),
    );
    if close_button(ui, close_rect) {
        actions.push(WidgetAction::Hide);
    }

    // --- compact live status line ------------------------------------------------
    let status_y = cards_top + card_h + 8.0;
    render_live_line(ui, outer_rect.min.x + margin + 2.0, status_y, strings, live, display);

    // --- toggle chips row ---------------------------------------------------------
    let chips_y = status_y + 20.0;
    let mut chip_x = outer_rect.min.x + margin;
    let chip_h = 19.0;
    let agent_width = measure_chip(ui, strings.widget_agent) + 26.0;
    if toggle_chip(
        ui,
        Pos2::new(chip_x, chips_y),
        Vec2::new(agent_width, chip_h),
        strings.widget_agent,
        agent_mode,
        Color32::from_rgb(168, 122, 214),
    ) {
        actions.push(WidgetAction::ToggleAgentMode);
    }
    chip_x += agent_width + 6.0;
    let screen_width = measure_chip(ui, strings.widget_screen) + 26.0;
    if toggle_chip(
        ui,
        Pos2::new(chip_x, chips_y),
        Vec2::new(screen_width, chip_h),
        strings.widget_screen,
        keep_screen_on,
        Color32::from_rgb(218, 182, 84),
    ) {
        actions.push(WidgetAction::ToggleKeepScreenOn);
    }
    chip_x += screen_width + 6.0;
    let open_width = measure_chip(ui, strings.widget_open_control_center) + 18.0;
    if action_chip(
        ui,
        Pos2::new(chip_x, chips_y),
        Vec2::new(open_width, chip_h),
        strings.widget_open_control_center,
        Some(strings.widget_open_control_center_tooltip),
    ) {
        actions.push(WidgetAction::OpenControlCenter);
    }
    chip_x += open_width + 6.0;
    let off_width = measure_chip(ui, strings.panel_display_off_button) + 18.0;
    if action_chip(
        ui,
        Pos2::new(chip_x, chips_y),
        Vec2::new(off_width, chip_h),
        strings.panel_display_off_button,
        Some(strings.display_off_wake_hint),
    ) {
        actions.push(WidgetAction::DisplayOffNow);
    }

    if let Some(status) = status_text {
        ui.painter().text(
            Pos2::new(outer_rect.min.x + margin + 2.0, outer_rect.max.y - 8.0),
            Align2::LEFT_BOTTOM,
            status,
            FontId::proportional(9.5),
            theme::text_faint(),
        );
    }

    actions
}

fn measure_chip(ui: &egui::Ui, label: &str) -> f32 {
    ui.painter()
        .layout_no_wrap(label.to_owned(), FontId::proportional(10.0), Color32::WHITE)
        .size()
        .x
}

/// Mini mode card for the widget: glyph + name, active state highlighted with
/// the mode accent fill. Deliberately smaller than the panel cards — the
/// widget is ambient, the panel is the primary control surface.
fn widget_mode_card(
    ui: &mut egui::Ui,
    rect: egui::Rect,
    mode: Mode,
    active: bool,
    name: &str,
) -> bool {
    let response = ui.interact(rect, ui.scope_id().with(("widget-mode", mode.slug())), Sense::click());
    let accent = theme::mode_accent(mode);
    // Same visual language as the panel cards: subdued accent fill plus an
    // accent rim for the active mode, never a fully saturated background —
    // the glyph must stay readable in every state.
    let fill = if active {
        accent.gamma_multiply(0.30)
    } else if response.hovered() {
        theme::card_fill_hover()
    } else {
        theme::card_fill()
    };
    ui.painter().rect_filled(rect, 9.0, fill);
    theme::paint_pressed_overlay(
        ui.painter(),
        rect,
        9.0,
        response.is_pointer_button_down_on(),
    );
    let border = if active {
        Stroke::new(1.3, accent.gamma_multiply(1.35))
    } else {
        Stroke::new(1.0, Color32::from_rgba_unmultiplied(255, 255, 255, 16))
    };
    ui.painter()
        .rect_stroke(rect.shrink(0.5), 9.0, border, egui::StrokeKind::Inside);
    let glyph_center = Pos2::new(rect.min.x + 15.0, rect.center().y);
    theme::draw_mode_glyph(ui.painter(), mode, glyph_center, active, 1.15);
    ui.painter().text(
        Pos2::new(rect.min.x + 27.0, rect.center().y),
        Align2::LEFT_CENTER,
        name,
        FontId::proportional(11.5),
        if active { Color32::WHITE } else { theme::text_primary() },
    );
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), name)
    });
    response.clicked()
}

fn render_live_line(
    ui: &mut egui::Ui,
    x: f32,
    y: f32,
    strings: &crate::i18n::Strings,
    live: &WidgetLive,
    display: DisplayItems,
) {
    let mut cursor = x;
    // Battery segment: hidden entirely when the user disabled every battery
    // item — the icon is part of the data presentation here, not a separate
    // affordance (unlike the panel, where the line itself collapses).
    if display.any_battery_item() {
        if let Some(battery) = live.battery.filter(|battery| battery.present) {
            let fill = battery.percent.unwrap_or(0) as f32 / 100.0;
            let color = if battery.on_ac {
                Color32::from_rgb(120, 200, 130)
            } else {
                theme::text_secondary()
            };
            theme::draw_battery(
                ui.painter(),
                Pos2::new(cursor + 10.0, y + 6.0),
                fill,
                battery.charging,
                color,
            );
            // The shell is 20 px wide plus a 2 px terminal nub. Leave a
            // visible gap instead of letting the first percentage glyph sit
            // on the nub — small-component spacing is part of the round-11
            // polish contract too.
            cursor += 24.0;
            let watts = if display.watts {
                crate::sysmon::watts_display(&battery)
            } else {
                None
            };
            let mut parts: Vec<String> = Vec::new();
            if display.battery_percent {
                if let Some(percent) = battery.percent {
                    parts.push(format!("{percent:>3}%"));
                }
            }
            match watts {
                Some((w, crate::sysmon::WattsDirection::Charging)) => {
                    parts.push(format!(
                        "↑ {} W {}",
                        crate::sysmon::watts_value_text(w),
                        strings.panel_watts_charging
                    ));
                }
                Some((w, crate::sysmon::WattsDirection::Discharging)) => {
                    parts.push(format!(
                        "↓ {} W {}",
                        crate::sysmon::watts_value_text(w),
                        strings.panel_watts_consumption
                    ));
                }
                None => {
                    if battery.charging {
                        parts.push(strings.panel_battery_charging.to_owned());
                    }
                }
            }
            let text = parts.join(" ");
            let width = measure_chip(ui, &text);
            ui.painter().text(
                Pos2::new(cursor, y + 6.0),
                Align2::LEFT_CENTER,
                text,
                FontId::proportional(10.0),
                theme::text_secondary(),
            );
            cursor += width + 12.0;
        }
    }
    if display.any_cpu_item() {
        let mut cpu_text = format!("{} ", strings.panel_cpu);
        let mut parts: Vec<String> = Vec::new();
        if display.cpu_load {
            match live.cpu_percent {
                Some(fraction) => parts.push(format!("{:>3.0}%", fraction * 100.0)),
                None => parts.push("—".to_owned()),
            }
        }
        if display.cpu_freq {
            if let Some(mhz) = live.cpu_mhz {
                parts.push(format!("{:>4.1} GHz", mhz as f32 / 1000.0));
            }
        }
        cpu_text.push_str(&parts.join(" "));
        ui.painter().text(
            Pos2::new(cursor, y + 6.0),
            Align2::LEFT_CENTER,
            cpu_text,
            FontId::proportional(10.0),
            theme::text_secondary(),
        );
    }
}

fn toggle_chip(
    ui: &mut egui::Ui,
    pos: Pos2,
    size: Vec2,
    label: &str,
    active: bool,
    accent: Color32,
) -> bool {
    let rect = egui::Rect::from_min_size(pos, size);
    let response = ui.interact(
        rect,
        ui.scope_id().with(("chip", label)),
        Sense::click(),
    );
    let fill = if active {
        accent.gamma_multiply(0.8)
    } else if response.hovered() {
        Color32::from_rgba_unmultiplied(accent.r(), accent.g(), accent.b(), 60)
    } else {
        theme::card_fill()
    };
    ui.painter().rect_filled(rect, 8.0, fill);
    theme::paint_pressed_overlay(
        ui.painter(),
        rect,
        8.0,
        response.is_pointer_button_down_on(),
    );
    if active {
        ui.painter().rect_stroke(
            rect.shrink(0.5),
            8.0,
            Stroke::new(0.9, Color32::from_rgba_unmultiplied(255, 255, 255, 105)),
            egui::StrokeKind::Inside,
        );
    }
    let pip_center = Pos2::new(rect.min.x + 9.0, rect.center().y);
    ui.painter().circle_filled(
        pip_center,
        if active { 2.8 } else { 2.1 },
        if active { Color32::WHITE } else { accent.gamma_multiply(1.15) },
    );
    ui.painter().text(
        Pos2::new(rect.min.x + 16.0, rect.center().y),
        Align2::LEFT_CENTER,
        label,
        FontId::proportional(10.0),
        if active { Color32::WHITE } else { theme::text_primary() },
    );
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), label)
    });
    response.clicked()
}

fn action_chip(ui: &mut egui::Ui, pos: Pos2, size: Vec2, label: &str, hover_text: Option<&str>) -> bool {
    let rect = egui::Rect::from_min_size(pos, size);
    let response = ui.interact(
        rect,
        ui.scope_id().with(("action-chip", label)),
        Sense::click(),
    );
    let response = if let Some(text) = hover_text {
        response.on_hover_text(text)
    } else {
        response
    };
    let fill = if response.hovered() {
        theme::card_fill_hover()
    } else {
        theme::card_fill()
    };
    ui.painter().rect_filled(rect, 8.0, fill);
    theme::paint_pressed_overlay(
        ui.painter(),
        rect,
        8.0,
        response.is_pointer_button_down_on(),
    );
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        label,
        FontId::proportional(10.0),
        theme::text_primary(),
    );
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), label)
    });
    response.clicked()
}

fn close_button(ui: &mut egui::Ui, rect: egui::Rect) -> bool {
    let response = ui.interact(rect, ui.scope_id().with("widget-close"), Sense::click());
    let fill = if response.is_pointer_button_down_on() {
        Color32::from_rgba_unmultiplied(145, 38, 38, 225)
    } else if response.hovered() {
        Color32::from_rgba_unmultiplied(190, 58, 58, 210)
    } else {
        Color32::from_rgba_unmultiplied(255, 255, 255, 22)
    };
    ui.painter().circle_filled(rect.center(), 11.0, fill);
    let c = rect.center();
    let stroke = Stroke::new(1.7, Color32::WHITE);
    ui.painter().line_segment(
        [egui::pos2(c.x - 3.6, c.y - 3.6), egui::pos2(c.x + 3.6, c.y + 3.6)],
        stroke,
    );
    ui.painter().line_segment(
        [egui::pos2(c.x + 3.6, c.y - 3.6), egui::pos2(c.x - 3.6, c.y + 3.6)],
        stroke,
    );
    response.clicked()
}

fn render_about(
    ui: &mut egui::Ui,
    outer_rect: egui::Rect,
    config_path: &str,
    strings: &crate::i18n::Strings,
    actions: &mut Vec<WidgetAction>,
) {
    let mut x = outer_rect.min.x + 18.0;
    let mut y = outer_rect.min.y + 16.0;
    ui.painter().text(
        Pos2::new(x, y),
        Align2::LEFT_TOP,
        format!("MiniBook Toolkit {}", env!("CARGO_PKG_VERSION")),
        FontId::proportional(17.0),
        theme::text_primary(),
    );
    y += 26.0;
    for line in [
        "User-level Eco / Normal / Max power switching.",
        "Windows: powercfg schemes. Linux: power-profiles-daemon.",
    ] {
        ui.painter().text(
            Pos2::new(x, y),
            Align2::LEFT_TOP,
            line,
            FontId::proportional(11.5),
            theme::text_secondary(),
        );
        y += 17.0;
    }
    y += 4.0;
    ui.painter().text(
        Pos2::new(x, y),
        Align2::LEFT_TOP,
        format!("{}: {config_path}", strings.settings_about_config_path),
        FontId::proportional(10.0),
        theme::text_faint(),
    );
    y += 15.0;
    ui.painter().text(
        Pos2::new(x, y),
        Align2::LEFT_TOP,
        strings.settings_about_license,
        FontId::proportional(10.0),
        theme::text_faint(),
    );
    x = outer_rect.min.x + 18.0;
    let button_rect = egui::Rect::from_min_size(
        Pos2::new(x, outer_rect.max.y - 40.0),
        Vec2::new(110.0, 24.0),
    );
    let response = ui.interact(button_rect, ui.scope_id().with("about-close"), Sense::click());
    let fill = if response.hovered() {
        theme::card_fill_hover()
    } else {
        theme::card_fill()
    };
    ui.painter().rect_filled(button_rect, 7.0, fill);
    theme::paint_pressed_overlay(
        ui.painter(),
        button_rect,
        7.0,
        response.is_pointer_button_down_on(),
    );
    ui.painter().text(
        button_rect.center(),
        Align2::CENTER_CENTER,
        strings.settings_about_close,
        FontId::proportional(11.0),
        theme::text_primary(),
    );
    if response.clicked() {
        actions.push(WidgetAction::CloseAbout);
    }
}
