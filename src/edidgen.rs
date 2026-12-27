//! EDID construction for the refresh-unlock ladder (round 16).
//!
//! The MiniBook X internal panel is physically a portrait 1200x1920 DSI
//! panel; the Intel driver rotates the desktop to landscape 1920x1200 and
//! exposes the panel to Windows as a generic MS_0000 monitor whose registry
//! EDID is a nearly-empty synthetic stub. The stock enumeration therefore
//! offers exactly one refresh rate — 50 Hz — even though community evidence
//! (linux-minibook-x, muxup's MiniBook X notes) shows the panel hardware
//! accepts 60 and in some units up to 90 Hz: CHUWI locked 50 because a
//! fraction of panels show white-line artifacts at 60, so whether a given
//! unit tolerates more is a manufacturing lottery.
//!
//! This module builds a complete, checksummed EDID base block whose four
//! detailed timing descriptors are the ladder 50/60/75/90 at the panel's
//! native portrait geometry, timed per CVT reduced blanking — the exact
//! timing family CRU's "Exact reduced" produced in the documented working
//! case (1200x1920 @ 60 Hz → 159.12 MHz pixel clock, 1360x1950 totals —
//! reproduced by unit test below). Everything here is pure math: no I/O,
//! no registry, no hardware contact — the write path lives elsewhere.

/// One detailed timing in the quantities EDID stores: active pixels/lines,
/// blanking totals and sync placement. Pixels are panel-native orientation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Timing {
    pub pixel_clock_khz: u32,
    pub h_active: u32,
    pub h_blank: u32,
    pub v_active: u32,
    pub v_blank: u32,
    pub h_front_porch: u32,
    pub h_sync: u32,
    pub v_front_porch: u32,
    pub v_sync: u32,
}

impl Timing {
    pub fn h_total(&self) -> u32 {
        self.h_active + self.h_blank
    }
    pub fn v_total(&self) -> u32 {
        self.v_active + self.v_blank
    }
    pub fn refresh_millihz(&self) -> u32 {
        let denom = self.h_total() as u64 * self.v_total() as u64;
        if denom == 0 {
            return 0;
        }
        ((self.pixel_clock_khz as u64 * 1_000_000) / denom) as u32
    }
}

/// CVT reduced-blanking timing for an exact integer refresh rate.
///
/// Horizontal geometry is fixed by the standard: front porch 48, sync 32,
/// back porch 80 — blank 160. Vertical uses front porch 3 and sync 5 with
/// the back porch taking the remainder of the smallest blank that still
/// yields the exact rate, mirroring what CRU's "Exact reduced" computes.
/// The minimal vertical blank is 30 lines, the value the documented working
/// MiniBook X 60 Hz mode used (vtotal 1950 for 1920 active).
pub fn exact_reduced(h_active: u32, v_active: u32, refresh_hz: u32) -> Timing {
    let h_blank = 160u32;
    let h_total = h_active + h_blank;
    // Smallest vertical blank that keeps timing legal; then nudge upward
    // until the resulting pixel clock reproduces the requested rate after
    // the 10 kHz quantization EDID detailed timings are stored in —
    // otherwise the stored clock decodes to a slightly off-integer refresh,
    // which is exactly what "Exact reduced" exists to avoid.
    let mut v_blank = 30u32;
    let clock_khz = loop {
        let v_total = v_active + v_blank;
        let exact = h_total as u64 * v_total as u64 * refresh_hz as u64;
        // exact is pixels per second; kHz is /1000
        let khz = exact / 1000;
        let rounded = ((khz + 9) / 10) * 10;
        let decoded_millihz =
            (rounded as u64 * 1_000_000) / (h_total as u64 * v_total as u64);
        let target_millihz = refresh_hz as u64 * 1000;
        let error = decoded_millihz.abs_diff(target_millihz);
        if error <= 20 {
            break rounded as u32;
        }
        v_blank += 1;
        if v_blank > 400 {
            break rounded as u32;
        }
    };
    Timing {
        pixel_clock_khz: clock_khz,
        h_active,
        h_blank,
        v_active,
        v_blank,
        h_front_porch: 48,
        h_sync: 32,
        v_front_porch: 3,
        v_sync: 5,
    }
}

/// Serialize one timing into the 18-byte EDID detailed timing descriptor.
pub fn write_dtd(t: &Timing, out: &mut [u8]) {
    debug_assert_eq!(out.len(), 18);
    out[0] = ((t.pixel_clock_khz / 10) & 0xff) as u8;
    out[1] = (((t.pixel_clock_khz / 10) >> 8) & 0xff) as u8;
    out[2] = (t.h_active & 0xff) as u8;
    out[3] = (t.h_blank & 0xff) as u8;
    out[4] = ((((t.h_active >> 8) & 0xf) << 4) | ((t.h_blank >> 8) & 0xf)) as u8;
    out[5] = (t.v_active & 0xff) as u8;
    out[6] = (t.v_blank & 0xff) as u8;
    out[7] = ((((t.v_active >> 8) & 0xf) << 4) | ((t.v_blank >> 8) & 0xf)) as u8;
    out[8] = (t.h_front_porch & 0xff) as u8;
    out[9] = (t.h_sync & 0xff) as u8;
    out[10] = ((((t.h_front_porch >> 8) & 0xf) << 4) | ((t.h_sync >> 8) & 0xf)) as u8;
    out[11] = (((t.v_front_porch & 0xf) << 4) | (t.v_sync & 0xf)) as u8;
    // physical size in mm — 150x240 mm portrait panel, matches the stock stub
    out[12] = 150u8;
    out[13] = 240u8;
    out[14] = 0;
    out[15] = 0;
    out[16] = 0;
    // separate digital sync, positive polarities — the eDP/DSI norm
    out[17] = 0x18;
}

/// Build the complete 128-byte EDID base block for the refresh ladder.
/// `timings` must lead with the stock 50 Hz mode so the override never
/// removes the only mode known to work on every unit.
pub fn build_base_block(timings: &[Timing]) -> [u8; 128] {
    let mut edid = [0u8; 128];
    edid[0..8].copy_from_slice(&[0x00, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x00]);
    // manufacturer: copy the stock stub's 0x367F — the synthetic ID Windows
    // already associates with this panel; keeping it avoids confusing any
    // driver-side matching while the content changes underneath.
    edid[8] = 0x36;
    edid[9] = 0x7f;
    edid[10] = 0x00; // product code
    edid[11] = 0x00;
    // serial 1, week unset, year 2002 — mirror the stub's vintage so the
    // override reads as the same monitor generation, not a new device.
    edid[12] = 0x01;
    edid[16] = 0x00;
    edid[17] = 0x0c;
    edid[18] = 0x01; // EDID version 1.3
    edid[19] = 0x03;
    edid[20] = 0xa5; // digital input, as the stock stub
    edid[21] = 0x0f; // 15 cm wide (portrait panel)
    edid[22] = 0x18; // 24 cm tall
    edid[23] = 0x78; // gamma 2.2
    edid[24] = 0x2f; // preferred timing in first detailed slot
    // chromaticity coordinates — copy the stub's plausible values verbatim
    edid[25..35].copy_from_slice(&[0x00, 0x00, 0xa0, 0x57, 0x49, 0x9b, 0x26, 0x10, 0x48, 0x4f]);
    // established timings: none claimed (the ladder is detailed-only)
    edid[35] = 0x00;
    edid[36] = 0x00;
    edid[37] = 0x00;
    // standard timings: all unused (0x01 filler)
    for byte in &mut edid[38..54] {
        *byte = 0x01;
    }
    // detailed timing descriptors: up to four ladder entries
    for (index, timing) in timings.iter().take(4).enumerate() {
        let base = 54 + index * 18;
        write_dtd(timing, &mut edid[base..base + 18]);
    }
    edid[126] = 0x00; // no extension blocks
    edid[127] = 0x00; // checksum placeholder
    let sum: u32 = edid[..127].iter().map(|b| *b as u32).sum();
    edid[127] = ((256 - (sum % 256)) % 256) as u8;
    edid
}

/// Byte-conservative override construction — the lesson of round 16's
/// black-screen incident. The synthetic base block parsed correctly yet the
/// Intel driver could not attach the panel across a driver restart or boot:
/// EDID overrides are read at every driver init, and the driver's panel
/// integration depends on bytes a synthetic block does not carry.
///
/// The proven-working method (what CRU does) is the opposite: take the
/// monitor's own EDID bytes verbatim and rewrite ONLY the detailed timing
/// descriptor slots. Everything else — header, vendor fields, chromaticity,
/// feature bits, extension bytes — stays byte-identical, so whatever the
/// driver depends on is preserved whether or not we understand it.
///
/// `original` is the registry EDID blob exactly as read (128 or 256 bytes
/// on this machine). Returns the full override blob at the same length.
/// Returns None when the input is structurally unusable.
pub fn patch_detailed_timings(original: &[u8], timings: &[Timing]) -> Option<Vec<u8>> {
    if original.len() < 128 || timings.is_empty() || timings.len() > 4 {
        return None;
    }
    // Verify the original is an EDID at all: fixed 8-byte header.
    const HEADER: [u8; 8] = [0x00, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x00];
    if original[..8] != HEADER {
        return None;
    }
    let mut out = original.to_vec();
    // Rewrite the detailed timing slots at bytes 54..126 — four 18-byte
    // descriptors. Slots beyond the ladder are zeroed (a zeroed slot is
    // defined as unused by the standard, never as a phantom mode).
    for slot in 0..4 {
        let base = 54 + slot * 18;
        if let Some(timing) = timings.get(slot) {
            write_dtd(timing, &mut out[base..base + 18]);
        } else {
            out[base..base + 18].fill(0);
        }
    }
    // Recompute the base-block checksum; extension bytes are untouched, so
    // their checksums remain valid by construction.
    out[127] = 0;
    let sum: u32 = out[..127].iter().map(|b| *b as u32).sum();
    out[127] = ((256 - (sum % 256)) % 256) as u8;
    Some(out)
}

/// The canonical ladder for this panel: stock 50 plus experimental
/// 60/75/90, all at native portrait geometry.
pub fn ladder_timings() -> Vec<Timing> {
    [50u32, 60, 75, 90]
        .iter()
        .map(|rate| exact_reduced(1200, 1920, *rate))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_reduced_reproduces_documented_working_case() {
        // muxup's MiniBook X notes document CRU "Exact reduced" for
        // 1200x1920 @ 60 Hz producing pixel clock 159.12 MHz and horizontal
        // 117 kHz — i.e. totals 1360x1950. Our math must reproduce that
        // exactly, or we are not generating the same timing family that was
        // proven on real hardware.
        let t = exact_reduced(1200, 1920, 60);
        assert_eq!(t.h_total(), 1360);
        assert_eq!(t.v_total(), 1950);
        assert_eq!(t.pixel_clock_khz, 159_120);
        assert_eq!(t.refresh_millihz(), 60_000);
    }

    #[test]
    fn ladder_rates_decode_back_to_integer_refresh() {
        for rate in [50u32, 60, 75, 90] {
            let t = exact_reduced(1200, 1920, rate);
            let decoded = t.refresh_millihz();
            let error = decoded.abs_diff(rate * 1000);
            assert!(
                error <= 20,
                "rate {rate}: decoded {decoded} millihz, error {error}"
            );
        }
    }

    #[test]
    fn edid_checksum_is_valid() {
        let edid = build_base_block(&ladder_timings());
        let sum: u32 = edid.iter().map(|b| *b as u32).sum();
        assert_eq!(sum % 256, 0, "EDID checksum byte must zero the sum");
    }

    #[test]
    fn first_slot_is_stock_50hz() {
        let timings = ladder_timings();
        assert_eq!(timings[0].refresh_millihz(), 50_000);
        let edid = build_base_block(&timings);
        // slot 0 pixel clock bytes reproduce the 50 Hz clock
        let clock_units = edid[54] as u32 | ((edid[55] as u32) << 8);
        let khz = clock_units * 10;
        assert_eq!(khz, timings[0].pixel_clock_khz);
    }

    #[test]
    fn patch_preserves_everything_except_timing_slots() {
        // Construct a fake original with distinctive bytes everywhere, then
        // verify only bytes 54..126 changed and the checksum is valid.
        let mut original = [0xABu8; 256];
        original[..8].copy_from_slice(&[0x00, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x00]);
        let patched = patch_detailed_timings(&original, &ladder_timings()).unwrap();
        assert_eq!(patched.len(), 256);
        for i in 0..54 {
            assert_eq!(patched[i], original[i], "byte {} must be preserved", i);
        }
        for i in 128..256 {
            assert_eq!(patched[i], original[i], "extension byte {} preserved", i);
        }
        let sum: u32 = patched[..128].iter().map(|b| *b as u32).sum();
        assert_eq!(sum % 256, 0, "patched base checksum valid");
    }

    #[test]
    fn patch_first_slot_is_stock_50() {
        let mut original = [0u8; 128];
        original[..8].copy_from_slice(&[0x00, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x00]);
        let patched = patch_detailed_timings(&original, &ladder_timings()).unwrap();
        let clock_units = patched[54] as u32 | ((patched[55] as u32) << 8);
        assert_eq!(clock_units * 10, exact_reduced(1200, 1920, 50).pixel_clock_khz);
    }

    #[test]
    fn patch_rejects_non_edid_input() {
        assert!(patch_detailed_timings(&[0u8; 128], &ladder_timings()).is_none());
        assert!(patch_detailed_timings(&[0u8; 64], &ladder_timings()).is_none());
    }

    #[test]
    fn dtd_round_trips_horizontal_geometry() {
        let t = exact_reduced(1200, 1920, 75);
        let mut bytes = [0u8; 18];
        write_dtd(&t, &mut bytes);
        let h_active = bytes[2] as u32 + (((bytes[4] as u32) >> 4) & 0xf) * 256;
        let h_blank = bytes[3] as u32 + ((bytes[4] as u32) & 0xf) * 256;
        assert_eq!(h_active, 1200);
        assert_eq!(h_blank, 160);
        let v_active = bytes[5] as u32 + (((bytes[7] as u32) >> 4) & 0xf) * 256;
        let v_blank = bytes[6] as u32 + ((bytes[7] as u32) & 0xf) * 256;
        assert_eq!(v_active, 1920);
        assert_eq!(v_blank, t.v_blank);
    }
}
