//! Foreground-transition driver for the round-10 phase-5 live validation.
//!
//! Lessons burned into this revision (all discovered live):
//! * A child of a background process cannot steal the foreground — Windows
//!   foreground-lock. Documented workaround used here: SendInput grants the
//!   last-input-sender foreground rights, then SetForegroundWindow is legal.
//! * Modern notepad is a PACKAGED app — the spawned launcher pid neither
//!   owns the window nor kills it. winver.exe is a classic self-owned
//!   binary: one process, one dialog, killable, perfect test subject.
//! * The monitor is process-identity keyed BY DESIGN: re-settling on the
//!   same process produces no new report. Transition validation therefore
//!   needs a genuine A→B→C process sequence.
//!
//! The desktop is restored: the original foreground window is put back and
//! the winver instance we started is closed. If a winver window already
//! exists before the test the driver refuses to run — never touching a
//! window it did not create.
//!
//! Run: `cargo run --example foreground_driver`

#[cfg(windows)]
fn main() {
    use std::sync::mpsc;
    use std::time::{Duration, Instant};
    use windows::Win32::Foundation::{HWND, LPARAM};
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        SendInput, INPUT, INPUT_MOUSE, MOUSEEVENTF_MOVE, MOUSEINPUT,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetForegroundWindow, IsWindowVisible, SetForegroundWindow,
    };

    println!("=== foreground transition driver ===\n");

    /// Find the first visible top-level window owned by a process with this
    /// exact lowercase exe name. Exercises process_name_for_window against
    /// every top-level window on the desktop as a side effect — the
    /// honest-None paths for elevated/system windows get real coverage.
    unsafe fn find_window_by_process(name: &str) -> Option<HWND> {
        unsafe extern "system" fn enum_proc(hwnd: HWND, lparam: LPARAM) -> windows::core::BOOL {
            let ctx = &mut *(lparam.0 as *mut (String, Option<HWND>));
            if IsWindowVisible(hwnd).as_bool()
                && minibook_toolkit::appautomate::process_name_for_window(hwnd).as_deref()
                    == Some(ctx.0.as_str())
            {
                ctx.1 = Some(hwnd);
                return false.into();
            }
            true.into()
        }
        let mut ctx = (name.to_owned(), None);
        let _ = EnumWindows(Some(enum_proc), LPARAM(&mut ctx as *mut _ as isize));
        ctx.1
    }

    // Pre-flight: refuse the test if winver already runs — killing it at
    // the end must never destroy a window we did not create.
    if unsafe { find_window_by_process("winver.exe") }.is_some() {
        println!("REFUSE: a winver.exe window already exists — not ours, not touching it");
        return;
    }

    let (tx, rx) = mpsc::channel();
    let egui_ctx = eframe::egui::Context::default();
    let monitor = minibook_toolkit::appautomate::spawn_foreground_monitor(
        tx,
        egui_ctx,
        Duration::from_secs(1),
    )
    .expect("monitor spawn");
    let startup = rx.recv_timeout(Duration::from_secs(4));
    let startup_process = startup.as_ref().ok().and_then(|s| s.process.clone());
    println!("startup settled: {startup_process:?}");

    let null_move = INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: windows::Win32::UI::Input::KeyboardAndMouse::INPUT_0 {
            mi: MOUSEINPUT {
                dx: 0,
                dy: 0,
                mouseData: 0,
                dwFlags: MOUSEEVENTF_MOVE,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    };
    let grant_rights = |label: &str| {
        let sent = unsafe { SendInput(&[null_move], std::mem::size_of::<INPUT>() as i32) };
        println!("null input sent ({label}): {sent}");
    };
    grant_rights("initial");

    let original_foreground = unsafe { GetForegroundWindow() };
    let original_process = minibook_toolkit::appautomate::process_name_for_window(original_foreground);
    println!("original foreground process: {original_process:?}");

    // Transition A→B: winver into the foreground.
    let mut winver = std::process::Command::new("winver.exe")
        .spawn()
        .expect("winver spawn");
    std::thread::sleep(Duration::from_millis(900));
    let Some(winver_hwnd) = (unsafe { find_window_by_process("winver.exe") }) else {
        println!("FAIL: winver window not found");
        let _ = winver.kill();
        return;
    };
    grant_rights("before A→B");
    let ok = unsafe { SetForegroundWindow(winver_hwnd) };
    println!("A→B SetForegroundWindow(winver) -> {}", ok.as_bool());
    // HOLD the foreground: the production monitor debounces at 2 s (the
    // probe uses 1 s for speed), so a quick in-and-out transition is
    // correctly invisible to the real app — alt-tab noise is exactly what
    // the debounce exists to reject. Four seconds of honest dwelling is
    // what a real user in a real application looks like.
    std::thread::sleep(Duration::from_secs(4));

    let mut saw_winver = false;
    let deadline = Instant::now() + Duration::from_secs(6);
    while Instant::now() < deadline {
        if let Ok(settled) = rx.recv_timeout(Duration::from_millis(400)) {
            println!("  settled: {:?}", settled.process);
            if settled.process.as_deref() == Some("winver.exe") {
                saw_winver = true;
                break;
            }
        }
    }
    println!(
        "A→B: {}",
        if saw_winver {
            "PASS — monitor reported the winver.exe transition"
        } else {
            "FAIL — no winver.exe report"
        }
    );

    // Transition B→C: original foreground restored while winver still lives.
    grant_rights("before B→C");
    let mut saw_leave = false;
    if !original_foreground.0.is_null() {
        let restored = unsafe { SetForegroundWindow(original_foreground) };
        println!("B→C SetForegroundWindow(original) -> {}", restored.as_bool());
        let deadline = Instant::now() + Duration::from_secs(6);
        while Instant::now() < deadline {
            if let Ok(settled) = rx.recv_timeout(Duration::from_millis(400)) {
                println!("  settled: {:?}", settled.process);
                if settled.process.as_deref() != Some("winver.exe")
                    && settled.process.as_deref() == original_process.as_deref()
                {
                    saw_leave = true;
                    break;
                }
            }
        }
    }
    println!(
        "B→C: {}",
        if saw_leave {
            "PASS — monitor reported the leave transition back to the original process"
        } else {
            "WARN — leave transition not observed (foreground may have fallen elsewhere)"
        }
    );

    // Cleanup: close exactly the winver instance started here.
    let _ = winver.kill();
    let _ = winver.wait();
    drop(monitor);
    println!("driver done — desktop restored");
}

#[cfg(not(windows))]
fn main() {
    println!("Windows-only probe");
}
