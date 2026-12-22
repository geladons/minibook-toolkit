//! Round-7 feature-3c experiment probe — NOT part of the product.
//!
//! Question under test: can a custom power-button action be built as
//! "system button action = display off" + the application catching
//! GUID_CONSOLE_DISPLAY_STATE and running the custom behavior?
//!
//! The probe registers the documented power-setting notification and logs
//! every console-display-state transition with millisecond timestamps plus
//! the GetLastInputInfo idle time at receipt — the raw data for the
//! latency/confounding/idle-heuristic verdict recorded in AGENT_LOG.md.
//!
//! Usage: displaystate_probe.exe — lines on stdout, one per event:
//!   t=<ms> state=off|on|dimmed idle_ms=<n>
//! plus a registration line at startup.

#![cfg(windows)]

use std::sync::mpsc;

// GUID_CONSOLE_DISPLAY_STATE {6FE69556-704A-47A0-8F24-C28D936FDA47}
const CONSOLE_DISPLAY_GUID: [u8; 16] = [
    0x56, 0x95, 0xfe, 0x6f, 0x4a, 0x70, 0xa0, 0x47, 0x8f, 0x24, 0xc2, 0x8d, 0x93, 0x6f, 0xda, 0x47,
];
// GUID_POWERSCHEME_PERSONALITY {245D8541-3943-4422-B025-13A784F679B7} — the
// control channel: the harness can toggle the active power scheme on demand,
// so these events validate the registration/delivery mechanism end-to-end.
const POWERSCHEME_PERSONALITY_GUID: [u8; 16] = [
    0x41, 0x85, 0x5d, 0x24, 0x43, 0x39, 0x22, 0x44, 0xb0, 0x25, 0x13, 0xa7, 0x84, 0xf6, 0x79, 0xb7,
];
const WM_POWERBROADCAST: u32 = 0x0218;
const PBT_POWERSETTINGCHANGE: usize = 0x8013;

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

#[repr(C)]
struct LastInputInfo {
    cb_size: u32,
    dw_time: u32,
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
    fn GetMessageW(msg: *mut Msg, hwnd: *mut core::ffi::c_void, min: u32, max: u32) -> i32;
    fn TranslateMessage(msg: *const Msg) -> i32;
    fn DispatchMessageW(msg: *const Msg) -> isize;
    fn DefWindowProcW(hwnd: *mut core::ffi::c_void, msg: u32, w: usize, l: isize) -> isize;
    fn GetModuleHandleW(name: *const u16) -> *mut core::ffi::c_void;
    fn GetLastInputInfo(plii: *mut LastInputInfo) -> i32;
    fn GetTickCount() -> u32;
}

fn idle_ms() -> u32 {
    unsafe {
        let mut info = LastInputInfo {
            cb_size: core::mem::size_of::<LastInputInfo>() as u32,
            dw_time: 0,
        };
        if GetLastInputInfo(&mut info) == 0 {
            return u32::MAX;
        }
        GetTickCount().wrapping_sub(info.dw_time)
    }
}

struct Params {
    tx: mpsc::Sender<(u8, u32, u128)>,
}

/// Which window received the broadcast: 0 = message-only, 1 = top-level.
/// Encoded into the printed line as a separate tag byte sent alongside the
/// state byte — the channel tuples carry (state, idle, at) unchanged and the
/// window tag is packed into the state byte's upper range: state + 100 means
/// "received by the top-level window".
unsafe extern "system" fn wnd_proc(
    hwnd: *mut core::ffi::c_void,
    msg: u32,
    w: usize,
    l: isize,
) -> isize {
    if msg == WM_POWERBROADCAST && w == PBT_POWERSETTINGCHANGE && l != 0 {
        let mut bytes = [0u8; 24];
        let src = l as *const u8;
        for (index, slot) in bytes.iter_mut().enumerate() {
            *slot = *src.add(index);
        }
        let data_len = u32::from_le_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]);
        if data_len >= 1 {
            let top_level = TOP_LEVEL_HWND.with(|cell| cell.get()) == hwnd;
            let tag: u8 = if top_level { 100 } else { 0 };
            if bytes[..16] == CONSOLE_DISPLAY_GUID[..] {
                if let Some(sender) = SENDER.with(|cell| cell.get()) {
                    let _ = (*sender).tx.send((bytes[20] + tag, idle_ms(), unix_ms()));
                }
            } else if bytes[..16] == POWERSCHEME_PERSONALITY_GUID[..] {
                if let Some(sender) = SENDER.with(|cell| cell.get()) {
                    // 150/250 tag the control channel for message-only/top-level.
                    let _ = (*sender).tx.send((150 + tag, idle_ms(), unix_ms()));
                }
            }
        }
    }
    DefWindowProcW(hwnd, msg, w, l)
}

thread_local! {
    static SENDER: core::cell::Cell<Option<*const Params>> = const { core::cell::Cell::new(None) };
    static TOP_LEVEL_HWND: core::cell::Cell<*mut core::ffi::c_void> = const {
        core::cell::Cell::new(core::ptr::null_mut())
    };
}

/// Unix-epoch milliseconds so probe events correlate exactly with the
/// harness's own wall-clock marks — the latency measurements depend on it.
fn unix_ms() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0)
}

fn main() {
    let (tx, rx) = mpsc::channel::<(u8, u32, u128)>();

    std::thread::spawn(move || unsafe {
        let params = Box::leak(Box::new(Params { tx }));
        SENDER.with(|cell| cell.set(Some(params as *const Params)));
        let class_name: Vec<u16> = "displaystate-probe\0".encode_utf16().collect();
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
            println!("probe: RegisterClassExW failed");
            return;
        }
        // Window 1: message-only (HWND_MESSAGE parent = -3) — the pattern the
        // product's lid monitor currently uses.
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
            println!("probe: message-only window creation failed");
            return;
        }
        // Window 2: same class but parented to the desktop — a genuine
        // top-level (invisible) window. Literature reports power-setting
        // notifications never reach HWND_MESSAGE windows on Windows 10+.
        let hwnd_top = CreateWindowExW(
            0,
            class_name.as_ptr(),
            class_name.as_ptr(),
            0,
            0,
            0,
            0,
            0,
            core::ptr::null_mut(),
            core::ptr::null_mut(),
            core::ptr::null_mut(),
            core::ptr::null_mut(),
        );
        if hwnd_top.is_null() {
            println!("probe: top-level window creation failed");
            return;
        }
        TOP_LEVEL_HWND.with(|cell| cell.set(hwnd_top));

        let r1 = RegisterPowerSettingNotification(hwnd, &CONSOLE_DISPLAY_GUID, 0);
        let r2 = RegisterPowerSettingNotification(hwnd, &POWERSCHEME_PERSONALITY_GUID, 0);
        let r3 = RegisterPowerSettingNotification(hwnd_top, &CONSOLE_DISPLAY_GUID, 0);
        let r4 = RegisterPowerSettingNotification(hwnd_top, &POWERSCHEME_PERSONALITY_GUID, 0);
        println!(
            "probe: registrations msgonly-display={} msgonly-control={} top-display={} top-control={}",
            if r1.is_null() { "FAILED" } else { "ok" },
            if r2.is_null() { "FAILED" } else { "ok" },
            if r3.is_null() { "FAILED" } else { "ok" },
            if r4.is_null() { "FAILED" } else { "ok" },
        );
        let mut msg: Msg = core::mem::zeroed();
        while GetMessageW(&mut msg, core::ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    });

    // Heartbeat: idle time every 2 seconds, so the harness can tell whether
    // injected nudges count as input and whether the idle timer crosses the
    // VIDEOIDLE timeout without any display-state event arriving.
    std::thread::spawn(|| loop {
        println!("hb t={} idle_ms={}", unix_ms(), idle_ms());
        std::thread::sleep(std::time::Duration::from_millis(2000));
    });

    // Initial reading: the idle time right now, for heuristic calibration.
    println!("probe: startup unix_ms={} idle_ms={}", unix_ms(), idle_ms());
    for (state, idle, at_ms) in rx.iter() {
        // Encoding: display-state bytes 0/1/2 arrive as-is from the
        // message-only window and +100 from the top-level window; the
        // control channel uses 150 (message-only) / 250 (top-level).
        let (name, via) = match state {
            0 => ("off", "msgonly"),
            1 => ("on", "msgonly"),
            2 => ("dimmed", "msgonly"),
            100 => ("off", "TOPLEVEL"),
            101 => ("on", "TOPLEVEL"),
            102 => ("dimmed", "TOPLEVEL"),
            150 => ("CONTROL-scheme-personality", "msgonly"),
            250 => ("CONTROL-scheme-personality", "TOPLEVEL"),
            other => {
                println!("t={at_ms} state=unknown({other}) idle_ms={idle}");
                continue;
            }
        };
        println!("t={at_ms} state={name} via={via} idle_ms={idle}");
    }
}
