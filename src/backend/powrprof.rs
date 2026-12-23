//! Minimal runtime-bound `powrprof.dll` surface used by the Windows backend.
//!
//! The GNU toolchain used for this project does not ship a `powrprof` import
//! library, so the module resolves the documented entry points once at runtime
//! with `LoadLibraryA`/`GetProcAddress`. The library handle is intentionally
//! kept for the lifetime of the process: the function pointers are immutable,
//! the DLL is a core operating-system component, and this avoids any use-after-
//! unload hazard. No dependency on `windows-sys` is needed for these six small
//! signatures.

use crate::mode::Mode;
use core::ffi::{c_char, c_void};
use std::fmt;
use std::sync::OnceLock;

const ERROR_SUCCESS: u32 = 0;

/// Windows `GUID` memory layout. The first three fields are native integer
/// values; on little-endian Windows their in-memory byte order is exactly what
/// the Win32 API expects.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Guid {
    data1: u32,
    data2: u16,
    data3: u16,
    data4: [u8; 8],
}

impl Guid {
    pub const BALANCED: Self = Self {
        data1: 0,
        data2: 0,
        data3: 0,
        data4: [0; 8],
    };

    pub const BEST_EFFICIENCY: Self = Self {
        data1: 0x961c_c777,
        data2: 0x2547,
        data3: 0x4f9d,
        data4: [0x81, 0x74, 0x7d, 0x86, 0x18, 0x1b, 0x8a, 0x7a],
    };

    pub const BEST_PERFORMANCE: Self = Self {
        data1: 0xded5_74b5,
        data2: 0x45a0,
        data3: 0x4f42,
        data4: [0x87, 0x37, 0x46, 0x34, 0x5c, 0x09, 0xc2, 0x38],
    };

    pub fn overlay_for_mode(mode: Mode) -> Self {
        match mode {
            Mode::Eco => Self::BEST_EFFICIENCY,
            Mode::Normal => Self::BALANCED,
            Mode::Max => Self::BEST_PERFORMANCE,
        }
    }

    /// Parse the canonical 36-character textual GUID form. Braces are not
    /// accepted because powercfg output and our config store do not use them.
    pub fn parse(text: &str) -> Result<Self, String> {
        let bytes = text.as_bytes();
        if bytes.len() != 36
            || bytes[8] != b'-'
            || bytes[13] != b'-'
            || bytes[18] != b'-'
            || bytes[23] != b'-'
        {
            return Err(format!(
                "GUID {text:?} is not in canonical xxxxxxxx-xxxx-xxxx-xxxx-xxxxxxxxxxxx form"
            ));
        }
        if !bytes
            .iter()
            .enumerate()
            .all(|(index, byte)| matches!(index, 8 | 13 | 18 | 23) || byte.is_ascii_hexdigit())
        {
            return Err(format!("GUID {text:?} contains a non-hexadecimal digit"));
        }

        let data1 = u32::from_str_radix(&text[0..8], 16)
            .map_err(|err| format!("parse GUID data1 from {text:?}: {err}"))?;
        let data2 = u16::from_str_radix(&text[9..13], 16)
            .map_err(|err| format!("parse GUID data2 from {text:?}: {err}"))?;
        let data3 = u16::from_str_radix(&text[14..18], 16)
            .map_err(|err| format!("parse GUID data3 from {text:?}: {err}"))?;
        let mut data4 = [0_u8; 8];
        for (index, byte) in data4.iter_mut().enumerate() {
            let start = if index < 2 {
                19 + index * 2
            } else {
                24 + (index - 2) * 2
            };
            *byte = u8::from_str_radix(&text[start..start + 2], 16)
                .map_err(|err| format!("parse GUID data4 byte {index} from {text:?}: {err}"))?;
        }

        Ok(Self {
            data1,
            data2,
            data3,
            data4,
        })
    }
}

impl fmt::Display for Guid {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{:08x}-{:04x}-{:04x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
            self.data1,
            self.data2,
            self.data3,
            self.data4[0],
            self.data4[1],
            self.data4[2],
            self.data4[3],
            self.data4[4],
            self.data4[5],
            self.data4[6],
            self.data4[7],
        )
    }
}

type PowerSetActiveSchemeFn = unsafe extern "system" fn(*mut c_void, *const Guid) -> u32;
type PowerGetActiveSchemeFn = unsafe extern "system" fn(*mut c_void, *mut *mut Guid) -> u32;
type PowerSetUserConfiguredPowerModeFn = unsafe extern "system" fn(*const Guid) -> u32;
type PowerGetUserConfiguredPowerModeFn = unsafe extern "system" fn(*mut Guid) -> u32;
type PowerGetEffectiveOverlaySchemeFn = unsafe extern "system" fn(*mut Guid) -> u32;
/// Win32 `BOOLEAN` is one byte. `SetSuspendState` uses it for all three
/// parameters and its return value; x64 register passing makes the probe's
/// integer-shaped experiment work, but the product binding uses the exact
/// documented width rather than relying on upper-bit behavior.
type SetSuspendStateFn = unsafe extern "system" fn(u8, u8, u8) -> u8;

#[derive(Clone, Copy)]
struct PowrprofApi {
    power_set_active_scheme: PowerSetActiveSchemeFn,
    power_get_active_scheme: PowerGetActiveSchemeFn,
    power_set_user_configured_ac_power_mode: PowerSetUserConfiguredPowerModeFn,
    power_set_user_configured_dc_power_mode: PowerSetUserConfiguredPowerModeFn,
    power_get_user_configured_ac_power_mode: PowerGetUserConfiguredPowerModeFn,
    power_get_user_configured_dc_power_mode: PowerGetUserConfiguredPowerModeFn,
    /// `PowerGetEffectiveOverlayScheme` (powrprof, Windows 10 1903+): the
    /// overlay the power manager actually applies, which differs from the
    /// configured one when energy saver forces efficiency. This is the
    /// readback the independent validator used; round 6 displays it as the
    /// honest effective state (defect D9).
    power_get_effective_overlay_scheme: PowerGetEffectiveOverlaySchemeFn,
    /// Documented sleep/hibernate entry point. The guardian uses only the
    /// hibernate path; the runtime binding is centralized here because GNU
    /// targets cannot link powrprof directly.
    set_suspend_state: SetSuspendStateFn,
}

// The table contains only immutable function pointers into a DLL that is never
// unloaded by this process. Calling the individual functions remains unsafe at
// the FFI boundary, but sharing the table between worker threads is sound.
unsafe impl Send for PowrprofApi {}
unsafe impl Sync for PowrprofApi {}

#[link(name = "kernel32")]
extern "system" {
    fn LoadLibraryA(lp_lib_file_name: *const c_char) -> *mut c_void;
    fn GetProcAddress(h_module: *mut c_void, lp_proc_name: *const c_char) -> *mut c_void;
    fn GetLastError() -> u32;
    fn LocalFree(h_mem: *mut c_void) -> *mut c_void;
}

fn api() -> Result<PowrprofApi, String> {
    static API: OnceLock<Result<PowrprofApi, String>> = OnceLock::new();
    API.get_or_init(load_api).clone()
}

fn load_api() -> Result<PowrprofApi, String> {
    unsafe {
        let module = LoadLibraryA(b"powrprof.dll\0".as_ptr().cast());
        if module.is_null() {
            return Err(format!(
                "LoadLibraryA(powrprof.dll) failed with error {} (0x{0:08x})",
                GetLastError()
            ));
        }

        macro_rules! resolve {
            ($name:literal, $ty:ty) => {{
                let symbol_name = concat!($name, "\0");
                let raw = GetProcAddress(module, symbol_name.as_ptr().cast());
                if raw.is_null() {
                    return Err(format!(
                        "GetProcAddress(powrprof.dll, {}) failed with error {} (0x{1:08x})",
                        $name,
                        GetLastError()
                    ));
                }
                std::mem::transmute::<*mut c_void, $ty>(raw)
            }};
        }

        Ok(PowrprofApi {
            power_set_active_scheme: resolve!("PowerSetActiveScheme", PowerSetActiveSchemeFn),
            power_get_active_scheme: resolve!("PowerGetActiveScheme", PowerGetActiveSchemeFn),
            power_set_user_configured_ac_power_mode: resolve!(
                "PowerSetUserConfiguredACPowerMode",
                PowerSetUserConfiguredPowerModeFn
            ),
            power_set_user_configured_dc_power_mode: resolve!(
                "PowerSetUserConfiguredDCPowerMode",
                PowerSetUserConfiguredPowerModeFn
            ),
            power_get_user_configured_ac_power_mode: resolve!(
                "PowerGetUserConfiguredACPowerMode",
                PowerGetUserConfiguredPowerModeFn
            ),
            power_get_user_configured_dc_power_mode: resolve!(
                "PowerGetUserConfiguredDCPowerMode",
                PowerGetUserConfiguredPowerModeFn
            ),
            power_get_effective_overlay_scheme: resolve!(
                "PowerGetEffectiveOverlayScheme",
                PowerGetEffectiveOverlaySchemeFn
            ),
            set_suspend_state: resolve!("SetSuspendState", SetSuspendStateFn),
        })
    }
}

fn error_result(function: &str, code: u32) -> String {
    format!("{function} failed with error {code} (0x{code:08x})")
}

/// Invoke the documented `SetSuspendState` export. This function deliberately
/// does not enable `SeShutdownPrivilege`; privilege preparation is a separate
/// explicit step in `sleepcontrol` so failure attribution stays precise.
pub fn set_suspend_state(
    hibernate: bool,
    force: bool,
    disable_wake_events: bool,
) -> Result<bool, String> {
    let api = api()?;
    Ok(unsafe {
        (api.set_suspend_state)(
            u8::from(hibernate),
            u8::from(force),
            u8::from(disable_wake_events),
        ) != 0
    })
}

/// Set the active legacy power scheme through the documented Win32 API.
/// This is the same state changed by `powercfg /setactive`, without needing a
/// console subprocess on the latency-critical click path.
pub fn set_active_scheme(scheme: Guid) -> Result<(), String> {
    let api = api()?;
    let code = unsafe { (api.power_set_active_scheme)(std::ptr::null_mut(), &scheme) };
    if code == ERROR_SUCCESS {
        Ok(())
    } else {
        Err(error_result("PowerSetActiveScheme", code))
    }
}

/// Read the active legacy power scheme. The GUID returned by Windows is
/// heap-allocated and must be released with `LocalFree`.
pub fn get_active_scheme() -> Result<Guid, String> {
    let api = api()?;
    let mut allocated = std::ptr::null_mut();
    let code = unsafe { (api.power_get_active_scheme)(std::ptr::null_mut(), &mut allocated) };
    let value = if allocated.is_null() {
        None
    } else {
        let value = unsafe { std::ptr::read(allocated) };
        unsafe {
            LocalFree(allocated.cast());
        }
        Some(value)
    };

    if code != ERROR_SUCCESS {
        return Err(error_result("PowerGetActiveScheme", code));
    }
    value.ok_or_else(|| "PowerGetActiveScheme returned success with a null GUID pointer".to_owned())
}

/// Set the modern Windows 11 power-mode slider value for both supply-state
/// branches. Both calls are always attempted so one failing branch does not
/// prevent the other from being written.
pub fn set_user_configured_power_mode(mode: Mode) -> Result<(), String> {
    let api = api()?;
    let guid = Guid::overlay_for_mode(mode);
    let ac_code = unsafe { (api.power_set_user_configured_ac_power_mode)(&guid) };
    let dc_code = unsafe { (api.power_set_user_configured_dc_power_mode)(&guid) };
    if ac_code == ERROR_SUCCESS && dc_code == ERROR_SUCCESS {
        return Ok(());
    }

    let mut parts = Vec::new();
    if ac_code != ERROR_SUCCESS {
        parts.push(error_result("PowerSetUserConfiguredACPowerMode", ac_code));
    }
    if dc_code != ERROR_SUCCESS {
        parts.push(error_result("PowerSetUserConfiguredDCPowerMode", dc_code));
    }
    Err(parts.join("; "))
}

/// Read the effective modern power-mode overlay — what the power manager
/// actually applies right now. Differs from the configured overlay when
/// energy saver forces the efficiency overlay regardless of configuration.
/// Read-only diagnostic; never on the write path.
pub fn get_effective_overlay() -> Result<Guid, String> {
    let api = api()?;
    let mut guid = Guid::BALANCED;
    let code = unsafe { (api.power_get_effective_overlay_scheme)(&mut guid) };
    if code == ERROR_SUCCESS {
        Ok(guid)
    } else {
        Err(error_result("PowerGetEffectiveOverlayScheme", code))
    }
}

/// Read the configured modern power-mode overlays for AC and DC. This function
/// is primarily used by validation and diagnostics; normal mode switching does
/// not need a read-after-write verification round trip.
#[allow(dead_code)]
pub fn get_user_configured_power_modes() -> Result<(Guid, Guid), String> {
    let api = api()?;
    let mut ac = Guid::BALANCED;
    let mut dc = Guid::BALANCED;
    let ac_code = unsafe { (api.power_get_user_configured_ac_power_mode)(&mut ac) };
    let dc_code = unsafe { (api.power_get_user_configured_dc_power_mode)(&mut dc) };
    if ac_code == ERROR_SUCCESS && dc_code == ERROR_SUCCESS {
        return Ok((ac, dc));
    }

    let mut parts = Vec::new();
    if ac_code != ERROR_SUCCESS {
        parts.push(error_result("PowerGetUserConfiguredACPowerMode", ac_code));
    }
    if dc_code != ERROR_SUCCESS {
        parts.push(error_result("PowerGetUserConfiguredDCPowerMode", dc_code));
    }
    Err(parts.join("; "))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_canonical_guid() {
        let guid = Guid::parse("961cc777-2547-4f9d-8174-7d86181b8a7a").unwrap();
        assert_eq!(guid, Guid::BEST_EFFICIENCY);
        assert_eq!(guid.to_string(), "961cc777-2547-4f9d-8174-7d86181b8a7a");
    }

    #[test]
    fn parses_uppercase_guid_to_same_layout() {
        let guid = Guid::parse("DED574B5-45A0-4F42-8737-46345C09C238").unwrap();
        assert_eq!(guid, Guid::BEST_PERFORMANCE);
    }

    #[test]
    fn rejects_malformed_guid() {
        assert!(Guid::parse("not-a-guid").is_err());
        assert!(Guid::parse("961cc777-2547-4f9d-8174-7d86181b8a7z").is_err());
    }

    #[test]
    fn maps_modes_to_documented_overlay_guids() {
        assert_eq!(
            Guid::overlay_for_mode(Mode::Eco).to_string(),
            "961cc777-2547-4f9d-8174-7d86181b8a7a"
        );
        assert_eq!(
            Guid::overlay_for_mode(Mode::Normal).to_string(),
            "00000000-0000-0000-0000-000000000000"
        );
        assert_eq!(
            Guid::overlay_for_mode(Mode::Max).to_string(),
            "ded574b5-45a0-4f42-8737-46345c09c238"
        );
    }
}
