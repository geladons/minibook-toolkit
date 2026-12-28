//! Win32 interop for tray-icon geometry and focus management.
//!
//! Two independent responsibilities:
//!
//! 1. `Shell_NotifyIconGetRect` — the documented API (Windows 7+) returning
//!    the screen rectangle of a notification icon. For a GUID-registered icon
//!    the caller supplies `NOTIFYICONIDENTIFIER::guidItem`; no window handle
//!    is needed. This is exactly what EarTrumpet-style flyouts use to anchor
//!    themselves to the tray. Coordinates are physical pixels in the virtual
//!    screen space (the process is DPI-aware); egui logical points are
//!    recovered by dividing by the monitor scale factor.
//!
//! 2. Focus restoration after the native context menu (validation defect
//!    D4): the menu is owned by the tray-icon crate's invisible message
//!    window, and on Windows 11 26H2 keyboard focus strands there after the
//!    menu closes instead of returning to the user's application. The fix
//!    captures the foreground window when the menu is about to open and —
//!    once the popup window (class `#32768` owned by this process) has
//!    disappeared — returns focus only if it is still stranded inside one of
//!    our own windows. If the user clicked another application, focus already
//!    belongs elsewhere and is never touched.

#![cfg(windows)]

use core::ffi::c_void;
use eframe::egui;
use std::thread;
use std::time::{Duration, Instant};

use crate::backend::powrprof::Guid;

// ---------------------------------------------------------------------------
// FFI surface (all documented Win32)
// ---------------------------------------------------------------------------

/// NOTIFYICONIDENTIFIER as the shell actually accepts it. Measured fact on
/// Windows 11 26H2 (round-6 validation): `Shell_NotifyIconGetRect` returns
/// E_INVALIDARG for every `cbSize` except 40 — the x64 size of the struct
/// WITHOUT the trailing `hBalloonIcon` field. The documented struct includes
/// that field (size 48) and is rejected; empirically the shell validates
/// cbSize against the pre-balloon layout only. The field is therefore absent
/// here entirely so the size cannot drift.
#[repr(C)]
struct NotifyIconIdentifier {
    cb_size: u32,
    hwnd: *mut c_void,
    uid: u32,
    guid_item: Guid,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Rect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}


#[link(name = "shell32")]
extern "system" {
    /// Documented since Windows 7; exported by name in shell32.dll.
    fn Shell_NotifyIconGetRect(identifier: *const NotifyIconIdentifier, rect: *mut Rect) -> i32;
}

#[link(name = "user32")]
extern "system" {
    fn GetForegroundWindow() -> *mut c_void;
    fn SetForegroundWindow(hwnd: *mut c_void) -> i32;
    fn GetWindowThreadProcessId(hwnd: *mut c_void, pid: *mut u32) -> u32;
    fn SetWinEventHook(
        event_min: u32,
        event_max: u32,
        module: *mut c_void,
        callback: extern "system" fn(*mut c_void, u32, *mut c_void, i32, i32, u32, u32),
        pid: u32,
        tid: u32,
        flags: u32,
    ) -> *mut c_void;
    // The message parameter is c_void rather than WinMsg so this declaration
    // is type-identical to the lid monitor's GetMessageW (lid.rs): duplicate
    // extern declarations of one symbol must not differ within a crate.
    fn GetMessageW(msg: *mut c_void, hwnd: *mut c_void, min: u32, max: u32) -> i32;
    fn IsWindow(hwnd: *mut c_void) -> i32;
    fn EnumWindows(cb: extern "system" fn(*mut c_void, isize) -> i32, lparam: isize) -> i32;
    fn GetClassNameW(hwnd: *mut c_void, text: *mut u16, count: i32) -> i32;
    fn IsWindowVisible(hwnd: *mut c_void) -> i32;
}

#[repr(C)]
struct WinMsg {
    hwnd: *mut c_void,
    message: u32,
    wparam: usize,
    lparam: isize,
    time: u32,
    pt_x: i32,
    pt_y: i32,
    private: u32,
}

// ---------------------------------------------------------------------------
// Continuous foreground-window tracking (defect D4, round-6 rewrite)
// ---------------------------------------------------------------------------
//
// Why tracking instead of click-time capture: when the tray icon lives in
// the overflow flyout — the default on Windows 11 — the click target is
// inside explorer's flyout window, which already holds focus by the time of
// the mouse-down. Every capture at hover/click time therefore yields the
// shell flyout, never the user's application (measured in round-6
// validation: foreground at right-down was TopLevelWindowForOverflowXamlIsland,
// and "restoring" it made things worse). The only truthful source is the
// sequence of foreground transitions BEFORE the tray interaction began.
//
// `EVENT_SYSTEM_FOREGROUND` via SetWinEventHook is event-driven — zero cost
// while the user does nothing, satisfying the zero-idle invariant. The
// tracker records the most recent foreground window that is neither owned
// by this process nor one of the shell's tray surfaces. Restore then means:
// give focus back to what the user was actually using.

/// EVENT_SYSTEM_FOREGROUND
const EVENT_SYSTEM_FOREGROUND_EVENT: u32 = 0x0003;
/// WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS — no injection, no noise
/// from our own windows (they are filtered again in the callback anyway).
const HOOK_FLAGS: u32 = 0x0000 | 0x0002;

static TRACKED_FOREGROUND: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

extern "system" fn foreground_event_callback(
    _hook: *mut c_void,
    _event: u32,
    hwnd: *mut c_void,
    _object_id: i32,
    _child_id: i32,
    _thread_id: u32,
    _time: u32,
) {
    if hwnd.is_null() {
        return;
    }
    let mut pid = 0_u32;
    unsafe {
        GetWindowThreadProcessId(hwnd, &mut pid);
    }
    if pid == 0 || pid == std::process::id() {
        return;
    }
    if is_shell_tray_surface(hwnd) {
        return;
    }
    TRACKED_FOREGROUND.store(hwnd as usize, std::sync::atomic::Ordering::Relaxed);
}

/// The shell surfaces that can hold focus while the user interacts with the
/// notification area. They are implementation details of the taskbar, never
/// the user's application, so they must not become restore targets.
fn is_shell_tray_surface(hwnd: *mut c_void) -> bool {
    let mut class = [0_u16; 64];
    let len = unsafe { GetClassNameW(hwnd, class.as_mut_ptr(), class.len() as i32) };
    if len == 0 {
        return false;
    }
    let name = String::from_utf16_lossy(&class[..len as usize]);
    matches!(
        name.as_str(),
        "Shell_TrayWnd"
            | "Shell_SecondaryTrayWnd"
            | "NotifyIconOverflowWindow"
            | "TopLevelWindowForOverflowXamlIsland"
            | "TaskListThumbnailWnd"
    )
}

/// Start the foreground tracker thread once. The hook lives for the process
/// lifetime; the thread only wakes when the foreground actually changes.
pub fn start_foreground_tracking() {
    thread::Builder::new()
        .name("minibook-toolkit-fgtrack".to_owned())
        .spawn(move || unsafe {
            let hook = SetWinEventHook(
                EVENT_SYSTEM_FOREGROUND_EVENT,
                EVENT_SYSTEM_FOREGROUND_EVENT,
                std::ptr::null_mut(),
                foreground_event_callback,
                0,
                0,
                HOOK_FLAGS,
            );
            if hook.is_null() {
                crate::logging::log_line("foreground tracker: SetWinEventHook failed");
                return;
            }
            // Seed with the current foreground so the very first menu use
            // already has a sane target.
            let seed = foreign_foreground();
            if seed != 0 {
                TRACKED_FOREGROUND.store(seed, std::sync::atomic::Ordering::Relaxed);
            }
            let mut msg: WinMsg = std::mem::zeroed();
            // Out-of-context WinEvent callbacks are delivered through this
            // thread's message queue; pumping is mandatory. No windows are
            // ever created here, so the loop only wakes for hook delivery.
            loop {
                let rc = GetMessageW(
                    &mut msg as *mut WinMsg as *mut c_void,
                    std::ptr::null_mut(),
                    0,
                    0,
                );
                if rc <= 0 {
                    break;
                }
            }
        })
        .map(|_| ())
        .unwrap_or_else(|err| {
            crate::logging::log_line(&format!("foreground tracker spawn failed: {err}"));
        });
}

/// The most recent foreground window that verifiably belonged to a user
/// application, or 0 when nothing was ever observed. May reference a window
/// that has since closed — callers must validate with `IsWindow`.
pub fn tracked_foreign_foreground() -> usize {
    TRACKED_FOREGROUND.load(std::sync::atomic::Ordering::Relaxed)
}

/// Query the tray icon's physical screen rectangle through the documented
/// shell API. `guid` is the registration GUID of our icon (the fixed product
/// GUID or the debug development override). Returns physical pixels.
pub fn tray_icon_rect(guid: Guid) -> Result<Rect, String> {
    let identifier = NotifyIconIdentifier {
        // Must be exactly 40 on x64 — see the struct's documentation.
        cb_size: std::mem::size_of::<NotifyIconIdentifier>() as u32,
        hwnd: std::ptr::null_mut(),
        uid: 0,
        guid_item: guid,
    };
    let mut rect = Rect::default();
    let hr = unsafe { Shell_NotifyIconGetRect(&identifier, &mut rect) };
    if hr == 0 {
        Ok(rect)
    } else {
        Err(format!(
            "Shell_NotifyIconGetRect failed with HRESULT 0x{hr:08x} (icon possibly in overflow or not yet registered)"
        ))
    }
}

/// Convert the fixed u128 tray identity into the Win32 GUID layout.
pub fn guid_from_u128(value: u128) -> Guid {
    let bytes = value.to_be_bytes();
    let mut text = String::with_capacity(36);
    for (index, byte) in bytes.iter().enumerate() {
        if matches!(index, 4 | 6 | 8 | 10) {
            text.push('-');
        }
        text.push_str(&format!("{byte:02x}"));
    }
    Guid::parse(&text).unwrap_or(Guid::BALANCED)
}

// ---------------------------------------------------------------------------
// Focus restoration after the native tray menu (defect D4)
// ---------------------------------------------------------------------------

/// Watch the menu lifecycle after a right-click on our tray icon and restore
/// keyboard focus when the menu closes. Runs on a short-lived thread, bounded
/// at ~30 seconds even in pathological cases. The pre-menu foreground window
/// is captured by the caller at click time.
pub fn watch_menu_and_restore_focus() {
    thread::Builder::new()
        .name("minibook-toolkit-menufocus".to_owned())
        .spawn(menu_focus_loop)
        .map(|_| ())
        .unwrap_or_else(|err| {
            crate::logging::log_line(&format!("menu focus watcher spawn failed: {err}"));
        });
}

fn menu_focus_loop() {
    let own_pid = std::process::id();
    let started = Instant::now();
    let mut popup_seen = false;

    // Phase 1 (up to 3 s): wait until the popup menu window appears. Escape
    // before the menu even opens degenerates to nothing-to-do.
    while started.elapsed() < Duration::from_secs(3) {
        if find_visible_popup(own_pid).is_some() {
            popup_seen = true;
            break;
        }
        thread::sleep(Duration::from_millis(40));
    }
    if !popup_seen {
        crate::logging::log_line("menu focus watcher: popup never appeared, nothing to restore");
        return;
    }

    // Phase 2 (bounded): wait until the popup disappears.
    while started.elapsed() < Duration::from_secs(30) {
        if find_visible_popup(own_pid).is_none() {
            break;
        }
        thread::sleep(Duration::from_millis(60));
    }

    // The menu has closed. Restore focus only when it is stranded where the
    // user never intended it: inside one of this process's windows (the
    // invisible tray message window — the original D4 measurement) or on one
    // of the shell's transient tray surfaces (the overflow flyout, which is
    // where focus lands when the icon lives in the overflow — the round-6
    // measurement). When the user clicked another application, focus already
    // moved there by their own action and is never ours to move.
    let foreground = unsafe { GetForegroundWindow() };
    if foreground.is_null() {
        crate::logging::log_line("menu focus watcher: menu closed, no foreground window at all");
        return;
    }
    let mut fg_pid = 0_u32;
    unsafe {
        GetWindowThreadProcessId(foreground, &mut fg_pid);
    }
    let stranded = fg_pid == own_pid || is_shell_tray_surface(foreground);
    if !stranded {
        crate::logging::log_line(&format!(
            "menu focus watcher: menu closed, focus already in foreign pid {fg_pid} — correct, untouched"
        ));
        return;
    }
    let target = tracked_foreign_foreground();
    if target == 0
        || target == foreground as usize
        || unsafe { IsWindow(target as *mut c_void) } == 0
    {
        crate::logging::log_line(&format!(
            "menu focus watcher: focus stranded but tracked target unusable (target={target}, fg={})",
            foreground as usize
        ));
        return;
    }
    let ok = unsafe { SetForegroundWindow(target as *mut c_void) };
    crate::logging::log_line(&format!(
        "tray menu closed; restored foreground to tracked user window (SetForegroundWindow rc={ok})"
    ));
}

/// Capture the current foreground window handle as a plain usize, or 0.
pub fn current_foreground() -> usize {
    unsafe { GetForegroundWindow() as usize }
}

/// Capture the current foreground window only when it belongs to a DIFFERENT
/// process — the user's actual application. Returns 0 when focus is already
/// inside one of our own windows.
///
/// Why this filter is load-bearing (round-6 measurement): the hover capture
/// runs on every mouse-move over the tray icon, including the moves that
/// happen while the click is in progress. By then the shell has already
/// pulled focus to our invisible tray message window, so an unfiltered
/// capture overwrites the genuine pre-menu foreground with our own window —
/// and the restore logic later concludes "focus is where it started" and
/// does nothing. Focus stranding reproduced exactly this way in validation.
pub fn foreign_foreground() -> usize {
    let foreground = unsafe { GetForegroundWindow() };
    if foreground.is_null() {
        return 0;
    }
    let mut pid = 0_u32;
    unsafe {
        GetWindowThreadProcessId(foreground, &mut pid);
    }
    if pid == std::process::id() {
        0
    } else {
        foreground as usize
    }
}

/// EnumWindows callback context: the target process id in, the found popup
/// window handle out. Lives on the caller's stack for the synchronous
/// enumeration, so no thread-safety concerns arise.
#[repr(C)]
struct PopupSearch {
    target_pid: u32,
    found: usize,
}

extern "system" fn popup_search_callback(hwnd: *mut c_void, lparam: isize) -> i32 {
    let search = unsafe { &mut *(lparam as *mut PopupSearch) };
    let mut window_pid = 0_u32;
    unsafe {
        GetWindowThreadProcessId(hwnd, &mut window_pid);
    }
    if window_pid != search.target_pid {
        return 1;
    }
    let mut class = [0_u16; 16];
    let len = unsafe { GetClassNameW(hwnd, class.as_mut_ptr(), class.len() as i32) };
    if len == 6 {
        // "#32768" as UTF-16 code units
        let want: [u16; 6] = [0x23, 0x33, 0x32, 0x37, 0x36, 0x38];
        if class[..6] == want && unsafe { IsWindowVisible(hwnd) } != 0 {
            search.found = hwnd as usize;
            return 0;
        }
    }
    1
}

/// Find a visible popup-menu window (`#32768`) owned by `pid`.
fn find_visible_popup(pid: u32) -> Option<usize> {
    let mut search = PopupSearch {
        target_pid: pid,
        found: 0,
    };
    unsafe {
        EnumWindows(popup_search_callback, &mut search as *mut PopupSearch as isize);
    }
    if search.found != 0 {
        Some(search.found)
    } else {
        None
    }
}

// ---------------------------------------------------------------------------
// Monitor work area in logical points (flyout/document anchoring)
// ---------------------------------------------------------------------------

/// The work area (desktop minus taskbar and docked bars) of the monitor
/// under `anchor_px` — physical-pixel coordinates in the virtual screen
/// space — converted to logical egui points at `monitor DPI/96 * zoom`.
/// Returns the logical rect and the scale factor used. `None` anchor means
/// the primary monitor (the origin point). `fallback_ppp` is used when the
/// monitor's own DPI cannot be queried. Negative origins are preserved —
/// secondary monitors legitimately live left of or above the primary.
pub(crate) fn work_area(
    anchor_px: Option<(f64, f64)>,
    fallback_ppp: f32,
    zoom: f32,
) -> Option<(egui::Rect, f32)> {
    use windows::Win32::Foundation::POINT;
    use windows::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MonitorFromPoint, MONITORINFO, MONITOR_DEFAULTTONEAREST,
    };
    use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};

    let (x, y) = anchor_px.unwrap_or((0.0, 0.0));
    let monitor = unsafe {
        MonitorFromPoint(
            POINT {
                x: x.round() as i32,
                y: y.round() as i32,
            },
            MONITOR_DEFAULTTONEAREST,
        )
    };
    if monitor.is_invalid() {
        return None;
    }
    let mut dpi_x = 0u32;
    let mut dpi_y = 0u32;
    let ppp = match unsafe {
        GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y)
    } {
        Ok(()) if dpi_x > 0 => (dpi_x as f32 / 96.0) * zoom.max(0.5),
        _ => fallback_ppp.max(0.5),
    };
    let mut info = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    if !unsafe { GetMonitorInfoW(monitor, &mut info) }.as_bool()
        || info.cbSize as usize != std::mem::size_of::<MONITORINFO>()
        || info.rcWork.right <= info.rcWork.left
        || info.rcWork.bottom <= info.rcWork.top
    {
        return None;
    }
    let work = info.rcWork;
    let rect = egui::Rect::from_min_max(
        egui::pos2(work.left as f32 / ppp, work.top as f32 / ppp),
        egui::pos2(work.right as f32 / ppp, work.bottom as f32 / ppp),
    );
    Some((rect, ppp))
}
