//! System power-state watcher (round 6, validation defect D1).
//!
//! Independent validation proved that rounds 1-5 never noticed an external
//! power-scheme change: after `powercfg /setactive` outside the app the tray
//! kept showing the last internally chosen mode for 7+ seconds (in reality:
//! forever), including the hybrid state "scheme Max but energy saver/overlay
//! still from Eco".
//!
//! This module implements honest tracking. A dedicated long-lived thread
//! watches the documented registry value
//! `HKLM\SYSTEM\CurrentControlSet\Control\Power\User\PowerSchemes\
//! ActivePowerScheme` with the documented `RegNotifyChangeKeyValue` API —
//! the value is written by the power service on every scheme activation, a
//! fact the round-2 latency harness already relied upon. The wait uses a
//! 2-second timeout as a fallback poll, so even a silently broken
//! notification path degrades to a bounded 2 s detection latency instead of
//! blindness. Cost when idle: one in-process FFI read per two seconds, no
//! subprocesses, no egui repaints unless something actually changed — the
//! zero-idle-CPU invariant is preserved because no frames are generated.
//!
//! The same loop also tracks the kernel energy-saver effective state and the
//! effective power-overlay (both cheap in-process reads) so the panel can
//! display the effective — not merely configured — system state (defect D9).
//!
//! `PowerSettingRegisterNotification(GUID_POWERSCHEME_PERSONALITY)` was
//! considered first (it is the spec's primary suggestion) but requires a
//! window-handle/message-loop integration inside winit's hidden windows,
//! which is fragile across eframe versions; the registry notification is
//! equally documented, needs no window, and covers the same event.

use std::sync::mpsc;
use std::thread;
use std::time::Duration;

/// One observed truth about the machine, sent only on change.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WatchEvent {
    /// The active legacy power scheme GUID (lowercase) changed — or was
    /// observed for the first time after watcher startup.
    ActiveScheme(String),
    /// Kernel-effective energy-saver engagement changed (Some(on/off)) or the
    /// read channel appeared/disappeared (None).
    EnergySaver(Option<bool>),
    /// The effective power overlay GUID changed. `None` means the readback
    /// failed or the platform has no overlay concept.
    EffectiveOverlay(Option<String>),
    /// The configuration file's (mtime, length) stamp changed on disk.
    /// Round-6 validation measured that purely event-driven egui frames mean
    /// a hidden app performs no passes at all, so config edits made while
    /// the widget was hidden were never noticed until unrelated activity;
    /// this event carries the detection into the watcher where the 2 s
    /// cadence already exists. The app still distinguishes self-writes from
    /// foreign edits via its own stamp bookkeeping.
    ConfigEdit,
}

/// Spawn the watcher thread. Never blocks the UI; events are pushed into the
/// channel and the egui context is nudged so the app processes them promptly.
/// The thread lives for the process lifetime; it is a pure observer with no
/// shutdown ordering requirements. `config_path` is stat-polled once per
/// loop iteration (one in-process syscall per two seconds — no frames are
/// generated unless something actually changed, so the zero-idle invariant
/// is preserved).
#[cfg(windows)]
pub fn spawn(
    tx: mpsc::Sender<WatchEvent>,
    egui_ctx: eframe::egui::Context,
    config_path: Option<std::path::PathBuf>,
) {
    thread::Builder::new()
        .name("minibook-toolkit-watcher".to_owned())
        .spawn(move || watch_loop(tx, egui_ctx, config_path))
        .map(|_| ())
        .unwrap_or_else(|err| {
            crate::logging::log_line(&format!("watcher thread spawn failed: {err}"));
        });
}

/// Non-Windows platforms have no legacy-scheme surface to watch; the Linux
/// backend reads exact state on demand. The configuration file, however, is
/// platform-neutral: the live-reload contract (settings must coexist with
/// hand-edited TOML) applies on Linux exactly as on Windows, so a reduced
/// config-only loop runs there.
#[cfg(not(windows))]
pub fn spawn(
    tx: mpsc::Sender<WatchEvent>,
    egui_ctx: eframe::egui::Context,
    config_path: Option<std::path::PathBuf>,
) {
    thread::Builder::new()
        .name("minibook-toolkit-watcher".to_owned())
        .spawn(move || {
            let mut last_config_stamp = config_path.as_deref().and_then(file_stamp);
            loop {
                thread::sleep(Duration::from_millis(2000));
                if let Some(path) = config_path.as_deref() {
                    let stamp = file_stamp(path);
                    if stamp != last_config_stamp {
                        last_config_stamp = stamp;
                        if tx.send(WatchEvent::ConfigEdit).is_err() {
                            return;
                        }
                        egui_ctx.request_repaint();
                    }
                }
            }
        })
        .map(|_| ())
        .unwrap_or_else(|err| {
            crate::logging::log_line(&format!("watcher thread spawn failed: {err}"));
        });
}

/// Modification stamp of a file for change detection: (mtime, len) is enough
/// for an editor-style rewrite and cheap to read.
fn file_stamp(path: &std::path::Path) -> Option<(std::time::SystemTime, u64)> {
    let meta = std::fs::metadata(path).ok()?;
    let modified = meta.modified().ok()?;
    Some((modified, meta.len()))
}

#[cfg(windows)]
fn watch_loop(
    tx: mpsc::Sender<WatchEvent>,
    egui_ctx: eframe::egui::Context,
    config_path: Option<std::path::PathBuf>,
) {
    use crate::backend::powrprof;

    let mut last_scheme: Option<String> = None;
    let mut last_es: Option<Option<bool>> = None;
    let mut last_overlay: Option<Option<String>> = None;
    // Baseline before the loop so startup itself is not reported as an edit.
    let mut last_config_stamp = config_path.as_deref().and_then(file_stamp);

    let mut notify = match SchemeNotify::open() {
        Ok(notify) => Some(notify),
        Err(err) => {
            crate::logging::log_line(&format!(
                "registry scheme notification unavailable ({err}); falling back to 2 s polling"
            ));
            None
        }
    };

    loop {
        let mut notification_broken = false;
        if let Some(handle) = notify.as_mut() {
            if let Err(err) = handle.arm_and_wait(Duration::from_millis(2000)) {
                crate::logging::log_line(&format!(
                    "scheme notification failed ({err}); switching to 2 s polling"
                ));
                notification_broken = true;
            }
        } else {
            thread::sleep(Duration::from_millis(2000));
        }
        if notification_broken {
            notify = None;
            thread::sleep(Duration::from_millis(2000));
        }

        let mut dirty = false;

        if let Ok(guid) = powrprof::get_active_scheme() {
            let guid = guid.to_string();
            if last_scheme.as_deref() != Some(guid.as_str()) {
                last_scheme = Some(guid.clone());
                if tx.send(WatchEvent::ActiveScheme(guid)).is_err() {
                    return;
                }
                dirty = true;
            }
        }

        #[cfg(windows)]
        {
            let es = crate::energysaver::read_state().effective_on();
            if last_es != Some(es) {
                last_es = Some(es);
                if tx.send(WatchEvent::EnergySaver(es)).is_err() {
                    return;
                }
                dirty = true;
            }
        }

        let overlay = powrprof::get_effective_overlay()
            .ok()
            .map(|guid| guid.to_string());
        if last_overlay != Some(overlay.clone()) {
            last_overlay = Some(overlay.clone());
            if tx.send(WatchEvent::EffectiveOverlay(overlay)).is_err() {
                return;
            }
            dirty = true;
        }

        if let Some(path) = config_path.as_deref() {
            let stamp = file_stamp(path);
            if stamp != last_config_stamp {
                last_config_stamp = stamp;
                if tx.send(WatchEvent::ConfigEdit).is_err() {
                    return;
                }
                dirty = true;
            }
        }

        if dirty {
            egui_ctx.request_repaint();
        }
    }
}

// ---------------------------------------------------------------------------
// Win32 registry-change notification plumbing (documented advapi32 API).
// ---------------------------------------------------------------------------

#[cfg(windows)]
mod ffi {
    use core::ffi::{c_char, c_void};

    #[link(name = "advapi32")]
    extern "system" {
        pub fn RegOpenKeyExA(
            hkey: usize,
            sub_key: *const c_char,
            options: u32,
            sam: u32,
            result: *mut usize,
        ) -> i32;
        pub fn RegNotifyChangeKeyValue(
            hkey: usize,
            watch_subtree: i32,
            notify_filter: u32,
            event: *mut c_void,
            asynchronous: i32,
        ) -> i32;
        pub fn RegCloseKey(hkey: usize) -> i32;
    }

    #[link(name = "kernel32")]
    extern "system" {
        pub fn CreateEventW(
            attributes: *mut c_void,
            manual_reset: i32,
            initial_state: i32,
            name: *const u16,
        ) -> *mut c_void;
        pub fn WaitForSingleObject(handle: *mut c_void, milliseconds: u32) -> u32;
        pub fn CloseHandle(handle: *mut c_void) -> i32;
    }
}

#[cfg(windows)]
const HKEY_LOCAL_MACHINE: usize = 0x8000_0002;
#[cfg(windows)]
const KEY_NOTIFY: u32 = 0x0010;
#[cfg(windows)]
const KEY_READ: u32 = 0x0002_0019;
#[cfg(windows)]
const REG_NOTIFY_CHANGE_LAST_SET: u32 = 0x0000_0004;

/// RAII wrapper around one registry-key notification registration cycle:
/// open key + manual-reset event, re-armed per wait. All API surface is
/// documented Win32.
#[cfg(windows)]
struct SchemeNotify {
    key: usize,
    event: *mut core::ffi::c_void,
}

#[cfg(windows)]
impl SchemeNotify {
    fn open() -> Result<Self, String> {
        let mut key = 0_usize;
        let rc = unsafe {
            ffi::RegOpenKeyExA(
                HKEY_LOCAL_MACHINE,
                b"SYSTEM\\CurrentControlSet\\Control\\Power\\User\\PowerSchemes\0"
                    .as_ptr()
                    .cast(),
                0,
                KEY_READ | KEY_NOTIFY,
                &mut key,
            )
        };
        if rc != 0 {
            return Err(format!("RegOpenKeyExA failed with error {rc}"));
        }
        let event = unsafe { ffi::CreateEventW(std::ptr::null_mut(), 1, 0, std::ptr::null()) };
        if event.is_null() {
            unsafe {
                ffi::RegCloseKey(key);
            }
            return Err("CreateEventW failed".to_owned());
        }
        Ok(Self { key, event })
    }

    /// Arm the notification and wait for it or the timeout. The event is
    /// manual-reset; re-arming each cycle is the documented pattern. Returns
    /// Ok(()) whether the wait ended on the event or on timeout — the caller
    /// re-reads the state either way, so a spurious wake is harmless.
    fn arm_and_wait(&mut self, timeout: Duration) -> Result<(), String> {
        let rc = unsafe {
            ffi::RegNotifyChangeKeyValue(
                self.key,
                0,
                REG_NOTIFY_CHANGE_LAST_SET,
                self.event,
                1,
            )
        };
        if rc != 0 {
            return Err(format!("RegNotifyChangeKeyValue failed with error {rc}"));
        }
        unsafe {
            ffi::WaitForSingleObject(self.event, timeout.as_millis() as u32);
        }
        Ok(())
    }
}

#[cfg(windows)]
impl Drop for SchemeNotify {
    fn drop(&mut self) {
        unsafe {
            if !self.event.is_null() {
                ffi::CloseHandle(self.event);
            }
            if self.key != 0 {
                ffi::RegCloseKey(self.key);
            }
        }
    }
}

// The raw handles are used by exactly one thread that owns the object.
#[cfg(windows)]
unsafe impl Send for SchemeNotify {}
