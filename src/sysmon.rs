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
    // battery_flag bits: 1 = high, 2 = low, 4 = critical, 8 = charging,
    // 128 = no system battery, 255 = unknown status.
    if status.battery_flag == 255 || status.battery_flag & 128 != 0 {
        return Some(BatteryStatus {
            percent: None,
            on_ac: status.ac_line_status != 0,
            charging: false,
            seconds_remaining: None,
            present: false,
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
