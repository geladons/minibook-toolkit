//! Execution-state assertions and immediate display power control.
//!
//! `SetThreadExecutionState` is the documented dynamic mechanism Windows
//! applications use to keep the system and/or display awake. Two properties
//! shape this module:
//!
//! 1. The flags are per-thread state. They remain in effect only while the
//!    thread that set them keeps existing, so [`apply`] must be called from a
//!    long-lived thread. `minibook-toolkit` calls it exclusively on the UI/main
//!    thread, which lives for the whole process lifetime. Calling it from one
//!    of the short-lived power worker threads would silently lose the
//!    assertion when the worker exits.
//! 2. The state is automatically released by Windows when the process exits,
//!    even on a crash. Unlike the persistent LIDACTION powercfg writes, there
//!    is nothing to clean up on shutdown and nothing that can leak.
//!
//! Display power-off uses the documented `WM_SYSCOMMAND`/`SC_MONITORPOWER`
//! broadcast, the same message the system itself uses for display power
//! management. It only blanks the screen; every application keeps running.

#[cfg(windows)]
use core::ffi::c_void;

pub const ES_CONTINUOUS: u32 = 0x8000_0000;
pub const ES_SYSTEM_REQUIRED: u32 = 0x0000_0001;
pub const ES_DISPLAY_REQUIRED: u32 = 0x0000_0002;
pub const ES_AWAYMODE_REQUIRED: u32 = 0x0000_0040;

/// Compute the full execution-state flag set for the two independent toggles.
///
/// The flags passed to Windows always include `ES_CONTINUOUS` so the request
/// persists until explicitly replaced; passing `ES_CONTINUOUS` alone is the
/// documented way to clear all other requirements.
///
/// Keep-screen-on implies `ES_SYSTEM_REQUIRED` in addition to
/// `ES_DISPLAY_REQUIRED`: a sleeping machine cannot keep its display on, so
/// honoring "the screen never turns off" without the system requirement would
/// be impossible whenever the system idle timer expired first.
///
/// Agent mode additionally requests `ES_AWAYMODE_REQUIRED`, which Windows
/// accepted and latched on the validation machine (observed in the returned
/// previous-state chain `0x80000043`). Away mode converts an externally
/// initiated sleep into display-off-while-running semantics, which matches
/// the agent-mode intent; idle sleep itself is already prevented by
/// `ES_SYSTEM_REQUIRED`.
pub fn desired_flags(agent_mode: bool, keep_screen_on: bool) -> u32 {
    let mut flags = ES_CONTINUOUS;
    if agent_mode {
        flags |= ES_SYSTEM_REQUIRED | ES_AWAYMODE_REQUIRED;
    }
    if keep_screen_on {
        flags |= ES_SYSTEM_REQUIRED | ES_DISPLAY_REQUIRED;
    }
    flags
}

#[cfg(windows)]
#[link(name = "kernel32")]
extern "system" {
    fn SetThreadExecutionState(es_flags: u32) -> u32;
}

#[cfg(windows)]
#[link(name = "user32")]
extern "system" {
    fn SendMessageW(hwnd: *mut c_void, msg: u32, wparam: usize, lparam: isize) -> isize;
}

/// Apply the execution state for the current toggle combination.
///
/// Must be called on a long-lived thread (see module documentation). The
/// returned previous-state value is logged because it doubles as empirical
/// evidence: Windows returns the flags the thread previously held, so a
/// later transition observing our own flags proves the assertion was latched.
#[cfg(windows)]
pub fn apply(agent_mode: bool, keep_screen_on: bool) -> Result<(), String> {
    let flags = desired_flags(agent_mode, keep_screen_on);
    let previous = unsafe { SetThreadExecutionState(flags) };
    if previous == 0 {
        let message = format!(
            "SetThreadExecutionState(0x{flags:08x}) failed (returned 0); agent_mode={agent_mode} keep_screen_on={keep_screen_on}"
        );
        crate::logging::log_line(&message);
        return Err(message);
    }
    crate::logging::log_line(&format!(
        "execution-state applied: flags=0x{flags:08x} prev=0x{previous:08x} agent_mode={agent_mode} keep_screen_on={keep_screen_on}"
    ));
    Ok(())
}

#[cfg(not(windows))]
pub fn apply(agent_mode: bool, keep_screen_on: bool) -> Result<(), String> {
    let _ = (agent_mode, keep_screen_on);
    Err("execution-state control is not implemented on this platform".to_owned())
}

/// Power the monitor off immediately without sleeping the system.
/// `HWND_BROADCAST` + `WM_SYSCOMMAND` + `SC_MONITORPOWER` with lparam 2 is the
/// documented display power-off path; applications and the desktop window
/// manager keep running while the panel is dark.
#[cfg(windows)]
pub fn turn_off_display_now() -> Result<(), String> {
    const HWND_BROADCAST: usize = 0xffff;
    const WM_SYSCOMMAND: u32 = 0x0112;
    const SC_MONITORPOWER: usize = 0xf170;
    const MONITOR_POWEROFF: isize = 2;
    unsafe {
        SendMessageW(
            HWND_BROADCAST as *mut c_void,
            WM_SYSCOMMAND,
            SC_MONITORPOWER,
            MONITOR_POWEROFF,
        );
    }
    crate::logging::log_line("display power-off broadcast sent (SC_MONITORPOWER lparam=2)");
    Ok(())
}

#[cfg(not(windows))]
pub fn turn_off_display_now() -> Result<(), String> {
    Err("immediate display power-off is not implemented on this platform".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flags_are_continuous_only_when_both_off() {
        assert_eq!(desired_flags(false, false), ES_CONTINUOUS);
    }

    #[test]
    fn agent_mode_requires_system_and_awaymode_but_not_display() {
        let flags = desired_flags(true, false);
        assert_eq!(flags & ES_CONTINUOUS, ES_CONTINUOUS);
        assert_eq!(flags & ES_SYSTEM_REQUIRED, ES_SYSTEM_REQUIRED);
        assert_eq!(flags & ES_AWAYMODE_REQUIRED, ES_AWAYMODE_REQUIRED);
        assert_eq!(flags & ES_DISPLAY_REQUIRED, 0);
    }

    #[test]
    fn keep_screen_on_implies_system_required_and_never_awaymode() {
        let flags = desired_flags(false, true);
        assert_eq!(flags & ES_DISPLAY_REQUIRED, ES_DISPLAY_REQUIRED);
        assert_eq!(flags & ES_SYSTEM_REQUIRED, ES_SYSTEM_REQUIRED);
        // Away mode is agent-mode semantics, not a screen feature: it would
        // convert user-initiated sleep into display-off, which is surprising
        // for a user who only asked the screen to stay on.
        assert_eq!(flags & ES_AWAYMODE_REQUIRED, 0);
    }

    #[test]
    fn combined_flags_are_the_union() {
        let flags = desired_flags(true, true);
        assert_eq!(
            flags,
            ES_CONTINUOUS | ES_SYSTEM_REQUIRED | ES_DISPLAY_REQUIRED | ES_AWAYMODE_REQUIRED
        );
    }

    #[test]
    fn execution_state_constants_match_win32() {
        assert_eq!(ES_CONTINUOUS, 0x8000_0000);
        assert_eq!(ES_SYSTEM_REQUIRED, 0x1);
        assert_eq!(ES_DISPLAY_REQUIRED, 0x2);
        assert_eq!(ES_AWAYMODE_REQUIRED, 0x40);
    }
}
