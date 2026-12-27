//! Read true per-display state with correct windows-crate DEVMODE layout.

fn main() {
    use windows::Win32::Graphics::Gdi::{
        EnumDisplayDevicesW, EnumDisplaySettingsExW, DISPLAY_DEVICEW,
        DEVMODEW, ENUM_CURRENT_SETTINGS, ENUM_DISPLAY_SETTINGS_FLAGS,
    };
    let mut index = 0u32;
    loop {
        let mut dd = DISPLAY_DEVICEW::default();
        dd.cb = std::mem::size_of::<DISPLAY_DEVICEW>() as u32;
        if !unsafe { EnumDisplayDevicesW(None, index, &mut dd, 0) }.as_bool() {
            break;
        }
        index += 1;
        if index > 16 {
            break;
        }
        let name: String = dd
            .DeviceName
            .iter()
            .take_while(|c| **c != 0)
            .map(|c| char::from_u32(*c as u32).unwrap_or('?'))
            .collect();
        let active = dd.StateFlags & windows::Win32::Graphics::Gdi::DISPLAY_DEVICE_ATTACHED_TO_DESKTOP
            != windows::Win32::Graphics::Gdi::DISPLAY_DEVICE_STATE_FLAGS(0);
        if !active {
            continue;
        }
        let mut dm = DEVMODEW::default();
        dm.dmSize = std::mem::size_of::<DEVMODEW>() as u16;
        let ok = unsafe {
            EnumDisplaySettingsExW(
                windows::core::PCWSTR(dd.DeviceName.as_ptr()),
                ENUM_CURRENT_SETTINGS,
                &mut dm,
                ENUM_DISPLAY_SETTINGS_FLAGS(0),
            )
        };
        if !ok.as_bool() {
            println!("{name}: enum failed");
            continue;
        }
        // dmPosition and dmDisplayOrientation live in the display union.
        let pos = unsafe { dm.Anonymous1.Anonymous2.dmPosition };
        let orient = unsafe { dm.Anonymous1.Anonymous2.dmDisplayOrientation };
        println!(
            "{name}: {}x{} @ {}Hz pos=({},{}) orient={} bpp={}",
            dm.dmPelsWidth, dm.dmPelsHeight, dm.dmDisplayFrequency,
            pos.x, pos.y, orient.0, dm.dmBitsPerPel
        );
    }
}
