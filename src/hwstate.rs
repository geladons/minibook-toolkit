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
pub const MAX_RECORD_BYTES: u64 = 64 * 1024;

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
    use std::io::Write;

    let tmp = path.with_extension("json.tmp");
    {
        let mut file = std::fs::File::create(&tmp)?;
        file.write_all(payload)?;
        file.sync_data()?;
    }
    // On this Windows build std::fs::rename uses MoveFileExW with replacement
    // semantics (validated by the config-layer regression tests); on Unix it
    // is naturally atomic within one filesystem.
    std::fs::rename(&tmp, path)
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
    let root = std::env::var_os("PROGRAMDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\ProgramData"));
    root.join("power-mode").join(HWSTATE_DIR_NAME)
}

/// Create the state directory if needed and (on Windows) harden its DACL.
/// The hardened descriptor is a protected DACL: SYSTEM and Builtin
/// Administrators full control, Authenticated Users read/execute, nothing
/// inherited, nobody else. Errors are surfaced, never ignored silently —
/// running with a weakly protected state directory is exactly the kind of
/// degradation that must remain visible.
#[cfg(windows)]
pub fn ensure_secure_hwstate_dir() -> Result<PathBuf, String> {
    use windows::Win32::Security::Authorization::{
        ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
        SetNamedSecurityInfoW, SE_FILE_OBJECT,
    };
    use windows::Win32::Security::{
        ACL, DACL_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR,
        PROTECTED_DACL_SECURITY_INFORMATION,
    };
    use windows::core::PCWSTR;

    let dir = hwstate_dir();
    std::fs::create_dir_all(&dir)
        .map_err(|error| format!("create {}: {error}", dir.display()))?;

    const SDDL: &str = "D:P(A;;FA;;;SY)(A;;FA;;;BA)(A;;RX;;;AU)";
    let wide: Vec<u16> = SDDL.encode_utf16().chain(std::iter::once(0)).collect();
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
            Some(descriptor.0 as *const ACL),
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
    Ok(dir)
}

#[cfg(not(windows))]
pub fn ensure_secure_hwstate_dir() -> Result<PathBuf, String> {
    // The hardware service is Windows-only; this fallback exists so shared
    // code compiles for the Linux design target and stays testable.
    let dir = hwstate_dir();
    std::fs::create_dir_all(&dir).map_err(|error| format!("create {}: {error}", dir.display()))?;
    Ok(dir)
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
        assert!(!dir.join("rapl-baseline.json.tmp").exists());
        let loaded = load_rapl_baseline(&dir).unwrap().unwrap();
        assert_eq!(loaded, record);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
