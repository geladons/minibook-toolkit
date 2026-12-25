//! Shared visual language for panel, widget and settings: colors, card and
//! switch painting, mode glyphs, battery/CPU mini-visualizations.
//!
//! The design target is a Windows 11 dark consumer surface: deep desaturated
//! blue-gray cards on a semi-transparent dark plate, 8 px rounding, thin
//! light borders, accent colors per mode. All geometry is in egui points and
//! scales with DPI automatically.

use crate::mode::Mode;
use eframe::egui::{self, Align2, Color32, FontId, Pos2, Stroke, Vec2};

/// Accent colors per mode, consistent everywhere (tray icon, cards, glyphs).
pub fn mode_accent(mode: Mode) -> Color32 {
    let (r, g, b) = mode.rgb();
    Color32::from_rgb(r, g, b)
}

/// The plate background: near-black blue-tinted, alpha driven by the user's
/// opacity setting (clamped to a sane minimum so the UI can never become
/// invisible by accident).
pub fn plate_color(opacity: f32) -> Color32 {
    let alpha = (opacity.clamp(0.3, 1.0) * 255.0).round() as u8;
    Color32::from_rgba_unmultiplied(22, 26, 34, alpha)
}

pub fn plate_border() -> Color32 {
    Color32::from_rgba_unmultiplied(255, 255, 255, 26)
}

pub fn card_fill() -> Color32 {
    Color32::from_rgba_unmultiplied(255, 255, 255, 10)
}

pub fn card_fill_hover() -> Color32 {
    Color32::from_rgba_unmultiplied(255, 255, 255, 20)
}

/// Uniform pressed-state darkening for custom-painted rectangular controls.
/// egui's built-in buttons already implement hover/pressed feedback; the
/// product's custom cards/chips/switches must expose the same cause-and-effect
/// or clicks feel dead. Hover lifts lighter, press darkens — the same ordering
/// used by Windows 11 controls.
pub fn paint_pressed_overlay(
    painter: &egui::Painter,
    rect: egui::Rect,
    rounding: f32,
    pressed: bool,
) {
    if pressed {
        painter.rect_filled(
            rect,
            rounding,
            Color32::from_rgba_unmultiplied(0, 0, 0, 34),
        );
    }
}

pub fn text_primary() -> Color32 {
    Color32::from_gray(235)
}

pub fn text_secondary() -> Color32 {
    Color32::from_gray(160)
}

pub fn text_faint() -> Color32 {
    Color32::from_gray(120)
}

/// Product-wide interaction accent for controls that are not mode-specific.
/// Mode cards keep their semantic green/blue/orange accents; settings rails,
/// switches, primary buttons and focus/hover lifts all share this one blue so
/// the interface reads as one product instead of a collection of widgets.
pub fn ui_accent() -> Color32 {
    Color32::from_rgb(88, 160, 230)
}

/// Paint the translucent rounded plate covering `rect` with a 1 px rim.
pub fn paint_plate(painter: &egui::Painter, rect: egui::Rect, rounding: f32, opacity: f32) {
    painter.rect_filled(rect, rounding, plate_color(opacity));
    painter.rect_stroke(
        rect.shrink(0.5),
        rounding,
        Stroke::new(1.0, plate_border()),
        egui::StrokeKind::Inside,
    );
}

/// A mode-selection card: glyph, mode name, one-line description; the active
/// mode is accent-filled with a light rim, hovered inactive cards lift
/// slightly. Returns the response for click handling. Accessibility: the
/// caller must attach widget info because this is custom-painted.
pub fn paint_mode_card(
    ui: &mut egui::Ui,
    rect: egui::Rect,
    mode: Mode,
    active: bool,
    switching: bool,
    name: &str,
    desc: &str,
    font: impl Fn(f32) -> FontId,
) -> egui::Response {
    let response = ui.interact(rect, ui.scope_id().with(("mode-card", mode.slug())), egui::Sense::click());
    let accent = mode_accent(mode);
    let fill = if active {
        accent.gamma_multiply(0.30)
    } else if response.hovered() {
        card_fill_hover()
    } else {
        card_fill()
    };
    ui.painter().rect_filled(rect, 8.0, fill);
    paint_pressed_overlay(
        ui.painter(),
        rect,
        8.0,
        response.is_pointer_button_down_on(),
    );
    let border = if active {
        Stroke::new(1.4, accent.gamma_multiply(1.35))
    } else {
        Stroke::new(1.0, Color32::from_rgba_unmultiplied(255, 255, 255, 18))
    };
    ui.painter()
        .rect_stroke(rect.shrink(0.5), 8.0, border, egui::StrokeKind::Inside);

    let glyph_center = Pos2::new(rect.min.x + 22.0, rect.center().y);
    draw_mode_glyph(ui.painter(), mode, glyph_center, active, 1.4);
    if active {
        // Small accent pip confirming selection at a glance even for
        // color-blind users: shape + color redundancy.
        ui.painter().circle_filled(
            Pos2::new(rect.max.x - 14.0, rect.min.y + 13.0),
            3.4,
            accent.gamma_multiply(1.5),
        );
    }

    let name_color = if active {
        text_primary()
    } else {
        text_primary().gamma_multiply(0.92)
    };
    let name_pos = Pos2::new(rect.min.x + 40.0, rect.center().y - 9.0);
    ui.painter().text(
        name_pos,
        Align2::LEFT_CENTER,
        name,
        font(14.0),
        name_color,
    );
    let desc_pos = Pos2::new(rect.min.x + 40.0, rect.center().y + 8.5);
    ui.painter().text(
        desc_pos,
        Align2::LEFT_CENTER,
        if switching { "…" } else { desc },
        FontId::proportional(10.5),
        text_secondary(),
    );
    response
}

/// Mode glyphs redrawn for round 6: filled silhouettes instead of thin
/// strokes so they read at small sizes. `scale` multiplies the nominal
/// 16 px design size.
pub fn draw_mode_glyph(painter: &egui::Painter, mode: Mode, c: Pos2, active: bool, scale: f32) {
    let accent = mode_accent(mode);
    let color = if active {
        accent.gamma_multiply(1.55)
    } else {
        accent.gamma_multiply(1.2)
    };
    let s = scale;
    match mode {
        Mode::Eco => {
            // Leaf: symmetric lens shape along the rising diagonal, built as
            // two mirrored arcs of a convex polygon, plus a darker vein.
            let mut front = Vec::new();
            let mut back = Vec::new();
            let steps = 10;
            let diagonal = std::f32::consts::FRAC_1_SQRT_2;
            for i in 0..=steps {
                let t = i as f32 / steps as f32;
                let width = (t * std::f32::consts::PI).sin() * 5.6 * s;
                let along = (t - 0.5) * 13.0 * s;
                // Diagonal basis: u along the leaf, v perpendicular.
                front.push(Pos2::new(
                    c.x + along * diagonal - width * diagonal,
                    c.y - along * diagonal - width * diagonal,
                ));
                back.push(Pos2::new(
                    c.x + along * diagonal + width * diagonal,
                    c.y - along * diagonal + width * diagonal,
                ));
            }
            back.reverse();
            front.extend(back);
            painter.add(egui::Shape::convex_polygon(front, color, Stroke::NONE));
            // Vein
            painter.line_segment(
                [
                    Pos2::new(c.x - 4.2 * s, c.y + 4.2 * s),
                    Pos2::new(c.x + 4.4 * s, c.y - 4.4 * s),
                ],
                Stroke::new(1.1 * s, Color32::from_rgba_unmultiplied(10, 30, 16, 170)),
            );
        }
        Mode::Normal => {
            // Balance: three horizontal bars of varying length — instantly
            // readable as "the middle setting", echoing equalizer/slider UIs.
            let widths = [9.0_f32, 12.5_f32, 7.0_f32];
            for (row, width) in widths.iter().enumerate() {
                let y = c.y + (row as f32 - 1.0) * 4.6 * s;
                let half = width * 0.5 * s;
                painter.line_segment(
                    [Pos2::new(c.x - half, y), Pos2::new(c.x + half, y)],
                    Stroke::new(2.4 * s, color),
                );
                // Knob dot riding each bar at a balanced central position.
                let knob_x = c.x + (row as f32 - 1.0) * 2.2 * s;
                painter.circle_filled(Pos2::new(knob_x, y), 1.9 * s, color.gamma_multiply(1.3));
            }
        }
        Mode::Max => {
            // Lightning bolt: classic filled zigzag.
            let pts = vec![
                Pos2::new(c.x + 1.6 * s, c.y - 8.0 * s),
                Pos2::new(c.x - 4.6 * s, c.y + 1.2 * s),
                Pos2::new(c.x - 0.6 * s, c.y + 1.2 * s),
                Pos2::new(c.x - 1.6 * s, c.y + 8.0 * s),
                Pos2::new(c.x + 4.6 * s, c.y - 1.2 * s),
                Pos2::new(c.x + 0.6 * s, c.y - 1.2 * s),
            ];
            painter.add(egui::Shape::convex_polygon(pts, color, Stroke::NONE));
        }
    }
}

/// Paint a toggle switch with the knob position reflecting `on`. Returns the
/// response. 34x20 logical design size.
pub fn paint_switch(
    ui: &mut egui::Ui,
    rect: egui::Rect,
    on: bool,
    accent: Color32,
) -> egui::Response {
    // Position-derived salt keeps every switch in a layout unique without a
    // caller-supplied id; bit conversion because f32 itself is not Hash.
    let salt = (rect.min.x.to_bits(), rect.min.y.to_bits());
    let response = ui.interact(rect, ui.scope_id().with(salt), egui::Sense::click());
    // Knob travel animates through egui's animation memory: smooth 90 ms flip.
    let t = ui.ctx().animate_bool_with_time_and_easing(
        response.id.with("switch-t"),
        on,
        0.09,
        egui::emath::easing::cubic_out,
    );
    let track_fill = if response.hovered() && !on {
        Color32::from_rgba_unmultiplied(255, 255, 255, 34)
    } else if on {
        accent
    } else {
        Color32::from_rgba_unmultiplied(255, 255, 255, 24)
    };
    ui.painter().rect_filled(rect, rect.height() / 2.0, track_fill);
    paint_pressed_overlay(
        ui.painter(),
        rect,
        rect.height() / 2.0,
        response.is_pointer_button_down_on(),
    );
    let knob_r = rect.height() / 2.0 - 2.6;
    let x0 = rect.min.x + rect.height() / 2.0;
    let x1 = rect.max.x - rect.height() / 2.0;
    let knob_x = x0 + (x1 - x0) * t;
    ui.painter().circle_filled(
        Pos2::new(knob_x, rect.center().y),
        knob_r,
        Color32::WHITE.gamma_multiply(if on { 1.0 } else { 0.85 }),
    );
    response
}

/// A compact ghost button with hover lift, used for panel bottom-row actions.
pub fn ghost_button(
    ui: &mut egui::Ui,
    label: &str,
    icon: Option<&dyn Fn(&egui::Painter, Pos2, Color32)>,
    min_width: f32,
) -> egui::Response {
    let galley = ui.painter().layout_no_wrap(
        label.to_owned(),
        FontId::proportional(11.5),
        text_primary(),
    );
    let icon_w = if icon.is_some() { 18.0 } else { 0.0 };
    let width = (galley.size().x + 20.0 + icon_w).max(min_width);
    let size = Vec2::new(width, 26.0);
    let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click());
    let fill = if response.hovered() {
        card_fill_hover()
    } else {
        card_fill()
    };
    ui.painter().rect_filled(rect, 7.0, fill);
    paint_pressed_overlay(
        ui.painter(),
        rect,
        7.0,
        response.is_pointer_button_down_on(),
    );
    ui.painter().rect_stroke(
        rect.shrink(0.5),
        7.0,
        Stroke::new(1.0, Color32::from_rgba_unmultiplied(255, 255, 255, 16)),
        egui::StrokeKind::Inside,
    );
    let mut x = rect.min.x + 10.0;
    if let Some(icon) = icon {
        icon(ui.painter(), Pos2::new(x + 7.0, rect.center().y), text_secondary());
        x += icon_w;
    }
    ui.painter().text(
        Pos2::new(x + galley.size().x / 2.0, rect.center().y),
        Align2::CENTER_CENTER,
        label,
        FontId::proportional(11.5),
        text_primary(),
    );
    response
}

/// Battery glyph: outline shell + fill proportional to charge + lightning
/// overlay while charging. `fill` 0.0-1.0.
pub fn draw_battery(
    painter: &egui::Painter,
    center: Pos2,
    fill: f32,
    charging: bool,
    color: Color32,
) {
    let w = 20.0;
    let h = 10.0;
    let shell = egui::Rect::from_center_size(center, Vec2::new(w, h));
    painter.rect_stroke(shell, 2.5, Stroke::new(1.3, color), egui::StrokeKind::Inside);
    // Cap nub on the right.
    painter.rect_filled(
        egui::Rect::from_min_size(
            Pos2::new(shell.max.x + 0.5, center.y - 2.0),
            Vec2::new(2.0, 4.0),
        ),
        1.0,
        color,
    );
    let inner_w = (w - 4.4) * fill.clamp(0.0, 1.0);
    if inner_w > 0.5 {
        painter.rect_filled(
            egui::Rect::from_min_size(
                Pos2::new(shell.min.x + 2.2, shell.min.y + 2.2),
                Vec2::new(inner_w, h - 4.4),
            ),
            1.2,
            color.gamma_multiply(if fill < 0.25 { 1.0 } else { 0.82 }),
        );
    }
    if charging {
        let c = center;
        let pts = vec![
            Pos2::new(c.x + 1.0, c.y - 3.6),
            Pos2::new(c.x - 2.2, c.y + 0.6),
            Pos2::new(c.x - 0.2, c.y + 0.6),
            Pos2::new(c.x - 1.0, c.y + 3.6),
            Pos2::new(c.x + 2.2, c.y - 0.6),
            Pos2::new(c.x + 0.2, c.y - 0.6),
        ];
        painter.add(egui::Shape::convex_polygon(pts, Color32::WHITE, Stroke::NONE));
    }
}

/// Gear glyph for the settings button: eight spokes around a ring.
pub fn draw_gear(painter: &egui::Painter, c: Pos2, color: Color32) {
    painter.circle_stroke(c, 4.6, Stroke::new(1.6, color));
    painter.circle_filled(c, 1.5, color);
    for i in 0..8 {
        let angle = i as f32 / 8.0 * std::f32::consts::TAU;
        let dir = Vec2::new(angle.cos(), angle.sin());
        painter.line_segment(
            [
                c + dir * 5.6,
                c + dir * 7.6,
            ],
            Stroke::new(1.7, color),
        );
    }
}

/// Monitor glyph with a power-off slash for the display-off button.
pub fn draw_monitor_off(painter: &egui::Painter, c: Pos2, color: Color32) {
    let rect = egui::Rect::from_center_size(c - Vec2::new(0.0, 1.0), Vec2::new(13.0, 8.6));
    painter.rect_stroke(rect, 1.5, Stroke::new(1.3, color), egui::StrokeKind::Inside);
    painter.line_segment(
        [Pos2::new(c.x - 3.0, c.y + 5.6), Pos2::new(c.x + 3.0, c.y + 5.6)],
        Stroke::new(1.4, color),
    );
    painter.line_segment(
        [Pos2::new(c.x, c.y + 3.6), Pos2::new(c.x, c.y + 5.6)],
        Stroke::new(1.4, color),
    );
}

/// Widget/layout glyph for the widget toggle button.
pub fn draw_widget_icon(painter: &egui::Painter, c: Pos2, color: Color32) {
    let rect = egui::Rect::from_center_size(c, Vec2::new(11.0, 9.0));
    painter.rect_stroke(rect, 2.0, Stroke::new(1.3, color), egui::StrokeKind::Inside);
    painter.line_segment(
        [Pos2::new(rect.min.x + 3.2, rect.min.y + 3.0), Pos2::new(rect.max.x - 3.2, rect.min.y + 3.0)],
        Stroke::new(1.3, color),
    );
    painter.circle_filled(Pos2::new(rect.min.x + 3.4, rect.max.y - 2.8), 1.1, color);
}

/// Wi-Fi glyph: three concentric arcs plus the base dot, the universal
/// radio-on-air symbol. Drawn upright at rest; the row dims it when off.
pub fn draw_wifi(painter: &egui::Painter, c: Pos2, color: Color32) {
    for (radius, width) in [(8.6_f32, 1.5_f32), (5.9, 1.5), (3.2, 1.4)] {
        // Upper arc only — the canonical Wi-Fi sector shape.
        painter.add(egui::Shape::line(
            (0..=20)
                .map(|step| {
                    let angle = std::f32::consts::PI * (1.15 + 0.7 * step as f32 / 20.0);
                    Pos2::new(c.x + angle.cos() * radius, c.y + angle.sin() * radius + 2.6)
                })
                .collect(),
            Stroke::new(width, color),
        ));
    }
    painter.circle_filled(Pos2::new(c.x, c.y + 2.6), 1.6, color);
}

/// Bluetooth glyph: the rune monogram (two overlaid bind-runes), drawn as
/// the canonical hourglass-and-spine line art.
pub fn draw_bluetooth(painter: &egui::Painter, c: Pos2, color: Color32) {
    let stroke = Stroke::new(1.4, color);
    // Spine.
    painter.line_segment(
        [Pos2::new(c.x - 1.0, c.y - 6.5), Pos2::new(c.x - 1.0, c.y + 6.5)],
        stroke,
    );
    // Upper hourglass triangle.
    painter.line_segment(
        [Pos2::new(c.x - 1.0, c.y - 6.5), Pos2::new(c.x + 3.4, c.y - 3.4)],
        stroke,
    );
    painter.line_segment(
        [Pos2::new(c.x + 3.4, c.y - 3.4), Pos2::new(c.x - 4.6, c.y + 2.6)],
        stroke,
    );
    // Lower hourglass triangle.
    painter.line_segment(
        [Pos2::new(c.x - 1.0, c.y + 6.5), Pos2::new(c.x + 3.4, c.y + 3.4)],
        stroke,
    );
    painter.line_segment(
        [Pos2::new(c.x + 3.4, c.y + 3.4), Pos2::new(c.x - 4.6, c.y - 2.6)],
        stroke,
    );
}

/// Brightness glyph: sun disc with eight rays.
pub fn draw_brightness(painter: &egui::Painter, c: Pos2, color: Color32) {
    painter.circle_stroke(c, 3.4, Stroke::new(1.4, color));
    for i in 0..8 {
        let angle = i as f32 / 8.0 * std::f32::consts::TAU;
        let dir = Vec2::new(angle.cos(), angle.sin());
        painter.line_segment([c + dir * 5.0, c + dir * 6.9], Stroke::new(1.4, color));
    }
}

/// Speaker glyph; `muted` swaps the sound waves for a slash — the honest
/// state echo, since the icon doubles as the mute toggle.
pub fn draw_volume(painter: &egui::Painter, c: Pos2, color: Color32, muted: bool) {
    // Speaker body: small rect plus the cone trapezoid.
    let body = egui::Rect::from_center_size(
        Pos2::new(c.x - 4.6, c.y),
        Vec2::new(2.8, 5.2),
    );
    painter.rect_filled(body, 0.6, color);
    painter.add(egui::Shape::convex_polygon(
        vec![
            Pos2::new(c.x - 3.2, c.y - 2.4),
            Pos2::new(c.x + 0.6, c.y - 5.2),
            Pos2::new(c.x + 0.6, c.y + 5.2),
            Pos2::new(c.x - 3.2, c.y + 2.4),
        ],
        color,
        Stroke::NONE,
    ));
    if muted {
        painter.line_segment(
            [Pos2::new(c.x + 2.2, c.y - 3.4), Pos2::new(c.x + 6.6, c.y + 3.4)],
            Stroke::new(1.5, color),
        );
        painter.line_segment(
            [Pos2::new(c.x + 6.6, c.y - 3.4), Pos2::new(c.x + 2.2, c.y + 3.4)],
            Stroke::new(1.5, color),
        );
    } else {
        for radius in [3.0_f32, 5.2_f32] {
            painter.add(egui::Shape::line(
                (0..=10)
                    .map(|step| {
                        let angle = -0.9 + 1.8 * step as f32 / 10.0;
                        Pos2::new(
                            c.x + 1.2 + angle.cos() * radius,
                            c.y + angle.sin() * radius,
                        )
                    })
                    .collect(),
                Stroke::new(1.3, color),
            ));
        }
    }
}
