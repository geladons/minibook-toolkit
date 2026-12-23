//! Validation-only safety wake timer armer.
//!
//! Round-8 escalation tests intentionally make the machine hibernate. This
//! small process-independent utility arms one absolute wake timer and waits
//! for it, guaranteeing that the test machine comes back even when the
//! guardian correctly re-hibernates without arming its own timer. It is not
//! product code and performs no power-state transition itself.

use std::ffi::c_void;
use std::time::{SystemTime, UNIX_EPOCH};

type Handle = *mut c_void;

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
    fn WaitForSingleObject(handle: Handle, milliseconds: u32) -> u32;
    fn CloseHandle(handle: Handle) -> i32;
    fn GetLastError() -> u32;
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

fn main() {
    let mut args = std::env::args().skip(1);
    let Some(log_path) = args.next() else {
        eprintln!("usage: wakearm_probe <log-path> <seconds-from-now>");
        std::process::exit(2);
    };
    let seconds: i64 = args
        .next()
        .as_deref()
        .unwrap_or("240")
        .parse()
        .unwrap_or(240);
    let deadline = unix_seconds() + seconds;
    unsafe {
        let timer = CreateWaitableTimerW(std::ptr::null(), 0, std::ptr::null());
        if timer.is_null() {
            append_log(&log_path, &format!("create failed win32={}", GetLastError()));
            std::process::exit(3);
        }
        let due = filetime_at_unix(deadline);
        if SetWaitableTimer(
            timer,
            &due,
            0,
            std::ptr::null(),
            std::ptr::null(),
            1,
        ) == 0
        {
            append_log(&log_path, &format!("arm failed win32={}", GetLastError()));
            CloseHandle(timer);
            std::process::exit(4);
        }
        append_log(&log_path, &format!("armed deadline={deadline}"));
        let result = WaitForSingleObject(timer, 0xffff_ffff);
        append_log(&log_path, &format!("wait result=0x{result:x}"));
        CloseHandle(timer);
    }
}
