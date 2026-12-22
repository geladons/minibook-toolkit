use super::{BackendError, PowerBackend, Result};
use crate::mode::Mode;
use std::process::Command;

/// Linux backend built on power-profiles-daemon's user-facing CLI. The daemon
/// owns the hardware-specific details; this utility deliberately stays a thin,
/// auditable mode selector.
pub struct LinuxPowerBackend;

impl LinuxPowerBackend {
    pub fn initialize() -> Result<Self> {
        powerprofilesctl(&["list"])?;
        Ok(Self)
    }
}

impl PowerBackend for LinuxPowerBackend {
    fn get_mode(&self) -> Option<Mode> {
        let output = powerprofilesctl(&["get"]).ok()?;
        // Exact matching: power-profiles-daemon profiles map one-to-one onto
        // the product modes. An unreadable or foreign answer is None — the UI
        // must not invent a mode the machine is not in.
        match output.trim() {
            "power-saver" => Some(Mode::Eco),
            "performance" => Some(Mode::Max),
            "balanced" => Some(Mode::Normal),
            _ => None,
        }
    }

    fn set_mode(&self, mode: Mode) -> Result<()> {
        powerprofilesctl(&["set", mode.powerprofilesctl_name()])?;
        if self.get_mode() == Some(mode) {
            Ok(())
        } else {
            Err(BackendError::from(format!(
                "powerprofilesctl accepted 'set {}' but did not report it as active",
                mode.powerprofilesctl_name()
            )))
        }
    }
}

fn powerprofilesctl(args: &[&str]) -> Result<String> {
    let output = Command::new("powerprofilesctl")
        .args(args)
        .output()
        .map_err(|err| {
            BackendError::from(format!(
                "failed to start powerprofilesctl ({err}); install power-profiles-daemon"
            ))
        })?;
    let mut text = String::from_utf8_lossy(&output.stdout).into_owned();
    if !output.stderr.is_empty() {
        if !text.ends_with('\n') && !text.is_empty() {
            text.push('\n');
        }
        text.push_str(&String::from_utf8_lossy(&output.stderr));
    }
    if !output.status.success() {
        return Err(BackendError::from(format!(
            "powerprofilesctl {} failed with {}: {}",
            args.join(" "),
            output.status,
            text.trim()
        )));
    }
    Ok(text)
}
