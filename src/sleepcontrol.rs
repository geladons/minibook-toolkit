//! Immediate system power-state transitions used by the sleep guardian.
//!
//! Only hibernation is exposed. Sleep initiation is intentionally not part of
//! the product surface here: the guardian reacts to user/system-initiated
//! sleep and escalates to hibernate; it never puts an awake machine to sleep.

#[cfg(windows)]
use core::ffi::c_void;

#[cfg(windows)]
type Handle = *mut c_void;

#[cfg(windows)]
#[repr(C)]
#[derive(Clone, Copy)]
struct Luid {
    low_part: u32,
    high_part: i32,
}

#[cfg(windows)]
#[repr(C)]
struct LuidAndAttributes {
    luid: Luid,
    attributes: u32,
}

#[cfg(windows)]
#[repr(C)]
struct TokenPrivileges {
    privilege_count: u32,
    privileges: [LuidAndAttributes; 1],
}

#[cfg(windows)]
#[link(name = "kernel32")]
extern "system" {
    fn GetCurrentProcess() -> Handle;
    fn CloseHandle(handle: Handle) -> i32;
    fn GetLastError() -> u32;
}

#[cfg(windows)]
#[link(name = "advapi32")]
extern "system" {
    fn OpenProcessToken(process: Handle, desired_access: u32, token: *mut Handle) -> i32;
    fn LookupPrivilegeValueW(system_name: *const u16, name: *const u16, luid: *mut Luid) -> i32;
    fn AdjustTokenPrivileges(
        token: Handle,
        disable_all: i32,
        new_state: *const TokenPrivileges,
        buffer_length: u32,
        previous_state: *mut c_void,
        return_length: *mut u32,
    ) -> i32;
}

#[cfg(windows)]
fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Enable `SeShutdownPrivilege` in the process token. Windows requires this
/// privilege for `SetSuspendState`; standard-user tokens normally do not carry
/// it, in which case the guardian reports unavailable rather than pretending
/// hibernation was requested.
#[cfg(windows)]
pub fn enable_shutdown_privilege() -> Result<(), String> {
    const TOKEN_QUERY: u32 = 0x0008;
    const TOKEN_ADJUST_PRIVILEGES: u32 = 0x0020;
    const SE_PRIVILEGE_ENABLED: u32 = 0x0000_0002;

    unsafe {
        let mut token = std::ptr::null_mut();
        if OpenProcessToken(
            GetCurrentProcess(),
            TOKEN_ADJUST_PRIVILEGES | TOKEN_QUERY,
            &mut token,
        ) == 0
        {
            return Err(format!(
                "OpenProcessToken failed with error {} (0x{0:08x})",
                GetLastError()
            ));
        }
        let privilege_name = wide("SeShutdownPrivilege");
        let mut luid = Luid {
            low_part: 0,
            high_part: 0,
        };
        if LookupPrivilegeValueW(std::ptr::null(), privilege_name.as_ptr(), &mut luid) == 0 {
            let error = GetLastError();
            CloseHandle(token);
            return Err(format!(
                "LookupPrivilegeValueW(SeShutdownPrivilege) failed with error {error} (0x{error:08x})"
            ));
        }
        let privileges = TokenPrivileges {
            privilege_count: 1,
            privileges: [LuidAndAttributes {
                luid,
                attributes: SE_PRIVILEGE_ENABLED,
            }],
        };
        let ok = AdjustTokenPrivileges(
            token,
            0,
            &privileges,
            0,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        );
        let error = GetLastError();
        CloseHandle(token);
        if ok == 0 {
            return Err(format!(
                "AdjustTokenPrivileges(SeShutdownPrivilege) failed with error {error} (0x{error:08x})"
            ));
        }
        // AdjustTokenPrivileges can return success while reporting
        // ERROR_NOT_ALL_ASSIGNED through GetLastError. Treat that honestly.
        if error == 1300 {
            return Err(
                "SeShutdownPrivilege is not assigned to this user token (error 1300)".to_owned(),
            );
        }
    }
    Ok(())
}

/// Request immediate hibernation through the documented `SetSuspendState`
/// path. `force` is false: the guardian must not override a system/user veto.
/// Wake events are not disabled because the process-local escalation timer is
/// canceled before this point and the broadcast handler recognizes the
/// guardian's own hibernation transition.
#[cfg(windows)]
pub fn hibernate_now() -> Result<(), String> {
    enable_shutdown_privilege()?;
    match crate::backend::powrprof::set_suspend_state(true, false, false) {
        Ok(true) => Ok(()),
        Ok(false) => {
            let error = unsafe { GetLastError() };
            Err(format!(
                "SetSuspendState(hibernate) returned false, error {error} (0x{error:08x})"
            ))
        }
        Err(err) => Err(err),
    }
}

#[cfg(not(windows))]
pub fn hibernate_now() -> Result<(), String> {
    Err("immediate hibernation is implemented only on Windows".to_owned())
}

#[cfg(test)]
mod tests {
    #[test]
    fn non_windows_surface_is_an_honest_error() {
        #[cfg(not(windows))]
        assert!(super::hibernate_now().is_err());
    }
}
