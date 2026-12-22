use crate::mode::Mode;

/// Render a small RGBA icon procedurally. There are no third-party image assets:
/// the same vector geometry feeds the tray, the window icon and the generated PNGs.
pub fn render_mode_icon(mode: Mode, size: u32) -> Vec<u8> {
    const SS: u32 = 4;
    let mut out = vec![0u8; (size * size * 4) as usize];
    let scale = 32.0 / size as f32;

    for y in 0..size {
        for x in 0..size {
            let mut coverage = 0u32;
            let mut sum_r = 0u32;
            let mut sum_g = 0u32;
            let mut sum_b = 0u32;
            for sy in 0..SS {
                for sx in 0..SS {
                    let u = (x as f32 + (sx as f32 + 0.5) / SS as f32) * scale;
                    let v = (y as f32 + (sy as f32 + 0.5) / SS as f32) * scale;
                    if let Some((r, g, b)) = sample_icon(mode, u, v) {
                        coverage += 1;
                        sum_r += r as u32;
                        sum_g += g as u32;
                        sum_b += b as u32;
                    }
                }
            }

            let offset = ((y * size + x) * 4) as usize;
            if coverage != 0 {
                let samples = SS * SS;
                out[offset] = (sum_r / coverage) as u8;
                out[offset + 1] = (sum_g / coverage) as u8;
                out[offset + 2] = (sum_b / coverage) as u8;
                out[offset + 3] = (255 * coverage / samples) as u8;
            }
        }
    }
    out
}

fn sample_icon(mode: Mode, x: f32, y: f32) -> Option<(u8, u8, u8)> {
    let dx = x - 16.0;
    let dy = y - 16.0;
    let radius = (dx * dx + dy * dy).sqrt();
    if radius > 15.2 {
        return None;
    }

    let (base_r, base_g, base_b) = mode.rgb();
    let vertical_shade = ((y - 4.0) / 28.0).clamp(0.0, 1.0);
    let mut shade = 1.12 - vertical_shade * 0.24;
    if radius > 14.0 {
        shade *= 0.72;
    }
    let background = (
        (base_r as f32 * shade).min(255.0) as u8,
        (base_g as f32 * shade).min(255.0) as u8,
        (base_b as f32 * shade).min(255.0) as u8,
    );

    let white = (250, 252, 250);
    let symbol = match mode {
        Mode::Eco => {
            // Rotated ellipse as a stylized leaf, plus a short stem.
            let angle = -45f32.to_radians();
            let lx = x - 16.2;
            let ly = y - 14.4;
            let xr = lx * angle.cos() - ly * angle.sin();
            let yr = lx * angle.sin() + ly * angle.cos();
            let leaf = (xr / 5.0).powi(2) + (yr / 8.2).powi(2) <= 1.0;
            let stem = distance_to_segment(x, y, 12.0, 21.5, 17.0, 16.0) <= 1.15;
            leaf || stem
        }
        Mode::Normal => {
            // Three balanced horizontal strokes with slightly different offsets.
            distance_to_segment(x, y, 10.0, 10.7, 22.0, 10.7) <= 1.45
                || distance_to_segment(x, y, 8.0, 16.0, 24.0, 16.0) <= 1.45
                || distance_to_segment(x, y, 11.0, 21.3, 21.0, 21.3) <= 1.45
        }
        Mode::Max => {
            const BOLT: [(f32, f32); 6] = [
                (18.4, 5.5),
                (9.8, 17.8),
                (14.8, 17.8),
                (12.4, 26.5),
                (22.0, 13.5),
                (16.7, 13.5),
            ];
            point_in_polygon(x, y, &BOLT)
        }
    };

    if symbol {
        Some(white)
    } else {
        Some(background)
    }
}

/// Neutral "custom/foreign scheme" tray icon (validation defect D1): when the
/// active scheme is none of ours the tray must not wear a mode's colors.
/// Same supersampled procedural pipeline; a desaturated slate disc with a
/// question-mark-free neutral glyph — three small dots, the universal
/// "state not in the product vocabulary" signifier, chosen over a question
/// mark because nothing is wrong: the user simply runs their own scheme.
pub fn render_custom_icon(size: u32) -> Vec<u8> {
    const SS: u32 = 4;
    let mut out = vec![0u8; (size * size * 4) as usize];
    let scale = 32.0 / size as f32;

    for y in 0..size {
        for x in 0..size {
            let mut coverage = 0u32;
            let mut sum_r = 0u32;
            let mut sum_g = 0u32;
            let mut sum_b = 0u32;
            for sy in 0..SS {
                for sx in 0..SS {
                    let u = (x as f32 + (sx as f32 + 0.5) / SS as f32) * scale;
                    let v = (y as f32 + (sy as f32 + 0.5) / SS as f32) * scale;
                    if let Some((r, g, b)) = sample_custom_icon(u, v) {
                        coverage += 1;
                        sum_r += r as u32;
                        sum_g += g as u32;
                        sum_b += b as u32;
                    }
                }
            }

            let offset = ((y * size + x) * 4) as usize;
            if coverage != 0 {
                let samples = SS * SS;
                out[offset] = (sum_r / coverage) as u8;
                out[offset + 1] = (sum_g / coverage) as u8;
                out[offset + 2] = (sum_b / coverage) as u8;
                out[offset + 3] = (255 * coverage / samples) as u8;
            }
        }
    }
    out
}

fn sample_custom_icon(x: f32, y: f32) -> Option<(u8, u8, u8)> {
    let dx = x - 16.0;
    let dy = y - 16.0;
    let radius = (dx * dx + dy * dy).sqrt();
    if radius > 15.2 {
        return None;
    }
    // Desaturated slate: clearly not one of the mode colors.
    let vertical_shade = ((y - 4.0) / 28.0).clamp(0.0, 1.0);
    let mut shade = 1.12 - vertical_shade * 0.24;
    if radius > 14.0 {
        shade *= 0.72;
    }
    let background = (
        (104.0 * shade).min(255.0) as u8,
        (116.0 * shade).min(255.0) as u8,
        (134.0 * shade).min(255.0) as u8,
    );
    // Three horizontal dots centered in the disc.
    let dot = |cx: f32| ((x - cx).powi(2) + (y - 16.0).powi(2)).sqrt() <= 2.3;
    if dot(10.4) || dot(16.0) || dot(21.6) {
        Some((250, 252, 250))
    } else {
        Some(background)
    }
}

fn distance_to_segment(px: f32, py: f32, ax: f32, ay: f32, bx: f32, by: f32) -> f32 {
    let vx = bx - ax;
    let vy = by - ay;
    let wx = px - ax;
    let wy = py - ay;
    let length_squared = vx * vx + vy * vy;
    let t = if length_squared == 0.0 {
        0.0
    } else {
        ((wx * vx + wy * vy) / length_squared).clamp(0.0, 1.0)
    };
    let cx = ax + t * vx;
    let cy = ay + t * vy;
    ((px - cx).powi(2) + (py - cy).powi(2)).sqrt()
}

fn point_in_polygon(x: f32, y: f32, points: &[(f32, f32)]) -> bool {
    let mut inside = false;
    let mut previous = points.len() - 1;
    for current in 0..points.len() {
        let (xi, yi) = points[current];
        let (xj, yj) = points[previous];
        if ((yi > y) != (yj > y)) && x < (xj - xi) * (y - yi) / (yj - yi) + xi {
            inside = !inside;
        }
        previous = current;
    }
    inside
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icon_has_expected_size_transparent_corner_and_opaque_center() {
        for mode in Mode::ALL {
            let rgba = render_mode_icon(mode, 32);
            assert_eq!(rgba.len(), 32 * 32 * 4);
            assert_eq!(rgba[3], 0, "corner must be transparent");
            let center = ((16 * 32 + 16) * 4) as usize;
            assert!(rgba[center + 3] > 240, "center must be opaque");
        }
    }
}
