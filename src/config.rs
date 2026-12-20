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
        fs::create_dir_all(parent)
            .map_err(|err| format!("create {}: {err}", parent.display()))?;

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
}
