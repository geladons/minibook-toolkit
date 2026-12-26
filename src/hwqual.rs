//! Pure hardware-qualification policy for the MiniBook X U300 EC profile.
//!
//! No port, EC, MSR or driver I/O lives here. The privileged backend feeds
//! this module exactly one bounded whitelist snapshot and receives an explicit
//! compatibility decision. Keeping the policy pure makes the dossier's hard
//! stop criteria testable without hardware.

pub const EC_REG_PWM_PERIOD: u8 = 0x4A;
pub const EC_REG_FAN_DUTY: u8 = 0x4B;
pub const EC_REG_FAN_FLAGS: u8 = 0x4F;
pub const EC_REG_CPU_TEMP: u8 = 0x70;
pub const EC_REG_FAN_SPEED_HIGH: u8 = 0x76;
pub const EC_REG_FAN_SPEED_LOW: u8 = 0x77;
pub const EC_REG_BATTERY_PERCENT: u8 = 0x93;
pub const EC_REG_VERSION_1: u8 = 0xC0;
pub const EC_REG_VERSION_2: u8 = 0xC1;

pub const EC_FAN_MANUAL_BIT: u8 = 0x40;
pub const EXPECTED_PWM_PERIOD: u8 = 91;
/// Round-13 live qualification (target/fan-qual/fan-qual-1798269352.jsonl):
/// rotation is sustained down to duty 8 (392 rpm), marginal at 4, absent at
/// 1 — but restart from a stopped fan FAILS at duty 8 and succeeds at duty
/// 20. The validated floor is therefore the restart-proven 20: any nonzero
/// target in the write set must be able to start rotation by itself.
pub const MIN_VALIDATED_FAN_DUTY: u8 = 20;
/// Round-13 live qualification: writes are accepted with stable monotonic
/// rpm response through duty 88 (4559 rpm, zero drift events). Duty 92 is
/// accepted by the EC but the fan DECELERATES TO A FULL HALT (reproduced in
/// two independent ceremonies); 89..=91 are unmeasured. The validated
/// ceiling is the highest fully-qualified value: 88.
pub const MAX_VALIDATED_FAN_DUTY: u8 = 88;
pub const PWM_COUNTS: u16 = EXPECTED_PWM_PERIOD as u16 + 1;

pub const READ_ONLY_EC_WHITELIST: [u8; 9] = [
    EC_REG_PWM_PERIOD,
    EC_REG_FAN_DUTY,
    EC_REG_FAN_FLAGS,
    EC_REG_CPU_TEMP,
    EC_REG_FAN_SPEED_HIGH,
    EC_REG_FAN_SPEED_LOW,
    EC_REG_BATTERY_PERCENT,
    EC_REG_VERSION_1,
    EC_REG_VERSION_2,
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EcWhitelistSnapshot {
    pub pwm_period: u8,
    pub fan_duty_raw: u8,
    pub fan_flags: u8,
    pub cpu_temperature_c: u8,
    pub fan_speed_high: u8,
    pub fan_speed_low: u8,
    pub fan_speed_high_again: u8,
    pub battery_percent: u8,
    pub ec_version_1: u8,
    pub ec_version_2: u8,
}

impl EcWhitelistSnapshot {
    pub fn manual_mode(&self) -> bool {
        self.fan_flags & EC_FAN_MANUAL_BIT != 0
    }

    pub fn fan_speed_consistent(&self) -> bool {
        self.fan_speed_high == self.fan_speed_high_again
    }

    /// Firmware-derived fan-speed value. The dossier warns that it has not
    /// been externally calibrated and has no proven freshness guarantee; it is
    /// still useful telemetry, but never a standalone stall proof.
    pub fn fan_speed_rpm(&self) -> Option<u32> {
        self.fan_speed_consistent().then_some(
            (u32::from(self.fan_speed_high) << 8) | u32::from(self.fan_speed_low),
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EcQualification {
    pub compatible_read_only: bool,
    pub failures: Vec<String>,
    pub warnings: Vec<String>,
}

/// Assess the exact first-read baseline required before any future manual-fan
/// control can even be considered. A compatible result is **not** permission
/// to write; it only means the read-only host-map facts match the U300 dossier.
pub fn assess_u300_read_only(snapshot: &EcWhitelistSnapshot) -> EcQualification {
    let mut failures = Vec::new();
    let mut warnings = Vec::new();

    if snapshot.pwm_period != EXPECTED_PWM_PERIOD {
        failures.push(format!(
            "PWM period is {}, expected {EXPECTED_PWM_PERIOD}",
            snapshot.pwm_period
        ));
    }
    if snapshot.manual_mode() {
        failures.push(
            "manual fan bit is already set; ownership is foreign or unknown".to_owned(),
        );
    }
    if snapshot.fan_duty_raw > MAX_VALIDATED_FAN_DUTY {
        failures.push(format!(
            "automatic duty raw {} exceeds validated maximum {MAX_VALIDATED_FAN_DUTY}",
            snapshot.fan_duty_raw
        ));
    }
    if !snapshot.fan_speed_consistent() {
        failures.push(format!(
            "fan speed high byte changed during high-low-high read (0x{:02X}/0x{:02X})",
            snapshot.fan_speed_high, snapshot.fan_speed_high_again
        ));
    }

    if snapshot.fan_duty_raw != 0 && snapshot.fan_duty_raw < MIN_VALIDATED_FAN_DUTY {
        warnings.push(format!(
            "firmware duty raw {} is below the validated manual minimum {MIN_VALIDATED_FAN_DUTY}; future takeover must raise rather than reduce it",
            snapshot.fan_duty_raw
        ));
    }
    if snapshot.cpu_temperature_c < 20 || snapshot.cpu_temperature_c > 105 {
        warnings.push(format!(
            "EC CPU temperature {} C is outside the ordinary plausibility range; load correlation is still required",
            snapshot.cpu_temperature_c
        ));
    }
    if snapshot.fan_speed_rpm() == Some(0) && snapshot.fan_duty_raw != 0 {
        warnings.push(
            "fan speed reads zero while duty is nonzero; firmware-derived speed is not a stall proof but correlation is required".to_owned(),
        );
    }
    if snapshot.battery_percent > 100 {
        warnings.push(format!(
            "EC battery percentage byte {} exceeds 100; treating it as diagnostic consistency data only",
            snapshot.battery_percent
        ));
    }

    EcQualification {
        compatible_read_only: failures.is_empty(),
        failures,
        warnings,
    }
}

/// Duty conversion for display/policy arithmetic. Raw 255 is deliberately not
/// special-cased: only zero and the documented 32..=74 write range are valid
/// control values, and reads outside the range remain honest raw telemetry.
pub fn duty_percent_raw(raw: u8) -> f32 {
    f32::from(raw) / PWM_COUNTS as f32 * 100.0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn good_snapshot() -> EcWhitelistSnapshot {
        EcWhitelistSnapshot {
            pwm_period: EXPECTED_PWM_PERIOD,
            fan_duty_raw: 46,
            fan_flags: 0x05,
            cpu_temperature_c: 48,
            fan_speed_high: 0x0A,
            fan_speed_low: 0x28,
            fan_speed_high_again: 0x0A,
            battery_percent: 66,
            ec_version_1: 1,
            ec_version_2: 2,
        }
    }

    #[test]
    fn whitelist_contains_exactly_the_phase_one_registers() {
        assert_eq!(
            READ_ONLY_EC_WHITELIST,
            [0x4A, 0x4B, 0x4F, 0x70, 0x76, 0x77, 0x93, 0xC0, 0xC1]
        );
    }

    #[test]
    fn expected_snapshot_is_read_only_compatible_but_not_write_permission() {
        let qualification = assess_u300_read_only(&good_snapshot());
        assert!(qualification.compatible_read_only);
        assert!(qualification.failures.is_empty());
    }

    #[test]
    fn wrong_period_manual_bit_or_high_duty_are_hard_failures() {
        let mut snapshot = good_snapshot();
        snapshot.pwm_period = 90;
        assert!(!assess_u300_read_only(&snapshot).compatible_read_only);

        let mut snapshot = good_snapshot();
        snapshot.fan_flags |= EC_FAN_MANUAL_BIT;
        assert!(!assess_u300_read_only(&snapshot).compatible_read_only);

        let mut snapshot = good_snapshot();
        snapshot.fan_duty_raw = 89;
        assert!(!assess_u300_read_only(&snapshot).compatible_read_only);

        let mut snapshot = good_snapshot();
        snapshot.fan_duty_raw = 255;
        assert!(!assess_u300_read_only(&snapshot).compatible_read_only);
    }

    #[test]
    fn torn_tach_high_byte_is_rejected_and_consistent_value_is_decoded() {
        let mut snapshot = good_snapshot();
        assert_eq!(snapshot.fan_speed_rpm(), Some(0x0A28));
        snapshot.fan_speed_high_again = 0x0B;
        assert_eq!(snapshot.fan_speed_rpm(), None);
        assert!(!assess_u300_read_only(&snapshot).compatible_read_only);
    }

    #[test]
    fn low_nonzero_firmware_duty_is_warning_not_hidden() {
        let mut snapshot = good_snapshot();
        snapshot.fan_duty_raw = 19;
        let qualification = assess_u300_read_only(&snapshot);
        assert!(qualification.compatible_read_only);
        assert_eq!(qualification.warnings.len(), 1);
        assert!(qualification.warnings[0].contains("below the validated"));
    }

    #[test]
    fn duty_percent_uses_period_plus_one_and_raw255_has_no_magic() {
        assert!((duty_percent_raw(46) - 50.0).abs() < 0.01);
        assert!(duty_percent_raw(255) > 100.0);
    }
}
