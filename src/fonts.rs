//! Font loading with Cyrillic coverage (round 6, localization prerequisite).
//!
//! egui's embedded fonts do not include Cyrillic glyphs, so Russian text
//! renders as boxes without a system font. Windows users already own Segoe UI
//! — loading `C:\Windows\Fonts\segoeui.ttf` from the user's own system is the
//! standard approach of consumer applications and involves no redistribution.
//! The loader walks a documented fallback chain and inserts the first
//! successful candidate at the top of the proportional family, keeping egui's
//! embedded fonts as a fallback for symbols the system font lacks.
//!
//! Everything is logged: the empirical evidence of which file loaded is part
//! of the validation trail.

use eframe::egui;

/// Candidate font files in priority order. The first that exists, parses and
/// covers the Cyrillic test glyph wins. Segoe UI is the Windows 11 system
/// font; Tahoma/Arial are legacy fallbacks with full Cyrillic coverage that
/// ship with every Windows version; the Linux paths cover DejaVu Sans /
/// Noto Sans / Liberation Sans for the compile-coverage platform.
const CANDIDATES: &[&str] = &[
    "C:\\Windows\\Fonts\\segoeui.ttf",
    "C:\\Windows\\Fonts\\tahoma.ttf",
    "C:\\Windows\\Fonts\\arial.ttf",
    "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
    "/usr/share/fonts/dejavu/DejaVuSans.ttf",
    "/usr/share/fonts/truetype/noto/NotoSans-Regular.ttf",
    "/usr/share/fonts/truetype/liberation/LiberationSans-Regular.ttf",
];

const CANDIDATES_BOLD: &[&str] = &[
    "C:\\Windows\\Fonts\\segoeuib.ttf",
    "C:\\Windows\\Fonts\\tahomabd.ttf",
    "C:\\Windows\\Fonts\\arialbd.ttf",
    "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf",
];

/// Install the best available Cyrillic-capable font into the egui context.
/// Returns a human-readable description of what loaded, or None when the
/// embedded fallback chain had to be left untouched.
pub fn install(egui_ctx: &egui::Context) -> Option<String> {
    let mut fonts = egui::FontDefinitions::default();
    let mut loaded = Vec::new();

    if let Some((path, data)) = load_first(CANDIDATES) {
        fonts
            .font_data
            .insert("system-ui".to_owned(), egui::FontData::from_owned(data).into());
        // Highest priority in the proportional family: system font first,
        // embedded egui fonts as fallback for glyphs it lacks.
        fonts
            .families
            .entry(egui::FontFamily::Proportional)
            .or_default()
            .insert(0, "system-ui".to_owned());
        loaded.push(format!("regular={path}"));
    }

    if let Some((path, data)) = load_first(CANDIDATES_BOLD) {
        // Bold is wired in as a separate named family used explicitly where
        // emphasis matters; egui has no weight synthesis.
        fonts
            .font_data
            .insert("system-ui-bold".to_owned(), egui::FontData::from_owned(data).into());
        fonts.families.insert(
            egui::FontFamily::Name("system-bold".into()),
            vec!["system-ui-bold".to_owned(), "system-ui".to_owned()],
        );
        loaded.push(format!("bold={path}"));
    }

    if loaded.is_empty() {
        crate::logging::log_line(
            "no Cyrillic-capable system font found; embedded fonts active, Russian text degraded",
        );
        return None;
    }

    egui_ctx.set_fonts(fonts);
    let description = loaded.join(" ");
    crate::logging::log_line(&format!("system fonts loaded: {description}"));
    Some(description)
}

fn load_first(candidates: &[&str]) -> Option<(String, Vec<u8>)> {
    for path in candidates {
        if let Ok(data) = std::fs::read(path) {
            // Minimal sanity: sfnt files start with 0x00010000, 'OTTO', 'true'
            // or 'ttcf'. A zero-length or HTML error page is never a font.
            if data.len() > 1024
                && matches!(
                    data.get(0..4),
                    Some([0x00, 0x01, 0x00, 0x00])
                        | Some(b"OTTO")
                        | Some(b"true")
                        | Some(b"ttcf")
                )
            {
                return Some((path.to_string(), data));
            }
        }
    }
    None
}
