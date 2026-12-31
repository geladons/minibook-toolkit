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

// Real System32 is resolved through Win32 rather than the mutable process
// environment: `%SYSTEMROOT%` can be overridden by the caller.
#[cfg(windows)]
#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetSystemDirectoryW(buffer: *mut u16, size: u32) -> u32;
}

/// Real System32 directory, safe to use when preparing elevated processes
/// or selecting system tools.
#[cfg(windows)]
pub fn system32_dir() -> Result<std::path::PathBuf, String> {
    use std::os::windows::ffi::OsStringExt;

    let mut buffer = vec![0_u16; 1024];
    let len = unsafe { GetSystemDirectoryW(buffer.as_mut_ptr(), buffer.len() as u32) };
    if len == 0 {
        return Err("GetSystemDirectoryW failed".to_owned());
    }
    if len as usize >= buffer.len() {
        return Err(format!(
            "GetSystemDirectoryW path is unexpectedly long ({len} UTF-16 units)"
        ));
    }
    Ok(std::path::PathBuf::from(std::ffi::OsString::from_wide(
        &buffer[..len as usize],
    )))
}

/// Machine-wide ProgramData directory derived from the real system directory
/// rather than `%PROGRAMDATA%`. Environment variables are caller-controlled
/// process input and must never decide where an elevated helper writes its
/// hardened state. ProgramData is fixed to the system drive on supported
/// Windows installations; deriving that drive from Win32's System32 answer
/// avoids trusting the environment or adding another shell32 dependency.
#[cfg(windows)]
pub fn known_program_data_dir() -> Result<std::path::PathBuf, String> {
    let system32 = system32_dir()?;
    let text = system32.as_os_str().to_string_lossy();
    let bytes = text.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        let drive = bytes[0] as char;
        return Ok(std::path::PathBuf::from(format!("{drive}:\\ProgramData")));
    }
    Err(format!(
        "cannot derive the ProgramData system drive from {}",
        system32.display()
    ))
}

#[cfg(test)]
mod tests {
    #[test]
    fn create_no_window_matches_win32() {
        #[cfg(windows)]
        assert_eq!(super::CREATE_NO_WINDOW, 0x0800_0000);
    }

    #[cfg(windows)]
    #[test]
    fn system32_dir_resolves_absolute_real_directory() {
        let path = super::system32_dir().unwrap();
        assert!(path.is_absolute());
        assert!(path.is_dir());
        assert!(path
            .as_os_str()
            .to_string_lossy()
            .to_ascii_lowercase()
            .ends_with("\\system32"));
    }
}
