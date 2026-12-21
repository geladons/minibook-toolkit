#[cfg(not(windows))]
use std::path::PathBuf;

#[cfg(windows)]
const ENTRY_NAME: &str = "PowerMode";

pub fn set_enabled(enabled: bool) -> Result<(), String> {
    let exe = std::env::current_exe()
        .map_err(|err| format!("could not resolve current executable path: {err}"))?;
    platform_set_enabled(enabled, &exe)
}

pub fn is_enabled() -> bool {
    platform_is_enabled()
}

#[cfg(windows)]
fn platform_set_enabled(enabled: bool, exe: &std::path::Path) -> Result<(), String> {
    use winreg::enums::HKEY_CURRENT_USER;
    use winreg::RegKey;

    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let (key, _) = hkcu
        .create_subkey(r"Software\Microsoft\Windows\CurrentVersion\Run")
        .map_err(|err| format!("open HKCU Run key: {err}"))?;

    if enabled {
        let command = format!("\"{}\"", exe.display());
        key.set_value(ENTRY_NAME, &command)
            .map_err(|err| format!("write HKCU Run value {ENTRY_NAME}: {err}"))
    } else {
        match key.delete_value(ENTRY_NAME) {
            Ok(()) => Ok(()),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(err) => Err(format!("delete HKCU Run value {ENTRY_NAME}: {err}")),
        }
    }
}

#[cfg(windows)]
fn platform_is_enabled() -> bool {
    use winreg::enums::HKEY_CURRENT_USER;
    use winreg::RegKey;

    RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey(r"Software\Microsoft\Windows\CurrentVersion\Run")
        .and_then(|key| key.get_value::<String, _>(ENTRY_NAME))
        .is_ok()
}

#[cfg(target_os = "linux")]
fn platform_set_enabled(enabled: bool, exe: &std::path::Path) -> Result<(), String> {
    let path = linux_autostart_path();
    if !enabled {
        match std::fs::remove_file(&path) {
            Ok(()) => return Ok(()),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(err) => return Err(format!("delete {}: {err}", path.display())),
        }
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
         Name=power-mode\n\
         Comment=Switch Eco, Normal and Max power modes\n\
         Exec={exec}\n\
         Terminal=false\n\
         X-GNOME-Autostart-enabled=true\n"
    );
    std::fs::write(&path, text).map_err(|err| format!("write {}: {err}", path.display()))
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
