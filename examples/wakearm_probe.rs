//! Validation-only safety wake timer armer.
//!
//! Round-8 escalation tests intentionally make the machine hibernate. This
//! utility re-arms a short wake timer synchronously inside every suspend
//! broadcast and keeps waiting after every wake. That reproduces the validated
//! timer shape (arming inside the broadcast matters empirically) while never
//! initiating a power transition itself. Kill the process when a test ends.

use std::ffi::c_void;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::OnceLock;
use std::time::{SystemTime, UNIX_EPOCH};

type Handle = *mut c_void;
type HWND = Handle;
type HINSTANCE = Handle;
type LPCWSTR = *const u16;
type WPARAM = usize;
type LPARAM = isize;
type LRESULT = isize;

const WM_POWERBROADCAST: u32 = 0x0218;
const WM_DESTROY: u32 = 0x0002;
const PBT_APMSUSPEND: usize = 0x0004;
const INFINITE: u32 = 0xffff_ffff;

static TIMER_HANDLE: AtomicUsize = AtomicUsize::new(0);
static ARM_SECONDS: AtomicUsize = AtomicUsize::new(90);
static LOG_PATH: OnceLock<String> = OnceLock::new();

#[repr(C)]
struct Point {
    x: i32,
    y: i32,
}

#[repr(C)]
struct Msg {
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    time: u32,
    pt: Point,
}

#[repr(C)]
struct WndClassW {
    style: u32,
    lpfn_wnd_proc: Option<unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT>,
    cb_cls_extra: i32,
    cb_wnd_extra: i32,
    h_instance: HINSTANCE,
    h_icon: Handle,
    h_cursor: Handle,
    hbr_background: Handle,
    lpsz_menu_name: LPCWSTR,
    lpsz_class_name: LPCWSTR,
}

#[link(name = "kernel32")]
extern "system" {
    fn CreateWaitableTimerW(attrs: *const c_void, manual_reset: i32, name: *const u16) -> Handle;
    fn SetWaitableTimer(
        timer: Handle,
        due_time: *const i64,
        period: i32,
        completion_routine: *const c_void,
        completion_arg: *const c_void,
        resume: i32,
    ) -> i32;
    fn CancelWaitableTimer(timer: Handle) -> i32;
    fn WaitForSingleObject(handle: Handle, milliseconds: u32) -> u32;
    fn CloseHandle(handle: Handle) -> i32;
    fn GetLastError() -> u32;
}

#[link(name = "user32")]
extern "system" {
    fn RegisterClassW(class: *const WndClassW) -> u16;
    fn CreateWindowExW(
        ex_style: u32,
        class_name: LPCWSTR,
        window_name: LPCWSTR,
        style: u32,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
        parent: HWND,
        menu: Handle,
        instance: HINSTANCE,
        param: *mut c_void,
    ) -> HWND;
    fn GetModuleHandleW(module_name: LPCWSTR) -> HINSTANCE;
    fn DefWindowProcW(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT;
    fn GetMessageW(msg: *mut Msg, hwnd: HWND, filter_min: u32, filter_max: u32) -> i32;
    fn TranslateMessage(msg: *const Msg) -> i32;
    fn DispatchMessageW(msg: *const Msg) -> LRESULT;
    fn PostQuitMessage(exit_code: i32);
}

fn unix_seconds() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs() as i64)
        .unwrap_or(0)
}

fn filetime_at_unix(unix: i64) -> i64 {
    (unix + 11_644_473_600) * 10_000_000
}

fn append_log(path: &str, text: &str) {
    let line = format!("{} {text}\n", unix_seconds());
    use std::io::Write;
    if let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        let _ = file.write_all(line.as_bytes());
    }
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

fn arm_timer() -> Result<i64, String> {
    let timer = TIMER_HANDLE.load(Ordering::Relaxed) as Handle;
    if timer.is_null() {
        return Err("timer not created".to_owned());
    }
    let deadline = unix_seconds() + ARM_SECONDS.load(Ordering::Relaxed) as i64;
    let due = filetime_at_unix(deadline);
    let ok = unsafe {
        SetWaitableTimer(
            timer,
            &due,
            0,
            std::ptr::null(),
            std::ptr::null(),
            1,
        )
    };
    if ok == 0 {
        Err(format!("SetWaitableTimer win32={}", unsafe { GetLastError() }))
    } else {
        Ok(deadline)
    }
}

unsafe extern "system" fn window_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if message == WM_POWERBROADCAST && wparam == PBT_APMSUSPEND {
        let path = LOG_PATH.get().map(String::as_str).unwrap_or("wakearm-state.log");
        match arm_timer() {
            Ok(deadline) => append_log(path, &format!("suspend re-arm deadline={deadline}")),
            Err(err) => append_log(path, &format!("suspend re-arm failed {err}")),
        }
        return 1;
    }
    if message == WM_DESTROY {
        PostQuitMessage(0);
        return 0;
    }
    DefWindowProcW(hwnd, message, wparam, lparam)
}

fn main() {
    let mut args = std::env::args().skip(1);
    let Some(log_path) = args.next() else {
        eprintln!("usage: wakearm_probe <log-path> <seconds-after-suspend>");
        std::process::exit(2);
    };
    let seconds: usize = args
        .next()
        .as_deref()
        .unwrap_or("90")
        .parse()
        .unwrap_or(90);
    ARM_SECONDS.store(seconds, Ordering::Relaxed);
    let _ = LOG_PATH.set(log_path.clone());

    unsafe {
        let timer = CreateWaitableTimerW(std::ptr::null(), 0, std::ptr::null());
        if timer.is_null() {
            append_log(&log_path, &format!("create failed win32={}", GetLastError()));
            std::process::exit(3);
        }
        TIMER_HANDLE.store(timer as usize, Ordering::Relaxed);

        // Broadcast receiver thread. Like the product guardian, it must be a
        // hidden top-level window rather than HWND_MESSAGE.
        let log_for_thread = log_path.clone();
        std::thread::spawn(move || {
            let class_name = wide("PowerModeWakearmSafety");
            let window_name = wide("minibook-toolkit wakearm safety");
            let instance = GetModuleHandleW(std::ptr::null());
            let class = WndClassW {
                style: 0,
                lpfn_wnd_proc: Some(window_proc),
                cb_cls_extra: 0,
                cb_wnd_extra: 0,
                h_instance: instance,
                h_icon: std::ptr::null_mut(),
                h_cursor: std::ptr::null_mut(),
                hbr_background: std::ptr::null_mut(),
                lpsz_menu_name: std::ptr::null(),
                lpsz_class_name: class_name.as_ptr(),
            };
            if RegisterClassW(&class) == 0 {
                append_log(&log_for_thread, "RegisterClassW failed");
                return;
            }
            let hwnd = CreateWindowExW(
                0,
                class_name.as_ptr(),
                window_name.as_ptr(),
                0,
                0,
                0,
                0,
                0,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                instance,
                std::ptr::null_mut(),
            );
            if hwnd.is_null() {
                append_log(&log_for_thread, "CreateWindowExW failed");
                return;
            }
            append_log(&log_for_thread, "broadcast window ready");
            let mut msg: Msg = std::mem::zeroed();
            while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        });

        append_log(&log_path, &format!("waiting; will arm +{seconds}s inside suspend"));
        loop {
            let result = WaitForSingleObject(timer, INFINITE);
            append_log(&log_path, &format!("timer signaled result=0x{result:x}"));
            if result != 0 {
                break;
            }
            // The one-shot auto-reset timer is consumed. Cancel any stale
            // signaled state and keep waiting for the next suspend re-arm.
            CancelWaitableTimer(timer);
        }
        CloseHandle(timer);
    }
}
