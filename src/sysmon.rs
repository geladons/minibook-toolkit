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
//! * CPU frequency: PDH `% Processor Performance` x nominal MHz — the
//!   documented performance counter path, because the semi-documented
//!   `NtPowerInformation(ProcessorInformation)` readback reports the static
//!   nominal clock on modern HWP platforms (measured on the validation
//!   machine: stuck at 900 MHz nominal while the real clock rode 1.4-1.6 GHz
//!   idle). The NtPowerInformation read remains as fallback only.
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
/// Width-stable, honest watts rendering. A firmware magnitude below 50 mW
/// must never round to a false-looking `0.0 W`; the UI says `<0.1` instead.
/// At ordinary magnitudes the field stays four characters wide so 1 Hz
/// telemetry does not jump when one digit appears or disappears.
pub fn watts_value_text(watts: f32) -> String {
    if watts >= 0.0 && watts < 0.05 {
        "<0.1".to_owned()
    } else {
        format!("{watts:>4.1}")
    }
}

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
/// the fields minibook-toolkit consumes; the full structure is documented in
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

/// Nominal (non-turbo) processor frequency in MHz — the base the PDH
/// `% Processor Performance` counter is relative to. Read once from the
/// kernel power-information entries; absent means no frequency telemetry.
#[cfg(windows)]
fn read_cpu_nominal_mhz() -> Option<u32> {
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
    let count = (bytes as usize / std::mem::size_of::<ProcessorPowerInformation>())
        .min(num_cpus_upper_bound());
    for entry in buffer.iter().take(count) {
        if entry.max_mhz > 0 && entry.max_mhz < 20_000 {
            return Some(entry.max_mhz);
        }
        if entry.current_mhz == 0 {
            break;
        }
    }
    None
}

/// Legacy instantaneous readback through NtPowerInformation. Kept as the
/// fallback when PDH is unavailable; on modern HWP platforms it reports the
/// static nominal clock rather than the live frequency, so it is no longer
/// the primary source.
#[cfg(windows)]
fn read_cpu_mhz_legacy() -> Option<u32> {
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

/// Combine a `% Processor Performance` percentage with the nominal clock
/// into effective MHz. Pure for testability.
#[cfg(windows)]
fn effective_mhz(performance_percent: f64, nominal_mhz: u32) -> Option<u32> {
    if !performance_percent.is_finite() || performance_percent <= 0.0 {
        return None;
    }
    let mhz = performance_percent / 100.0 * nominal_mhz as f64;
    if mhz > 0.0 && mhz < 20_000.0 {
        Some(mhz.round() as u32)
    } else {
        None
    }
}

/// Pick the machine-wide `% Processor Performance` sample out of the
/// wildcard expansion: the `_Total` instance when present, otherwise the
/// mean of per-node instances. Pure for testability.
#[cfg(windows)]
fn pick_total_performance(samples: &[(String, f64)]) -> Option<f64> {
    if let Some((_, value)) = samples.iter().find(|(name, _)| name == "_Total") {
        return Some(*value);
    }
    let mut sum = 0.0_f64;
    let mut n = 0_u32;
    for (_, value) in samples {
        if value.is_finite() && *value > 0.0 {
            sum += value;
            n += 1;
        }
    }
    (n > 0).then_some(sum / f64::from(n))
}

/// Live effective CPU frequency in MHz. Primary source: the documented PDH
/// `% Processor Performance` counter, which tracks real HWP frequency
/// (including turbo above 100%). The counter is rate-based, so the very
/// first call only primes it and falls back to the legacy kernel readback;
/// subsequent calls at panel cadence return live deltas. Failure hides the
/// frequency in the panel by design — never a fake number.
#[cfg(windows)]
pub fn read_cpu_mhz() -> Option<u32> {
    use std::cell::RefCell;
    struct FreqState {
        counter: Option<PdhWildcardCounter>,
        nominal_mhz: Option<u32>,
        primed: bool,
    }
    thread_local! {
        static STATE: RefCell<FreqState> = RefCell::new(FreqState {
            counter: PdhWildcardCounter::open(
                "\\Processor Information(*)\\% Processor Performance",
            ),
            nominal_mhz: read_cpu_nominal_mhz(),
            primed: false,
        });
    }
    let live = STATE.with(|state| {
        let mut state = state.borrow_mut();
        let counter = state.counter.as_ref()?;
        counter.collect()?;
        if !state.primed {
            state.primed = true;
            return None;
        }
        let nominal = state.nominal_mhz?;
        let samples = counter.values()?;
        let percent = pick_total_performance(&samples)?;
        effective_mhz(percent, nominal)
    });
    live.or_else(read_cpu_mhz_legacy)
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

// ---------------------------------------------------------------------------
// Round-9 rich monitoring: memory, GPU engines and detailed battery WMI
// ---------------------------------------------------------------------------

/// Physical memory snapshot. Bytes are used rather than MiB so the UI can
/// choose one consistent decimal format without losing small-machine detail.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MemoryStatus {
    pub total_bytes: u64,
    pub available_bytes: u64,
}

impl MemoryStatus {
    pub fn used_bytes(&self) -> u64 {
        self.total_bytes.saturating_sub(self.available_bytes)
    }

    pub fn used_percent(&self) -> Option<f32> {
        if self.total_bytes == 0 {
            None
        } else {
            Some((self.used_bytes() as f64 * 100.0 / self.total_bytes as f64) as f32)
        }
    }
}

#[cfg(windows)]
#[repr(C)]
struct MemoryStatusEx {
    length: u32,
    memory_load: u32,
    total_phys: u64,
    avail_phys: u64,
    total_page_file: u64,
    avail_page_file: u64,
    total_virtual: u64,
    avail_virtual: u64,
    avail_extended_virtual: u64,
}

#[cfg(windows)]
#[link(name = "kernel32")]
extern "system" {
    fn GlobalMemoryStatusEx(buffer: *mut MemoryStatusEx) -> i32;
}

/// Documented `GlobalMemoryStatusEx` read. This is cheap, read-only and safe
/// to sample at the panel's 1 Hz cadence.
#[cfg(windows)]
pub fn read_memory_status() -> Option<MemoryStatus> {
    let mut raw = MemoryStatusEx {
        length: std::mem::size_of::<MemoryStatusEx>() as u32,
        memory_load: 0,
        total_phys: 0,
        avail_phys: 0,
        total_page_file: 0,
        avail_page_file: 0,
        total_virtual: 0,
        avail_virtual: 0,
        avail_extended_virtual: 0,
    };
    if unsafe { GlobalMemoryStatusEx(&mut raw) } == 0 || raw.total_phys == 0 {
        return None;
    }
    Some(MemoryStatus {
        total_bytes: raw.total_phys,
        available_bytes: raw.avail_phys,
    })
}

#[cfg(not(windows))]
pub fn read_memory_status() -> Option<MemoryStatus> {
    None
}

/// Parsed identity of one `\GPU Engine(*)` performance-counter instance.
/// The instance name shape is stable enough for diagnostics but parsing is
/// deliberately strict: anything unexpected is ignored rather than guessed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GpuEngineInstanceName {
    pub pid: u32,
    /// High/low LUID hex text exactly as the counter exposes it, lowercase.
    pub luid: String,
    pub phys: u32,
    pub engine: u32,
    pub engine_type: String,
}

/// Parse names such as
/// `pid_10296_luid_0x00000000_0x00010385_phys_0_eng_0_engtype_3d`.
/// No regular-expression dependency is needed for this fixed token grammar.
pub fn parse_gpu_engine_instance(name: &str) -> Option<GpuEngineInstanceName> {
    let rest = name.strip_prefix("pid_")?;
    let (pid_text, rest) = rest.split_once("_luid_")?;
    let pid = pid_text.parse().ok()?;
    let (luid_text, rest) = rest.split_once("_phys_")?;
    if !luid_text.starts_with("0x") || !luid_text.contains("_0x") {
        return None;
    }
    let (phys_text, rest) = rest.split_once("_eng_")?;
    let phys = phys_text.parse().ok()?;
    let (engine_text, engine_type) = rest.split_once("_engtype_")?;
    let engine = engine_text.parse().ok()?;
    if engine_type.contains('_') {
        // The engtype suffix is the final token in the observed grammar.
        // Rejecting underscores avoids accidentally accepting a future suffix
        // as if it were the same engine type.
        return None;
    }
    Some(GpuEngineInstanceName {
        pid,
        luid: luid_text.to_ascii_lowercase(),
        phys,
        engine,
        engine_type: engine_type.to_ascii_lowercase(),
    })
}

/// Aggregate the per-process GPU-engine counter exactly along the documented
/// engine model: utilization samples belonging to the same physical engine are
/// summed across processes, then the busiest engine represents the adapter.
/// When more than one adapter is present this function returns the busiest
/// adapter value; per-adapter UI can be added later without changing the
/// parser. Values are clamped to 0-100 because counter noise is not a useful
/// product signal.
pub fn aggregate_gpu_utilization(samples: &[(String, f64)]) -> Option<f32> {
    let mut engines = std::collections::HashMap::<(String, u32, u32, String), f64>::new();
    for (name, value) in samples {
        if !value.is_finite() || *value < 0.0 {
            continue;
        }
        let Some(parsed) = parse_gpu_engine_instance(name) else {
            continue;
        };
        *engines
            .entry((parsed.luid, parsed.phys, parsed.engine, parsed.engine_type))
            .or_insert(0.0) += value;
    }
    let mut adapters = std::collections::HashMap::<(String, u32), f64>::new();
    for ((luid, phys, _engine, _kind), value) in engines {
        let entry = adapters.entry((luid, phys)).or_insert(0.0);
        *entry = entry.max(value);
    }
    adapters
        .values()
        .copied()
        .reduce(f64::max)
        .map(|value| value.clamp(0.0, 100.0) as f32)
}

#[cfg(windows)]
use windows::core::PCWSTR;
#[cfg(windows)]
use windows::Win32::System::Performance::{
    PdhAddEnglishCounterW, PdhCloseQuery, PdhCollectQueryData, PdhGetFormattedCounterArrayW,
    PdhOpenQueryW, PDH_CSTATUS_VALID_DATA, PDH_FMT_COUNTERVALUE_ITEM_W, PDH_FMT_DOUBLE,
    PDH_HCOUNTER, PDH_HQUERY, PDH_MORE_DATA,
};

#[cfg(windows)]
fn wide_null(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

#[cfg(windows)]
unsafe fn wide_pointer_to_string(ptr: *const u16) -> Option<String> {
    if ptr.is_null() {
        return None;
    }
    let mut len = 0usize;
    while unsafe { *ptr.add(len) } != 0 {
        len += 1;
        if len > 512 {
            return None;
        }
    }
    let slice = unsafe { std::slice::from_raw_parts(ptr, len) };
    Some(String::from_utf16_lossy(slice))
}

#[cfg(windows)]
struct PdhWildcardCounter {
    query: PDH_HQUERY,
    counter: PDH_HCOUNTER,
}

#[cfg(windows)]
impl PdhWildcardCounter {
    fn open(path: &str) -> Option<Self> {
        let mut query = PDH_HQUERY::default();
        if unsafe { PdhOpenQueryW(PCWSTR::null(), 0, &mut query) } != 0 || query.is_invalid() {
            return None;
        }
        let path_wide = wide_null(path);
        let mut counter = PDH_HCOUNTER::default();
        if unsafe {
            PdhAddEnglishCounterW(
                query,
                PCWSTR::from_raw(path_wide.as_ptr()),
                0,
                &mut counter,
            )
        } != 0
            || counter.is_invalid()
        {
            unsafe { PdhCloseQuery(query) };
            return None;
        }
        Some(Self { query, counter })
    }

    fn collect(&self) -> Option<()> {
        (unsafe { PdhCollectQueryData(self.query) } == 0).then_some(())
    }

    fn values(&self) -> Option<Vec<(String, f64)>> {
        let mut size = 0u32;
        let mut count = 0u32;
        let first = unsafe {
            PdhGetFormattedCounterArrayW(
                self.counter,
                PDH_FMT_DOUBLE,
                &mut size,
                &mut count,
                None,
            )
        };
        if first != PDH_MORE_DATA || size == 0 || count == 0 {
            return None;
        }
        // u64 storage gives the buffer the required 8-byte alignment for the
        // x64 PDH item structures; PDH owns the pointed-to strings inside the
        // same allocation.
        let words = (size as usize + 7) / 8;
        let mut storage = vec![0u64; words];
        let mut actual_count = 0u32;
        let second = unsafe {
            PdhGetFormattedCounterArrayW(
                self.counter,
                PDH_FMT_DOUBLE,
                &mut size,
                &mut actual_count,
                Some(storage.as_mut_ptr().cast::<PDH_FMT_COUNTERVALUE_ITEM_W>()),
            )
        };
        if second != 0 || actual_count == 0 {
            return None;
        }
        let items = storage.as_ptr().cast::<PDH_FMT_COUNTERVALUE_ITEM_W>();
        let mut out = Vec::new();
        for index in 0..actual_count as usize {
            let item = unsafe { &*items.add(index) };
            if item.FmtValue.CStatus != PDH_CSTATUS_VALID_DATA {
                continue;
            }
            if let Some(name) = unsafe { wide_pointer_to_string(item.szName.as_ptr()) } {
                out.push((name, unsafe { item.FmtValue.Anonymous.doubleValue }));
            }
        }
        Some(out)
    }
}

#[cfg(windows)]
impl Drop for PdhWildcardCounter {
    fn drop(&mut self) {
        if !self.query.is_invalid() {
            unsafe { PdhCloseQuery(self.query) };
        }
    }
}

/// GPU utilization/memory sampler backed by documented PDH counters.
/// No vendor SDK, driver-specific IOCTL or GPL-derived implementation is
/// involved. Frequency is intentionally absent: neither PDH nor DXGI exposes
/// a supported generic instantaneous GPU-clock API on this machine class.
#[cfg(windows)]
pub struct GpuSampler {
    engines: Option<PdhWildcardCounter>,
    shared_memory: Option<PdhWildcardCounter>,
    primed: bool,
}

#[cfg(windows)]
impl Default for GpuSampler {
    fn default() -> Self {
        Self {
            engines: PdhWildcardCounter::open("\\GPU Engine(*)\\Utilization Percentage"),
            shared_memory: PdhWildcardCounter::open("\\GPU Adapter Memory(*)\\Shared Usage"),
            primed: false,
        }
    }
}

/// Compact GPU snapshot. `shared_memory_bytes` is a sum across adapters; it
/// is explicitly usage, not total VRAM. Integrated GPUs often report zero
/// dedicated usage and use shared system memory instead.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct GpuStatus {
    pub utilization_percent: Option<f32>,
    pub shared_memory_bytes: Option<u64>,
    /// Supported generic frequency data was not found on Windows through
    /// PDH/DXGI; keeping the field explicit prevents fake precision later.
    pub frequency_mhz: Option<u32>,
}

#[cfg(windows)]
impl GpuSampler {
    /// Collect one sample. The first call primes PDH rate calculation and
    /// normally returns no utilization; subsequent calls are deltas since the
    /// previous collection, which is exactly what the 1 Hz panel cadence wants.
    pub fn sample(&mut self) -> GpuStatus {
        let mut utilization = None;
        if let Some(engines) = &self.engines {
            if engines.collect().is_some() {
                if self.primed {
                    utilization = engines
                        .values()
                        .and_then(|samples| aggregate_gpu_utilization(&samples));
                }
            }
        }
        let mut memory = None;
        if let Some(shared) = &self.shared_memory {
            if shared.collect().is_some() {
                memory = shared.values().map(|samples| {
                    samples
                        .iter()
                        .map(|(_name, value)| value.max(0.0) as u64)
                        .sum::<u64>()
                });
            }
        }
        self.primed = true;
        GpuStatus {
            utilization_percent: utilization,
            shared_memory_bytes: memory,
            frequency_mhz: None,
        }
    }
}

#[cfg(not(windows))]
#[derive(Default)]
pub struct GpuSampler;

#[cfg(not(windows))]
impl GpuSampler {
    pub fn sample(&mut self) -> GpuStatus {
        GpuStatus {
            utilization_percent: None,
            shared_memory_bytes: None,
            frequency_mhz: None,
        }
    }
}

/// Detailed read-only battery telemetry from WMI. All fields are optional
/// because laptop firmware routinely omits or breaks individual classes; the
/// UI must never invent missing wear/cycle data.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct BatteryWmiDetails {
    pub power_online: Option<bool>,
    pub charging: Option<bool>,
    pub discharging: Option<bool>,
    pub critical: Option<bool>,
    pub remaining_capacity_mwh: Option<u32>,
    pub voltage_mv: Option<u32>,
    pub charge_rate_mw: Option<i32>,
    pub discharge_rate_mw: Option<i32>,
    pub full_charge_capacity_mwh: Option<u32>,
    pub cycle_count: Option<u32>,
    pub design_capacity_mwh: Option<u32>,
    pub estimated_charge_remaining: Option<u8>,
    /// Number of WMI classes that failed or were absent during the sample.
    /// Kept as data rather than hidden so diagnostics can distinguish a lean
    /// battery firmware from a broken query path.
    pub failed_classes: u8,
}

impl BatteryWmiDetails {
    /// Battery wear as `(design - full) / design`. Returns None when either
    /// side is unavailable or the values are implausible. A zero result is
    /// meaningful only when both inputs genuinely exist.
    pub fn wear_percent(&self) -> Option<f32> {
        let design = self.design_capacity_mwh?;
        let full = self.full_charge_capacity_mwh?;
        if design == 0 || full > design {
            return None;
        }
        Some((design - full) as f32 * 100.0 / design as f32)
    }
}

#[cfg(windows)]
fn variant_i64(value: &wmi::Variant) -> Option<i64> {
    match value {
        wmi::Variant::UI1(v) => Some((*v).into()),
        wmi::Variant::UI2(v) => Some((*v).into()),
        wmi::Variant::UI4(v) => Some((*v).into()),
        wmi::Variant::UI8(v) => (*v).try_into().ok(),
        wmi::Variant::I1(v) => Some((*v).into()),
        wmi::Variant::I2(v) => Some((*v).into()),
        wmi::Variant::I4(v) => Some((*v).into()),
        wmi::Variant::I8(v) => Some(*v),
        _ => None,
    }
}

#[cfg(windows)]
fn variant_u32(value: &wmi::Variant) -> Option<u32> {
    variant_i64(value).and_then(|v| u32::try_from(v).ok())
}

#[cfg(windows)]
fn variant_i32(value: &wmi::Variant) -> Option<i32> {
    variant_i64(value).and_then(|v| i32::try_from(v).ok())
}

#[cfg(windows)]
fn variant_bool(value: &wmi::Variant) -> Option<bool> {
    match value {
        wmi::Variant::Bool(v) => Some(*v),
        _ => None,
    }
}

#[cfg(windows)]
fn wmi_first_row(
    connection: &wmi::WMIConnection,
    query: &str,
) -> Option<std::collections::HashMap<String, wmi::Variant>> {
    connection
        .raw_query::<std::collections::HashMap<String, wmi::Variant>>(query)
        .ok()
        .and_then(|mut rows| if rows.is_empty() { None } else { Some(rows.remove(0)) })
}

#[cfg(windows)]
struct BatteryWmiSampler {
    root_wmi: wmi::WMIConnection,
    cimv2: wmi::WMIConnection,
}

#[cfg(windows)]
impl BatteryWmiSampler {
    fn new() -> Option<Self> {
        Some(Self {
            root_wmi: wmi::WMIConnection::with_namespace_path("ROOT\\WMI").ok()?,
            cimv2: wmi::WMIConnection::new().ok()?,
        })
    }

    fn sample(&self) -> BatteryWmiDetails {
        let mut out = BatteryWmiDetails::default();
        if let Some(row) = wmi_first_row(&self.root_wmi, "SELECT * FROM BatteryStatus") {
            out.power_online = row.get("PowerOnline").and_then(variant_bool);
            out.charging = row.get("Charging").and_then(variant_bool);
            out.discharging = row.get("Discharging").and_then(variant_bool);
            out.critical = row.get("Critical").and_then(variant_bool);
            out.remaining_capacity_mwh = row.get("RemainingCapacity").and_then(variant_u32);
            out.voltage_mv = row.get("Voltage").and_then(variant_u32);
            out.charge_rate_mw = row.get("ChargeRate").and_then(variant_i32);
            out.discharge_rate_mw = row.get("DischargeRate").and_then(variant_i32);
        } else {
            out.failed_classes += 1;
        }
        if let Some(row) = wmi_first_row(&self.root_wmi, "SELECT * FROM BatteryFullChargedCapacity") {
            out.full_charge_capacity_mwh = row.get("FullChargedCapacity").and_then(variant_u32);
        } else {
            out.failed_classes += 1;
        }
        if let Some(row) = wmi_first_row(&self.root_wmi, "SELECT * FROM BatteryCycleCount") {
            out.cycle_count = row.get("CycleCount").and_then(variant_u32);
        } else {
            out.failed_classes += 1;
        }
        if let Some(row) = wmi_first_row(&self.root_wmi, "SELECT * FROM BatteryStaticData") {
            out.design_capacity_mwh = row.get("DesignedCapacity").and_then(variant_u32);
        } else {
            // BatteryStaticData fails with WMI "Generic failure" on the round-9
            // validation machine; this is firmware/WMI reality, not a Rust error.
            out.failed_classes += 1;
        }
        if let Some(row) = wmi_first_row(&self.cimv2, "SELECT * FROM Win32_Battery") {
            out.estimated_charge_remaining = row
                .get("EstimatedChargeRemaining")
                .and_then(variant_u32)
                .and_then(|v| u8::try_from(v).ok())
                .filter(|v| *v <= 100);
        } else {
            out.failed_classes += 1;
        }
        out
    }
}

#[cfg(windows)]
thread_local! {
    static BATTERY_WMI_SAMPLER: std::cell::RefCell<Option<BatteryWmiSampler>> = const { std::cell::RefCell::new(None) };
}

/// Read detailed battery WMI on the calling thread, caching the two COM
/// connections. This function is intended for the UI sampling path. Kernel
/// sleep-transition telemetry deliberately uses `read_battery` instead and
/// never initializes COM on the power-broadcast thread.
#[cfg(windows)]
pub fn read_battery_wmi_details() -> Option<BatteryWmiDetails> {
    BATTERY_WMI_SAMPLER.with(|slot| {
        let mut slot = slot.borrow_mut();
        if slot.is_none() {
            *slot = BatteryWmiSampler::new();
        }
        slot.as_ref().map(BatteryWmiSampler::sample)
    })
}

#[cfg(not(windows))]
pub fn read_battery_wmi_details() -> Option<BatteryWmiDetails> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn effective_mhz_math_is_exact_and_bounded() {
        assert_eq!(effective_mhz(100.0, 900), Some(900));
        assert_eq!(effective_mhz(180.0, 900), Some(1620));
        assert_eq!(effective_mhz(377.8, 900), Some(3400));
        assert_eq!(effective_mhz(0.0, 900), None);
        assert_eq!(effective_mhz(-5.0, 900), None);
        assert_eq!(effective_mhz(f64::NAN, 900), None);
        assert_eq!(effective_mhz(100_000.0, 900), None);
    }

    #[cfg(windows)]
    #[test]
    fn pick_total_prefers_total_instance() {
        let samples = vec![
            ("0,0".to_string(), 150.0),
            ("0,1".to_string(), 170.0),
            ("_Total".to_string(), 160.0),
        ];
        assert_eq!(pick_total_performance(&samples), Some(160.0));
    }

    #[cfg(windows)]
    #[test]
    fn pick_total_falls_back_to_mean_without_total() {
        let samples = vec![
            ("0,0".to_string(), 150.0),
            ("0,1".to_string(), 170.0),
        ];
        assert_eq!(pick_total_performance(&samples), Some(160.0));
        assert_eq!(pick_total_performance(&[]), None);
    }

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
    fn sub_50mw_never_rounds_to_a_fake_zero_display() {
        assert_eq!(watts_value_text(0.0), "<0.1");
        assert_eq!(watts_value_text(0.049), "<0.1");
        assert_eq!(watts_value_text(0.05), " 0.1");
        assert_eq!(watts_value_text(7.26), " 7.3");
        assert_eq!(watts_value_text(12.0), "12.0");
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

    #[test]
    fn memory_used_percent_is_exact_and_zero_total_is_unknown() {
        let status = MemoryStatus {
            total_bytes: 16_000,
            available_bytes: 4_000,
        };
        assert_eq!(status.used_bytes(), 12_000);
        assert_eq!(status.used_percent(), Some(75.0));
        assert_eq!(
            MemoryStatus {
                total_bytes: 0,
                available_bytes: 0
            }
            .used_percent(),
            None
        );
    }

    #[test]
    fn gpu_engine_instance_parser_accepts_observed_grammar() {
        let parsed = parse_gpu_engine_instance(
            "pid_10296_luid_0x00000000_0x00010385_phys_0_eng_1_engtype_3d",
        )
        .unwrap();
        assert_eq!(parsed.pid, 10296);
        assert_eq!(parsed.luid, "0x00000000_0x00010385");
        assert_eq!(parsed.phys, 0);
        assert_eq!(parsed.engine, 1);
        assert_eq!(parsed.engine_type, "3d");
    }

    #[test]
    fn gpu_engine_instance_parser_rejects_unknown_shape() {
        assert_eq!(parse_gpu_engine_instance(""), None);
        assert_eq!(parse_gpu_engine_instance("pid_1"), None);
        assert_eq!(
            parse_gpu_engine_instance(
                "pid_1_luid_nothex_phys_0_eng_0_engtype_3d"
            ),
            None
        );
        assert_eq!(
            parse_gpu_engine_instance(
                "pid_1_luid_0x0_0x0_phys_0_eng_0_engtype_3d_extra"
            ),
            None
        );
    }

    #[test]
    fn gpu_utilization_sums_processes_per_engine_and_takes_busiest_engine() {
        let samples = vec![
            (
                "pid_1_luid_0x00000000_0x00000042_phys_0_eng_0_engtype_3d".to_owned(),
                10.0,
            ),
            (
                "pid_2_luid_0x00000000_0x00000042_phys_0_eng_0_engtype_3d".to_owned(),
                15.0,
            ),
            (
                "pid_3_luid_0x00000000_0x00000042_phys_0_eng_1_engtype_copy".to_owned(),
                40.0,
            ),
        ];
        assert_eq!(aggregate_gpu_utilization(&samples), Some(40.0));
    }

    #[test]
    fn gpu_utilization_ignores_malformed_and_negative_samples() {
        let samples = vec![
            ("not-an-engine".to_owned(), 99.0),
            (
                "pid_1_luid_0x0_0x1_phys_0_eng_0_engtype_3d".to_owned(),
                -5.0,
            ),
        ];
        assert_eq!(aggregate_gpu_utilization(&samples), None);
    }

    #[test]
    fn gpu_utilization_clamps_counter_noise_to_one_hundred() {
        let samples = vec![
            (
                "pid_1_luid_0x0_0x1_phys_0_eng_0_engtype_3d".to_owned(),
                70.0,
            ),
            (
                "pid_2_luid_0x0_0x1_phys_0_eng_0_engtype_3d".to_owned(),
                70.0,
            ),
        ];
        assert_eq!(aggregate_gpu_utilization(&samples), Some(100.0));
    }

    #[test]
    fn battery_wear_uses_design_minus_full_charge() {
        let details = BatteryWmiDetails {
            design_capacity_mwh: Some(40_000),
            full_charge_capacity_mwh: Some(30_000),
            ..BatteryWmiDetails::default()
        };
        assert_eq!(details.wear_percent(), Some(25.0));
        assert_eq!(
            BatteryWmiDetails {
                design_capacity_mwh: Some(30_000),
                full_charge_capacity_mwh: Some(40_000),
                ..BatteryWmiDetails::default()
            }
            .wear_percent(),
            None
        );
    }
}
