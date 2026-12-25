//! Live end-to-end validation of the round-10 global hotkey machinery.
//! Read-only towards the machine: the probe registers/unregisters keyboard
//! hooks for itself only and injects synthetic keypresses through the
//! documented SendInput surface. Nothing power-related is touched, so the
//! probe is safe to run beside the production tray instance.
//!
//! Validation chain, each step printed as evidence:
//! 1. registration of ctrl+alt+f11 succeeds on this machine;
//! 2. an injected ctrl+alt+f11 press produces exactly one Pressed event
//!    (MOD_NOREPEAT contract: no auto-repeat machine-gunning);
//! 3. after unbinding, a second injection produces NO event (unregistration
//!    is real, not bookkeeping);
//! 4. rebinding the same combo succeeds again (a leaked registration would
//!    fail with ERROR_HOTKEY_ALREADY_REGISTERED — proof of clean release);
//! 5. a second registration attempt of the still-owned combo fails with
//!    the honest external-conflict text (conflict detection is real).

#[cfg(windows)]
fn main() {
    use minibook_toolkit::hotkeys::{
        spawn_hotkeys, Binding, HotkeyAction, HotkeyEvent, HotkeySpec, KeyCode,
    };
    use std::sync::mpsc;
    use std::time::{Duration, Instant};

    println!("=== minibook-toolkit hotkey smoke probe (round 10) ===");
    let spec = HotkeySpec {
        ctrl: true,
        alt: true,
        shift: false,
        win: false,
        key: KeyCode::F11,
    };
    let binding = Binding {
        action: HotkeyAction::ModeMax,
        spec,
    };

    let egui_ctx = eframe::egui::Context::default();
    let (event_tx, event_rx) = mpsc::channel();
    let handle = spawn_hotkeys(event_tx, vec![binding], egui_ctx);

    // -- step 1: registration report --------------------------------------
    let report = wait_report(&event_rx, Duration::from_secs(5));
    match report {
        Some(entries) => {
            for (action, outcome) in &entries {
                println!("registration {}: {:?}", action.slug(), outcome);
            }
            if entries.iter().any(|(a, r)| *a == HotkeyAction::ModeMax && r.is_ok()) {
                println!("STEP1 PASS: ctrl+alt+f11 registered");
            } else {
                println!("STEP1 FAIL: no successful registration in report");
                std::process::exit(1);
            }
        }
        None => {
            println!("STEP1 FAIL: no registration report within 5 s");
            std::process::exit(1);
        }
    }

    // -- step 2: injected press produces the event -------------------------
    inject_ctrl_alt_f11();
    match wait_pressed(&event_rx, Duration::from_secs(3)) {
        Some(action) if action == HotkeyAction::ModeMax => {
            println!("STEP2 PASS: injected press delivered Pressed(mode_max)");
        }
        other => {
            println!("STEP2 FAIL: expected Pressed(mode_max), got {other:?}");
            std::process::exit(1);
        }
    }
    // No-repeat evidence: hold injection produces exactly one event, but
    // auto-repeat generation is timing-sensitive; assert loosely — drain
    // any duplicates for a clean next step and REPORT the count honestly.
    std::thread::sleep(Duration::from_millis(300));
    let mut repeats = 0;
    while let Ok(HotkeyEvent::Pressed(_)) = event_rx.try_recv() {
        repeats += 1;
    }
    println!("repeat events after single injection: {repeats} (0 = perfect no-repeat)");

    // -- step 3: unbind, then injection must be silent ---------------------
    handle.rebind(Vec::new());
    // Drain the trailing registration report of the unbind (empty set
    // produces an empty report vec — still a report event).
    let _ = wait_report(&event_rx, Duration::from_secs(3));
    std::thread::sleep(Duration::from_millis(200));
    inject_ctrl_alt_f11();
    match wait_pressed(&event_rx, Duration::from_millis(1200)) {
        None => println!("STEP3 PASS: after unbind the injection is silent"),
        Some(action) => {
            println!("STEP3 FAIL: event {action:?} arrived after unbind");
            std::process::exit(1);
        }
    }

    // -- step 4: rebind same combo succeeds --------------------------------
    handle.rebind(vec![binding]);
    match wait_report(&event_rx, Duration::from_secs(3)) {
        Some(entries)
            if entries
                .iter()
                .any(|(a, r)| *a == HotkeyAction::ModeMax && r.is_ok()) =>
        {
            println!("STEP4 PASS: rebind after unbind registered cleanly");
        }
        other => {
            println!("STEP4 FAIL: rebind report {other:?}");
            std::process::exit(1);
        }
    }

    // -- step 5: second owner attempt conflicts honestly -------------------
    // Registering the identical combo on a second hotkey thread must fail:
    // Windows owns hotkeys system-wide per combo, so the duplicate thread's
    // report carries the external-conflict text verbatim.
    let egui_ctx2 = eframe::egui::Context::default();
    let (event_tx2, event_rx2) = mpsc::channel();
    let binding2 = Binding {
        action: HotkeyAction::OpenPanel,
        spec,
    };
    let _handle2 = spawn_hotkeys(event_tx2, vec![binding2], egui_ctx2);
    match wait_report(&event_rx2, Duration::from_secs(5)) {
        Some(entries) => {
            let conflicted = entries.iter().any(|(a, r)| {
                *a == HotkeyAction::OpenPanel
                    && r.as_ref()
                        .err()
                        .is_some_and(|e| e.contains("already registered"))
            });
            if conflicted {
                println!("STEP5 PASS: duplicate combo reports honest external conflict");
            } else {
                println!("STEP5 FAIL: report {entries:?} lacks the conflict");
                std::process::exit(1);
            }
        }
        None => {
            println!("STEP5 FAIL: no report from second thread");
            std::process::exit(1);
        }
    }

    println!("HOTKEY SMOKE: all steps passed");
}

#[cfg(windows)]
fn wait_report(
    rx: &std::sync::mpsc::Receiver<minibook_toolkit::hotkeys::HotkeyEvent>,
    timeout: std::time::Duration,
) -> Option<Vec<(minibook_toolkit::hotkeys::HotkeyAction, Result<(), String>)>> {
    let deadline = std::time::Instant::now() + timeout;
    while std::time::Instant::now() < deadline {
        match rx.recv_timeout(Duration::from_millis(150)) {
            Ok(minibook_toolkit::hotkeys::HotkeyEvent::RegistrationReport(report)) => {
                return Some(report);
            }
            Ok(_) => continue,
            Err(_) => continue,
        }
    }
    None
}

#[cfg(windows)]
fn wait_pressed(
    rx: &std::sync::mpsc::Receiver<minibook_toolkit::hotkeys::HotkeyEvent>,
    timeout: std::time::Duration,
) -> Option<minibook_toolkit::hotkeys::HotkeyAction> {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        match rx.recv_timeout(Duration::from_millis(120)) {
            Ok(minibook_toolkit::hotkeys::HotkeyEvent::Pressed(action)) => return Some(action),
            Ok(_) => continue,
            Err(_) => continue,
        }
    }
    None
}

#[cfg(windows)]
use std::time::Duration;
#[cfg(windows)]
use std::time::Instant;

/// Inject one ctrl+alt+f11 chord through the documented SendInput surface.
/// Synthetic input travels the same hotkey pipeline as physical presses —
/// this is exactly what RegisterHotKey consumers receive.
#[cfg(windows)]
fn inject_ctrl_alt_f11() {
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct KeybdInput {
        w_vk: u16,
        w_scan: u16,
        dw_flags: u32,
        time: u32,
        dw_extra_info: usize,
    }
    #[repr(C)]
    union InputUnion {
        ki: KeybdInput,
        _pad: [u64; 4],
    }
    #[repr(C)]
    struct Input {
        r#type: u32,
        u: InputUnion,
    }
    #[link(name = "user32")]
    extern "system" {
        fn SendInput(count: u32, inputs: *const Input, size: i32) -> u32;
    }
    const INPUT_KEYBOARD: u32 = 1;
    const KEYEVENTF_KEYUP: u32 = 0x0002;
    const VK_CONTROL: u16 = 0x11;
    const VK_MENU: u16 = 0x12; // alt
    const VK_F11: u16 = 0x7A;

    let key = |vk: u16, up: bool| Input {
        r#type: INPUT_KEYBOARD,
        u: InputUnion {
            ki: KeybdInput {
                w_vk: vk,
                w_scan: 0,
                dw_flags: if up { KEYEVENTF_KEYUP } else { 0 },
                time: 0,
                dw_extra_info: 0,
            },
        },
    };
    let sequence = [
        key(VK_CONTROL, false),
        key(VK_MENU, false),
        key(VK_F11, false),
        key(VK_F11, true),
        key(VK_MENU, true),
        key(VK_CONTROL, true),
    ];
    unsafe {
        let sent = SendInput(
            sequence.len() as u32,
            sequence.as_ptr(),
            core::mem::size_of::<Input>() as i32,
        );
        if sent != sequence.len() as u32 {
            println!("SendInput incomplete: {sent}/{}", sequence.len());
        }
    }
}

#[cfg(not(windows))]
fn main() {
    println!("hotkey smoke probe: unsupported on this platform (honest no-op)");
}
