use std::path::PathBuf;

use thiserror::Error;

const ICON_SVG: &str = include_str!("../assets/teams-rs.svg");

#[derive(Debug, Error)]
pub enum InstallError {
    #[error("failed to resolve current executable path: {0}")]
    CurrentExe(#[source] std::io::Error),
    #[error("failed to write {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
}

pub struct InstalledPaths {
    pub desktop_entry: PathBuf,
    pub icon_path: PathBuf,
    pub systemd_unit: PathBuf,
}

fn desktop_entry_path() -> PathBuf {
    dirs::data_local_dir()
        .unwrap_or_else(|| PathBuf::from(".local/share"))
        .join("applications")
        .join("teams-rs.desktop")
}

fn icon_path() -> PathBuf {
    dirs::data_local_dir()
        .unwrap_or_else(|| PathBuf::from(".local/share"))
        .join("icons")
        .join("hicolor")
        .join("scalable")
        .join("apps")
        .join("teams-rs.svg")
}

fn systemd_unit_path() -> PathBuf {
    dirs::config_dir()
        .unwrap_or_else(|| PathBuf::from(".config"))
        .join("systemd")
        .join("user")
        .join("teams-rs.service")
}

fn write_file_creating_parents(path: &PathBuf, content: &str) -> Result<(), InstallError> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|source| InstallError::Io {
            path: parent.to_path_buf(),
            source,
        })?;
    }
    std::fs::write(path, content).map_err(|source| InstallError::Io {
        path: path.clone(),
        source,
    })
}

pub fn install_desktop_integration() -> Result<InstalledPaths, InstallError> {
    let exe = std::env::current_exe().map_err(InstallError::CurrentExe)?;
    let exe_str = exe.display();

    let desktop = format!(
        "[Desktop Entry]\n\
         Type=Application\n\
         Name=Microsoft Teams\n\
         GenericName=Team Collaboration\n\
         Comment=Modern Rust host for Microsoft Teams (teams.cloud.microsoft)\n\
         Exec={exe_str}\n\
         Icon=teams-rs\n\
         Terminal=false\n\
         Categories=Network;InstantMessaging;VideoConference;\n\
         StartupWMClass=teams-rs\n\
         StartupNotify=true\n\
         MimeType=x-scheme-handler/msteams;\n\
         Actions=ToggleMute;ToggleCamera;\n\
         \n\
         [Desktop Action ToggleMute]\n\
         Name=Toggle Microphone Mute\n\
         Exec={exe_str} toggle-mute\n\
         \n\
         [Desktop Action ToggleCamera]\n\
         Name=Toggle Camera\n\
         Exec={exe_str} toggle-camera\n"
    );

    let unit = format!(
        "[Unit]\n\
         Description=Microsoft Teams Linux Host (teams-rs)\n\
         PartOf=graphical-session.target\n\
         After=graphical-session.target\n\
         \n\
         [Service]\n\
         Type=simple\n\
         ExecStart={exe_str}\n\
         Restart=on-failure\n\
         RestartSec=5\n\
         \n\
         [Install]\n\
         WantedBy=graphical-session.target\n"
    );

    let desktop_entry = desktop_entry_path();
    let icon_dest = icon_path();
    let systemd_unit = systemd_unit_path();

    write_file_creating_parents(&desktop_entry, &desktop)?;
    write_file_creating_parents(&icon_dest, ICON_SVG)?;
    write_file_creating_parents(&systemd_unit, &unit)?;

    Ok(InstalledPaths {
        desktop_entry,
        icon_path: icon_dest,
        systemd_unit,
    })
}

pub fn uninstall_desktop_integration() {
    for path in [desktop_entry_path(), icon_path(), systemd_unit_path()] {
        if path.exists() {
            let _ = std::fs::remove_file(&path);
        }
    }
}
