//! Round-8 wake-timer experiment probe — NOT part of the product.
//!
//! Questions under test, in one controlled sleep cycle:
//!
//! 1. Does a hidden top-level window receive `PBT_APMSUSPEND` before S3 sleep?
//! 2. Can that notification synchronously (re)arm a waitable timer with an
//!    absolute UTC due time and `fResume=TRUE`?
//! 3. Does the machine actually wake from S3 when the timer becomes due?
//! 4. Which resume broadcasts arrive afterwards?
//!
//! Safety design: the timer is first armed as a fallback at +150 s. If (and
//! only if) the suspend broadcast arrives, the broadcast handler re-arms the
//! same timer to +90 s. Therefore a wake near 90 s proves the broadcast path;
//! a wake near 150 s proves only the pre-armed fallback; no wake means the
//! mechanism is unavailable on this machine/configuration. The probe writes
//! every fact append-only to its log file before sleeping, so the evidence
//! survives a lost connection.
//!
//! Usage:
//!   waketimer_probe.exe <log-path> [fast-seconds] [fallback-seconds]

#![cfg(windows)]

use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const WM_POWERBROADCAST: u32 = 0x0218;
const PBT_APMSUSPEND: usize = 0x0004;
const PBT_APMRESUMECRITICAL: usize = 0x0006;
const PBT_APMRESUMESUSPEND: usize = 0x0007;
const PBT_APMRESUMEAUTOMATIC: usize = 0x0012;
const PBT_POWERSETTINGCHANGE: usize = 0x8013;

const WAIT_OBJECT_0: u32 = 0;
const INFINITE: u32 = u32::MAX;

type Handle = *mut core::ffi::c_void;
type WndProc = unsafe extern "system" fn(Handle, u32, usize, isize) -> isize;

#[repr(C)]
struct WndClassExW {
    cb_size: u32,
    style: u32,
    lpfn_wnd_proc: WndProc,
    cb_cls_extra: i32,
    cb_wnd_extra: i32,
    h_instance: Handle,
    h_icon: Handle,
    h_cursor: Handle,
    hbr_background: Handle,
    lpsz_menu_name: *const u16,
    lpsz_class_name: *const u16,
    h_icon_sm: Handle,
}

#[repr(C)]
struct Msg {
    hwnd: Handle,
    message: u32,
    w_param: usize,
    l_param: isize,
    time: u32,
    pt: [i32; 2],
    l_private: u32,
}

#[repr(C)]
struct Luid {
    low_part: u32,
    high_part: i32,
}

#[repr(C)]
struct LuidAndAttributes {
    luid: Luid,
    attributes: u32,
}

#[repr(C)]
struct TokenPrivileges {
    privilege_count: u32,
    privileges: [LuidAndAttributes; 1],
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
        parent: Handle,
        menu: Handle,
        instance: Handle,
        param: *mut core::ffi::c_void,
    ) -> Handle;
    fn GetMessageW(msg: *mut core::ffi::c_void, hwnd: Handle, min: u32, max: u32) -> i32;
    fn TranslateMessage(msg: *const Msg) -> i32;
    fn DispatchMessageW(msg: *const Msg) -> isize;
    fn DefWindowProcW(hwnd: Handle, msg: u32, w: usize, l: isize) -> isize;
    fn GetModuleHandleW(name: *const u16) -> Handle;
    fn GetTickCount() -> u32;
}

#[link(name = "kernel32")]
extern "system" {
    fn CreateWaitableTimerW(attrs: *const core::ffi::c_void, manual_reset: i32, name: *const u16) -> Handle;
    fn SetWaitableTimer(
        timer: Handle,
        due_time: *const i64,
        period: i32,
        completion_routine: *const core::ffi::c_void,
        completion_arg: *const core::ffi::c_void,
        resume: i32,
    ) -> i32;
    fn WaitForSingleObject(handle: Handle, milliseconds: u32) -> u32;
    fn CloseHandle(handle: Handle) -> i32;
    fn GetLastError() -> u32;
    fn GetCurrentProcess() -> Handle;
    fn LoadLibraryA(name: *const core::ffi::c_char) -> Handle;
    fn GetProcAddress(module: Handle, name: *const core::ffi::c_char) -> *mut core::ffi::c_void;
}

type SetSuspendStateFn = unsafe extern "system" fn(i32, i32, i32) -> i32;

/// powrprof has no import library in the GNU toolchain's self-contained
/// linker set (measured while building this probe: `ld: cannot find
/// -lpowrprof`). Resolve the documented export at runtime exactly like the
/// product's backend does.
fn set_suspend_state(hibernate: i32, force: i32, wake_events_disabled: i32) -> Result<i32, String> {
    static API: std::sync::OnceLock<Result<SetSuspendStateFn, String>> = std::sync::OnceLock::new();
    let resolved = API.get_or_init(|| unsafe {
        let module = LoadLibraryA(b"powrprof.dll\0".as_ptr().cast());
        if module.is_null() {
            return Err(format!("LoadLibraryA(powrprof.dll) win32={}", GetLastError()));
        }
        let raw = GetProcAddress(module, b"SetSuspendState\0".as_ptr().cast());
        if raw.is_null() {
            return Err(format!("GetProcAddress(SetSuspendState) win32={}", GetLastError()));
        }
        Ok(std::mem::transmute::<*mut core::ffi::c_void, SetSuspendStateFn>(raw))
    });
    match resolved {
        Ok(api) => Ok(unsafe { api(hibernate, force, wake_events_disabled) }),
        Err(err) => Err(err.clone()),
    }
}

#[link(name = "advapi32")]
extern "system" {
    fn OpenProcessToken(process: Handle, desired_access: u32, token: *mut Handle) -> i32;
    fn LookupPrivilegeValueW(system_name: *const u16, name: *const u16, luid: *mut Luid) -> i32;
    fn AdjustTokenPrivileges(
        token: Handle,
        disable_all: i32,
        new_state: *const TokenPrivileges,
        buffer_length: u32,
        previous_state: *mut core::ffi::c_void,
        return_length: *mut u32,
    ) -> i32;
}

#[link(name = "ntdll")]
extern "system" {
    fn NtPowerInformation(
        level: u32,
        input: *const core::ffi::c_void,
        input_len: u32,
        output: *mut core::ffi::c_void,
        output_len: u32,
    ) -> i32;
}

struct WindowParams {
    log_path: PathBuf,
    timer: usize,
    fast_seconds: u64,
}

thread_local! {
    static WINDOW_PARAMS: core::cell::Cell<Option<*const WindowParams>> = const { core::cell::Cell::new(None) };
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn filetime_at_unix(unix: u64) -> i64 {
    // FILETIME ticks are 100 ns since 1601-01-01 UTC. The waitable-timer
    // absolute form uses this exact representation. The 11644473600 second
    // delta is the documented Unix/Windows epoch difference.
    ((unix + 11_644_473_600) * 10_000_000) as i64
}

fn append_log(path: &Path, text: &str) {
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let line = format!(
        "{} tick={} {}\n",
        unix_now(),
        unsafe { GetTickCount() },
        text
    );
    if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(path) {
        let _ = file.write_all(line.as_bytes());
        let _ = file.flush();
    }
}

fn battery_line() -> String {
    unsafe {
        let mut buffer = [0u8; 32];
        let status = NtPowerInformation(
            5, // SystemBatteryState
            core::ptr::null(),
            0,
            buffer.as_mut_ptr().cast(),
            buffer.len() as u32,
        );
        if status != 0 {
            return format!("battery NTSTATUS=0x{status:08X}");
        }
        let maxcap = u32::from_le_bytes(buffer[8..12].try_into().unwrap_or([0; 4]));
        let remain = u32::from_le_bytes(buffer[12..16].try_into().unwrap_or([0; 4]));
        let rate = i32::from_le_bytes(buffer[16..20].try_into().unwrap_or([0; 4]));
        let est = u32::from_le_bytes(buffer[20..24].try_into().unwrap_or([0; 4]));
        format!(
            "battery ac={} present={} charging={} discharging={} cap={}/{}mWh rate={}mW est={}s",
            buffer[0], buffer[1], buffer[2], buffer[3], remain, maxcap, rate, est
        )
    }
}

fn set_timer_absolute(timer: Handle, unix_deadline: u64) -> Result<(), u32> {
    let due = filetime_at_unix(unix_deadline);
    let ok = unsafe {
        SetWaitableTimer(
            timer,
            &due,
            0,
            core::ptr::null(),
            core::ptr::null(),
            1, // fResume=TRUE: documented wake request for S3/S4
        )
    };
    if ok == 0 {
        Err(unsafe { GetLastError() })
    } else {
        Ok(())
    }
}

fn broadcast_name(w: usize) -> &'static str {
    match w {
        PBT_APMSUSPEND => "PBT_APMSUSPEND",
        PBT_APMRESUMECRITICAL => "PBT_APMRESUMECRITICAL",
        PBT_APMRESUMESUSPEND => "PBT_APMRESUMESUSPEND",
        PBT_APMRESUMEAUTOMATIC => "PBT_APMRESUMEAUTOMATIC",
        PBT_POWERSETTINGCHANGE => "PBT_POWERSETTINGCHANGE",
        _ => "other-power-broadcast",
    }
}

unsafe extern "system" fn wnd_proc(hwnd: Handle, msg: u32, w: usize, l: isize) -> isize {
    if msg == WM_POWERBROADCAST {
        if let Some(params) = WINDOW_PARAMS.with(|cell| cell.get()) {
            let params = &*params;
            append_log(
                &params.log_path,
                &format!("broadcast {} w=0x{w:X} l=0x{l:X} {}", broadcast_name(w), battery_line()),
            );
            if w == PBT_APMSUSPEND {
                // This is the production-critical question: the power manager
                // gives applications only a very short suspend-notification
                // window, so the guardian cannot defer arming to the egui UI
                // thread. Rearm immediately inside the broadcast handler.
                let deadline = unix_now() + params.fast_seconds;
                match set_timer_absolute(params.timer as Handle, deadline) {
                    Ok(()) => append_log(
                        &params.log_path,
                        &format!("suspend-handler re-armed wake timer for unix={deadline} (+{}s)", params.fast_seconds),
                    ),
                    Err(err) => append_log(
                        &params.log_path,
                        &format!("suspend-handler timer re-arm FAILED win32={err}"),
                    ),
                }
            }
        }
    }
    DefWindowProcW(hwnd, msg, w, l)
}

fn spawn_broadcast_window(
    log_path: PathBuf,
    timer: Handle,
    fast_seconds: u64,
) -> mpsc::Receiver<&'static str> {
    let (tx, rx) = mpsc::channel();
    // Win32 handles are process-wide synchronization objects and may legally
    // be used from any thread. `std::thread` cannot know that about a raw
    // pointer, so cross the spawn boundary as a usize and cast back inside.
    let timer_bits = timer as usize;
    std::thread::spawn(move || unsafe {
        let params = Box::leak(Box::new(WindowParams {
            log_path,
            timer: timer_bits,
            fast_seconds,
        }));
        WINDOW_PARAMS.with(|cell| cell.set(Some(params as *const WindowParams)));
        let class_name: Vec<u16> = "minibook-toolkit-waketimer-probe\0".encode_utf16().collect();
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
            append_log(&params.log_path, "RegisterClassExW failed");
            let _ = tx.send("register-class-failed");
            return;
        }
        // IMPORTANT: parent is null, not HWND_MESSAGE. WM_POWERBROADCAST is
        // broadcast to top-level windows; message-only windows are excluded
        // from broadcasts. The window is never shown, so it has no visual or
        // taskbar presence, but it remains a top-level broadcast recipient.
        let hwnd = CreateWindowExW(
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
        if hwnd.is_null() {
            append_log(&params.log_path, "hidden top-level window creation failed");
            let _ = tx.send("create-window-failed");
            return;
        }
        append_log(&params.log_path, "hidden top-level broadcast window ready");
        let _ = tx.send("ready");
        let mut msg: Msg = core::mem::zeroed();
        let msg_ptr = &mut msg as *mut Msg as *mut core::ffi::c_void;
        while GetMessageW(msg_ptr, core::ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    });
    rx
}

fn wide_null(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

fn enable_shutdown_privilege() -> Result<(), String> {
    unsafe {
        let mut token = core::ptr::null_mut();
        // TOKEN_ADJUST_PRIVILEGES | TOKEN_QUERY
        if OpenProcessToken(GetCurrentProcess(), 0x0020 | 0x0008, &mut token) == 0 {
            return Err(format!("OpenProcessToken win32={}", GetLastError()));
        }
        let name = wide_null("SeShutdownPrivilege");
        let mut luid = Luid {
            low_part: 0,
            high_part: 0,
        };
        if LookupPrivilegeValueW(core::ptr::null(), name.as_ptr(), &mut luid) == 0 {
            let err = GetLastError();
            CloseHandle(token);
            return Err(format!("LookupPrivilegeValueW win32={err}"));
        }
        let privileges = TokenPrivileges {
            privilege_count: 1,
            privileges: [LuidAndAttributes {
                luid,
                attributes: 0x0000_0002, // SE_PRIVILEGE_ENABLED
            }],
        };
        if AdjustTokenPrivileges(
            token,
            0,
            &privileges,
            0,
            core::ptr::null_mut(),
            core::ptr::null_mut(),
        ) == 0
        {
            let err = GetLastError();
            CloseHandle(token);
            return Err(format!("AdjustTokenPrivileges win32={err}"));
        }
        let adjust_error = GetLastError();
        CloseHandle(token);
        if adjust_error == 0 {
            Ok(())
        } else {
            Err(format!("AdjustTokenPrivileges not fully assigned win32={adjust_error}"))
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let log_path = args
        .get(1)
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("waketimer-probe.log"));
    let fast_seconds = args
        .get(2)
        .and_then(|value| value.parse::<u64>().ok())
        .unwrap_or(90);
    let fallback_seconds = args
        .get(3)
        .and_then(|value| value.parse::<u64>().ok())
        .unwrap_or(fast_seconds + 60);
    let hibernate = args
        .get(4)
        .and_then(|value| value.parse::<i32>().ok())
        .unwrap_or(0);

    append_log(&log_path, &format!("waketimer probe start fast={fast_seconds}s fallback={fallback_seconds}s hibernate={hibernate}"));
    append_log(&log_path, &battery_line());
    match enable_shutdown_privilege() {
        Ok(()) => append_log(&log_path, "SeShutdownPrivilege enabled in process token"),
        Err(err) => append_log(&log_path, &format!("SeShutdownPrivilege setup failed: {err}")),
    }

    let timer = unsafe { CreateWaitableTimerW(core::ptr::null(), 0, core::ptr::null()) };
    if timer.is_null() {
        append_log(&log_path, "CreateWaitableTimerW failed");
        std::process::exit(2);
    }

    let ready = spawn_broadcast_window(log_path.clone(), timer, fast_seconds);
    match ready.recv_timeout(Duration::from_secs(3)) {
        Ok("ready") => {}
        other => append_log(&log_path, &format!("broadcast window readiness problem: {other:?}")),
    }

    let fallback_deadline = unix_now() + fallback_seconds;
    match set_timer_absolute(timer, fallback_deadline) {
        Ok(()) => append_log(&log_path, &format!("fallback timer armed for unix={fallback_deadline} (+{fallback_seconds}s)")),
        Err(err) => append_log(&log_path, &format!("fallback timer arm FAILED win32={err}")),
    }

    std::thread::sleep(Duration::from_secs(2));
    append_log(
        &log_path,
        &format!(
            "calling SetSuspendState({})",
            if hibernate != 0 { "hibernate" } else { "sleep" }
        ),
    );
    match set_suspend_state(hibernate, 0, 0) {
        Ok(sleep_result) => append_log(
            &log_path,
            &format!(
                "SetSuspendState returned={} win32={} {}",
                sleep_result,
                unsafe { GetLastError() },
                battery_line()
            ),
        ),
        Err(err) => append_log(&log_path, &format!("SetSuspendState resolution failed: {err}")),
    }

    let wait = unsafe { WaitForSingleObject(timer, INFINITE) };
    append_log(
        &log_path,
        &format!(
            "timer wait result=0x{wait:X} expected_object=0x{WAIT_OBJECT_0:X} {}",
            battery_line()
        ),
    );
    unsafe {
        CloseHandle(timer);
    }
    append_log(&log_path, "waketimer probe finished");
}
