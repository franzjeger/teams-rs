use std::ffi::OsStr;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::{Duration, SystemTime};

use thiserror::Error;
use tokio::process::{Child, Command};
use tracing::{debug, info, warn};

use crate::config::Config;

const NATIVE_BROWSER_CANDIDATES: &[&str] = &[
    "chromium",
    "google-chrome-stable",
    "google-chrome",
    "chromium-browser",
    "microsoft-edge-stable",
    "microsoft-edge",
    "brave",
    "brave-browser",
];

const FLATPAK_BROWSER_CANDIDATES: &[&str] = &[
    "com.google.Chrome",
    "org.chromium.Chromium",
    "com.microsoft.Edge",
    "com.brave.Browser",
];

#[derive(Debug, Error)]
pub enum BrowserError {
    #[error(
        "no supported Chromium-based browser found (install chromium, google-chrome, microsoft-edge, or Flatpak com.google.Chrome)"
    )]
    NotFound,
    #[error("configured browser '{0}' could not be found")]
    ConfiguredNotFound(String),
    #[error("failed to prepare isolated profile directory {path}: {source}")]
    ProfileSetup {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("failed to launch browser: {0}")]
    Launch(#[from] std::io::Error),
    #[error("timed out waiting for Chromium CDP endpoint (DevToolsActivePort)")]
    CdpTimeout,
    #[error("invalid DevToolsActivePort file at {0}")]
    InvalidDevToolsFile(PathBuf),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BrowserBackend {
    Native(PathBuf),
    Flatpak(String),
}

impl std::fmt::Display for BrowserBackend {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Native(path) => write!(f, "native ({})", path.display()),
            Self::Flatpak(app_id) => write!(f, "flatpak ({app_id})"),
        }
    }
}

#[derive(Debug, Clone)]
pub struct CdpEndpoint {
    pub port: u16,
    pub ws_path: String,
}

impl CdpEndpoint {
    pub fn ws_url(&self) -> String {
        format!("ws://127.0.0.1:{}{}", self.port, self.ws_path)
    }
}

pub struct BrowserProcess {
    pub child: Child,
    pub endpoint: CdpEndpoint,
}

impl BrowserProcess {
    /// Gracefully terminates the supervised browser process if still running.
    pub async fn shutdown(&mut self) {
        if let Ok(None) = self.child.try_wait() {
            debug!("terminating supervised browser process");
            let _ = self.child.start_kill();
            let _ = tokio::time::timeout(Duration::from_secs(3), self.child.wait()).await;
        }
    }
}

pub fn discover_browser(preference: &str) -> Result<BrowserBackend, BrowserError> {
    let trimmed = preference.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("auto") {
        for candidate in NATIVE_BROWSER_CANDIDATES {
            if let Some(path) = find_in_path(candidate) {
                return Ok(BrowserBackend::Native(path));
            }
        }
        for app_id in FLATPAK_BROWSER_CANDIDATES {
            if flatpak_app_installed(app_id) {
                return Ok(BrowserBackend::Flatpak((*app_id).to_owned()));
            }
        }
        return Err(BrowserError::NotFound);
    }

    if let Some(app_id) = trimmed.strip_prefix("flatpak:") {
        if flatpak_app_installed(app_id) {
            return Ok(BrowserBackend::Flatpak(app_id.to_owned()));
        }
        return Err(BrowserError::ConfiguredNotFound(trimmed.to_owned()));
    }

    let path = PathBuf::from(trimmed);
    if path.is_absolute() && path.is_file() {
        return Ok(BrowserBackend::Native(path));
    }
    if let Some(found) = find_in_path(trimmed) {
        return Ok(BrowserBackend::Native(found));
    }
    Err(BrowserError::ConfiguredNotFound(trimmed.to_owned()))
}

pub fn list_available_backends() -> Vec<BrowserBackend> {
    let mut found = Vec::new();
    for candidate in NATIVE_BROWSER_CANDIDATES {
        if let Some(path) = find_in_path(candidate) {
            found.push(BrowserBackend::Native(path));
        }
    }
    for app_id in FLATPAK_BROWSER_CANDIDATES {
        if flatpak_app_installed(app_id) {
            found.push(BrowserBackend::Flatpak((*app_id).to_owned()));
        }
    }
    found
}

pub fn find_in_path(bin: &str) -> Option<PathBuf> {
    let path_var = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_var) {
        let candidate = dir.join(bin);
        if is_executable(&candidate) {
            return Some(candidate);
        }
    }
    None
}

fn is_executable(path: &Path) -> bool {
    std::fs::metadata(path)
        .map(|meta| meta.is_file() && (meta.permissions().mode() & 0o111 != 0))
        .unwrap_or(false)
}

fn flatpak_app_installed(app_id: &str) -> bool {
    if find_in_path("flatpak").is_none() {
        return false;
    }
    std::process::Command::new("flatpak")
        .args(["info", app_id])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

fn ensure_private_dir(path: &Path) -> Result<(), BrowserError> {
    std::fs::create_dir_all(path).map_err(|source| BrowserError::ProfileSetup {
        path: path.to_path_buf(),
        source,
    })?;
    // Restrict profile & DevToolsActivePort visibility to the current user only.
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700)).map_err(|source| {
        BrowserError::ProfileSetup {
            path: path.to_path_buf(),
            source,
        }
    })?;
    Ok(())
}

fn build_chromium_args(
    cfg: &Config,
    profile_name: &str,
    profile_dir: &Path,
    launch_url: &str,
) -> Vec<String> {
    let wm_class = Config::wm_class(profile_name);
    let mut args = vec![
        format!("--app={launch_url}"),
        format!("--user-data-dir={}", profile_dir.display()),
        format!("--class={wm_class}"),
        format!("--name={wm_class}"),
        "--remote-debugging-port=0".to_owned(),
        "--remote-allow-origins=http://127.0.0.1".to_owned(),
        "--no-first-run".to_owned(),
        "--no-default-browser-check".to_owned(),
        "--disable-background-timer-throttling".to_owned(),
        "--disable-renderer-backgrounding".to_owned(),
    ];

    let mut features: Vec<&str> = Vec::new();
    let on_wayland = cfg.wayland && std::env::var_os("WAYLAND_DISPLAY").is_some();
    if on_wayland {
        args.push("--ozone-platform=wayland".to_owned());
        features.push("WaylandWindowDecorations");
    }
    if cfg.pipewire {
        features.push("WebRTCPipeWireCapturer");
        // Route camera capture through PipeWire (org.freedesktop.portal.Camera) instead of raw
        // V4L2 so PipeWire camera filters (e.g. libcamera / Apple Silicon aurora-camera-denoise
        // ANE+AVE denoising & Center Stage framing) are used automatically.
        features.push("WebRtcPipeWireCamera");
    }
    if !features.is_empty() {
        args.push(format!("--enable-features={}", features.join(",")));
    }

    args.extend(cfg.extra_browser_args.iter().cloned());
    args
}

pub async fn launch_browser(
    cfg: &Config,
    profile_name: &str,
    launch_url: &str,
) -> Result<BrowserProcess, BrowserError> {
    let backend = discover_browser(&cfg.browser)?;
    let profile_dir = Config::profile_dir(profile_name);
    ensure_private_dir(&profile_dir)?;

    let active_port_file = profile_dir.join("DevToolsActivePort");
    // Remove stale DevToolsActivePort from any previous crashed run before launch.
    let _ = std::fs::remove_file(&active_port_file);
    let launch_started = SystemTime::now();

    let chrome_args = build_chromium_args(cfg, profile_name, &profile_dir, launch_url);
    info!(%backend, profile = profile_name, url = launch_url, "launching isolated Chromium Teams host");

    let mut cmd = match &backend {
        BrowserBackend::Native(bin) => {
            let mut c = Command::new(bin);
            c.env("CHROME_DESKTOP", "teams-rs.desktop");
            c.args(&chrome_args);
            c
        }
        BrowserBackend::Flatpak(app_id) => {
            let mut c = Command::new("flatpak");
            c.arg("run")
                .arg("--env=CHROME_DESKTOP=teams-rs.desktop")
                .arg(format!("--filesystem={}", profile_dir.display()))
                .arg(app_id)
                .args(&chrome_args);
            c
        }
    };

    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true);

    let mut child = cmd.spawn()?;
    let endpoint = wait_for_cdp_endpoint(&active_port_file, launch_started, &mut child).await?;

    Ok(BrowserProcess { child, endpoint })
}

async fn wait_for_cdp_endpoint(
    active_port_file: &Path,
    launch_started: SystemTime,
    child: &mut Child,
) -> Result<CdpEndpoint, BrowserError> {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
    while tokio::time::Instant::now() < deadline {
        if let Ok(Some(status)) = child.try_wait() {
            warn!(?status, "browser exited before exposing DevToolsActivePort");
            return Err(BrowserError::CdpTimeout);
        }
        if let Ok(meta) = tokio::fs::metadata(active_port_file).await {
            let is_fresh = meta
                .modified()
                .ok()
                .and_then(|mtime| mtime.duration_since(launch_started).ok())
                .is_some();
            if is_fresh || meta.len() > 0 {
                if let Ok(raw) = tokio::fs::read_to_string(active_port_file).await {
                    if let Ok(ep) = parse_devtools_active_port(&raw, active_port_file) {
                        return Ok(ep);
                    }
                }
            }
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    Err(BrowserError::CdpTimeout)
}

pub fn parse_devtools_active_port(raw: &str, path: &Path) -> Result<CdpEndpoint, BrowserError> {
    let mut lines = raw.lines().map(str::trim).filter(|l| !l.is_empty());
    let port_str = lines
        .next()
        .ok_or_else(|| BrowserError::InvalidDevToolsFile(path.to_path_buf()))?;
    let ws_path = lines
        .next()
        .ok_or_else(|| BrowserError::InvalidDevToolsFile(path.to_path_buf()))?;
    let port: u16 = port_str
        .parse()
        .map_err(|_| BrowserError::InvalidDevToolsFile(path.to_path_buf()))?;
    if !ws_path.starts_with('/') {
        return Err(BrowserError::InvalidDevToolsFile(path.to_path_buf()));
    }
    Ok(CdpEndpoint {
        port,
        ws_path: ws_path.to_owned(),
    })
}

pub fn browser_version(backend: &BrowserBackend) -> Option<String> {
    match backend {
        BrowserBackend::Native(bin) => {
            let output = std::process::Command::new(bin)
                .arg("--version")
                .output()
                .ok()?;
            if !output.status.success() {
                return None;
            }
            let text = String::from_utf8_lossy(&output.stdout).trim().to_owned();
            if text.is_empty() { None } else { Some(text) }
        }
        BrowserBackend::Flatpak(app_id) => {
            let output = std::process::Command::new("flatpak")
                .args(["info", app_id])
                .output()
                .ok()?;
            if !output.status.success() {
                return None;
            }
            let text = String::from_utf8_lossy(&output.stdout);
            text.lines()
                .find_map(|line| line.trim().strip_prefix("Version:"))
                .map(|v| v.trim().to_owned())
                .filter(|v| !v.is_empty())
        }
    }
}

pub fn is_wayland_session() -> bool {
    std::env::var_os(OsStr::new("WAYLAND_DISPLAY")).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_devtools_active_port() {
        let raw = "37163\n/devtools/browser/884b051c-ab55-4636-ac2b-52e23bbf2abb\n";
        let ep = parse_devtools_active_port(raw, Path::new("/tmp/DevToolsActivePort"))
            .expect("valid active port file");
        assert_eq!(ep.port, 37163);
        assert_eq!(
            ep.ws_url(),
            "ws://127.0.0.1:37163/devtools/browser/884b051c-ab55-4636-ac2b-52e23bbf2abb"
        );
    }

    #[test]
    fn rejects_malformed_devtools_file() {
        assert!(parse_devtools_active_port("not-a-port\n/foo", Path::new("p")).is_err());
        assert!(parse_devtools_active_port("9222\nno-leading-slash", Path::new("p")).is_err());
    }

    #[test]
    fn builds_isolated_app_args_per_profile() {
        let cfg = Config::default();
        let args = build_chromium_args(
            &cfg,
            "kunde",
            Path::new("/tmp/teams-profile"),
            "https://teams.cloud.microsoft",
        );
        assert!(
            args.iter()
                .any(|a| a == "--app=https://teams.cloud.microsoft")
        );
        assert!(args.iter().any(|a| a == "--remote-debugging-port=0"));
        assert!(args.iter().any(|a| a == "--class=teams-rs-kunde"));
        assert!(
            args.iter()
                .any(|a| a.starts_with("--enable-features=") && a.contains("WebRtcPipeWireCamera"))
        );
    }
}
