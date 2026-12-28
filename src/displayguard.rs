//! Boot-layer observation for the EDID override — a logging-only
//! descendent of the round-17 dead-man's switch.
//!
//! History, kept so the constraint is never relearned destructively: the
//! original design removed a "display-breaking" override automatically
//! when no display enumerated as attached. Forensics proved the
//! sensor blind: win32k display topology is session-scoped, this evaluator
//! runs in the session-0 hardware service where EnumDisplayDevices always
//! reports zero devices, and the switch's only live firing amputated a
//! healthy user-confirmed override mid-session. Destructive autonomy was
//! removed; what remains is a read-only status line so every boot leaves
//! evidence of whether an override was present when the service started.
//!
//! There is no GDI code here and no remediation path — a sensor that
//! cannot perceive the interactive session must not act on it.

/// Delay before judging display state after service start. The check is
/// observational only now, but the settling margin still makes the log
/// line honest: the display stack has fully bound by then, so "override
/// present" reflects the booted steady state, not a mid-init snapshot.
pub const BOOT_CHECK_DELAY: std::time::Duration = std::time::Duration::from_secs(75);

/// One observational evaluation. Returns the log line. Deliberately
/// touches only the registry-side question — the display topology is
/// session-scoped and meaningless from this service — and records no
/// instance ids or other machine-identifying strings.
#[cfg(windows)]
pub fn evaluate_boot_health() -> String {
    match crate::displayunlock::active_panel_instance() {
        None => {
            "displayguard: internal panel not resolvable at boot check — override state unknown"
                .to_owned()
        }
        Some(instance) => {
            if crate::displayunlock::override_present(&instance) {
                "displayguard: EDID override present at boot check — observation only, no action taken".to_owned()
            } else {
                "displayguard: no EDID override present — nothing to observe".to_owned()
            }
        }
    }
}

#[cfg(not(windows))]
pub fn evaluate_boot_health() -> String {
    "displayguard: windows-only".to_owned()
}

/// Arm the boot observation thread: sleep through the settling window,
/// then log one line. Intended to run on its own thread inside the
/// hardware service.
pub fn boot_watchdog_thread(log: impl Fn(&str) + Send + 'static) -> std::thread::JoinHandle<()> {
    std::thread::spawn(move || {
        std::thread::sleep(BOOT_CHECK_DELAY);
        let line = evaluate_boot_health();
        log(&line);
    })
}
