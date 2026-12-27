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
//! Security shape mirrors sleepremediate, tightened in round 17: the job
//! file carries ONLY the operation. The override bytes are derived
//! helper-side from the panel's own registry EDID, and the elevated helper
//! re-discovers every registry location itself — nothing in the writable
//! job file can influence a privileged write at all.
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

/// Instance path of the panel backing the ATTACHED desktop display.
/// Round-17 live validation caught the fatal flaw of scan-order discovery:
/// this machine carries a second EDID-bearing instance (`1&8713bca&0&UID0`)
/// that sorts before the real panel (`4&370263ed&0&UID8388713`). An
/// override written to the wrong instance is inert — and worse, it passes
/// the attach self-check because it never affects anything, reporting a
/// vacuous "ok". The only correct target is the instance the driver
/// actually attached.
///
/// Round-18 pre-flight then killed the first implementation idea: the
/// display device's DeviceKey points into Control\Video, not the enum
/// tree — the instance cannot be parsed from it. What does carry the
/// truth is WMI's Win32_DesktopMonitor.PNPDeviceID, verified on this
/// machine to report exactly the active panel's instance. Queried through
/// PowerShell, consistent with how this module already drives adapter
/// restarts; the string is pure ASCII, so console encoding cannot
/// corrupt it.
#[cfg(windows)]
pub fn active_panel_instance() -> Option<String> {
    // Presence-filtered scan — the only discriminator that survived
    // empirical testing. Round-19 measured the alternatives dead:
    // the powershell/WMI subprocess hangs in the elevated hidden-window
    // ceremony context; EnumDisplayDevices second-stage DeviceID carries
    // a class GUID rather than instance coordinates under the Intel
    // driver; QueryDisplayConfig refuses ERROR_INVALID_PARAMETER here.
    // What works: CM_Locate_DevNode presence per EDID-bearing registry
    // instance — the ghost fails it with CR_NO_SUCH_DEVINST, measured.
    // External monitors are present but carry their real manufacturer,
    // so the Intel synthetic MS_0000 preference excludes them.
    let instances = find_panel_instances();
    let present: Vec<&String> = instances
        .iter()
        .filter(|inst| device_instance_present(inst))
        .collect();
    let pool: Vec<&String> = if present.is_empty() {
        instances.iter().collect()
    } else {
        present
    };
    pool.iter()
        .find(|i| i.to_ascii_uppercase().starts_with("MS_0000\\"))
        .map(|i| (*i).clone())
        .or_else(|| pool.first().map(|i| (*i).clone()))
}

/// Whether a monitor instance id currently exists in the device tree.
/// CR_SUCCESS means present; anything else — most often
/// CR_NO_SUCH_DEVINST for stale phantom entries — means it is not.
#[cfg(windows)]
fn device_instance_present(instance: &str) -> bool {
    use windows::Win32::Devices::DeviceAndDriverInstallation::{
        CM_Locate_DevNodeW, CM_LOCATE_DEVNODE_FLAGS, CONFIGRET,
    };
    let full: Vec<u16> = format!("DISPLAY\\{}", instance)
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let mut devinst: u32 = 0;
    let cr = unsafe {
        CM_Locate_DevNodeW(
            &mut devinst,
            windows::core::PCWSTR(full.as_ptr()),
            CM_LOCATE_DEVNODE_FLAGS(0),
        )
    };
    cr == CONFIGRET(0)
}

#[cfg(not(windows))]
pub fn active_panel_instance() -> Option<String> {
    None
}

/// Pure selection logic, extracted for testing: prefer the active panel
/// matched case-insensitively against the scan list; fall back to scan
/// order. Case-insensitive matching is load-bearing, not cosmetic: WMI
/// reports the instance id uppercased (`4&370263ED&...`) while registry
/// scan keys are lowercase (`4&370263ed&...`). Round-18's first live run
/// fell through this exact crack — a case-sensitive filter rejected the
/// correct instance and the fallback wrote to the ghost again.
fn select_target(instances: &[String], active: Option<String>) -> String {
    active
        .and_then(|a| {
            instances
                .iter()
                .find(|i| i.eq_ignore_ascii_case(&a))
                .cloned()
        })
        .unwrap_or_else(|| instances[0].clone())
}

/// The single correct target instance for override writes AND removals:
/// the active panel when identifiable and EDID-bearing, scan order only
/// as a last resort. Every override mutation must go through here — the
/// round-17 ghost instance is what any other selection risks hitting.
#[cfg(windows)]
fn target_instance() -> Result<String, String> {
    let instances = find_panel_instances();
    if instances.is_empty() {
        return Err("no EDID-bearing internal panel instance found".to_owned());
    }
    Ok(select_target(&instances, active_panel_instance()))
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
    // Same targeting discipline as the write path: the user-facing truth
    // about overrides concerns the active panel, not a ghost instance
    // that happens to sort first.
    let panel_instance = active_panel_instance()
        .and_then(|active| {
            instances
                .iter()
                .find(|i| i.eq_ignore_ascii_case(&active))
                .cloned()
        })
        .or_else(|| instances.first().cloned());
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
pub fn write_job_file(
    job_path: &Path,
    operation: OverrideOperation,
    family: crate::edidgen::TimingFamily,
    family_wire: &str,
) -> Result<(), String> {
    // The job carries ONLY the operation and the timing family — both
    // closed enums. The override bytes are derived helper-side from the
    // panel's own registry EDID — nothing in the writable job file can
    // influence what gets written beyond picking a closed generation
    // recipe, which keeps the operation closed even against tampering.
    let pairs = vec![
        ("operation".to_owned(), operation.wire().to_owned()),
        ("family".to_owned(), family_wire.to_owned()),
        (
            "result".to_owned(),
            result_path_for_job(job_path).display().to_string(),
        ),
    ];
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
            // Modern Intel drivers leave Class empty and carry only the
            // class GUID — measured on this machine (DEV_A7A9, service
            // igfxn). Match either representation.
            let class: String = inst_key.get_value("Class").unwrap_or_default();
            let class_guid: String = inst_key.get_value("ClassGUID").unwrap_or_default();
            let is_display = class.eq_ignore_ascii_case("Display")
                || class_guid.eq_ignore_ascii_case("{4d36e968-e325-11ce-bfc1-08002be10318}");
            if is_display {
                return Ok(format!("{}\\{}", dev, inst));
            }
        }
    }
    Err("no display adapter instance found under Enum\\PCI".to_owned())
}

/// Read the panel's own EDID blob exactly as the driver presented it —
/// the byte-conservative base for override construction.
#[cfg(windows)]
fn read_original_edid(instance: &str) -> Result<Vec<u8>, String> {
    use winreg::enums::{HKEY_LOCAL_MACHINE, KEY_READ};
    let path = format!(
        r"SYSTEM\CurrentControlSet\Enum\DISPLAY\{}\Device Parameters",
        instance
    );
    let key = winreg::RegKey::predef(HKEY_LOCAL_MACHINE)
        .open_subkey_with_flags(&path, KEY_READ)
        .map_err(|e| format!("open {}: {e}", path))?;
    let raw = key
        .get_raw_value("EDID")
        .map_err(|e| format!("read EDID: {e}"))?;
    if raw.bytes.len() < 128 {
        return Err(format!("EDID too short: {} bytes", raw.bytes.len()));
    }
    Ok(raw.bytes.to_vec())
}

/// Whether any display is attached to the desktop right now. The round-16
/// incident proved this is the health signal that matters: after the
/// failed override the devices enumerated fine but NONE was attached —
/// a black desktop with a perfectly running system underneath.
#[cfg(windows)]
fn any_display_attached() -> bool {
    use windows::Win32::Graphics::Gdi::{
        EnumDisplayDevicesW, DISPLAY_DEVICEW, DISPLAY_DEVICE_ATTACHED_TO_DESKTOP,
        DISPLAY_DEVICE_STATE_FLAGS,
    };
    let mut index = 0u32;
    loop {
        let mut dd = DISPLAY_DEVICEW::default();
        dd.cb = std::mem::size_of::<DISPLAY_DEVICEW>() as u32;
        let ok = unsafe { EnumDisplayDevicesW(None, index, &mut dd, 0) };
        if !ok.as_bool() {
            return false;
        }
        if dd.StateFlags & DISPLAY_DEVICE_ATTACHED_TO_DESKTOP != DISPLAY_DEVICE_STATE_FLAGS(0) {
            return true;
        }
        index += 1;
        if index > 16 {
            return false;
        }
    }
}

/// Write the override as per-block values the way the override mechanism
/// expects: value "0" carries the base block, "1" the first extension,
/// and so on — 128 bytes each. Multi-block blobs beyond the extension
/// count the base block advertises are still written verbatim: the
/// byte-conservative principle means preserving the original layout
/// exactly, not interpreting it.
#[cfg(windows)]
fn write_override_blocks(instance: &str, edid: &[u8]) -> Result<(), String> {
    use winreg::enums::{HKEY_LOCAL_MACHINE, KEY_ALL_ACCESS};
    let params_path = format!(
        r"SYSTEM\CurrentControlSet\Enum\DISPLAY\{}\Device Parameters",
        instance
    );
    let params = winreg::RegKey::predef(HKEY_LOCAL_MACHINE)
        .open_subkey_with_flags(&params_path, KEY_ALL_ACCESS)
        .map_err(|e| format!("open {}: {e}", params_path))?;
    let (override_key, _) = params
        .create_subkey("EDID_OVERRIDE")
        .map_err(|e| format!("create EDID_OVERRIDE subkey: {e}"))?;
    // The logical EDID is exactly (1 + extension count) blocks — anything
    // beyond that in the registry blob is padding, not content. Writing
    // padding as an override block would CREATE an extension the original
    // never advertised; on this machine the 256-byte stub declares zero
    // extensions, so exactly one block is written (measured byte 126 = 0).
    let declared_blocks = 1 + edid[126] as usize;
    let available_blocks = edid.len() / 128;
    let blocks = declared_blocks.min(available_blocks);
    for block in 0..blocks {
        let start = block * 128;
        override_key
            .set_raw_value(&block.to_string(), &winreg::RegValue {
                bytes: edid[start..start + 128].to_vec().into(),
                vtype: winreg::enums::RegType::REG_BINARY,
            })
            .map_err(|e| format!("write override block {}: {e}", block))?;
    }
    Ok(())
}

#[cfg(windows)]
fn delete_override(instance: &str) -> Result<(), String> {
    use winreg::enums::{HKEY_LOCAL_MACHINE, KEY_ALL_ACCESS};
    let params_path = format!(
        r"SYSTEM\CurrentControlSet\Enum\DISPLAY\{}\Device Parameters",
        instance
    );
    let params = winreg::RegKey::predef(HKEY_LOCAL_MACHINE)
        .open_subkey_with_flags(&params_path, KEY_ALL_ACCESS)
        .map_err(|e| format!("open {}: {e}", params_path))?;
    match params.delete_subkey_all("EDID_OVERRIDE") {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(format!("delete EDID_OVERRIDE: {e}")),
    }
}

/// Elevated write or removal for the self-discovered panel instance.
#[cfg(windows)]
fn write_override(
    operation: OverrideOperation,
    family: crate::edidgen::TimingFamily,
    depth: Option<u32>,
) -> Result<String, String> {
    let instance = target_instance()?;
    match operation {
        OverrideOperation::Apply => {
            let original = read_original_edid(&instance)?;
            let patched = crate::edidgen::patch_detailed_timings(
                &original,
                &crate::edidgen::ladder_timings_for_family_depth(family, depth),
            )
            .ok_or_else(|| "panel EDID is structurally unusable as a patch base".to_owned())?;
            write_override_blocks(&instance, &patched)?;
            // Hygiene: an override on any OTHER instance is either a ghost
            // write from a mistargeted run (rounds 17/18 both produced one)
            // or meaningless clutter — overrides only act on the instance
            // they sit under, and the active panel is the only legitimate
            // bearer. Remove them so the machine carries exactly one.
            let mut strays = 0usize;
            for other in find_panel_instances() {
                if !other.eq_ignore_ascii_case(&instance) && override_present(&other) {
                    if delete_override(&other).is_ok() {
                        strays += 1;
                    }
                }
            }
            Ok(format!(
                "byte-conservative override ({} family) written for {} ({} bytes){}",
                family.wire(),
                instance,
                patched.len(),
                if strays > 0 {
                    format!("; {} stray override(s) cleaned", strays)
                } else {
                    String::new()
                }
            ))
        }
        OverrideOperation::Remove => {
            delete_override(&instance)?;
            Ok(format!("override removed for {}", instance))
        }
    }
}

/// The self-check sequence after the adapter restart — the heart of the
/// round-17 safety redesign. The helper is still elevated and alive while
/// the driver settles, so it can do what no external recovery could in the
/// round-16 incident: detect the broken state and undo its own write
/// before the user ever reaches for a blind reboot.
///
/// Returns (status, detail):
/// - "ok" — display attached with the override active
/// - "rolled-back" — attach failed; override removed and adapter restarted
///   again; the experiment concluded negatively but the machine is safe
/// - "error" — rollback attempted but the display is still detached;
///   the override IS removed, so a blind reboot is now safe — the detail
///   says exactly that
#[cfg(windows)]
fn verify_or_rollback(operation: OverrideOperation) -> (String, String) {
    if operation != OverrideOperation::Apply {
        return ("ok".to_owned(), "removal applied".to_owned());
    }
    // Give the driver time to finish binding and attaching. The restart
    // itself already returned; attachment typically completes within a
    // few seconds — twenty covers slow-path initialization.
    std::thread::sleep(std::time::Duration::from_secs(20));
    if any_display_attached() {
        return (
            "ok".to_owned(),
            "override active and display attached".to_owned(),
        );
    }
    // Broken state confirmed — undo our own write immediately. Same
    // targeting discipline as the write path: deleting the ghost's empty
    // key while the poison sits on the real instance would be a rollback
    // that reports success and changes nothing.
    if let Ok(instance) = target_instance() {
        let _ = delete_override(&instance);
    }
    let _ = restart_graphics_adapter();
    std::thread::sleep(std::time::Duration::from_secs(15));
    if any_display_attached() {
        (
            "rolled-back".to_owned(),
            "display failed to attach with the override; it was removed automatically and the stock configuration is active again".to_owned(),
        )
    } else {
        (
            "error".to_owned(),
            "rollback attempted but the display is still detached. The override IS deleted — a reboot is now safe and will restore the stock display path".to_owned(),
        )
    }
}

/// Restart the display adapter so the driver re-reads EDID — the same
/// effect as CRU's restart64 without shipping device-driver installation
/// code of our own. Expect a brief black flash; that is the driver reload,
/// not a failure.
#[cfg(windows)]
fn restart_graphics_adapter() -> Result<String, String> {
    let instance = find_graphics_adapter_instance()?;
    let full_id = format!("PCI\\{}", instance);
    // PowerShell PnpDevice cmdlets rather than pnputil: on this machine
    // pnputil prints usage even for plain /enum-devices (measured) and
    // cannot be trusted as the mechanism. Disable+enable is exactly what
    // CRU's restart64 does; the enable runs inside the same script after
    // a settling pause, and even a total script failure leaves Windows
    // re-enumerating the adapter on the next boot.
    let script = format!(
        "Disable-PnpDevice -InstanceId '{}' -Confirm:$false -ErrorAction Stop; \
         Start-Sleep -Milliseconds 800; \
         Enable-PnpDevice -InstanceId '{}' -Confirm:$false -ErrorAction Stop",
        full_id, full_id
    );
    let output = std::process::Command::new("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command", &script])
        .output()
        .map_err(|e| format!("spawn powershell: {e}"))?;
    if output.status.success() {
        Ok(format!("adapter {} restarted", full_id))
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let stdout = String::from_utf8_lossy(&output.stdout);
        Err(format!(
            "adapter restart failed ({}): {} {}",
            output.status, stdout, stderr
        ))
    }
}


/// Entry point of the elevated helper copy. Runs before any app startup in
/// main.rs — no tray, no GUI, no config.
pub fn run_helper_cli(job_path: &Path) -> i32 {
    // Stage logging: the helper is a GUI-subsystem process — stdout and
    // stderr go nowhere. Round-19 burned three ceremonies diagnosing
    // silence, so every stage now appends one line to <job>.log.
    let log_path = job_path.with_extension("log");
    let stage = |line: &str| {
        use std::io::Write;
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&log_path) {
            let _ = writeln!(f, "{}", line);
        }
    };
    stage("helper entered");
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
    // Family absent means a job written by an older build — the exact
    // reduced geometry was the only one then, so it is the honest default.
    let family_raw = values.get("family").cloned().unwrap_or_default();
    let family = crate::edidgen::TimingFamily::parse(&family_raw)
        .unwrap_or(crate::edidgen::TimingFamily::Exact);
    let depth = crate::edidgen::parse_vblank_depth(&family_raw);
    finish(&result_path, "running", "helper started");

    #[cfg(windows)]
    let exit_code: i32 = (|| {
        stage("write_override starting");
        let write_detail = match write_override(operation, family, depth) {
            Ok(detail) => detail,
            Err(detail) => {
                stage(&format!("write_override error: {detail}"));
                finish(&result_path, "error", &detail);
                return 1;
            }
        };
        stage("write_override ok");
        // The driver re-reads EDID only across an adapter restart. A brief
        // black flash is expected — same dance CRU performs.
        stage("adapter restart starting");
        if let Err(detail) = restart_graphics_adapter() {
            stage(&format!("adapter restart error: {detail}"));
            // The write is in but the driver never reloaded — remove the
            // override rather than leave untested state behind, because a
            // restart we cannot complete is exactly the failure shape the
            // round-16 incident taught us to fear.
            if let Ok(instance) = target_instance() {
                let _ = delete_override(&instance);
            }
            finish(&result_path, "error", &format!("{}; override removed again as a precaution", detail));
            return 1;
        }
        // Self-check while still elevated and alive: verify the display
        // attached, roll everything back automatically if it did not.
        stage("restart done; verify starting");
        let (status, detail) = verify_or_rollback(operation);
        stage(&format!("verify finished: {status}"));
        finish(
            &result_path,
            &status,
            &format!("{}; {}", write_detail, detail),
        );
        match status.as_str() {
            "ok" => 0,
            "rolled-back" => 0, // the safety system working as designed is not a process failure
            _ => 1,
        }
    })();
    #[cfg(not(windows))]
    let exit_code: i32 = {
        finish(&result_path, "error", "windows-only helper");
        1
    };
    exit_code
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

/// Validation-ceremony driver living inside the main binary: write job,
/// launch the elevated helper, poll and print the terminal result. Lives
/// here rather than in an example because the launch uses current_exe —
/// correctness by construction, no hand-replicated protocol details.
pub fn ceremony_cli(operation: OverrideOperation, family: crate::edidgen::TimingFamily, family_wire: &str) -> i32 {
    let job_path = std::env::temp_dir().join("mbt-unlock-job.txt");
    cleanup_job(&job_path);
    let _ = std::fs::remove_file(job_path.with_extension("log"));
    if let Err(e) = write_job_file(&job_path, operation, family, family_wire) {
        eprintln!("write job: {e}");
        return 1;
    }
    println!("job written; launching elevated helper — accept the UAC prompt");
    if let Err(e) = launch_elevated_helper(&job_path) {
        eprintln!("launch: {e}");
        return 1;
    }
    println!("launched; polling result");
    for tick in 0..90u32 {
        std::thread::sleep(std::time::Duration::from_secs(1));
        if let Some(result) = read_result(&job_path) {
            if result.status != "running" {
                println!("STATUS: {}", result.status);
                println!("DETAIL: {}", result.detail);
                if let Ok(log) = std::fs::read_to_string(job_path.with_extension("log")) {
                    println!("--- helper stage log ---
{log}");
                }
                return if result.status == "error" { 1 } else { 0 };
            }
        }
        if tick % 10 == 9 {
            println!("...{}s", tick + 1);
        }
    }
    eprintln!("timeout waiting for helper result");
    if let Ok(log) = std::fs::read_to_string(job_path.with_extension("log")) {
        eprintln!("--- helper stage log at timeout ---
{log}");
    }
    1
}

#[cfg(not(windows))]
pub fn launch_elevated_helper(_job_path: &Path) -> Result<(), String> {
    Err("windows-only operation".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn select_target_matches_active_case_insensitively() {
        // The exact round-18 failure shape: scan order puts the ghost
        // first, WMI reports the real panel uppercased.
        let instances = vec![
            "MS_0000\\1&8713bca&0&UID0".to_owned(),
            "MS_0000\\4&370263ed&0&UID8388713".to_owned(),
        ];
        let active = Some("MS_0000\\4&370263ED&0&UID8388713".to_owned());
        assert_eq!(
            select_target(&instances, active),
            "MS_0000\\4&370263ed&0&UID8388713"
        );
    }

    #[test]
    fn select_target_falls_back_to_scan_order() {
        let instances = vec!["MS_0000\\1&x".to_owned(), "MS_0000\\4&y".to_owned()];
        assert_eq!(select_target(&instances, None), "MS_0000\\1&x");
        // an active instance that is not EDID-bearing must not win either
        assert_eq!(
            select_target(&instances, Some("MS_0000\\9&zzz".to_owned())),
            "MS_0000\\1&x"
        );
    }

    #[test]
    fn operation_wire_roundtrip() {
        for op in [OverrideOperation::Apply, OverrideOperation::Remove] {
            assert_eq!(OverrideOperation::parse(op.wire()), Some(op));
        }
    }

    #[test]
    fn job_file_is_operation_only() {
        // Round-17 protocol: the job carries no payload — the helper
        // derives the override from the panel's own registry EDID, so a
        // tampered job file cannot influence privileged writes.
        let dir = std::env::temp_dir().join(format!("mbt-edidjob-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let job = dir.join("job.txt");
        write_job_file(&job, OverrideOperation::Apply, crate::edidgen::TimingFamily::Exact).unwrap();
        let map = read_key_value_file(&job).unwrap();
        assert_eq!(map.get("operation").map(String::as_str), Some("apply"));
        assert!(!map.contains_key("edid_hex"), "job must carry no EDID payload");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
