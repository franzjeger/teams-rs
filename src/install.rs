use std::path::{Path, PathBuf};
use std::process::Command;

use thiserror::Error;

use crate::browser::find_in_path;
use crate::desktop::PLASMOID_ID;

const ICON_SVG: &str = include_str!("../assets/teams-rs.svg");
const PLASMOID_METADATA: &str =
    include_str!("../plasmoid/io.github.franzjeger.TeamsRs/metadata.json");
const PLASMOID_MAIN_QML: &str =
    include_str!("../plasmoid/io.github.franzjeger.TeamsRs/contents/ui/main.qml");
const PLASMOID_COMPACT_QML: &str =
    include_str!("../plasmoid/io.github.franzjeger.TeamsRs/contents/ui/CompactRepresentation.qml");
const PLASMOID_FULL_QML: &str =
    include_str!("../plasmoid/io.github.franzjeger.TeamsRs/contents/ui/FullRepresentation.qml");

const PNG_SIZES: &[u32] = &[32, 48, 128, 256];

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
    pub png_icons_generated: usize,
    pub plasmoid_dir: PathBuf,
    pub systemd_unit: PathBuf,
    pub registered_msteams_handler: bool,
}

fn data_dir() -> PathBuf {
    dirs::data_local_dir().unwrap_or_else(|| PathBuf::from(".local/share"))
}

fn desktop_entry_path() -> PathBuf {
    data_dir().join("applications").join("teams-rs.desktop")
}

/// Chromium `--app=https://teams.cloud.microsoft` sets its Wayland `xdg_toplevel.app_id`
/// to `chrome-teams.cloud.microsoft__-Default`. KWin 6 Wayland resolves window & taskbar
/// icons strictly by `<app_id>.desktop` filename rather than `StartupWMClass`.
fn wayland_app_id_desktop_path() -> PathBuf {
    data_dir()
        .join("applications")
        .join("chrome-teams.cloud.microsoft__-Default.desktop")
}

fn icon_svg_path() -> PathBuf {
    data_dir()
        .join("icons")
        .join("hicolor")
        .join("scalable")
        .join("apps")
        .join("teams-rs.svg")
}

fn icon_png_path(size: u32) -> PathBuf {
    data_dir()
        .join("icons")
        .join("hicolor")
        .join(format!("{size}x{size}"))
        .join("apps")
        .join("teams-rs.png")
}

fn plasmoid_dir_path() -> PathBuf {
    data_dir()
        .join("plasma")
        .join("plasmoids")
        .join(PLASMOID_ID)
}

fn systemd_unit_path() -> PathBuf {
    dirs::config_dir()
        .unwrap_or_else(|| PathBuf::from(".config"))
        .join("systemd")
        .join("user")
        .join("teams-rs.service")
}

fn write_file_creating_parents(path: &Path, content: &str) -> Result<(), InstallError> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|source| InstallError::Io {
            path: parent.to_path_buf(),
            source,
        })?;
    }
    std::fs::write(path, content).map_err(|source| InstallError::Io {
        path: path.to_path_buf(),
        source,
    })
}

pub fn install_desktop_integration() -> Result<InstalledPaths, InstallError> {
    let exe = std::env::current_exe().map_err(InstallError::CurrentExe)?;
    let exe_str = exe.display();

    // Chromium --app=https://teams.cloud.microsoft sets Wayland app_id to
    // chrome-teams.cloud.microsoft__-Default; matching StartupWMClass binds KWin's
    // titlebar icon, taskbar grouping, and dock launcher cleanly to teams-rs.
    let desktop = format!(
        "[Desktop Entry]\n\
         Type=Application\n\
         Name=Microsoft Teams\n\
         GenericName=Team Collaboration\n\
         Comment=Modern Rust host for Microsoft Teams (teams.cloud.microsoft)\n\
         Exec={exe_str} %u\n\
         Icon=teams-rs\n\
         Terminal=false\n\
         Categories=Network;InstantMessaging;VideoConference;\n\
         StartupWMClass=chrome-teams.cloud.microsoft__-Default\n\
         StartupNotify=true\n\
         MimeType=x-scheme-handler/msteams;\n\
         Actions=ToggleWindow;ToggleMute;ToggleCamera;\n\
         \n\
         [Desktop Action ToggleWindow]\n\
         Name=Show / Hide Microsoft Teams\n\
         Exec={exe_str} toggle\n\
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

    let wayland_alias = format!(
        "[Desktop Entry]\n\
         Type=Application\n\
         Name=Microsoft Teams\n\
         GenericName=Team Collaboration\n\
         Comment=Modern Rust host for Microsoft Teams (teams.cloud.microsoft)\n\
         Exec={exe_str} %u\n\
         Icon=teams-rs\n\
         Terminal=false\n\
         NoDisplay=true\n\
         Categories=Network;InstantMessaging;VideoConference;\n\
         StartupWMClass=chrome-teams.cloud.microsoft__-Default\n"
    );

    let desktop_entry = desktop_entry_path();
    let wayland_alias_path = wayland_app_id_desktop_path();
    let icon_dest = icon_svg_path();
    let systemd_unit = systemd_unit_path();
    let plasmoid_dir = plasmoid_dir_path();

    write_file_creating_parents(&desktop_entry, &desktop)?;
    write_file_creating_parents(&wayland_alias_path, &wayland_alias)?;
    write_file_creating_parents(&icon_dest, ICON_SVG)?;
    let png_icons_generated = render_raster_icons(&icon_dest);

    write_file_creating_parents(&plasmoid_dir.join("metadata.json"), PLASMOID_METADATA)?;
    write_file_creating_parents(
        &plasmoid_dir.join("contents/ui/main.qml"),
        PLASMOID_MAIN_QML,
    )?;
    write_file_creating_parents(
        &plasmoid_dir.join("contents/ui/CompactRepresentation.qml"),
        PLASMOID_COMPACT_QML,
    )?;
    write_file_creating_parents(
        &plasmoid_dir.join("contents/ui/FullRepresentation.qml"),
        PLASMOID_FULL_QML,
    )?;

    write_file_creating_parents(&systemd_unit, &unit)?;

    let registered_msteams_handler = register_msteams_scheme();
    refresh_caches(&desktop_entry);

    Ok(InstalledPaths {
        desktop_entry,
        icon_path: icon_dest,
        png_icons_generated,
        plasmoid_dir,
        systemd_unit,
        registered_msteams_handler,
    })
}

fn render_raster_icons(svg_path: &Path) -> usize {
    let Some(rsvg) = find_in_path("rsvg-convert") else {
        return 0;
    };
    let mut count = 0;
    for &size in PNG_SIZES {
        let dest = icon_png_path(size);
        if let Some(parent) = dest.parent() {
            if std::fs::create_dir_all(parent).is_err() {
                continue;
            }
        }
        let s = size.to_string();
        let ok = Command::new(&rsvg)
            .args(["-w", &s, "-h", &s, "-o"])
            .arg(&dest)
            .arg(svg_path)
            .status()
            .map(|st| st.success())
            .unwrap_or(false);
        if ok {
            count += 1;
        }
    }
    count
}

fn register_msteams_scheme() -> bool {
    let Some(xdg_mime) = find_in_path("xdg-mime") else {
        return false;
    };
    Command::new(xdg_mime)
        .args(["default", "teams-rs.desktop", "x-scheme-handler/msteams"])
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

fn refresh_caches(desktop_entry: &Path) {
    if let Some(update_db) = find_in_path("update-desktop-database") {
        if let Some(dir) = desktop_entry.parent() {
            let _ = Command::new(update_db).arg(dir).status();
        }
    }
    if let Some(icon_cache) = find_in_path("gtk-update-icon-cache") {
        let hicolor = data_dir().join("icons").join("hicolor");
        let _ = Command::new(icon_cache)
            .args(["-f", "-t"])
            .arg(hicolor)
            .status();
    }
    if let Some(kbuild) = find_in_path("kbuildsycoca6") {
        let _ = Command::new(kbuild).status();
    }
    if let Some(systemctl) = find_in_path("systemctl") {
        let _ = Command::new(systemctl)
            .args(["--user", "daemon-reload"])
            .status();
    }
}

pub fn uninstall_desktop_integration() {
    for path in [
        desktop_entry_path(),
        wayland_app_id_desktop_path(),
        icon_svg_path(),
        systemd_unit_path(),
    ] {
        if path.exists() {
            let _ = std::fs::remove_file(&path);
        }
    }
    for &size in PNG_SIZES {
        let png = icon_png_path(size);
        if png.exists() {
            let _ = std::fs::remove_file(png);
        }
    }
    let plasmoid = plasmoid_dir_path();
    if plasmoid.exists() {
        let _ = std::fs::remove_dir_all(plasmoid);
    }
}
