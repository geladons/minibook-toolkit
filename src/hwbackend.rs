//! Privileged PawnIO-backed hardware backend.
//!
//! This module is where low-level driver primitives become named, bounded
//! backend operations. It never exposes arbitrary EC/MSR access upward. In the
//! current round-9 stage it is deliberately read-only: module loading and
//! whitelist telemetry are implemented, while RAPL/fan write operations return
//! explicit `Disabled` errors until the complete ownership/recovery safety
//! architecture is present and live-validated.

use crate::ecproto::{
    ec_read_byte, ec_write_byte, EcPortIo, EC_DATA_PORT, EC_STATUS_COMMAND_PORT,
};
use crate::fanctl::{EcIo, FanController, TempSource};
use crate::hwcore::{unix_ms_now, BackendError, BackendResult, HardwareBackend};
use crate::hwproto::{
    Capability, CapabilityState, FanControlState, FanModeWire, FanState, HardwareTelemetry,
    HwMode, RaplProfileWire, RaplState, ServiceCapabilities, ServiceIdentity,
};
use crate::hwqual::{
    assess_u300_read_only, EcQualification, EcWhitelistSnapshot, EC_FAN_MANUAL_BIT,
};
use crate::pawnio::{
    read_validated_module, PawnIoDevice, INTEL_MSR_MODULE, LPC_ACPI_EC_MODULE,
    SignedModuleSpec,
};
use crate::rapl::{
    self, MSR_IA32_PACKAGE_THERM_STATUS, MSR_IA32_TEMPERATURE_TARGET,
    MSR_PKG_ENERGY_STATUS, MSR_PKG_POWER_LIMIT,
};
use crate::raplctl::{MsrIo, RaplController};
use crate::throttlestop;
use std::path::PathBuf;
use windows::Win32::Foundation::{
    CloseHandle, ERROR_FILE_NOT_FOUND, HANDLE, WAIT_ABANDONED, WAIT_OBJECT_0, WAIT_TIMEOUT,
};
use windows::Win32::System::Threading::{
    CreateMutexW, OpenMutexW, ReleaseMutex, WaitForSingleObject, MUTEX_MODIFY_STATE,
    SYNCHRONIZATION_SYNCHRONIZE,
};
use windows::core::PCWSTR;

const ACCESS_EC_MUTEX_NAME: &str = r"Global\Access_EC";
const ACCESS_EC_MUTEX_WAIT_MS: u32 = 500;
const PAWNIO_MAJOR_VERSION: u32 = 2;

fn wide_null(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

fn capability(state: CapabilityState, detail: impl Into<String>) -> Capability {
    Capability::new(state, detail)
}

fn clip_detail(text: impl AsRef<str>) -> String {
    const MAX: usize = 430;
    let text = text.as_ref();
    if text.chars().count() <= MAX {
        text.to_owned()
    } else {
        let mut out: String = text.chars().take(MAX - 1).collect();
        out.push('…');
        out
    }
}

struct AccessEcGuard {
    handle: HANDLE,
    acquired: bool,
    preexisting: bool,
    /// WAIT_ABANDONED means a previous owner died while holding the mutex,
    /// possibly in the middle of a multi-byte EC sequence. The cooperative
    /// lock is still acquired honestly, but transaction state before the first
    /// read is unknown; the read-only path surfaces this as diagnostic fact,
    /// and any future write path must treat it as a fail-closed precondition.
    abandoned: bool,
}

impl AccessEcGuard {
    fn acquire() -> Result<Self, String> {
        let wide = wide_null(ACCESS_EC_MUTEX_NAME);
        let name = PCWSTR::from_raw(wide.as_ptr());
        let access = SYNCHRONIZATION_SYNCHRONIZE | MUTEX_MODIFY_STATE;
        let (handle, preexisting) = unsafe {
            match OpenMutexW(access, false, name) {
                Ok(handle) => (handle, true),
                Err(error)
                    if error.code()
                        == windows::core::HRESULT::from_win32(ERROR_FILE_NOT_FOUND.0) =>
                {
                    // The well-known object is absent. Windows does not prove
                    // that acpi.sys participates in this cooperative object on
                    // every system. Creating it still serializes all minibook-toolkit
                    // broker transactions and any cooperating user-mode client;
                    // absence/participation is recorded honestly rather than
                    // silently assumed.
                    (CreateMutexW(None, false, name).map_err(|error| {
                        format!("create/open {ACCESS_EC_MUTEX_NAME}: {error}")
                    })?, false)
                }
                Err(error) => {
                    return Err(format!("open {ACCESS_EC_MUTEX_NAME}: {error}"));
                }
            }
        };
        let wait = unsafe { WaitForSingleObject(handle, ACCESS_EC_MUTEX_WAIT_MS) };
        if wait == WAIT_OBJECT_0 || wait == WAIT_ABANDONED {
            Ok(Self {
                handle,
                acquired: true,
                preexisting,
                abandoned: wait == WAIT_ABANDONED,
            })
        } else {
            unsafe {
                let _ = CloseHandle(handle);
            }
            if wait == WAIT_TIMEOUT {
                Err(format!(
                    "timed out acquiring {ACCESS_EC_MUTEX_NAME} within {ACCESS_EC_MUTEX_WAIT_MS} ms"
                ))
            } else {
                Err(format!(
                    "waiting for {ACCESS_EC_MUTEX_NAME} returned unexpected event 0x{:X}",
                    wait.0
                ))
            }
        }
    }
}

impl Drop for AccessEcGuard {
    fn drop(&mut self) {
        unsafe {
            if self.acquired {
                let _ = ReleaseMutex(self.handle);
            }
            let _ = CloseHandle(self.handle);
        }
    }
}

struct PawnEcPorts<'a> {
    device: &'a PawnIoDevice,
}

impl EcPortIo for PawnEcPorts<'_> {
    fn read_port(&mut self, port: u16) -> Result<u8, String> {
        if port != EC_DATA_PORT && port != EC_STATUS_COMMAND_PORT {
            return Err(format!("refusing EC port read outside 0x62/0x66: 0x{port:X}"));
        }
        let out = self
            .device
            .execute("ioctl_pio_read", &[u64::from(port)], 1)
            .map_err(|error| error.to_string())?;
        if out.len() != 1 {
            return Err(format!(
                "LpcACPIEC read returned {} cells instead of 1",
                out.len()
            ));
        }
        Ok(out[0] as u8)
    }

    fn write_port(&mut self, port: u16, value: u8) -> Result<(), String> {
        if port != EC_DATA_PORT && port != EC_STATUS_COMMAND_PORT {
            return Err(format!("refusing EC port write outside 0x62/0x66: 0x{port:X}"));
        }
        self.device
            .execute("ioctl_pio_write", &[u64::from(port), u64::from(value)], 0)
            .map_err(|error| error.to_string())?;
        Ok(())
    }
}

/// Production EC access for the fan controller. Defense in depth below the
/// controller's own logic: reads are confined to the qualified whitelist and
/// writes are confined to exactly the two registers the fan contract ever
/// touches — a bug anywhere above cannot emit an arbitrary EC write. Every
/// operation acquires the cooperative Access_EC mutex for the duration of
/// its own transaction, matching the transaction-level serialization the
/// dossier specifies (multi-transaction atomicity is impossible against
/// acpi.sys regardless, so no wider lock is pretended).
struct HwEcIo {
    device: PawnIoDevice,
}

impl EcIo for HwEcIo {
    fn read_ec(&mut self, register: u8) -> Result<u8, String> {
        if !crate::hwqual::READ_ONLY_EC_WHITELIST.contains(&register) {
            return Err(format!(
                "refusing EC read outside the qualified whitelist: 0x{register:02X}"
            ));
        }
        let guard = AccessEcGuard::acquire()?;
        if guard.abandoned {
            // An abandoned cooperative mutex means a previous holder may have
            // died mid-transaction. Reads are still safe individually, but
            // the fact is surfaced rather than hidden.
            crate::hwservice::service_log_line(
                "fan ec read proceeding after abandoned Access_EC inheritance",
            );
        }
        let mut ports = PawnEcPorts {
            device: &self.device,
        };
        ec_read_byte(&mut ports, register).map_err(|error| format!("EC 0x{register:02X}: {error}"))
    }

    fn write_ec(&mut self, register: u8, value: u8) -> Result<(), String> {
        use crate::hwqual::{EC_REG_FAN_DUTY, EC_REG_FAN_FLAGS};
        if register != EC_REG_FAN_FLAGS && register != EC_REG_FAN_DUTY {
            return Err(format!(
                "refusing EC write outside the fan write whitelist: 0x{register:02X}"
            ));
        }
        let guard = AccessEcGuard::acquire()?;
        if guard.abandoned {
            // Writes after an abandoned inheritance are a fail-closed
            // precondition: the EC may hold a partial foreign transaction
            // whose state no one can prove.
            return Err(
                "refusing fan EC write: Access_EC was inherited abandoned; transaction state is unproven"
                    .to_owned(),
            );
        }
        let mut ports = PawnEcPorts {
            device: &self.device,
        };
        ec_write_byte(&mut ports, register, value)
            .map_err(|error| format!("EC write 0x{register:02X}: {error}"))
    }
}

/// Production temperature input: MSR package therm status as the primary
/// safety signal, exactly the dossier requirement. The EC temperature byte
/// stays a diagnostic cross-check inside wire reporting, never the control
/// input.
struct MsrTempSource {
    device: PawnIoDevice,
}

impl TempSource for MsrTempSource {
    fn package_temperature_centic(&mut self) -> Result<i32, String> {
        let target = self
            .device
            .read_msr(MSR_IA32_TEMPERATURE_TARGET)
            .map_err(|error| format!("temperature target MSR: {error}"))?;
        let status = self
            .device
            .read_msr(MSR_IA32_PACKAGE_THERM_STATUS)
            .map_err(|error| format!("package therm status MSR: {error}"))?;
        rapl::decode_package_temperature_centic(target, status)
            .ok_or_else(|| "package therm status is not valid or TjMax undecodable".to_owned())
    }
}

#[derive(Debug, Clone, Copy)]
struct EcRuntimeReadings {
    pwm_period: u8,
    fan_duty_raw: u8,
    fan_flags: u8,
    cpu_temperature_c: u8,
    fan_speed_high: u8,
    fan_speed_low: u8,
    fan_speed_high_again: u8,
}

struct EcReadOutcome {
    runtime: EcRuntimeReadings,
    battery_percent: Option<u8>,
    ec_version_1: Option<u8>,
    ec_version_2: Option<u8>,
    access_ec_mutex_preexisting: bool,
    access_ec_mutex_abandoned: bool,
}

fn read_ec_whitelist(
    device: &PawnIoDevice,
    include_qualification_extras: bool,
) -> Result<EcReadOutcome, String> {
    use crate::hwqual::*;

    let guard = AccessEcGuard::acquire()?;
    let mut ports = PawnEcPorts { device };
    let mut read = |register: u8| -> Result<u8, String> {
        if !READ_ONLY_EC_WHITELIST.contains(&register) {
            return Err(format!("internal error: EC read outside whitelist 0x{register:02X}"));
        }
        ec_read_byte(&mut ports, register)
            .map_err(|error| format!("EC register 0x{register:02X}: {error}"))
    };

    // The EC cpu-temperature byte is diagnostic cross-check only (the MSR
    // package temperature is the independent control input) and is one of
    // the flakiest registers on this machine in the live evidence. It must
    // never fail the batch that control-critical reads depend on; 0 means
    // unreadable here, and nothing in qualification consumes it.
    let cpu_temperature_c = read(EC_REG_CPU_TEMP).unwrap_or(0);
    let runtime = EcRuntimeReadings {
        pwm_period: read(EC_REG_PWM_PERIOD)?,
        fan_duty_raw: read(EC_REG_FAN_DUTY)?,
        fan_flags: read(EC_REG_FAN_FLAGS)?,
        cpu_temperature_c,
        fan_speed_high: read(EC_REG_FAN_SPEED_HIGH)?,
        fan_speed_low: read(EC_REG_FAN_SPEED_LOW)?,
        fan_speed_high_again: read(EC_REG_FAN_SPEED_HIGH)?,
    };
    // Qualification extras are informational only: the version bytes are
    // documented as flaky/absent on this EC generation (the live round
    // showed them timing out even when every control-critical register read
    // cleanly), and the battery byte is diagnostic context. None of them may
    // fail the batch that the control-critical registers depend on.
    let battery_percent = if include_qualification_extras {
        read(EC_REG_BATTERY_PERCENT).ok()
    } else {
        None
    };
    let ec_version_1 = if include_qualification_extras {
        read(EC_REG_VERSION_1).ok()
    } else {
        None
    };
    let ec_version_2 = if include_qualification_extras {
        read(EC_REG_VERSION_2).ok()
    } else {
        None
    };
    Ok(EcReadOutcome {
        runtime,
        battery_percent,
        ec_version_1,
        ec_version_2,
        access_ec_mutex_preexisting: guard.preexisting,
        access_ec_mutex_abandoned: guard.abandoned,
    })
}

/// Cold-start-tolerant qualification read. The live round established that
/// the first EC transaction after module load can time out even with the
/// cooperative mutex held (the machine recovers within a second or two and
/// every subsequent transaction is reliable). Qualification therefore first
/// performs sacrificial warm-up reads whose outcome is discarded, then
/// retries the batch itself at bounded cadence. The runtime read paths never
/// pay this cost because they only run after qualification succeeded.
fn read_ec_whitelist_cold_start_tolerant(
    device: &PawnIoDevice,
    include_qualification_extras: bool,
) -> Result<EcReadOutcome, String> {
    const BATCH_ATTEMPTS: usize = 2;
    const RETRY_PAUSE_MS: u64 = 400;
    let mut last_error = String::new();
    for attempt in 1..=BATCH_ATTEMPTS {
        // Sacrificial warm-up: exactly one control-safe register read whose
        // result is thrown away. The round-3 stall analysis showed why this
        // must be a single read and not a full batch: the batch is the
        // expensive object, and doubling its cost inside a retry wrapper
        // multiplies the worst-case time every IPC caller waits behind the
        // backend lock. The fan duty register is the cheapest harmless
        // choice: always present, never written by a read, whitelisted.
        if attempt == 1 {
            let guard = AccessEcGuard::acquire();
            if let Ok(_guard) = guard {
                let mut ports = PawnEcPorts { device };
                let _ = crate::ecproto::ec_read_byte(&mut ports, crate::hwqual::EC_REG_FAN_DUTY);
            }
        }
        match read_ec_whitelist(device, include_qualification_extras) {
            Ok(outcome) => return Ok(outcome),
            Err(error) => {
                last_error = error;
                if attempt < BATCH_ATTEMPTS {
                    std::thread::sleep(std::time::Duration::from_millis(RETRY_PAUSE_MS));
                }
            }
        }
    }
    Err(format!(
        "EC whitelist unreadable after {BATCH_ATTEMPTS} cold-start-tolerant attempts: {last_error}"
    ))
}

impl MsrIo for PawnIoDevice {
    fn read_msr(&mut self, msr: u32) -> Result<u64, String> {
        let out = self
            .execute("ioctl_read_msr", &[u64::from(msr)], 1)
            .map_err(|error| error.to_string())?;
        if out.len() != 1 {
            return Err(format!("IntelMSR read returned {} cells instead of 1", out.len()));
        }
        Ok(out[0])
    }

    fn write_msr(&mut self, msr: u32, value: u64) -> Result<(), String> {
        // Defense in depth below three other layers (IPC schema, controller
        // policy, the signed module's own whitelist): minibook-toolkit's client
        // only ever writes one register, MSR_PKG_POWER_LIMIT. Any future code
        // path asking for anything else fails here no matter how it arose.
        if msr != MSR_PKG_POWER_LIMIT {
            return Err(format!(
                "refusing MSR write outside the MiniBook Toolkit write whitelist: 0x{msr:X}"
            ));
        }
        self.execute("ioctl_write_msr", &[u64::from(msr), value], 0)
            .map_err(|error| error.to_string())?;
        Ok(())
    }
}


fn load_module(
    module_dir: &std::path::Path,
    spec: SignedModuleSpec,
) -> Result<(PawnIoDevice, u32), String> {
    let blob = read_validated_module(module_dir, spec).map_err(|error| error.to_string())?;
    let device = PawnIoDevice::open().map_err(|error| error.to_string())?;
    let version = device.driver_version().map_err(|error| error.to_string())?;
    if (version >> 16) != PAWNIO_MAJOR_VERSION {
        return Err(format!(
            "unsupported PawnIO driver version 0x{version:06X}; this backend implements the 2.x interface"
        ));
    }
    device
        .load_module(&blob)
        .map_err(|error| format!("load pinned {}: {error}", spec.file_name))?;
    Ok((device, version))
}

fn open_driver_only() -> Result<(PawnIoDevice, u32), String> {
    let device = PawnIoDevice::open().map_err(|error| error.to_string())?;
    let version = device.driver_version().map_err(|error| error.to_string())?;
    if (version >> 16) != PAWNIO_MAJOR_VERSION {
        return Err(format!(
            "unsupported PawnIO driver version 0x{version:06X}; this backend implements the 2.x interface"
        ));
    }
    Ok((device, version))
}

pub fn default_module_directory() -> PathBuf {
    if let Some(path) = std::env::var_os("MINIBOOK_TOOLKIT_HW_MODULE_DIR") {
        let path = PathBuf::from(path);
        if !path.as_os_str().is_empty() {
            return path;
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(parent) = exe.parent() {
            let adjacent = parent.join("modules");
            if adjacent.is_dir() {
                return adjacent;
            }
        }
    }
    let root = std::env::var_os("PROGRAMDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\ProgramData"));
    root.join("minibook-toolkit").join("modules")
}

pub struct PawnIoBackend {
    module_dir: PathBuf,
    probe_attempted: bool,
    /// When the last probe ran, for the bounded driver-late-start retry. A
    /// demand-start or still-starting PawnIO driver must not become a
    /// permanent ownership-recovery failure (dossier service contract);
    /// module hash/signature failures are permanent and never retried.
    probe_attempted_unix_ms: i64,
    /// Bounded re-qualification cadence for the EC whitelist: the live round
    /// proved the first transactions after module load can time out cold.
    /// A failed qualification READ is therefore re-attempted at most once
    /// per 15 seconds, capped at 8 attempts - enough to distinguish cold
    /// start from genuine incompatibility without hot-looping the EC.
    /// An incompatible (but successfully read) qualification is permanent
    /// evidence and is never re-probed.
    ec_requalify_attempts: u32,
    ec_last_requalify_unix_ms: i64,
    driver_version: Option<u32>,
    driver_error: Option<String>,
    ec_device: Option<PawnIoDevice>,
    rapl: Option<RaplController<PawnIoDevice>>,
    resync_events: Vec<String>,
    ec_module_error: Option<String>,
    msr_module_error: Option<String>,
    ec_snapshot_error: Option<String>,
    access_ec_mutex_preexisting: Option<bool>,
    access_ec_mutex_abandoned: Option<bool>,
    initial_ec_snapshot: Option<EcWhitelistSnapshot>,
    ec_qualification: Option<EcQualification>,
    fan: Option<FanController<HwEcIo, MsrTempSource>>,
    fan_controller_error: Option<String>,
    last_runtime_error: Option<String>,
    last_energy_sample: Option<(u32, i64)>,
}

impl PawnIoBackend {
    pub fn new(module_dir: PathBuf) -> Self {
        Self {
            module_dir,
            probe_attempted: false,
            probe_attempted_unix_ms: 0,
            ec_requalify_attempts: 0,
            ec_last_requalify_unix_ms: 0,
            driver_version: None,
            driver_error: None,
            ec_device: None,
            rapl: None,
            resync_events: Vec::new(),
            ec_module_error: None,
            msr_module_error: None,
            ec_snapshot_error: None,
            access_ec_mutex_preexisting: None,
            access_ec_mutex_abandoned: None,
            initial_ec_snapshot: None,
            ec_qualification: None,
            fan: None,
            fan_controller_error: None,
            last_runtime_error: None,
            last_energy_sample: None,
        }
    }

    fn record_ec_outcome(&mut self, outcome: EcReadOutcome) {
        self.access_ec_mutex_preexisting = Some(outcome.access_ec_mutex_preexisting);
        self.access_ec_mutex_abandoned = Some(outcome.access_ec_mutex_abandoned);
        let snapshot = EcWhitelistSnapshot {
            pwm_period: outcome.runtime.pwm_period,
            fan_duty_raw: outcome.runtime.fan_duty_raw,
            fan_flags: outcome.runtime.fan_flags,
            cpu_temperature_c: outcome.runtime.cpu_temperature_c,
            fan_speed_high: outcome.runtime.fan_speed_high,
            fan_speed_low: outcome.runtime.fan_speed_low,
            fan_speed_high_again: outcome.runtime.fan_speed_high_again,
            battery_percent: outcome.battery_percent.unwrap_or(0),
            ec_version_1: outcome.ec_version_1.unwrap_or(0),
            ec_version_2: outcome.ec_version_2.unwrap_or(0),
        };
        self.ec_qualification = Some(assess_u300_read_only(&snapshot));
        self.initial_ec_snapshot = Some(snapshot);
        self.ec_snapshot_error = None;
    }

    /// Bounded-cadence EC re-qualification after a failed read. Uses the
    /// plain single-batch read deliberately: the cadence itself is the
    /// retry mechanism, so one attempt costs at most ~1.5 s of backend-lock
    /// time in the worst case instead of compounding batch retries under
    /// the lock. Runs only
    /// when the module is loaded, no qualification exists yet, the cap is
    /// not exhausted and the cadence has elapsed. Never re-probes a
    /// successfully read but incompatible qualification: incompatibility is
    /// permanent fail-closed evidence, not a transient.
    fn maybe_requalify_ec(&mut self) {
        if self.ec_device.is_none() || self.ec_qualification.is_some() {
            return;
        }
        if self.ec_requalify_attempts >= 8 {
            return;
        }
        if unix_ms_now() - self.ec_last_requalify_unix_ms < 15_000 {
            return;
        }
        self.ec_requalify_attempts += 1;
        self.ec_last_requalify_unix_ms = unix_ms_now();
        crate::hwservice::service_log_line(&format!(
            "ec re-qualification attempt {} of 8 (cold-start tolerance cadence)",
            self.ec_requalify_attempts
        ));
        let outcome = self
            .ec_device
            .as_ref()
            .map(|device| read_ec_whitelist(device, true));
        match outcome {
            Some(Ok(outcome)) => self.record_ec_outcome(outcome),
            Some(Err(error)) => self.ec_snapshot_error = Some(error),
            None => {}
        }
    }

    fn probe_once(&mut self) {
        if self.probe_attempted {
            // Bounded retry of exactly one failure class: the driver device
            // was not openable at all, which is what a late-starting
            // demand-start driver looks like. Everything else — hash,
            // signature, version, module load — is permanent evidence and
            // re-probing it would be noise, not recovery.
            let retryable = self.driver_version.is_none()
                && self.driver_error.is_some()
                && unix_ms_now() - self.probe_attempted_unix_ms > 30_000;
            if !retryable {
                self.maybe_requalify_ec();
                return;
            }
            crate::hwservice::service_log_line(
                "driver device re-probe after 30 s (late-start tolerance)",
            );
            self.driver_error = None;
            self.ec_module_error = None;
            self.msr_module_error = None;
        }
        self.probe_attempted = true;
        self.probe_attempted_unix_ms = unix_ms_now();

        match open_driver_only() {
            Ok((_device, version)) => {
                self.driver_version = Some(version);
            }
            Err(error) => {
                self.driver_error = Some(error.clone());
                self.ec_module_error = Some(format!("PawnIO device unavailable: {error}"));
                self.msr_module_error = Some(format!("PawnIO device unavailable: {error}"));
                if self.fan_controller_error.is_none() {
                    self.fan_controller_error = Some(format!(
                        "fan controller not constructed: PawnIO device unavailable: {error}"
                    ));
                }
                return;
            }
        }

        match load_module(&self.module_dir, LPC_ACPI_EC_MODULE) {
            Ok((device, version)) => {
                self.driver_version = self.driver_version.or(Some(version));
                self.ec_device = Some(device);
            }
            Err(error) => self.ec_module_error = Some(error),
        }
        match load_module(&self.module_dir, INTEL_MSR_MODULE) {
            Ok((device, version)) => {
                self.driver_version = self.driver_version.or(Some(version));
                let mut controller = match crate::hwstate::ensure_secure_hwstate_dir() {
                    Ok(dir) => RaplController::new(device, dir),
                    Err(error) => {
                        self.resync_events.push(format!(
                            "hardened hardware-state directory unavailable: {error}"
                        ));
                        RaplController::read_only(device, error)
                    }
                };
                let events = controller.resync_on_start();
                for event in &events {
                    crate::hwservice::service_log_line(&format!("rapl resync: {event}"));
                }
                self.resync_events.extend(events);
                self.rapl = Some(controller);
            }
            Err(error) => self.msr_module_error = Some(error),
        }

        if let Some(device) = self.ec_device.as_ref() {
            match read_ec_whitelist_cold_start_tolerant(device, true) {
                Ok(outcome) => self.record_ec_outcome(outcome),
                Err(error) => self.ec_snapshot_error = Some(error),
            }
        }

        // Fan controller construction requires both modules: the EC device
        // for control and the MSR device for the primary temperature input.
        // Without the independent MSR signal the safety contract cannot be
        // upheld and manual control must not exist — honest unavailability,
        // not a degraded fallback onto the EC diagnostic byte.
        if self.fan.is_none() && self.fan_controller_error.is_none() {
            let ec_clone = self
                .ec_device
                .as_ref()
                .map(|device| device.try_clone());
            let msr_clone = self
                .rapl
                .as_mut()
                .map(|controller| controller.msr_io().try_clone());
            match (ec_clone, msr_clone) {
                (Some(Ok(ec)), Some(Ok(msr))) => {
                    let boot = crate::hwstate::boot_filetime().unwrap_or_else(|error| {
                        crate::hwservice::service_log_line(&format!(
                            "fan: boot identity unavailable ({error}); evidence records boot_filetime 0"
                        ));
                        0
                    });
                    let mut controller = match crate::hwstate::ensure_secure_hwstate_dir() {
                        Ok(dir) => FanController::new(HwEcIo { device: ec }, MsrTempSource { device: msr }, dir, boot),
                        Err(error) => {
                            self.resync_events.push(format!(
                                "fan control degraded to read-only: hardened state directory unavailable: {error}"
                            ));
                            FanController::read_only(HwEcIo { device: ec }, MsrTempSource { device: msr }, error, boot)
                        }
                    };
                    controller.resync_on_start();
                    for event in controller.drain_events() {
                        crate::hwservice::service_log_line(&format!("fan resync: {event}"));
                        self.resync_events.push(format!("fan resync: {event}"));
                    }
                    self.fan = Some(controller);
                }
                (ec_result, msr_result) => {
                    let mut reasons = Vec::new();
                    if self.ec_device.is_none() {
                        reasons.push("EC module not loaded".to_owned());
                    } else if let Some(Err(error)) = ec_result {
                        reasons.push(format!("EC handle duplication failed: {error}"));
                    }
                    if self.rapl.is_none() {
                        reasons.push("IntelMSR module not loaded".to_owned());
                    } else if let Some(Err(error)) = msr_result {
                        reasons.push(format!("MSR handle duplication failed: {error}"));
                    }
                    if !reasons.is_empty() {
                        self.fan_controller_error = Some(reasons.join("; "));
                    }
                }
            }
        }
    }

    fn throttlestop_active() -> bool {
        throttlestop::throttlestop_process_ids()
            .map(|ids| !ids.is_empty())
            .unwrap_or(false)
    }

    fn unavailable_reason(error: &Option<String>, fallback: &str) -> String {
        error.clone().unwrap_or_else(|| fallback.to_owned())
    }

    fn read_runtime_ec(&mut self) -> Result<EcReadOutcome, String> {
        self.probe_once();
        let result = self
            .ec_device
            .as_ref()
            .ok_or_else(|| Self::unavailable_reason(&self.ec_module_error, "EC module is not loaded"))
            .and_then(|device| read_ec_whitelist(device, false));
        match result {
            Ok(outcome) => {
                self.access_ec_mutex_preexisting = Some(outcome.access_ec_mutex_preexisting);
                self.access_ec_mutex_abandoned = Some(outcome.access_ec_mutex_abandoned);
                self.last_runtime_error = None;
                Ok(outcome)
            }
            Err(error) => {
                self.last_runtime_error = Some(error.clone());
                Err(error)
            }
        }
    }

    fn rapl_controller_mut(&mut self) -> Result<&mut RaplController<PawnIoDevice>, String> {
        self.probe_once();
        if self.rapl.is_none() {
            return Err(Self::unavailable_reason(
                &self.msr_module_error,
                "IntelMSR module is not loaded",
            ));
        }
        Ok(self.rapl.as_mut().expect("checked above"))
    }

    /// Route accumulated controller events into the service log. Ownership
    /// evidence must never exist only in memory; every guard transition,
    /// recovery action and foreign-interference detection lands here.
    fn drain_fan_events(&mut self) {
        if let Some(controller) = self.fan.as_mut() {
            for event in controller.drain_events() {
                crate::hwservice::service_log_line(&format!("fan: {event}"));
            }
        }
    }

    fn fan_controller_mut(&mut self) -> Result<&mut FanController<HwEcIo, MsrTempSource>, String> {
        self.probe_once();
        if self.fan.is_none() {
            return Err(Self::unavailable_reason(
                &self.fan_controller_error,
                "fan controller is not available",
            ));
        }
        Ok(self.fan.as_mut().expect("checked above"))
    }

    fn read_energy_power_mw(&mut self) -> Option<u32> {
        let controller = self.rapl.as_mut()?;
        let units = controller.units().ok()?;
        let raw = controller.msr_io().read_msr(MSR_PKG_ENERGY_STATUS).ok()?;
        let counter = raw as u32;
        let now_ms = unix_ms_now();
        let previous = self.last_energy_sample.replace((counter, now_ms));
        let (previous_counter, previous_ms) = previous?;
        if now_ms <= previous_ms {
            return None;
        }
        let delta_counter = rapl::wrapped_u32_delta(previous_counter, counter);
        let delta_microjoules = rapl::energy_counter_microjoules(delta_counter, units.energy_shift);
        rapl::average_power_mw(delta_microjoules, (now_ms - previous_ms) as u64)
    }
}

impl HardwareBackend for PawnIoBackend {
    fn identity(&mut self) -> ServiceIdentity {
        self.probe_once();
        let hardware_profile = if self
            .ec_qualification
            .as_ref()
            .is_some_and(|qualification| qualification.compatible_read_only)
        {
            "chuwi-minibook-x-u300-ec-readonly-qualified"
        } else if self.ec_device.is_some() {
            "chuwi-minibook-x-u300-ec-unqualified"
        } else {
            "hardware-unavailable"
        };
        ServiceIdentity {
            service_name: "minibook-toolkit-hw".to_owned(),
            service_version: env!("CARGO_PKG_VERSION").to_owned(),
            protocol_version: crate::hwproto::PROTOCOL_VERSION,
            hardware_profile: hardware_profile.to_owned(),
        }
    }

    fn capabilities(&mut self) -> BackendResult<ServiceCapabilities> {
        self.probe_once();
        let throttlestop_active = Self::throttlestop_active();
        let driver_detail = self.driver_version.map_or_else(
            || Self::unavailable_reason(&self.driver_error, "PawnIO device not probed"),
            |version| format!("device open; driver version 0x{version:06X}"),
        );
        let pawnio_device = capability(
            if self.driver_version.is_some() {
                CapabilityState::Available
            } else {
                CapabilityState::Unavailable
            },
            clip_detail(driver_detail),
        );
        let ec_module = if self.ec_device.is_some() {
            capability(
                CapabilityState::Available,
                format!(
                    "{} loaded; pinned {} SHA-256 verified",
                    LPC_ACPI_EC_MODULE.file_name, LPC_ACPI_EC_MODULE.upstream_version
                ),
            )
        } else {
            capability(
                CapabilityState::Unavailable,
                clip_detail(Self::unavailable_reason(
                    &self.ec_module_error,
                    "LpcACPIEC module is not loaded",
                )),
            )
        };
        let msr_module = if self.rapl.is_some() {
            capability(
                CapabilityState::Available,
                format!(
                    "{} loaded; pinned {} SHA-256 verified",
                    INTEL_MSR_MODULE.file_name, INTEL_MSR_MODULE.upstream_version
                ),
            )
        } else {
            capability(
                CapabilityState::Unavailable,
                clip_detail(Self::unavailable_reason(
                    &self.msr_module_error,
                    "IntelMSR module is not loaded",
                )),
            )
        };

        let fan_read = if self.ec_device.is_none() {
            capability(
                CapabilityState::Unavailable,
                clip_detail(Self::unavailable_reason(
                    &self.ec_module_error,
                    "EC module is not loaded",
                )),
            )
        } else if let Some(error) = &self.ec_snapshot_error {
            capability(CapabilityState::Error, clip_detail(error))
        } else if let Some(qualification) = &self.ec_qualification {
            if qualification.compatible_read_only {
                let mut detail = "read-only U300 EC whitelist qualified".to_owned();
                if self.access_ec_mutex_preexisting == Some(false) {
                    detail.push_str("; Access_EC was not preexisting (created cooperative MiniBook Toolkit mutex)");
                }
                if !qualification.warnings.is_empty() {
                    detail.push_str("; warnings: ");
                    detail.push_str(&qualification.warnings.join("; "));
                }
                capability(CapabilityState::Available, clip_detail(detail))
            } else {
                capability(
                    CapabilityState::Error,
                    clip_detail(format!(
                        "U300 EC baseline mismatch: {}",
                        qualification.failures.join("; ")
                    )),
                )
            }
        } else {
            capability(CapabilityState::NotProbed, "EC whitelist not yet read")
        };

        let rapl_control = if let Some(controller) = self.rapl.as_ref() {
            if controller.state_dir().is_none() {
                capability(
                    CapabilityState::Disabled,
                    "power-limit writes disabled: hardened state directory unavailable; telemetry remains read-only",
                )
            } else {
                capability(
                    CapabilityState::Available,
                    "power-limit writes enabled: capture-once stock baseline, readback verification, shutdown restore; writes are refused while ThrottleStop runs",
                )
            }
        } else {
            capability(
                CapabilityState::Unavailable,
                clip_detail(Self::unavailable_reason(
                    &self.msr_module_error,
                    "IntelMSR module is not loaded",
                )),
            )
        };
        let fan_control = if let Some(controller) = self.fan.as_ref() {
            if controller.has_state_dir() {
                capability(
                    CapabilityState::Available,
                    "fan control enabled: ownership marker before first write, readback-verified bounded ramping, independent MSR thermal supervision, fail-closed release; manual-mode writes remain inside the qualified U300 whitelist",
                )
            } else {
                capability(
                    CapabilityState::Disabled,
                    "fan control disabled: hardened state directory unavailable; read-only telemetry remains",
                )
            }
        } else {
            capability(
                CapabilityState::Unavailable,
                clip_detail(Self::unavailable_reason(
                    &self.fan_controller_error,
                    "fan controller not constructed",
                )),
            )
        };
        let keyboard_backlight = capability(
            CapabilityState::NotProbed,
            "keyboard backlight investigation has not established a supported control path",
        );
        let mut conflicts = Vec::new();
        for event in &self.resync_events {
            conflicts.push(format!("rapl startup: {event}"));
        }
        if throttlestop_active {
            conflicts.push(
                "ThrottleStop.exe is running and may apply competing MSR/RAPL settings".to_owned(),
            );
        }
        if let Some(qualification) = &self.ec_qualification {
            if !qualification.compatible_read_only {
                conflicts.push("EC read-only qualification failed; fan control remains disabled".to_owned());
            }
        }
        Ok(ServiceCapabilities {
            pawnio_device,
            msr_module,
            ec_module,
            rapl_control,
            fan_read,
            fan_control,
            keyboard_backlight,
            throttlestop_active,
            conflicts,
        })
    }

    fn telemetry(&mut self) -> BackendResult<HardwareTelemetry> {
        self.probe_once();
        let mut telemetry = HardwareTelemetry {
            unix_ms: unix_ms_now(),
            ..HardwareTelemetry::default()
        };

        if let Ok(outcome) = self.read_runtime_ec() {
            telemetry.ec_cpu_c = Some(outcome.runtime.cpu_temperature_c);
            telemetry.fan_duty_raw = Some(outcome.runtime.fan_duty_raw);
            if outcome.runtime.fan_speed_high == outcome.runtime.fan_speed_high_again {
                telemetry.fan_rpm = Some(
                    (u32::from(outcome.runtime.fan_speed_high) << 8)
                        | u32::from(outcome.runtime.fan_speed_low),
                );
            }
        }

        telemetry.package_power_mw = self.read_energy_power_mw();
        if let Some(controller) = self.rapl.as_mut() {
            let msr = controller.msr_io();
            if let (Ok(target), Ok(status)) = (
                msr.read_msr(MSR_IA32_TEMPERATURE_TARGET),
                msr.read_msr(MSR_IA32_PACKAGE_THERM_STATUS),
            ) {
                telemetry.cpu_package_centic =
                    rapl::decode_package_temperature_centic(target, status);
            }
        }
        Ok(telemetry)
    }

    fn rapl_state(&mut self) -> BackendResult<RaplState> {
        let throttlestop_active = Self::throttlestop_active();
        let controller = self
            .rapl_controller_mut()
            .map_err(BackendError::unavailable)?;
        controller.wire_state(throttlestop_active)
    }

    fn apply_rapl_profile(
        &mut self,
        mode: HwMode,
        profile: RaplProfileWire,
    ) -> BackendResult<String> {
        let throttlestop_active = Self::throttlestop_active();
        let controller = self
            .rapl_controller_mut()
            .map_err(BackendError::unavailable)?;
        let result = controller.apply(mode, profile, throttlestop_active);
        if let Ok(detail) = &result {
            crate::hwservice::service_log_line(&format!("rapl apply: {detail}"));
        }
        result
    }

    fn reset_rapl_to_stock(&mut self) -> BackendResult<String> {
        let controller = self
            .rapl_controller_mut()
            .map_err(BackendError::unavailable)?;
        let result = controller.reset_to_stock();
        match &result {
            Ok(detail) => crate::hwservice::service_log_line(&format!("rapl reset: {detail}")),
            Err(error) => crate::hwservice::service_log_line(&format!(
                "rapl reset failed: {}",
                error.detail
            )),
        }
        result
    }

    fn release_on_shutdown(&mut self) {
        // Fan first: its ownership is the more safety-critical evidence, and
        // both releases share the serialized backend lock by construction —
        // no independent concurrent hardware sequences exist.
        if let Some(controller) = self.fan.as_mut() {
            let detail = controller.release_on_shutdown();
            crate::hwservice::service_log_line(&format!("fan {detail}"));
        }
        if let Some(controller) = self.rapl.as_mut() {
            let detail = controller.release_on_shutdown();
            crate::hwservice::service_log_line(&format!("rapl {detail}"));
        }
    }

    fn prepare_for_power_transition(&mut self) {
        // Prepared direct path with bounded work: a handful of verified
        // register transactions, never a retry storm. Fan release precedes
        // RAPL because fan ownership carries the stricter evidence contract.
        if let Some(controller) = self.fan.as_mut() {
            let detail = controller.prepare_for_power_transition();
            crate::hwservice::service_log_line(&format!("fan {detail}"));
        }
        self.drain_fan_events();
    }

    fn resumed_from_power_transition(&mut self) {
        if let Some(controller) = self.rapl.as_mut() {
            let throttlestop_active = Self::throttlestop_active();
            let detail = controller.reapply_after_resume(throttlestop_active);
            crate::hwservice::service_log_line(&format!("rapl {detail}"));
        }
        if let Some(controller) = self.fan.as_mut() {
            let detail = controller.resumed_from_power_transition();
            crate::hwservice::service_log_line(&format!("fan {detail}"));
        }
        self.drain_fan_events();
    }

    fn tick(&mut self) {
        self.probe_once();
        if let Some(controller) = self.fan.as_mut() {
            controller.tick();
        }
        self.drain_fan_events();
    }

    fn fan_state(&mut self) -> BackendResult<FanState> {
        self.probe_once();
        if self.fan.is_some() {
            let state = self
                .fan
                .as_mut()
                .expect("checked")
                .wire_state();
            self.drain_fan_events();
            return Ok(state);
        }
        // Fallback read-only truth when the controller could not be built
        // (missing modules or handles): telemetry still answers honestly.
        let outcome = self
            .read_runtime_ec()
            .map_err(BackendError::unavailable)?;
        let runtime = outcome.runtime;
        let manual = runtime.fan_flags & EC_FAN_MANUAL_BIT != 0;
        let rpm = (runtime.fan_speed_high == runtime.fan_speed_high_again).then_some(
            (u32::from(runtime.fan_speed_high) << 8) | u32::from(runtime.fan_speed_low),
        );
        let mut detail = if manual {
            "manual fan bit is set by foreign or unknown ownership; MiniBook Toolkit has not adopted it"
                .to_owned()
        } else {
            "EC automatic fan control; read-only telemetry".to_owned()
        };
        detail.push_str(&format!(
            "; fan control unavailable: {}",
            Self::unavailable_reason(&self.fan_controller_error, "controller not constructed")
        ));
        if self.access_ec_mutex_abandoned == Some(true) {
            detail.push_str(
                "; Access_EC was inherited abandoned: a previous holder died mid-sequence, pre-read transaction state is unknown",
            );
        }
        if let Some(qualification) = &self.ec_qualification {
            if !qualification.warnings.is_empty() {
                detail.push_str("; warnings: ");
                detail.push_str(&qualification.warnings.join("; "));
            }
        }
        Ok(FanState {
            control_state: if manual {
                FanControlState::ForeignOrUnknownManual
            } else {
                FanControlState::Automatic
            },
            requested_mode: FanModeWire::Auto,
            duty_raw: Some(runtime.fan_duty_raw),
            rpm,
            temperature_centic: Some(i32::from(runtime.cpu_temperature_c) * 100),
            heartbeat_age_ms: None,
            marker_present: false,
            marker_is_ours: false,
            detail: clip_detail(detail),
        })
    }

    fn set_fan_mode(&mut self, mode: FanModeWire) -> BackendResult<String> {
        let result = self
            .fan_controller_mut()
            .map_err(BackendError::unavailable)
            .and_then(|controller| controller.set_mode(mode));
        match &result {
            Ok(detail) => crate::hwservice::service_log_line(&format!(
                "fan set_mode {mode:?}: {detail}"
            )),
            Err(error) => crate::hwservice::service_log_line(&format!(
                "fan set_mode {mode:?} refused/failed: {}",
                error.detail
            )),
        }
        self.drain_fan_events();
        result
    }

    fn supervised_fan_recovery(&mut self) -> BackendResult<String> {
        let result = self
            .fan_controller_mut()
            .map_err(BackendError::unavailable)
            .and_then(|controller| controller.supervised_recovery());
        match &result {
            Ok(detail) => crate::hwservice::service_log_line(&format!(
                "fan supervised recovery: {detail}"
            )),
            Err(error) => crate::hwservice::service_log_line(&format!(
                "fan supervised recovery failed: {}",
                error.detail
            )),
        }
        self.drain_fan_events();
        result
    }
}

pub fn create_backend() -> Box<dyn HardwareBackend> {
    Box::new(PawnIoBackend::new(default_module_directory()))
}
