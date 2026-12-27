//! Read-only display topology dump: every active adapter output with its
//! current mode and a sample of enumerated landscape modes.
use windows::Win32::Graphics::Gdi::{
    EnumDisplayDevicesW, EnumDisplaySettingsW, DEVMODEW, DISPLAY_DEVICEW,
    DISPLAY_DEVICE_ACTIVE, ENUM_CURRENT_SETTINGS,
};

fn devname(d: &DISPLAY_DEVICEW) -> String {
    let end = d.DeviceName.iter().position(|&c| c == 0).unwrap_or(32);
    String::from_utf16_lossy(&d.DeviceName[..end])
}

fn main() {
    for i in 0..16u32 {
        let mut dd = DISPLAY_DEVICEW::default();
        dd.cb = core::mem::size_of::<DISPLAY_DEVICEW>() as u32;
        let ok = unsafe { EnumDisplayDevicesW(None, i, &mut dd, 0) };
        if !ok.as_bool() {
            break;
        }
        let name = devname(&dd);
        let active = dd.StateFlags & DISPLAY_DEVICE_ACTIVE
            != windows::Win32::Graphics::Gdi::DISPLAY_DEVICE_STATE_FLAGS(0);
        if !active {
            continue;
        }
        let wide: Vec<u16> = name.encode_utf16().chain(Some(0)).collect();
        let device = windows::core::PCWSTR(wide.as_ptr());
        let mut dm = DEVMODEW::default();
        dm.dmSize = core::mem::size_of::<DEVMODEW>() as u16;
        let ok = unsafe { EnumDisplaySettingsW(device, ENUM_CURRENT_SETTINGS, &mut dm) };
        if !ok.as_bool() {
            println!("{name}: current-mode enum failed");
            continue;
        }
        let orient = unsafe { dm.Anonymous1.Anonymous2.dmDisplayOrientation };
        println!(
            "{name}: current {}x{} @ {} Hz orient={}",
            dm.dmPelsWidth, dm.dmPelsHeight, dm.dmDisplayFrequency, orient.0
        );
        // Count landscape modes (width >= height) grouped by resolution.
        let mut modes = std::collections::BTreeSet::new();
        let mut idx = 0u32;
        loop {
            let mut m = DEVMODEW::default();
            m.dmSize = core::mem::size_of::<DEVMODEW>() as u16;
            let num = windows::Win32::Graphics::Gdi::ENUM_DISPLAY_SETTINGS_MODE(idx);
            let ok = unsafe { EnumDisplaySettingsW(device, num, &mut m) };
            if !ok.as_bool() {
                break;
            }
            if m.dmPelsWidth >= m.dmPelsHeight {
                modes.insert((m.dmPelsWidth, m.dmPelsHeight, m.dmDisplayFrequency));
            }
            idx += 1;
            if idx > 400 {
                break;
            }
        }
        let mut res_map: std::collections::BTreeMap<(u32, u32), Vec<u32>> = Default::default();
        for (w, h, hz) in &modes {
            res_map.entry((*w, *h)).or_default().push(*hz);
        }
        println!("{name}: {} landscape modes:", modes.len());
        for ((w, h), mut hzs) in res_map.into_iter().take(6) {
            hzs.sort();
            hzs.dedup();
            println!("  {w}x{h}: {hzs:?}");
        }
    }
}
