//! Crash-safe complete-file replacement shared by configuration-adjacent
//! privileged payloads.
//!
//! The security-sensitive property is not only rename atomicity. Before any
//! write beneath a machine-wide directory, a stale `.new` path must never be
//! followed: a pre-created hardlink/reparse point there would otherwise turn
//! a truncating `File::create` into a write through that object. The temp
//! path is therefore unlinked first and recreated with `create_new`; if a
//! racer recreates it in between, creation fails instead of following it.
//! This is defense in depth — hardened directory ACLs remain the primary
//! machine-wide boundary.

use std::io::Write;
use std::path::{Path, PathBuf};

fn temp_sibling(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path
        .file_name()
        .map(std::ffi::OsStr::to_os_string)
        .unwrap_or_default();
    name.push(suffix);
    path.with_file_name(name)
}

/// Temporary sibling used for every atomic replacement in this crate. Tests
/// and cleanup logic intentionally share one naming rule.
pub(crate) fn atomic_temp_path(path: &Path) -> PathBuf {
    temp_sibling(path, ".new")
}

/// Write `bytes` as a complete file and atomically replace `path` with it.
/// No delete-first window exists at the final path. A leftover temporary file
/// from an interrupted earlier operation is unlinked before creation; when
/// it is not file-like (for example a directory) the operation refuses rather
/// than recursively deleting unexpected input.
pub(crate) fn write_file_atomic(path: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| format!("create {}: {error}", parent.display()))?;
    }
    let tmp = atomic_temp_path(path);
    match std::fs::symlink_metadata(&tmp) {
        Ok(metadata) => {
            if metadata.is_dir() && !metadata.file_type().is_symlink() {
                return Err(format!(
                    "atomic temporary path {} is a directory; refusing to delete unexpected input",
                    tmp.display()
                ));
            }
            std::fs::remove_file(&tmp).map_err(|error| {
                format!(
                    "remove stale atomic temporary file {}: {error}",
                    tmp.display()
                )
            })?;
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => {
            return Err(format!(
                "inspect atomic temporary path {}: {error}",
                tmp.display()
            ));
        }
    }

    let write_result = (|| {
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp)
            .map_err(|error| format!("create new temporary file {}: {error}", tmp.display()))?;
        file.write_all(bytes)
            .map_err(|error| format!("write {}: {error}", tmp.display()))?;
        file.sync_data()
            .map_err(|error| format!("flush {}: {error}", tmp.display()))?;
        Ok::<(), String>(())
    })();
    if let Err(error) = write_result {
        let _ = std::fs::remove_file(&tmp);
        return Err(error);
    }

    if let Err(error) = std::fs::rename(&tmp, path) {
        let _ = std::fs::remove_file(&tmp);
        return Err(format!(
            "replace {} with completed {}: {error}",
            path.display(),
            tmp.display()
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn atomic_write_replaces_complete_file_without_temp_leftover() {
        let dir = std::env::temp_dir().join(format!(
            "mbt-fsatomic-test-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("payload.bin");
        write_file_atomic(&path, b"first").unwrap();
        write_file_atomic(&path, b"second").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"second");
        assert!(!atomic_temp_path(&path).exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn stale_temporary_file_is_unlinked_not_followed() {
        let dir = std::env::temp_dir().join(format!(
            "mbt-fsatomic-stale-test-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("payload.bin");
        std::fs::write(atomic_temp_path(&path), b"stale").unwrap();
        write_file_atomic(&path, b"fresh").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"fresh");
        assert!(!atomic_temp_path(&path).exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn temporary_directory_is_refused_not_recursively_deleted() {
        let dir = std::env::temp_dir().join(format!(
            "mbt-fsatomic-dir-test-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("payload.bin");
        std::fs::create_dir_all(atomic_temp_path(&path)).unwrap();
        assert!(write_file_atomic(&path, b"fresh").is_err());
        assert!(atomic_temp_path(&path).is_dir());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
