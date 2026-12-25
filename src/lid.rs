//! Lid-close control: native actions, custom app-side actions, and the
//! crash-safe choreography that keeps the two coherent.
//!
//! Three product features share the single `LIDACTION` power setting, so a
//! single resolver owns every write:
//!
//! * **Agent mode** (rounds 5-6) needs lid-close to do nothing so headless
//!   agents keep working with the lid closed.
//! * **Native lid actions** (round 7, feature 3a) are the user's per-branch
//!   AC/DC choice written into the MiniBook Toolkit schemes — catching up with what
//!   Windows exposes natively.
//! * **Custom lid actions** (round 7, feature 3b) are app-side behaviors
//!   (cycle modes, switch to a mode, run a command, turn the display off)
//!   triggered by the documented `GUID_LIDSWITCH_STATE_CHANGE` power-setting
//!   notification. While any custom action is active the native setting must
//!   be "do nothing", otherwise the machine would sleep *and* run the custom
//!   behavior — the resolver therefore forces zero exactly like agent mode.
//!
//! Priority resolution is deliberately simple and total:
//!
//! ```text
//! agent mode on OR custom action != system default  -> force LIDACTION = 0
//! otherwise                                          -> user's native AC/DC
//! ```
//!
//! Crash safety mirrors the power-button/agent-mode state machines: originals
//! are captured into the config backup before the first write, never
//! overwritten once present, and written back when the feature set becomes
//! fully unmanaged. Writes target the configured MiniBook Toolkit schemes plus the
//! foreign active scheme — lid behavior must be independent of which scheme
//! is active, and the backup/restore makes foreign writes recoverable.
//!
//! Empirical constraint discovered in round 7 and baked into the design:
//! `powercfg` rejects LIDACTION index 4 (turn off display) as malformed —
//! the native lid action space is only 0..=3. Display-off on lid close is
//! therefore exclusively an app-side custom action, never a native write.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Native lid-close actions. Valid Windows `LIDACTION` indices are 0-3;
/// index 4 (display off) is rejected by powercfg as malformed on Windows 11
/// 26H2 (measured) and is deliberately absent here.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NativeLidAction {
    SystemDefault,
    DoNothing,
    Sleep,
    Hibernate,
    ShutDown,
}

impl Default for NativeLidAction {
    fn default() -> Self {
        Self::SystemDefault
    }
}

impl NativeLidAction {
    pub const ALL: [Self; 5] = [
        Self::SystemDefault,
        Self::DoNothing,
        Self::Sleep,
        Self::Hibernate,
        Self::ShutDown,
    ];

    /// Windows `LIDACTION` index, or None for the unmanaged state.
    pub fn windows_index(self) -> Option<u32> {
        match self {
            Self::SystemDefault => None,
            Self::DoNothing => Some(0),
            Self::Sleep => Some(1),
            Self::Hibernate => Some(2),
            Self::ShutDown => Some(3),
        }
    }
}

/// App-side custom lid-close behaviors. `SystemDefault` means the feature is
/// off and the native setting rules; every other variant requires the native
/// setting forced to do-nothing so actions never stack.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LidCustomAction {
    SystemDefault,
    DoNothing,
    CycleModes,
    SwitchMode,
    RunCommand,
    DisplayOff,
}

impl Default for LidCustomAction {
    fn default() -> Self {
        Self::SystemDefault
    }
}

/// True when the native lid setting must be forced to do-nothing: agent
/// mode's never-sleep promise or any active custom lid action.
pub fn force_nothing(agent_mode: bool, custom: LidCustomAction) -> bool {
    agent_mode || custom != LidCustomAction::SystemDefault
}

/// What the resolver wants written into the schemes right now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LidIntent {
    /// Zeros on both branches of every target scheme.
    ForceNothing,
    /// User's per-branch native choices. `SystemDefault` branches are never
    /// written — the pre-existing value survives there.
    Native {
        ac: NativeLidAction,
        dc: NativeLidAction,
    },
}

/// Total resolution order documented in the module header.
pub fn resolve(
    agent_mode: bool,
    custom: LidCustomAction,
    native_ac: NativeLidAction,
    native_dc: NativeLidAction,
) -> LidIntent {
    if force_nothing(agent_mode, custom) {
        LidIntent::ForceNothing
    } else {
        LidIntent::Native {
            ac: native_ac,
            dc: native_dc,
        }
    }
}

/// True when the intent requires any write at all. Fully-default native
/// configuration is the unmanaged state whose only possible work is a
/// restore of leftovers.
pub fn intent_managed(intent: LidIntent) -> bool {
    match intent {
        LidIntent::ForceNothing => true,
        LidIntent::Native { ac, dc } => {
            ac != NativeLidAction::SystemDefault || dc != NativeLidAction::SystemDefault
        }
    }
}

/// Merge freshly captured originals without overwriting existing entries —
/// the central crash-safety invariant shared with power-button/agent mode.
pub fn merge_backup(
    backup: &mut BTreeMap<String, [u32; 2]>,
    captured: &BTreeMap<String, [u32; 2]>,
) -> usize {
    let mut inserted = 0;
    for (scheme, values) in captured {
        if !backup.contains_key(scheme) {
            backup.insert(scheme.clone(), *values);
            inserted += 1;
        }
    }
    inserted
}

/// Worker phase: read current LIDACTION values of the configured MiniBook Toolkit
/// schemes plus the foreign active scheme. The foreign scheme is included
/// unconditionally: forced-zero writes must protect the user even outside
/// MiniBook Toolkit schemes, and capturing an original is always safe.
#[cfg(windows)]
pub fn capture_values(configured: &[String]) -> (BTreeMap<String, [u32; 2]>, Vec<String>) {
    use crate::backend::windows as win;

    let active = win::active_scheme_guid_string().unwrap_or_default();
    let targets = crate::agent::target_schemes(configured, &active);
    let mut captured = BTreeMap::new();
    let mut errors = Vec::new();
    for scheme in targets {
        match win::read_lid_action(&scheme) {
            Ok((ac, dc)) => {
                captured.insert(scheme.clone(), [ac, dc]);
            }
            Err(err) => errors.push(format!("read LIDACTION of {scheme}: {err}")),
        }
    }
    (captured, errors)
}

/// Worker phase: apply the resolved intent to every backup-covered scheme.
///
/// `configured` is the MiniBook Toolkit scheme list; foreign (non-configured)
/// schemes receive special treatment under the native intent: native writes
/// only target MiniBook Toolkit schemes, so foreign entries are restored to their
/// backed-up originals inline and returned in the purge list — the caller
/// drops them from the backup because native management no longer concerns
/// them. Under ForceNothing everything gets zeros, nothing is purged.
#[cfg(windows)]
pub fn apply_intent(
    backup: &BTreeMap<String, [u32; 2]>,
    configured: &[String],
    intent: LidIntent,
) -> (Result<(), String>, Vec<String>) {
    use crate::backend::windows as win;

    let mut errors = Vec::new();
    let mut purged = Vec::new();
    for (scheme, original) in backup {
        let is_power_mode_scheme = configured.iter().any(|s| s == scheme);
        match intent {
            LidIntent::ForceNothing => {
                if let Err(err) = win::write_lid_action(scheme, 0, 0) {
                    errors.push(format!("write LIDACTION=0 to {scheme}: {err}"));
                }
            }
            LidIntent::Native { ac, dc } => {
                if is_power_mode_scheme {
                    if let Some(index) = ac.windows_index() {
                        if let Err(err) = win::write_lid_action_ac(scheme, index) {
                            errors.push(format!("write LIDACTION AC={index} to {scheme}: {err}"));
                        }
                    }
                    if let Some(index) = dc.windows_index() {
                        if let Err(err) = win::write_lid_action_dc(scheme, index) {
                            errors.push(format!("write LIDACTION DC={index} to {scheme}: {err}"));
                        }
                    }
                } else {
                    // Foreign scheme: native management does not apply, so
                    // any earlier forced zeros are restored here and the
                    // backup entry becomes obsolete on success.
                    match win::scheme_exists(scheme) {
                        Ok(false) => {
                            purged.push(scheme.clone());
                        }
                        Ok(true) => {
                            if let Err(err) = win::write_lid_action(scheme, original[0], original[1]) {
                                errors.push(format!(
                                    "restore foreign LIDACTION of {scheme}: {err}"
                                ));
                            } else {
                                purged.push(scheme.clone());
                            }
                        }
                        Err(err) => {
                            errors.push(format!("check existence of {scheme}: {err}"));
                        }
                    }
                }
            }
        }
    }
    if let Err(err) = win::reactivate_active_scheme() {
        errors.push(format!("reactivate active scheme: {err}"));
    }
    let result = if errors.is_empty() {
        Ok(())
    } else {
        Err(errors.join("; "))
    };
    (result, purged)
}

/// Worker phase: write backed-up originals back to a subset of schemes.
/// Used both by the full restore path and by the native apply's foreign-
/// scheme purge. User-deleted schemes count as trivially restored.
#[cfg(windows)]
pub fn restore_subset(
    backup: &BTreeMap<String, [u32; 2]>,
    schemes: &[String],
) -> (Result<(), String>, Vec<String>) {
    use crate::backend::windows as win;

    let mut errors = Vec::new();
    let mut vanished = Vec::new();
    for scheme in schemes {
        let Some(values) = backup.get(scheme) else {
            continue;
        };
        match win::scheme_exists(scheme) {
            Ok(false) => {
                vanished.push(scheme.clone());
                continue;
            }
            Err(err) => {
                errors.push(format!("check existence of {scheme}: {err}"));
                continue;
            }
            Ok(true) => {}
        }
        if let Err(err) = win::write_lid_action(scheme, values[0], values[1]) {
            errors.push(format!("restore LIDACTION of {scheme}: {err}"));
        }
    }
    if let Err(err) = win::reactivate_active_scheme() {
        errors.push(format!("reactivate active scheme: {err}"));
    }
    let result = if errors.is_empty() {
        Ok(())
    } else {
        Err(errors.join("; "))
    };
    (result, vanished)
}

// Non-Windows platforms have no powercfg/LIDACTION surface at all — the
// honest unsupported markers mirror power_button.rs exactly. These paths
// are unreachable in practice (the lid settings are disabled there), but
// the shared resolver choreography in app.rs compiles against them.
#[cfg(not(windows))]
fn unsupported() -> String {
    "lid close action control is not implemented on this platform".to_owned()
}

#[cfg(not(windows))]
pub fn capture_values(configured: &[String]) -> (BTreeMap<String, [u32; 2]>, Vec<String>) {
    let _ = configured;
    (BTreeMap::new(), vec![unsupported()])
}

#[cfg(not(windows))]
pub fn apply_intent(
    backup: &BTreeMap<String, [u32; 2]>,
    configured: &[String],
    intent: LidIntent,
) -> (Result<(), String>, Vec<String>) {
    let _ = (backup, configured, intent);
    (Err(unsupported()), Vec::new())
}

#[cfg(not(windows))]
pub fn restore_subset(
    backup: &BTreeMap<String, [u32; 2]>,
    schemes: &[String],
) -> (Result<(), String>, Vec<String>) {
    let _ = (backup, schemes);
    (Err(unsupported()), Vec::new())
}

// ---------------------------------------------------------------------------
// Lid open/close event monitor (feature 3b trigger surface)
// ---------------------------------------------------------------------------

/// One observed lid transition. `Opened` exists for completeness and future
/// use; round-7 custom actions trigger on `Closed` only.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LidEvent {
    Opened,
    Closed,
}

// GUID_LIDSWITCH_STATE_CHANGE {BA3E0F4D-B817-4094-A2D1-D56379E6A0F3} as a
// little-endian byte sequence — the in-memory layout of a Win32 GUID.
const LID_GUID_BYTES: [u8; 16] = [
    0x4d, 0x0f, 0x3e, 0xba, 0x17, 0xb8, 0x94, 0x40, 0xa2, 0xd1, 0xd5, 0x63, 0x79, 0xe6, 0xa0, 0xf3,
];

/// Pure parsing core of the WM_POWERBROADCAST handler, extracted so the
/// wire format is unit-testable without a window — remote validation cannot
/// physically close the lid, so the parsing logic carries the verification
/// weight (spec: validation through logic/code review plus honest note).
///
/// `bytes` is the POWERBROADCAST_SETTING body starting at the GUID:
/// 16 bytes PowerSetting GUID, 4 bytes little-endian DataLength, then Data.
/// The lid state data is a DWORD whose first byte is 0 = closed, 1 = open.
pub fn parse_powerbroadcast_lid(bytes: &[u8]) -> Option<LidEvent> {
    if bytes.len() < 21 {
        return None;
    }
    if bytes[..16] != LID_GUID_BYTES[..] {
        return None;
    }
    let data_len = u32::from_le_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]);
    if data_len < 1 {
        return None;
    }
    if bytes[20] == 0 {
        Some(LidEvent::Closed)
    } else {
        Some(LidEvent::Opened)
    }
}

#[cfg(windows)]
mod imp {
    use super::LidEvent;
    use std::sync::mpsc;
    use std::thread;

    const WM_POWERBROADCAST: u32 = 0x0218;
    const PBT_POWERSETTINGCHANGE: usize = 0x8013;

    type WndProc =
        unsafe extern "system" fn(*mut core::ffi::c_void, u32, usize, isize) -> isize;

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

    #[link(name = "user32")]
    extern "system" {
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
        fn RegisterPowerSettingNotification(
            recipient: *mut core::ffi::c_void,
            guid: *const [u8; 16],
            flags: u32,
        ) -> *mut core::ffi::c_void;
        // Message parameters use c_void rather than the module-local Msg so
        // this declaration is type-identical to wintray's GetMessageW —
        // duplicate extern declarations of one symbol must not differ.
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

    // The channel sender is smuggled through the window creation parameter.
    // It is intentionally leaked: the monitor thread lives for the process
    // lifetime and the window is never destroyed, so the box is reclaimed
    // only at process exit — no use-after-free is possible.
    struct ThreadParams {
        tx: mpsc::Sender<LidEvent>,
        egui_ctx: eframe::egui::Context,
    }

    unsafe extern "system" fn wnd_proc(
        hwnd: *mut core::ffi::c_void,
        msg: u32,
        w: usize,
        l: isize,
    ) -> isize {
        if msg == WM_POWERBROADCAST && w == PBT_POWERSETTINGCHANGE && l != 0 {
            // POWERBROADCAST_SETTING as delivered by the power manager always
            // carries the full DWORD lid state, so reading the fixed 21-byte
            // header+first-data prefix is in-bounds for every real broadcast;
            // the pure parser re-validates lengths regardless.
            let mut bytes = [0u8; 24];
            let src = l as *const u8;
            for (index, slot) in bytes.iter_mut().enumerate() {
                *slot = *src.add(index);
            }
            if let Some(event) = super::parse_powerbroadcast_lid(&bytes) {
                if let Some(sender) = SENDER.with(|cell| cell.get()) {
                    let _ = (*sender).tx.send(event);
                    (*sender).egui_ctx.request_repaint();
                }
            }
        }
        DefWindowProcW(hwnd, msg, w, l)
    }

    thread_local! {
        static SENDER: core::cell::Cell<Option<*const ThreadParams>> = const { core::cell::Cell::new(None) };
    }

    /// Spawn the lid-event monitor thread. The thread owns a message-only
    /// window — the documented recipient model for power-setting
    /// notifications — entirely separate from winit's windows, which is why
    /// this integration is robust where injecting into egui's wndproc would
    /// not be. Registration success is logged empirically; event delivery
    /// cannot be physically validated remotely and is documented as such.
    pub fn spawn(tx: mpsc::Sender<LidEvent>, egui_ctx: eframe::egui::Context) {
        let result = thread::Builder::new()
            .name("minibook-toolkit-lidmonitor".to_owned())
            .spawn(move || monitor_loop(tx, egui_ctx));
        if let Err(err) = result {
            crate::logging::log_line(&format!("lid monitor thread spawn failed: {err}"));
        }
    }

    fn monitor_loop(tx: mpsc::Sender<LidEvent>, egui_ctx: eframe::egui::Context) {
        unsafe {
            let params = Box::leak(Box::new(ThreadParams { tx, egui_ctx }));
            SENDER.with(|cell| cell.set(Some(params as *const ThreadParams)));
            let class_name: Vec<u16> = "minibook-toolkit-lidmonitor\0".encode_utf16().collect();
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
                crate::logging::log_line("lid monitor: RegisterClassExW failed");
                return;
            }
            // HWND_MESSAGE = -3: message-only window, never visible, no taskbar.
            let hwnd = CreateWindowExW(
                0,
                class_name.as_ptr(),
                class_name.as_ptr(),
                0,
                0,
                0,
                0,
                0,
                (-3isize) as *mut core::ffi::c_void,
                core::ptr::null_mut(),
                core::ptr::null_mut(),
                core::ptr::null_mut(),
            );
            if hwnd.is_null() {
                crate::logging::log_line("lid monitor: message-only window creation failed");
                return;
            }
            let registration =
                RegisterPowerSettingNotification(hwnd, &super::LID_GUID_BYTES, 0);
            if registration.is_null() {
                crate::logging::log_line(
                    "lid monitor: RegisterPowerSettingNotification(LIDSWITCH_STATE_CHANGE) failed",
                );
            } else {
                crate::logging::log_line(
                    "lid monitor: registered for GUID_LIDSWITCH_STATE_CHANGE",
                );
            }
            let mut msg: Msg = core::mem::zeroed();
            let msg_ptr = &mut msg as *mut Msg as *mut core::ffi::c_void;
            while GetMessageW(msg_ptr, core::ptr::null_mut(), 0, 0) > 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    }
}

#[cfg(windows)]
pub use imp::spawn;

/// Non-Windows platforms have no lid-switch power-setting surface; the
/// monitor is a silent no-op there and custom lid actions simply never
/// trigger (the native settings are equally meaningless — documented).
#[cfg(not(windows))]
pub fn spawn(_tx: std::sync::mpsc::Sender<LidEvent>, _egui_ctx: eframe::egui::Context) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_indices_match_documented_lidaction_values() {
        assert_eq!(NativeLidAction::SystemDefault.windows_index(), None);
        assert_eq!(NativeLidAction::DoNothing.windows_index(), Some(0));
        assert_eq!(NativeLidAction::Sleep.windows_index(), Some(1));
        assert_eq!(NativeLidAction::Hibernate.windows_index(), Some(2));
        assert_eq!(NativeLidAction::ShutDown.windows_index(), Some(3));
    }

    #[test]
    fn agent_mode_forces_nothing_regardless_of_custom() {
        assert!(force_nothing(true, LidCustomAction::SystemDefault));
        assert!(force_nothing(true, LidCustomAction::CycleModes));
        assert!(!force_nothing(false, LidCustomAction::SystemDefault));
    }

    #[test]
    fn any_custom_action_forces_nothing() {
        for custom in [
            LidCustomAction::DoNothing,
            LidCustomAction::CycleModes,
            LidCustomAction::SwitchMode,
            LidCustomAction::RunCommand,
            LidCustomAction::DisplayOff,
        ] {
            assert!(force_nothing(false, custom));
        }
    }

    #[test]
    fn resolution_prefers_force_over_native() {
        assert_eq!(
            resolve(true, LidCustomAction::SystemDefault, NativeLidAction::Sleep, NativeLidAction::Sleep),
            LidIntent::ForceNothing
        );
        assert_eq!(
            resolve(false, LidCustomAction::CycleModes, NativeLidAction::Sleep, NativeLidAction::Hibernate),
            LidIntent::ForceNothing
        );
        assert_eq!(
            resolve(false, LidCustomAction::SystemDefault, NativeLidAction::Sleep, NativeLidAction::Hibernate),
            LidIntent::Native {
                ac: NativeLidAction::Sleep,
                dc: NativeLidAction::Hibernate
            }
        );
    }

    #[test]
    fn unmanaged_only_when_everything_default() {
        assert!(!intent_managed(resolve(
            false,
            LidCustomAction::SystemDefault,
            NativeLidAction::SystemDefault,
            NativeLidAction::SystemDefault
        )));
        assert!(intent_managed(resolve(
            false,
            LidCustomAction::SystemDefault,
            NativeLidAction::SystemDefault,
            NativeLidAction::Sleep
        )));
        assert!(intent_managed(resolve(
            false,
            LidCustomAction::DisplayOff,
            NativeLidAction::SystemDefault,
            NativeLidAction::SystemDefault
        )));
    }

    /// Build a POWERBROADCAST_SETTING body the way the power manager lays it
    /// out: GUID bytes, little-endian data length, then the data bytes.
    fn broadcast_body(data: &[u8]) -> Vec<u8> {
        let mut body = LID_GUID_BYTES.to_vec();
        body.extend_from_slice(&(data.len() as u32).to_le_bytes());
        body.extend_from_slice(data);
        body
    }

    #[test]
    fn parser_reads_closed_and_open_states() {
        // The real broadcast carries a DWORD state; only the first byte
        // discriminates. Both directions are covered because the round-7
        // actions trigger on close while open must not fire them.
        let closed = broadcast_body(&[0, 0, 0, 0]);
        assert_eq!(parse_powerbroadcast_lid(&closed), Some(LidEvent::Closed));
        let open = broadcast_body(&[1, 0, 0, 0]);
        assert_eq!(parse_powerbroadcast_lid(&open), Some(LidEvent::Opened));
    }

    #[test]
    fn parser_rejects_foreign_guids() {
        let mut body = broadcast_body(&[0, 0, 0, 0]);
        // GUID_CONSOLE_DISPLAY_STATE and every other power setting share the
        // message type — the byte-exact GUID check is the only discriminator.
        body[0] ^= 0xff;
        assert_eq!(parse_powerbroadcast_lid(&body), None);
    }

    #[test]
    fn parser_rejects_truncated_or_empty_payloads() {
        assert_eq!(parse_powerbroadcast_lid(&[]), None);
        assert_eq!(parse_powerbroadcast_lid(&broadcast_body(&[])), None);
        // A header claiming data but cut short of the first data byte.
        let truncated = &broadcast_body(&[1, 0, 0, 0])[..20];
        assert_eq!(parse_powerbroadcast_lid(truncated), None);
    }

    #[test]
    fn lid_enums_serialize_as_stable_snake_case() {
        #[derive(Serialize, Deserialize)]
        struct Wrapper {
            native: NativeLidAction,
            custom: LidCustomAction,
        }
        let parsed: Wrapper =
            toml::from_str("native = \"hibernate\"\ncustom = \"cycle_modes\"").unwrap();
        assert_eq!(parsed.native, NativeLidAction::Hibernate);
        assert_eq!(parsed.custom, LidCustomAction::CycleModes);
        let text = toml::to_string_pretty(&Wrapper {
            native: NativeLidAction::ShutDown,
            custom: LidCustomAction::DisplayOff,
        })
        .unwrap();
        assert!(text.contains("native = \"shut_down\""));
        assert!(text.contains("custom = \"display_off\""));
    }

    #[test]
    fn merge_never_overwrites_existing_backup_entries() {
        let mut backup = BTreeMap::new();
        backup.insert("aaaa".to_owned(), [1, 0]);
        let mut captured = BTreeMap::new();
        captured.insert("aaaa".to_owned(), [0, 0]);
        captured.insert("bbbb".to_owned(), [2, 2]);
        assert_eq!(merge_backup(&mut backup, &captured), 1);
        assert_eq!(backup["aaaa"], [1, 0]);
        assert_eq!(backup["bbbb"], [2, 2]);
    }
}
