//! Live system status for the flyout panel: battery, CPU load, CPU frequency.
//!
//! Everything here is documented or long-stable Win32 read-only FFI with
//! microsecond-class cost, deliberately sampled on the UI thread at panel
//! refresh rate (1-2 Hz, only while the panel is visible). No background
//! polling thread exists: hidden UI is zero-load by invariant.
//!
//! * Battery: `GetSystemPowerStatus` — charge percent, AC line state,
//!   remaining runtime seconds when the OS knows it.
//! * CPU load: `GetSystemTimes` deltas (idle/kernel/user) — the documented
//!   sampling approach; a single instantaneous sample is meaningless, so the
//!   sampler keeps the previous counters.
//! * CPU frequency: `NtPowerInformation(ProcessorInformation)` — the
//!   semi-documented but structurally stable `PROCESSOR_POWER_INFORMATION`
//!   readback (current MHz per processor). Best-effort: absent means the
//!   panel simply hides the frequency.
//! * Battery power (watts): `NtPowerInformation(SystemBatteryState)` — the
//!   documented `SYSTEM_BATTERY_STATE` structure (WinNT.h) whose `Rate`
//!   field is the firmware's charge/discharge power estimate in milliwatts.
//!   Documented sign semantics: positive while charging, negative while
//!   discharging, with the caveat that some firmware reports magnitudes
//!   only — direction is therefore taken from the Charging/Discharging
//!   flags and the magnitude from the absolute value.
//!
//!   Round-7 machine measurements (Windows 11 26H2, Intel U300): on AC the
//!   value is charge-controller telemetry updated in steps only when the
//!   capacity register ticks over (every ~15-30 s while charging at 7+ W,
//!   every few minutes in the full-battery taper region). It does **not**
//!   respond to CPU load on AC within a 20 s stress window — it is not a
//!   live system power meter there. Zero means "firmware not reporting"
//!   and hides the display, as does any reading with neither direction
//!   flag set. The discharge path could not be measured remotely (the
//!   machine was AC-connected whenever under observation); sign handling
//!   follows the documented semantics and is deliberately magnitude-based
//!   so either firmware convention renders correctly.


/// Battery/power-adapter snapshot. `percent` is 0-100 (255 means unknown in
/// the raw API and is filtered to None upstream), `on_ac` is charger state,
/// `seconds_remaining` is the OS estimate or None when unknown/unsupported.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BatteryStatus {
    pub percent: Option<u8>,
    pub on_ac: bool,
    pub charging: bool,
    pub seconds_remaining: Option<u32>,
    /// False on machines without a battery (the API reports flag 128 =
    /// no system battery). The panel hides the battery line then.
    pub present: bool,
    /// Firmware charge/discharge power estimate in milliwatts, signed exactly
    /// as the kernel reports it (positive = charging per the documented
    /// semantics). None when the machine has no battery or the kernel read
    /// failed. The discharging direction is not part of the legacy
    /// GetSystemPowerStatus surface and is re-derived in `read_battery`.
    pub rate_mw: Option<i32>,
    /// SYSTEM_BATTERY_STATE.Discharging flag, needed because the documented
    /// GetSystemPowerStatus battery-flag byte has no discharging bit.
    pub discharging: bool,
    /// Kernel-reported remaining capacity in milliwatt-hours. Sleep-drain
    /// measurement uses this rather than the integer percent surface: on the
    /// validation machine one capacity step is exactly 1% (289 mWh), so an
    /// integer-percent calculation would destroy all precision below it.
    pub remaining_mwh: Option<u32>,
    /// Kernel-reported maximum capacity in milliwatt-hours. This is the
    /// current full-charge capacity scale of `remaining_mwh`, not necessarily
    /// the factory design capacity.
    pub max_mwh: Option<u32>,
}

/// Direction of battery power flow for the watts display. Taken from the
/// firmware flags rather than the sign of `Rate`, because the documentation
/// explicitly warns that some batteries report magnitudes only.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WattsDirection {
    Charging,
    Discharging,
}

/// Honest watts presentation decision for one battery snapshot.
///
/// Returns `(watts, direction)` or None when there is nothing truthful to
/// show. The garbage filters are the product of the round-7 spec's honesty
/// requirement and the machine measurements in the module documentation:
///
/// * no battery, no rate reading, or a zero rate — hidden;
/// * charging flag set with a nonzero rate — charge power, magnitude in W;
/// * discharging flag set with a nonzero rate — consumption, magnitude in W;
/// * neither flag set — the battery is inert, so a nonzero rate would be
///   firmware garbage: hidden.
pub fn watts_display(battery: &BatteryStatus) -> Option<(f32, WattsDirection)> {
    if !battery.present {
        return None;
    }
    let rate = battery.rate_mw?;
    if rate == 0 {
        return None;
    }
    let watts = rate.abs() as f32 / 1000.0;
    if battery.charging {
        Some((watts, WattsDirection::Charging))
    } else if battery.discharging {
        Some((watts, WattsDirection::Discharging))
    } else {
        None
    }
}

#[cfg(windows)]
#[repr(C)]
#[derive(Default)]
struct SystemPowerStatus {
    ac_line_status: u8,
    battery_flag: u8,
    battery_life_percent: u8,
    system_status_flag: u8,
    battery_life_time: u32,
    battery_full_life_time: u32,
}

#[cfg(windows)]
#[link(name = "kernel32")]
extern "system" {
    fn GetSystemPowerStatus(out_status: *mut SystemPowerStatus) -> i32;
    fn GetSystemTimes(
        idle_time: *mut u64,
        kernel_time: *mut u64,
        user_time: *mut u64,
    ) -> i32;
}

#[cfg(windows)]
pub fn read_battery() -> Option<BatteryStatus> {
    let mut status = SystemPowerStatus::default();
    if unsafe { GetSystemPowerStatus(&mut status) } == 0 {
        return None;
    }
    let kernel_battery = read_system_battery_state();
    // battery_flag bits: 1 = high, 2 = low, 4 = critical, 8 = charging,
    // 128 = no system battery, 255 = unknown status.
    if status.battery_flag == 255 || status.battery_flag & 128 != 0 {
        return Some(BatteryStatus {
            percent: None,
            on_ac: status.ac_line_status != 0,
            charging: false,
            seconds_remaining: None,
            present: false,
            rate_mw: None,
            discharging: false,
            remaining_mwh: None,
            max_mwh: None,
        });
    }
    let percent = if status.battery_life_percent <= 100 {
        Some(status.battery_life_percent)
    } else {
        None
    };
    let seconds = if status.battery_life_time == u32::MAX {
        None
    } else {
        Some(status.battery_life_time)
    };
    Some(BatteryStatus {
        percent,
        on_ac: status.ac_line_status != 0,
        charging: status.battery_flag & 8 != 0,
        seconds_remaining: seconds,
        present: true,
        rate_mw: kernel_battery.map(|state| state.rate),
        discharging: kernel_battery.is_some_and(|state| state.discharging),
        remaining_mwh: kernel_battery.and_then(|state| state.remaining_mwh),
        max_mwh: kernel_battery.and_then(|state| state.max_mwh),
    })
}

/// Kernel `SYSTEM_BATTERY_STATE` projection used by the watts display. Only
/// the fields power-mode consumes; the full structure is documented in
/// WinNT.h and its layout verified against ntpoapi.h.
#[cfg(windows)]
#[derive(Debug, Clone, Copy)]
struct KernelBatteryState {
    rate: i32,
    discharging: bool,
    remaining_mwh: Option<u32>,
    max_mwh: Option<u32>,
}

/// `NtPowerInformation(SystemBatteryState)` readback. Level 5 is documented
/// in the power-management header set; the output structure layout is:
/// 4 boolean bytes (AC line, present, charging, discharging), 3 spare bytes,
/// 1 tag byte, then six ULONGs — max capacity, remaining capacity, rate,
/// estimated time, two alert thresholds. Offsets verified empirically on the
/// round-7 machine: capacity values land exactly at +8/+12 with plausible
/// mWh magnitudes and the milliwatt rate at +16.
#[cfg(windows)]
fn read_system_battery_state() -> Option<KernelBatteryState> {
    let api = crate::energysaver::ntdll_power_information()?;
    let mut buffer = [0u8; 32];
    let status = unsafe {
        api(
            5, // SystemBatteryState
            std::ptr::null(),
            0,
            buffer.as_mut_ptr().cast(),
            buffer.len() as u32,
        )
    };
    if status != 0 {
        return None;
    }
    let present = buffer[1] != 0;
    if !present {
        return None;
    }
    let max_mwh = u32::from_le_bytes(buffer[8..12].try_into().ok()?);
    let remaining_mwh = u32::from_le_bytes(buffer[12..16].try_into().ok()?);
    let rate = i32::from_le_bytes(buffer[16..20].try_into().ok()?);
    Some(KernelBatteryState {
        rate,
        discharging: buffer[3] != 0,
        remaining_mwh: Some(remaining_mwh),
        max_mwh: (max_mwh != 0).then_some(max_mwh),
    })
}

#[cfg(not(windows))]
pub fn read_battery() -> Option<BatteryStatus> {
    None
}

/// CPU load sampler. One instance lives in the panel's local state; each
/// `sample()` call returns the busy fraction since the previous call.
/// The first sample after creation returns None because there is no
/// meaningful instantaneous value for a delta-based measurement.
#[derive(Default)]
pub struct CpuSampler {
    #[cfg(windows)]
    previous: Option<(u64, u64)>,
}

impl CpuSampler {
    /// Returns busy fraction 0.0-1.0 measured since the previous sample.
    #[cfg(windows)]
    pub fn sample(&mut self) -> Option<f32> {
        let mut idle = 0_u64;
        let mut kernel = 0_u64;
        let mut user = 0_u64;
        if unsafe { GetSystemTimes(&mut idle, &mut kernel, &mut user) } == 0 {
            return None;
        }
        // Kernel time already includes idle time on Windows (documented).
        let busy_total = kernel + user;
        let previous = self.previous.replace((busy_total, idle));
        let (prev_total, prev_idle) = previous?;
        let total_delta = busy_total.wrapping_sub(prev_total);
        let idle_delta = idle.wrapping_sub(prev_idle);
        if total_delta == 0 {
            return None;
        }
        let busy = total_delta.saturating_sub(idle_delta) as f64 / total_delta as f64;
        Some(busy.clamp(0.0, 1.0) as f32)
    }

    #[cfg(not(windows))]
    pub fn sample(&mut self) -> Option<f32> {
        None
    }
}

// ---------------------------------------------------------------------------
// CPU frequency (best-effort, semi-documented NtPowerInformation level 11)
// ---------------------------------------------------------------------------

#[cfg(windows)]
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct ProcessorPowerInformation {
    number: u32,
    max_mhz: u32,
    current_mhz: u32,
    mhz_limit: u32,
    max_idle_state: u32,
    current_idle_state: u32,
}

/// Mean current frequency across processors in MHz, when the kernel reports
/// it. Read-only diagnostic for the panel; failure is silent by design.
#[cfg(windows)]
pub fn read_cpu_mhz() -> Option<u32> {
    let api = crate::energysaver::ntdll_power_information()?;
    let mut buffer = [ProcessorPowerInformation::default(); 64];
    let bytes = std::mem::size_of_val(&buffer) as u32;
    let status = unsafe {
        api(
            11, // ProcessorInformation
            std::ptr::null(),
            0,
            buffer.as_mut_ptr().cast(),
            bytes,
        )
    };
    if status != 0 {
        return None;
    }
    // The kernel fills exactly one entry per logical processor; entry sizes
    // are uniform. Zero entries mean the machine does not report frequency.
    let count = (bytes as usize / std::mem::size_of::<ProcessorPowerInformation>())
        .min(num_cpus_upper_bound());
    let mut sum = 0_u64;
    let mut n = 0_u64;
    for entry in buffer.iter().take(count) {
        if entry.current_mhz > 0 && entry.current_mhz < 20_000 {
            sum += entry.current_mhz as u64;
            n += 1;
        } else {
            break;
        }
    }
    if n == 0 {
        None
    } else {
        Some((sum / n) as u32)
    }
}

#[cfg(windows)]
fn num_cpus_upper_bound() -> usize {
    // Kept deliberately simple: the buffer holds 64 entries and consumer
    // machines do not exceed that; the kernel simply writes fewer.
    64
}

#[cfg(not(windows))]
pub fn read_cpu_mhz() -> Option<u32> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn battery(rate_mw: Option<i32>, charging: bool, discharging: bool) -> BatteryStatus {
        BatteryStatus {
            percent: Some(75),
            on_ac: charging,
            charging,
            seconds_remaining: None,
            present: true,
            rate_mw,
            discharging,
            remaining_mwh: Some(22_000),
            max_mwh: Some(28_880),
        }
    }

    #[test]
    fn watts_hidden_without_battery_or_reading() {
        let mut absent = battery(Some(5000), true, false);
        absent.present = false;
        assert_eq!(watts_display(&absent), None);
        assert_eq!(watts_display(&battery(None, true, false)), None);
    }

    #[test]
    fn watts_hidden_on_zero_rate_and_inert_flags() {
        assert_eq!(watts_display(&battery(Some(0), true, false)), None);
        assert_eq!(watts_display(&battery(Some(0), false, true)), None);
        // Neither direction flag: the battery is inert, any nonzero rate is
        // firmware garbage and must not be displayed.
        assert_eq!(watts_display(&battery(Some(4200), false, false)), None);
        assert_eq!(watts_display(&battery(Some(-4200), false, false)), None);
    }

    #[test]
    fn charging_direction_uses_magnitude() {
        assert_eq!(
            watts_display(&battery(Some(7800), true, false)),
            Some((7.8, WattsDirection::Charging))
        );
        // Negative-while-charging firmware weirdness still renders the
        // correct magnitude because direction comes from the flag.
        assert_eq!(
            watts_display(&battery(Some(-7800), true, false)),
            Some((7.8, WattsDirection::Charging))
        );
    }

    #[test]
    fn discharging_direction_uses_magnitude_for_either_sign_convention() {
        assert_eq!(
            watts_display(&battery(Some(-12300), false, true)),
            Some((12.3, WattsDirection::Discharging))
        );
        assert_eq!(
            watts_display(&battery(Some(12300), false, true)),
            Some((12.3, WattsDirection::Discharging))
        );
    }

    #[test]
    fn charging_flag_wins_when_both_flags_set() {
        // Contradictory firmware state: the documented charging indication
        // is the stronger signal (AC power is present).
        assert_eq!(
            watts_display(&battery(Some(5000), true, true)),
            Some((5.0, WattsDirection::Charging))
        );
    }
}
