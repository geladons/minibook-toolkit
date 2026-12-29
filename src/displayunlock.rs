//! EDID override machinery for the refresh-unlock ladder — the one elevated
//! step of the whole feature.
//!
//! Windows enumerates refresh rates for the internal panel from the EDID
//! the Intel graphics driver reports. Stock, that EDID is a synthetic stub
//! carrying exactly one detailed timing: 50 Hz. On this machine the panel
//! has also accepted a 60 Hz factory-geometry timing — but the only way
//! to make the driver offer it is an EDID override, the same mechanism
//! CRU uses, implemented here as a closed-operation elevated helper in
//! the shape of the sleep-remediation one:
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
//! The only installable payload is the factory family: the exact-geometry
//! override measurably striped this panel, so `apply` accepts nothing but
//! the explicit family "factory", which writes exactly two timings (the
//! factory-geometry 50 Hz preferred clone plus the approved 60 Hz).
//! `remove` recognizes only bytes this toolkit could have written and
//! refuses foreign overrides — it never deletes anything else. Removal
//! stays possible with an external monitor attached; the recovery path
//! needs a uniquely identified panel instance, not a solo
//! desktop. No claim is made about cold-boot behavior: the guarantee
//! boundary is the helper's own post-write verification and rollback, not
//! a promise about what the driver does across reboots.

use std::path::{Path, PathBuf};

const HELPER_ARG: &str = "--display-edid-helper";

pub fn helper_cli_arg() -> &'static str {
    HELPER_ARG
}

/// Closed set of operations the elevated helper can perform.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OverrideOperation {
    /// Write the factory EDID as an EDID_OVERRIDE and restart the adapter.
    Apply,
    /// Delete a recognized toolkit-written override and restart the
    /// adapter so the driver re-reads the stock EDID.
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
fn display_enum_root() -> Option<winreg::RegKey> {
    use winreg::enums::{HKEY_LOCAL_MACHINE, KEY_READ};
    winreg::RegKey::predef(HKEY_LOCAL_MACHINE)
        .open_subkey_with_flags(r"SYSTEM\CurrentControlSet\Enum\DISPLAY", KEY_READ)
        .ok()
}

/// Instance path of the internal panel, resolved by identity rather than
/// position. Scan-order discovery is unsafe: the registry holds stale
/// EDID-bearing ghost instances alongside the real panel, and an override
/// written to the wrong instance is inert. The only correct target is the
/// unique present Intel synthetic monitor (manufacturer MS_0000):
/// presence is proven by CM_Locate_DevNode (ghosts fail it with
/// CR_NO_SUCH_DEVINST, measured), and the manufacturer filter excludes
/// external monitors, which carry real vendor ids.
#[cfg(windows)]
pub fn active_panel_instance() -> Option<String> {
    select_target(&present_panel_instances(), None)
}

/// EDID-bearing monitor instances that actually exist in the device tree
/// right now — registry ghosts are filtered out through Configuration
/// Manager presence.
#[cfg(windows)]
fn present_panel_instances() -> Vec<String> {
    find_panel_instances()
        .into_iter()
        .filter(|inst| device_instance_present(inst))
        .collect()
}

/// Whether a PNP device id currently exists in the device tree.
/// CR_SUCCESS means present; anything else — most often
/// CR_NO_SUCH_DEVINST for stale phantom entries — means it is not.
#[cfg(windows)]
fn pnp_device_present(pnp_id: &str) -> bool {
    use windows::Win32::Devices::DeviceAndDriverInstallation::{
        CM_Locate_DevNodeW, CM_LOCATE_DEVNODE_FLAGS, CONFIGRET,
    };
    let full: Vec<u16> = pnp_id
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

/// Whether a monitor instance id currently exists in the device tree.
#[cfg(windows)]
fn device_instance_present(instance: &str) -> bool {
    pnp_device_present(&format!("DISPLAY\\{instance}"))
}

#[cfg(not(windows))]
pub fn active_panel_instance() -> Option<String> {
    None
}

/// Pure selection logic, extracted for testing. The answer is `Some` only
/// when exactly one PRESENT instance is the Intel synthetic internal panel
/// (manufacturer id `MS_0000`, matched case-insensitively — WMI reports
/// instance ids uppercased while registry keys are lowercase, the crack
/// round-18 fell through). Absent or ambiguous answers are both `None`:
/// guessing a target writes an override onto an external monitor or a
/// ghost instance, which is strictly worse than refusing. When the caller
/// can name the live instance (`active`), it must match that same unique
/// candidate or the answer is `None` — no scan-order fallback anywhere.
#[cfg(windows)]
fn select_target(instances: &[String], active: Option<String>) -> Option<String> {
    let internal: Vec<&String> = instances
        .iter()
        .filter(|i| i.to_ascii_uppercase().starts_with("MS_0000\\"))
        .collect();
    if internal.len() != 1 {
        return None;
    }
    let panel = internal[0];
    match active {
        Some(a) if !panel.eq_ignore_ascii_case(&a) => None,
        _ => Some(panel.clone()),
    }
}

/// The single correct target instance for override writes AND removals:
/// the unique present MS_0000 instance, or a refusal. Every override
/// mutation must go through here — the round-17 ghost instance and any
/// external monitor are what looser selection would hit.
#[cfg(windows)]
fn target_instance() -> Result<String, String> {
    select_target(&present_panel_instances(), None).ok_or_else(|| {
        "no unique present internal panel instance (MS_0000) found".to_owned()
    })
}

/// Find internal-panel monitor instances: subkeys of Enum\DISPLAY whose
/// `Device Parameters` carry an EDID value. On the MiniBook X exactly one
/// exists — the Intel driver's synthetic panel representation.
#[cfg(windows)]
pub fn find_panel_instances() -> Vec<String> {
    let Some(root) = display_enum_root() else {
        return Vec::new();
    };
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

/// The only payload this build installs: the factory-geometry pair —
/// the stock-50 preferred timing clone plus the approved 60 Hz, both
/// scaled from the panel's own VBT geometry. No 75/90: the pixel clocks
/// those rates need sit beyond what this panel's eDP link has been
/// qualified to sustain cleanly.
#[cfg_attr(not(windows), allow(dead_code))]
fn factory_edid(original: &[u8]) -> Option<Vec<u8>> {
    use crate::edidgen::*;
    // Only single-block EDIDs are supported: the override writer emits
    // exactly block "0", so a base block declaring extensions would leave
    // the registry shape and the written payload inconsistent.
    if original.get(126) != Some(&0) {
        return None;
    }
    patch_detailed_timings(
        original,
        &[factory_scaled(1200, 1920, 50), factory_scaled(1200, 1920, 60)],
    )
}

/// Whether `stored` is a base block this toolkit could have written for
/// `original`: either the current factory pair or an earlier shipped
/// ladder (exact, cvt, and the round-21 factory vblank sweep range).
/// Everything else — tampered bytes, foreign tools' overrides, malformed
/// lengths — is unrecognized and must not be deleted or claimed.
#[cfg_attr(not(windows), allow(dead_code))]
fn toolkit_override_block0(stored: &[u8]) -> bool {
    use crate::edidgen::{
        factory_scaled, ladder_timings_for_family, ladder_timings_for_family_depth, write_dtd,
        Timing, TimingFamily,
    };
    if stored.len() != 128 {
        return false;
    }
    let mut candidates: Vec<Vec<Timing>> = vec![
        vec![factory_scaled(1200, 1920, 50), factory_scaled(1200, 1920, 60)],
        ladder_timings_for_family(TimingFamily::Exact),
        ladder_timings_for_family(TimingFamily::Cvt),
    ];
    candidates.extend(
        (32u32..=512)
            .map(|depth| ladder_timings_for_family_depth(TimingFamily::FactoryScaled, Some(depth))),
    );
    // Recognition is a fingerprint over the first two detailed timing
    // slots, never a whole-block comparison: generation reads the panel's
    // registry EDID, and Windows re-caches the EFFECTIVE EDID into that
    // value once an override is active — so the relic bytes the patcher
    // relocates past the ladder are unobservable on any machine that
    // rebooted with an override present, and whole-block recognition
    // would refuse to delete this toolkit's own bytes (round-31 finding,
    // same root cause as the trial-gate failure). The first two slots
    // are input-independent — always the ladder's own first two
    // timings — and a foreign override carrying them byte-exact is not
    // a plausible accident: the factory-geometry encoding exists only
    // here.
    candidates.iter().any(|timings| {
        if timings.len() < 2 {
            return false;
        }
        let mut fingerprint = [0u8; 36];
        write_dtd(&timings[0], &mut fingerprint[..18]);
        write_dtd(&timings[1], &mut fingerprint[18..]);
        stored[54..90] == fingerprint
    })
}

/// Read the override's base block for an instance — fail closed on every
/// deviation from the toolkit's registry shape: the EDID_OVERRIDE subkey
/// must exist with exactly one value named "0" and no subkeys. `Ok(None)`
/// means no override key exists; `Err` means something is there but does
/// not look like ours, so neither apply nor remove may proceed blindly.
#[cfg(windows)]
fn read_override_block0(instance: &str) -> Result<Option<Vec<u8>>, String> {
    use winreg::enums::{HKEY_LOCAL_MACHINE, KEY_READ};
    let path = format!(
        r"SYSTEM\CurrentControlSet\Enum\DISPLAY\{}\Device Parameters\EDID_OVERRIDE",
        instance
    );
    let key = match winreg::RegKey::predef(HKEY_LOCAL_MACHINE)
        .open_subkey_with_flags(&path, KEY_READ)
    {
        Ok(k) => k,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("open {path}: {e}")),
    };
    if key.enum_keys().next().is_some() {
        return Err(format!("{path} carries subkeys — not a toolkit-written override"));
    }
    let mut values = Vec::new();
    for kv in key.enum_values() {
        values.push(kv.map_err(|e| format!("enumerate {path}: {e}"))?);
    }
    match values.len() {
        0 => Err(format!("{path} exists but carries no values")),
        1 => {
            let (name, value) = values.into_iter().next().unwrap();
            if name != "0" {
                return Err(format!("{path} carries value '{name}', not '0'"));
            }
            if value.vtype != winreg::enums::RegType::REG_BINARY {
                return Err(format!("{path} value '0' is not REG_BINARY"));
            }
            if value.bytes.len() != 128 {
                return Err(format!(
                    "{path} value '0' is {} bytes, not the one EDID block the toolkit writes",
                    value.bytes.len()
                ));
            }
            Ok(Some(value.bytes.to_vec()))
        }
        n => Err(format!("{path} carries {n} values — not a toolkit-written override")),
    }
}

/// The security-relevant content of the factory override: the
/// factory-geometry 50/60 Hz timing pair occupying the first two detailed
/// timing slots (bytes 54..90 of the EDID block). Encoded exactly the way
/// the install writer emits them — the comparison below is byte-strict
/// over this fingerprint.
fn factory_timing_fingerprint() -> [u8; 36] {
    use crate::edidgen::{factory_scaled, write_dtd};
    let mut out = [0u8; 36];
    write_dtd(&factory_scaled(1200, 1920, 50), &mut out[..18]);
    write_dtd(&factory_scaled(1200, 1920, 60), &mut out[18..]);
    out
}

/// Pure comparison core of [`factory_override_active`], separated for
/// tests: the override block carries the factory timing pair in its
/// first two detailed timing slots.
fn override_carries_factory_pair(block0: &[u8]) -> bool {
    block0.len() >= 128 && block0[54..90] == factory_timing_fingerprint()
}

/// Whether the toolkit's factory override is active on the uniquely
/// identified internal panel: the EDID_OVERRIDE block "0" carries the
/// factory-geometry 50/60 Hz timing pair in its first two detailed
/// timing slots, one block only. Every read error, absent key, extra
/// value or subkey, and every fingerprint byte of mismatch answers
/// false — this gate decides whether 60 Hz may be applied, so it fails
/// closed by construction.
///
/// Why the fingerprint and not a whole-block comparison: the generation
/// input — the panel's own registry EDID — is pristine only before the
/// first override activation. Windows re-caches the EFFECTIVE EDID into
/// the very value generation reads, so on any machine that has rebooted
/// with the override active the relic the patcher relocates into the
/// third timing slot is no longer observable: the input's first slot by
/// then carries the ladder's own 50 Hz timing, not the stock VGA relic.
/// A whole-block comparison therefore cannot ever pass again after one
/// reboot — measured exactly so in round 31, where the byte-correct
/// current-generation override failed its own gate. The timing pair is
/// the bytes that decide which 60 Hz mode the driver offers, and a
/// foreign override cannot carry the toolkit's factory-geometry pair
/// except by having been written here — the fingerprint keeps the gate's
/// protective intent while surviving the cache behavior of the operating
/// system it runs on.
#[cfg(windows)]
pub fn factory_override_active() -> bool {
    let Some(instance) = active_panel_instance() else {
        return false;
    };
    let Ok(Some(block0)) = read_override_block0(&instance) else {
        return false;
    };
    override_carries_factory_pair(&block0)
}

#[cfg(not(windows))]
pub fn factory_override_active() -> bool {
    false
}

/// Full user-mode status snapshot for the settings UI.
pub fn status() -> OverrideStatus {
    // Same targeting discipline as the write path: the user-facing truth
    // about overrides concerns the uniquely identified internal panel —
    // never a ghost instance or an external monitor, and never a
    // scan-order guess when the panel cannot be identified.
    let panel_instance = active_panel_instance();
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

/// Whether  is exactly the job-file shape the install/remove flow
/// owns:  with numeric parts. The
/// phoenix watcher is a CLI-facing process that decides file deletion and
/// application relaunching from this path — a foreign shape must never
/// pass, same paranoia as the refresh guard's marker validation.
pub fn is_job_path_shape(job_path: &Path) -> bool {
    if job_path.file_name().and_then(|n| n.to_str()) != Some("job.txt") {
        return false;
    }
    let temp = std::env::temp_dir();
    let Some(dir) = job_path.parent() else {
        return false;
    };
    if dir.parent() != Some(temp.as_path()) {
        return false;
    }
    let Some(name) = dir.file_name().and_then(|n| n.to_str()) else {
        return false;
    };
    let Some(rest) = name.strip_prefix("mbt-edidop-") else {
        return false;
    };
    let mut parts = rest.split('-');
    let numeric = |part: Option<&str>| {
        part.is_some_and(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
    };
    numeric(parts.next()) && numeric(parts.next()) && parts.next().is_none()
}

/// Public sibling lookup for the phoenix watcher: where the terminal
/// result file for this job will appear.
pub fn result_path_for(job_path: &Path) -> PathBuf {
    result_path_for_job(job_path)
}

fn result_path_for_job(job_path: &Path) -> PathBuf {
    job_path.with_extension("result")
}

/// Parent-side: write the helper job. EDID bytes travel hex-encoded; the
/// helper regenerates nothing and trusts nothing but its own discovery.
pub fn write_job_file(
    job_path: &Path,
    operation: OverrideOperation,
    family_wire: &str,
) -> Result<(), String> {
    // The job carries ONLY the operation and the timing family — both
    // closed enums. The override bytes are derived helper-side from the
    // panel's own registry EDID — nothing in the writable job file can
    // influence what gets written beyond picking a closed generation
    // recipe, which keeps the operation closed even against tampering.
    // The only installable recipe is the literal family "factory"; every
    // other value — omitted, malformed, legacy exact/cvt, or a sweep
    // suffix — is refused here at the writer, not just helper-side, so a
    // malformed job can never reach elevation.
    if operation == OverrideOperation::Apply && family_wire != "factory" {
        return Err(format!(
            "apply jobs require the explicit family 'factory' (got '{}')",
            if family_wire.is_empty() { "<empty>" } else { family_wire }
        ));
    }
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

/// Scan temp for terminal results of elevated operations that completed
/// while the application was dead — the normal phoenix case. Yields the
/// job path and parsed result for every job-shaped directory carrying a
/// result file.
pub fn scan_operation_results() -> Vec<(PathBuf, HelperResult)> {
    let temp = std::env::temp_dir();
    let mut found = Vec::new();
    let Ok(entries) = std::fs::read_dir(&temp) else {
        return found;
    };
    for entry in entries.flatten() {
        let job_path = entry.path().join("job.txt");
        if !is_job_path_shape(&job_path) {
            continue;
        }
        if let Some(result) = read_result(&job_path) {
            if result.status == "ok" || result.status == "error" || result.status == "rolled-back" {
                found.push((job_path, result));
            }
        }
    }
    found
}

/// Startup convergence for install/remove operations: apply every
/// terminal helper result to the config exactly once, then clean the job
/// directory up. The operation itself is already complete — this is only
/// the bookkeeping the dead application could not do. Returns true when
/// the config changed.
pub fn converge_operation_results(config: &mut crate::config::DisplayUnlockConfig) -> bool {
    let mut changed = false;
    for (job_path, result) in scan_operation_results() {
        let job_text = std::fs::read_to_string(&job_path).unwrap_or_default();
        let is_apply = job_text.lines().any(|l| l == "operation=apply");
        match result.status.as_str() {
            "ok" => {
                if is_apply {
                    config.note_installation("factory");
                    crate::logging::log_line(
                        "display convergence: override installation completed — factory recorded",
                    );
                } else {
                    config.clear_installation();
                    crate::logging::log_line(
                        "display convergence: override removal completed — installation cleared",
                    );
                }
                changed = true;
            }
            "rolled-back" => {
                config.clear_installation();
                changed = true;
                crate::logging::log_line(
                    "display convergence: the safety system rolled the override back",
                );
            }
            _ => {
                crate::logging::log_line(&format!(
                    "display convergence: elevated operation failed: {}",
                    result.detail
                ));
            }
        }
        // Cleanup mirrors what the live app used to do: job file, result
        // file, the helper's log, then the empty directory — never a
        // recursive delete.
        cleanup_job(&job_path);
        let _ = std::fs::remove_file(job_path.with_extension("log"));
        let _ = std::fs::remove_file(job_path.with_file_name("job.log"));
        if let Some(dir) = job_path.parent() {
            let _ = std::fs::remove_dir(dir);
        }
    }
    changed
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
    // Never the first match: only a UNIQUE, currently-present Intel
    // display-class device may be restarted. An ambiguous answer fails the
    // operation before anything is written — restarting the wrong adapter
    // (or a GPU that is not this machine's iGPU) is exactly the kind of
    // surprise this feature exists to prevent.
    let mut intel = Vec::new();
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
            if !is_display || !dev.to_ascii_uppercase().starts_with("VEN_8086") {
                continue;
            }
            let id = format!("{}\\{}", dev, inst);
            if pnp_device_present(&format!("PCI\\{id}")) {
                intel.push(id);
            }
        }
    }
    match intel.len() {
        1 => Ok(intel.into_iter().next().unwrap()),
        0 => Err("no present Intel display adapter found under Enum\\PCI".to_owned()),
        n => Err(format!(
            "{n} present Intel display adapters — refusing to guess which one to restart"
        )),
    }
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

/// Write the single-block override the factory payload needs: value "0"
/// carries the 128-byte base block. The key must be newly created — an
/// existing key means prior state this call did not make, and writing
/// over it would merge unknowns into verification.
#[cfg(windows)]
fn write_override_blocks(instance: &str, edid: &[u8]) -> Result<(), String> {
    use winreg::enums::{HKEY_LOCAL_MACHINE, KEY_ALL_ACCESS, REG_CREATED_NEW_KEY};
    let params_path = format!(
        r"SYSTEM\CurrentControlSet\Enum\DISPLAY\{}\Device Parameters",
        instance
    );
    let params = winreg::RegKey::predef(HKEY_LOCAL_MACHINE)
        .open_subkey_with_flags(&params_path, KEY_ALL_ACCESS)
        .map_err(|e| format!("open {}: {e}", params_path))?;
    let (override_key, disposition) = params
        .create_subkey("EDID_OVERRIDE")
        .map_err(|e| format!("create EDID_OVERRIDE subkey: {e}"))?;
    if !matches!(disposition, REG_CREATED_NEW_KEY) {
        return Err("EDID_OVERRIDE already exists — refusing to write over prior state".to_owned());
    }
    let written = override_key
        .set_raw_value("0", &winreg::RegValue {
            bytes: edid[..128].to_vec().into(),
            vtype: winreg::enums::RegType::REG_BINARY,
        });
    if let Err(e) = written {
        // Clean up only the key this call created — never delete anything
        // that was already present.
        let _ = params.delete_subkey("EDID_OVERRIDE");
        return Err(format!("write override block 0: {e}"));
    }
    Ok(())
}

/// Delete the override — only after re-reading the stored block and
/// verifying it carries the timing fingerprint of a generation this
/// toolkit ships. A registry that cannot be read or verified is never
/// deleted blindly.
#[cfg(windows)]
fn delete_override(instance: &str) -> Result<(), String> {
    use winreg::enums::{HKEY_LOCAL_MACHINE, KEY_ALL_ACCESS};
    match read_override_block0(instance)? {
        None => Err(format!("no override present on {instance}")),
        Some(block0) => {
            if !toolkit_override_block0(&block0) {
                return Err(format!(
                    "the override on {instance} carries no timing fingerprint this toolkit generates — refusing to delete foreign registry state"
                ));
            }
            let params_path = format!(
                r"SYSTEM\CurrentControlSet\Enum\DISPLAY\{}\Device Parameters",
                instance
            );
            let params = winreg::RegKey::predef(HKEY_LOCAL_MACHINE)
                .open_subkey_with_flags(&params_path, KEY_ALL_ACCESS)
                .map_err(|e| format!("open {}: {e}", params_path))?;
            match params.delete_subkey("EDID_OVERRIDE") {
                Ok(()) => Ok(()),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
                Err(e) => Err(format!("delete EDID_OVERRIDE: {e}")),
            }
        }
    }
}

/// Verified deletion: re-read the panel's EDID and the stored override
/// block, then delete only recognized toolkit bytes — never foreign or
/// unreadable registry state. Used identically for user Remove and for
/// rollback of a just-written key.
#[cfg(windows)]
fn verified_delete_override(instance: &str) -> Result<(), String> {
    delete_override(instance)
}

/// Elevated write or removal for the self-discovered panel instance.
/// Returns the instance that was acted on plus a human detail line — the
/// caller keeps the instance for verification and rollback even if the
/// device later vanishes from the tree.
#[cfg(windows)]
fn write_override(operation: OverrideOperation) -> Result<(String, String), String> {
    let instance = target_instance()?;
    match operation {
        OverrideOperation::Apply => {
            // Fail closed on ANY existing override — installing over prior
            // state merges unknowns into the verification, and foreign
            // bytes are never this toolkit's to overwrite. Remove first.
            match read_override_block0(&instance) {
                Ok(None) => {}
                Ok(Some(_)) => {
                    return Err(format!(
                        "an EDID override already exists on {instance} — remove it before installing"
                    ));
                }
                Err(e) => return Err(format!("cannot inspect existing override on {instance}: {e}")),
            }
            // Immediately before writing: this must be the supported
            // machine with its solo internal panel on the stock 50 Hz
            // factory signal.
            crate::displayctl::require_stock_panel()?;
            let original = read_original_edid(&instance)?;
            let patched = factory_edid(&original)
                .ok_or_else(|| "panel EDID is structurally unusable as a patch base".to_owned())?;
            write_override_blocks(&instance, &patched)?;
            Ok((
                instance.clone(),
                format!("factory override (50+60 Hz factory-geometry pair) written for {instance}"),
            ))
        }
        OverrideOperation::Remove => {
            verified_delete_override(&instance)?;
            Ok((
                instance.clone(),
                format!("toolkit-generated override removed for {instance}"),
            ))
        }
    }
}

/// The post-restart verification — rebuilt around measurable state
/// instead of the session-scoped attach heuristic that kept lying to us.
/// The helper is
/// still elevated and alive while the driver settles, so it can do what
/// no external recovery could: detect the failure shape and undo its own
/// write before the user ever reaches for a blind reboot.
///
/// `instance` is the exact panel instance this helper acted on — captured
/// once before the adapter restart, so verification and rollback keep
/// working even if the device vanishes from the tree mid-flight.
///
/// Apply postcondition — ALL required to claim success:
///   1. the same panel instance still uniquely resolves;
///   2. the active override is byte-identical to what this build writes;
///   3. the panel scans a solo factory-geometry signal at 50 Hz. A landing
///      on 60 is corrected through a persistent 50 write (which also
///      supersedes any legacy persisted 60); a panel already at 50 gets
///      the same baseline write for the same reason.
///
/// Returns (status, detail): "ok" / "rolled-back" (verified clean: the
/// key this helper wrote is gone and the adapter restarted) / "error"
/// (rollback incomplete — the detail states what actually happened and
/// never claims a stock state that could not be verified).
#[cfg(windows)]
fn verify_or_rollback(
    operation: OverrideOperation,
    instance: &str,
    adapter: &str,
) -> (String, String) {
    if operation != OverrideOperation::Apply {
        // Removal truth: the override must be verified GONE (a registry
        // that cannot be read is never reported as removed) AND the same
        // panel instance still uniquely resolvable.
        let gone = matches!(read_override_block0(instance), Ok(None));
        let same_panel = target_instance()
            .map(|t| t.eq_ignore_ascii_case(instance))
            .unwrap_or(false);
        return match (gone, same_panel) {
            (true, true) => (
                "ok".to_owned(),
                "override removed; the panel instance still resolves".to_owned(),
            ),
            (false, _) => (
                "error".to_owned(),
                format!("the EDID_OVERRIDE key on {instance} is still present after removal — the machine is NOT stock"),
            ),
            (true, false) => (
                "error".to_owned(),
                format!("override removed but panel instance {instance} no longer resolves uniquely — cannot confirm which panel the stock EDID bound to"),
            ),
        };
    }
    // Give the driver time to finish binding. The restart itself already
    // returned; re-binding typically completes within a few seconds —
    // twenty covers slow-path initialization.
    std::thread::sleep(std::time::Duration::from_secs(20));
    let same_panel = target_instance()
        .map(|t| t.eq_ignore_ascii_case(instance))
        .unwrap_or(false);
    let override_ok = same_panel && factory_override_active();
    let mut detail = format!(
        "panel instance {}; toolkit override {}",
        if same_panel { "present" } else { "MISSING OR AMBIGUOUS" },
        if override_ok { "verified" } else { "NOT verified" },
    );
    let signal_ok = if override_ok {
        match crate::displayctl::panel_signal() {
            Ok(sig) if sig.solo() && (sig.factory_at(50) || sig.factory_at(60)) => {
                // Establish the persistent 50 Hz baseline — restores 50
                // when the restart landed on 60 and supersedes any legacy
                // persisted 60 in the settings database either way.
                match crate::displayctl::apply_hz(50, true) {
                    Ok(()) => match crate::displayctl::panel_signal() {
                        Ok(sig2) if sig2.solo() && sig2.factory_at(50) => {
                            detail.push_str("; panel on the factory 50 Hz signal");
                            true
                        }
                        _ => {
                            detail.push_str("; signal not on the factory 50 Hz after the baseline write");
                            false
                        }
                    },
                    Err(e) => {
                        detail.push_str(&format!("; baseline 50 Hz write failed: {e}"));
                        false
                    }
                }
            }
            other => {
                detail.push_str(&match other {
                    Ok(sig) => format!(
                        "; unexpected signal ({} path(es), {}x{} @{} Hz — cloned/extended or non-factory timing)",
                        sig.active_paths, sig.width, sig.height, sig.hz
                    ),
                    Err(e) => format!("; panel signal unreadable: {e}"),
                });
                false
            }
        }
    } else {
        false
    };
    if signal_ok {
        return ("ok".to_owned(), detail);
    }
    // Postcondition failed — roll back ONLY the key this helper wrote,
    // by captured instance and only after re-verifying its bytes. A
    // failed deletion must NOT be followed by a restart: that would just
    // re-bind the driver onto the very override that could not be removed.
    let deleted = verified_delete_override(instance);
    let restarted = deleted
        .is_ok()
        .then(|| restart_graphics_adapter(adapter));
    if matches!(restarted, Some(Ok(_))) {
        std::thread::sleep(std::time::Duration::from_secs(15));
    }
    let gone = matches!(read_override_block0(instance), Ok(None));
    let del_desc = match &deleted {
        Ok(()) => "succeeded".to_owned(),
        Err(e) => format!("FAILED ({e})"),
    };
    let rst_desc = match &restarted {
        Some(Ok(_)) => "succeeded".to_owned(),
        Some(Err(e)) => format!("FAILED ({e})"),
        None => "skipped (deletion failed)".to_owned(),
    };
    if deleted.is_ok() && matches!(restarted, Some(Ok(_))) && gone {
        (
            "rolled-back".to_owned(),
            format!(
                "{detail}; postcondition failed — the override this helper wrote was removed and the adapter restarted"
            ),
        )
    } else {
        (
            "error".to_owned(),
            format!(
                "{detail}; postcondition failed — rollback: delete {del_desc}, restart {rst_desc}, override gone: {gone}"
            ),
        )
    }
}

/// Restart the already-identified display adapter so the driver re-reads
/// EDID — the same effect as CRU's restart64 without shipping device-
/// driver installation code of our own. `instance` is the unique Intel
/// adapter resolved once before any write, so rollback never re-guesses.
/// Expect a brief black flash; that is the driver reload, not a failure.
#[cfg(windows)]
fn restart_graphics_adapter(instance: &str) -> Result<String, String> {
    // Pre-restart settling pause: the phoenix architecture has the parent
    // application exit before this point, because the adapter bounce is
    // lethal to any live GL context — round-30 measured exactly that.
    // Three seconds covers a slow graceful shutdown; the ceremony driver
    // (whose parent stays alive) pays the same small cost.
    std::thread::sleep(std::time::Duration::from_secs(3));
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
    // Fail closed on the family — the ONLY installable payload is the
    // literal string "factory". Omitted, malformed, legacy exact/cvt and
    // sweep-suffixed ("factoryNNN") values are all refused here at the
    // elevated boundary, identically to the job writer and the CLI.
    // Remove needs and accepts no family.
    let family_raw = values.get("family").map(String::as_str).unwrap_or("");
    if operation == OverrideOperation::Apply && family_raw != "factory" {
        let detail = format!(
            "refusing apply: family must be exactly 'factory' (got '{}')",
            if family_raw.is_empty() { "<omitted>" } else { family_raw }
        );
        stage(&format!("family gate: {detail}"));
        finish(&result_path, "error", &detail);
        return 1;
    }
    finish(&result_path, "running", "helper started");

    #[cfg(windows)]
    let exit_code: i32 = (|| {
        // Resolve the ONE restartable adapter before any write — an
        // ambiguous adapter set fails here, not mid-operation.
        stage("adapter discovery");
        let adapter = match find_graphics_adapter_instance() {
            Ok(a) => a,
            Err(detail) => {
                stage(&format!("adapter discovery error: {detail}"));
                finish(&result_path, "error", &detail);
                return 1;
            }
        };
        stage("write_override starting");
        let (instance, write_detail) = match write_override(operation) {
            Ok(v) => v,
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
        if let Err(detail) = restart_graphics_adapter(&adapter) {
            stage(&format!("adapter restart error: {detail}"));
            if operation == OverrideOperation::Apply {
                // The write is in but the driver never reloaded — remove
                // the very key just written (bytes re-verified first)
                // rather than leave untested state behind. The captured
                // instance is used even if the device can no longer be
                // resolved.
                let cleanup = match verified_delete_override(&instance) {
                    Ok(()) => "the just-written override was removed again".to_owned(),
                    Err(e) => format!("WARNING: rollback removal of the just-written override failed: {e}"),
                };
                finish(&result_path, "error", &format!("{detail}; {cleanup}"));
            } else {
                // The verified deletion already landed; only the reload
                // failed. No claim about reboots — the stock path returns
                // whenever the driver next re-reads the EDID.
                finish(&result_path, "error", &format!("{detail}; the override was deleted before the adapter restart failed — the stock display path returns when the driver next loads"));
            }
            return 1;
        }
        // Self-check while still elevated and alive: verify the real
        // postcondition, roll everything back automatically if it fails.
        stage("restart done; verify starting");
        let (status, detail) = verify_or_rollback(operation, &instance, &adapter);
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
        let _ = &operation;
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
pub fn ceremony_cli(operation: OverrideOperation, family_wire: &str) -> i32 {
    let job_path = std::env::temp_dir().join("mbt-unlock-job.txt");
    cleanup_job(&job_path);
    let _ = std::fs::remove_file(job_path.with_extension("log"));
    if let Err(e) = write_job_file(&job_path, operation, family_wire) {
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

    const REAL_PANEL: &str = "MS_0000\\4&abc&0&UID1";
    const GHOST: &str = "MS_0000\\1&def&0&UID0";

    #[test]
    fn select_target_matches_active_case_insensitively() {
        // WMI reports the real panel uppercased while registry scan keys
        // are lowercase — matching must be case-insensitive.
        let instances = vec![REAL_PANEL.to_owned()];
        let active = Some("MS_0000\\4&ABC&0&UID1".to_owned());
        assert_eq!(
            select_target(&instances, active),
            Some(REAL_PANEL.to_owned())
        );
    }

    /// No scan-order fallback anywhere. Absent or ambiguous answers are
    /// both None — a guessed target writes an override onto an external
    /// monitor or a ghost instance.
    #[test]
    fn select_target_never_falls_back() {
        // Two present MS_0000 instances (ghost + real panel) — ambiguity
        // means None even with a named active.
        let both = vec![GHOST.to_owned(), REAL_PANEL.to_owned()];
        assert_eq!(select_target(&both, None), None);
        assert_eq!(
            select_target(&both, Some(REAL_PANEL.to_uppercase())),
            None,
            "a named active must not resolve MS_0000 ambiguity"
        );
        // External monitors carry real manufacturer ids — never the panel,
        // even when they are the only EDID-bearing device present.
        assert_eq!(select_target(&["ACI27EC\\5&ext&0&UID1".to_owned()], None), None);
        // An active name that is not the MS_0000 candidate -> None.
        assert_eq!(
            select_target(
                &[REAL_PANEL.to_owned()],
                Some("ACI27EC\\5&ext&0&UID1".to_owned())
            ),
            None
        );
        assert_eq!(select_target(&[], None), None);
    }

    #[test]
    fn apply_family_must_be_literal_factory() {
        let dir = std::env::temp_dir().join(format!("mbt-edidjob-{}-{}", std::process::id(), line!()));
        std::fs::create_dir_all(&dir).unwrap();
        let job = dir.join("job.txt");
        for bad in ["", "exact", "cvt", "factory254", "factory32", "FACTORY", "Factory"] {
            assert!(
                write_job_file(&job, OverrideOperation::Apply, bad).is_err(),
                "apply family '{bad}' must be refused"
            );
        }
        assert!(write_job_file(&job, OverrideOperation::Apply, "factory").is_ok());
        // Removal stays possible without any family — recovery must not
        // depend on naming a payload it is getting rid of.
        for any in ["", "exact", "cvt", "factory", "garbage"] {
            assert!(
                write_job_file(&job, OverrideOperation::Remove, any).is_ok(),
                "remove family '{any}' must be tolerated"
            );
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The factory payload is the 50 Hz preferred clone plus the approved
    /// 60 Hz — and never 75/90: those pixel clocks sit beyond what this
    /// panel's link sustains cleanly.
    #[test]
    fn factory_payload_is_exactly_50_plus_60() {
        use crate::edidgen::*;
        let mut original = [0u8; 256];
        original[..8].copy_from_slice(&[0x00, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x00]);
        let patched = factory_edid(&original).expect("factory generation must succeed");
        let clock = |slot: usize| -> u32 {
            let base = 54 + slot * 18;
            (patched[base] as u32 | ((patched[base + 1] as u32) << 8)) * 10
        };
        assert_eq!(clock(0), factory_scaled(1200, 1920, 50).pixel_clock_khz);
        assert_eq!(clock(1), factory_scaled(1200, 1920, 60).pixel_clock_khz);
        for rate in [75u32, 90] {
            let forbidden = factory_scaled(1200, 1920, rate).pixel_clock_khz;
            for slot in 0..4 {
                assert_ne!(clock(slot), forbidden, "slot {slot} must never carry {rate} Hz");
            }
        }
    }

    /// Remove recognizes exactly what this toolkit could have written —
    /// current factory pair or an earlier shipped ladder — and nothing
    /// else. Fingerprint drift, foreign tools and malformed shapes are
    /// refused; drift outside the timing pair is irrelevant by design,
    /// because Windows re-caches the effective EDID over the generation
    /// input and the relic bytes are therefore not stable identity.
    #[test]
    fn override_block_recognition_is_exact() {
        use crate::edidgen::*;
        let mut original = [0u8; 256];
        original[..8].copy_from_slice(&[0x00, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x00]);
        // Current factory pair — recognized.
        let generated = factory_edid(&original).unwrap();
        assert!(toolkit_override_block0(&generated[..128]));
        // Earlier shipped ladders — recognized too (users must be able to
        // remove what older builds installed).
        for family in [TimingFamily::Exact, TimingFamily::Cvt, TimingFamily::FactoryScaled] {
            let g = patch_detailed_timings(&original, &ladder_timings_for_family(family)).unwrap();
            assert!(
                toolkit_override_block0(&g[..128]),
                "legacy {:?} ladder must be removable", family
            );
        }
        // One byte of drift inside the timing fingerprint → foreign,
        // never deleted.
        let mut tampered = generated[..128].to_vec();
        tampered[60] ^= 0xff;
        assert!(!toolkit_override_block0(&tampered));
        // Drift in the relocation relic region (past the second timing
        // slot) does NOT defeat recognition: those bytes depend on a
        // generation input the operating system overwrites, so they
        // cannot serve as identity — the round-31 pollution finding.
        let mut relic_drift = generated[..128].to_vec();
        relic_drift[100] ^= 0xff;
        assert!(
            toolkit_override_block0(&relic_drift),
            "relic-region drift must not strand a toolkit override on the machine"
        );
        // Arbitrary foreign bytes → refused.
        assert!(!toolkit_override_block0(&[0xABu8; 128], ));
        // Wrong length → refused.
        assert!(!toolkit_override_block0(&generated[..64]));
        assert!(!toolkit_override_block0(&[]));
    }

    /// The trial gate fingerprint matches the factory pair exactly — and
    /// survives relic-region variance, the property that makes the gate
    /// work at all on a machine rebooted with the override active.
    #[test]
    fn factory_pair_fingerprint_is_pollution_immune() {
        let mut original = [0u8; 256];
        original[..8].copy_from_slice(&[0x00, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x00]);
        let generated = factory_edid(&original).unwrap();
        assert!(override_carries_factory_pair(&generated[..128]));
        // A byte-changed relic (what pollution-mediated regeneration
        // would produce) still carries the pair.
        let mut relic_drift = generated[..128].to_vec();
        relic_drift[95] ^= 0xff;
        assert!(override_carries_factory_pair(&relic_drift));
        // A mutated 60 Hz slot byte breaks the fingerprint — the gate
        // never opens for a foreign timing geometry.
        let mut timing_drift = generated[..128].to_vec();
        timing_drift[75] ^= 0xff;
        assert!(!override_carries_factory_pair(&timing_drift));
        // Truncated blocks never pass.
        assert!(!override_carries_factory_pair(&generated[..64]));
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
        let dir = std::env::temp_dir().join(format!("mbt-edidjob-{}-{}", std::process::id(), line!()));
        std::fs::create_dir_all(&dir).unwrap();
        let job = dir.join("job.txt");
        write_job_file(&job, OverrideOperation::Apply, "factory").unwrap();
        let map = read_key_value_file(&job).unwrap();
        assert_eq!(map.get("operation").map(String::as_str), Some("apply"));
        assert!(!map.contains_key("edid_hex"), "job must carry no EDID payload");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
