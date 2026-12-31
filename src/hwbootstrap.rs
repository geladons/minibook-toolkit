//! Verified bootstrap of the external PawnIO prerequisites.
//!
//! The application installer deliberately does not redistribute the PawnIO
//! driver or upstream-signed modules. When the user explicitly deploys the
//! hardware service, this module downloads two pinned upstream artifacts in
//! the unprivileged UI process, verifies their SHA-256 before use, extracts
//! only three whitelisted module-archive members, and hands a staging
//! directory to one elevated helper invocation.
//!
//! The elevated half treats that directory as hostile input even though the
//! same user created it: every payload is hash-validated into memory, the
//! installer and modules are written only beneath the hardened
//! `%ProgramData%\minibook-toolkit` tree, final copies are rehashed, and an
//! already-present PawnIO driver is never upgraded, downgraded, repaired or
//! uninstalled. Wrong-version/disabled driver states are terminal honest
//! errors, not silent mutation.

use serde::{Deserialize, Serialize};
#[cfg(any(windows, test))]
use sha2::{Digest, Sha256};
use std::fmt;
#[cfg(any(windows, test))]
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

pub const PAWNIO_SERVICE_NAME: &str = "PawnIO";
pub const PAWNIO_INSTALLER_FILE_NAME: &str = "PawnIO_setup.exe";
pub const PAWNIO_INSTALLER_URL: &str =
    "https://github.com/namazso/PawnIO.Setup/releases/download/2.2.0/PawnIO_setup.exe";
pub const PAWNIO_INSTALLER_SHA256: &str =
    "1f519a22e47187f70a1379a48ca604981c4fcf694f4e65b734aaa74a9fba3032";
pub const PAWNIO_INSTALLER_MAX_BYTES: u64 = 32 * 1024 * 1024;

pub const MODULES_ARCHIVE_FILE_NAME: &str = "release_0_2_12.zip";
pub const MODULES_ARCHIVE_URL: &str =
    "https://github.com/namazso/PawnIO.Modules/releases/download/0.2.12/release_0_2_12.zip";
pub const MODULES_ARCHIVE_SHA256: &str =
    "09698897ce19b92f1043a2e322cfcf0b1fe823e0b576971b178a65244fb0af9d";
pub const MODULES_ARCHIVE_MAX_BYTES: u64 = 1024 * 1024;

pub const UPSTREAM_COPYING_FILE_NAME: &str = "COPYING";
pub const UPSTREAM_COPYING_SHA256: &str =
    "1e7e6bae5a5bde32f1ae5a7c37a082d1ab03cf89354f7f936ac40be9e39a6531";
pub const MODULES_DIR_NAME: &str = "modules";
pub const BOOTSTRAP_RESULT_FILE_NAME: &str = "bootstrap-result.json";
pub const BOOTSTRAP_RESULT_VERSION: u32 = 1;
#[cfg(any(windows, test))]
const MAX_RESULT_BYTES: u64 = 64 * 1024;
#[cfg(any(windows, test))]
const MAX_RESULT_DETAIL_CHARS: usize = 3_000;
#[cfg(any(windows, test))]
const ERROR_SERVICE_DOES_NOT_EXIST: i32 = 1060;

/// Coarse bootstrap progress. Most stages are unprivileged preparation;
/// `ElevatedProvisioning` is the final waiting state because installer and
/// service-control work intentionally expose no meaningful percentage.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BootstrapProgress {
    CheckingExisting,
    DownloadingInstaller { done: u64, total: Option<u64> },
    DownloadingModulesArchive { done: u64, total: Option<u64> },
    ExtractingModules,
    ValidatingStaging,
    ElevatedProvisioning,
}

impl fmt::Display for BootstrapProgress {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::CheckingExisting => f.write_str("checking existing prerequisites"),
            Self::DownloadingInstaller { done, total } => {
                write!(f, "downloading PawnIO installer ({done} bytes of {total:?})")
            }
            Self::DownloadingModulesArchive { done, total } => {
                write!(f, "downloading signed modules archive ({done} bytes of {total:?})")
            }
            Self::ExtractingModules => f.write_str("extracting whitelisted signed modules"),
            Self::ValidatingStaging => f.write_str("validating staged payload hashes"),
            Self::ElevatedProvisioning => {
                f.write_str("waiting for elevated prerequisite provisioning")
            }
        }
    }
}

/// Terminal evidence written by the elevated helper into the hardened
/// machine-wide state root. The nonce token prevents a stale result from a
/// previous operation being mistaken for this one. This file is UI evidence,
/// not a security boundary: completion is independently verified through
/// SCM state, final module hashes and an IPC roundtrip.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BootstrapResult {
    pub version: u32,
    pub token: String,
    pub ok: bool,
    pub detail: String,
    pub finished_unix_ms: i64,
}

impl BootstrapResult {
    #[cfg(any(windows, test))]
    fn new(token: &str, result: &Result<String, String>) -> Self {
        let detail = match result {
            Ok(detail) => detail.clone(),
            Err(error) => error.clone(),
        };
        Self {
            version: BOOTSTRAP_RESULT_VERSION,
            token: token.to_owned(),
            ok: result.is_ok(),
            detail: truncate_chars(&detail, MAX_RESULT_DETAIL_CHARS),
            finished_unix_ms: unix_ms_now(),
        }
    }
}

#[cfg(any(windows, test))]
fn unix_ms_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis() as i64)
        .unwrap_or(0)
}

#[cfg(any(windows, test))]
fn truncate_chars(text: &str, limit: usize) -> String {
    if text.chars().count() <= limit {
        return text.to_owned();
    }
    text.chars().take(limit).collect()
}

/// Unique-enough operation nonce without adding a randomness dependency.
/// It is not a secret: command lines are visible to the same user. Its only
/// job is preventing stale result files from satisfying a newer operation.
pub fn new_bootstrap_token() -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    format!("{}-{nanos}", std::process::id())
}

#[cfg(any(windows, test))]
fn valid_bootstrap_token(token: &str) -> bool {
    (8..=96).contains(&token.len())
        && token
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
}

/// User-local staging directory. It is intentionally not hidden state: the
/// elevated helper never trusts its location or file metadata and validates
/// payload bytes by hash before using them.
pub fn bootstrap_staging_dir() -> PathBuf {
    std::env::temp_dir().join("minibook-toolkit-pawnio-bootstrap")
}

pub fn bootstrap_result_path() -> PathBuf {
    #[cfg(windows)]
    {
        return crate::hwservice::program_data_dir().join(BOOTSTRAP_RESULT_FILE_NAME);
    }
    #[cfg(not(windows))]
    {
        let root = std::env::var_os("PROGRAMDATA")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(r"C:\ProgramData"));
        root.join("minibook-toolkit")
            .join(BOOTSTRAP_RESULT_FILE_NAME)
    }
}

pub fn machine_modules_dir() -> PathBuf {
    #[cfg(windows)]
    {
        return crate::hwservice::program_data_dir().join(MODULES_DIR_NAME);
    }
    #[cfg(not(windows))]
    {
        let root = std::env::var_os("PROGRAMDATA")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(r"C:\ProgramData"));
        root.join("minibook-toolkit").join(MODULES_DIR_NAME)
    }
}

#[cfg(any(windows, test))]
fn sha256_file_hex(path: &Path) -> Result<String, String> {
    let mut file = std::fs::File::open(path)
        .map_err(|error| format!("open {}: {error}", path.display()))?;
    let mut hasher = Sha256::new();
    let mut buffer = [0_u8; 65_536];
    loop {
        let read = file
            .read(&mut buffer)
            .map_err(|error| format!("read {}: {error}", path.display()))?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    let digest = hasher.finalize();
    let mut out = String::with_capacity(64);
    for byte in digest {
        use std::fmt::Write;
        let _ = write!(out, "{byte:02x}");
    }
    Ok(out)
}

#[cfg(any(windows, test))]
fn hash_file_matches(path: &Path, expected_hex: &str) -> bool {
    sha256_file_hex(path)
        .map(|actual| actual.eq_ignore_ascii_case(expected_hex))
        .unwrap_or(false)
}

#[cfg(any(windows, test))]
fn read_file_bounded(path: &Path, maximum: u64) -> Result<Vec<u8>, String> {
    let metadata = std::fs::metadata(path)
        .map_err(|error| format!("inspect {}: {error}", path.display()))?;
    if !metadata.is_file() {
        return Err(format!("{} is not a regular file", path.display()));
    }
    if metadata.len() > maximum {
        return Err(format!(
            "{} is {} bytes, exceeding the fixed {maximum}-byte bound",
            path.display(),
            metadata.len()
        ));
    }
    let mut file = std::fs::File::open(path)
        .map_err(|error| format!("open {}: {error}", path.display()))?;
    let mut bytes = Vec::with_capacity(metadata.len() as usize);
    file.read_to_end(&mut bytes)
        .map_err(|error| format!("read {}: {error}", path.display()))?;
    if bytes.len() as u64 > maximum {
        return Err(format!(
            "{} grew past the fixed {maximum}-byte bound while being read",
            path.display()
        ));
    }
    Ok(bytes)
}

#[cfg(any(windows, test))]
fn temp_sibling(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path
        .file_name()
        .map(std::ffi::OsStr::to_os_string)
        .unwrap_or_default();
    name.push(suffix);
    path.with_file_name(name)
}

#[cfg(windows)]
fn is_reparse_point(path: &Path) -> Result<bool, String> {
    use std::os::windows::fs::MetadataExt;
    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
    let metadata = std::fs::symlink_metadata(path)
        .map_err(|error| format!("inspect reparse attributes of {}: {error}", path.display()))?;
    Ok(metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0)
}

#[cfg(all(not(windows), test))]
fn is_reparse_point(path: &Path) -> Result<bool, String> {
    let metadata = std::fs::symlink_metadata(path)
        .map_err(|error| format!("inspect link attributes of {}: {error}", path.display()))?;
    Ok(metadata.file_type().is_symlink())
}

#[cfg(any(windows, test))]
fn normalized_path_text(path: &Path) -> String {
    path.as_os_str()
        .to_string_lossy()
        .replace('/', "\\")
        .trim_end_matches('\\')
        .to_ascii_lowercase()
}

#[cfg(any(windows, test))]
fn path_within_case_insensitive(path: &Path, root: &Path) -> bool {
    let path = normalized_path_text(path);
    let root = normalized_path_text(root);
    path == root || path.starts_with(&format!("{root}\\"))
}

#[cfg(any(windows, test))]
fn reject_reparse_chain(path: &Path) -> Result<(), String> {
    for ancestor in path.ancestors() {
        if is_reparse_point(ancestor)? {
            return Err(format!(
                "staging path component {} is a reparse point/symlink; refusing it as elevated input",
                ancestor.display()
            ));
        }
    }
    Ok(())
}

/// Validate the shape of the user-controlled staging directory before any
/// elevated use. This is a hygiene boundary, not the integrity boundary: the
/// hash-pinned bytes are the integrity boundary.
#[cfg(any(windows, test))]
pub(crate) fn validate_staging_path(staging: &Path) -> Result<(), String> {
    if !staging.is_absolute() {
        return Err(format!(
            "staging path {} is not absolute",
            staging.display()
        ));
    }
    let text = staging.as_os_str().to_string_lossy();
    if text.contains('"') {
        return Err(format!(
            "staging path {} contains a quote",
            staging.display()
        ));
    }
    if text.starts_with(r"\\") {
        return Err(format!(
            "staging path {} is a UNC/verbatim path; refusing it",
            staging.display()
        ));
    }
    let metadata = std::fs::metadata(staging)
        .map_err(|error| format!("inspect staging directory {}: {error}", staging.display()))?;
    if !metadata.is_dir() {
        return Err(format!(
            "staging path {} is not a directory",
            staging.display()
        ));
    }
    let state_root = bootstrap_result_path()
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from(r"C:\ProgramData\minibook-toolkit"));
    if path_within_case_insensitive(staging, &state_root) {
        return Err(format!(
            "staging path {} is inside the hardened machine state root; refusing ambiguous input",
            staging.display()
        ));
    }
    reject_reparse_chain(staging)
}

#[cfg(any(windows, test))]
fn validate_payload_link_shape(path: &Path) -> Result<(), String> {
    reject_reparse_chain(path)?;
    let metadata = std::fs::symlink_metadata(path)
        .map_err(|error| format!("inspect staged payload {}: {error}", path.display()))?;
    if !metadata.file_type().is_file() {
        return Err(format!(
            "staged payload {} is not a regular file",
            path.display()
        ));
    }
    Ok(())
}

#[cfg(any(windows, test))]
fn validate_installer_blob(bytes: &[u8]) -> Result<(), String> {
    if bytes.len() as u64 > PAWNIO_INSTALLER_MAX_BYTES {
        return Err(format!(
            "PawnIO installer is {} bytes, exceeding the fixed {}-byte bound",
            bytes.len(),
            PAWNIO_INSTALLER_MAX_BYTES
        ));
    }
    let actual = crate::pawnio::sha256_hex(bytes);
    if !actual.eq_ignore_ascii_case(PAWNIO_INSTALLER_SHA256) {
        return Err(format!(
            "PawnIO installer SHA-256 mismatch: expected {PAWNIO_INSTALLER_SHA256}, got {actual}"
        ));
    }
    Ok(())
}

#[cfg(any(windows, test))]
fn validate_copying_blob(bytes: &[u8]) -> Result<(), String> {
    if bytes.len() as u64 > crate::pawnio::MAX_MODULE_BLOB_BYTES {
        return Err(format!(
            "upstream COPYING notice is {} bytes, exceeding the fixed bound",
            bytes.len()
        ));
    }
    let actual = crate::pawnio::sha256_hex(bytes);
    if !actual.eq_ignore_ascii_case(UPSTREAM_COPYING_SHA256) {
        return Err(format!(
            "upstream COPYING SHA-256 mismatch: expected {UPSTREAM_COPYING_SHA256}, got {actual}"
        ));
    }
    Ok(())
}

#[cfg(any(windows, test))]
#[derive(Debug)]
pub(crate) struct StagedPayloads {
    pub installer: Option<Vec<u8>>,
    pub intel_msr: Vec<u8>,
    pub lpc_acpi_ec: Vec<u8>,
    pub copying: Vec<u8>,
}

/// Read every needed payload exactly once into memory and validate it there.
/// The elevated path never re-opens these user-controlled files afterwards,
/// so post-validation replacement races are irrelevant by construction.
#[cfg(any(windows, test))]
pub(crate) fn read_validated_payloads(
    staging: &Path,
    require_installer: bool,
) -> Result<StagedPayloads, String> {
    validate_staging_path(staging)?;

    let installer_path = staging.join(PAWNIO_INSTALLER_FILE_NAME);
    let installer_present = std::fs::symlink_metadata(&installer_path).is_ok();
    let installer = if installer_present {
        validate_payload_link_shape(&installer_path)?;
        let bytes = read_file_bounded(&installer_path, PAWNIO_INSTALLER_MAX_BYTES)?;
        validate_installer_blob(&bytes)?;
        Some(bytes)
    } else if require_installer {
        return Err(format!(
            "PawnIO driver service is absent but required installer {} is missing or invalid in staging",
            installer_path.display()
        ));
    } else {
        None
    };

    let intel_path = staging.join(crate::pawnio::INTEL_MSR_MODULE.file_name);
    validate_payload_link_shape(&intel_path)?;
    let intel_msr = crate::pawnio::read_validated_module(staging, crate::pawnio::INTEL_MSR_MODULE)
        .map_err(|error| error.to_string())?;

    let ec_path = staging.join(crate::pawnio::LPC_ACPI_EC_MODULE.file_name);
    validate_payload_link_shape(&ec_path)?;
    let lpc_acpi_ec = crate::pawnio::read_validated_module(staging, crate::pawnio::LPC_ACPI_EC_MODULE)
        .map_err(|error| error.to_string())?;

    let copying_path = staging.join(UPSTREAM_COPYING_FILE_NAME);
    validate_payload_link_shape(&copying_path)?;
    let copying = read_file_bounded(&copying_path, crate::pawnio::MAX_MODULE_BLOB_BYTES)?;
    validate_copying_blob(&copying)?;

    Ok(StagedPayloads {
        installer,
        intel_msr,
        lpc_acpi_ec,
        copying,
    })
}

#[cfg(windows)]
fn system_tar_path() -> Result<PathBuf, String> {
    Ok(crate::process::system32_dir()?.join("tar.exe"))
}

#[cfg(windows)]
fn run_process_bounded(
    command: &mut std::process::Command,
    timeout: std::time::Duration,
    label: &str,
) -> Result<i32, String> {
    crate::process::hide_console_window(command);
    command
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    let mut child = command
        .spawn()
        .map_err(|error| format!("spawn {label}: {error}"))?;
    let started = std::time::Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return Ok(status.code().unwrap_or(-1)),
            Ok(None) => {}
            Err(error) => return Err(format!("wait for {label}: {error}")),
        }
        if started.elapsed() >= timeout {
            let _ = child.kill();
            let _ = child.wait();
            return Err(format!(
                "{label} did not finish within {} s and was terminated",
                timeout.as_secs()
            ));
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
}

#[cfg(windows)]
fn ensure_download(
    session: &crate::driverfetch::transport::Session,
    url: &str,
    destination: &Path,
    expected_sha256: &str,
    maximum_bytes: u64,
    mut progress: impl FnMut(u64, Option<u64>),
) -> Result<bool, String> {
    if destination.exists() {
        if hash_file_matches(destination, expected_sha256) {
            return Ok(false);
        }
        std::fs::remove_file(destination).map_err(|error| {
            format!(
                "remove stale hash-mismatched download {}: {error}",
                destination.display()
            )
        })?;
    }
    if let Some(parent) = destination.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| format!("create {}: {error}", parent.display()))?;
    }
    let temporary = temp_sibling(destination, ".part");
    if temporary.exists() {
        let _ = std::fs::remove_file(&temporary);
    }
    let mut file = std::fs::File::create(&temporary)
        .map_err(|error| format!("create {}: {error}", temporary.display()))?;
    let mut done = 0_u64;
    let total = {
        let result = session.get_streaming(url, |chunk| {
            use std::io::Write;
            done += chunk.len() as u64;
            if done > maximum_bytes {
                return Err(format!(
                    "download exceeded the fixed {maximum_bytes}-byte bound"
                ));
            }
            file.write_all(chunk)
                .map_err(|error| format!("write download {}: {error}", temporary.display()))?;
            progress(done, None);
            Ok(())
        });
        match result {
            Ok(total) => total,
            Err(error) => {
                drop(file);
                let _ = std::fs::remove_file(&temporary);
                return Err(format!(
                    "download {url}: {error}; manual fallback: place the exact pinned file at {} and deploy again",
                    destination.display()
                ));
            }
        }
    };
    drop(file);
    progress(done, total);
    if let Some(total) = total {
        if done != total {
            let _ = std::fs::remove_file(&temporary);
            return Err(format!(
                "download truncated: received {done} of {total} bytes"
            ));
        }
    }
    if !hash_file_matches(&temporary, expected_sha256) {
        let actual = sha256_file_hex(&temporary).unwrap_or_else(|_| "<unreadable>".to_owned());
        let _ = std::fs::remove_file(&temporary);
        return Err(format!(
            "downloaded artifact SHA-256 mismatch: expected {expected_sha256}, got {actual}; file deleted"
        ));
    }
    std::fs::rename(&temporary, destination).map_err(|error| {
        format!(
            "move completed download {} -> {}: {error}",
            temporary.display(),
            destination.display()
        )
    })?;
    Ok(true)
}

#[cfg(windows)]
fn copy_validated_extracted_modules(staging: &Path, extract_dir: &Path) -> Result<(), String> {
    let intel = crate::pawnio::read_validated_module(extract_dir, crate::pawnio::INTEL_MSR_MODULE)
        .map_err(|error| error.to_string())?;
    let ec = crate::pawnio::read_validated_module(extract_dir, crate::pawnio::LPC_ACPI_EC_MODULE)
        .map_err(|error| error.to_string())?;
    let copying_path = extract_dir.join(UPSTREAM_COPYING_FILE_NAME);
    let copying = read_file_bounded(&copying_path, crate::pawnio::MAX_MODULE_BLOB_BYTES)?;
    validate_copying_blob(&copying)?;

    crate::fsatomic::write_file_atomic(
        &staging.join(crate::pawnio::INTEL_MSR_MODULE.file_name),
        &intel,
    )?;
    crate::fsatomic::write_file_atomic(
        &staging.join(crate::pawnio::LPC_ACPI_EC_MODULE.file_name),
        &ec,
    )?;
    crate::fsatomic::write_file_atomic(&staging.join(UPSTREAM_COPYING_FILE_NAME), &copying)?;
    Ok(())
}

#[cfg(windows)]
fn extract_module_archive(staging: &Path) -> Result<(), String> {
    let archive = staging.join(MODULES_ARCHIVE_FILE_NAME);
    let extract_dir = staging.join(".extract-new");
    if extract_dir.exists() {
        std::fs::remove_dir_all(&extract_dir).map_err(|error| {
            format!(
                "remove stale extraction scratch {}: {error}",
                extract_dir.display()
            )
        })?;
    }
    std::fs::create_dir_all(&extract_dir)
        .map_err(|error| format!("create {}: {error}", extract_dir.display()))?;

    let tar = system_tar_path()?;
    if !tar.is_file() {
        return Err(format!(
            "system tar.exe was not found at {}; cannot extract the verified archive safely",
            tar.display()
        ));
    }
    let mut command = std::process::Command::new(&tar);
    command
        .arg("-xf")
        .arg(&archive)
        .arg("-C")
        .arg(&extract_dir)
        .arg(crate::pawnio::INTEL_MSR_MODULE.file_name)
        .arg(crate::pawnio::LPC_ACPI_EC_MODULE.file_name)
        .arg(UPSTREAM_COPYING_FILE_NAME);
    let result = run_process_bounded(
        &mut command,
        std::time::Duration::from_secs(15),
        "system tar extraction of the verified modules archive",
    );
    match result {
        Ok(0) => {}
        Ok(code) => {
            let _ = std::fs::remove_dir_all(&extract_dir);
            return Err(format!(
                "system tar extraction failed with exit code {code}"
            ));
        }
        Err(error) => {
            let _ = std::fs::remove_dir_all(&extract_dir);
            return Err(error);
        }
    }

    let copy_result = copy_validated_extracted_modules(staging, &extract_dir);
    let _ = std::fs::remove_dir_all(&extract_dir);
    copy_result
}

#[cfg(windows)]
fn open_pawnio_service(
    access: windows_service::service::ServiceAccess,
) -> Result<Option<windows_service::service::Service>, String> {
    use windows_service::service_manager::{ServiceManager, ServiceManagerAccess};

    let manager = ServiceManager::local_computer(None::<&str>, ServiceManagerAccess::CONNECT)
        .map_err(|error| format!("open service control manager: {error}"))?;
    match manager.open_service(PAWNIO_SERVICE_NAME, access) {
        Ok(service) => Ok(Some(service)),
        Err(windows_service::Error::Winapi(error))
            if error.raw_os_error() == Some(ERROR_SERVICE_DOES_NOT_EXIST) =>
        {
            Ok(None)
        }
        Err(error) => Err(format!("open {PAWNIO_SERVICE_NAME} service: {error}")),
    }
}

#[cfg(windows)]
pub fn pawnio_service_presence() -> Result<bool, String> {
    use windows_service::service::ServiceAccess;
    Ok(open_pawnio_service(ServiceAccess::QUERY_STATUS)?.is_some())
}

#[cfg(not(windows))]
pub fn pawnio_service_presence() -> Result<bool, String> {
    Err("PawnIO is unsupported on this platform".to_owned())
}

/// Download, extract and validate everything that can be prepared without
/// elevation. Network access happens only here and only as a consequence of
/// the user's explicit deploy click — never inside the SYSTEM service.
#[cfg(windows)]
pub fn prepare_bootstrap(
    mut progress: impl FnMut(BootstrapProgress),
) -> Result<PathBuf, String> {
    progress(BootstrapProgress::CheckingExisting);
    let staging = bootstrap_staging_dir();
    validate_bootstrap_staging_destination(&staging)?;
    std::fs::create_dir_all(&staging)
        .map_err(|error| format!("create staging directory {}: {error}", staging.display()))?;

    let driver_present = pawnio_service_presence()?;
    let session = crate::driverfetch::transport::Session::new()?;

    let installer = staging.join(PAWNIO_INSTALLER_FILE_NAME);
    if driver_present {
        // A hash-mismatched stale installer would be suspicious input to the
        // elevated helper even when unused. Exact copies may remain as cache.
        if installer.exists() && !hash_file_matches(&installer, PAWNIO_INSTALLER_SHA256) {
            std::fs::remove_file(&installer).map_err(|error| {
                format!(
                    "remove stale hash-mismatched installer {}: {error}",
                    installer.display()
                )
            })?;
        }
    } else {
        ensure_download(
            &session,
            PAWNIO_INSTALLER_URL,
            &installer,
            PAWNIO_INSTALLER_SHA256,
            PAWNIO_INSTALLER_MAX_BYTES,
            |done, total| {
                progress(BootstrapProgress::DownloadingInstaller { done, total });
            },
        )?;
    }

    let archive = staging.join(MODULES_ARCHIVE_FILE_NAME);
    ensure_download(
        &session,
        MODULES_ARCHIVE_URL,
        &archive,
        MODULES_ARCHIVE_SHA256,
        MODULES_ARCHIVE_MAX_BYTES,
        |done, total| {
            progress(BootstrapProgress::DownloadingModulesArchive { done, total });
        },
    )?;

    progress(BootstrapProgress::ExtractingModules);
    extract_module_archive(&staging)?;

    progress(BootstrapProgress::ValidatingStaging);
    let _ = read_validated_payloads(&staging, !driver_present)?;
    Ok(staging)
}

#[cfg(not(windows))]
pub fn prepare_bootstrap(
    _progress: impl FnMut(BootstrapProgress),
) -> Result<PathBuf, String> {
    Err("PawnIO bootstrap is unsupported on this platform".to_owned())
}

#[cfg(windows)]
fn validate_bootstrap_staging_destination(staging: &Path) -> Result<(), String> {
    if !staging.is_absolute() {
        return Err(format!(
            "bootstrap staging destination {} is not absolute",
            staging.display()
        ));
    }
    if staging.as_os_str().to_string_lossy().contains('"') {
        return Err(format!(
            "bootstrap staging destination {} contains a quote",
            staging.display()
        ));
    }
    Ok(())
}

#[cfg(windows)]
fn wait_for_pawnio_service_presence(timeout: std::time::Duration) -> Result<(), String> {
    let started = std::time::Instant::now();
    loop {
        if pawnio_service_presence()? {
            return Ok(());
        }
        if started.elapsed() >= timeout {
            return Err(format!(
                "{PAWNIO_SERVICE_NAME} service did not appear within {} s after installer success",
                timeout.as_secs()
            ));
        }
        std::thread::sleep(std::time::Duration::from_millis(250));
    }
}

#[cfg(windows)]
fn ensure_pawnio_running() -> Result<(), String> {
    use windows_service::service::{ServiceAccess, ServiceStartType, ServiceState};

    let access = ServiceAccess::QUERY_STATUS | ServiceAccess::QUERY_CONFIG | ServiceAccess::START;
    let service = open_pawnio_service(access)?
        .ok_or_else(|| format!("{PAWNIO_SERVICE_NAME} service is absent"))?;
    let config = service
        .query_config()
        .map_err(|error| format!("query {PAWNIO_SERVICE_NAME} service configuration: {error}"))?;
    if config.start_type == ServiceStartType::Disabled {
        return Err(format!(
            "{PAWNIO_SERVICE_NAME} driver service is present but disabled; refusing silent repair — enable it explicitly or reinstall PawnIO"
        ));
    }
    let started = std::time::Instant::now();
    let mut start_requested = false;
    loop {
        let status = service
            .query_status()
            .map_err(|error| format!("query {PAWNIO_SERVICE_NAME} service status: {error}"))?;
        if status.current_state == ServiceState::Running {
            return Ok(());
        }
        if !start_requested && status.current_state != ServiceState::StartPending {
            service
                .start::<&str>(&[])
                .map_err(|error| format!("start {PAWNIO_SERVICE_NAME} driver service: {error}"))?;
            start_requested = true;
        }
        if started.elapsed() >= std::time::Duration::from_secs(15) {
            return Err(format!(
                "{PAWNIO_SERVICE_NAME} driver service did not reach running state within 15 s (last state {:?})",
                status.current_state
            ));
        }
        std::thread::sleep(std::time::Duration::from_millis(250));
    }
}

#[cfg(windows)]
fn verify_pawnio_device() -> Result<u32, String> {
    let started = std::time::Instant::now();
    let mut last_error = String::new();
    loop {
        if started.elapsed() >= std::time::Duration::from_secs(8) {
            return Err(format!(
                "PawnIO device did not become usable within 8 s; last error: {last_error}"
            ));
        }
        match crate::pawnio::PawnIoDevice::open() {
            Ok(device) => match device.driver_version() {
                Ok(version) => {
                    if (version >> 16) == 2 {
                        return Ok(version);
                    }
                    return Err(format!(
                        "unsupported PawnIO driver version 0x{version:06X}; this build supports the 2.x interface and never upgrades or downgrades an existing driver"
                    ));
                }
                Err(error) => {
                    last_error = format!("query PawnIO driver version: {error}");
                }
            },
            Err(error) => {
                last_error = format!("open PawnIO device: {error}");
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(250));
    }
}

#[cfg(windows)]
fn write_verified_file(path: &Path, bytes: &[u8], expected_sha256: &str) -> Result<(), String> {
    crate::fsatomic::write_file_atomic(path, bytes)?;
    let actual = sha256_file_hex(path)?;
    if !actual.eq_ignore_ascii_case(expected_sha256) {
        return Err(format!(
            "final copy {} SHA-256 mismatch after write: expected {expected_sha256}, got {actual}",
            path.display()
        ));
    }
    Ok(())
}

#[cfg(any(windows, test))]
fn interpret_pawnio_installer_exit(exit_code: i32) -> Result<(), String> {
    if exit_code == 3010 {
        return Err(
            "PawnIO installer reports that a reboot is required (exit 3010); reboot, then deploy again"
                .to_owned(),
        );
    }
    if exit_code != 0 {
        return Err(format!(
            "PawnIO installer failed with exit code {exit_code}; driver state was not modified by MiniBook Toolkit beyond that installer invocation"
        ));
    }
    Ok(())
}

#[cfg(windows)]
fn install_pawnio_if_absent(payloads: &StagedPayloads) -> Result<bool, String> {
    if pawnio_service_presence()? {
        crate::hwservice::service_log_line(
            "bootstrap: PawnIO service already present; installer not executed",
        );
        return Ok(false);
    }
    let installer = payloads.installer.as_ref().ok_or_else(|| {
        "PawnIO driver service is absent and the validated installer payload is missing".to_owned()
    })?;

    let root = crate::hwservice::program_data_dir();
    crate::hwstate::harden_state_dir(&root)?;
    // The installer's application directory is also its DLL-search directory.
    // Never reuse a fixed scratch name that a local user could pre-populate:
    // create a fresh, unpredictable empty directory and fail if it already
    // exists. The parent state root is hardened before this creation.
    let temporary_dir = root.join(format!("bootstrap-tmp-{}", new_bootstrap_token()));
    if std::fs::symlink_metadata(&temporary_dir).is_ok() {
        return Err(format!(
            "installer scratch {} unexpectedly already exists; refusing reused elevated input",
            temporary_dir.display()
        ));
    }
    std::fs::create_dir(&temporary_dir).map_err(|error| {
        format!(
            "create fresh installer scratch {}: {error}",
            temporary_dir.display()
        )
    })?;
    crate::hwstate::harden_state_dir(&temporary_dir)?;
    let installer_copy = temporary_dir.join(PAWNIO_INSTALLER_FILE_NAME);
    write_verified_file(&installer_copy, installer, PAWNIO_INSTALLER_SHA256)?;

    crate::hwservice::service_log_line(
        "bootstrap: running pinned PawnIO installer copy with -install -silent",
    );
    let mut command = std::process::Command::new(&installer_copy);
    command
        .arg("-install")
        .arg("-silent")
        // Never let a user-writable inherited cwd become the installer's
        // DLL/search working directory. The scratch directory is hardened
        // before the copy is written and the process has exited before it is
        // removed.
        .current_dir(&temporary_dir);
    let run_result = run_process_bounded(
        &mut command,
        std::time::Duration::from_secs(120),
        "pinned PawnIO installer",
    );
    let cleanup_file = std::fs::remove_file(&installer_copy);
    let cleanup_dir = std::fs::remove_dir(&temporary_dir);
    if let Err(error) = cleanup_file {
        crate::hwservice::service_log_line(&format!(
            "bootstrap: warning — hardened installer copy cleanup failed: {error}"
        ));
    }
    if let Err(error) = cleanup_dir {
        crate::hwservice::service_log_line(&format!(
            "bootstrap: note — installer scratch directory cleanup did not complete: {error}"
        ));
    }

    let exit_code = run_result?;
    crate::hwservice::service_log_line(&format!(
        "bootstrap: PawnIO installer exited with code {exit_code}"
    ));
    interpret_pawnio_installer_exit(exit_code)?;
    wait_for_pawnio_service_presence(std::time::Duration::from_secs(15))?;
    Ok(true)
}

#[cfg(windows)]
fn provision_modules(payloads: &StagedPayloads) -> Result<(), String> {
    let root = crate::hwservice::program_data_dir();
    crate::hwstate::harden_state_dir(&root)?;
    let modules = root.join(MODULES_DIR_NAME);
    crate::hwstate::harden_state_dir(&modules)?;

    crate::fsatomic::write_file_atomic(
        &modules.join(crate::pawnio::INTEL_MSR_MODULE.file_name),
        &payloads.intel_msr,
    )?;
    crate::pawnio::read_validated_module(&modules, crate::pawnio::INTEL_MSR_MODULE)
        .map_err(|error| format!("verify final IntelMSR module copy: {error}"))?;
    crate::fsatomic::write_file_atomic(
        &modules.join(crate::pawnio::LPC_ACPI_EC_MODULE.file_name),
        &payloads.lpc_acpi_ec,
    )?;
    crate::pawnio::read_validated_module(&modules, crate::pawnio::LPC_ACPI_EC_MODULE)
        .map_err(|error| format!("verify final LpcACPIEC module copy: {error}"))?;
    write_verified_file(
        &modules.join(UPSTREAM_COPYING_FILE_NAME),
        &payloads.copying,
        UPSTREAM_COPYING_SHA256,
    )?;
    Ok(())
}

/// Elevated provisioning half. This function performs no network access and
/// never executes or loads anything directly from the user-controlled
/// staging directory.
#[cfg(windows)]
pub fn provision_pawnio_and_modules(staging: &Path) -> Result<String, String> {
    // Harden before the first log write too: otherwise a pre-created weak
    // machine root could make even provisioning evidence user-modifiable.
    crate::hwstate::harden_state_dir(&crate::hwservice::program_data_dir())?;
    crate::hwservice::service_log_line(&format!(
        "bootstrap: elevated provisioning started for staging {}",
        staging.display()
    ));
    let driver_present_at_entry = pawnio_service_presence()?;
    let payloads = read_validated_payloads(staging, !driver_present_at_entry)?;
    let installer_run = install_pawnio_if_absent(&payloads)?;
    let mutation_note = if installer_run {
        "; the pinned PawnIO installer had already executed successfully, so the driver installation itself may remain present"
    } else {
        ""
    };
    ensure_pawnio_running().map_err(|error| format!("{error}{mutation_note}"))?;
    let driver_version = verify_pawnio_device().map_err(|error| format!("{error}{mutation_note}"))?;
    provision_modules(&payloads).map_err(|error| format!("{error}{mutation_note}"))?;
    crate::hwservice::service_log_line(&format!(
        "bootstrap: provisioning complete; driver version 0x{driver_version:06X}, installer_run={installer_run}"
    ));
    Ok(format!(
        "PawnIO 2.x verified (driver 0x{driver_version:06X}); pinned signed modules provisioned{}",
        if installer_run {
            "; pinned installer executed because the driver was absent"
        } else {
            ""
        }
    ))
}

#[cfg(not(windows))]
pub fn provision_pawnio_and_modules(_staging: &Path) -> Result<String, String> {
    Err("PawnIO provisioning is unsupported on this platform".to_owned())
}

/// Full elevated operation behind the single CLI entry point: provision the
/// shared driver/module prerequisites, then run the existing idempotent
/// Toolkit service deployment. Provisioning failure is terminal for the
/// operation rather than silently deploying a knowingly degraded broker.
#[cfg(windows)]
pub fn provision_deploy_elevated(staging: &Path) -> Result<String, String> {
    let provision_detail = provision_pawnio_and_modules(staging)?;
    let deploy_detail = crate::hwservice::deploy_service().map_err(|error| {
        format!(
            "prerequisites were provisioned ({provision_detail}) but hardware service deployment failed: {error}"
        )
    })?;
    Ok(format!("{provision_detail}; {deploy_detail}"))
}

#[cfg(not(windows))]
pub fn provision_deploy_elevated(_staging: &Path) -> Result<String, String> {
    Err("PawnIO provisioning is unsupported on this platform".to_owned())
}

#[cfg(windows)]
pub fn write_bootstrap_result(
    token: &str,
    result: &Result<String, String>,
) -> Result<(), String> {
    if !valid_bootstrap_token(token) {
        return Err("invalid bootstrap result token shape".to_owned());
    }
    crate::hwstate::harden_state_dir(&crate::hwservice::program_data_dir())?;
    let record = BootstrapResult::new(token, result);
    let payload = serde_json::to_vec_pretty(&record)
        .map_err(|error| format!("serialize bootstrap result: {error}"))?;
    crate::fsatomic::write_file_atomic(&bootstrap_result_path(), &payload)
}

/// Read the result only when it is schema-valid and carries the exact
/// operation token. Missing/stale results are `None`; malformed content is
/// terminal evidence rather than something to keep polling forever.
#[cfg(windows)]
pub fn read_bootstrap_result(token: &str) -> Result<Option<BootstrapResult>, String> {
    let path = bootstrap_result_path();
    let metadata = match std::fs::metadata(&path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(format!("inspect {}: {error}", path.display())),
    };
    if metadata.len() > MAX_RESULT_BYTES {
        return Err(format!(
            "{} is {} bytes, exceeding the fixed result bound",
            path.display(),
            metadata.len()
        ));
    }
    let bytes = std::fs::read(&path).map_err(|error| format!("read {}: {error}", path.display()))?;
    let result: BootstrapResult = serde_json::from_slice(&bytes)
        .map_err(|error| format!("{} is not a valid bootstrap result: {error}", path.display()))?;
    if result.version != BOOTSTRAP_RESULT_VERSION {
        return Err(format!(
            "bootstrap result version {} is unsupported by this build",
            result.version
        ));
    }
    if result.token != token || !valid_bootstrap_token(&result.token) {
        return Ok(None);
    }
    Ok(Some(result))
}

/// CLI entry used by `minibook-toolkit-hw --provision-deploy`. Every handled
/// success/failure is written as terminal result evidence before the process
/// exit code is chosen.
#[cfg(windows)]
pub fn run_provision_deploy_cli(staging: &Path, token: &str) -> i32 {
    if !valid_bootstrap_token(token) {
        eprintln!("minibook-toolkit-hw: invalid bootstrap operation token");
        return 2;
    }
    let result = provision_deploy_elevated(staging);
    if let Err(error) = write_bootstrap_result(token, &result) {
        eprintln!("minibook-toolkit-hw: failed to write bootstrap result evidence: {error}");
    }
    match result {
        Ok(detail) => {
            println!("{detail}");
            0
        }
        Err(error) => {
            eprintln!("minibook-toolkit-hw: {error}");
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "mbt-hwbootstrap-test-{}-{}",
            std::process::id(),
            name
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn pinned_urls_are_exact_release_assets_not_latest() {
        assert!(PAWNIO_INSTALLER_URL.contains("/releases/download/2.2.0/"));
        assert!(MODULES_ARCHIVE_URL.contains("/releases/download/0.2.12/"));
        assert!(!PAWNIO_INSTALLER_URL.contains("latest"));
        assert!(!MODULES_ARCHIVE_URL.contains("latest"));
    }

    #[test]
    fn pinned_hashes_are_canonical_lowercase_sha256() {
        for hash in [
            PAWNIO_INSTALLER_SHA256,
            MODULES_ARCHIVE_SHA256,
            UPSTREAM_COPYING_SHA256,
        ] {
            assert_eq!(hash.len(), 64);
            assert!(hash.bytes().all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)));
        }
    }

    #[test]
    fn atomic_write_replaces_complete_file_without_temp_leftover() {
        let dir = test_dir("atomic");
        let path = dir.join("payload.bin");
        crate::fsatomic::write_file_atomic(&path, b"first").unwrap();
        crate::fsatomic::write_file_atomic(&path, b"second").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"second");
        assert!(!crate::fsatomic::atomic_temp_path(&path).exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn bootstrap_tokens_have_strict_shape() {
        let token = new_bootstrap_token();
        assert!(valid_bootstrap_token(&token));
        assert!(!valid_bootstrap_token(""));
        assert!(!valid_bootstrap_token("short"));
        assert!(!valid_bootstrap_token("bad token with spaces"));
        assert!(!valid_bootstrap_token("bad/token"));
    }

    #[test]
    fn installer_exit_3010_is_reboot_required_not_success() {
        assert!(interpret_pawnio_installer_exit(0).is_ok());
        let reboot = interpret_pawnio_installer_exit(3010).unwrap_err();
        assert!(reboot.contains("reboot"));
        assert!(reboot.contains("deploy again"));
        let failure = interpret_pawnio_installer_exit(1603).unwrap_err();
        assert!(failure.contains("1603"));
    }

    #[test]
    fn result_schema_rejects_unknown_fields() {
        let json = br#"{"version":1,"token":"12345678","ok":true,"detail":"x","finished_unix_ms":0,"extra":1}"#;
        assert!(serde_json::from_slice::<BootstrapResult>(json).is_err());
    }

    #[test]
    fn staging_path_rejects_relative_quote_and_unc_shapes() {
        assert!(validate_staging_path(Path::new("relative")).is_err());
        assert!(validate_staging_path(Path::new(r"\\server\share")).is_err());
        let quoted = if cfg!(windows) { "C:\\bad\"quoted" } else { "/bad\"quoted" };
        assert!(validate_staging_path(Path::new(quoted)).is_err());
    }

    #[test]
    fn corrupt_staged_payloads_are_rejected() {
        let dir = test_dir("corrupt");
        std::fs::write(dir.join(crate::pawnio::INTEL_MSR_MODULE.file_name), b"bad").unwrap();
        std::fs::write(dir.join(crate::pawnio::LPC_ACPI_EC_MODULE.file_name), b"bad").unwrap();
        std::fs::write(dir.join(UPSTREAM_COPYING_FILE_NAME), b"bad").unwrap();
        assert!(read_validated_payloads(&dir, false).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn absent_installer_is_accepted_only_when_not_required() {
        let dir = test_dir("missing");
        let required_error = read_validated_payloads(&dir, true).unwrap_err();
        assert!(required_error.contains("required installer"));
        let optional_error = read_validated_payloads(&dir, false).unwrap_err();
        assert!(optional_error.contains("IntelMSR"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
