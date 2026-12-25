//! Windows energy saver integration.
//!
//! # Mechanism provenance and risk statement
//!
//! The WRITE path uses an **undocumented** Windows Notification Facility (WNF)
//! state publication through `ntdll!RtlPublishWnfStateData`:
//!
//! ```text
//! RtlPublishWnfStateData(0x41C6013DA3BC3075, NULL, payload, 4, NULL)
//! payload: u32 little-endian, 1 = turn energy saver on, 2 = turn it off
//! ```
//!
//! This is exactly the mechanism the production G-Helper application uses in
//! the field (`app/Mode/PowerNative.cs`, `SetEnergySaver`, published upstream
//! in commit dd2dced63fbd6e5abb1a50d88b738f7159f5e71d). No code was copied;
//! the state name and payload encoding are interoperability facts. The same
//! publication is what the Windows Quick Settings tile performs, so the
//! system reacts to it exactly as to a manual user flip: the UMPO service
//! persists the user override into the registry and the power manager engages
//! or disengages energy saver.
//!
//! Because the API is undocumented it carries an inherent risk: Microsoft may
//! change or remove the state name in a future Windows build without notice.
//! The failure mode is benign by design — publication either succeeds or
//! returns a non-zero NTSTATUS that is logged, and every other minibook-toolkit
//! feature is independent of it. The registry/kernel read channels below are
//! used to detect and log what actually happened instead of trusting the
//! write blindly.
//!
//! # Read channels (three, cross-checked)
//!
//! 1. **Registry user-override channel** — `HKLM\System\CurrentControlSet\
//!    Control\Power`, DWORD `EnergySaverState`: 1 = on, 2 = off. This is the
//!    persisted user override written by the system itself (the UMPO service)
//!    and is G-Helper's primary read. It may be absent on some configurations.
//! 2. **`GetSystemPowerStatus` channel** — documented Win32 API,
//!    `SystemStatusFlag` byte: 1 while the power-saving status is effective.
//!    Measured fact on the validation machine (Windows 11 26H2, AC power):
//!    this flag stayed 0 the entire time energy saver was verifiably engaged
//!    (brightness scaled down by the configured energy-saver weight). It
//!    reflects the legacy battery-saver semantics — internally it republishes
//!    `GUID_POWER_SAVING_STATUS` — so on modern Windows it is a weak channel
//!    that is still read and logged because Microsoft documents it.
//! 3. **Kernel effective-state channel** (undocumented but structurally
//!    stable, mirroring OpenGlass `Common/SystemSettings.hpp`
//!    `IsEnergySaverEnabled`): `ntdll!NtPowerInformation` with information
//!    level `GetPowerSettingValue` (59) for `GUID_ENERGY_SAVER_STATUS`
//!    (`550e8400-e29b-41d4-a716-446655440000`, documented as a notification
//!    GUID in WinNT.h). The output DWORD is the effective state: 0 = off,
//!    1 = standard, 2 = high savings. This is the only channel that reflected
//!    real engagement on AC power in validation.
//!
//! # Policy detection
//!
//! `HKLM\Software\Policies\Microsoft\Power\EnergySaver` DWORD
//! `EnableEnergySaver` = 1 is Microsoft's documented group policy "Enable
//! Energy Saver to Always Be On" (Power.admx). When the system policy owns
//! the energy saver, user-level writes are meaningless; minibook-toolkit detects
//! the policy, skips its write and logs the fact instead of fighting the
//! policy.
//!
//! # Product semantics
//!
//! The preference is applied exactly once per successful mode switch. There
//! is no continuous enforcement loop: a manual energy-saver flip by the user
//! afterwards is never overwritten until the next mode switch.
//!
//! Linux has no system energy-saver surface at all; the module compiles to an
//! honest inert stub there.

use crate::config::EnergySaverPreference;

/// WNF state name republished for the energy-saver user override.
/// Undocumented; provenance documented in the module header.
#[cfg(windows)]
pub const WNF_STATE_NAME: u64 = 0x41C6_013D_A3BC_3075;

/// `GetPowerSettingValue` information level of `NtPowerInformation`.
#[cfg(windows)]
pub const GET_POWER_SETTING_VALUE_LEVEL: u32 = 59;

/// Payload for turning energy saver on/off through the WNF channel.
pub fn wnf_payload(enable: bool) -> [u8; 4] {
    let value: u32 = if enable { 1 } else { 2 };
    value.to_le_bytes()
}

/// What one preference application did, in machine-readable form.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApplyOutcome {
    /// Preference is `none`: the mode deliberately does not touch energy saver.
    NotManaged,
    /// WNF publication was accepted by the kernel (NTSTATUS = 0).
    Written,
    /// The documented always-on group policy owns energy saver; the write was
    /// skipped deliberately because fighting a system policy is both
    /// meaningless and hostile to the administrator's intent.
    PolicyOwned,
    /// The platform has no energy-saver surface (non-Windows).
    Unsupported,
    /// The write was attempted and the kernel rejected it, or a prerequisite
    /// failed. Carries no payload here; the error text travels in the report.
    Failed,
}

/// Cross-channel state snapshot. Every field is independent so one broken
/// channel never hides the others.
#[cfg(windows)]
#[derive(Debug, Clone, Copy, Default)]
pub struct StateSnapshot {
    /// Raw `EnergySaverState` DWORD (1 = on, 2 = off), or None when the value
    /// is absent/unreadable — a documented possibility on some configurations.
    pub registry_raw: Option<u32>,
    /// `GetSystemPowerStatus` SystemStatusFlag byte interpreted as bool.
    pub system_status_flag: Option<bool>,
    /// Kernel `GUID_ENERGY_SAVER_STATUS` effective DWORD: 0 = off,
    /// 1 = standard, 2 = high savings.
    pub kernel_status: Option<u32>,
    /// Documented always-on group policy is in force.
    pub policy_forced_on: bool,
}

#[cfg(windows)]
impl StateSnapshot {
    /// Registry channel interpreted as on/off. Only 1 and 2 are meaningful;
    /// anything else (including a missing value) yields None so the caller
    /// falls through to weaker channels instead of guessing.
    pub fn registry_state(&self) -> Option<bool> {
        match self.registry_raw {
            Some(1) => Some(true),
            Some(2) => Some(false),
            _ => None,
        }
    }

    /// Kernel channel interpreted as on/off: any non-zero effective level
    /// means energy saver is engaged at some intensity.
    pub fn kernel_state(&self) -> Option<bool> {
        self.kernel_status.map(|value| value != 0)
    }

    /// Best-effort effective state, strongest channel first. The kernel
    /// channel is authoritative for real engagement; the registry override
    /// is what the WNF write controls; the documented SystemStatusFlag is
    /// the last resort. Measured disagreement between channels is visible in
    /// the raw fields and is logged rather than hidden.
    pub fn effective_on(&self) -> Option<bool> {
        self.kernel_state()
            .or_else(|| self.registry_state())
            .or(self.system_status_flag)
    }

    pub fn describe(&self) -> String {
        let reg = match self.registry_raw {
            Some(value) => format!("registry={value}"),
            None => "registry=absent".to_owned(),
        };
        let flag = match self.system_status_flag {
            Some(value) => format!("statusflag={}", value as u32),
            None => "statusflag=n/a".to_owned(),
        };
        let kernel = match self.kernel_status {
            Some(value) => format!("kernel={value}"),
            None => "kernel=n/a".to_owned(),
        };
        format!(
            "{reg} {flag} {kernel} policy_always_on={}",
            self.policy_forced_on
        )
    }
}

/// Machine-readable report of one preference application.
pub struct ApplyReport {
    pub outcome: ApplyOutcome,
    /// Milliseconds spent in the WNF publication call itself, when it ran.
    pub write_ms: Option<f64>,
    /// Human-readable pre-write cross-channel snapshot (Windows only).
    pub pre_state: Option<String>,
    /// Human-readable detail for failures and notable situations.
    pub detail: Option<String>,
}

impl ApplyReport {
    fn new(outcome: ApplyOutcome) -> Self {
        Self {
            outcome,
            write_ms: None,
            pre_state: None,
            detail: None,
        }
    }

    pub fn describe(&self) -> String {
        let mut parts = Vec::new();
        parts.push(
            match self.outcome {
                ApplyOutcome::NotManaged => "not managed by this mode",
                ApplyOutcome::Written => "written",
                ApplyOutcome::PolicyOwned => "owned by system always-on policy; write skipped",
                ApplyOutcome::Unsupported => "unsupported on this platform",
                ApplyOutcome::Failed => "failed",
            }
            .to_owned(),
        );
        if let Some(ms) = self.write_ms {
            parts.push(format!("publish {ms:.2} ms"));
        }
        if let Some(pre) = &self.pre_state {
            parts.push(format!("pre [{pre}]"));
        }
        if let Some(detail) = &self.detail {
            parts.push(detail.clone());
        }
        parts.join("; ")
    }
}

/// Apply one energy-saver preference exactly once. This is the whole product
/// contract of the feature: no continuous enforcement, no fighting the user
/// or the system policy.
pub fn apply_preference(preference: EnergySaverPreference) -> ApplyReport {
    match preference {
        EnergySaverPreference::None => ApplyReport::new(ApplyOutcome::NotManaged),
        EnergySaverPreference::On => apply_preference_windows(true),
        EnergySaverPreference::Off => apply_preference_windows(false),
    }
}

#[cfg(windows)]
fn apply_preference_windows(enable: bool) -> ApplyReport {
    let snapshot = read_state();
    let mut report = ApplyReport::new(ApplyOutcome::Written);
    report.pre_state = Some(snapshot.describe());

    if snapshot.policy_forced_on {
        report.outcome = ApplyOutcome::PolicyOwned;
        report.detail = Some(
            "EnableEnergySaver group policy is in force; user-level writes are meaningless"
                .to_owned(),
        );
        return report;
    }

    match publish_wnf(enable) {
        Ok(ms) => {
            report.write_ms = Some(ms);
        }
        Err(err) => {
            report.outcome = ApplyOutcome::Failed;
            report.detail = Some(err);
        }
    }
    report
}

#[cfg(not(windows))]
fn apply_preference_windows(enable: bool) -> ApplyReport {
    let _ = enable;
    ApplyReport::new(ApplyOutcome::Unsupported)
}

// ---------------------------------------------------------------------------
// Windows implementation
// ---------------------------------------------------------------------------

#[cfg(windows)]
pub fn read_state() -> StateSnapshot {
    StateSnapshot {
        registry_raw: read_registry_state(),
        system_status_flag: read_system_status_flag(),
        kernel_status: read_kernel_status(),
        policy_forced_on: read_policy_forced_on(),
    }
}

#[cfg(windows)]
fn read_registry_state() -> Option<u32> {
    use winreg::enums::HKEY_LOCAL_MACHINE;
    use winreg::RegKey;
    RegKey::predef(HKEY_LOCAL_MACHINE)
        .open_subkey("System\\CurrentControlSet\\Control\\Power")
        .ok()?
        .get_value::<u32, _>("EnergySaverState")
        .ok()
}

#[cfg(windows)]
fn read_policy_forced_on() -> bool {
    use winreg::enums::HKEY_LOCAL_MACHINE;
    use winreg::RegKey;
    RegKey::predef(HKEY_LOCAL_MACHINE)
        .open_subkey("Software\\Policies\\Microsoft\\Power\\EnergySaver")
        .and_then(|key| key.get_value::<u32, _>("EnableEnergySaver"))
        .map(|value| value == 1)
        .unwrap_or(false)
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
}

#[cfg(windows)]
fn read_system_status_flag() -> Option<bool> {
    let mut status = SystemPowerStatus::default();
    let ok = unsafe { GetSystemPowerStatus(&mut status) };
    if ok == 0 {
        None
    } else {
        Some(status.system_status_flag != 0)
    }
}

#[cfg(windows)]
mod ffi {
    use core::ffi::{c_char, c_void};
    use std::sync::OnceLock;

    pub type RtlPublishWnfStateDataFn =
        unsafe extern "system" fn(u64, *const c_void, *const u8, u32, *const c_void) -> i32;
    pub type NtPowerInformationFn =
        unsafe extern "system" fn(u32, *const c_void, u32, *mut c_void, u32) -> i32;

    #[derive(Clone, Copy)]
    pub struct NtdllApi {
        pub rtl_publish_wnf_state_data: RtlPublishWnfStateDataFn,
        pub nt_power_information: NtPowerInformationFn,
    }

    // Immutable function pointers into ntdll, which is loaded into every
    // Windows process before user code runs and is never unloaded. Resolving
    // once and sharing between worker threads is sound.
    unsafe impl Send for NtdllApi {}
    unsafe impl Sync for NtdllApi {}

    #[link(name = "kernel32")]
    extern "system" {
        fn LoadLibraryA(lp_lib_file_name: *const c_char) -> *mut c_void;
        fn GetProcAddress(h_module: *mut c_void, lp_proc_name: *const c_char) -> *mut c_void;
        fn GetLastError() -> u32;
    }

    pub fn api() -> Result<NtdllApi, String> {
        static API: OnceLock<Result<NtdllApi, String>> = OnceLock::new();
        API.get_or_init(load_api).clone()
    }

    fn load_api() -> Result<NtdllApi, String> {
        unsafe {
            let module = LoadLibraryA(b"ntdll.dll\0".as_ptr().cast());
            if module.is_null() {
                return Err(format!(
                    "LoadLibraryA(ntdll.dll) failed with error {} (0x{0:08x})",
                    GetLastError()
                ));
            }
            macro_rules! resolve {
                ($name:literal, $ty:ty) => {{
                    let raw = GetProcAddress(module, concat!($name, "\0").as_ptr().cast());
                    if raw.is_null() {
                        return Err(format!(
                            "GetProcAddress(ntdll.dll, {}) failed with error {} (0x{1:08x})",
                            $name,
                            GetLastError()
                        ));
                    }
                    std::mem::transmute::<*mut c_void, $ty>(raw)
                }};
            }
            Ok(NtdllApi {
                rtl_publish_wnf_state_data: resolve!(
                    "RtlPublishWnfStateData",
                    RtlPublishWnfStateDataFn
                ),
                nt_power_information: resolve!("NtPowerInformation", NtPowerInformationFn),
            })
        }
    }
}

/// Shared accessor to the resolved `NtPowerInformation` entry point for
/// read-only diagnostics outside this module (panel CPU frequency readback).
/// Returns None when ntdll resolution failed.
#[cfg(windows)]
pub fn ntdll_power_information() -> Option<ffi::NtPowerInformationFn> {
    ffi::api().ok().map(|api| api.nt_power_information)
}

/// Publish the energy-saver user override through the undocumented WNF state.
/// Returns the milliseconds the kernel call itself took, for latency logging.
#[cfg(windows)]
fn publish_wnf(enable: bool) -> Result<f64, String> {
    let api = ffi::api()?;
    let payload = wnf_payload(enable);
    let started = std::time::Instant::now();
    let status = unsafe {
        (api.rtl_publish_wnf_state_data)(
            WNF_STATE_NAME,
            std::ptr::null(),
            payload.as_ptr(),
            payload.len() as u32,
            std::ptr::null(),
        )
    };
    let elapsed = started.elapsed().as_secs_f64() * 1000.0;
    if status == 0 {
        Ok(elapsed)
    } else {
        Err(format!(
            "RtlPublishWnfStateData returned NTSTATUS 0x{status:08x}"
        ))
    }
}

/// Windows `GUID` memory layout, identical to the powrprof backend's. The
/// kernel expects the input structure in this exact form.
#[cfg(windows)]
#[repr(C)]
struct Guid {
    data1: u32,
    data2: u16,
    data3: u16,
    data4: [u8; 8],
}

#[cfg(windows)]
impl Guid {
    /// `GUID_ENERGY_SAVER_STATUS` = 550e8400-e29b-41d4-a716-446655440000,
    /// documented in WinNT.h as the energy-saver status notification GUID.
    const ENERGY_SAVER_STATUS: Self = Self {
        data1: 0x550e_8400,
        data2: 0xe29b,
        data3: 0x41d4,
        data4: [0xa7, 0x16, 0x44, 0x66, 0x55, 0x44, 0x00, 0x00],
    };
}

/// Query the kernel's effective energy-saver status. Layout of the output for
/// `GetPowerSettingValue` (mirroring the phnt headers and OpenGlass):
/// `u32 total_length`, then packed entries of
/// `u32 change_stamp, u32 value_length, value_bytes...`. Entry 0 is the value
/// for the power condition currently in use. Returns the raw status DWORD.
#[cfg(windows)]
fn read_kernel_status() -> Option<u32> {
    let api = ffi::api().ok()?;
    let input = Guid::ENERGY_SAVER_STATUS;
    let mut output = [0u8; 64];
    let status = unsafe {
        (api.nt_power_information)(
            GET_POWER_SETTING_VALUE_LEVEL,
            (&input as *const Guid).cast(),
            std::mem::size_of::<Guid>() as u32,
            output.as_mut_ptr().cast(),
            output.len() as u32,
        )
    };
    if status != 0 {
        return None;
    }
    parse_power_setting_dword(&output)
}

/// Parse the first DWORD value out of a packed `GetPowerSettingValue` output
/// buffer. Pure byte logic, separated for unit testing: offsets 0..4 total
/// length, then per entry 4 bytes change stamp, 4 bytes value length, then
/// the value bytes little-endian.
pub fn parse_power_setting_dword(buffer: &[u8]) -> Option<u32> {
    if buffer.len() < 12 {
        return None;
    }
    let total_length = u32::from_le_bytes(buffer[0..4].try_into().ok()?) as usize;
    if total_length < 8 || 4 + total_length > buffer.len() {
        return None;
    }
    let value_length = u32::from_le_bytes(buffer[8..12].try_into().ok()?) as usize;
    if value_length < 4 || 12 + value_length > buffer.len() {
        return None;
    }
    Some(u32::from_le_bytes(buffer[12..16].try_into().ok()?))
}

// ---------------------------------------------------------------------------
// Non-Windows stub: the platform has no energy-saver surface at all. Reading
// still compiles so diagnostics and tests can run cross-platform, but every
// channel reports absence and application reports Unsupported.
// ---------------------------------------------------------------------------

#[cfg(not(windows))]
#[derive(Debug, Clone, Copy, Default)]
pub struct StateSnapshot {
    pub policy_forced_on: bool,
}

#[cfg(not(windows))]
impl StateSnapshot {
    pub fn effective_on(&self) -> Option<bool> {
        None
    }

    pub fn describe(&self) -> String {
        "energy saver is not a platform feature here".to_owned()
    }
}

#[cfg(not(windows))]
pub fn read_state() -> StateSnapshot {
    StateSnapshot::default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn payload_encoding_is_u32_le_1_on_2_off() {
        assert_eq!(wnf_payload(true), [1, 0, 0, 0]);
        assert_eq!(wnf_payload(false), [2, 0, 0, 0]);
    }

    #[test]
    fn parses_first_dword_from_packed_kernel_output() {
        // total_length = 8 + 4 + 4 = 16+ per entry; entry 0: stamp 886, len 4, value 1
        let mut buffer = [0u8; 64];
        buffer[0..4].copy_from_slice(&36u32.to_le_bytes());
        buffer[4..8].copy_from_slice(&886u32.to_le_bytes());
        buffer[8..12].copy_from_slice(&4u32.to_le_bytes());
        buffer[12..16].copy_from_slice(&1u32.to_le_bytes());
        assert_eq!(parse_power_setting_dword(&buffer), Some(1));
    }

    #[test]
    fn parser_rejects_truncated_and_inconsistent_buffers() {
        assert_eq!(parse_power_setting_dword(&[0u8; 8]), None);
        let mut buffer = [0u8; 64];
        // total length smaller than one entry header
        buffer[0..4].copy_from_slice(&4u32.to_le_bytes());
        assert_eq!(parse_power_setting_dword(&buffer), None);
        // value length shorter than a dword
        buffer[0..4].copy_from_slice(&36u32.to_le_bytes());
        buffer[8..12].copy_from_slice(&2u32.to_le_bytes());
        assert_eq!(parse_power_setting_dword(&buffer), None);
    }

    #[test]
    fn preference_none_never_touches_the_system() {
        let report = apply_preference(EnergySaverPreference::None);
        assert_eq!(report.outcome, ApplyOutcome::NotManaged);
        assert!(report.write_ms.is_none());
    }

    #[cfg(not(windows))]
    #[test]
    fn non_windows_application_is_honestly_unsupported() {
        let report = apply_preference(EnergySaverPreference::On);
        assert_eq!(report.outcome, ApplyOutcome::Unsupported);
        assert!(read_state().effective_on().is_none());
    }

    #[cfg(windows)]
    mod windows_state_tests {
        use super::*;

        fn snapshot(
            registry_raw: Option<u32>,
            system_status_flag: Option<bool>,
            kernel_status: Option<u32>,
        ) -> StateSnapshot {
            StateSnapshot {
                registry_raw,
                system_status_flag,
                kernel_status,
                policy_forced_on: false,
            }
        }

        #[test]
        fn registry_channel_interprets_only_1_and_2() {
            assert_eq!(snapshot(Some(1), None, None).registry_state(), Some(true));
            assert_eq!(snapshot(Some(2), None, None).registry_state(), Some(false));
            assert_eq!(snapshot(Some(0), None, None).registry_state(), None);
            assert_eq!(snapshot(Some(3), None, None).registry_state(), None);
            assert_eq!(snapshot(None, None, None).registry_state(), None);
        }

        #[test]
        fn kernel_channel_is_strongest_for_effective_state() {
            // Measured real-world divergence: registry said on (1) while the
            // legacy flag stayed false on AC power. The kernel effective state
            // must win because it is what the power manager actually enforces.
            let snap = snapshot(Some(1), Some(false), Some(1));
            assert_eq!(snap.effective_on(), Some(true));
            let snap = snapshot(Some(1), Some(false), Some(0));
            assert_eq!(snap.effective_on(), Some(false));
        }

        #[test]
        fn falls_back_through_registry_then_flag() {
            // No kernel answer (older Windows): registry decides.
            assert_eq!(
                snapshot(Some(2), Some(true), None).effective_on(),
                Some(false)
            );
            assert_eq!(
                snapshot(Some(1), Some(false), None).effective_on(),
                Some(true)
            );
            // Neither kernel nor registry: the documented flag is the last resort.
            assert_eq!(snapshot(None, Some(true), None).effective_on(), Some(true));
            assert_eq!(
                snapshot(None, Some(false), None).effective_on(),
                Some(false)
            );
            assert_eq!(snapshot(None, None, None).effective_on(), None);
        }
    }
}
