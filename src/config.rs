use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use thiserror::Error;

pub const DEFAULT_TEAMS_URL: &str = "https://teams.cloud.microsoft";

#[derive(Debug, Error)]
pub enum ConfigError {
    #[error("failed to read config file {path}: {source}")]
    Read {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("failed to parse config file {path}: {source}")]
    Parse {
        path: PathBuf,
        #[source]
        source: toml::de::Error,
    },
    #[error("failed to write config file {path}: {source}")]
    Write {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("invalid teams URL '{0}': must start with https://")]
    InvalidUrl(String),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// Teams web entrypoint (defaults to the modern Teams 2.x domain).
    pub url: String,
    /// Browser selection: "auto", a binary name/path (e.g. "chromium"),
    /// or "flatpak:<app-id>" (e.g. "flatpak:com.google.Chrome").
    pub browser: String,
    /// Prefer native Wayland Ozone backend when WAYLAND_DISPLAY is set.
    pub wayland: bool,
    /// Enable PipeWire screen capture and WebRTC media portal flags.
    pub pipewire: bool,
    /// Enable StatusNotifierItem system tray icon via D-Bus.
    pub tray: bool,
    /// Automatically inhibit screen sleep/idle via XDG Portal during active calls.
    pub inhibit_in_meeting: bool,
    /// Register XDG GlobalShortcuts portal bindings (e.g. global mute).
    pub global_shortcuts: bool,
    /// Mirror web notifications to native org.freedesktop.Notifications with click-to-focus.
    pub native_notifications: bool,
    /// Optional path to a custom CSS file injected into Teams pages.
    pub custom_css_path: Option<PathBuf>,
    /// Additional flags passed verbatim to Chromium/Chrome.
    pub extra_browser_args: Vec<String>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            url: DEFAULT_TEAMS_URL.to_owned(),
            browser: "auto".to_owned(),
            wayland: true,
            pipewire: true,
            tray: true,
            inhibit_in_meeting: true,
            global_shortcuts: true,
            native_notifications: true,
            custom_css_path: None,
            extra_browser_args: Vec::new(),
        }
    }
}

impl Config {
    pub fn config_dir() -> PathBuf {
        dirs::config_dir()
            .unwrap_or_else(|| PathBuf::from(".config"))
            .join("teams-rs")
    }

    pub fn config_path() -> PathBuf {
        Self::config_dir().join("config.toml")
    }

    pub fn data_dir() -> PathBuf {
        dirs::data_local_dir()
            .unwrap_or_else(|| PathBuf::from(".local/share"))
            .join("teams-rs")
    }

    pub fn profile_dir() -> PathBuf {
        Self::data_dir().join("profile")
    }

    pub fn runtime_dir() -> PathBuf {
        dirs::runtime_dir()
            .unwrap_or_else(std::env::temp_dir)
            .join("teams-rs")
    }

    pub fn control_socket_path() -> PathBuf {
        Self::runtime_dir().join("control.sock")
    }

    pub fn load() -> Result<Self, ConfigError> {
        let path = Self::config_path();
        if !path.exists() {
            return Ok(Self::default());
        }
        let raw = std::fs::read_to_string(&path).map_err(|source| ConfigError::Read {
            path: path.clone(),
            source,
        })?;
        let cfg: Self = toml::from_str(&raw).map_err(|source| ConfigError::Parse {
            path: path.clone(),
            source,
        })?;
        cfg.validate()?;
        Ok(cfg)
    }

    pub fn write_default_if_missing() -> Result<PathBuf, ConfigError> {
        let path = Self::config_path();
        if path.exists() {
            return Ok(path);
        }
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|source| ConfigError::Write {
                path: parent.to_path_buf(),
                source,
            })?;
        }
        let content = toml::to_string_pretty(&Self::default()).unwrap_or_default();
        std::fs::write(&path, content).map_err(|source| ConfigError::Write {
            path: path.clone(),
            source,
        })?;
        Ok(path)
    }

    pub fn validate(&self) -> Result<(), ConfigError> {
        if !self.url.starts_with("https://") {
            return Err(ConfigError::InvalidUrl(self.url.clone()));
        }
        Ok(())
    }

    pub fn load_custom_css(&self) -> Option<String> {
        let path = self.custom_css_path.as_ref()?;
        std::fs::read_to_string(path).ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_config_uses_modern_teams_domain() {
        let cfg = Config::default();
        assert_eq!(cfg.url, "https://teams.cloud.microsoft");
        assert!(cfg.validate().is_ok());
    }

    #[test]
    fn rejects_non_https_url() {
        let cfg = Config {
            url: "http://teams.cloud.microsoft".to_owned(),
            ..Config::default()
        };
        assert!(cfg.validate().is_err());
    }

    #[test]
    fn parses_partial_toml() {
        let cfg: Config = toml::from_str("browser = \"chromium\"\ntray = false\n")
            .expect("partial toml should deserialize");
        assert_eq!(cfg.browser, "chromium");
        assert!(!cfg.tray);
        assert_eq!(cfg.url, DEFAULT_TEAMS_URL);
    }
}
