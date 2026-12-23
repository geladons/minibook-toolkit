//! Hidden-window power-broadcast monitor used by the sleep/battery guardian.
//!
//! The initial responsibility is precise live measurement: append one journal
//! record when Windows reports suspend entry and one matching record when the
//! process resumes. Auto-hibernate escalation builds on the same thread, but
//! the measurement path is intentionally independent so a future escalation
//! bug cannot invalidate the basic forensic timeline.
//!
//! Architectural constraint measured on the validation machine: unlike the
//! lid monitor, suspend/resume broadcasts do **not** reach a message-only
//! (`HWND_MESSAGE`) window. This module therefore creates a zero-size hidden
//! top-level window. It never appears, owns no taskbar entry, and handles only
//! power broadcasts.

use std::path::PathBuf;
use std::sync::mpsc::Sender;
use std::sync::OnceLock;

/// UI-visible monitor notification. Escalation-specific decisions are added
/// in later variants; keep measurement notifications small and truthful.
#[derive(Debug, Clone)]
pub enum SleepMonitorEvent {
    SuspendRecorded {
        session_id: String,
        observed_unix_ms: i64,
    },
    ResumeRecorded {
        session_id: String,
        observed_unix_ms: i64,
        automatic: bool,
    },
    Warning(String),
}

#[cfg(windows)]
mod imp {
    use super::*;
    use std::cell::RefCell;
    use std::ffi::c_void;
    use std::mem::{size_of, zeroed};
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};

    use crate::logging::log_line;
    use crate::sleepjournal::{append_record_to_path, BatteryEndpoint, SleepJournalRecord};
    use crate::sysmon;

    const WM_POWERBROADCAST: u32 = 0x0218;
    const WM_DESTROY: u32 = 0x0002;
    const PBT_APMSUSPEND: usize = 0x0004;
    const PBT_APMRESUMECRITICAL: usize = 0x0006;
    const PBT_APMRESUMESUSPEND: usize = 0x0007;
    const PBT_APMRESUMEAUTOMATIC: usize = 0x0012;

    type HWND = *mut c_void;
    type HINSTANCE = *mut c_void;
    type HMENU = *mut c_void;
    type HICON = *mut c_void;
    type HCURSOR = *mut c_void;
    type HBRUSH = *mut c_void;
    type LPCWSTR = *const u16;
    type WPARAM = usize;
    type LPARAM = isize;
    type LRESULT = isize;

    #[repr(C)]
    struct POINT {
        x: i32,
        y: i32,
    }

    #[repr(C)]
    struct MSG {
        hwnd: HWND,
        message: u32,
        wparam: WPARAM,
        lparam: LPARAM,
        time: u32,
        pt: POINT,
    }

    #[repr(C)]
    struct WNDCLASSW {
        style: u32,
        lpfn_wnd_proc: Option<
            unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT,
        >,
        cb_cls_extra: i32,
        cb_wnd_extra: i32,
        h_instance: HINSTANCE,
        h_icon: HICON,
        h_cursor: HCURSOR,
        hbr_background: HBRUSH,
        lpsz_menu_name: LPCWSTR,
        lpsz_class_name: LPCWSTR,
    }

    // The lid monitor declares the same three message-pump imports using its
    // private ABI-equivalent message type. Centralizing all legacy user32 FFI
    // would touch unrelated round-7 code, so keep this module's documented
    // signatures local and explicitly suppress the nominal-type clash.
    #[allow(clashing_extern_declarations)]
    #[link(name = "user32")]
    extern "system" {
        fn RegisterClassW(class: *const WNDCLASSW) -> u16;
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
            menu: HMENU,
            instance: HINSTANCE,
            param: *mut c_void,
        ) -> HWND;
        fn DestroyWindow(hwnd: HWND) -> i32;
        fn GetModuleHandleW(module_name: LPCWSTR) -> HINSTANCE;
        fn DefWindowProcW(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT;
        fn GetMessageW(msg: *mut MSG, hwnd: HWND, filter_min: u32, filter_max: u32) -> i32;
        fn TranslateMessage(msg: *const MSG) -> i32;
        fn DispatchMessageW(msg: *const MSG) -> LRESULT;
        fn PostQuitMessage(exit_code: i32);
    }

    static SESSION_COUNTER: AtomicU64 = AtomicU64::new(1);

    struct LiveSleepSession {
        session_id: String,
    }

    struct MonitorRuntime {
        journal_path: PathBuf,
        tx: Sender<SleepMonitorEvent>,
        egui_ctx: eframe::egui::Context,
        current_session: Option<LiveSleepSession>,
    }

    impl MonitorRuntime {
        fn notify(&self, event: SleepMonitorEvent) {
            let _ = self.tx.send(event);
            self.egui_ctx.request_repaint();
        }

        fn warn(&self, message: String) {
            log_line(&format!("sleepmonitor warning: {message}"));
            self.notify(SleepMonitorEvent::Warning(message));
        }

        fn append(&self, record: SleepJournalRecord, context: &'static str) {
            if let Err(err) = append_record_to_path(&self.journal_path, &record) {
                self.warn(format!("{context} journal append failed: {err}"));
            }
        }
    }

    thread_local! {
        static RUNTIME: RefCell<Option<MonitorRuntime>> = const { RefCell::new(None) };
    }

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn unix_time_ms() -> i64 {
        match SystemTime::now().duration_since(UNIX_EPOCH) {
            Ok(duration) => duration.as_millis() as i64,
            Err(_) => 0,
        }
    }

    fn endpoint_from_live_battery() -> Option<BatteryEndpoint> {
        let battery = sysmon::read_battery()?;
        BatteryEndpoint::from_status(&battery)
    }

    fn handle_suspend(runtime: &mut MonitorRuntime) {
        let now = unix_time_ms();
        let ordinal = SESSION_COUNTER.fetch_add(1, Ordering::Relaxed);
        let session_id = format!(
            "live-{}-{now}-{ordinal}",
            std::process::id()
        );
        let record = SleepJournalRecord::sleep_enter(
            session_id.clone(),
            now,
            endpoint_from_live_battery(),
        );
        runtime.append(record, "suspend-entry");
        runtime.current_session = Some(LiveSleepSession {
            session_id: session_id.clone(),
        });
        runtime.notify(SleepMonitorEvent::SuspendRecorded {
            session_id,
            observed_unix_ms: now,
        });
    }

    fn handle_resume(runtime: &mut MonitorRuntime, automatic: bool) {
        let now = unix_time_ms();
        let Some(session) = runtime.current_session.take() else {
            // The process may have been started after the suspend broadcast or
            // an earlier append path may have failed before state was stored.
            // Do not fabricate a paired endpoint; event-log import supplies the
            // session instead.
            return;
        };
        let record = SleepJournalRecord::sleep_exit(
            session.session_id.clone(),
            now,
            endpoint_from_live_battery(),
            Some(automatic),
        );
        runtime.append(record, "suspend-exit");
        runtime.notify(SleepMonitorEvent::ResumeRecorded {
            session_id: session.session_id,
            observed_unix_ms: now,
            automatic,
        });
    }

    fn handle_power_broadcast(runtime: &mut MonitorRuntime, wparam: WPARAM) {
        match wparam {
            PBT_APMSUSPEND => handle_suspend(runtime),
            PBT_APMRESUMEAUTOMATIC => handle_resume(runtime, true),
            PBT_APMRESUMESUSPEND | PBT_APMRESUMECRITICAL => handle_resume(runtime, false),
            _ => {}
        }
    }

    unsafe extern "system" fn window_proc(
        hwnd: HWND,
        message: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        match message {
            WM_POWERBROADCAST => {
                RUNTIME.with(|slot| {
                    if let Some(runtime) = slot.borrow_mut().as_mut() {
                        handle_power_broadcast(runtime, wparam);
                    }
                });
                1
            }
            WM_DESTROY => {
                PostQuitMessage(0);
                0
            }
            _ => DefWindowProcW(hwnd, message, wparam, lparam),
        }
    }

    fn monitor_thread(journal_path: PathBuf, tx: Sender<SleepMonitorEvent>, egui_ctx: eframe::egui::Context) {
        unsafe {
            let class_name = wide("PowerModeSleepBroadcastMonitor");
            let window_name = wide("power-mode sleep broadcast monitor");
            let instance = GetModuleHandleW(std::ptr::null());
            let class = WNDCLASSW {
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
                log_line("sleepmonitor RegisterClassW failed");
                return;
            }
            // A top-level hidden window is required. HWND_MESSAGE was measured
            // not to receive suspend/resume broadcasts on the validation host.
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
                log_line("sleepmonitor CreateWindowExW failed");
                return;
            }
            RUNTIME.with(|slot| {
                *slot.borrow_mut() = Some(MonitorRuntime {
                    journal_path,
                    tx,
                    egui_ctx,
                    current_session: None,
                });
            });
            log_line(&format!("sleep broadcast monitor ready hwnd={hwnd:p}"));

            let mut msg: MSG = zeroed();
            loop {
                let status = GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0);
                if status == 0 || status == -1 {
                    break;
                }
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            let _ = DestroyWindow(hwnd);
        }
        log_line("sleep broadcast monitor exited");
    }

    pub(super) fn spawn_inner(
        journal_path: PathBuf,
        tx: Sender<SleepMonitorEvent>,
        egui_ctx: eframe::egui::Context,
    ) {
        if let Err(err) = std::thread::Builder::new()
            .name("sleep-broadcast-monitor".to_owned())
            .spawn(move || monitor_thread(journal_path, tx, egui_ctx))
        {
            log_line(&format!("failed to spawn sleep broadcast monitor: {err}"));
        }
    }

    // Silence dead-code lint for fields retained in the standard message shape.
    #[allow(dead_code)]
    fn _message_layout_probe(msg: &MSG) -> (HWND, isize) {
        (msg.hwnd, msg.lparam)
    }

    #[allow(dead_code)]
    fn _size_probe() -> usize {
        size_of::<WNDCLASSW>()
    }
}

/// Start the monitor once per process. Cheap no-op on non-Windows targets.
pub fn spawn(journal_path: PathBuf, tx: Sender<SleepMonitorEvent>, egui_ctx: eframe::egui::Context) {
    static STARTED: OnceLock<()> = OnceLock::new();
    if STARTED.set(()).is_err() {
        return;
    }

    #[cfg(windows)]
    imp::spawn_inner(journal_path, tx, egui_ctx);

    #[cfg(not(windows))]
    {
        let _ = (journal_path, tx, egui_ctx);
    }
}


