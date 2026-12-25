use minibook_toolkit::icon_render::render_mode_icon;
use minibook_toolkit::mode::Mode;
use std::fs;
use std::path::Path;

fn main() -> Result<(), String> {
    let root = Path::new("assets");
    fs::create_dir_all(root).map_err(|err| format!("create assets dir: {err}"))?;
    for mode in Mode::ALL {
        for size in [16u32, 24, 32, 48, 256] {
            let rgba = render_mode_icon(mode, size);
            let png = encode_png_rgba(&rgba, size, size);
            let path = root.join(format!("{}-{}.png", mode.slug(), size));
            fs::write(&path, png).map_err(|err| format!("write {}: {err}", path.display()))?;
            println!("wrote {}", path.display());
        }
    }
    Ok(())
}

// Minimal standards-compliant PNG writer. It uses zlib stored blocks, avoiding a
// runtime image dependency in the product and keeping asset generation auditable.
fn encode_png_rgba(rgba: &[u8], width: u32, height: u32) -> Vec<u8> {
    let stride = width as usize * 4;
    let mut scanlines = Vec::with_capacity((stride + 1) * height as usize);
    for y in 0..height as usize {
        scanlines.push(0); // filter type: None
        scanlines.extend_from_slice(&rgba[y * stride..(y + 1) * stride]);
    }

    let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut ihdr = Vec::new();
    ihdr.extend_from_slice(&width.to_be_bytes());
    ihdr.extend_from_slice(&height.to_be_bytes());
    ihdr.extend_from_slice(&[8, 6, 0, 0, 0]); // 8-bit RGBA, deflate, adaptive filters, no interlace
    write_chunk(&mut png, b"IHDR", &ihdr);
    write_chunk(&mut png, b"IDAT", &zlib_stored(&scanlines));
    write_chunk(&mut png, b"IEND", &[]);
    png
}

fn write_chunk(output: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    output.extend_from_slice(&(data.len() as u32).to_be_bytes());
    output.extend_from_slice(kind);
    output.extend_from_slice(data);
    let mut crc_data = Vec::with_capacity(4 + data.len());
    crc_data.extend_from_slice(kind);
    crc_data.extend_from_slice(data);
    output.extend_from_slice(&crc32(&crc_data).to_be_bytes());
}

fn zlib_stored(data: &[u8]) -> Vec<u8> {
    let mut out = vec![0x78, 0x01];
    let mut offset = 0usize;
    while offset < data.len() {
        let len = (data.len() - offset).min(65_535);
        let final_block = offset + len == data.len();
        out.push(if final_block { 1 } else { 0 });
        let len16 = len as u16;
        out.extend_from_slice(&len16.to_le_bytes());
        out.extend_from_slice(&(!len16).to_le_bytes());
        out.extend_from_slice(&data[offset..offset + len]);
        offset += len;
    }
    out.extend_from_slice(&adler32(data).to_be_bytes());
    out
}

fn adler32(data: &[u8]) -> u32 {
    const MOD: u32 = 65_521;
    let mut a = 1u32;
    let mut b = 0u32;
    for byte in data {
        a = (a + *byte as u32) % MOD;
        b = (b + a) % MOD;
    }
    (b << 16) | a
}

fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xffff_ffffu32;
    for byte in data {
        crc ^= *byte as u32;
        for _ in 0..8 {
            let mask = 0u32.wrapping_sub(crc & 1);
            crc = (crc >> 1) ^ (0xedb8_8320 & mask);
        }
    }
    !crc
}
