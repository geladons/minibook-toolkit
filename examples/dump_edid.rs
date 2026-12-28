//! Read-only dump + decode of the panel's original EDID detailed timing
//! descriptors. The deep-digging fact base: what timings CHUWI actually
//! declared for this panel at the factory.
fn main() {
    use winreg::enums::{HKEY_LOCAL_MACHINE, KEY_READ};
    let Some(instance) = minibook_toolkit::displayunlock::active_panel_instance() else {
        eprintln!("No unique panel");
        return;
    };
    let path = format!(
        r"SYSTEM\CurrentControlSet\Enum\DISPLAY\{}\Device Parameters",
        instance
    );
    let key = match winreg::RegKey::predef(HKEY_LOCAL_MACHINE).open_subkey_with_flags(path, KEY_READ) {
        Ok(k) => k,
        Err(e) => {
            println!("open failed: {e}");
            return;
        }
    };
    let raw = match key.get_raw_value("EDID") {
        Ok(v) => v.bytes,
        Err(e) => {
            println!("read failed: {e}");
            return;
        }
    };
    println!("edid length: {}", raw.len());
    if raw.len() < 128 {
        return;
    }
    // Vendor/product
    let mfr = ((raw[8] as u16) << 8) | raw[9] as u16;
    let c1 = (((mfr >> 10) & 0x1f) as u8 + 64) as char;
    let c2 = (((mfr >> 5) & 0x1f) as u8 + 64) as char;
    let c3 = ((mfr & 0x1f) as u8 + 64) as char;
    let prod = u16::from_le_bytes([raw[10], raw[11]]);
    println!("vendor: {c1}{c2}{c3} product: {prod:04x} week: {} year: {}", raw[16], raw[17] as u32 + 1990);
    // Detailed timing descriptors: 4 x 18 bytes starting at offset 54
    for slot in 0..4 {
        let base = 54 + slot * 18;
        let d = &raw[base..base + 18];
        let clock = u16::from_le_bytes([d[0], d[1]]);
        if clock == 0 {
            let tag = d[3];
            if tag == 0x10 {
                println!("slot{slot}: dummy");
            } else if d[0] == 0 && d[1] == 0 {
                println!("slot{slot}: descriptor tag {tag:#x} text/other");
            }
            continue;
        }
        let h_active = d[2] as u32 + (((d[4] >> 4) as u32) << 8);
        let h_blank = d[3] as u32 + (((d[4] & 0x0f) as u32) << 8);
        let v_active = d[5] as u32 + (((d[7] >> 4) as u32) << 8);
        let v_blank = d[6] as u32 + (((d[7] & 0x0f) as u32) << 8);
        let h_fp = d[8] as u32 + (((d[11] >> 6) as u32 & 0x3) << 8);
        let h_sync = d[9] as u32 + (((d[11] >> 4) as u32 & 0x3) << 8);
        let v_fp = (d[10] >> 4) as u32 + (((d[11] >> 2) as u32 & 0x3) << 4);
        let v_sync = (d[10] & 0x0f) as u32 + ((d[11] as u32 & 0x3) << 4);
        let htotal = h_active + h_blank;
        let vtotal = v_active + v_blank;
        let hz = clock as f64 * 10_000.0 / (htotal as f64 * vtotal as f64);
        println!(
            "slot{slot}: {}x{} clock={}khz fp={}/{} sync={}/{} totals={}x{} refresh={hz:.2}Hz",
            h_active, v_active, clock as u32 * 10, h_fp, v_fp, h_sync, v_sync, htotal, vtotal
        );
    }
    // Extension block at offset 128: CTA-861 or other — scan for detailed
    // timings in its descriptor area (starts at byte 4 of the extension
    // for CTA blocks, up to the DTD boundary given in byte 2).
    if raw.len() >= 256 {
        let ext = &raw[128..256];
        println!("extension tag: {:#x} rev: {}", ext[0], ext[1]);
        if ext[0] == 0x02 {
            let dtd_start = ext[2] as usize;
            println!("cta dtd offset: {dtd_start}");
            let mut off = dtd_start.max(4);
            let mut n = 0;
            while off + 18 <= 127 && n < 4 {
                let d = &ext[off..off + 18];
                let clock = u16::from_le_bytes([d[0], d[1]]) as u32;
                if clock == 0 {
                    break;
                }
                let h_active = d[2] as u32 + (((d[4] >> 4) as u32) << 8);
                let h_blank = d[3] as u32 + (((d[4] & 0x0f) as u32) << 8);
                let v_active = d[5] as u32 + (((d[7] >> 4) as u32) << 8);
                let v_blank = d[6] as u32 + (((d[7] & 0x0f) as u32) << 8);
                let h_fp = d[8] as u32;
                let h_sync = d[9] as u32;
                let v_fp = (d[10] >> 4) as u32;
                let v_sync = (d[10] & 0x0f) as u32;
                let htotal = h_active + h_blank;
                let vtotal = v_active + v_blank;
                let hz = clock as f64 * 10_000.0 / (htotal as f64 * vtotal as f64);
                println!(
                    "ext dtd{n}: {}x{} clock={}khz fp={}/{} sync={}/{} totals={}x{} refresh={hz:.2}Hz",
                    h_active, v_active, clock * 10, h_fp, v_fp, h_sync, v_sync, htotal, vtotal
                );
                off += 18;
                n += 1;
            }
        }
    }
    // Hex of first two descriptor slots for the log
    print!("slot0 hex:");
    for b in &raw[54..72] {
        print!(" {b:02x}");
    }
    println!();
}
