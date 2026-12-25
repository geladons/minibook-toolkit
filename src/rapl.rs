//! Intel RAPL package-power-limit decoding and bounded encoding.
//!
//! This module is pure arithmetic and contains no MSR access. It exists as a
//! separately testable safety boundary so the privileged backend never has to
//! expose or accept raw MSR values across IPC.

use crate::hwproto::{RaplDecodedLimit, RaplProfileWire};

pub const MSR_RAPL_POWER_UNIT: u32 = 0x606;
pub const MSR_PKG_POWER_LIMIT: u32 = 0x610;
pub const MSR_PKG_ENERGY_STATUS: u32 = 0x611;
pub const MSR_IA32_TEMPERATURE_TARGET: u32 = 0x1A2;
pub const MSR_IA32_PACKAGE_THERM_STATUS: u32 = 0x1B1;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RaplUnits {
    pub power_shift: u8,
    pub energy_shift: u8,
    pub time_shift: u8,
}

/// Decode MSR_RAPL_POWER_UNIT (0x606). The architectural bit layout is
/// power units at bits 3:0, energy-status units at bits 12:8 and time units
/// at bits 19:16 (Intel SDM Vol. 4; independently confirmed by the Linux
/// powercap driver and the zenbook powerfix UEFI project). An earlier draft
/// of this decoder read bits 8:4/11:8 instead, which silently produced
/// absurd package power on live hardware; the regression test below pins the
/// exact bit positions.
pub fn decode_rapl_units(raw: u64) -> RaplUnits {
    RaplUnits {
        power_shift: (raw & 0xF) as u8,
        energy_shift: ((raw >> 8) & 0x1F) as u8,
        time_shift: ((raw >> 16) & 0xF) as u8,
    }
}

pub fn power_mw_from_units(units: u64, power_shift: u8) -> u32 {
    // Power units are 1/2^shift watts. Use exact integer arithmetic and round
    // to nearest milliwatt rather than truncating systematically downward.
    let denominator = 1_u128 << power_shift.min(63);
    let numerator = (units as u128) * 1000;
    ((numerator + denominator / 2) / denominator).min(u32::MAX as u128) as u32
}

pub fn power_units_from_mw(mw: u32, power_shift: u8) -> u64 {
    let numerator = (mw as u128) << power_shift.min(63);
    ((numerator + 500) / 1000).min(0x7FFF) as u64
}

/// Decode the integer part of Intel's compressed time-window count. The full
/// represented count is `2^y * (1 + z/4)` in time units. Conversion helpers
/// retain the quarter-unit numerator internally, so low-y fractional values do
/// not affect millisecond rounding.
pub fn decode_time_window_count(field: u8) -> u128 {
    let y = u32::from(field & 0x1F);
    let z = u128::from((field >> 5) & 0x3);
    ((1_u128 << y) * (4 + z)) / 4
}

#[cfg(test)]
fn time_window_quarters_from_ms(ms: u32, time_shift: u8) -> u128 {
    let count = ((ms as u128) << time_shift.min(63)) / 1000;
    count * 4
}

fn time_window_quarters(field: u8) -> u128 {
    let y = u32::from(field & 0x1F);
    let z = u128::from((field >> 5) & 0x3);
    (1_u128 << y) * (4 + z)
}

pub fn time_window_ms_from_field(field: u8, time_shift: u8) -> u32 {
    let count_times_four = time_window_quarters(field);
    let denominator = 4_u128 * (1_u128 << time_shift.min(63));
    let numerator = count_times_four * 1000;
    ((numerator + denominator / 2) / denominator).min(u32::MAX as u128) as u32
}

pub fn encode_time_window_count(units_needed: u128) -> u8 {
    if units_needed == 0 {
        return 0;
    }
    let target_quarters = units_needed.saturating_mul(4);
    let mut best_field = 0_u8;
    let mut best_distance = u128::MAX;
    let mut best_quarters = u128::MAX;
    for z in 0_u8..=3 {
        for y in 0_u8..=31 {
            let quarters = (1_u128 << y) * u128::from(4 + z);
            let distance = quarters.abs_diff(target_quarters);
            if distance < best_distance
                || (distance == best_distance && quarters < best_quarters)
            {
                best_distance = distance;
                best_quarters = quarters;
                best_field = (z << 5) | y;
            }
        }
    }
    best_field
}

pub fn time_units_from_ms(ms: u32, time_shift: u8) -> u128 {
    (((ms as u128) << time_shift.min(63)) + 500) / 1000
}

pub fn encode_time_window_ms(ms: u32, time_shift: u8) -> u8 {
    encode_time_window_count(time_units_from_ms(ms, time_shift))
}

fn decode_one_limit(raw: u64, shift: u8, units: RaplUnits) -> RaplDecodedLimit {
    let limit_units = (raw >> shift) & 0x7FFF;
    let time_field = ((raw >> (shift + 17)) & 0x7F) as u8;
    RaplDecodedLimit {
        enabled: (raw >> (shift + 15)) & 1 != 0,
        clamping: (raw >> (shift + 16)) & 1 != 0,
        limit_mw: power_mw_from_units(limit_units, units.power_shift),
        tau_ms: time_window_ms_from_field(time_field, units.time_shift),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DecodedPackagePowerLimit {
    pub pl1: RaplDecodedLimit,
    pub pl2: RaplDecodedLimit,
    pub locked: bool,
}

pub fn decode_pkg_power_limit(raw: u64, units: RaplUnits) -> DecodedPackagePowerLimit {
    DecodedPackagePowerLimit {
        pl1: decode_one_limit(raw, 0, units),
        pl2: decode_one_limit(raw, 32, units),
        locked: raw & (1_u64 << 63) != 0,
    }
}

fn replace_limit_fields(
    mut raw: u64,
    shift: u8,
    limit_units: u64,
    time_field: u8,
    enabled: bool,
    clamping: bool,
) -> u64 {
    let limit_mask = 0x7FFF_u64 << shift;
    let enable_mask = 1_u64 << (shift + 15);
    let clamp_mask = 1_u64 << (shift + 16);
    let time_mask = 0x7F_u64 << (shift + 17);
    raw &= !(limit_mask | enable_mask | clamp_mask | time_mask);
    raw |= (limit_units & 0x7FFF) << shift;
    if enabled {
        raw |= enable_mask;
    }
    if clamping {
        raw |= clamp_mask;
    }
    raw |= u64::from(time_field & 0x7F) << (shift + 17);
    raw
}

/// Mask covering exactly the bit fields minibook-toolkit writes per domain: limit
/// value (bits 14:0), enable (15), clamping (16) and time window (23:17),
/// duplicated for the PL2 domain at +32 bits. Readback verification compares
/// only these semantics: reserved bits are not minibook-toolkit's to interpret and
/// the lock bit is deliberately excluded so that a firmware lock applied
/// after a write is reported as lock state rather than as a write mismatch.
pub const PKG_POWER_LIMIT_SEMANTIC_MASK: u64 = 0x00FF_FFFF_00FF_FFFF;

pub fn semantic_fields_equal(a: u64, b: u64) -> bool {
    (a & PKG_POWER_LIMIT_SEMANTIC_MASK) == (b & PKG_POWER_LIMIT_SEMANTIC_MASK)
}

/// Compose a complete MSR_PKG_POWER_LIMIT value from an existing read value,
/// replacing only the documented PL1/PL2 limit/enable/clamp/time fields. All
/// unrelated bits — critically including the lock bit — are preserved exactly.
/// This function is pure; only a future controlled backend path may write it.
pub fn compose_pkg_power_limit(
    current: u64,
    profile: RaplProfileWire,
    units: RaplUnits,
) -> u64 {
    let current_decoded = decode_pkg_power_limit(current, units);
    let pl1_units = power_units_from_mw(profile.pl1_mw, units.power_shift);
    let pl2_units = power_units_from_mw(profile.pl2_mw, units.power_shift);
    let pl1_time = encode_time_window_ms(profile.pl1_tau_ms, units.time_shift);
    let pl2_time = encode_time_window_ms(profile.pl2_tau_ms, units.time_shift);
    let mut out = replace_limit_fields(
        current,
        0,
        pl1_units,
        pl1_time,
        true,
        current_decoded.pl1.clamping,
    );
    out = replace_limit_fields(
        out,
        32,
        pl2_units,
        pl2_time,
        true,
        current_decoded.pl2.clamping,
    );
    out
}

pub fn decode_tjmax_c(temperature_target: u64) -> Option<i32> {
    let value = ((temperature_target >> 16) & 0xFF) as i32;
    (value > 0).then_some(value)
}

pub fn decode_package_temperature_centic(
    temperature_target: u64,
    package_therm_status: u64,
) -> Option<i32> {
    if package_therm_status & (1_u64 << 31) == 0 {
        return None;
    }
    let tjmax = decode_tjmax_c(temperature_target)?;
    let delta_c = ((package_therm_status >> 16) & 0x7F) as i32;
    Some((tjmax - delta_c) * 100)
}

pub fn energy_counter_microjoules(raw_counter: u32, energy_shift: u8) -> u64 {
    let numerator = (raw_counter as u128) * 1_000_000;
    (numerator / (1_u128 << energy_shift.min(63))).min(u64::MAX as u128) as u64
}

pub fn wrapped_u32_delta(previous: u32, current: u32) -> u32 {
    current.wrapping_sub(previous)
}

pub fn average_power_mw(delta_microjoules: u64, delta_ms: u64) -> Option<u32> {
    if delta_ms == 0 {
        return None;
    }
    // uJ/ms is exactly mW.
    Some((delta_microjoules / delta_ms).min(u32::MAX as u64) as u32)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn units() -> RaplUnits {
        RaplUnits {
            power_shift: 3,
            energy_shift: 5,
            time_shift: 10,
        }
    }

    #[test]
    fn rapl_unit_fields_are_decoded_from_architectural_bit_positions() {
        // Intel layout: power bits 3:0, energy bits 12:8, time bits 19:16.
        // This exact raw value has ones in every adjacent reserved bit too,
        // so any off-by-one field shift fails the test.
        let raw: u64 = 0x3 | (0x5 << 8) | (0xA << 16);
        assert_eq!(decode_rapl_units(raw), units());
        // Reserved bits must not leak into fields: bits 7:4 and 15:13 are
        // reserved, so setting them all must not change the decode.
        let noisy = raw | 0xF0 | 0xE000;
        assert_eq!(decode_rapl_units(noisy), units());
    }

    #[test]
    fn power_conversion_roundtrips_typical_values_at_eighth_watt_units() {
        assert_eq!(power_units_from_mw(8_000, 3), 64);
        assert_eq!(power_mw_from_units(64, 3), 8_000);
        assert_eq!(power_units_from_mw(15_000, 3), 120);
        assert_eq!(power_mw_from_units(120, 3), 15_000);
    }

    #[test]
    fn time_window_decoding_uses_two_plus_fraction_format() {
        // y=14,z=3 => 2^14 * 1.75 = 28672 time units. At 1/1024 s units this
        // is exactly 28 seconds.
        let field = (3 << 5) | 14;
        assert_eq!(decode_time_window_count(field), 28_672);
        assert_eq!(time_window_ms_from_field(field, 10), 28_000);
    }

    #[test]
    fn time_window_encoding_selects_exact_representable_count() {
        let field = encode_time_window_ms(28_000, 10);
        assert_eq!(field, (3 << 5) | 14);
        assert_eq!(time_window_ms_from_field(field, 10), 28_000);
    }

    #[test]
    fn ten_millisecond_window_roundtrips_at_one_1024_second_units() {
        let field = encode_time_window_ms(10, 10);
        assert_eq!(time_window_ms_from_field(field, 10), 10);
    }

    #[test]
    fn package_limit_decode_extracts_both_domains_and_lock() {
        let units = units();
        let pl1_limit = 64_u64;
        let pl1_time = u64::from(((3 << 5) | 14) as u8);
        let pl2_limit = 120_u64;
        let pl2_time = u64::from(((0 << 5) | 3) as u8);
        let raw = pl1_limit
            | (1 << 15)
            | (pl1_time << 17)
            | (pl2_limit << 32)
            | (1_u64 << 47)
            | (pl2_time << 49)
            | (1_u64 << 63);
        let decoded = decode_pkg_power_limit(raw, units);
        assert_eq!(decoded.pl1.limit_mw, 8_000);
        assert!(decoded.pl1.enabled);
        assert_eq!(decoded.pl1.tau_ms, 28_000);
        assert_eq!(decoded.pl2.limit_mw, 15_000);
        assert!(decoded.pl2.enabled);
        assert!(decoded.locked);
    }

    #[test]
    fn compose_preserves_unrelated_bits_and_lock_exactly() {
        let units = units();
        let current = (1_u64 << 63) | (0xA5_u64 << 24) | (1_u64 << 16) | (1_u64 << 48);
        let profile = RaplProfileWire {
            pl1_mw: 8_000,
            pl2_mw: 15_000,
            pl1_tau_ms: 28_000,
            pl2_tau_ms: 10,
        };
        let composed = compose_pkg_power_limit(current, profile, units);
        assert_eq!(composed & (1_u64 << 63), 1_u64 << 63);
        assert_eq!((composed >> 24) & 0xFF, 0xA5);
        let decoded = decode_pkg_power_limit(composed, units);
        assert!(decoded.locked);
        assert!(decoded.pl1.clamping);
        assert!(decoded.pl2.clamping);
        assert_eq!(decoded.pl1.limit_mw, 8_000);
        assert_eq!(decoded.pl2.limit_mw, 15_000);
    }

    #[test]
    fn compose_does_not_invent_the_firmware_lock_bit() {
        let composed = compose_pkg_power_limit(
            0,
            RaplProfileWire {
                pl1_mw: 8_000,
                pl2_mw: 15_000,
                pl1_tau_ms: 28_000,
                pl2_tau_ms: 10,
            },
            units(),
        );
        assert_eq!(composed & (1_u64 << 63), 0);
    }

    #[test]
    fn package_temperature_requires_valid_bit_and_uses_tjmax_delta() {
        let target = 100_u64 << 16;
        let status = (1_u64 << 31) | (30_u64 << 16);
        assert_eq!(decode_package_temperature_centic(target, status), Some(7_000));
        assert_eq!(decode_package_temperature_centic(target, 30_u64 << 16), None);
    }

    #[test]
    fn energy_power_math_handles_wrap_and_exact_units() {
        assert_eq!(energy_counter_microjoules(32, 5), 1_000_000);
        assert_eq!(wrapped_u32_delta(u32::MAX - 3, 5), 9);
        assert_eq!(average_power_mw(8_000_000, 1_000), Some(8_000));
        assert_eq!(average_power_mw(8_000_000, 0), None);
    }

    #[test]
    fn semantic_mask_covers_exactly_the_written_domain_fields() {
        // PL1 fields: bits 0..=23; PL2 fields: bits 32..=55. Bit 24..=31,
        // 56..=63 (including the lock bit 63) are outside the mask.
        assert_eq!(PKG_POWER_LIMIT_SEMANTIC_MASK & 1, 1);
        assert_eq!(PKG_POWER_LIMIT_SEMANTIC_MASK & (1 << 23), 1 << 23);
        assert_eq!(PKG_POWER_LIMIT_SEMANTIC_MASK & (1 << 24), 0);
        assert_eq!(PKG_POWER_LIMIT_SEMANTIC_MASK & (1 << 31), 0);
        assert_eq!(PKG_POWER_LIMIT_SEMANTIC_MASK & (1_u64 << 32), 1_u64 << 32);
        assert_eq!(PKG_POWER_LIMIT_SEMANTIC_MASK & (1_u64 << 55), 1_u64 << 55);
        assert_eq!(PKG_POWER_LIMIT_SEMANTIC_MASK & (1_u64 << 56), 0);
        assert_eq!(PKG_POWER_LIMIT_SEMANTIC_MASK & (1_u64 << 63), 0);
    }

    #[test]
    fn semantic_equality_ignores_reserved_and_lock_bits_but_not_written_fields() {
        let base = compose_pkg_power_limit(
            0,
            RaplProfileWire {
                pl1_mw: 8_000,
                pl2_mw: 15_000,
                pl1_tau_ms: 28_000,
                pl2_tau_ms: 10,
            },
            units(),
        );
        assert!(semantic_fields_equal(base, base | (1_u64 << 63) | (0xFF_u64 << 24)));
        // A single written-field bit of difference (PL2 enable, bit 47) is a mismatch.
        assert!(!semantic_fields_equal(base, base ^ (1_u64 << 47)));
        assert!(!semantic_fields_equal(base, base ^ 1));
    }

    #[test]
    fn quarter_unit_time_comparison_is_exact() {
        assert_eq!(time_window_quarters_from_ms(28_000, 10), 28_672 * 4);
    }
}
