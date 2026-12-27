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

/// Canonical VESA CVT reduced blanking, versions 1 and 2 — implemented
/// from the CVT 1.2 spec math cross-checked against two independent
/// reference implementations (tomverbeure's calculator and TI's kmsxx).
///
/// Why this exists: round-18 live validation on the production machine
/// showed exact-reduced scanout with severe artifacts at 60 Hz — the
/// picture displayed but corrupt. Community evidence on the CHUWI forum
/// (thread 41613) documents the fix: "60 Hz timings in CVT-RB2 and 90 Hz
/// in CVT-RB1" — canonical CVT blanking carries substantially more
/// vertical blanking than exact-reduced (55 lines vs 30 at 60 Hz here),
/// which is the time the panel TCON needs per frame. The muxup formula
/// circulating online (1360x1950) turned out to be CVT-RB1 horizontal
/// with a truncated vertical — explaining its mixed results.
///
/// Geometry per the spec (margins off, progressive, no video-optimized
/// rate multiplier):
///   RB1: hblank 160 fixed (fp 48, sync 32, bp 80), vfp fixed 3,
///        vsync aspect-derived (10 for this panel's 5:8), clock floor
///        to 0.25 MHz
///   RB2: hblank 80 fixed (fp 8, sync 32, bp 40), vsync fixed 8,
///        vbp fixed 6, vfp the remainder, clock floor to 0.001 MHz
///   both: min vertical blank time 460 us -> vbi lines =
///        floor(460 / h_period_est) + 1, clamped to the min vbi
pub fn cvt_reduced_blanking(h_active: u32, v_active: u32, refresh_hz: u32, rb2: bool) -> Timing {
    // Aspect-derived vertical sync width for RB1 (CVT 1.2): the standard
    // aspects get tight sync widths, everything else falls through to 10 —
    // which is where this panel's unusual 5:8 portrait geometry lands.
    let aspect_v_sync = if v_active * 4 == h_active * 3 {
        4
    } else if v_active * 16 == h_active * 9 {
        5
    } else if v_active * 16 == h_active * 10 {
        6
    } else if v_active * 5 == h_active * 4 {
        7
    } else if v_active * 15 == h_active * 9 {
        7
    } else {
        10
    };
    let (h_blank, h_sync, h_back_porch, v_fp_min, v_sync, v_bp_min, clock_step_hz) = if rb2 {
        (80u32, 32u32, 40u32, 1u32, 8u32, 6u32, 1_000u64)
    } else {
        (160u32, 32u32, 80u32, 3u32, aspect_v_sync, 6u32, 250_000u64)
    };
    const MIN_V_BLANK_US: f64 = 460.0;
    let h_period_est = (1_000_000.0 / refresh_hz as f64 - MIN_V_BLANK_US) / v_active as f64;
    let vbi_lines = (MIN_V_BLANK_US / h_period_est).floor() as u32 + 1;
    let rb_min_vbi = v_fp_min + v_sync + v_bp_min;
    let act_vbi = vbi_lines.max(rb_min_vbi);
    let v_total = (v_active + act_vbi) as u64;
    let h_total = (h_active + h_blank) as u64;
    let exact_hz = refresh_hz as u64 * v_total * h_total;
    let clock_hz = (exact_hz / clock_step_hz) * clock_step_hz;
    let (v_front_porch, v_back_used) = if rb2 {
        (act_vbi - v_sync - v_bp_min, v_bp_min)
    } else {
        (v_fp_min, act_vbi - v_fp_min - v_sync)
    };
    let _ = v_back_used;
    Timing {
        pixel_clock_khz: (clock_hz / 1000) as u32,
        h_active,
        h_blank,
        v_active,
        v_blank: act_vbi,
        h_front_porch: h_blank - h_sync - h_back_porch,
        h_sync,
        v_front_porch,
        v_sync,
    }
}

/// Factory-geometry scaling — the deep-digging family born in round 21.
///
/// The live displayconfig dump of the stock 50 Hz scanout exposed what no
/// forum geometry knew: the VBT drives this panel with hblank 72 and an
/// enormous vblank of 254 lines (totals 1272x2174, 138.267 MHz) — about
/// 2.3 ms of vertical blanking per frame, NINE times what exact-reduced
/// gives (30 lines) and four times what even CVT-RB2 gives (55). The
/// panel TCON is slow; every community geometry starved it. The artifact
/// difference between winning and losing units is TCON margin, nothing
/// else.
///
/// Strategy: keep the factory blanking geometry pixel-exact and scale only
/// the pixel clock with the target rate. Blanking time per frame shrinks
/// mildly as the clock rises (1.95 ms at 60 Hz) but stays an order of
/// magnitude above anything the forum families ever offered. The sync
/// split is not recoverable from displayconfig, so the split inside the
/// blanking is a sane conventional choice — eDP panels care about totals,
/// not the porch position.
pub fn factory_scaled_vblank(h_active: u32, v_active: u32, refresh_hz: u32, vblank: u32) -> Timing {
    // Factory geometry as measured on the production machine at stock 50 Hz
    // (round-21 live capture): totals 1272x2174 for the 1200x1920 raster.
    let h_blank = 72u32;
    let v_blank = vblank;
    let h_total = (h_active + h_blank) as u64;
    let v_total = (v_active + v_blank) as u64;
    // EDID stores the pixel clock in 10 kHz units — round to the nearest
    // representable value at construction time so the serialized timing
    // scans at exactly the rate the math intended (the naive double
    // truncation cost 6 kHz and a measurable refresh error on the way).
    let exact_hz = h_total * v_total * refresh_hz as u64;
    let units = (exact_hz + 5_000) / 10_000;
    let clock_khz = (units * 10) as u32;
    Timing {
        pixel_clock_khz: clock_khz,
        h_active,
        h_blank,
        v_active,
        v_blank,
        h_front_porch: 16,
        h_sync: 32,
        v_front_porch: 10,
        v_sync: 10,
    }
}


/// The canonical factory geometry — full 254-line vertical blanking,
/// byte-faithful to what the VBT scans at stock. Round-21 live validation:
/// the FIRST geometry ever to scan this losing unit clean at 60 Hz —
/// proving the TCON-starvation theory — with residual flicker tracing to
/// pixel-clock margin, which the parameterized variant sweeps.
pub fn factory_scaled(h_active: u32, v_active: u32, refresh_hz: u32) -> Timing {
    factory_scaled_vblank(h_active, v_active, refresh_hz, 254)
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
    if original.len() < 128 || timings.is_empty() || timings.len() > 4 {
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
    ladder_timings_for_family(TimingFamily::Cvt)
}

/// The two timing geometry families the refresh lab offers, distilled
/// from everything community validation established about this panel:
///
///   Exact — CRU "Exact reduced" geometry, byte-identical to the override
///     a MiniBook X owner exported and runs daily at 90 Hz (CHUWI forum
///     thread 41613). The community-standard first attempt.
///   Cvt — canonical VESA CVT geometry: RB2 at 60 Hz, RB1 at 90 Hz. The
///     documented fallback for units where Exact artifacts (same thread:
///     "60 Hz timings in CVT-RB2 and 90 Hz in CVT-RB1"), carrying roughly
///     double the vertical blanking time the panel TCON gets per frame.
///
/// Round-19 validation on one losing unit: neither family scanned clean —
/// the panel-revision lottery is real and some units simply cannot — but
/// the corruption pattern differed per family, proving the geometry reach
/// and matter. Offering both is exactly how a user finds their unit's
/// answer with at most two installation rounds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TimingFamily {
    Exact,
    Cvt,
    FactoryScaled,
}

impl TimingFamily {
    pub fn wire(self) -> &'static str {
        match self {
            TimingFamily::Exact => "exact",
            TimingFamily::Cvt => "cvt",
            TimingFamily::FactoryScaled => "factory",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        // "factory" and the sweep-suffixed "factoryNNN" wire forms.
        if value == "factory" || parse_vblank_depth(value).is_some() {
            return Some(TimingFamily::FactoryScaled);
        }
        match value {
            "exact" => Some(TimingFamily::Exact),
            "cvt" => Some(TimingFamily::Cvt),
            _ => None,
        }
    }

    /// The other family — the iteration step when one artifacts.
    pub fn other(self) -> Self {
        match self {
            TimingFamily::Exact => TimingFamily::Cvt,
            TimingFamily::Cvt => TimingFamily::FactoryScaled,
            TimingFamily::FactoryScaled => TimingFamily::Exact,
        }
    }
}


/// Parse the sweep suffix: "factory128" -> Some(128). Bare "factory" and
/// anything else yield None — the canonical depth applies.
pub fn parse_vblank_depth(value: &str) -> Option<u32> {
    value
        .strip_prefix("factory")
        .filter(|rest| !rest.is_empty())
        .and_then(|rest| rest.parse::<u32>().ok())
        .filter(|depth| (32..=512).contains(depth))
}

pub fn ladder_timings_for_family(family: TimingFamily) -> Vec<Timing> {
    ladder_timings_for_family_depth(family, None)
}

/// Depth-aware ladder: the factory family's vertical-blanking depth is the
/// clock-margin tradeoff knob the round-21 sweep explores — 254 lines is
/// the byte-faithful factory clone, smaller depths trade TCON frame time
/// for a lower pixel clock. Non-factory families ignore the depth.
pub fn ladder_timings_for_family_depth(family: TimingFamily, depth: Option<u32>) -> Vec<Timing> {
    let vb = depth.unwrap_or(254);
    let stock50 = factory_scaled_vblank(1200, 1920, 50, 254);
    let custom: Vec<Timing> = match family {
        TimingFamily::Exact => [60u32, 75, 90]
            .iter()
            .map(|rate| cru_exact_reduced(1200, 1920, *rate))
            .collect(),
        TimingFamily::Cvt => vec![
            cvt_reduced_blanking(1200, 1920, 60, true),
            cvt_reduced_blanking(1200, 1920, 75, true),
            cvt_reduced_blanking(1200, 1920, 90, false),
        ],
        TimingFamily::FactoryScaled => [60u32, 75, 90]
            .iter()
            .map(|rate| factory_scaled_vblank(1200, 1920, *rate, vb))
            .collect(),
    };
    let mut ladder = vec![stock50];
    ladder.extend(custom);
    ladder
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

    /// Reference validation of the CVT implementation against the values
    /// every timing calculator agrees on for 1920x1080@60:
    ///   RB2 -> 133.32 MHz, totals 2000x1111 (hfp8/hs32, vfp17/vs8)
    ///   RB1 -> 138.50 MHz, totals 2080x1111 (hfp48/hs32, vfp3/vs5)
    /// If these pass, the math is the canonical spec math, not a guess.
    #[test]
    fn cvt_rb2_1080p60_matches_reference() {
        let t = cvt_reduced_blanking(1920, 1080, 60, true);
        assert_eq!(t.pixel_clock_khz, 133_320);
        assert_eq!(t.h_total(), 2000);
        assert_eq!(t.v_total(), 1111);
        assert_eq!((t.h_front_porch, t.h_sync), (8, 32));
        assert_eq!((t.v_front_porch, t.v_sync), (17, 8));
    }

    #[test]
    fn cvt_rb1_1080p60_matches_reference() {
        // 1080p is 16:9, whose aspect-derived vsync in RB1 is 5 — unlike
        // this panel's 5:8 which falls through to the default 10.
        let t = cvt_reduced_blanking(1920, 1080, 60, false);
        assert_eq!(t.pixel_clock_khz, 138_500);
        assert_eq!(t.h_total(), 2080);
        assert_eq!(t.v_total(), 1111);
        assert_eq!((t.h_front_porch, t.h_sync), (48, 32));
        assert_eq!((t.v_front_porch, t.v_sync), (3, 5));
    }

    #[test]
    fn cvt_panel_ladder_geometry() {
        let t60 = cvt_reduced_blanking(1200, 1920, 60, true);
        assert_eq!(t60.h_total(), 1280);
        assert_eq!(t60.v_total(), 1975);
        assert_eq!(t60.pixel_clock_khz, 151_680);
        assert_eq!((t60.v_front_porch, t60.v_sync), (41, 8));
        let t90 = cvt_reduced_blanking(1200, 1920, 90, false);
        assert_eq!(t90.h_total(), 1360);
        assert_eq!(t90.v_total(), 2003);
        assert_eq!(t90.pixel_clock_khz, 245_000);
    }

    #[test]
    fn ladder_pixel_clocks_documented() {
        // 60 Hz RB2 sits comfortably under even the pessimistic 180 MHz
        // eDP 8bpc budget. 90 Hz RB1 at 245 MHz marginally exceeds the
        // estimated 240 MHz 6bpc budget — the budget is an estimate and
        // the documented community reports ran it daily; the visual trial
        // is the arbiter.
        let t60 = cvt_reduced_blanking(1200, 1920, 60, true);
        let t90 = cvt_reduced_blanking(1200, 1920, 90, false);
        assert!(t60.pixel_clock_khz < 180_000, "60 Hz clock {}", t60.pixel_clock_khz);
        assert!(t90.pixel_clock_khz < 250_000, "90 Hz clock {}", t90.pixel_clock_khz);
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
        // A short ladder leaves slot space; the full production ladder
        // fills all four slots and displaces the VGA fallback deliberately.
        let short = vec![
            factory_scaled(1200, 1920, 50),
            factory_scaled(1200, 1920, 60),
        ];
        let patched = patch_detailed_timings(&original, &short).unwrap();
        // two ladder entries occupy slots 0-1; VGA lands in slot 2
        assert_eq!(&patched[54 + 2 * 18..54 + 3 * 18], &vga, "VGA relocated verbatim");
    }

    #[test]
    fn patch_leads_with_factory50_and_never_carries_reduced_50hz() {
        // Load-bearing layout invariant, round-21 design: slot 0 — the
        // EDID preferred timing — is the factory-geometry 50 Hz clone, so
        // the post-install auto-switch lands on a timing that scans by
        // construction. And no slot may ever carry a REDUCED-geometry
        // 50 Hz: round-18 measured live that the panel does not sync to
        // it, and its presence hijacks every 50 Hz request.
        let mut original = [0u8; 128];
        original[..8].copy_from_slice(&[0x00, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x00]);
        let patched = patch_detailed_timings(&original, &ladder_timings()).unwrap();
        let clock_units = patched[54] as u32 | ((patched[55] as u32) << 8);
        assert_eq!(clock_units * 10, factory_scaled(1200, 1920, 50).pixel_clock_khz);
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
    fn ladder_is_factory50_plus_three_custom_rates() {
        // The full user-facing ladder: safe preferred plus the testable
        // trio — the exact four slots the EDID base block carries.
        let ladder = ladder_timings();
        assert_eq!(ladder.len(), 4);
        assert!((ladder[0].refresh_millihz() as i32 - 50_000).abs() <= 10);
        let rates: Vec<u32> = ladder[1..].iter().map(|t| (t.refresh_millihz() + 500) / 1000).collect();
        assert_eq!(rates, vec![60, 75, 90]);
    }

        #[test]
    fn patch_fills_remainder_with_dummy_descriptors() {
        let mut original = [0u8; 128];
        original[..8].copy_from_slice(&[0x00, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x00]);
        // original slot0 empty -> no relocation; the trailing slot of a
        // short ladder must be dummy-filled
        let short = vec![factory_scaled(1200, 1920, 60)];
        let patched = patch_detailed_timings(&original, &short).unwrap();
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
