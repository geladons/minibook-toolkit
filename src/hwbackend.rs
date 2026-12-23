//! Privileged PawnIO-backed hardware backend.
//!
//! This module is where low-level driver primitives become named, bounded
//! backend operations. It never exposes arbitrary EC/MSR access upward. In the
//! current round-9 stage it is deliberately read-only: module loading and
//! whitelist telemetry are implemented, while RAPL/fan write operations return
//! explicit `Disabled` errors until the complete ownership/recovery safety
//! architecture is present and live-validated.

use crate::ecproto::{
    ec_read_byte, EcPortIo, EC_DATA_PORT, EC_STATUS_COMMAND_PORT,
};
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
                    // every system. Creating it still serializes all power-mode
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

    let runtime = EcRuntimeReadings {
        pwm_period: read(EC_REG_PWM_PERIOD)?,
        fan_duty_raw: read(EC_REG_FAN_DUTY)?,
        fan_flags: read(EC_REG_FAN_FLAGS)?,
        cpu_temperature_c: read(EC_REG_CPU_TEMP)?,
        fan_speed_high: read(EC_REG_FAN_SPEED_HIGH)?,
        fan_speed_low: read(EC_REG_FAN_SPEED_LOW)?,
        fan_speed_high_again: read(EC_REG_FAN_SPEED_HIGH)?,
    };
    let battery_percent = include_qualification_extras
        .then(|| read(EC_REG_BATTERY_PERCENT))
        .transpose()?;
    let ec_version_1 = include_qualification_extras
        .then(|| read(EC_REG_VERSION_1))
        .transpose()?;
    let ec_version_2 = include_qualification_extras
        .then(|| read(EC_REG_VERSION_2))
        .transpose()?;
    Ok(EcReadOutcome {
        runtime,
        battery_percent,
        ec_version_1,
        ec_version_2,
        access_ec_mutex_preexisting: guard.preexisting,
        access_ec_mutex_abandoned: guard.abandoned,
    })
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
        // policy, the signed module's own whitelist): power-mode's client
        // only ever writes one register, MSR_PKG_POWER_LIMIT. Any future code
        // path asking for anything else fails here no matter how it arose.
        if msr != MSR_PKG_POWER_LIMIT {
            return Err(format!(
                "refusing MSR write outside the power-mode write whitelist: 0x{msr:X}"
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
    if let Some(path) = std::env::var_os("POWER_MODE_HW_MODULE_DIR") {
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
    root.join("power-mode").join("modules")
}

pub struct PawnIoBackend {
    module_dir: PathBuf,
    probe_attempted: bool,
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
    last_runtime_error: Option<String>,
    last_energy_sample: Option<(u32, i64)>,
}

impl PawnIoBackend {
    pub fn new(module_dir: PathBuf) -> Self {
        Self {
            module_dir,
            probe_attempted: false,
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
            last_runtime_error: None,
            last_energy_sample: None,
        }
    }

    fn probe_once(&mut self) {
        if self.probe_attempted {
            return;
        }
        self.probe_attempted = true;

        match open_driver_only() {
            Ok((_device, version)) => {
                self.driver_version = Some(version);
            }
            Err(error) => {
                self.driver_error = Some(error.clone());
                self.ec_module_error = Some(format!("PawnIO device unavailable: {error}"));
                self.msr_module_error = Some(format!("PawnIO device unavailable: {error}"));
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
            match read_ec_whitelist(device, true) {
                Ok(outcome) => {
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
                }
                Err(error) => self.ec_snapshot_error = Some(error),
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
            service_name: "power-mode-hw".to_owned(),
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
                    detail.push_str("; Access_EC was not preexisting (created cooperative power-mode mutex)");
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
        let fan_control = if self.ec_device.is_some() {
            capability(
                CapabilityState::Disabled,
                "fan writes disabled until ownership, heartbeat, recovery and power-event validation complete",
            )
        } else {
            capability(
                CapabilityState::Unavailable,
                "EC module unavailable; fan control impossible",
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
        if let Some(controller) = self.rapl.as_mut() {
            let detail = controller.release_on_shutdown();
            crate::hwservice::service_log_line(&format!("rapl {detail}"));
        }
    }

    fn resumed_from_power_transition(&mut self) {
        if let Some(controller) = self.rapl.as_mut() {
            let throttlestop_active = Self::throttlestop_active();
            let detail = controller.reapply_after_resume(throttlestop_active);
            crate::hwservice::service_log_line(&format!("rapl {detail}"));
        }
    }

    fn fan_state(&mut self) -> BackendResult<FanState> {
        let outcome = self
            .read_runtime_ec()
            .map_err(BackendError::unavailable)?;
        let runtime = outcome.runtime;
        let manual = runtime.fan_flags & EC_FAN_MANUAL_BIT != 0;
        let rpm = (runtime.fan_speed_high == runtime.fan_speed_high_again).then_some(
            (u32::from(runtime.fan_speed_high) << 8) | u32::from(runtime.fan_speed_low),
        );
        let mut detail = if manual {
            "manual fan bit is set by foreign or unknown ownership; power-mode has not adopted it"
                .to_owned()
        } else {
            "EC automatic fan control; read-only telemetry".to_owned()
        };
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

    fn set_fan_mode(&mut self, _mode: FanModeWire) -> BackendResult<String> {
        Err(BackendError::disabled(
            "fan writes are disabled until ownership, heartbeat, recovery and power-event validation complete",
        ))
    }

    fn supervised_fan_recovery(&mut self) -> BackendResult<String> {
        Err(BackendError::disabled(
            "supervised fan recovery is not implemented; no ownership marker is written or cleared",
        ))
    }
}

pub fn create_backend() -> Box<dyn HardwareBackend> {
    Box::new(PawnIoBackend::new(default_module_directory()))
}
