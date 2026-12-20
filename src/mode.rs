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

    pub fn scheme_name(self) -> &'static str {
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
