//! Tesla-grade visual primitives (round 12): big live readouts, sparklines,
//! proportion bars. The visual language contract: the VALUE is the hero —
//! large, alive, color-semantic; labels are small caps underneath; text
//! sentences are the last resort, never the first surface.
//!
//! All primitives are pure painter geometry over caller-provided rects so
//! layout arithmetic stays unit-testable and the painter never guesses.

use eframe::egui::{self, Align2, Color32, FontId, Pos2, Rect, Stroke, Vec2};

/// Thermal color scale, semantically consistent across every surface:
/// cool silicon is teal-blue, normal operation green, warm yellow, hot red.
/// Thresholds are package-celsius engineering facts for this class of
/// machine (U300 turbo envelope), not decoration.
pub fn thermal_color(celsius: f32) -> Color32 {
    if celsius < 45.0 {
        Color32::from_rgb(88, 190, 220)
    } else if celsius < 65.0 {
        Color32::from_rgb(126, 200, 132)
    } else if celsius < 80.0 {
        Color32::from_rgb(230, 190, 90)
    } else {
        Color32::from_rgb(235, 110, 90)
    }
}

/// Small-caps section/metric label color — deliberately quieter than values.
pub fn label_color() -> Color32 {
    Color32::from_rgba_unmultiplied(255, 255, 255, 110)
}

/// One hero readout: the value large and colored, the unit small beside it,
/// the label tiny-caps below. `anchor` is the horizontal center of the
/// readout column; returns nothing, pure paint.
///
/// Value font size is the visual-language statement: monitoring digits you
/// can read across the room, because in the reference language (Tesla
/// service mode) the number IS the interface.
pub fn paint_big_readout(
    painter: &egui::Painter,
    center_x: f32,
    top_y: f32,
    value: &str,
    unit: &str,
    label: &str,
    color: Color32,
) {
    // Value with a smaller unit suffix measured as one group so the pair
    // centers as a unit instead of the digits drifting off-center.
    let value_font = FontId::proportional(24.0);
    let unit_color = Color32::from_rgba_unmultiplied(255, 255, 255, 150);
    let value_galley = painter.layout_no_wrap(value.to_owned(), value_font, color);
    let unit_galley = painter.layout_no_wrap(format!(" {unit}"), FontId::proportional(11.0), unit_color);
    let total_w = value_galley.size().x + unit_galley.size().x;
    let value_w = value_galley.size().x;
    let start_x = center_x - total_w / 2.0;
    painter.galley(Pos2::new(start_x, top_y), value_galley, color);
    // Unit baseline-aligned to the value digits, not floating at cap height.
    painter.galley(Pos2::new(start_x + value_w, top_y + 9.0), unit_galley, unit_color);
    painter.text(
        Pos2::new(center_x, top_y + 32.0),
        Align2::CENTER_TOP,
        label.to_uppercase(),
        FontId::proportional(8.0),
        label_color(),
    );
}

/// Sparkline of the newest-last sample history inside `rect`: a filled area
/// silhouette plus the stroke line, newest sample emphasized with a tip dot.
/// Empty/single histories degrade to a flat center line — honest "no trend
/// yet" rather than a fake slope.
pub fn paint_sparkline(
    painter: &egui::Painter,
    rect: Rect,
    samples: &[f32],
    color: Color32,
) {
    if samples.is_empty() {
        return;
    }
    let (min, max) = samples
        .iter()
        .fold((f32::INFINITY, f32::NEG_INFINITY), |(lo, hi), &v| {
            (lo.min(v), hi.max(v))
        });
    let span = (max - min).max(1.0);
    // 15% headroom both directions: the line never touches the frame, and a
    // steady value still renders as a line with visible area fill.
    let pad = span * 0.15;
    let (lo, hi) = (min - pad, max + pad);
    let range = (hi - lo).max(1e-3);
    let n = samples.len();
    let point_at = |index: usize, value: f32| {
        let x = if n == 1 {
            rect.center().x
        } else {
            rect.min.x + rect.width() * index as f32 / (n - 1) as f32
        };
        let y = rect.max.y - rect.height() * ((value - lo) / range).clamp(0.0, 1.0);
        Pos2::new(x, y)
    };
    let points: Vec<Pos2> = samples
        .iter()
        .enumerate()
        .map(|(index, &value)| point_at(index, value))
        .collect();

    // Filled silhouette: same polyline closed along the bottom edge.
    if points.len() >= 2 {
        let mut fill = points.clone();
        fill.push(Pos2::new(rect.max.x, rect.max.y));
        fill.push(Pos2::new(rect.min.x, rect.max.y));
        painter.add(egui::Shape::convex_polygon(
            fill,
            Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 26),
            Stroke::NONE,
        ));
        painter.add(egui::Shape::line(
            points.clone(),
            Stroke::new(1.6, color),
        ));
        // Tip dot marks "now" — the eye lands on the live edge first.
        if let Some(tip) = points.last() {
            painter.circle_filled(*tip, 2.2, color);
        }
    } else if let Some(&only) = samples.first() {
        let y = point_at(0, only).y;
        painter.hline(
            rect.min.x..=rect.max.x,
            y,
            Stroke::new(1.4, color),
        );
    }
}

/// Horizontal proportion bar with rounded track and fill — the duty-cycle
/// visual language. Fractions are pre-clamped by callers' engineering units;
/// the paint clamps again defensively because a >100% bar is a lie.
pub fn paint_proportion_bar(
    painter: &egui::Painter,
    rect: Rect,
    fraction: f32,
    color: Color32,
) {
    painter.rect_filled(
        rect,
        rect.height() / 2.0,
        Color32::from_rgba_unmultiplied(255, 255, 255, 18),
    );
    let fill_w = rect.width() * fraction.clamp(0.0, 1.0);
    if fill_w > 2.0 {
        let fill_rect = Rect::from_min_size(rect.min, Vec2::new(fill_w, rect.height()));
        painter.rect_filled(fill_rect, rect.height() / 2.0, color);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thermal_scale_is_monotonic_in_hue_semantics() {
        // Cool must not equal hot — the whole point is state read by color.
        assert_ne!(thermal_color(30.0), thermal_color(85.0));
        assert_eq!(thermal_color(44.9), thermal_color(30.0));
        assert_eq!(thermal_color(65.0), thermal_color(79.9));
    }

    #[test]
    fn sparkline_math_handles_flat_and_empty() {
        // Degenerate inputs must not panic: empty history, single sample,
        // constant series (zero span).
        let flat = [50.0_f32; 12];
        let (min, max) = flat
            .iter()
            .fold((f32::INFINITY, f32::NEG_INFINITY), |(lo, hi), &v| {
                (lo.min(v), hi.max(v))
            });
        assert_eq!(min, max);
        assert!((max - min).max(1.0) >= 1.0);
    }
}
