#[cfg(not(windows))]
use std::path::PathBuf;

#[cfg(windows)]
const ENTRY_NAME: &str = "MiniBookToolkit";
/// Pre-rebrand autostart value name (power-mode 0.10.0 and earlier). The
/// round-11 migration rewrites it under the new identity exactly once:
/// after an upgrade the old executable path no longer exists, so leaving
/// the value behind would be a dead registry entry pointing nowhere.
#[cfg(windows)]
const LEGACY_ENTRY_NAME: &str = "PowerMode";

#[cfg(windows)]
const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";

pub fn set_enabled(enabled: bool) -> Result<(), String> {
    let exe = std::env::current_exe()
        .map_err(|err| format!("could not resolve current executable path: {err}"))?;
    platform_set_enabled(enabled, &exe)
}

pub fn is_enabled() -> bool {
    platform_is_enabled()
}

/// Round-11 startup reconciliation for autostart-off users. The enabled
/// path migrates the legacy value as a side effect of rewriting the current
/// one; a user with autostart switched off never rewrites anything, so the
/// legacy value (if present) is swept here instead. Best-effort by design:
/// a dead pre-rebrand entry harms nothing, and autostart correctness of the
/// current installation never depends on this cleanup.
pub fn sweep_legacy_entry() {
    #[cfg(windows)]
    {
        use winreg::enums::HKEY_CURRENT_USER;
        use winreg::RegKey;
        if let Ok(key) = RegKey::predef(HKEY_CURRENT_USER).open_subkey_with_flags(
            RUN_KEY,
            winreg::enums::KEY_SET_VALUE,
        ) {
            let _ = key.delete_value(LEGACY_ENTRY_NAME);
        }
    }
}

/// The testable migration core: rewrite a legacy value under the current
/// name inside one registry key, then remove the legacy value. The write
/// happens first so a crash in between can never leave the machine with
/// neither value present — worst case both exist temporarily and the next
/// startup converges.
#[cfg(windows)]
fn migrate_run_key_values(
    key: &winreg::RegKey,
    entry: &str,
    legacy: &str,
    command: &str,
) -> Result<(), String> {
    key.set_value(entry, &command.to_owned())
        .map_err(|err| format!("write HKCU Run value {entry}: {err}"))?;
    match key.delete_value(legacy) {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(format!("delete legacy HKCU Run value {legacy}: {err}")),
    }
}

#[cfg(windows)]
fn platform_set_enabled(enabled: bool, exe: &std::path::Path) -> Result<(), String> {
    use winreg::enums::HKEY_CURRENT_USER;
    use winreg::RegKey;

    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let (key, _) = hkcu
        .create_subkey(RUN_KEY)
        .map_err(|err| format!("open HKCU Run key: {err}"))?;

    if enabled {
        let command = format!("\"{}\"", exe.display());
        // Enabling autostart is also the rebrand migration: whatever value
        // the legacy product left under the old name is rewritten to this
        // binary and the old name is removed, atomically enough never to
        // lose autostart. The write is fatal-on-error; the legacy sweep is
        // best-effort — a dead extra entry pointing nowhere is harmlessly
        // skipped by Windows at logon, while failing autostart over it
        // would be a real regression.
        key.set_value(ENTRY_NAME, &command)
            .map_err(|err| format!("write HKCU Run value {ENTRY_NAME}: {err}"))?;
        if let Err(err) = migrate_run_key_values(&key, ENTRY_NAME, LEGACY_ENTRY_NAME, &command) {
            crate::logging::log_line(&format!("autostart legacy sweep incomplete: {err}"));
        }
        Ok(())
    } else {
        // Disabling means off, period: both identities are removed. A user
        // who turns autostart off must never be re-started by a stale
        // pre-rebrand entry either.
        let mut first_error = None;
        for name in [ENTRY_NAME, LEGACY_ENTRY_NAME] {
            match key.delete_value(name) {
                Ok(()) => {}
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
                Err(err) => {
                    if first_error.is_none() {
                        first_error = Some(format!("delete HKCU Run value {name}: {err}"));
                    }
                }
            }
        }
        match first_error {
            Some(err) => Err(err),
            None => Ok(()),
        }
    }
}

#[cfg(windows)]
fn platform_is_enabled() -> bool {
    use winreg::enums::HKEY_CURRENT_USER;
    use winreg::RegKey;

    RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey(RUN_KEY)
        .and_then(|key| key.get_value::<String, _>(ENTRY_NAME))
        .is_ok()
}

#[cfg(target_os = "linux")]
fn platform_set_enabled(enabled: bool, exe: &std::path::Path) -> Result<(), String> {
    let path = linux_autostart_path();
    if !enabled {
        let mut first_error = None;
        for candidate in [path.clone(), legacy_linux_autostart_path()] {
            match std::fs::remove_file(&candidate) {
                Ok(()) => {}
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
                Err(err) => {
                    if first_error.is_none() {
                        first_error = Some(format!("delete {}: {err}", candidate.display()));
                    }
                }
            }
        }
        return match first_error {
            Some(err) => Err(err),
            None => Ok(()),
        };
    }

    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|err| format!("create {}: {err}", parent.display()))?;
    }
    let exec = desktop_exec_quote(exe);
    let text = format!(
        "[Desktop Entry]\n\
         Type=Application\n\
         Version=1.0\n\
         Name=MiniBook Toolkit\n\
         Comment=Switch Eco, Normal and Max power modes\n\
         Exec={exec}\n\
         Terminal=false\n\
         X-GNOME-Autostart-enabled=true\n"
    );
    std::fs::write(&path, text).map_err(|err| format!("write {}: {err}", path.display()))?;
    // Rebrand migration: the pre-rebrand desktop entry is removed once the
    // new one exists, mirroring the Windows Run-value choreography.
    let legacy = legacy_linux_autostart_path();
    if legacy != path {
        let _ = std::fs::remove_file(legacy);
    }
    Ok(())
}

#[cfg(target_os = "linux")]
fn platform_is_enabled() -> bool {
    linux_autostart_path().is_file()
}

#[cfg(target_os = "linux")]
fn linux_autostart_path() -> PathBuf {
    dirs::config_dir()
        .unwrap_or_else(|| PathBuf::from("~/.config"))
        .join("autostart")
        .join("minibook-toolkit.desktop")
}

#[cfg(target_os = "linux")]
fn legacy_linux_autostart_path() -> PathBuf {
    dirs::config_dir()
        .unwrap_or_else(|| PathBuf::from("~/.config"))
        .join("autostart")
        .join("power-mode.desktop")
}

#[cfg(target_os = "linux")]
fn desktop_exec_quote(path: &std::path::Path) -> String {
    // The desktop-entry Exec key uses its own quoting. Paths produced by normal
    // installations rarely need it, but handle quotes/backslashes conservatively.
    let raw = path
        .to_string_lossy()
        .replace('\\', "\\\\")
        .replace('"', "\\\"");
    format!("\"{raw}\"")
}

#[cfg(not(any(windows, target_os = "linux")))]
fn platform_set_enabled(_enabled: bool, _exe: &std::path::Path) -> Result<(), String> {
    Err("autostart is implemented only on Windows and Linux".to_owned())
}

#[cfg(not(any(windows, target_os = "linux")))]
fn platform_is_enabled() -> bool {
    false
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use winreg::enums::HKEY_CURRENT_USER;
    use winreg::RegKey;

    /// Scratch key far away from the real Run key: the migration logic is
    /// filesystem-of-registry pure, so it is tested against a disposable
    /// hive path rather than the machine's real autostart state.
    fn scratch_key() -> (RegKey, String) {
        let unique = format!(
            r"Software\minibook-toolkit-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        let (key, _) = RegKey::predef(HKEY_CURRENT_USER)
            .create_subkey(&unique)
            .unwrap();
        (key, unique)
    }

    fn drop_key(path: &str) {
        let _ = RegKey::predef(HKEY_CURRENT_USER).delete_subkey_all(path);
    }

    #[test]
    fn migration_rewrites_legacy_value_under_new_name() {
        let (key, path) = scratch_key();
        key.set_value(LEGACY_ENTRY_NAME, &"\"C:\\old\\power-mode.exe\"".to_owned())
            .unwrap();
        migrate_run_key_values(&key, ENTRY_NAME, LEGACY_ENTRY_NAME, "\"C:\\new\\minibook-toolkit.exe\"")
            .unwrap();
        let current: String = key.get_value(ENTRY_NAME).unwrap();
        assert_eq!(current, "\"C:\\new\\minibook-toolkit.exe\"");
        assert!(
            key.get_value::<String, _>(LEGACY_ENTRY_NAME).is_err(),
            "the legacy value is gone after migration"
        );
        drop_key(&path);
    }

    #[test]
    fn migration_without_legacy_value_is_clean() {
        let (key, path) = scratch_key();
        migrate_run_key_values(&key, ENTRY_NAME, LEGACY_ENTRY_NAME, "\"C:\\new\\x.exe\"").unwrap();
        assert!(key.get_value::<String, _>(ENTRY_NAME).is_ok());
        drop_key(&path);
    }

    #[test]
    fn migration_is_idempotent() {
        let (key, path) = scratch_key();
        key.set_value(LEGACY_ENTRY_NAME, &"\"C:\\old\\power-mode.exe\"".to_owned())
            .unwrap();
        migrate_run_key_values(&key, ENTRY_NAME, LEGACY_ENTRY_NAME, "\"C:\\new\\x.exe\"").unwrap();
        // Second run — as every startup would — is a no-op rewrite.
        migrate_run_key_values(&key, ENTRY_NAME, LEGACY_ENTRY_NAME, "\"C:\\new\\x.exe\"").unwrap();
        let current: String = key.get_value(ENTRY_NAME).unwrap();
        assert_eq!(current, "\"C:\\new\\x.exe\"");
        assert!(key.get_value::<String, _>(LEGACY_ENTRY_NAME).is_err());
        drop_key(&path);
    }
}
