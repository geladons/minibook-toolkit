//! Versioned persistent hardware-state records of the privileged service.
//!
//! Two record families live here by design, because they share the same
//! durability and integrity requirements:
//!
//! * the RAPL stock baseline, captured exactly once before power-mode's
//!   first power-limit write, so reset/restore can never be a guess;
//! * the fan ownership marker (phase 3), proving attribution of any manual
//!   fan state across service restarts and reboots.
//!
//! Records are strict-schema versioned JSON written atomically (complete
//! temporary file, data flush, replacement rename — never delete-then-write)
//! into a dedicated `%ProgramData%\power-mode\hwstate` directory whose DACL
//! grants full control to SYSTEM/Administrators and read-only access to
//! authenticated users. A non-privileged process therefore cannot forge a
//! foreign-owner marker, erase recovery evidence or rewrite the stock
//! baseline.

use serde::{Deserialize, Serialize};
use std::fmt;
use std::io;
use std::path::{Path, PathBuf};

pub const HWSTATE_DIR_NAME: &str = "hwstate";
pub const RAPL_BASELINE_FILE: &str = "rapl-baseline.json";
pub const RAPL_BASELINE_VERSION: u32 = 1;
pub const RAPL_ACTIVE_FILE: &str = "rapl-active.json";
pub const RAPL_ACTIVE_VERSION: u32 = 1;
pub const FAN_OWNER_FILE: &str = "fan-owner.json";
pub const FAN_OWNER_VERSION: u32 = 1;
pub const MAX_RECORD_BYTES: u64 = 64 * 1024;

/// Constant installation-wide controller identity. A deliberate design
/// decision rather than a per-install random GUID: release-to-automatic is
/// unconditionally the safe direction, so adopting recovery of a crashed
/// predecessor — including a reinstalled or side-by-side MiniBook Toolkit
/// service — is always correct as long as the record schema validates and
/// the hardware profile matches. Genuinely foreign or unparseable records
/// still require the supervised user-confirmed flow and are never silently
/// overwritten.
pub const FAN_CONTROLLER_ID: &str = "minibook-toolkit-hw/1";

/// The pre-rebrand spelling of the same installation-wide controller
/// identity. Records written by power-mode ≤ 0.10.0 carry it; they are
/// adopted as ours by exactly the design argument above — the rebrand
/// changed the string, not the ownership semantics. Anything else remains
/// foreign.
pub const LEGACY_FAN_CONTROLLER_ID: &str = "power-mode-hw/1";

#[derive(Debug)]
pub enum HwStateError {
    Io { path: PathBuf, detail: String },
    Malformed { path: PathBuf, detail: String },
    Version { expected: u32, actual: u32 },
}

impl fmt::Display for HwStateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io { path, detail } => write!(f, "{}: {detail}", path.display()),
            Self::Malformed { path, detail } => {
                write!(f, "{} is not a valid record: {detail}", path.display())
            }
            Self::Version { expected, actual } => write!(
                f,
                "record version {actual} is unsupported by this build (expects {expected})"
            ),
        }
    }
}

impl std::error::Error for HwStateError {}

/// Exact RAPL machine state before power-mode's first write. The raw MSR
/// values are stored verbatim — interpretation can evolve, evidence cannot.
/// `throttlestop_observed` is honest provenance: on a machine where
/// ThrottleStop applies its own limits at boot, the captured baseline is not
/// factory firmware state and the record says so instead of pretending.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RaplBaseline {
    pub version: u32,
    pub captured_unix_ms: i64,
    pub power_limit_raw: u64,
    pub rapl_unit_raw: u64,
    pub throttlestop_observed: bool,
    pub note: String,
}

impl RaplBaseline {
    pub fn new(
        captured_unix_ms: i64,
        power_limit_raw: u64,
        rapl_unit_raw: u64,
        throttlestop_observed: bool,
    ) -> Self {
        Self {
            version: RAPL_BASELINE_VERSION,
            captured_unix_ms,
            power_limit_raw,
            rapl_unit_raw,
            throttlestop_observed,
            note: if throttlestop_observed {
                "captured while ThrottleStop.exe was running; values may be ThrottleStop-applied rather than factory firmware state"
                    .to_owned()
            } else {
                "captured before the first power-mode write; no competing MSR writer was observed"
                    .to_owned()
            },
        }
    }
}

/// Ownership evidence for a RAPL profile power-mode has written and verified.
/// Unlike the baseline — permanent evidence, never overwritten — this record
/// has a lifecycle: it is written after a verified apply, refreshed on every
/// apply, and deleted on reset or shutdown-restore. Its presence across a
/// service restart is what lets the broker tell "the MSR still holds exactly
/// what we wrote" (ownership survives) apart from "firmware or a foreign
/// writer changed it" (ownership is gone; nothing is restored blindly).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RaplOwnership {
    pub version: u32,
    pub applied_unix_ms: i64,
    /// Stable lowercase mode identity ("eco"/"normal"/"max"); stored as text
    /// so the hardware-state record never depends on UI crate types.
    pub mode: String,
    pub pl1_mw: u32,
    pub pl2_mw: u32,
    pub pl1_tau_ms: u32,
    pub pl2_tau_ms: u32,
    /// The exact composed MSR value whose semantic fields were verified by
    /// readback immediately after the write. Reserved bits are retained for
    /// evidence; comparison uses the semantic mask, never bitwise equality.
    pub composed_raw: u64,
}

impl RaplOwnership {
    pub fn new(
        applied_unix_ms: i64,
        mode: &str,
        profile: crate::hwproto::RaplProfileWire,
        composed_raw: u64,
    ) -> Self {
        Self {
            version: RAPL_ACTIVE_VERSION,
            applied_unix_ms,
            mode: mode.to_owned(),
            pl1_mw: profile.pl1_mw,
            pl2_mw: profile.pl2_mw,
            pl1_tau_ms: profile.pl1_tau_ms,
            pl2_tau_ms: profile.pl2_tau_ms,
            composed_raw,
        }
    }

    pub fn profile(&self) -> crate::hwproto::RaplProfileWire {
        crate::hwproto::RaplProfileWire {
            pl1_mw: self.pl1_mw,
            pl2_mw: self.pl2_mw,
            pl1_tau_ms: self.pl1_tau_ms,
            pl2_tau_ms: self.pl2_tau_ms,
        }
    }
}

fn parse_ownership(bytes: &[u8], path: &Path) -> Result<RaplOwnership, HwStateError> {
    let record: RaplOwnership =
        serde_json::from_slice(bytes).map_err(|error| HwStateError::Malformed {
            path: path.to_path_buf(),
            detail: error.to_string(),
        })?;
    if record.version != RAPL_ACTIVE_VERSION {
        return Err(HwStateError::Version {
            expected: RAPL_ACTIVE_VERSION,
            actual: record.version,
        });
    }
    Ok(record)
}

pub fn load_rapl_ownership(dir: &Path) -> Result<Option<RaplOwnership>, HwStateError> {
    let path = dir.join(RAPL_ACTIVE_FILE);
    if !path.exists() {
        return Ok(None);
    }
    let bytes = read_bounded(&path)?;
    parse_ownership(&bytes, &path).map(Some)
}

pub fn store_rapl_ownership(dir: &Path, ownership: &RaplOwnership) -> Result<(), HwStateError> {
    let path = dir.join(RAPL_ACTIVE_FILE);
    let payload = serde_json::to_vec_pretty(ownership).map_err(|error| HwStateError::Malformed {
        path: path.clone(),
        detail: format!("serialization failed: {error}"),
    })?;
    write_record_atomic(&path, &payload).map_err(|error| HwStateError::Io {
        path,
        detail: error.to_string(),
    })
}

/// Remove ownership evidence after a verified restore or when resync proves
/// the owned value is gone. Absence of the file is success here: ownership
/// that never existed does not need deleting.
pub fn delete_rapl_ownership(dir: &Path) -> Result<(), HwStateError> {
    let path = dir.join(RAPL_ACTIVE_FILE);
    match std::fs::remove_file(&path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(HwStateError::Io {
            path,
            detail: error.to_string(),
        }),
    }
}

/// Fan-manual ownership marker. Lifecycle contract from the EC dossier:
/// written with create-new semantics BEFORE the first manual-mode hardware
/// write; refreshed on verified state transitions through atomic replace;
/// deleted only after a verified return to automatic mode. Survives reboot
/// deliberately — Fast Startup means a Windows "shutdown" is not a full EC
/// reset, and even a cold reboot is not documented to clear the manual bit,
/// so the marker is recovery evidence first and audit evidence second.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FanOwnerMarker {
    pub version: u32,
    pub controller_id: String,
    /// Windows boot time as a FILETIME integer; evidence-grade boot identity
    /// for attribution. Recovery decisions rest on controller identity and
    /// process liveness, with the boot id disambiguating whether a dead
    /// owner died before or after the last reboot.
    pub boot_filetime: u64,
    pub process_id: u32,
    pub created_unix_ms: i64,
    pub updated_unix_ms: i64,
    /// Hardware-profile identity captured at takeover: the value that made
    /// this machine eligible. Recovery re-verifies the live profile rather
    /// than trusting the record.
    pub pwm_period_at_takeover: u8,
    /// "owned" while manual control is held; "release_pending" after a
    /// release attempt could not be verified. Anything else is malformed.
    pub recovery_state: String,
    pub last_verified_duty: Option<u8>,
    pub last_verified_manual: bool,
    /// The fan mode intent ("quiet"/"balanced"/"performance") so resume or
    /// recovery logs can say honestly what the user had selected. Never a
    /// re-takeover instruction by itself.
    pub mode_intent: String,
}

impl FanOwnerMarker {
    pub fn new(boot_filetime: u64, process_id: u32, now_unix_ms: i64, pwm_period: u8) -> Self {
        Self {
            version: FAN_OWNER_VERSION,
            controller_id: FAN_CONTROLLER_ID.to_owned(),
            boot_filetime,
            process_id,
            created_unix_ms: now_unix_ms,
            updated_unix_ms: now_unix_ms,
            pwm_period_at_takeover: pwm_period,
            recovery_state: "owned".to_owned(),
            last_verified_duty: None,
            last_verified_manual: false,
            mode_intent: String::new(),
        }
    }

    pub fn is_ours(&self) -> bool {
        // Both spellings are the same controller lineage: pre-rebrand
        // records are adopted seamlessly, everything else is foreign.
        self.controller_id == FAN_CONTROLLER_ID || self.controller_id == LEGACY_FAN_CONTROLLER_ID
    }
}

fn parse_fan_marker(bytes: &[u8], path: &Path) -> Result<FanOwnerMarker, HwStateError> {
    let record: FanOwnerMarker =
        serde_json::from_slice(bytes).map_err(|error| HwStateError::Malformed {
            path: path.to_path_buf(),
            detail: error.to_string(),
        })?;
    if record.version != FAN_OWNER_VERSION {
        return Err(HwStateError::Version {
            expected: FAN_OWNER_VERSION,
            actual: record.version,
        });
    }
    if record.recovery_state != "owned" && record.recovery_state != "release_pending" {
        return Err(HwStateError::Malformed {
            path: path.to_path_buf(),
            detail: format!("unknown recovery_state {:?}", record.recovery_state),
        });
    }
    Ok(record)
}

pub fn load_fan_marker(dir: &Path) -> Result<Option<FanOwnerMarker>, HwStateError> {
    let path = dir.join(FAN_OWNER_FILE);
    if !path.exists() {
        return Ok(None);
    }
    let bytes = read_bounded(&path)?;
    parse_fan_marker(&bytes, &path).map(Some)
}

/// Create-new semantics for the first marker write: if any record already
/// exists — even a stale one of ours — creation fails loudly instead of
/// truncating recovery evidence. Callers must run reconciliation first.
pub fn create_fan_marker_new(dir: &Path, marker: &FanOwnerMarker) -> Result<(), HwStateError> {
    use std::io::Write;
    let path = dir.join(FAN_OWNER_FILE);
    let payload = serde_json::to_vec_pretty(marker).map_err(|error| HwStateError::Malformed {
        path: path.clone(),
        detail: format!("serialization failed: {error}"),
    })?;
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)
        .map_err(|error| HwStateError::Io {
            path: path.clone(),
            detail: format!("create-new marker write failed (a marker may already exist): {error}"),
        })?;
    file.write_all(&payload)
        .and_then(|()| file.sync_data())
        .map_err(|error| HwStateError::Io {
            path: path.clone(),
            detail: error.to_string(),
        })
}

/// Atomic replace for state transitions of a marker this service already
/// owns. Never used for first creation and never for foreign records.
pub fn replace_fan_marker(dir: &Path, marker: &FanOwnerMarker) -> Result<(), HwStateError> {
    let path = dir.join(FAN_OWNER_FILE);
    let payload = serde_json::to_vec_pretty(marker).map_err(|error| HwStateError::Malformed {
        path: path.clone(),
        detail: format!("serialization failed: {error}"),
    })?;
    write_record_atomic(&path, &payload).map_err(|error| HwStateError::Io {
        path,
        detail: error.to_string(),
    })
}

pub fn delete_fan_marker(dir: &Path) -> Result<(), HwStateError> {
    let path = dir.join(FAN_OWNER_FILE);
    match std::fs::remove_file(&path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(HwStateError::Io {
            path,
            detail: error.to_string(),
        }),
    }
}

fn read_bounded(path: &Path) -> Result<Vec<u8>, HwStateError> {

    let map_io = |error: io::Error| HwStateError::Io {
        path: path.to_path_buf(),
        detail: error.to_string(),
    };
    let metadata = std::fs::metadata(path).map_err(map_io)?;
    if metadata.len() > MAX_RECORD_BYTES {
        return Err(HwStateError::Malformed {
            path: path.to_path_buf(),
            detail: format!("record is {} bytes, beyond the fixed bound", metadata.len()),
        });
    }
    std::fs::read(path).map_err(map_io)
}

fn parse_baseline(bytes: &[u8], path: &Path) -> Result<RaplBaseline, HwStateError> {
    let record: RaplBaseline =
        serde_json::from_slice(bytes).map_err(|error| HwStateError::Malformed {
            path: path.to_path_buf(),
            detail: error.to_string(),
        })?;
    if record.version != RAPL_BASELINE_VERSION {
        return Err(HwStateError::Version {
            expected: RAPL_BASELINE_VERSION,
            actual: record.version,
        });
    }
    Ok(record)
}

/// Load the baseline if present and valid. Absence is not an error — it only
/// means no capture has ever succeeded on this machine. Corruption, version
/// mismatch and unreadable files are hard errors: silently re-capturing over
/// evidence would defeat the purpose of the record.
pub fn load_rapl_baseline(dir: &Path) -> Result<Option<RaplBaseline>, HwStateError> {
    let path = dir.join(RAPL_BASELINE_FILE);
    if !path.exists() {
        return Ok(None);
    }
    let bytes = read_bounded(&path)?;
    parse_baseline(&bytes, &path).map(Some)
}

/// Write one record atomically: complete temporary file, explicit data
/// flush, replacement rename. No delete-before-rename window exists and a
/// power failure mid-write leaves either the old record or nothing — never a
/// truncated file under the final name.
pub fn write_record_atomic(path: &Path, payload: &[u8]) -> io::Result<()> {
    // Shared atomic replacement rejects pre-existing temporary objects rather
    // than following them. The final rename itself keeps the durable property
    // documented above: either the old complete record or the new complete
    // record exists, never a truncated one.
    crate::fsatomic::write_file_atomic(path, payload)
        .map_err(|error| io::Error::new(io::ErrorKind::Other, error))
}

pub fn store_rapl_baseline(dir: &Path, baseline: &RaplBaseline) -> Result<(), HwStateError> {
    let path = dir.join(RAPL_BASELINE_FILE);
    let payload = serde_json::to_vec_pretty(baseline).map_err(|error| HwStateError::Malformed {
        path: path.clone(),
        detail: format!("serialization failed: {error}"),
    })?;
    write_record_atomic(&path, &payload).map_err(|error| HwStateError::Io {
        path,
        detail: error.to_string(),
    })
}

pub fn hwstate_dir() -> PathBuf {
    #[cfg(windows)]
    {
        return crate::hwservice::program_data_dir().join(HWSTATE_DIR_NAME);
    }
    #[cfg(not(windows))]
    {
        let root = std::env::var_os("PROGRAMDATA")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(r"C:\ProgramData"));
        root.join("minibook-toolkit").join(HWSTATE_DIR_NAME)
    }
}

/// Pre-rebrand hardware-state root, read exactly once per machine by the
/// service-side migration (`hwservice::migrate_legacy_program_data`).
#[cfg(windows)]
pub fn legacy_hwstate_dir() -> PathBuf {
    crate::hwservice::legacy_program_data_dir().join(HWSTATE_DIR_NAME)
}

/// SDDL for the hardened state directory: protected DACL, SYSTEM and
/// Builtin Administrators full control, Authenticated Users generic
/// read/execute, nothing inherited. NOTE: rights keywords must be valid
/// SDDL aliases - the live round proved that a silently invalid keyword
/// (RX, which does not exist) disables every hardware write path behind
/// the fail-closed gate. Regression-covered by a Win32 conversion test.
#[cfg(windows)]
pub(crate) const STATE_DIR_SDDL: &str = "D:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)(A;OICI;GRGX;;;AU)";

/// Create the state directory if needed and (on Windows) harden its DACL.
/// The hardened descriptor is a protected DACL: SYSTEM and Builtin
/// Administrators full control, Authenticated Users read/execute, nothing
/// inherited, nobody else. Errors are surfaced, never ignored silently —
/// running with a weakly protected state directory is exactly the kind of
/// degradation that must remain visible.
#[cfg(windows)]
pub fn ensure_secure_hwstate_dir() -> Result<PathBuf, String> {
    let dir = hwstate_dir();
    harden_state_dir(&dir)?;
    Ok(dir)
}

/// Reject every existing reparse-point component in a privileged storage
/// path. Missing leaves are fine because they are about to be created by the
/// privileged process itself. This check is deliberately repeated after
/// creation: ProgramData is user-writable enough for a pre-install attacker
/// to race the first create, and a check-only-once design would be TOCTOU.
#[cfg(windows)]
fn reject_state_reparse_chain(dir: &std::path::Path) -> Result<(), String> {
    use std::os::windows::fs::MetadataExt;
    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
    for ancestor in dir.ancestors() {
        match std::fs::symlink_metadata(ancestor) {
            Ok(metadata) => {
                if metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
                    return Err(format!(
                        "state path component {} is a reparse point; refusing to use it as privileged storage",
                        ancestor.display()
                    ));
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => {
                return Err(format!(
                    "inspect state path component {}: {error}",
                    ancestor.display()
                ));
            }
        }
    }
    Ok(())
}

#[cfg(windows)]
fn well_known_sid_bytes(
    kind: windows::Win32::Security::WELL_KNOWN_SID_TYPE,
) -> Result<Vec<u8>, String> {
    use windows::Win32::Security::{CreateWellKnownSid, PSID};

    // Well-known SIDs are much smaller than 256 bytes; the fixed buffer keeps
    // ownership independent of advapi32 allocation ownership rules.
    let mut bytes = vec![0_u8; 256];
    let mut length = bytes.len() as u32;
    unsafe {
        CreateWellKnownSid(
            kind,
            None,
            Some(PSID(bytes.as_mut_ptr() as *mut core::ffi::c_void)),
            &mut length,
        )
        .map_err(|error| format!("create well-known SID {kind:?}: {error}"))?;
    }
    if length == 0 || length as usize > bytes.len() {
        return Err(format!(
            "create well-known SID {kind:?}: implausible length {length}"
        ));
    }
    bytes.truncate(length as usize);
    Ok(bytes)
}

#[cfg(windows)]
fn sid_matches_bytes(sid: windows::Win32::Security::PSID, expected: &[u8]) -> bool {
    if sid.is_invalid() {
        return false;
    }
    unsafe {
        let length = windows::Win32::Security::GetLengthSid(sid) as usize;
        length == expected.len()
            && std::slice::from_raw_parts(sid.0 as *const u8, length) == expected
    }
}

#[cfg(windows)]
fn sid_display_text(sid: windows::Win32::Security::PSID) -> String {
    use windows::Win32::Security::Authorization::ConvertSidToStringSidW;

    let mut text = windows::core::PWSTR::null();
    unsafe {
        if ConvertSidToStringSidW(sid, &mut text).is_err() || text.is_null() {
            return "<unprintable SID>".to_owned();
        }
        let value = text.to_string().unwrap_or_else(|_| "<unprintable SID>".to_owned());
        let _ = windows::Win32::Foundation::LocalFree(Some(
            windows::Win32::Foundation::HLOCAL(text.0 as *mut _),
        ));
        value
    }
}

/// Verify that the final privileged-storage object is owned by SYSTEM or
/// Builtin Administrators. This is not redundant with the DACL: a standard
/// user may pre-create a product directory beneath ProgramData, and the owner
/// of an object can rewrite its DACL even after we tighten it. Hardening such
/// an object would therefore be security theatre. Taking ownership or deleting
/// the pre-created object silently would be destructive and still racy, so
/// the correct behavior is fail-closed with an explicit operational error.
#[cfg(windows)]
fn verify_trusted_state_owner(dir: &std::path::Path) -> Result<(), String> {
    use windows::Win32::Security::Authorization::{
        GetNamedSecurityInfoW, SE_FILE_OBJECT,
    };
    use windows::Win32::Security::{
        WinBuiltinAdministratorsSid, WinLocalSystemSid, OWNER_SECURITY_INFORMATION,
        PSECURITY_DESCRIPTOR, PSID,
    };
    use windows::core::PCWSTR;

    let system = well_known_sid_bytes(WinLocalSystemSid)?;
    let administrators = well_known_sid_bytes(WinBuiltinAdministratorsSid)?;
    let path_wide: Vec<u16> = dir
        .as_os_str()
        .to_string_lossy()
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let mut owner = PSID::default();
    let mut descriptor = PSECURITY_DESCRIPTOR(std::ptr::null_mut());
    let status = unsafe {
        GetNamedSecurityInfoW(
            PCWSTR::from_raw(path_wide.as_ptr()),
            SE_FILE_OBJECT,
            OWNER_SECURITY_INFORMATION,
            Some(&mut owner),
            None,
            None,
            None,
            &mut descriptor,
        )
    };
    if status.0 != 0 {
        return Err(format!(
            "GetNamedSecurityInfoW owner query on {} failed with win32 error {}",
            dir.display(),
            status.0
        ));
    }
    let trusted = sid_matches_bytes(owner, &system) || sid_matches_bytes(owner, &administrators);
    let owner_text = sid_display_text(owner);
    unsafe {
        let _ = windows::Win32::Foundation::LocalFree(Some(
            windows::Win32::Foundation::HLOCAL(descriptor.0),
        ));
    }
    if !trusted {
        return Err(format!(
            "state directory {} is owned by {owner_text}, not SYSTEM or Builtin Administrators; refusing to use a pre-created user-controlled object as privileged storage. Inspect and remove/rename that directory explicitly, then deploy again",
            dir.display()
        ));
    }
    Ok(())
}

/// Apply the hardened DACL and verify it by read-back. This is the part unit
/// tests can exercise on a temporary user-owned directory; production callers
/// must use `harden_state_dir`, which additionally rejects reparse points and
/// untrusted ownership before trusting the object.
#[cfg(windows)]
fn apply_state_dacl_and_verify(dir: &std::path::Path) -> Result<(), String> {
    use windows::Win32::Security::Authorization::{
        ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
        SetNamedSecurityInfoW, SE_FILE_OBJECT,
    };
    use windows::Win32::Security::{
        ACL, DACL_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR,
        PROTECTED_DACL_SECURITY_INFORMATION,
    };
    use windows::core::PCWSTR;

    let wide: Vec<u16> = STATE_DIR_SDDL.encode_utf16().chain(std::iter::once(0)).collect();
    let mut descriptor = PSECURITY_DESCRIPTOR(std::ptr::null_mut());
    unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            PCWSTR::from_raw(wide.as_ptr()),
            SDDL_REVISION_1,
            &mut descriptor,
            None,
        )
        .map_err(|error| format!("state directory SDDL conversion: {error}"))?;
    }
    // Extract the DACL from inside the security descriptor. The live round
    // proved why this step exists: passing the descriptor base pointer as
    // the DACL makes SetNamedSecurityInfo interpret the descriptor header
    // as an ACL, producing incoherent access control that silently denied
    // even the write paths it meant to permit. A SECURITY_DESCRIPTOR is a
    // structured blob, never the DACL itself.
    let mut dacl_present = windows::core::BOOL(0);
    let mut dacl: *mut ACL = std::ptr::null_mut();
    let mut dacl_defaulted = windows::core::BOOL(0);
    unsafe {
        windows::Win32::Security::GetSecurityDescriptorDacl(
            descriptor,
            &mut dacl_present,
            &mut dacl,
            &mut dacl_defaulted,
        )
        .map_err(|error| format!("state directory DACL extraction: {error}"))?;
    }
    if dacl_present.as_bool() == false || dacl.is_null() {
        unsafe {
            let _ = windows::Win32::Foundation::LocalFree(Some(
                windows::Win32::Foundation::HLOCAL(descriptor.0),
            ));
        }
        return Err("state directory SDDL produced no DACL".to_owned());
    }
    let path_wide: Vec<u16> = dir
        .as_os_str()
        .to_string_lossy()
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let result = unsafe {
        SetNamedSecurityInfoW(
            PCWSTR::from_raw(path_wide.as_ptr()),
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
            None,
            None,
            Some(dacl as *const ACL),
            None,
        )
    };
    unsafe {
        let _ = windows::Win32::Foundation::LocalFree(Some(
            windows::Win32::Foundation::HLOCAL(descriptor.0),
        ));
    }
    if result.0 != 0 {
        return Err(format!(
            "SetNamedSecurityInfoW on {} failed with win32 error {}",
            dir.display(),
            result.0
        ));
    }

    // Read-back verification, same philosophy as hardware writes: the
    // effective descriptor is re-read and re-converted, and must round-trip
    // to exactly the intended SDDL. Applying access control without
    // verification is how the descriptor-base-as-DACL defect survived every
    // synthetic test - they never exercised a real object.
    let applied = unsafe {
        let mut security_descriptor = PSECURITY_DESCRIPTOR(std::ptr::null_mut());
        let status = windows::Win32::Security::Authorization::GetNamedSecurityInfoW(
            PCWSTR::from_raw(path_wide.as_ptr()),
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION,
            None,
            None,
            None,
            None,
            &mut security_descriptor,
        );
        if status.0 != 0 {
            return Err(format!(
                "GetNamedSecurityInfoW verification on {} failed with win32 error {}",
                dir.display(),
                status.0
            ));
        }
        let mut sddl_out = windows::core::PWSTR::null();
        let converted = windows::Win32::Security::Authorization::ConvertSecurityDescriptorToStringSecurityDescriptorW(
            security_descriptor,
            SDDL_REVISION_1,
            DACL_SECURITY_INFORMATION,
            &mut sddl_out,
            None,
        );
        let text = if converted.is_ok() && !sddl_out.is_null() {
            let value = sddl_out.to_string().unwrap_or_default();
            let _ = windows::Win32::Foundation::LocalFree(Some(
                windows::Win32::Foundation::HLOCAL(sddl_out.0 as *mut _),
            ));
            value
        } else {
            String::new()
        };
        let _ = windows::Win32::Foundation::LocalFree(Some(
            windows::Win32::Foundation::HLOCAL(security_descriptor.0),
        ));
        text
    };
    // Generic rights aliases do not survive round-tripping: application
    // maps GRGX through the file-object generic mapping and the read-back
    // shows the resulting numeric mask 0x1200a9 (FILE_GENERIC_READ |
    // FILE_GENERIC_EXECUTE). Verification therefore checks the object-local
    // semantic form of each ACE, not the source spelling.
    let lowered = applied.to_lowercase();
    for ace in ["(a;oici;fa;;;sy)", "(a;oici;fa;;;ba)"] {
        if !lowered.contains(ace) {
            return Err(format!(
                "state directory DACL verification failed: applied descriptor '{applied}' lacks intended ACE {ace}"
            ));
        }
    }
    // Windows canonically splits an inheritable generic-rights ACE into
    // two: a direct-object ACE carrying the object-mapped numeric mask and
    // an inherit-only propagation ACE carrying the unmapped generic rights
    // (children map them per their own object type). Both halves of the
    // split must be present for the design to be what it claims.
    let has_direct_au = lowered.contains("(a;;0x1200a9;;;au)");
    let has_inherited_au = lowered.contains("(a;oiciio;gxgr;;;au)")
        || lowered.contains("(a;oiciio;grgx;;;au)");
    if !has_direct_au || !has_inherited_au {
        return Err(format!(
            "state directory DACL verification failed: applied descriptor '{applied}' lacks the authenticated-users split ACE pair (direct={has_direct_au} inherited={has_inherited_au})"
        ));
    }
    Ok(())
}

/// The production hardening boundary: create-if-needed, reject reparse-point
/// redirection before and after creation, require machine-trusted ownership,
/// then apply and verify the hardened DACL. Ownership is checked rather than
/// seized: silently taking or deleting a pre-created object would be both
/// destructive and race-prone, while refusing it is explicit and recoverable.
#[cfg(windows)]
pub(crate) fn harden_state_dir(dir: &std::path::Path) -> Result<(), String> {
    reject_state_reparse_chain(dir)?;
    std::fs::create_dir_all(dir)
        .map_err(|error| format!("create {}: {error}", dir.display()))?;
    reject_state_reparse_chain(dir)?;
    verify_trusted_state_owner(dir)?;
    apply_state_dacl_and_verify(dir)
}

#[cfg(not(windows))]
pub fn ensure_secure_hwstate_dir() -> Result<PathBuf, String> {
    // The hardware service is Windows-only; this fallback exists so shared
    // code compiles for the Linux design target and stays testable.
    let dir = hwstate_dir();
    std::fs::create_dir_all(&dir).map_err(|error| format!("create {}: {error}", dir.display()))?;
    Ok(dir)
}

/// Exact system boot time as a FILETIME integer via
/// NtQuerySystemInformation(SystemTimeOfDayInformation). Unlike the
/// GetTickCount64-derived estimate this is immune to wall-clock adjustments,
/// which matters because boot identity is written into recovery evidence.
#[cfg(windows)]
pub fn boot_filetime() -> Result<u64, String> {
    #[repr(C)]
    struct SystemTimeOfDayInformation {
        boot_time: u64,
        current_time: u64,
        time_zone_bias: i64,
        time_zone_id: u32,
        reserved: u32,
        boot_time_bias: u64,
        sleep_time_bias: u64,
    }

    #[link(name = "ntdll")]
    extern "system" {
        fn NtQuerySystemInformation(
            class: u32,
            info: *mut core::ffi::c_void,
            length: u32,
            returned: *mut u32,
        ) -> i32;
    }

    const SYSTEM_TIME_OF_DAY_INFORMATION: u32 = 3;
    let mut info = SystemTimeOfDayInformation {
        boot_time: 0,
        current_time: 0,
        time_zone_bias: 0,
        time_zone_id: 0,
        reserved: 0,
        boot_time_bias: 0,
        sleep_time_bias: 0,
    };
    let status = unsafe {
        NtQuerySystemInformation(
            SYSTEM_TIME_OF_DAY_INFORMATION,
            &mut info as *mut _ as *mut core::ffi::c_void,
            size_of::<SystemTimeOfDayInformation>() as u32,
            std::ptr::null_mut(),
        )
    };
    if status != 0 {
        return Err(format!(
            "NtQuerySystemInformation(TimeOfDay) failed with NTSTATUS 0x{status:08X}"
        ));
    }
    if info.boot_time == 0 {
        return Err("NtQuerySystemInformation(TimeOfDay) returned a zero boot time".to_owned());
    }
    Ok(info.boot_time)
}

#[cfg(not(windows))]
pub fn boot_filetime() -> Result<u64, String> {
    Err("boot identity is implemented for the Windows service host only".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;


    #[test]
    fn baseline_roundtrip_preserves_exact_raw_values() {
        let record = RaplBaseline::new(1_798_000_000_000, 0x00DD80A0_00428140, 0x000A0E03, true);
        let payload = serde_json::to_vec(&record).unwrap();
        let parsed: RaplBaseline = serde_json::from_slice(&payload).unwrap();
        assert_eq!(parsed, record);
        assert!(parsed.note.contains("ThrottleStop"));
    }

    #[test]
    fn version_mismatch_is_rejected_not_reinterpreted() {
        let json = br#"{"version":99,"captured_unix_ms":0,"power_limit_raw":0,"rapl_unit_raw":0,"throttlestop_observed":false,"note":"x"}"#;
        let path = Path::new("rapl-baseline.json");
        assert!(matches!(
            parse_baseline(json, path),
            Err(HwStateError::Version {
                expected: 1,
                actual: 99
            })
        ));
    }

    #[test]
    fn unknown_fields_are_rejected() {
        let json = br#"{"version":1,"captured_unix_ms":0,"power_limit_raw":0,"rapl_unit_raw":0,"throttlestop_observed":false,"note":"x","extra":1}"#;
        let path = Path::new("rapl-baseline.json");
        assert!(matches!(
            parse_baseline(json, path),
            Err(HwStateError::Malformed { .. })
        ));
    }

    /// Regression test for the live-round defect: `RX` is not a valid SDDL
    /// rights keyword and made ConvertStringSecurityDescriptorToSecurityDescriptor
    /// fail with ERROR_INVALID_ACL, which silently disabled ALL hardware write
    /// paths behind the fail-closed state-directory gate. The SDDL strings used
    /// for the state directory and the pipe must convert through the real Win32
    /// API — string-shape tests cannot catch invalid keyword aliases.
    #[cfg(windows)]
    #[test]
    fn state_dir_and_pipe_sddl_convert_through_win32() {
        use windows::Win32::Security::Authorization::{
            ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
        };
        use windows::core::PCWSTR;

        for sddl in [
            super::STATE_DIR_SDDL,
            crate::hwservice::PIPE_SDDL,
        ] {
            let wide: Vec<u16> = sddl.encode_utf16().chain(std::iter::once(0)).collect();
            let mut descriptor = windows::Win32::Security::PSECURITY_DESCRIPTOR(
                std::ptr::null_mut(),
            );
            let converted = unsafe {
                ConvertStringSecurityDescriptorToSecurityDescriptorW(
                    PCWSTR::from_raw(wide.as_ptr()),
                    SDDL_REVISION_1,
                    &mut descriptor,
                    None,
                )
            };
            assert!(
                converted.is_ok(),
                "SDDL must convert through the Win32 API: {sddl}"
            );
            if converted.is_ok() && !descriptor.0.is_null() {
                unsafe {
                    let _ = windows::Win32::Foundation::LocalFree(Some(
                        windows::Win32::Foundation::HLOCAL(descriptor.0),
                    ));
                }
            }
        }
    }

    /// Regression test for the live-round defect where the security
    /// descriptor base pointer was passed as the DACL: application silently
    /// produced incoherent access control and every write failed with
    /// access denied. Only a real filesystem object surfaces this class.
    /// The test intentionally exercises the DACL half directly: full
    /// production hardening correctly refuses user-owned temporary input.
    #[cfg(windows)]
    #[test]
    fn harden_state_dir_roundtrips_on_real_object() {
        let dir = std::env::temp_dir().join("power-mode-hwstate-harden-test");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        super::apply_state_dacl_and_verify(&dir)
            .expect("hardening must succeed with valid SDDL and correct DACL extraction");
        // Service restart re-application must be idempotent.
        super::apply_state_dacl_and_verify(&dir).expect("re-application must be idempotent");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(windows)]
    #[test]
    fn trusted_owner_well_known_sids_are_valid_and_distinct() {
        use windows::Win32::Security::{WinBuiltinAdministratorsSid, WinLocalSystemSid, PSID};

        let mut system = super::well_known_sid_bytes(WinLocalSystemSid).unwrap();
        let administrators = super::well_known_sid_bytes(WinBuiltinAdministratorsSid).unwrap();
        assert_ne!(system, administrators);
        assert!(system.len() >= 8);
        assert!(administrators.len() >= 8);
        assert!(super::sid_matches_bytes(
            PSID(system.as_mut_ptr() as *mut core::ffi::c_void),
            &system
        ));
        assert!(!super::sid_matches_bytes(
            PSID(system.as_mut_ptr() as *mut core::ffi::c_void),
            &administrators
        ));
    }

    #[cfg(windows)]
    #[test]
    fn harden_state_dir_rejects_junction_input() {
        let base = std::env::temp_dir().join(format!(
            "power-mode-hwstate-junction-test-{}",
            std::process::id()
        ));
        let target = base.join("target");
        let link = base.join("link");
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&target).unwrap();
        let status = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(&link)
            .arg(&target)
            .status()
            .expect("spawn cmd for junction creation");
        assert!(status.success(), "test requires unprivileged junction creation");
        let error = super::harden_state_dir(&link).unwrap_err();
        assert!(error.contains("reparse point"), "unexpected error: {error}");
        std::fs::remove_dir(&link).expect("remove junction itself");
        assert!(target.is_dir(), "junction cleanup must not delete its target");
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn absent_baseline_is_none_not_error() {
        let dir = std::env::temp_dir().join("power-mode-hwstate-test-absent");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(load_rapl_baseline(&dir).unwrap(), None);
    }

    #[test]
    fn store_then_load_roundtrips_through_atomic_write() {
        let dir = std::env::temp_dir().join("power-mode-hwstate-test-roundtrip");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let record = RaplBaseline::new(42, 0x1234, 0x5678, false);
        store_rapl_baseline(&dir, &record).unwrap();
        // No temporary file may survive a completed atomic write.
        assert!(!crate::fsatomic::atomic_temp_path(&dir.join(RAPL_BASELINE_FILE)).exists());
        let loaded = load_rapl_baseline(&dir).unwrap().unwrap();
        assert_eq!(loaded, record);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
