//! Display mode reconnaissance probe: enumerate every mode the driver
//! advertises for the primary display, the current mode, and the raw EDID
//! bytes when reachable through the registry. Read-only — this probe changes
//! nothing. The round-16 refresh-unlock feature design depends on these
//! facts: whether 60/75/90 Hz already exist in the enumeration (then the
//! feature is a safe switch, no EDID surgery) or not (then CRU-style EDID
//! override is the only path, with all the caution that implies).

#[cfg(windows)]
fn main() {
    use windows::Win32::Graphics::Gdi::{
        EnumDisplaySettingsW, EnumDisplayDevicesW, DEVMODEW, DISPLAY_DEVICEW,
        ENUM_CURRENT_SETTINGS, ENUM_DISPLAY_SETTINGS_MODE,
    };

    unsafe {
        // --- enumerate display devices -------------------------------------
        let mut device_index = 0u32;
        loop {
            let mut dd = DISPLAY_DEVICEW::default();
            dd.cb = std::mem::size_of::<DISPLAY_DEVICEW>() as u32;
            if !EnumDisplayDevicesW(None, device_index, &mut dd, 0).as_bool() {
                break;
            }
            let name = widestring(&dd.DeviceName);
            let dev_string = widestring(&dd.DeviceString);
            let active = (dd.StateFlags.0 & 0x1) != 0; // DISPLAY_DEVICE_ACTIVE
            println!(
                "device {device_index}: {name} active={active} \"{dev_string}\""
            );

            if active {
                // current mode
                let mut dm = DEVMODEW::default();
                dm.dmSize = std::mem::size_of::<DEVMODEW>() as u16;
                if EnumDisplaySettingsW(
                    windows::core::PCWSTR(dd.DeviceName.as_ptr()),
                    ENUM_CURRENT_SETTINGS,
                    &mut dm,
                )
                .as_bool()
                {
                    println!(
                        "  CURRENT: {}x{} @ {} Hz",
                        dm.dmPelsWidth, dm.dmPelsHeight, dm.dmDisplayFrequency
                    );
                }

                // all enumerated modes — collect unique (w,h,hz) triples
                let mut modes: Vec<(u32, u32, u32)> = Vec::new();
                let mut mode_index = 0u32;
                loop {
                    let mut m = DEVMODEW::default();
                    m.dmSize = std::mem::size_of::<DEVMODEW>() as u16;
                    if !EnumDisplaySettingsW(
                        windows::core::PCWSTR(dd.DeviceName.as_ptr()),
                        ENUM_DISPLAY_SETTINGS_MODE(mode_index),
                        &mut m,
                    )
                    .as_bool()
                    {
                        break;
                    }
                    modes.push((m.dmPelsWidth, m.dmPelsHeight, m.dmDisplayFrequency));
                    mode_index += 1;
                    if mode_index > 500 {
                        break;
                    }
                }
                modes.sort();
                modes.dedup();
                println!("  enumerated modes ({} unique):", modes.len());
                let native_w = modes.iter().map(|m| m.0).max().unwrap_or(0);
                for (w, h, hz) in &modes {
                    if *w == native_w {
                        println!("    NATIVE-RES {w}x{h} @ {hz} Hz");
                    }
                }
                let hz_set: std::collections::BTreeSet<u32> =
                    modes.iter().map(|m| m.2).collect();
                println!("  all refresh rates across modes: {hz_set:?}");
            }
            device_index += 1;
            if device_index > 8 {
                break;
            }
        }
    }

    // --- EDID blocks from the registry -------------------------------------
    println!("\n--- EDID registry scan ---");
    let base = winreg::RegKey::predef(winreg::enums::HKEY_LOCAL_MACHINE);
    if let Ok(display_key) = base.open_subkey(r"SYSTEM\CurrentControlSet\Enum\DISPLAY") {
        for vendor in display_key.enum_keys().flatten() {
            if let Ok(vkey) = display_key.open_subkey(&vendor) {
                for instance in vkey.enum_keys().flatten() {
                    if let Ok(ikey) = vkey.open_subkey(&instance) {
                        if let Ok(params) = ikey.open_subkey("Device Parameters") {
                            if let Ok(edid) = params.get_raw_value("EDID") {
                                println!("{vendor}\\{instance}: EDID {} bytes", edid.bytes.len());
                                if edid.bytes.len() >= 128 {
                                    print_edid_summary(&edid.bytes);
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

#[cfg(windows)]
fn widestring(field: &[u16]) -> String {
    let end = field.iter().position(|c| *c == 0).unwrap_or(field.len());
    String::from_utf16_lossy(&field[..end])
}

/// Parse the base EDID block far enough to answer one question honestly:
/// what refresh rates does the panel itself claim at native resolution?
#[cfg(windows)]
fn print_edid_summary(edid: &[u8]) {
    // Manufacturer + product
    let mfr = ((edid[8] as u16) << 8) | edid[9] as u16;
    let c1 = ((mfr >> 10) & 0x1f) as u8 + b'A' - 1;
    let c2 = ((mfr >> 5) & 0x1f) as u8 + b'A' - 1;
    let c3 = (mfr & 0x1f) as u8 + b'A' - 1;
    let product = u16::from_le_bytes([edid[10], edid[11]]);
    println!(
        "  manufacturer: {}{}{} product 0x{product:04x} year {}",
        c1 as char, c2 as char, c3 as char,
        edid[17] as u16 + 1990
    );
    // Detailed timing descriptors start at byte 54, four 18-byte slots.
    for slot in 0..4 {
        let base = 54 + slot * 18;
        let pixel_clock = u16::from_le_bytes([edid[base], edid[base + 1]]) as u32 * 10_000;
        if pixel_clock == 0 {
            // display descriptor, not a timing — check for monitor name
            if edid[base + 3] == 0xfc {
                let name: String = edid[base + 5..base + 18]
                    .iter()
                    .take_while(|b| **b != 0x0a)
                    .filter(|b| b.is_ascii_graphic() || **b == b' ')
                    .map(|b| *b as char)
                    .collect();
                println!("  monitor name: \"{}\"", name.trim());
            }
            continue;
        }
        let h_active = edid[base + 2] as u32 + (((edid[base + 4] as u32) >> 4) & 0xf) * 256;
        let h_blank = edid[base + 3] as u32 + ((edid[base + 4] as u32 & 0xf)) * 256;
        let v_active = edid[base + 5] as u32 + (((edid[base + 7] as u32) >> 4) & 0xf) * 256;
        let v_blank = edid[base + 6] as u32 + ((edid[base + 7] as u32 & 0xf)) * 256;
        let h_total = h_active + h_blank;
        let v_total = v_active + v_blank;
        if h_total > 0 && v_total > 0 {
            let refresh = pixel_clock as f64 / (h_total as f64 * v_total as f64);
            println!(
                "  timing slot {slot}: {h_active}x{v_active} @ {refresh:.2} Hz (pclk {} kHz, totals {h_total}x{v_total})",
                pixel_clock / 1000
            );
        }
    }
    // extension blocks?
    println!("  extension blocks: {}", edid[126]);
}

#[cfg(not(windows))]
fn main() {
    println!("windows-only probe");
}
