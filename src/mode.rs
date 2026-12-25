use core::fmt;

/// User-facing power modes. The order is deliberate: battery conservation,
/// stock balance, then maximum sustained performance.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Mode {
    Eco,
    Normal,
    Max,
}

impl Mode {
    pub const ALL: [Mode; 3] = [Mode::Eco, Mode::Normal, Mode::Max];

    pub fn label(self) -> &'static str {
        match self {
            Mode::Eco => "Eco",
            Mode::Normal => "Normal",
            Mode::Max => "Max",
        }
    }

    /// Friendly name of the mode's Windows power scheme since the round-11
    /// rebrand. Scheme identity is the GUID, never the name — see
    /// `backend/windows.rs` for the legacy-name migration that renames
    /// pre-rebrand schemes in place, keeping every GUID (and therefore every
    /// backup keyed by GUID) valid.
    pub fn scheme_name(self) -> &'static str {
        match self {
            Mode::Eco => "MiniBook Toolkit Eco",
            Mode::Normal => "MiniBook Toolkit Normal",
            Mode::Max => "MiniBook Toolkit Max",
        }
    }

    /// Friendly name the same scheme carried before the round-11 rebrand
    /// (power-mode 0.10.0 and earlier). Used exclusively by the upgrade
    /// migration: a scheme found under this name is renamed in place via
    /// `powercfg /changename`, which preserves its GUID.
    pub fn legacy_scheme_name(self) -> &'static str {
        match self {
            Mode::Eco => "PowerMode Eco",
            Mode::Normal => "PowerMode Normal",
            Mode::Max => "PowerMode Max",
        }
    }

    pub fn powerprofilesctl_name(self) -> &'static str {
        match self {
            Mode::Eco => "power-saver",
            Mode::Normal => "balanced",
            Mode::Max => "performance",
        }
    }

    pub fn menu_hint(self) -> &'static str {
        match self {
            Mode::Eco => "Eco — minimum watts",
            Mode::Normal => "Normal — stock balanced",
            Mode::Max => "Max — full performance",
        }
    }

    pub fn slug(self) -> &'static str {
        match self {
            Mode::Eco => "eco",
            Mode::Normal => "normal",
            Mode::Max => "max",
        }
    }

    /// Inverse of `slug`, tolerant of case and surrounding whitespace —
    /// hand-edited config files and UI combo boxes both produce slugs, and
    /// an unrecognized value must be rejected rather than silently mapped.
    pub fn from_slug(text: &str) -> Option<Mode> {
        match text.trim().to_lowercase().as_str() {
            "eco" => Some(Mode::Eco),
            "normal" => Some(Mode::Normal),
            "max" => Some(Mode::Max),
            _ => None,
        }
    }

    /// RGB color used consistently by the tray icon and the widget.
    pub fn rgb(self) -> (u8, u8, u8) {
        match self {
            Mode::Eco => (38, 166, 91),
            Mode::Normal => (76, 124, 178),
            Mode::Max => (235, 93, 43),
        }
    }
}

impl fmt::Display for Mode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.label())
    }
}
