//! One-shot rotation repair: finds active displays with a rotated
//! orientation and restores landscape, preserving every other field of
//! the current devmode byte-conservatively. Uses the windows crate
//! DEVMODEW (correct struct layout — the python ctypes incident is
//! documented in AGENT_LOG).
use windows::Win32::Graphics::Gdi::{
    ChangeDisplaySettingsExW, EnumDisplayDevicesW, EnumDisplaySettingsW, DEVMODEW,
    DISPLAY_DEVICEW, CDS_UPDATEREGISTRY, DISPLAY_DEVICE_ACTIVE, DISP_CHANGE_SUCCESSFUL,
    DM_DISPLAYORIENTATION, DM_PELSHEIGHT, DM_PELSWIDTH, ENUM_CURRENT_SETTINGS,
};

fn devname(d: &DISPLAY_DEVICEW) -> String {
    let end = d.DeviceName.iter().position(|&c| c == 0).unwrap_or(32);
    String::from_utf16_lossy(&d.DeviceName[..end])
}

fn main() {
    let mut fixed = 0u32;
    for i in 0..16u32 {
        let mut dd = DISPLAY_DEVICEW::default();
        dd.cb = core::mem::size_of::<DISPLAY_DEVICEW>() as u32;
        let ok = unsafe { EnumDisplayDevicesW(None, i, &mut dd, 0) };
        if !ok.as_bool() {
            break;
        }
        if dd.StateFlags & DISPLAY_DEVICE_ACTIVE == windows::Win32::Graphics::Gdi::DISPLAY_DEVICE_STATE_FLAGS(0) {
            continue;
        }
        let name = devname(&dd);
        let wide: Vec<u16> = name.encode_utf16().chain(Some(0)).collect();
        let device = windows::core::PCWSTR(wide.as_ptr());
        let mut dm = DEVMODEW::default();
        dm.dmSize = core::mem::size_of::<DEVMODEW>() as u16;
        let ok = unsafe { EnumDisplaySettingsW(device, ENUM_CURRENT_SETTINGS, &mut dm) };
        if !ok.as_bool() {
            println!("{name}: enum failed");
            continue;
        }
        let orient = unsafe { dm.Anonymous1.Anonymous2.dmDisplayOrientation };
        let w = dm.dmPelsWidth;
        let h = dm.dmPelsHeight;
        println!("{name}: {w}x{h} orient={}", orient.0);
        if orient.0 == 0 && w >= h {
            continue;
        }
        unsafe {
            dm.Anonymous1.Anonymous2.dmDisplayOrientation = windows::Win32::Graphics::Gdi::DEVMODE_DISPLAY_ORIENTATION(0);
        }
        // Devmode dimensions are stored post-rotation: a landscape panel
        // always carries width >= height. If rotation left portrait
        // dimensions behind, swap them back — the orientation flag itself
        // never required a swap.
        if dm.dmPelsWidth < dm.dmPelsHeight {
            dm.dmPelsWidth = h;
            dm.dmPelsHeight = w;
        }
        dm.dmFields = DM_DISPLAYORIENTATION | DM_PELSWIDTH | DM_PELSHEIGHT;
        let r = unsafe {
            ChangeDisplaySettingsExW(device, Some(&dm as *const DEVMODEW), None, CDS_UPDATEREGISTRY, None)
        };
        println!(
            "{name}: rotation fix -> {}",
            if r == DISP_CHANGE_SUCCESSFUL { "ok".into() } else { format!("code {}", r.0) }
        );
        if r == DISP_CHANGE_SUCCESSFUL {
            fixed += 1;
        }
    }
    println!("fixed: {fixed}");
}
