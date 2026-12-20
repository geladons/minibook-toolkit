use std::process::Command;

/// `CREATE_NO_WINDOW` from the Windows process-creation flags.
///
/// GUI-subsystem applications do not own a console. Without this flag every
/// console subprocess they start (notably `powercfg.exe` or `cmd.exe`) causes
/// Windows to allocate a visible console window. The value is stable Win32 API
/// surface, not an implementation detail.
#[cfg(windows)]
pub const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Prevent a spawned console process from creating a visible console window.
///
/// This is a no-op on non-Windows platforms, where the concept does not apply.
/// Centralizing the call makes it hard to add a new subprocess later and
/// accidentally reintroduce the console-flicker defect.
pub fn hide_console_window(command: &mut Command) -> &mut Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command
}

#[cfg(test)]
mod tests {
    #[test]
    fn create_no_window_matches_win32() {
        #[cfg(windows)]
        assert_eq!(super::CREATE_NO_WINDOW, 0x0800_0000);
    }
}
