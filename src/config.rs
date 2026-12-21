use crate::power_button::PowerButtonAction;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

const APP_DIR: &str = "power-mode";
const CONFIG_FILE: &str = "config.toml";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub schema_version: u32,
    pub autostart: bool,
    pub show_widget: bool,
    /// Optional override for users who explicitly want the widget above other
    /// windows. The default is false because the widget is a small desktop
    /// utility, not a modal overlay.
    pub widget_always_on_top: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub widget_x: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub widget_y: Option<f32>,
    /// Agent mode: the system must not sleep — neither on idle nor on lid
    /// close — so GUI and headless agents keep working with the display off.
    /// Persisted so the assertion is re-applied at every application start.
    pub agent_mode: bool,
    /// Keep screen on: the display never powers down on idle. Independent of
    /// agent mode; combined on top of it when both are enabled.
    pub keep_screen_on: bool,
    /// Selected Windows power-button action. `SystemDefault` means the product
    /// does not manage the setting; after it has been managed once, selecting
    /// this state restores the values captured before the first write.
    pub power_button_action: PowerButtonAction,
    pub windows: WindowsConfig,
    pub hooks: Hooks,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            schema_version: 1,
            autostart: true,
            show_widget: false,
            widget_always_on_top: false,
            widget_x: None,
            widget_y: None,
            agent_mode: false,
            keep_screen_on: false,
            power_button_action: PowerButtonAction::SystemDefault,
            windows: WindowsConfig::default(),
            hooks: Hooks::default(),
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct WindowsConfig {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub eco_scheme: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub normal_scheme: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_scheme: Option<String>,
    /// Original LIDACTION (lid close action) AC/DC values captured per scheme
    /// GUID before agent mode rewrote them to "do nothing". The map is keyed
    /// by scheme GUID rather than mode so a foreign active scheme covered by
    /// agent mode is restored just like the three PowerMode schemes. Entries
    /// are never overwritten once captured: they describe the state before
    /// agent mode first engaged, and re-capturing after our own writes would
    /// mistake our zeros for user data. The map is empty when agent mode has
    /// never run or after a completed restore, so a non-empty map with
    /// `agent_mode = false` means an interrupted restore that startup
    /// convergence re-completes.
    #[serde(skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub agent_lid_backup: std::collections::BTreeMap<String, [u32; 2]>,
    /// Original PBUTTONACTION (power button action) AC/DC values captured per
    /// PowerMode scheme before the product first managed that setting. The same
    /// never-overwrite and startup-convergence invariants as `agent_lid_backup`
    /// apply. Empty means either the feature has never run or a restore has
    /// completed successfully.
    #[serde(skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub power_button_backup: std::collections::BTreeMap<String, [u32; 2]>,
    /// Optional explicit path to ThrottleStop.exe. When absent the companion
    /// scans the per-user winget package directory. This is only a detection
    /// override; power-mode never downloads or bundles ThrottleStop.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub throttlestop_path: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Hooks {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub on_eco: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub on_normal: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub on_max: String,
}

pub struct ConfigStore {
    pub config: Config,
    path: PathBuf,
    load_warning: Option<String>,
}

impl ConfigStore {
    pub fn load() -> Self {
        let path = default_config_path();
        let mut warning = None;
        let config = match fs::read_to_string(&path) {
            Ok(text) => match toml::from_str::<Config>(&text) {
                Ok(mut config) => {
                    config.schema_version = 1;
                    config
                }
                Err(err) => {
                    let backup = path.with_extension("toml.bad");
                    let _ = fs::rename(&path, &backup);
                    warning = Some(format!(
                        "invalid TOML in {} ({err}); backed up to {} and started with defaults",
                        path.display(),
                        backup.display()
                    ));
                    Config::default()
                }
            },
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Config::default(),
            Err(err) => {
                warning = Some(format!(
                    "could not read {} ({err}); using in-memory defaults",
                    path.display()
                ));
                Config::default()
            }
        };

        let store = Self {
            config,
            path,
            load_warning: warning,
        };
        // Create a complete, commented-by-example file on first run. This makes
        // the zero-configuration promise concrete without forcing users to learn TOML.
        if !store.path.exists() {
            if let Err(err) = store.save() {
                crate::logging::log_line(&format!("initial config save failed: {err}"));
            }
        }
        store
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn load_warning(&self) -> Option<&str> {
        self.load_warning.as_deref()
    }

    pub fn save(&self) -> Result<(), String> {
        let parent = self
            .path
            .parent()
            .ok_or_else(|| format!("config path {} has no parent", self.path.display()))?;
        fs::create_dir_all(parent).map_err(|err| format!("create {}: {err}", parent.display()))?;

        let mut text = toml::to_string_pretty(&self.config)
            .map_err(|err| format!("serialize config: {err}"))?;
        if !text.contains("power-mode configuration") {
            text = format!(
                "# power-mode configuration\n\
                 # Hooks are optional shell commands run after entering a mode.\n\
                 # Example: on_max = \"C\\\\Tools\\\\cooling-profile.cmd high\"\n\n{text}"
            );
        }

        let tmp = self.path.with_extension("toml.tmp");
        fs::write(&tmp, text).map_err(|err| format!("write {}: {err}", tmp.display()))?;
        if self.path.exists() {
            fs::remove_file(&self.path)
                .map_err(|err| format!("replace {}: {err}", self.path.display()))?;
        }
        fs::rename(&tmp, &self.path)
            .map_err(|err| format!("move {} to {}: {err}", tmp.display(), self.path.display()))
    }
}

pub fn default_config_dir() -> PathBuf {
    // Debug-only validation escape hatch. Release binaries always use the
    // platform config directory; this hook lets a development instance run
    // beside an installed production instance without sharing its live config.
    #[cfg(debug_assertions)]
    {
        if let Some(value) = std::env::var_os("POWER_MODE_CONFIG_DIR") {
            let path = PathBuf::from(value);
            if path.is_absolute() {
                return path;
            }
        }
    }
    dirs::config_dir()
        .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")))
        .join(APP_DIR)
}

pub fn default_config_path() -> PathBuf {
    default_config_dir().join(CONFIG_FILE)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_zero_config_and_autostart_enabled() {
        let cfg = Config::default();
        assert!(cfg.autostart);
        assert!(!cfg.show_widget);
        assert!(!cfg.widget_always_on_top);
        assert_eq!(cfg.schema_version, 1);
    }

    #[test]
    fn partial_toml_uses_defaults() {
        let cfg: Config = toml::from_str("show_widget = true\n").unwrap();
        assert!(cfg.show_widget);
        assert!(cfg.autostart);
        assert!(!cfg.widget_always_on_top);
        assert!(cfg.windows.eco_scheme.is_none());
    }

    #[test]
    fn power_toggles_default_off_and_backup_empty() {
        let cfg = Config::default();
        assert!(!cfg.agent_mode);
        assert!(!cfg.keep_screen_on);
        assert_eq!(cfg.power_button_action, PowerButtonAction::SystemDefault);
        assert!(cfg.windows.agent_lid_backup.is_empty());
        assert!(cfg.windows.power_button_backup.is_empty());
    }

    #[test]
    fn lid_backup_survives_toml_roundtrip() {
        let mut cfg = Config::default();
        cfg.agent_mode = true;
        cfg.windows
            .agent_lid_backup
            .insert("05923c5a-bfc7-4f71-baf5-387e5a00c534".to_owned(), [1, 1]);
        cfg.windows
            .agent_lid_backup
            .insert("dc9c4ba4-ddae-4f9c-b6e4-fd78293d3b15".to_owned(), [2, 0]);
        cfg.power_button_action = PowerButtonAction::DisplayOff;
        cfg.windows
            .power_button_backup
            .insert("05923c5a-bfc7-4f71-baf5-387e5a00c534".to_owned(), [4, 1]);
        let text = toml::to_string_pretty(&cfg).unwrap();
        let parsed: Config = toml::from_str(&text).unwrap();
        assert!(parsed.agent_mode);
        assert!(!parsed.keep_screen_on);
        assert_eq!(parsed.power_button_action, PowerButtonAction::DisplayOff);
        assert_eq!(
            parsed.windows.power_button_backup["05923c5a-bfc7-4f71-baf5-387e5a00c534"],
            [4, 1]
        );
        assert_eq!(
            parsed.windows.agent_lid_backup["05923c5a-bfc7-4f71-baf5-387e5a00c534"],
            [1, 1]
        );
        assert_eq!(
            parsed.windows.agent_lid_backup["dc9c4ba4-ddae-4f9c-b6e4-fd78293d3b15"],
            [2, 0]
        );
    }

    #[test]
    fn empty_backup_is_not_serialized() {
        let cfg = Config::default();
        let text = toml::to_string_pretty(&cfg).unwrap();
        assert!(!text.contains("agent_lid_backup"));
        assert!(!text.contains("power_button_backup"));
        assert!(text.contains("agent_mode = false"));
        assert!(text.contains("keep_screen_on = false"));
        assert!(text.contains("power_button_action = \"system_default\""));
    }
}
