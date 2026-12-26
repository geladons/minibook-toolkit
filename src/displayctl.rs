//! User-mode display mode control for the refresh-unlock ladder.
//!
//! Two hard invariants shape everything in this module:
//!
//! 1. Volatile first. A new refresh rate is always applied without touching
//!    the registry, so it cannot survive a reboot. The user's earlier
//!    recovery-through-Safe-Mode scenario is impossible in principle: worst
//!    case, the machine reboots into the stock 50 Hz mode no matter what.
//! 2. Only explicit confirmation may persist. The persistent write is a
//!    separate, deliberate step that happens only after the user has seen
//!    the new mode working with their own eyes.
//!
//! Mode changes clone the current DEVMODE and modify only the refresh
//! frequency — resolution, rotation, bit depth and position stay exactly
//! as they were. The panel's native timings live in the EDID (portrait
//! geometry); this layer speaks the rotated desktop geometry Windows
//! presents to users (1920x1200 landscape), because that is what
//! ChangeDisplaySettingsEx expects.

type Result<T> = std::result::Result<T, String>;
#[cfg(windows)]
use windows::Win32::Graphics::Gdi::{
    ChangeDisplaySettingsExW, EnumDisplaySettingsW, CDS_TEST, CDS_TYPE, CDS_UPDATEREGISTRY,
    DEVMODEW, DM_DISPLAYFREQUENCY, DM_PELSHEIGHT, DM_PELSWIDTH, DISP_CHANGE_SUCCESSFUL,
    ENUM_CURRENT_SETTINGS,
};

/// One desktop display mode in user-visible geometry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DisplayMode {
    pub width: u32,
    pub height: u32,
    pub hz: u32,
}

/// The active internal display device name, e.g. `\\.\DISPLAY1`.
/// The MiniBook X is a single-internal-panel machine; the first active
/// display is the laptop panel in every configuration this feature targets.
#[cfg(windows)]
fn active_display_device() -> Result<windows::core::PCWSTR> {
    use windows::Win32::Graphics::Gdi::{EnumDisplayDevicesW, DISPLAY_DEVICEW};
    let mut index = 0u32;
    loop {
        let mut dd = DISPLAY_DEVICEW::default();
        dd.cb = std::mem::size_of::<DISPLAY_DEVICEW>() as u32;
        let ok = unsafe { EnumDisplayDevicesW(None, index, &mut dd, 0) };
        if !ok.as_bool() {
            return Err("no active display device found".to_string());
        }
        let active = dd.StateFlags & windows::Win32::Graphics::Gdi::DISPLAY_DEVICE_ATTACHED_TO_DESKTOP
            != windows::Win32::Graphics::Gdi::DISPLAY_DEVICE_STATE_FLAGS(0);
        if active {
            // SAFETY: the device name is a fixed-size wide char array whose
            // lifetime is this function's stack frame — copy it into a
            // leaked buffer so the PCWSTR remains valid for callers. This
            // leaks once per process at most in practice.
            let name: Vec<u16> = dd
                .DeviceName
                .iter()
                .take_while(|c| **c != 0)
                .copied()
                .chain(std::iter::once(0))
                .collect();
            let leaked: &'static mut [u16] = Box::leak(name.into_boxed_slice());
            return Ok(windows::core::PCWSTR(leaked.as_ptr()));
        }
        index += 1;
    }
}

#[cfg(windows)]
fn devmode_template() -> Result<DEVMODEW> {
    let device = active_display_device()?;
    let mut dm = DEVMODEW::default();
    dm.dmSize = std::mem::size_of::<DEVMODEW>() as u16;
    let ok = unsafe { EnumDisplaySettingsW(device, ENUM_CURRENT_SETTINGS, &mut dm) };
    if !ok.as_bool() {
        return Err("EnumDisplaySettingsW(ENUM_CURRENT_SETTINGS) failed".to_string());
    }
    Ok(dm)
}

/// The mode the desktop is actually scanning out right now.
#[cfg(windows)]
pub fn current_mode() -> Result<DisplayMode> {
    let dm = devmode_template()?;
    Ok(DisplayMode {
        width: dm.dmPelsWidth,
        height: dm.dmPelsHeight,
        hz: dm.dmDisplayFrequency,
    })
}

/// All refresh rates the driver enumerates at the given resolution.
#[cfg(windows)]
pub fn enumerate_rates(width: u32, height: u32) -> Vec<u32> {
    let device = match active_display_device() {
        Ok(d) => d,
        Err(_) => return Vec::new(),
    };
    let mut rates = std::collections::BTreeSet::new();
    let mut index = 0u32;
    loop {
        let mut dm = DEVMODEW::default();
        dm.dmSize = std::mem::size_of::<DEVMODEW>() as u16;
        let mode_num = windows::Win32::Graphics::Gdi::ENUM_DISPLAY_SETTINGS_MODE(index);
        let ok = unsafe { EnumDisplaySettingsW(device, mode_num, &mut dm) };
        if !ok.as_bool() {
            break;
        }
        if dm.dmPelsWidth == width && dm.dmPelsHeight == height {
            rates.insert(dm.dmDisplayFrequency);
        }
        index += 1;
    }
    rates.into_iter().collect()
}

/// Apply a refresh-rate change at the current resolution.
///
/// When `persist` is false the change is dynamic only — the registry is
/// untouched and the mode cannot survive a reboot. When true, the mode is
/// written to the registry as the user's chosen configuration. Callers must
/// treat persist=true as a privilege granted only by explicit user
/// confirmation of a visible-working volatile trial.
#[cfg(windows)]
pub fn apply_hz(hz: u32, persist: bool) -> Result<()> {
    let device = active_display_device()?;
    let mut dm = devmode_template()?;
    // Volatile no-op avoidance only: when persisting, the write must happen
    // even if the frequency is already correct — the trial-confirm path
    // calls this with the very rate the volatile trial is scanning out, and
    // the registry write is the entire point of that call.
    if dm.dmDisplayFrequency == hz && !persist {
        return Ok(());
    }
    dm.dmDisplayFrequency = hz;
    dm.dmFields = DM_DISPLAYFREQUENCY | DM_PELSWIDTH | DM_PELSHEIGHT;
    // Validate first: a driver rejection here costs nothing and saves the
    // user from a mode the driver already knows it cannot scan out.
    let test = unsafe {
        ChangeDisplaySettingsExW(device, Some(&dm as *const DEVMODEW), None, CDS_TEST, None)
    };
    if test != DISP_CHANGE_SUCCESSFUL {
        return Err(format!(
            "driver rejected {} Hz in test pass (code {})",
            hz, test.0
        ));
    }
    let flags = if persist { CDS_UPDATEREGISTRY } else { CDS_TYPE(0) };
    let result = unsafe {
        ChangeDisplaySettingsExW(device, Some(&dm as *const DEVMODEW), None, flags, None)
    };
    if result != DISP_CHANGE_SUCCESSFUL {
        return Err(format!(
            "display change to {} Hz failed (code {})",
            hz, result.0
        ));
    }
    Ok(())
}

/// Convenience: revert to the stock mode, volatile. Used by the watchdog —
/// the stock mode is the one state every unit is guaranteed to display.
#[cfg(windows)]
pub fn revert_to_hz(hz: u32) -> Result<()> {
    apply_hz(hz, false).map_err(|e| format!("volatile revert failed: {e}"))
}

// -- non-windows compile-coverage stubs: honest absence, never invoked ------

#[cfg(not(windows))]
pub fn current_mode() -> Result<DisplayMode> {
    Err("display control exists only on Windows".to_owned())
}

#[cfg(not(windows))]
pub fn enumerate_rates(_width: u32, _height: u32) -> Vec<u32> {
    Vec::new()
}

#[cfg(not(windows))]
pub fn apply_hz(_hz: u32, _persist: bool) -> Result<()> {
    Err("display control exists only on Windows".to_owned())
}

#[cfg(not(windows))]
pub fn revert_to_hz(_hz: u32) -> Result<()> {
    Err("display control exists only on Windows".to_owned())
}
