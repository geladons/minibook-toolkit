//! Static system specification sheet for the hardware settings page.
//!
//! Everything here is unprivileged, read-only and microsecond-class: machine
//! identity and BIOS facts come from the documented `HKLM\HARDWARE\
//! DESCRIPTION\System\BIOS` registry surface, CPU branding from the sibling
//! `CentralProcessor\0` key, Windows version from `NT\CurrentVersion`, the
//! graphics driver version/date from the display class subkey that
//! `EnumDisplayDevicesW` itself names in `DeviceKey` — the exact adapter the
//! user is looking at rather than a positional guess. RAM total reuses the
//! panel's `GlobalMemoryStatusEx` path; storage uses `GetLogicalDrives` +
//! `GetDiskFreeSpaceExW` filtered to fixed drives (no removable noise, no
//! WMI service dependency anywhere — the card renders instantly even when
//! the WMI service is broken, which is precisely when the user is reading
//! this page).
//!
//! Collection happens once per settings session and is cached by the caller:
//! every fact here is static for the lifetime of a boot except storage free
//! space, which the UI refreshes only when the page is re-entered.

/// One fixed storage volume. Bytes are kept raw so the UI chooses one
/// decimal format for everything.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VolumeInfo {
    pub letter: String,
    pub total_bytes: u64,
    pub free_bytes: u64,
}

/// Graphics adapter identity as the driver reports it, plus the driver
/// version/date strings from the exact registry class subkey of the active
/// display adapter. Empty strings mean the class key did not answer.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GpuInfo {
    pub description: String,
    pub driver_version: String,
    pub driver_date: String,
}

/// The static specification sheet. Strings are empty (never synthetic)
/// when a source does not answer — the UI omits empty rows rather than
/// rendering misleading placeholders.
#[derive(Debug, Clone, Default)]
pub struct SystemInfo {
    pub machine_manufacturer: String,
    pub machine_product: String,
    pub bios_vendor: String,
    pub bios_version: String,
    pub bios_date: String,
    pub cpu_brand: String,
    pub logical_processors: u32,
    pub ram_total_bytes: u64,
    pub gpu: GpuInfo,
    pub windows_product: String,
    pub windows_display_version: String,
    pub windows_build: String,
    pub volumes: Vec<VolumeInfo>,
    /// Active desktop mode (width, height, hz) of the internal panel at
    /// collection time — the display-overclock truth the user cares about.
    pub display_mode: Option<(u32, u32, u32)>,
}

#[cfg(windows)]
fn reg_string(key: &winreg::RegKey, value: &str) -> String {
    key.get_value::<String, _>(value).unwrap_or_default()
}

#[cfg(windows)]
fn read_machine_and_bios(info: &mut SystemInfo) {
    use winreg::enums::HKEY_LOCAL_MACHINE;
    use winreg::RegKey;
    let hklm = RegKey::predef(HKEY_LOCAL_MACHINE);
    if let Ok(key) = hklm.open_subkey_with_flags(
        r"HARDWARE\DESCRIPTION\System\BIOS",
        winreg::enums::KEY_READ,
    ) {
        info.machine_manufacturer = reg_string(&key, "SystemManufacturer");
        info.machine_product = reg_string(&key, "SystemProductName");
        info.bios_vendor = reg_string(&key, "BIOSVendor");
        info.bios_version = reg_string(&key, "BIOSVersion");
        info.bios_date = reg_string(&key, "BIOSReleaseDate");
    }
}

#[cfg(windows)]
fn read_cpu(info: &mut SystemInfo) {
    use winreg::enums::HKEY_LOCAL_MACHINE;
    use winreg::RegKey;
    let hklm = RegKey::predef(HKEY_LOCAL_MACHINE);
    if let Ok(key) = hklm.open_subkey_with_flags(
        r"HARDWARE\DESCRIPTION\System\CentralProcessor\0",
        winreg::enums::KEY_READ,
    ) {
        // The brand string carries leading/trailing whitespace by contract.
        info.cpu_brand = reg_string(&key, "ProcessorNameString")
            .trim()
            .to_owned();
    }
    info.logical_processors = std::thread::available_parallelism()
        .map(|n| n.get() as u32)
        .unwrap_or(0);
}

#[cfg(windows)]
fn read_windows_version(info: &mut SystemInfo) {
    use winreg::enums::HKEY_LOCAL_MACHINE;
    use winreg::RegKey;
    let hklm = RegKey::predef(HKEY_LOCAL_MACHINE);
    if let Ok(key) = hklm.open_subkey_with_flags(
        r"SOFTWARE\Microsoft\Windows NT\CurrentVersion",
        winreg::enums::KEY_READ,
    ) {
        info.windows_product = reg_string(&key, "ProductName");
        info.windows_display_version = reg_string(&key, "DisplayVersion");
        let build = reg_string(&key, "CurrentBuild");
        let ubr: u32 = key.get_value("UBR").unwrap_or(0);
        info.windows_build = if ubr > 0 && !build.is_empty() {
            format!("{build}.{ubr}")
        } else {
            build
        };
    }
}

/// Enumerate the ACTIVE display adapter and read its driver version/date
/// from the registry class subkey the device itself reports. `DeviceKey`
/// is documented to be the adapter's full registry path — using it means
/// multi-adapter machines never attribute a driver to the wrong GPU.
#[cfg(windows)]
fn read_gpu(info: &mut SystemInfo) {
    use windows::Win32::Graphics::Gdi::{
        EnumDisplayDevicesW, DISPLAY_DEVICEW, DISPLAY_DEVICE_ATTACHED_TO_DESKTOP,
        DISPLAY_DEVICE_STATE_FLAGS,
    };
    use winreg::enums::HKEY_LOCAL_MACHINE;
    use winreg::RegKey;

    let mut index = 0u32;
    loop {
        let mut device = DISPLAY_DEVICEW::default();
        device.cb = std::mem::size_of::<DISPLAY_DEVICEW>() as u32;
        let ok = unsafe { EnumDisplayDevicesW(None, index, &mut device, 0) };
        if !ok.as_bool() {
            break;
        }
        index += 1;
        if device.StateFlags & DISPLAY_DEVICE_ATTACHED_TO_DESKTOP == DISPLAY_DEVICE_STATE_FLAGS(0) {
            continue;
        }
        let wide_to_string = |wide: &[u16]| {
            let end = wide.iter().position(|c| *c == 0).unwrap_or(wide.len());
            String::from_utf16_lossy(&wide[..end])
        };
        info.gpu.description = wide_to_string(&device.DeviceString);
        let key_path = wide_to_string(&device.DeviceKey);
        // DeviceKey looks like `\Registry\Machine\System\CurrentControlSet
        // \Control\Class\{4d36e968-...}\0001` — strip the prefix to a plain
        // HKLM-relative subkey path.
        let stripped = key_path
            .replace('\\', "/")
            .trim_start_matches("/Registry/Machine/")
            .replace('/', "\\");
        if !stripped.is_empty() && !stripped.starts_with('\\') {
            let hklm = RegKey::predef(HKEY_LOCAL_MACHINE);
            if let Ok(key) = hklm.open_subkey_with_flags(&stripped, winreg::enums::KEY_READ) {
                info.gpu.driver_version = reg_string(&key, "DriverVersion");
                info.gpu.driver_date = reg_string(&key, "DriverDate");
            }
        }
        break;
    }
}

#[cfg(windows)]
#[repr(C)]
struct UlargeInteger {
    quad: u64,
}

#[cfg(windows)]
#[link(name = "kernel32")]
extern "system" {
    fn GetLogicalDrives() -> u32;
    fn GetDriveTypeW(root: *const u16) -> u32;
    fn GetDiskFreeSpaceExW(
        root: *const u16,
        free_available: *mut UlargeInteger,
        total: *mut UlargeInteger,
        total_free: *mut UlargeInteger,
    ) -> i32;
}

/// Fixed-drive storage survey. `GetDriveTypeW` DRIVE_FIXED = 3 — optical,
/// removable and ramdisk volumes are deliberately invisible here because
/// they carry no machine-spec meaning.
#[cfg(windows)]
fn read_volumes(info: &mut SystemInfo) {
    let mut mask = unsafe { GetLogicalDrives() };
    let mut bit = 0u32;
    while mask != 0 {
        if mask & 1 != 0 {
            let letter = (b'A' + bit as u8) as char;
            let root: Vec<u16> = format!("{letter}:\\\0").encode_utf16().collect();
            const DRIVE_FIXED: u32 = 3;
            if unsafe { GetDriveTypeW(root.as_ptr()) } == DRIVE_FIXED {
                let mut total = UlargeInteger { quad: 0 };
                let mut free = UlargeInteger { quad: 0 };
                let mut avail = UlargeInteger { quad: 0 };
                let ok = unsafe {
                    GetDiskFreeSpaceExW(root.as_ptr(), &mut avail, &mut total, &mut free)
                };
                if ok != 0 {
                    info.volumes.push(VolumeInfo {
                        letter: format!("{letter}:"),
                        total_bytes: total.quad,
                        free_bytes: free.quad,
                    });
                }
            }
        }
        mask >>= 1;
        bit += 1;
    }
}

/// Collect the complete sheet. Never fails as a whole: each sub-source
/// degrades to empty fields independently, and the UI omits empty rows.
#[cfg(windows)]
pub fn collect() -> SystemInfo {
    let mut info = SystemInfo::default();
    read_machine_and_bios(&mut info);
    read_cpu(&mut info);
    read_windows_version(&mut info);
    read_gpu(&mut info);
    read_volumes(&mut info);
    if let Some(memory) = crate::sysmon::read_memory_status() {
        info.ram_total_bytes = memory.total_bytes;
    }
    if let Ok(mode) = crate::displayctl::current_mode() {
        info.display_mode = Some((mode.width, mode.height, mode.hz));
    }
    info
}

#[cfg(not(windows))]
pub fn collect() -> SystemInfo {
    SystemInfo::default()
}

/// Format byte counts the way spec sheets do: whole GB for tens of GB,
/// one decimal below that — no binary/decimal unit confusion because the
/// values are honest 1024-based quantities labeled GB by convention.
pub fn format_gb(bytes: u64) -> String {
    let gib = bytes as f64 / 1024.0 / 1024.0 / 1024.0;
    if gib >= 10.0 {
        format!("{gib:.0}")
    } else {
        format!("{gib:.1}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn format_gb_rounds_like_spec_sheets() {
        assert_eq!(format_gb(16 * 1024 * 1024 * 1024), "16");
        assert_eq!(format_gb(512u64 * 1024 * 1024 * 1024), "512");
        assert_eq!(format_gb(1536u64 * 1024 * 1024), "1.5");
    }

    #[test]
    fn collect_never_panics() {
        // Even on machines missing individual sources the sheet must come
        // back with empty fields rather than propagate a failure.
        let _info = collect();
    }

    #[cfg(windows)]
    #[test]
    fn windows_machine_facts_present() {
        let info = collect();
        assert!(
            !info.machine_product.is_empty(),
            "BIOS registry key answered no product"
        );
        assert!(!info.cpu_brand.is_empty(), "CPU brand missing");
        assert!(info.logical_processors > 0);
        assert!(
            info.ram_total_bytes > 0,
            "RAM total must be nonzero on Windows"
        );
        assert!(!info.windows_build.is_empty(), "Windows build missing");
    }

    #[cfg(windows)]
    #[test]
    fn volumes_are_fixed_and_sized() {
        let info = collect();
        assert!(
            !info.volumes.is_empty(),
            "at least the system volume must appear"
        );
        for volume in &info.volumes {
            assert!(volume.total_bytes > 0);
            assert!(volume.free_bytes <= volume.total_bytes);
        }
    }
}
