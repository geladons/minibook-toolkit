use crate::mode::Mode;
use eframe::egui::{self, Align2, Color32, FontId, Pos2, Sense, Stroke};
use std::time::Instant;

pub const WIDGET_SIZE: [f32; 2] = [338.0, 74.0];
pub const ABOUT_SIZE: [f32; 2] = [380.0, 190.0];

#[derive(Debug, Clone)]
pub struct WidgetState {
    pub visible: bool,
    pub about_open: bool,
    pub last_outer_pos: Option<Pos2>,
    pub pending_position_save: Option<(Pos2, Instant)>,
}

impl WidgetState {
    pub fn new(visible: bool) -> Self {
        Self {
            visible,
            about_open: false,
            last_outer_pos: None,
            pending_position_save: None,
        }
    }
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
}

pub fn show_widget(
    ui: &mut egui::Ui,
    current_mode: Mode,
    agent_mode: bool,
    keep_screen_on: bool,
    status_text: Option<&str>,
    about_open: bool,
    config_path: &str,
) -> Vec<WidgetAction> {
    let mut actions = Vec::new();
    let outer_rect = ui.max_rect();

    // The transparent native window contains this single rounded translucent plate.
    ui.painter().rect_filled(
        outer_rect,
        14.0,
        Color32::from_rgba_unmultiplied(17, 22, 29, 238),
    );
    ui.painter().rect_stroke(
        outer_rect.shrink(0.5),
        14.0,
        Stroke::new(1.0, Color32::from_rgba_unmultiplied(255, 255, 255, 24)),
        egui::StrokeKind::Inside,
    );

    // Use only the slim lower edge as the background drag/double-click handle.
    // A full-window background interaction can capture clicks before the mode
    // buttons in egui's hit ordering; keeping the interactive areas disjoint is
    // deterministic across egui versions.
    let drag_rect = egui::Rect::from_min_max(
        egui::pos2(outer_rect.min.x + 8.0, outer_rect.max.y - 7.0),
        egui::pos2(outer_rect.max.x - 8.0, outer_rect.max.y - 1.0),
    );
    let drag_response = ui.interact(
        drag_rect,
        ui.scope_id().with("widget-background-drag"),
        Sense::click_and_drag(),
    );
    if drag_response.drag_started() {
        actions.push(WidgetAction::StartDrag);
    }
    if drag_response.double_clicked() {
        actions.push(WidgetAction::Hide);
    }

    ui.add_space(7.0);
    ui.horizontal(|ui| {
        ui.add_space(9.0);
        for mode in Mode::ALL {
            if mode_button(ui, mode, mode == current_mode) {
                actions.push(WidgetAction::SetMode(mode));
            }
            ui.add_space(5.0);
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.add_space(8.0);
            if close_button(ui) {
                actions.push(WidgetAction::Hide);
            }
        });
    });

    // Compact second row: the two independent power toggles plus the immediate
    // display power-off. These are deliberately small chips rather than full
    // buttons — they are set-and-forget states, not the primary mode control.
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        ui.add_space(9.0);
        if toggle_chip(ui, "Agent", agent_mode, (168, 122, 214)) {
            actions.push(WidgetAction::ToggleAgentMode);
        }
        ui.add_space(5.0);
        if toggle_chip(ui, "Screen", keep_screen_on, (218, 182, 84)) {
            actions.push(WidgetAction::ToggleKeepScreenOn);
        }
        ui.add_space(5.0);
        if action_chip(ui, "Display off") {
            actions.push(WidgetAction::DisplayOffNow);
        }
    });

    if let Some(status) = status_text {
        ui.add_space(1.0);
        ui.horizontal(|ui| {
            ui.add_space(12.0);
            ui.label(
                egui::RichText::new(status)
                    .size(10.5)
                    .color(Color32::from_gray(165)),
            );
        });
    }

    if about_open {
        ui.separator();
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.add_space(14.0);
            ui.vertical(|ui| {
                ui.label(
                    egui::RichText::new("power-mode 0.1.0")
                        .strong()
                        .size(17.0)
                        .color(Color32::WHITE),
                );
                ui.label("User-level Eco / Normal / Max power switching.");
                ui.label("Windows: powercfg schemes. Linux: power-profiles-daemon.");
                ui.add_space(3.0);
                ui.label(
                    egui::RichText::new(format!("Config: {config_path}"))
                        .size(10.5)
                        .color(Color32::from_gray(170)),
                );
                ui.label(
                    egui::RichText::new(
                        "MIT-licensed clean-room implementation; icons generated procedurally.",
                    )
                    .size(10.5)
                    .color(Color32::from_gray(170)),
                );
                ui.add_space(5.0);
                if ui.button("Close about").clicked() {
                    actions.push(WidgetAction::CloseAbout);
                }
            });
        });
    }

    actions
}

fn toggle_chip(ui: &mut egui::Ui, label: &str, active: bool, accent_rgb: (u8, u8, u8)) -> bool {
    let text_width = label.len() as f32 * 5.6;
    let size = egui::vec2(text_width + 24.0, 17.0);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    let (r, g, b) = accent_rgb;
    let fill = if active {
        Color32::from_rgb(r, g, b).gamma_multiply(0.82)
    } else if response.hovered() {
        Color32::from_rgba_unmultiplied(r, g, b, 64)
    } else {
        Color32::from_rgba_unmultiplied(255, 255, 255, 13)
    };
    ui.painter().rect_filled(rect, 7.5, fill);
    if active {
        ui.painter().rect_stroke(
            rect.shrink(0.5),
            7.5,
            Stroke::new(0.9, Color32::from_rgba_unmultiplied(255, 255, 255, 110)),
            egui::StrokeKind::Inside,
        );
    }
    // Small state pip on the left: accent dot when the toggle is on.
    let pip_center = egui::pos2(rect.min.x + 8.5, rect.center().y);
    let pip_color = if active {
        Color32::WHITE
    } else {
        Color32::from_rgb(r, g, b).gamma_multiply(1.1)
    };
    ui.painter()
        .circle_filled(pip_center, if active { 3.0 } else { 2.2 }, pip_color);
    ui.painter().text(
        egui::pos2(rect.min.x + 15.0, rect.center().y),
        Align2::LEFT_CENTER,
        label,
        FontId::proportional(10.0),
        if active {
            Color32::WHITE
        } else {
            Color32::from_gray(190)
        },
    );
    response.clicked()
}

fn action_chip(ui: &mut egui::Ui, label: &str) -> bool {
    let text_width = label.len() as f32 * 5.6;
    let size = egui::vec2(text_width + 16.0, 17.0);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    let fill = if response.hovered() {
        Color32::from_rgba_unmultiplied(150, 170, 220, 72)
    } else {
        Color32::from_rgba_unmultiplied(255, 255, 255, 13)
    };
    ui.painter().rect_filled(rect, 7.5, fill);
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        label,
        FontId::proportional(10.0),
        Color32::from_gray(200),
    );
    response.clicked()
}

fn close_button(ui: &mut egui::Ui) -> bool {
    let size = egui::vec2(25.0, 25.0);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    let fill = if response.hovered() {
        Color32::from_rgba_unmultiplied(190, 58, 58, 210)
    } else {
        Color32::from_rgba_unmultiplied(255, 255, 255, 22)
    };
    ui.painter().circle_filled(rect.center(), 11.5, fill);
    let c = rect.center();
    let stroke = Stroke::new(1.8, Color32::WHITE);
    ui.painter().line_segment(
        [
            egui::pos2(c.x - 4.0, c.y - 4.0),
            egui::pos2(c.x + 4.0, c.y + 4.0),
        ],
        stroke,
    );
    ui.painter().line_segment(
        [
            egui::pos2(c.x + 4.0, c.y - 4.0),
            egui::pos2(c.x - 4.0, c.y + 4.0),
        ],
        stroke,
    );
    response.clicked()
}

fn mode_button(ui: &mut egui::Ui, mode: Mode, active: bool) -> bool {
    let size = egui::vec2(94.0, 30.0);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    let (r, g, b) = mode.rgb();
    let accent = Color32::from_rgb(r, g, b);
    let fill = if active {
        accent.gamma_multiply(0.88)
    } else if response.hovered() {
        Color32::from_rgba_unmultiplied(r, g, b, 86)
    } else {
        Color32::from_rgba_unmultiplied(255, 255, 255, 18)
    };
    ui.painter().rect_filled(rect, 9.0, fill);
    if active {
        ui.painter().rect_stroke(
            rect.shrink(0.5),
            9.0,
            Stroke::new(1.2, Color32::from_rgba_unmultiplied(255, 255, 255, 125)),
            egui::StrokeKind::Inside,
        );
    }

    let icon_center = egui::pos2(rect.min.x + 15.0, rect.center().y);
    draw_mode_glyph(ui.painter(), mode, icon_center, active);
    ui.painter().text(
        egui::pos2(rect.min.x + 28.0, rect.center().y),
        Align2::LEFT_CENTER,
        mode.label(),
        FontId::proportional(12.5),
        Color32::WHITE,
    );
    response.clicked()
}

fn draw_mode_glyph(painter: &egui::Painter, mode: Mode, c: Pos2, active: bool) {
    let color = if active {
        Color32::WHITE
    } else {
        let (r, g, b) = mode.rgb();
        Color32::from_rgb(r, g, b).gamma_multiply(1.25)
    };
    match mode {
        Mode::Eco => {
            painter.circle_stroke(c, 6.0, Stroke::new(1.7, color));
            painter.line_segment(
                [
                    egui::pos2(c.x - 3.0, c.y + 4.0),
                    egui::pos2(c.x + 4.0, c.y - 4.0),
                ],
                Stroke::new(1.7, color),
            );
        }
        Mode::Normal => {
            for (y, half) in [(-4.0, 5.0), (0.0, 7.0), (4.0, 4.0)] {
                painter.line_segment(
                    [
                        egui::pos2(c.x - half, c.y + y),
                        egui::pos2(c.x + half, c.y + y),
                    ],
                    Stroke::new(1.8, color),
                );
            }
        }
        Mode::Max => {
            let pts = [
                egui::pos2(c.x + 2.0, c.y - 8.0),
                egui::pos2(c.x - 4.0, c.y + 1.0),
                egui::pos2(c.x, c.y + 1.0),
                egui::pos2(c.x - 2.0, c.y + 8.0),
                egui::pos2(c.x + 5.0, c.y - 1.0),
                egui::pos2(c.x + 1.0, c.y - 1.0),
            ];
            for pair in pts.windows(2) {
                painter.line_segment([pair[0], pair[1]], Stroke::new(1.8, color));
            }
            painter.line_segment([pts[5], pts[0]], Stroke::new(1.8, color));
        }
    }
}
