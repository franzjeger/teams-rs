use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use thiserror::Error;

pub const DEFAULT_TEAMS_URL: &str = "https://teams.cloud.microsoft";
pub const DEFAULT_PROFILE: &str = "default";

const ALLOWED_TEAMS_HOSTS: &[&str] = &[
    "teams.cloud.microsoft",
    "teams.microsoft.com",
    "teams.live.com",
];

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
    #[error("invalid Teams URL '{0}': expected https:// or msteams:// for a Microsoft Teams host")]
    InvalidUrl(String),
    #[error("invalid profile name '{0}': use 1-48 ASCII letters, digits, '-' or '_'")]
    InvalidProfile(String),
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
    /// Enable PipeWire screen capture and PipeWire camera pipeline flags.
    pub pipewire: bool,
    /// Enable StatusNotifierItem system tray icon + DBusMenu via D-Bus.
    pub tray: bool,
    /// Start minimized to the system tray.
    pub start_minimized: bool,
    /// Automatically inhibit screen sleep/idle via XDG Portal during active calls.
    pub inhibit_in_meeting: bool,
    /// Register XDG GlobalShortcuts portal bindings (global mute & camera toggle).
    pub global_shortcuts: bool,
    /// Mirror web notifications to native org.freedesktop.Notifications with click-to-focus.
    pub native_notifications: bool,
    /// Optional Center Stage face-tracking toggle when aurora-camera-denoise is present.
    pub center_stage: Option<bool>,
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
            start_minimized: false,
            inhibit_in_meeting: true,
            global_shortcuts: true,
            native_notifications: true,
            center_stage: None,
            custom_css_path: None,
            extra_browser_args: Vec::new(),
        }
    }
}

pub fn validate_profile_name(profile: &str) -> Result<String, ConfigError> {
    let trimmed = profile.trim();
    if trimmed.is_empty() || trimmed.len() > 48 {
        return Err(ConfigError::InvalidProfile(profile.to_owned()));
    }
    if !trimmed
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return Err(ConfigError::InvalidProfile(profile.to_owned()));
    }
    Ok(trimmed.to_owned())
}

/// Validates and normalizes `msteams://` deep links and `https://` Teams URLs
/// to an allowlisted HTTPS Microsoft Teams URL, rejecting non-Teams origins.
pub fn normalize_teams_url(raw: &str) -> Result<String, ConfigError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err(ConfigError::InvalidUrl(raw.to_owned()));
    }

    if let Some(rest) = trimmed.strip_prefix("msteams://") {
        let rest = rest.trim_start_matches('/');
        if rest.is_empty() {
            return Ok(DEFAULT_TEAMS_URL.to_owned());
        }
        let first_seg = rest.split('/').next().unwrap_or("");
        if ALLOWED_TEAMS_HOSTS
            .iter()
            .any(|h| first_seg.eq_ignore_ascii_case(h))
        {
            // Upgrade legacy teams.microsoft.com deep links directly to teams.cloud.microsoft.
            let remainder = rest.strip_prefix(first_seg).unwrap_or("");
            if first_seg.eq_ignore_ascii_case("teams.live.com") {
                return Ok(format!("https://teams.live.com{remainder}"));
            }
            return Ok(format!("{DEFAULT_TEAMS_URL}{remainder}"));
        }
        // Deep links like msteams://l/meetup-join/... map onto teams.cloud.microsoft/l/...
        if first_seg.eq_ignore_ascii_case("l") || first_seg.eq_ignore_ascii_case("v2") {
            return Ok(format!("{DEFAULT_TEAMS_URL}/{rest}"));
        }
        return Err(ConfigError::InvalidUrl(raw.to_owned()));
    }

    if let Some(rest) = trimmed.strip_prefix("msteams:") {
        let rest = rest.trim_start_matches('/');
        if rest.is_empty() {
            return Ok(DEFAULT_TEAMS_URL.to_owned());
        }
        if rest.starts_with("l/") || rest.starts_with("v2/") {
            return Ok(format!("{DEFAULT_TEAMS_URL}/{rest}"));
        }
        return Err(ConfigError::InvalidUrl(raw.to_owned()));
    }

    if let Some(rest) = trimmed.strip_prefix("https://") {
        let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
        // Reject userinfo (@) or non-allowlisted hosts.
        if authority.contains('@') {
            return Err(ConfigError::InvalidUrl(raw.to_owned()));
        }
        let host = authority.split(':').next().unwrap_or("");
        let allowed = ALLOWED_TEAMS_HOSTS
            .iter()
            .any(|h| host.eq_ignore_ascii_case(h));
        if !allowed {
            return Err(ConfigError::InvalidUrl(raw.to_owned()));
        }
        return Ok(trimmed.to_owned());
    }

    Err(ConfigError::InvalidUrl(raw.to_owned()))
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

    pub fn profile_dir(profile: &str) -> PathBuf {
        if profile == DEFAULT_PROFILE {
            Self::data_dir().join("profile")
        } else {
            Self::data_dir().join("profiles").join(profile)
        }
    }

    pub fn runtime_dir() -> PathBuf {
        dirs::runtime_dir()
            .unwrap_or_else(std::env::temp_dir)
            .join("teams-rs")
    }

    pub fn control_socket_path(profile: &str) -> PathBuf {
        if profile == DEFAULT_PROFILE {
            Self::runtime_dir().join("control.sock")
        } else {
            Self::runtime_dir().join(format!("control-{profile}.sock"))
        }
    }

    pub fn wm_class(profile: &str) -> String {
        if profile == DEFAULT_PROFILE {
            "teams-rs".to_owned()
        } else {
            format!("teams-rs-{profile}")
        }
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
        let _ = normalize_teams_url(&self.url)?;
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
    fn rejects_non_teams_or_non_https_urls() {
        assert!(normalize_teams_url("http://teams.cloud.microsoft").is_err());
        assert!(normalize_teams_url("javascript:alert(1)").is_err());
        assert!(normalize_teams_url("https://evil.example/teams.cloud.microsoft").is_err());
        assert!(normalize_teams_url("https://teams.cloud.microsoft@evil.example/").is_err());
        assert!(normalize_teams_url("msteams://evil.example/phish").is_err());
    }

    #[test]
    fn normalizes_msteams_deep_links() {
        assert_eq!(
            normalize_teams_url("msteams://teams.microsoft.com/l/meetup-join/abc").unwrap(),
            "https://teams.cloud.microsoft/l/meetup-join/abc"
        );
        assert_eq!(
            normalize_teams_url("msteams:/l/chat/0/0?users=a@b.com").unwrap(),
            "https://teams.cloud.microsoft/l/chat/0/0?users=a@b.com"
        );
        assert_eq!(
            normalize_teams_url("msteams://l/meetup-join/123").unwrap(),
            "https://teams.cloud.microsoft/l/meetup-join/123"
        );
        assert_eq!(
            normalize_teams_url("https://teams.cloud.microsoft/v2/").unwrap(),
            "https://teams.cloud.microsoft/v2/"
        );
    }

    #[test]
    fn validates_profile_names_and_isolates_paths() {
        assert!(validate_profile_name("work-sybr").is_ok());
        assert!(validate_profile_name("../escape").is_err());
        assert!(validate_profile_name("a/b").is_err());
        assert!(validate_profile_name("").is_err());

        assert!(Config::profile_dir("default").ends_with("teams-rs/profile"));
        assert!(Config::profile_dir("kunde").ends_with("teams-rs/profiles/kunde"));
        assert!(Config::control_socket_path("default").ends_with("control.sock"));
        assert!(Config::control_socket_path("kunde").ends_with("control-kunde.sock"));
    }

    #[test]
    fn parses_partial_toml() {
        let cfg: Config =
            toml::from_str("browser = \"chromium\"\ntray = false\nstart_minimized = true\n")
                .expect("partial toml should deserialize");
        assert_eq!(cfg.browser, "chromium");
        assert!(!cfg.tray);
        assert!(cfg.start_minimized);
        assert_eq!(cfg.url, DEFAULT_TEAMS_URL);
    }
}
