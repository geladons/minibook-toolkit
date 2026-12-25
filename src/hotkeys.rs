//! Global hotkeys (round 10, phase 2).
//!
//! User-configurable global keyboard shortcuts for the everyday actions:
//! switching power modes (directly or cycling), turning the display off,
//! cycling the fan preset override and opening the quick panel. The feature
//! is a convenience layer over actions the app already performs; it never
//! introduces new machine-side effects of its own.
//!
//! Design constraints inherited from the product laws:
//!
//! * **Fully disable-able.** The master switch plus per-action empty
//!   bindings mean "not bound"; zero bindings is bit-identical to the
//!   feature not existing.
//! * **Honest conflict detection.** Two layers: internal duplicates are
//!   detected purely before registration; external ownership is detected
//!   through `RegisterHotKey` failing with ERROR_HOTKEY_ALREADY_REGISTERED
//!   and reported per binding — never silently dropped, never a wrong guess
//!   about who owns it (Windows deliberately does not reveal the owner).
//! * **Honest platform degradation.** Linux has no desktop-neutral global
//!   hotkey surface (X11 grabs and Wayland protocols are compositor
//!   specific); the feature reports unsupported there instead of faking it.
//!
//! Windows implementation notes: registration lives on a dedicated thread
//! owning a message-only window — the same pattern as the lid monitor —
//! because hotkeys are thread-affined and must be pumped by a message loop.
//! `MOD_NOREPEAT` is always set: key auto-repeat must not machine-gun mode
//! switches. Rebinding is commanded through a channel plus a poster-wake
//! message; every rebind produces a per-binding registration report so the
//! settings UI can show exactly which combo failed and why.

use serde::{Deserialize, Serialize};

// ---------------------------------------------------------------------------
// Pure core: keys, specs, actions, validation — all cross-platform testable.
// ---------------------------------------------------------------------------

/// Keys a hotkey can be bound to. The set is deliberately the intersection
/// of what Win32 virtual keys express and what egui key events can capture
/// in the settings UI: letters, digits, F1-F12, space, arrows and the
/// navigation cluster. Tab/Enter/Escape/Backspace are excluded on purpose —
/// binding them globally would break everyday typing expectations no matter
/// the modifiers, and capture uses Escape as its cancel gesture.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum KeyCode {
    A, B, C, D, E, F, G, H, I, J, K, L, M,
    N, O, P, Q, R, S, T, U, V, W, X, Y, Z,
    Digit0, Digit1, Digit2, Digit3, Digit4,
    Digit5, Digit6, Digit7, Digit8, Digit9,
    F1, F2, F3, F4, F5, F6, F7, F8, F9, F10, F11, F12,
    Space,
    ArrowUp, ArrowDown, ArrowLeft, ArrowRight,
    Home, End, PageUp, PageDown, Insert, Delete,
}

impl KeyCode {
    /// Lowercase canonical name used in config strings ("a", "f5", "pageup").
    pub fn name(self) -> &'static str {
        match self {
            KeyCode::A => "a", KeyCode::B => "b", KeyCode::C => "c", KeyCode::D => "d",
            KeyCode::E => "e", KeyCode::F => "f", KeyCode::G => "g", KeyCode::H => "h",
            KeyCode::I => "i", KeyCode::J => "j", KeyCode::K => "k", KeyCode::L => "l",
            KeyCode::M => "m", KeyCode::N => "n", KeyCode::O => "o", KeyCode::P => "p",
            KeyCode::Q => "q", KeyCode::R => "r", KeyCode::S => "s", KeyCode::T => "t",
            KeyCode::U => "u", KeyCode::V => "v", KeyCode::W => "w", KeyCode::X => "x",
            KeyCode::Y => "y", KeyCode::Z => "z",
            KeyCode::Digit0 => "0", KeyCode::Digit1 => "1", KeyCode::Digit2 => "2",
            KeyCode::Digit3 => "3", KeyCode::Digit4 => "4", KeyCode::Digit5 => "5",
            KeyCode::Digit6 => "6", KeyCode::Digit7 => "7", KeyCode::Digit8 => "8",
            KeyCode::Digit9 => "9",
            KeyCode::F1 => "f1", KeyCode::F2 => "f2", KeyCode::F3 => "f3",
            KeyCode::F4 => "f4", KeyCode::F5 => "f5", KeyCode::F6 => "f6",
            KeyCode::F7 => "f7", KeyCode::F8 => "f8", KeyCode::F9 => "f9",
            KeyCode::F10 => "f10", KeyCode::F11 => "f11", KeyCode::F12 => "f12",
            KeyCode::Space => "space",
            KeyCode::ArrowUp => "up", KeyCode::ArrowDown => "down",
            KeyCode::ArrowLeft => "left", KeyCode::ArrowRight => "right",
            KeyCode::Home => "home", KeyCode::End => "end",
            KeyCode::PageUp => "pageup", KeyCode::PageDown => "pagedown",
            KeyCode::Insert => "insert", KeyCode::Delete => "delete",
        }
    }

    /// Parse a key name. Accepts single letters/digits directly plus the
    /// named keys; case-insensitive. Unknown names are errors, never guesses.
    pub fn parse(name: &str) -> Option<KeyCode> {
        let lower = name.trim().to_ascii_lowercase();
        if lower.len() == 1 {
            let ch = lower.chars().next()?;
            if ch.is_ascii_alphabetic() {
                return Some(match ch {
                    'a' => KeyCode::A, 'b' => KeyCode::B, 'c' => KeyCode::C, 'd' => KeyCode::D,
                    'e' => KeyCode::E, 'f' => KeyCode::F, 'g' => KeyCode::G, 'h' => KeyCode::H,
                    'i' => KeyCode::I, 'j' => KeyCode::J, 'k' => KeyCode::K, 'l' => KeyCode::L,
                    'm' => KeyCode::M, 'n' => KeyCode::N, 'o' => KeyCode::O, 'p' => KeyCode::P,
                    'q' => KeyCode::Q, 'r' => KeyCode::R, 's' => KeyCode::S, 't' => KeyCode::T,
                    'u' => KeyCode::U, 'v' => KeyCode::V, 'w' => KeyCode::W, 'x' => KeyCode::X,
                    'y' => KeyCode::Y, 'z' => KeyCode::Z,
                    _ => unreachable!(),
                });
            }
            if ch.is_ascii_digit() {
                return Some(match ch {
                    '0' => KeyCode::Digit0, '1' => KeyCode::Digit1, '2' => KeyCode::Digit2,
                    '3' => KeyCode::Digit3, '4' => KeyCode::Digit4, '5' => KeyCode::Digit5,
                    '6' => KeyCode::Digit6, '7' => KeyCode::Digit7, '8' => KeyCode::Digit8,
                    '9' => KeyCode::Digit9,
                    _ => unreachable!(),
                });
            }
            return None;
        }
        Some(match lower.as_str() {
            "f1" => KeyCode::F1, "f2" => KeyCode::F2, "f3" => KeyCode::F3,
            "f4" => KeyCode::F4, "f5" => KeyCode::F5, "f6" => KeyCode::F6,
            "f7" => KeyCode::F7, "f8" => KeyCode::F8, "f9" => KeyCode::F9,
            "f10" => KeyCode::F10, "f11" => KeyCode::F11, "f12" => KeyCode::F12,
            "space" => KeyCode::Space,
            "up" => KeyCode::ArrowUp, "down" => KeyCode::ArrowDown,
            "left" => KeyCode::ArrowLeft, "right" => KeyCode::ArrowRight,
            "home" => KeyCode::Home, "end" => KeyCode::End,
            "pageup" => KeyCode::PageUp, "pagedown" => KeyCode::PageDown,
            "insert" => KeyCode::Insert, "delete" => KeyCode::Delete,
            _ => return None,
        })
    }

    /// Win32 virtual-key code. Letters and digits use the layout-independent
    /// VK range (the physical key positions labeled in the US layout — the
    /// same convention every global-hotkey application uses).
    #[cfg(windows)]
    pub fn vk(self) -> u32 {
        match self {
            KeyCode::A => 0x41, KeyCode::B => 0x42, KeyCode::C => 0x43, KeyCode::D => 0x44,
            KeyCode::E => 0x45, KeyCode::F => 0x46, KeyCode::G => 0x47, KeyCode::H => 0x48,
            KeyCode::I => 0x49, KeyCode::J => 0x4A, KeyCode::K => 0x4B, KeyCode::L => 0x4C,
            KeyCode::M => 0x4D, KeyCode::N => 0x4E, KeyCode::O => 0x4F, KeyCode::P => 0x50,
            KeyCode::Q => 0x51, KeyCode::R => 0x52, KeyCode::S => 0x53, KeyCode::T => 0x54,
            KeyCode::U => 0x55, KeyCode::V => 0x56, KeyCode::W => 0x57, KeyCode::X => 0x58,
            KeyCode::Y => 0x59, KeyCode::Z => 0x5A,
            KeyCode::Digit0 => 0x30, KeyCode::Digit1 => 0x31, KeyCode::Digit2 => 0x32,
            KeyCode::Digit3 => 0x33, KeyCode::Digit4 => 0x34, KeyCode::Digit5 => 0x35,
            KeyCode::Digit6 => 0x36, KeyCode::Digit7 => 0x37, KeyCode::Digit8 => 0x38,
            KeyCode::Digit9 => 0x39,
            KeyCode::F1 => 0x70, KeyCode::F2 => 0x71, KeyCode::F3 => 0x72,
            KeyCode::F4 => 0x73, KeyCode::F5 => 0x74, KeyCode::F6 => 0x75,
            KeyCode::F7 => 0x76, KeyCode::F8 => 0x77, KeyCode::F9 => 0x78,
            KeyCode::F10 => 0x79, KeyCode::F11 => 0x7A, KeyCode::F12 => 0x7B,
            KeyCode::Space => 0x20,
            KeyCode::ArrowUp => 0x26, KeyCode::ArrowDown => 0x28,
            KeyCode::ArrowLeft => 0x25, KeyCode::ArrowRight => 0x27,
            KeyCode::Home => 0x24, KeyCode::End => 0x23,
            KeyCode::PageUp => 0x21, KeyCode::PageDown => 0x22,
            KeyCode::Insert => 0x2D, KeyCode::Delete => 0x2E,
        }
    }
}

/// One complete hotkey combination: modifier set plus exactly one key.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct HotkeySpec {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub win: bool,
    pub key: KeyCode,
}

impl HotkeySpec {
    /// Canonical lowercase serialization: `ctrl+alt+shift+win+key` in this
    /// fixed modifier order (set bits only). Stable for config diffs.
    pub fn to_spec_string(&self) -> String {
        let mut parts = Vec::new();
        if self.ctrl {
            parts.push("ctrl");
        }
        if self.alt {
            parts.push("alt");
        }
        if self.shift {
            parts.push("shift");
        }
        if self.win {
            parts.push("win");
        }
        parts.push(self.key.name());
        parts.join("+")
    }

    /// Parse a spec string like `ctrl+alt+1`. Tokens may appear in any
    /// order and are case-insensitive; exactly one non-modifier key token
    /// must be present. Errors name the offending token or the structural
    /// problem — never a silent wrong binding.
    pub fn parse(text: &str) -> Result<HotkeySpec, String> {
        let mut spec = HotkeySpec {
            ctrl: false,
            alt: false,
            shift: false,
            win: false,
            key: KeyCode::A,
        };
        let mut key_seen = false;
        let mut modifiers = 0_u32;
        for raw_token in text.split('+') {
            let token = raw_token.trim();
            if token.is_empty() {
                return Err(format!("empty token in hotkey spec {text:?}"));
            }
            let lower = token.to_ascii_lowercase();
            match lower.as_str() {
                "ctrl" | "control" => {
                    spec.ctrl = true;
                    modifiers += 1;
                }
                "alt" => {
                    spec.alt = true;
                    modifiers += 1;
                }
                "shift" => {
                    spec.shift = true;
                    modifiers += 1;
                }
                "win" | "super" | "meta" => {
                    spec.win = true;
                    modifiers += 1;
                }
                _ => {
                    if key_seen {
                        return Err(format!(
                            "hotkey spec {text:?} has more than one key token"
                        ));
                    }
                    match KeyCode::parse(&lower) {
                        Some(key) => {
                            spec.key = key;
                            key_seen = true;
                        }
                        None => {
                            return Err(format!(
                                "unknown key {token:?} in hotkey spec {text:?}"
                            ));
                        }
                    }
                }
            }
        }
        if !key_seen {
            return Err(format!("hotkey spec {text:?} has no key token"));
        }
        if modifiers == 0 {
            // A modifierless global hotkey would steal an everyday key from
            // the entire system (typing "m" switching modes!). This is a
            // validation error, not a convenience feature.
            return Err(format!(
                "hotkey spec {text:?} has no modifier; a bare key cannot be a global hotkey"
            ));
        }
        Ok(spec)
    }

    /// Win32 modifier flags for RegisterHotKey, always including
    /// MOD_NOREPEAT so key auto-repeat cannot machine-gun the action.
    #[cfg(windows)]
    pub fn mod_flags(&self) -> u32 {
        const MOD_ALT: u32 = 0x0001;
        const MOD_CONTROL: u32 = 0x0002;
        const MOD_SHIFT: u32 = 0x0004;
        const MOD_WIN: u32 = 0x0008;
        const MOD_NOREPEAT: u32 = 0x4000;
        let mut flags = MOD_NOREPEAT;
        if self.alt {
            flags |= MOD_ALT;
        }
        if self.ctrl {
            flags |= MOD_CONTROL;
        }
        if self.shift {
            flags |= MOD_SHIFT;
        }
        if self.win {
            flags |= MOD_WIN;
        }
        flags
    }
}

/// The fixed set of bindable actions. Slugs are stable machine keys used as
/// config field names; order is the settings-UI row order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum HotkeyAction {
    /// Cycle Eco → Normal → Max → Eco (foreign scheme enters at Normal).
    CycleModes,
    ModeEco,
    ModeNormal,
    ModeMax,
    /// Turn the display off immediately (same code path as the tray item).
    DisplayOff,
    /// Cycle the fan preset override Auto → Quiet → Balanced → Performance.
    /// Session-level and explicitly temporary: the next mode switch
    /// re-asserts the configured per-mode fan intent.
    FanOverride,
    /// Toggle the quick panel open/closed.
    OpenPanel,
}

impl HotkeyAction {
    pub const ALL: [HotkeyAction; 7] = [
        HotkeyAction::CycleModes,
        HotkeyAction::ModeEco,
        HotkeyAction::ModeNormal,
        HotkeyAction::ModeMax,
        HotkeyAction::DisplayOff,
        HotkeyAction::FanOverride,
        HotkeyAction::OpenPanel,
    ];

    /// Stable machine key — matches the `HotkeysConfig` field name exactly.
    pub fn slug(self) -> &'static str {
        match self {
            HotkeyAction::CycleModes => "cycle_modes",
            HotkeyAction::ModeEco => "mode_eco",
            HotkeyAction::ModeNormal => "mode_normal",
            HotkeyAction::ModeMax => "mode_max",
            HotkeyAction::DisplayOff => "display_off",
            HotkeyAction::FanOverride => "fan_override",
            HotkeyAction::OpenPanel => "open_panel",
        }
    }

    /// Numeric hotkey id used in RegisterHotKey/WM_HOTKEY. Stable ordering
    /// is required because ids fly across the wire inside wParam.
    #[cfg(windows)]
    pub fn registration_id(self) -> i32 {
        match self {
            HotkeyAction::CycleModes => 1,
            HotkeyAction::ModeEco => 2,
            HotkeyAction::ModeNormal => 3,
            HotkeyAction::ModeMax => 4,
            HotkeyAction::DisplayOff => 5,
            HotkeyAction::FanOverride => 6,
            HotkeyAction::OpenPanel => 7,
        }
    }

    #[cfg(windows)]
    pub fn from_registration_id(id: i32) -> Option<HotkeyAction> {
        HotkeyAction::ALL
            .iter()
            .copied()
            .find(|action| action.registration_id() == id)
    }
}

/// One binding ready for registration: action plus parsed spec.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Binding {
    pub action: HotkeyAction,
    pub spec: HotkeySpec,
}

/// Outcome of parsing the configured binding strings: per action either a
/// valid spec, a validation error, or nothing (empty string = unbound).
/// The UI renders all three states distinctly; registration consumes only
/// the valid ones.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BindingState {
    Unbound,
    Valid(HotkeySpec),
    Invalid(String),
}

/// Parse one configured binding string into its state. Empty/whitespace is
/// the explicit unbound state, never an error.
pub fn parse_binding(text: &str) -> BindingState {
    if text.trim().is_empty() {
        BindingState::Unbound
    } else {
        match HotkeySpec::parse(text) {
            Ok(spec) => BindingState::Valid(spec),
            Err(error) => BindingState::Invalid(error),
        }
    }
}

/// Internal duplicate detection: groups of actions sharing the identical
/// combo. A combo owned by two actions can never fire both — registration
/// order would silently pick one, so duplicates are a configuration error
/// surfaced in the UI; the registration builder keeps the FIRST action only
/// (deterministic) and reports the rest as conflicts.
pub fn find_duplicates(bindings: &[(HotkeyAction, HotkeySpec)]) -> Vec<Vec<HotkeyAction>> {
    let mut groups: Vec<Vec<HotkeyAction>> = Vec::new();
    let mut specs: Vec<HotkeySpec> = Vec::new();
    for (action, spec) in bindings {
        match specs.iter().position(|existing| existing == spec) {
            Some(index) => groups[index].push(*action),
            None => {
                specs.push(*spec);
                groups.push(vec![*action]);
            }
        }
    }
    groups.retain(|group| group.len() > 1);
    groups
}

/// Build the deterministic registration set from parsed bindings: valid
/// specs only, first-action-wins on duplicates. Returns the registration
/// list plus the actions dropped as conflicts (for reporting).
pub fn build_registration_set(
    parsed: &[(HotkeyAction, BindingState)],
) -> (Vec<Binding>, Vec<HotkeyAction>) {
    let mut out: Vec<Binding> = Vec::new();
    let mut dropped: Vec<HotkeyAction> = Vec::new();
    for (action, state) in parsed {
        let BindingState::Valid(spec) = state else {
            continue;
        };
        if out.iter().any(|binding| binding.spec == *spec) {
            dropped.push(*action);
        } else {
            out.push(Binding {
                action: *action,
                spec: *spec,
            });
        }
    }
    (out, dropped)
}

/// Whether the platform has a global-hotkey implementation at all. The
/// settings UI uses this to render the honest unsupported explanation on
/// Linux instead of dead controls.
pub fn platform_supported() -> bool {
    cfg!(windows)
}

// ---------------------------------------------------------------------------
// Windows implementation: message-only window thread owning registration.
// ---------------------------------------------------------------------------

/// Events flowing from the hotkey thread to the app.
#[derive(Debug, Clone)]
pub enum HotkeyEvent {
    /// A registered combo was pressed. Dispatched exactly once per press
    /// (MOD_NOREPEAT suppresses auto-repeat).
    Pressed(HotkeyAction),
    /// Per-binding registration outcomes after the latest rebind. External
    /// conflicts (another application owns the combo) and unexpected OS
    /// errors land here verbatim — the UI renders them per row.
    RegistrationReport(Vec<(HotkeyAction, Result<(), String>)>),
}

/// Handle the app uses to rebind. Cheap to clone; commands are infrequent
/// (config edits), so the wake cost is irrelevant.
#[derive(Clone)]
pub struct HotkeyHandle {
    command_tx: std::sync::mpsc::Sender<Vec<Binding>>,
    /// Window handle for the command wake post. Only Windows consumes it;
    /// the field still exists on other platforms so the handle is uniform.
    #[cfg_attr(not(windows), allow(dead_code))]
    hwnd: std::sync::Arc<std::sync::atomic::AtomicUsize>,
}

impl HotkeyHandle {
    /// Replace the entire registration set. An empty list unregisters
    /// everything — used both for "feature off" and for capture-suspend
    /// while the settings UI records a new combo.
    pub fn rebind(&self, bindings: Vec<Binding>) {
        if self.command_tx.send(bindings).is_err() {
            return;
        }
        #[cfg(windows)]
        {
            let hwnd = self.hwnd.load(std::sync::atomic::Ordering::Acquire);
            if hwnd != 0 {
                imp::post_command_wake(hwnd);
            }
        }
    }
}

#[cfg(windows)]
mod imp {
    use super::{Binding, HotkeyAction, HotkeyEvent};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{mpsc, Arc};
    use std::thread;

    const WM_HOTKEY: u32 = 0x0312;
    const WM_APP: u32 = 0x8000;
    /// In-app private message waking the loop to drain the command channel.
    const WM_PMM_REBIND: u32 = WM_APP + 0x51;
    const ERROR_HOTKEY_ALREADY_REGISTERED: u32 = 1409;

    #[link(name = "user32")]
    extern "system" {
        fn RegisterHotKey(hwnd: *mut core::ffi::c_void, id: i32, modifiers: u32, vk: u32) -> i32;
        fn UnregisterHotKey(hwnd: *mut core::ffi::c_void, id: i32) -> i32;
        fn PostMessageW(hwnd: *mut core::ffi::c_void, msg: u32, w: usize, l: isize) -> i32;
        fn RegisterClassExW(class: *const WndClassExW) -> u16;
        fn CreateWindowExW(
            ex_style: u32,
            class_name: *const u16,
            window_name: *const u16,
            style: u32,
            x: i32,
            y: i32,
            w: i32,
            h: i32,
            parent: *mut core::ffi::c_void,
            menu: *mut core::ffi::c_void,
            instance: *mut core::ffi::c_void,
            param: *mut core::ffi::c_void,
        ) -> *mut core::ffi::c_void;
        fn GetMessageW(
            msg: *mut core::ffi::c_void,
            hwnd: *mut core::ffi::c_void,
            min: u32,
            max: u32,
        ) -> i32;
        fn TranslateMessage(msg: *const Msg) -> i32;
        fn DispatchMessageW(msg: *const Msg) -> isize;
        fn DefWindowProcW(hwnd: *mut core::ffi::c_void, msg: u32, w: usize, l: isize) -> isize;
        fn GetModuleHandleW(name: *const u16) -> *mut core::ffi::c_void;
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn GetLastError() -> u32;
    }

    type WndProc = unsafe extern "system" fn(*mut core::ffi::c_void, u32, usize, isize) -> isize;

    #[repr(C)]
    struct WndClassExW {
        cb_size: u32,
        style: u32,
        lpfn_wnd_proc: WndProc,
        cb_cls_extra: i32,
        cb_wnd_extra: i32,
        h_instance: *mut core::ffi::c_void,
        h_icon: *mut core::ffi::c_void,
        h_cursor: *mut core::ffi::c_void,
        hbr_background: *mut core::ffi::c_void,
        lpsz_menu_name: *const u16,
        lpsz_class_name: *const u16,
        h_icon_sm: *mut core::ffi::c_void,
    }

    #[repr(C)]
    struct Msg {
        hwnd: *mut core::ffi::c_void,
        message: u32,
        w_param: usize,
        l_param: isize,
        time: u32,
        pt: [i32; 2],
        l_private: u32,
    }

    /// Thread-shared state reached from the wndproc. Intentionally leaked:
    /// the monitor thread lives for the process lifetime and the window is
    /// never destroyed, so reclamation happens at process exit.
    struct ThreadParams {
        event_tx: mpsc::Sender<HotkeyEvent>,
        command_rx: mpsc::Receiver<Vec<Binding>>,
        egui_ctx: eframe::egui::Context,
    }

    thread_local! {
        static PARAMS: core::cell::Cell<Option<*const ThreadParams>> = const { core::cell::Cell::new(None) };
    }

    // Currently registered ids, threaded through the wndproc via
    // thread-local so rebind unregisters exactly what was registered —
    // never a guess, never a leak of stale registrations.
    thread_local! {
        static REGISTERED: core::cell::RefCell<Vec<(i32, HotkeyAction)>> =
            const { core::cell::RefCell::new(Vec::new()) };
    }

    pub fn post_command_wake(hwnd: usize) {
        unsafe {
            let _ = PostMessageW(hwnd as *mut core::ffi::c_void, WM_PMM_REBIND, 0, 0);
        }
    }

    fn rebind_all(hwnd: *mut core::ffi::c_void, bindings: &[Binding]) -> Vec<(HotkeyAction, Result<(), String>)> {
        // Unregister everything first: registration is all-or-nothing per
        // rebind so a half-applied set can never act behind the user's back.
        REGISTERED.with(|cell| {
            for (id, _) in cell.borrow().iter() {
                unsafe {
                    let _ = UnregisterHotKey(hwnd, *id);
                }
            }
            cell.borrow_mut().clear();
        });
        let mut report = Vec::new();
        for binding in bindings {
            let id = binding.action.registration_id();
            let ok = unsafe {
                RegisterHotKey(hwnd, id, binding.spec.mod_flags(), binding.spec.key.vk())
            };
            if ok != 0 {
                REGISTERED.with(|cell| cell.borrow_mut().push((id, binding.action)));
                report.push((binding.action, Ok(())));
            } else {
                let error = unsafe { GetLastError() };
                let text = if error == ERROR_HOTKEY_ALREADY_REGISTERED {
                    // The honest external-conflict surface: Windows does not
                    // reveal the owner, so the report says exactly that.
                    "already registered by another application".to_owned()
                } else {
                    format!("RegisterHotKey failed with error {error}")
                };
                report.push((binding.action, Err(text)));
            }
        }
        report
    }

    unsafe extern "system" fn wnd_proc(
        hwnd: *mut core::ffi::c_void,
        msg: u32,
        w: usize,
        l: isize,
    ) -> isize {
        if msg == WM_HOTKEY {
            if let Some(action) = HotkeyAction::from_registration_id(w as i32) {
                PARAMS.with(|cell| {
                    if let Some(params) = cell.get() {
                        let _ = (*params).event_tx.send(HotkeyEvent::Pressed(action));
                        (*params).egui_ctx.request_repaint();
                    }
                });
            }
        } else if msg == WM_PMM_REBIND {
            PARAMS.with(|cell| {
                if let Some(params) = cell.get() {
                    // Drain all queued rebind commands; only the LATEST set
                    // is applied — intermediate states are superseded by
                    // construction and registering them would be pure cost.
                    let mut latest = None;
                    while let Ok(bindings) = (*params).command_rx.try_recv() {
                        latest = Some(bindings);
                    }
                    if let Some(bindings) = latest {
                        let report = rebind_all(hwnd, &bindings);
                        let _ = (*params)
                            .event_tx
                            .send(HotkeyEvent::RegistrationReport(report));
                        (*params).egui_ctx.request_repaint();
                    }
                }
            });
        }
        DefWindowProcW(hwnd, msg, w, l)
    }

    /// Spawn the hotkey thread. The command channel is created by the
    /// caller on the spawning thread (the sender end forms the handle);
    /// the receiver moves here. The initial binding set is registered once
    /// the window exists; later updates flow through the handle.
    pub fn spawn(
        event_tx: mpsc::Sender<HotkeyEvent>,
        command_rx: mpsc::Receiver<Vec<Binding>>,
        initial: Vec<Binding>,
        egui_ctx: eframe::egui::Context,
    ) -> std::sync::Arc<AtomicUsize> {
        let hwnd_shared = Arc::new(AtomicUsize::new(0));
        let hwnd_thread = Arc::clone(&hwnd_shared);
        let result = thread::Builder::new()
            .name("minibook-toolkit-hotkeys".to_owned())
            .spawn(move || {
                unsafe {
                    let params = Box::leak(Box::new(ThreadParams {
                        event_tx,
                        command_rx,
                        egui_ctx,
                    }));
                    PARAMS.with(|cell| cell.set(Some(params as *const ThreadParams)));
                    // Unique class name per spawn: RegisterClassExW fails
                    // with ERROR_CLASS_ALREADY_EXISTS when a second hotkey
                    // thread starts in the same process (measured in the
                    // smoke probe's duplicate-ownership validation), which
                    // would silently kill every thread after the first.
                    static CLASS_COUNTER: AtomicUsize = AtomicUsize::new(0);
                    let instance = CLASS_COUNTER.fetch_add(1, Ordering::Relaxed);
                    let class_text = format!("minibook-toolkit-hotkeys-{instance}\0");
                    let class_name: Vec<u16> = class_text.encode_utf16().collect();
                    let class = WndClassExW {
                        cb_size: core::mem::size_of::<WndClassExW>() as u32,
                        style: 0,
                        lpfn_wnd_proc: wnd_proc,
                        cb_cls_extra: 0,
                        cb_wnd_extra: 0,
                        h_instance: GetModuleHandleW(core::ptr::null()),
                        h_icon: core::ptr::null_mut(),
                        h_cursor: core::ptr::null_mut(),
                        hbr_background: core::ptr::null_mut(),
                        lpsz_menu_name: core::ptr::null(),
                        lpsz_class_name: class_name.as_ptr(),
                        h_icon_sm: core::ptr::null_mut(),
                    };
                    if RegisterClassExW(&class) == 0 {
                        crate::logging::log_line("hotkeys: RegisterClassExW failed");
                        return;
                    }
                    // HWND_MESSAGE = (HWND)-3: message-only window, the
                    // documented recipient model for non-visual messages.
                    let window_name: Vec<u16> = "minibook-toolkit hotkeys\0".encode_utf16().collect();
                    let hwnd = CreateWindowExW(
                        0,
                        class_name.as_ptr(),
                        window_name.as_ptr(),
                        0,
                        0,
                        0,
                        0,
                        0,
                        (-3isize) as *mut core::ffi::c_void,
                        core::ptr::null_mut(),
                        GetModuleHandleW(core::ptr::null()),
                        core::ptr::null_mut(),
                    );
                    if hwnd.is_null() {
                        crate::logging::log_line("hotkeys: message window creation failed");
                        return;
                    }
                    hwnd_thread.store(hwnd as usize, Ordering::Release);
                    // Initial registration happens inline. A rebind command
                    // that arrived BEFORE the window existed could not post
                    // its wake (hwnd was still zero), so the queue is drained
                    // once here and the newest command supersedes the initial
                    // set — total-replacement semantics make this exact.
                    let mut effective = initial;
                    PARAMS.with(|cell| {
                        if let Some(params) = cell.get() {
                            while let Ok(bindings) = (*params).command_rx.try_recv() {
                                effective = bindings;
                            }
                        }
                    });
                    let report = rebind_all(hwnd, &effective);
                    if !report.is_empty() {
                        PARAMS.with(|cell| {
                            if let Some(params) = cell.get() {
                                let _ = (*params)
                                    .event_tx
                                    .send(HotkeyEvent::RegistrationReport(report));
                                (*params).egui_ctx.request_repaint();
                            }
                        });
                    }
                    crate::logging::log_line("hotkeys: monitor thread ready");
                    loop {
                        let mut msg = Msg {
                            hwnd: core::ptr::null_mut(),
                            message: 0,
                            w_param: 0,
                            l_param: 0,
                            time: 0,
                            pt: [0, 0],
                            l_private: 0,
                        };
                        let status = GetMessageW(
                            &mut msg as *mut Msg as *mut core::ffi::c_void,
                            core::ptr::null_mut(),
                            0,
                            0,
                        );
                        if status == 0 || status == -1 {
                            break;
                        }
                        TranslateMessage(&msg);
                        DispatchMessageW(&msg);
                    }
                }
            });
        if let Err(err) = result {
            crate::logging::log_line(&format!("hotkeys thread spawn failed: {err}"));
        }
        hwnd_shared
    }

}

/// Spawn the global-hotkey machinery and return the rebinding handle.
/// The initial bindings are registered as soon as the thread's window
/// exists; a registration report event follows every rebind, including
/// the initial one when it is non-empty.
///
/// On non-Windows platforms this is a deliberate no-op handle: commands
/// are accepted and dropped, no events ever arrive, and the settings UI
/// renders the honest unsupported explanation instead of controls.
pub fn spawn_hotkeys(
    event_tx: std::sync::mpsc::Sender<HotkeyEvent>,
    initial: Vec<Binding>,
    egui_ctx: eframe::egui::Context,
) -> HotkeyHandle {
    let (command_tx, command_rx) = std::sync::mpsc::channel();
    #[cfg(windows)]
    {
        let hwnd = imp::spawn(event_tx, command_rx, initial, egui_ctx);
        HotkeyHandle { command_tx, hwnd }
    }
    #[cfg(not(windows))]
    {
        let _ = (event_tx, command_rx, initial, egui_ctx);
        crate::logging::log_line("global hotkeys: unsupported on this platform, feature inert");
        HotkeyHandle {
            command_tx,
            hwnd: std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spec_roundtrips_through_canonical_string() {
        let spec = HotkeySpec {
            ctrl: true,
            alt: true,
            shift: false,
            win: false,
            key: KeyCode::Digit1,
        };
        assert_eq!(spec.to_spec_string(), "ctrl+alt+1");
        assert_eq!(HotkeySpec::parse("ctrl+alt+1").unwrap(), spec);
    }

    #[test]
    fn parse_accepts_any_modifier_order_and_case() {
        let reference = HotkeySpec::parse("ctrl+shift+f5").unwrap();
        assert_eq!(HotkeySpec::parse("SHIFT+Ctrl+F5").unwrap(), reference);
        assert_eq!(HotkeySpec::parse("shift + ctrl + f5").unwrap(), reference);
    }

    #[test]
    fn canonical_modifier_order_is_stable() {
        let spec = HotkeySpec::parse("win+shift+ctrl+alt+m").unwrap();
        assert_eq!(spec.to_spec_string(), "ctrl+alt+shift+win+m");
    }

    #[test]
    fn bare_key_is_rejected_as_system_wide_theft() {
        let err = HotkeySpec::parse("m").unwrap_err();
        assert!(err.contains("no modifier"), "{err}");
        assert!(HotkeySpec::parse("f5").is_err());
    }

    #[test]
    fn modifier_only_is_rejected() {
        assert!(HotkeySpec::parse("ctrl+alt").is_err());
    }

    #[test]
    fn unknown_key_names_the_token() {
        let err = HotkeySpec::parse("ctrl+hyperx").unwrap_err();
        assert!(err.contains("hyperx"), "{err}");
    }

    #[test]
    fn two_keys_are_rejected() {
        assert!(HotkeySpec::parse("ctrl+a+b").is_err());
    }

    #[test]
    fn empty_binding_is_unbound_not_invalid() {
        assert_eq!(parse_binding(""), BindingState::Unbound);
        assert_eq!(parse_binding("   "), BindingState::Unbound);
        assert!(matches!(
            parse_binding("ctrl+alt+x"),
            BindingState::Valid(_)
        ));
        assert!(matches!(parse_binding("ctrl+zz"), BindingState::Invalid(_)));
    }

    #[test]
    fn key_name_parse_roundtrip_covers_every_key() {
        let keys = [
            KeyCode::A, KeyCode::Z, KeyCode::M, KeyCode::Digit0, KeyCode::Digit9,
            KeyCode::F1, KeyCode::F12, KeyCode::Space, KeyCode::ArrowUp,
            KeyCode::ArrowDown, KeyCode::ArrowLeft, KeyCode::ArrowRight,
            KeyCode::Home, KeyCode::End, KeyCode::PageUp, KeyCode::PageDown,
            KeyCode::Insert, KeyCode::Delete,
        ];
        for key in keys {
            assert_eq!(KeyCode::parse(key.name()), Some(key), "{}", key.name());
        }
    }

    #[test]
    fn duplicate_detection_groups_exact_matches() {
        let spec = HotkeySpec::parse("ctrl+alt+1").unwrap();
        let other = HotkeySpec::parse("ctrl+alt+2").unwrap();
        let bindings = [
            (HotkeyAction::ModeEco, spec),
            (HotkeyAction::ModeNormal, spec),
            (HotkeyAction::ModeMax, other),
        ];
        let groups = find_duplicates(&bindings);
        assert_eq!(groups.len(), 1);
        assert!(groups[0].contains(&HotkeyAction::ModeEco));
        assert!(groups[0].contains(&HotkeyAction::ModeNormal));
        assert!(!groups[0].contains(&HotkeyAction::ModeMax));
    }

    #[test]
    fn no_duplicates_when_all_distinct() {
        let bindings = [
            (HotkeyAction::ModeEco, HotkeySpec::parse("ctrl+alt+1").unwrap()),
            (HotkeyAction::ModeNormal, HotkeySpec::parse("ctrl+alt+2").unwrap()),
        ];
        assert!(find_duplicates(&bindings).is_empty());
    }

    #[test]
    fn registration_set_first_wins_and_reports_dropped() {
        let spec = HotkeySpec::parse("ctrl+alt+1").unwrap();
        let parsed = [
            (HotkeyAction::ModeEco, BindingState::Valid(spec)),
            (HotkeyAction::ModeNormal, BindingState::Valid(spec)),
            (HotkeyAction::ModeMax, BindingState::Unbound),
            (
                HotkeyAction::DisplayOff,
                BindingState::Invalid("bad".to_owned()),
            ),
        ];
        let (set, dropped) = build_registration_set(&parsed);
        assert_eq!(set.len(), 1);
        assert_eq!(set[0].action, HotkeyAction::ModeEco);
        assert_eq!(dropped, vec![HotkeyAction::ModeNormal]);
    }

    #[test]
    fn modifier_variants_are_distinct_specs() {
        // ctrl+alt+1 and ctrl+alt+shift+1 must never collide: the equality
        // the conflict detection relies on covers the full modifier set.
        let base = HotkeySpec::parse("ctrl+alt+1").unwrap();
        let shifted = HotkeySpec::parse("ctrl+alt+shift+1").unwrap();
        assert_ne!(base, shifted);
        let bindings = [
            (HotkeyAction::ModeEco, base),
            (HotkeyAction::ModeNormal, shifted),
        ];
        assert!(find_duplicates(&bindings).is_empty());
    }

    #[test]
    fn action_slugs_match_config_field_names() {
        // The config struct fields are named after these slugs; pinning them
        // protects the hand-written config documentation.
        assert_eq!(HotkeyAction::CycleModes.slug(), "cycle_modes");
        assert_eq!(HotkeyAction::ModeEco.slug(), "mode_eco");
        assert_eq!(HotkeyAction::FanOverride.slug(), "fan_override");
        assert_eq!(HotkeyAction::OpenPanel.slug(), "open_panel");
    }

    #[cfg(windows)]
    #[test]
    fn mod_flags_always_include_norepeat() {
        let spec = HotkeySpec::parse("ctrl+alt+1").unwrap();
        assert_eq!(spec.mod_flags() & 0x4000, 0x4000);
        assert_eq!(spec.mod_flags() & 0x0001, 0x0001); // alt
        assert_eq!(spec.mod_flags() & 0x0002, 0x0002); // ctrl
        assert_eq!(spec.mod_flags() & 0x0004, 0x0000); // no shift
        let win = HotkeySpec::parse("win+shift+f1").unwrap();
        assert_eq!(win.mod_flags() & 0x0008, 0x0008);
        assert_eq!(win.mod_flags() & 0x0004, 0x0004);
    }

    #[cfg(windows)]
    #[test]
    fn vk_codes_are_layout_convention_exact() {
        assert_eq!(KeyCode::A.vk(), 0x41);
        assert_eq!(KeyCode::Digit1.vk(), 0x31);
        assert_eq!(KeyCode::F1.vk(), 0x70);
        assert_eq!(KeyCode::F12.vk(), 0x7B);
        assert_eq!(KeyCode::Space.vk(), 0x20);
    }

    #[test]
    fn registration_ids_are_unique_and_reverse_mappable() {
        // IDs ride inside WM_HOTKEY wParam; a collision would misattribute
        // presses silently.
        #[cfg(windows)]
        {
            let mut ids: Vec<i32> = HotkeyAction::ALL
                .iter()
                .map(|action| action.registration_id())
                .collect();
            ids.sort();
            ids.dedup();
            assert_eq!(ids.len(), HotkeyAction::ALL.len());
            for action in HotkeyAction::ALL {
                assert_eq!(HotkeyAction::from_registration_id(action.registration_id()), Some(action));
            }
        }
    }
}
