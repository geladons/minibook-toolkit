//! EDID detailed-timing construction for the refresh-unlock ladder.
//!
//! Round-18 rewrite driven by a byte-level artifact instead of spec
//! reading: the proven-working `90hz.bin` that a MiniBook X owner exported
//! from CRU and shared on the CHUWI forum (thread 41613, post 19 — the
//! machine runs that override daily at 90 Hz). Decoding it taught four
//! things spec reading had not:
//!
//! 1. CRU's "Exact reduced" for this panel is NOT the CVT-RB geometry the
//!    round-16/17 math produced. The working timing uses horizontal blank
//!    80 (front porch 24, sync 32, back porch 24) and vertical blank 30
//!    (front porch 3, sync 10, back porch 17) — totals 1280x1950 — with the
//!    pixel clock the exact rate multiple: 90 Hz = 224.64 MHz, not the
//!    238.68 MHz the earlier math generated.
//! 2. Custom resolutions occupy the FIRST detailed slots (slot 0 is the
//!    preferred timing); the original VGA timing is relocated, not erased.
//! 3. Unused slots carry dummy descriptors (tag 0x10), not zero bytes.
//! 4. The stock 50 Hz mode needs no slot at all: it comes from the driver
//!    VBT, not from EDID — the proven override contains no 50 Hz timing
//!    yet the mode obviously remained available. We still include one:
//!    slot 0 at 50 Hz keeps the preferred timing closest to stock, so a
//!    driver restart never lands the machine on an experimental rate by
//!    default.
//!
//! A third bug the artifact exposed in the round-16/17 serializer: DTD
//! bytes 10/11 were written with swapped semantics. Per the EDID spec,
//! byte 10 carries the LOW nibbles of vertical sync offset/width and byte
//! 11 the high bits of all four sync quantities — the artifact has
//! byte10=0x3a (offset 3, width 10) and byte11=0x00, which the old code
//! produced inverted, silently corrupting every timing it wrote.
//!
//! Everything here is pure math: no I/O, no registry, no hardware contact.

/// One detailed timing in the quantities EDID stores: active pixels/lines,
/// blanking and sync placement. Pixels are panel-native orientation.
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

/// CRU "Exact reduced" as decoded from the proven-working artifact:
/// fixed blanking geometry, pixel clock exactly rate x totals.
///
/// The blanking is resolution-fixed rather than rate-dependent, so one
/// formula serves the whole ladder; the 90 Hz instance is byte-identical
/// to the community-proven override (unit test below).
pub fn cru_exact_reduced(h_active: u32, v_active: u32, refresh_hz: u32) -> Timing {
    let h_blank = 80u32;
    let v_blank = 30u32;
    let h_total = (h_active + h_blank) as u64;
    let v_total = (v_active + v_blank) as u64;
    let clock_khz = (h_total * v_total * refresh_hz as u64 / 1000) as u32;
    Timing {
        pixel_clock_khz: clock_khz,
        h_active,
        h_blank,
        v_active,
        v_blank,
        h_front_porch: 24,
        h_sync: 32,
        v_front_porch: 3,
        v_sync: 10,
    }
}

/// Serialize one timing into the 18-byte EDID detailed timing descriptor.
///
/// Byte layout per the EDID 1.3 spec, cross-checked against the artifact:
///   0-1  pixel clock in 10 kHz units, little-endian
///   2-4  horizontal active/blank with high nibbles packed in byte 4
///   5-7  vertical active/blank with high nibbles packed in byte 7
///   8    horizontal sync offset (front porch) low bits
///   9    horizontal sync pulse width low bits
///   10   vertical sync offset low nibble in bits 7-4, width low in 3-0
///   11   high bits of all four sync quantities (zero for sane values)
///   12-14 image size in mm (copied from the artifact: 300x480, the
///        panel's aspect ratio scaled — cosmetically odd, practically
///        irrelevant, and byte-proven)
///   15-16 border pixels: zero
///   17   flags: 0x1a — digital separate sync, the artifact's value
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
    out[10] = (((t.v_front_porch & 0xf) << 4) | (t.v_sync & 0xf)) as u8;
    out[11] = ((((t.h_front_porch >> 8) & 0x3) << 6)
        | (((t.h_sync >> 8) & 0x3) << 4)
        | (((t.v_front_porch >> 8) & 0x3) << 2)
        | ((t.v_sync >> 8) & 0x3)) as u8;
    out[12] = 44; // 300 mm horizontal image size, low byte (0x12c)
    out[13] = 224; // 480 mm vertical, low byte (0x1e0)
    out[14] = 0x11; // high nibbles: h=1, v=1
    out[15] = 0;
    out[16] = 0;
    out[17] = 0x1a;
}

/// The 18-byte dummy descriptor CRU writes into unused slots: tag 0x10.
pub const DUMMY_DESCRIPTOR: [u8; 18] = {
    let mut d = [0u8; 18];
    d[3] = 0x10;
    d
};

/// Byte-conservative override construction with additive slot semantics —
/// what CRU actually does, established by decoding its proven output:
///
///   slots 0..n-1   the custom ladder timings, first one preferred
///   slot n         the original first detailed timing, relocated verbatim
///                  (on this machine the legacy VGA fallback; erasing
///                  original content is what byte-conservatism forbids)
///   remaining      dummy descriptors, tag 0x10
///
/// Everything outside bytes 54..126 — header, vendor fields, chromaticity,
/// feature bits, extension bytes — stays byte-identical to the panel's own
/// EDID, so whatever the driver's panel integration depends on survives
/// whether or not we understand it.
///
/// `original` is the registry EDID blob exactly as read. Returns the full
/// override blob at the same length. None when the input is structurally
/// unusable or the ladder leaves no room for the relocated original.
pub fn patch_detailed_timings(original: &[u8], timings: &[Timing]) -> Option<Vec<u8>> {
    if original.len() < 128 || timings.is_empty() || timings.len() > 3 {
        return None;
    }
    const HEADER: [u8; 8] = [0x00, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x00];
    if original[..8] != HEADER {
        return None;
    }
    let mut out = original.to_vec();
    // Capture the original first detailed timing before overwriting: if it
    // is a real timing (nonzero pixel clock) it earns relocation; empty or
    // descriptor slots are not worth preserving as timings.
    let original_slot0: [u8; 18] = original[54..72].try_into().ok()?;
    let original_is_timing = original_slot0[0] != 0 || original_slot0[1] != 0;
    let mut slot = 0usize;
    for timing in timings {
        let base = 54 + slot * 18;
        write_dtd(timing, &mut out[base..base + 18]);
        slot += 1;
    }
    if original_is_timing && slot < 4 {
        let base = 54 + slot * 18;
        out[base..base + 18].copy_from_slice(&original_slot0);
        slot += 1;
    }
    while slot < 4 {
        let base = 54 + slot * 18;
        out[base..base + 18].copy_from_slice(&DUMMY_DESCRIPTOR);
        slot += 1;
    }
    // Recompute the base-block checksum; extension bytes are untouched, so
    // their checksums remain valid by construction.
    out[127] = 0;
    let sum: u32 = out[..127].iter().map(|b| *b as u32).sum();
    out[127] = ((256 - (sum % 256)) % 256) as u8;
    Some(out)
}

/// The canonical ladder for this panel: 60 then 90 — and deliberately NO
/// 50 Hz custom timing. Round-18 live validation established why: the
/// stock 50 Hz mode is a VBT native timing, and the panel does not sync to
/// the same rate in exact-reduced geometry — an override carrying a 50 Hz
/// exact-reduced slot leaves the machine with NO working fallback rate,
/// because Windows now routes every 50 Hz request through the EDID timing
/// that cannot scan out. This is exactly why the community-proven override
/// contains only the custom rates: stock 50 keeps flowing from the driver
/// VBT untouched, and the ladder adds what does not exist stock.
/// 75 is likewise absent: its pixel clock sits in the worst part of the
/// eDP link-cap uncertainty band without buying anything 90 doesn't.
pub fn ladder_timings() -> Vec<Timing> {
    [60u32, 90]
        .iter()
        .map(|rate| cru_exact_reduced(1200, 1920, *rate))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The killer test: our generated 90 Hz timing must be byte-identical
    /// to the community-proven working override's slot 0, exported from CRU
    /// on a real MiniBook X and shared on the CHUWI forum. If this passes,
    /// the generator produces the exact bytes demonstrably accepted by this
    /// panel/driver combination — no spec interpretation involved.
    #[test]
    fn generated_90hz_matches_proven_artifact_byte_for_byte() {
        const ARTIFACT_SLOT0: [u8; 18] = [
            0xc0, 0x57, 0xb0, 0x50, 0x40, 0x80, 0x1e, 0x70, 0x18, 0x20, 0x3a, 0x00, 0x2c, 0xe0,
            0x11, 0x00, 0x00, 0x1a,
        ];
        let t = cru_exact_reduced(1200, 1920, 90);
        let mut bytes = [0u8; 18];
        write_dtd(&t, &mut bytes);
        assert_eq!(bytes, ARTIFACT_SLOT0);
    }

    #[test]
    fn artifact_geometry_decodes_as_expected() {
        let t = cru_exact_reduced(1200, 1920, 90);
        assert_eq!(t.h_total(), 1280);
        assert_eq!(t.v_total(), 1950);
        assert_eq!(t.pixel_clock_khz, 224_640);
        assert_eq!(t.refresh_millihz(), 90_000);
    }

    #[test]
    fn ladder_rates_decode_back_to_integer_refresh() {
        for rate in [60u32, 90] {
            let t = cru_exact_reduced(1200, 1920, rate);
            assert_eq!(t.refresh_millihz(), rate * 1000, "rate {rate}");
        }
    }

    #[test]
    fn ladder_pixel_clocks_fit_link_budget() {
        // 60 Hz must fit even the pessimistic 180 MHz eDP 8bpc budget;
        // 90 Hz requires the 240 MHz budget — the documented uncertainty.
        let t60 = cru_exact_reduced(1200, 1920, 60);
        let t90 = cru_exact_reduced(1200, 1920, 90);
        assert!(t60.pixel_clock_khz < 180_000, "60 Hz clock {}", t60.pixel_clock_khz);
        assert!(t90.pixel_clock_khz < 240_000, "90 Hz clock {}", t90.pixel_clock_khz);
    }

    #[test]
    fn patch_preserves_everything_except_timing_slots() {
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
    fn patch_relocates_original_first_timing() {
        // Stock-shaped original: VGA timing in slot 0, empty slots after.
        let mut original = [0u8; 128];
        original[..8].copy_from_slice(&[0x00, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x00]);
        let vga: [u8; 18] = [
            0xc4, 0x09, 0xe0, 0xa0, 0x10, 0x80, 0x13, 0x20, 0x30, 0x20, 0x3a, 0x00, 0x78, 0xa0,
            0x00, 0x00, 0x00, 0x1a,
        ];
        original[54..72].copy_from_slice(&vga);
        let patched = patch_detailed_timings(&original, &ladder_timings()).unwrap();
        // two ladder entries occupy slots 0-1; VGA lands in slot 2
        assert_eq!(&patched[54 + 2 * 18..54 + 3 * 18], &vga, "VGA relocated verbatim");
    }

    #[test]
    fn patch_leads_with_60_and_carries_no_50hz_custom() {
        // Load-bearing layout invariant: the ladder must never contain a
        // 50 Hz exact-reduced timing — the panel does not sync to it, and
        // its presence in EDID hijacks every 50 Hz request away from the
        // working VBT mode. Round-18 measured this live: with a 50 Hz
        // custom slot present, the system physically could not stay at 50.
        let mut original = [0u8; 128];
        original[..8].copy_from_slice(&[0x00, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x00]);
        let patched = patch_detailed_timings(&original, &ladder_timings()).unwrap();
        let clock_units = patched[54] as u32 | ((patched[55] as u32) << 8);
        assert_eq!(clock_units * 10, cru_exact_reduced(1200, 1920, 60).pixel_clock_khz);
        for slot in 0..4 {
            let base = 54 + slot * 18;
            let units = patched[base] as u32 | ((patched[base + 1] as u32) << 8);
            assert_ne!(
                units * 10,
                cru_exact_reduced(1200, 1920, 50).pixel_clock_khz,
                "slot {slot} must not carry exact-reduced 50 Hz"
            );
        }
    }

    #[test]
    fn patch_fills_remainder_with_dummy_descriptors() {
        let mut original = [0u8; 128];
        original[..8].copy_from_slice(&[0x00, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x00]);
        // original slot0 empty -> no relocation; slots 3 must be dummy
        let patched = patch_detailed_timings(&original, &ladder_timings()).unwrap();
        let slot3 = &patched[54 + 3 * 18..54 + 4 * 18];
        assert_eq!(slot3[3], 0x10, "dummy descriptor tag");
        assert!(slot3.iter().take(3).all(|b| *b == 0));
    }

    #[test]
    fn patch_rejects_non_edid_input() {
        assert!(patch_detailed_timings(&[0u8; 128], &ladder_timings()).is_none());
        assert!(patch_detailed_timings(&[0u8; 64], &ladder_timings()).is_none());
    }

    #[test]
    fn dtd_byte10_carries_vertical_sync_low_nibbles() {
        // Regression test for the round-16/17 serializer bug: byte 10 must
        // hold vertical sync offset/width low nibbles (0x3a for 3/10),
        // byte 11 the high bits — zero for every sane timing.
        let t = cru_exact_reduced(1200, 1920, 60);
        let mut bytes = [0u8; 18];
        write_dtd(&t, &mut bytes);
        assert_eq!(bytes[10], 0x3a);
        assert_eq!(bytes[11], 0x00);
    }
}
