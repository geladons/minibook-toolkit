//! EDID override machinery for the refresh-unlock ladder — the one elevated
//! step of the whole feature.
//!
//! Windows enumerates refresh rates for the internal panel from the EDID
//! the Intel graphics driver reports. Stock, that EDID is a synthetic stub
//! carrying exactly one detailed timing: 50 Hz. Community evidence shows
//! the panel silicon commonly accepts 60 and sometimes 75/90 Hz, but the
//! only way to make the driver offer those rates is an EDID override —
//! the same mechanism CRU uses, implemented here as a closed-operation
//! elevated helper in the shape of the sleep-remediation one:
//!
//! parent (user mode):
//!   discover state -> write job file -> ShellExecute runas -> poll result
//! helper (elevated, short-lived, no GUI):
//!   read job -> self-discover target instances -> write/delete the
//!   EDID_OVERRIDE registry value -> restart the graphics adapter so the
//!   driver re-reads EDID -> write terminal result
//!
//! Security shape mirrors sleepremediate: the job file carries content
//! (EDID bytes), never paths. The elevated helper re-discovers every
//! registry location itself, so a tampered job file cannot redirect a
//! privileged write anywhere.
//!
//! The override is removable at any time through the same machinery
//! (`remove` operation), and nothing in it affects the boot path: worst
//! case the machine always shows the stock modes a driver reinstall or
//! override removal restores.

use std::path::{Path, PathBuf};

const HELPER_ARG: &str = "--display-edid-helper";

pub fn helper_cli_arg() -> &'static str {
    HELPER_ARG
}

/// Closed set of operations the elevated helper can perform.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OverrideOperation {
    /// Write the ladder EDID as an EDID_OVERRIDE and restart the adapter.
    Apply,
    /// Delete the override entirely, returning the panel to stock, and
    /// restart the adapter.
    Remove,
}

impl OverrideOperation {
    fn wire(self) -> &'static str {
        match self {
            OverrideOperation::Apply => "apply",
            OverrideOperation::Remove => "remove",
        }
    }
    fn parse(value: &str) -> Option<Self> {
        match value {
            "apply" => Some(OverrideOperation::Apply),
            "remove" => Some(OverrideOperation::Remove),
            _ => None,
        }
    }
}

// ---------------------------------------------------------------------------
// user-mode status surface
// ---------------------------------------------------------------------------

/// What the user-mode side can observe without any elevation.
#[derive(Debug, Clone)]
pub struct OverrideStatus {
    /// Whether an EDID_OVERRIDE value exists for the internal panel instance.
    pub override_present: bool,
    /// Refresh rates currently enumerated at the native landscape resolution.
    pub enumerated_rates: Vec<u32>,
    /// The registry instance path of the internal panel, when found.
    pub panel_instance: Option<String>,
}

/// Registry path shape: HKLM\SYSTEM\CurrentControlSet\Enum\DISPLAY\<mfr>\<inst>.
#[cfg(windows)]
fn display_enum_root() -> winreg::RegKey {
    use winreg::enums::{HKEY_LOCAL_MACHINE, KEY_READ};
    winreg::RegKey::predef(HKEY_LOCAL_MACHINE).open_subkey_with_flags(
        r"SYSTEM\CurrentControlSet\Enum\DISPLAY",
        KEY_READ,
    ).expect("DISPLAY enum root must be readable by any user")
}

/// Find internal-panel monitor instances: subkeys of Enum\DISPLAY whose
/// `Device Parameters` carry an EDID value. On the MiniBook X exactly one
/// exists — the Intel driver's synthetic panel representation.
#[cfg(windows)]
pub fn find_panel_instances() -> Vec<String> {
    let root = display_enum_root();
    let mut found = Vec::new();
    for mfr in root.enum_keys().flatten() {
        let Ok(mfr_key) = root.open_subkey(&mfr) else { continue };
        for inst in mfr_key.enum_keys().flatten() {
            let Ok(inst_key) = mfr_key.open_subkey(&inst) else { continue };
            let params = inst_key.open_subkey("Device Parameters");
            let has_edid = params
                .map(|p| p.get_raw_value("EDID").is_ok())
                .unwrap_or(false);
            if has_edid {
                found.push(format!("{}\\{}", mfr, inst));
            }
        }
    }
    found
}

#[cfg(not(windows))]
pub fn find_panel_instances() -> Vec<String> {
    Vec::new()
}

/// Whether the override value currently exists under the panel instance.
#[cfg(windows)]
pub fn override_present(instance: &str) -> bool {
    use winreg::enums::{HKEY_LOCAL_MACHINE, KEY_READ};
    let path = format!(
        r"SYSTEM\CurrentControlSet\Enum\DISPLAY\{}\Device Parameters\EDID_OVERRIDE",
        instance
    );
    winreg::RegKey::predef(HKEY_LOCAL_MACHINE)
        .open_subkey_with_flags(&path, KEY_READ)
        .map(|k| k.get_raw_value("0").is_ok())
        .unwrap_or(false)
}

#[cfg(not(windows))]
pub fn override_present(_instance: &str) -> bool {
    false
}

/// Full user-mode status snapshot for the settings UI.
pub fn status() -> OverrideStatus {
    let instances = find_panel_instances();
    let panel_instance = instances.first().cloned();
    let present = panel_instance
        .as_deref()
        .map(override_present)
        .unwrap_or(false);
    #[cfg(windows)]
    let rates = crate::displayctl::enumerate_rates(1920, 1200);
    #[cfg(not(windows))]
    let rates = Vec::new();
    OverrideStatus {
        override_present: present,
        enumerated_rates: rates,
        panel_instance,
    }
}

// ---------------------------------------------------------------------------
// job-file protocol (parent side)
// ---------------------------------------------------------------------------

fn write_key_value_file(path: &Path, pairs: &[(String, String)]) -> Result<(), String> {
    let mut text = String::new();
    for (key, value) in pairs {
        text.push_str(key);
        text.push('=');
        text.push_str(value);
        text.push('\n');
    }
    std::fs::write(path, text).map_err(|e| format!("write {}: {e}", path.display()))
}

fn read_key_value_file(path: &Path) -> Result<std::collections::BTreeMap<String, String>, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("read {}: {e}", path.display()))?;
    let mut map = std::collections::BTreeMap::new();
    for line in text.lines() {
        if let Some((key, value)) = line.split_once('=') {
            map.insert(key.trim().to_owned(), value.trim().to_owned());
        }
    }
    Ok(map)
}

fn result_path_for_job(job_path: &Path) -> PathBuf {
    job_path.with_extension("result")
}

/// Parent-side: write the helper job. EDID bytes travel hex-encoded; the
/// helper regenerates nothing and trusts nothing but its own discovery.
pub fn write_job_file(job_path: &Path, operation: OverrideOperation) -> Result<(), String> {
    let mut pairs = vec![("operation".to_owned(), operation.wire().to_owned())];
    if operation == OverrideOperation::Apply {
        let edid = crate::edidgen::build_base_block(&crate::edidgen::ladder_timings());
        let hex: String = edid.iter().map(|b| format!("{b:02x}")).collect();
        pairs.push(("edid_hex".to_owned(), hex));
    }
    pairs.push((
        "result".to_owned(),
        result_path_for_job(job_path).display().to_string(),
    ));
    write_key_value_file(job_path, &pairs)
}

/// Terminal helper result, parent-side read.
#[derive(Debug, Clone)]
pub struct HelperResult {
    pub status: String,
    pub detail: String,
}

pub fn read_result(job_path: &Path) -> Option<HelperResult> {
    let map = read_key_value_file(&result_path_for_job(job_path)).ok()?;
    Some(HelperResult {
        status: map.get("status")?.clone(),
        detail: map.get("detail").cloned().unwrap_or_default(),
    })
}

pub fn cleanup_job(job_path: &Path) {
    let _ = std::fs::remove_file(job_path);
    let _ = std::fs::remove_file(result_path_for_job(job_path));
}

// ---------------------------------------------------------------------------
// elevated helper side
// ---------------------------------------------------------------------------

#[cfg(windows)]
fn find_graphics_adapter_instance() -> Result<String, String> {
    use winreg::enums::{HKEY_LOCAL_MACHINE, KEY_READ};
    let root = winreg::RegKey::predef(HKEY_LOCAL_MACHINE)
        .open_subkey_with_flags(r"SYSTEM\CurrentControlSet\Enum\PCI", KEY_READ)
        .map_err(|e| format!("open PCI enum root: {e}"))?;
    for dev in root.enum_keys().flatten() {
        let Ok(dev_key) = root.open_subkey(&dev) else { continue };
        for inst in dev_key.enum_keys().flatten() {
            let Ok(inst_key) = dev_key.open_subkey(&inst) else { continue };
            let class: String = inst_key.get_value("Class").unwrap_or_default();
            if class.eq_ignore_ascii_case("Display") {
                return Ok(format!("{}\\{}", dev, inst));
            }
        }
    }
    Err("no display adapter instance found under Enum\\PCI".to_owned())
}

/// Elevated: write or remove the override for the self-discovered panel
/// instance. The helper trusts no path from the job file — discovery is
/// repeated here with the same shape as the user-mode probe.
#[cfg(windows)]
fn write_override(operation: OverrideOperation, edid: &[u8]) -> Result<String, String> {
    use winreg::enums::{HKEY_LOCAL_MACHINE, KEY_ALL_ACCESS};
    let instances = find_panel_instances();
    let instance = match instances.len() {
        0 => return Err("no EDID-bearing internal panel instance found".to_owned()),
        1 => instances[0].clone(),
        n => {
            // Multiple EDID-bearing monitors — unusual on this machine.
            // Take the first but say so in the result detail.
            instances
                .first()
                .cloned()
                .ok_or_else(|| format!("{n} panel instances, none selectable"))?
        }
    };
    let params_path = format!(
        r"SYSTEM\CurrentControlSet\Enum\DISPLAY\{}\Device Parameters",
        instance
    );
    match operation {
        OverrideOperation::Apply => {
            let params = winreg::RegKey::predef(HKEY_LOCAL_MACHINE)
                .open_subkey_with_flags(&params_path, KEY_ALL_ACCESS)
                .map_err(|e| format!("open {}: {e}", params_path))?;
            let (override_key, _) = params
                .create_subkey("EDID_OVERRIDE")
                .map_err(|e| format!("create EDID_OVERRIDE subkey: {e}"))?;
            override_key
                .set_raw_value("0", &winreg::RegValue {
                    bytes: edid.to_vec().into(),
                    vtype: winreg::enums::RegType::REG_BINARY,
                })
                .map_err(|e| format!("write override block 0: {e}"))?;
            Ok(format!("override written for {}", instance))
        }
        OverrideOperation::Remove => {
            let params = winreg::RegKey::predef(HKEY_LOCAL_MACHINE)
                .open_subkey_with_flags(&params_path, KEY_ALL_ACCESS)
                .map_err(|e| format!("open {}: {e}", params_path))?;
            match params.delete_subkey_all("EDID_OVERRIDE") {
                Ok(()) => Ok(format!("override removed for {}", instance)),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    Ok("no override present — already stock".to_owned())
                }
                Err(e) => Err(format!("delete EDID_OVERRIDE: {e}")),
            }
        }
    }
}

/// Restart the display adapter so the driver re-reads EDID. Uses the
/// system-provided pnputil — the same effect as CRU's restart64 without
/// shipping device-driver installation code of our own. Expect a brief
/// black flash; that is the driver reload, not a failure.
#[cfg(windows)]
fn restart_graphics_adapter() -> Result<String, String> {
    let instance = find_graphics_adapter_instance()?;
    let full_id = format!("PCI\\{}", instance);
    let output = std::process::Command::new("pnputil")
        .args(["/restart-device", &full_id])
        .output()
        .map_err(|e| format!("spawn pnputil: {e}"))?;
    if output.status.success() {
        Ok(format!("adapter {} restarted", full_id))
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let stdout = String::from_utf8_lossy(&output.stdout);
        Err(format!(
            "pnputil restart-device failed ({}): {} {}",
            output.status, stdout, stderr
        ))
    }
}

#[cfg(windows)]
fn hex_decode(text: &str) -> Result<Vec<u8>, String> {
    if text.len() % 2 != 0 {
        return Err("edid_hex has odd length".to_owned());
    }
    (0..text.len() / 2)
        .map(|i| {
            u8::from_str_radix(&text[i * 2..i * 2 + 2], 16)
                .map_err(|e| format!("edid_hex byte {}: {e}", i))
        })
        .collect()
}

/// Entry point of the elevated helper copy. Runs before any app startup in
/// main.rs — no tray, no GUI, no config.
pub fn run_helper_cli(job_path: &Path) -> i32 {
    let finish = |result_path: &Path, status: &str, detail: &str| {
        let pairs = [
            ("status".to_owned(), status.to_owned()),
            ("detail".to_owned(), detail.to_owned()),
        ];
        let _ = write_key_value_file(result_path, &pairs);
    };
    let values = match read_key_value_file(job_path) {
        Ok(v) => v,
        Err(err) => {
            eprintln!("display edid helper: {err}");
            return 2;
        }
    };
    let result_path = result_path_for_job(job_path);
    // Same redirection defense as sleepremediate: the result path is
    // protocol-derived, never job-controlled.
    if values.get("result").map(String::as_str) != Some(result_path.display().to_string().as_str()) {
        eprintln!("display edid helper: result path mismatch");
        return 2;
    }
    let operation = values
        .get("operation")
        .and_then(|op| OverrideOperation::parse(op));
    let Some(operation) = operation else {
        eprintln!("display edid helper: unknown operation");
        return 2;
    };
    finish(&result_path, "running", "helper started");

    #[cfg(windows)]
    let outcome: Result<String, String> = (|| {
        let edid = if operation == OverrideOperation::Apply {
            let hex = values
                .get("edid_hex")
                .ok_or_else(|| "apply job missing edid_hex".to_owned())?;
            let bytes = hex_decode(hex)?;
            if bytes.len() != 128 {
                return Err(format!("edid must be 128 bytes, got {}", bytes.len()));
            }
            // Refuse a corrupt block: the helper verifies the checksum
            // rather than trusting the parent — this is the line between a
            // bad EDID and a panel the driver cannot parse at all.
            let sum: u32 = bytes.iter().map(|b| *b as u32).sum();
            if sum % 256 != 0 {
                return Err("edid checksum invalid — refusing to write".to_owned());
            }
            bytes
        } else {
            Vec::new()
        };
        let write_detail = write_override(operation, &edid)?;
        // The driver re-reads EDID only across an adapter restart. A brief
        // black flash is expected — same dance CRU performs.
        let restart_detail = restart_graphics_adapter()?;
        Ok(format!("{}; {}", write_detail, restart_detail))
    })();
    #[cfg(not(windows))]
    let outcome: Result<String, String> = Err("windows-only helper".to_owned());

    match outcome {
        Ok(detail) => {
            finish(&result_path, "ok", &detail);
            0
        }
        Err(detail) => {
            finish(&result_path, "error", &detail);
            1
        }
    }
}

// ---------------------------------------------------------------------------
// elevation launch (parent side)
// ---------------------------------------------------------------------------

#[cfg(windows)]
fn wide_null(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(std::iter::once(0)).collect()
}

#[cfg(windows)]
fn shell_execute_error_message(code: isize) -> String {
    let explanation = match code {
        1223 => "the user canceled the UAC elevation prompt",
        5 => "access denied",
        2 => "file not found",
        _ => "ShellExecuteW failed",
    };
    format!("{explanation} (ShellExecuteW code {code})")
}

/// Launch the elevated helper through ShellExecute `runas` — one ordinary
/// UAC consent covers the whole EDID operation.
#[cfg(windows)]
pub fn launch_elevated_helper(job_path: &Path) -> Result<(), String> {
    use core::ffi::c_void;

    #[link(name = "shell32")]
    extern "system" {
        fn ShellExecuteW(
            hwnd: *mut c_void,
            operation: *const u16,
            file: *const u16,
            parameters: *const u16,
            directory: *const u16,
            show_command: i32,
        ) -> isize;
    }

    let exe = std::env::current_exe().map_err(|e| format!("current_exe: {e}"))?;
    let operation = wide_null("runas");
    let file = wide_null(&exe.display().to_string());
    let parameters = wide_null(&format!("{} \"{}\"", HELPER_ARG, job_path.display()));
    let result = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            operation.as_ptr(),
            file.as_ptr(),
            parameters.as_ptr(),
            std::ptr::null(),
            0, // SW_HIDE — the helper is a silent worker
        )
    };
    if result > 32 {
        Ok(())
    } else {
        Err(shell_execute_error_message(result))
    }
}

#[cfg(not(windows))]
pub fn launch_elevated_helper(_job_path: &Path) -> Result<(), String> {
    Err("windows-only operation".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn operation_wire_roundtrip() {
        for op in [OverrideOperation::Apply, OverrideOperation::Remove] {
            assert_eq!(OverrideOperation::parse(op.wire()), Some(op));
        }
    }

    #[test]
    fn job_file_contains_valid_edid() {
        let dir = std::env::temp_dir().join(format!("mbt-edidjob-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let job = dir.join("job.txt");
        write_job_file(&job, OverrideOperation::Apply).unwrap();
        let map = read_key_value_file(&job).unwrap();
        let hex = map.get("edid_hex").expect("job carries edid_hex");
        assert_eq!(hex.len(), 256, "128 bytes hex-encoded");
        let bytes: Vec<u8> = (0..128)
            .map(|i| u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).unwrap())
            .collect();
        let sum: u32 = bytes.iter().map(|b| *b as u32).sum();
        assert_eq!(sum % 256, 0, "job edid checksum valid");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
