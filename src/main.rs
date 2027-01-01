mod browser;
mod camera;
mod cdp;
mod config;
mod desktop;
mod install;
mod ipc;

use std::process::ExitCode;
use std::sync::Arc;

use clap::{Parser, Subcommand, ValueEnum};
use tokio::sync::{RwLock, mpsc};
use tracing::{error, info, warn};
use tracing_subscriber::EnvFilter;

use crate::browser::{
    browser_version, discover_browser, is_wayland_session, launch_browser, list_available_backends,
};
use crate::cdp::{CdpConfig, TeamsCommand, TeamsEvent, TeamsState, run_cdp_loop};
use crate::config::{Config, DEFAULT_PROFILE, normalize_teams_url, validate_profile_name};
use crate::desktop::run_desktop_loop;
use crate::install::{install_desktop_integration, uninstall_desktop_integration};
use crate::ipc::{IpcRequest, IpcResponse, IpcServer, send_request};

#[derive(Debug, Parser)]
#[command(
    name = "teams-rs",
    version,
    about = "Modern pure-Rust Linux host for Microsoft Teams (teams.cloud.microsoft)"
)]
struct Cli {
    /// Isolated profile / tenant name (default: "default")
    #[arg(long, global = true, default_value = DEFAULT_PROFILE)]
    profile: String,

    /// Override browser backend (e.g. "chromium", "google-chrome-stable", "flatpak:com.google.Chrome")
    #[arg(long, global = true)]
    browser: Option<String>,

    /// Override Teams URL (default: https://teams.cloud.microsoft)
    #[arg(long, global = true)]
    url: Option<String>,

    /// Start minimized in the system tray
    #[arg(long, global = true)]
    minimized: bool,

    /// Optional msteams:// or https://teams.cloud.microsoft/... link to open
    #[arg(value_name = "MSTEAMS_URL")]
    open_url: Option<String>,

    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Print live status from a running teams-rs instance
    Status,
    /// Bring the running Teams window to the front
    Raise,
    /// Minimize the running Teams window to the system tray
    Hide,
    /// Toggle Teams window visibility (show / hide)
    Toggle,
    /// Open a Teams meeting or chat URL (msteams:// or https://teams.cloud.microsoft/...)
    Open { url: String },
    /// Toggle microphone mute in the active Teams call
    ToggleMute,
    /// Toggle camera in the active Teams call
    ToggleCamera,
    /// Leave the active Teams call
    LeaveCall,
    /// Reload the Teams web app
    Reload,
    /// Cleanly stop the running teams-rs instance
    Quit,
    /// Control PipeWire / Apple Silicon Center Stage camera pipeline (aurora-camera-denoise)
    Camera {
        #[command(subcommand)]
        action: CameraCommand,
    },
    /// Inspect browser backends, PipeWire camera pipeline, Wayland session, and paths
    Doctor,
    /// Write a default config.toml if one does not exist
    InitConfig,
    /// Install XDG desktop entry (%u msteams:// handler), icon, and systemd user service
    InstallDesktop,
    /// Remove XDG desktop entry, icon, and systemd user service
    UninstallDesktop,
}

#[derive(Debug, Subcommand)]
enum CameraCommand {
    /// Print live aurora-camera-denoise & Center Stage status
    Status,
    /// Control Center Stage automatic face tracking
    Framing { mode: ToggleMode },
    /// Control hardware PipeWire camera background blur
    Background { mode: BackgroundMode },
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum ToggleMode {
    On,
    Off,
    Toggle,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum BackgroundMode {
    Off,
    Blur,
}

#[tokio::main]
async fn main() -> ExitCode {
    init_tracing();
    let cli = Cli::parse();

    let profile = match validate_profile_name(&cli.profile) {
        Ok(p) => p,
        Err(err) => {
            eprintln!("error: {err}");
            return ExitCode::FAILURE;
        }
    };

    let mut cfg = match Config::load() {
        Ok(c) => c,
        Err(err) => {
            error!(%err, "configuration error");
            eprintln!("error: {err}");
            return ExitCode::FAILURE;
        }
    };
    if let Some(browser) = cli.browser {
        cfg.browser = browser;
    }
    if cli.minimized {
        cfg.start_minimized = true;
    }
    if let Some(url) = cli.url {
        match normalize_teams_url(&url) {
            Ok(normalized) => cfg.url = normalized,
            Err(err) => {
                eprintln!("error: {err}");
                return ExitCode::FAILURE;
            }
        }
    }

    match cli.command {
        None => {
            let open_url = match cli.open_url {
                Some(raw) => match normalize_teams_url(&raw) {
                    Ok(u) => Some(u),
                    Err(err) => {
                        eprintln!("error: {err}");
                        return ExitCode::FAILURE;
                    }
                },
                None => None,
            };
            run_host(cfg, profile, open_url).await
        }
        Some(Command::Status) => run_ipc_command(&profile, IpcRequest::Status).await,
        Some(Command::Raise) => run_ipc_command(&profile, IpcRequest::Raise).await,
        Some(Command::Hide) => run_ipc_command(&profile, IpcRequest::Hide).await,
        Some(Command::Toggle) => run_ipc_command(&profile, IpcRequest::ToggleVisibility).await,
        Some(Command::Open { url }) => match normalize_teams_url(&url) {
            Ok(normalized) => {
                if send_request(
                    &profile,
                    &IpcRequest::Navigate {
                        url: normalized.clone(),
                    },
                )
                .await
                .is_ok()
                {
                    ExitCode::SUCCESS
                } else {
                    run_host(cfg, profile, Some(normalized)).await
                }
            }
            Err(err) => {
                eprintln!("error: {err}");
                ExitCode::FAILURE
            }
        },
        Some(Command::ToggleMute) => run_ipc_command(&profile, IpcRequest::ToggleMute).await,
        Some(Command::ToggleCamera) => run_ipc_command(&profile, IpcRequest::ToggleCamera).await,
        Some(Command::LeaveCall) => run_ipc_command(&profile, IpcRequest::LeaveCall).await,
        Some(Command::Reload) => run_ipc_command(&profile, IpcRequest::Reload).await,
        Some(Command::Quit) => run_ipc_command(&profile, IpcRequest::Quit).await,
        Some(Command::Camera { action }) => run_camera_command(action),
        Some(Command::Doctor) => run_doctor(&cfg, &profile),
        Some(Command::InitConfig) => match Config::write_default_if_missing() {
            Ok(path) => {
                println!("Config ready at {}", path.display());
                ExitCode::SUCCESS
            }
            Err(err) => {
                eprintln!("error: {err}");
                ExitCode::FAILURE
            }
        },
        Some(Command::InstallDesktop) => match install_desktop_integration() {
            Ok(paths) => {
                println!("Installed desktop entry: {}", paths.desktop_entry.display());
                println!(
                    "Installed icon:          {} (+ {} PNG sizes)",
                    paths.icon_path.display(),
                    paths.png_icons_generated
                );
                println!("Installed Plasma applet: {}", paths.plasmoid_dir.display());
                println!("Installed user unit:     {}", paths.systemd_unit.display());
                if paths.registered_msteams_handler {
                    println!(
                        "Registered handler:      x-scheme-handler/msteams -> teams-rs.desktop"
                    );
                }
                println!(
                    "Tip: run `systemctl --user enable --now teams-rs` for autostart, or restart plasmashell to activate the Plasma 6 applet."
                );
                ExitCode::SUCCESS
            }
            Err(err) => {
                eprintln!("error: {err}");
                ExitCode::FAILURE
            }
        },
        Some(Command::UninstallDesktop) => {
            uninstall_desktop_integration();
            println!("Removed teams-rs desktop entry, icon, and user service.");
            ExitCode::SUCCESS
        }
    }
}

fn init_tracing() {
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_target(false)
        .init();
}

fn run_camera_command(action: CameraCommand) -> ExitCode {
    let arg = match action {
        CameraCommand::Status => "status",
        CameraCommand::Framing { mode } => match mode {
            ToggleMode::On => "framing=on",
            ToggleMode::Off => "framing=off",
            ToggleMode::Toggle => "framing=toggle",
        },
        CameraCommand::Background { mode } => match mode {
            BackgroundMode::Off => "background=off",
            BackgroundMode::Blur => "background=blur",
        },
    };
    match camera::run_ctl(arg) {
        Ok(out) => {
            println!("{out}");
            ExitCode::SUCCESS
        }
        Err(err) => {
            eprintln!("error: {err}");
            ExitCode::FAILURE
        }
    }
}

async fn run_ipc_command(profile: &str, req: IpcRequest) -> ExitCode {
    match send_request(profile, &req).await {
        Ok(IpcResponse::Ack) => ExitCode::SUCCESS,
        Ok(IpcResponse::Status { state }) => {
            println!(
                "{}",
                serde_json::to_string_pretty(&state).unwrap_or_else(|_| format!("{state:?}"))
            );
            ExitCode::SUCCESS
        }
        Ok(IpcResponse::Error { message }) => {
            eprintln!("error: {message}");
            ExitCode::FAILURE
        }
        Err(err) => {
            eprintln!("error: {err}");
            ExitCode::FAILURE
        }
    }
}

fn run_doctor(cfg: &Config, profile: &str) -> ExitCode {
    println!("teams-rs {}", env!("CARGO_PKG_VERSION"));
    println!("  Profile:         {profile}");
    println!("  Teams URL:       {}", cfg.url);
    println!("  Config path:     {}", Config::config_path().display());
    println!(
        "  Profile dir:     {}",
        Config::profile_dir(profile).display()
    );
    println!(
        "  Control socket:  {}",
        Config::control_socket_path(profile).display()
    );
    println!(
        "  Session:         {}",
        if is_wayland_session() {
            "Wayland"
        } else {
            "X11 / headless"
        }
    );

    if camera::has_aurora_denoise() {
        if let Some(conf) = camera::print_denoise_config() {
            println!("  Camera denoise:  {conf}");
        }
        if let Ok(ctl) = camera::run_ctl("status") {
            println!("  Camera status:   {ctl}");
        }
    } else {
        println!(
            "  PipeWire camera: {}",
            if cfg.pipewire {
                "enabled (WebRtcPipeWireCamera)"
            } else {
                "disabled"
            }
        );
    }

    let backends = list_available_backends();
    if backends.is_empty() {
        println!(
            "  Browsers found:  NONE (install chromium, google-chrome, or flatpak com.google.Chrome)"
        );
    } else {
        println!("  Browsers found:");
        for b in &backends {
            let ver = browser_version(b).unwrap_or_else(|| "unknown version".to_owned());
            println!("    - {b} [{ver}]");
        }
    }

    match discover_browser(&cfg.browser) {
        Ok(selected) => {
            println!("  Selected engine: {selected}");
            ExitCode::SUCCESS
        }
        Err(err) => {
            eprintln!("  Selected engine: ERROR ({err})");
            ExitCode::FAILURE
        }
    }
}

async fn run_host(cfg: Config, profile: String, open_url: Option<String>) -> ExitCode {
    // Single-instance handoff per profile: either navigate an active instance or raise it.
    if let Some(ref url) = open_url {
        if send_request(&profile, &IpcRequest::Navigate { url: url.clone() })
            .await
            .is_ok()
        {
            info!(%profile, %url, "forwarded Teams link to running instance");
            return ExitCode::SUCCESS;
        }
    } else if send_request(&profile, &IpcRequest::Raise).await.is_ok() {
        info!(%profile, "existing teams-rs instance raised");
        return ExitCode::SUCCESS;
    }

    if let Some(enabled) = cfg.center_stage {
        camera::sync_center_stage(enabled);
    }

    let ipc_server = match IpcServer::bind(&profile) {
        Ok(s) => s,
        Err(err) => {
            error!(%err, "failed to bind control socket");
            eprintln!("error: {err}");
            return ExitCode::FAILURE;
        }
    };

    let launch_url = open_url.as_deref().unwrap_or(&cfg.url);
    let mut browser = match launch_browser(&cfg, &profile, launch_url).await {
        Ok(b) => b,
        Err(err) => {
            error!(%err, "failed to start browser host");
            eprintln!("error: {err}");
            return ExitCode::FAILURE;
        }
    };

    let state = Arc::new(RwLock::new(TeamsState::default()));
    let (cmd_tx, cmd_rx) = mpsc::channel::<TeamsCommand>(32);
    let (event_tx, event_rx) = mpsc::channel::<TeamsEvent>(64);
    let (quit_tx, mut quit_rx) = mpsc::channel::<()>(2);

    let desktop_handle = tokio::spawn(run_desktop_loop(
        cfg.clone(),
        profile.clone(),
        Arc::clone(&state),
        cmd_tx.clone(),
        quit_tx.clone(),
        event_rx,
    ));

    let ipc_handle = tokio::spawn(ipc_server.run(Arc::clone(&state), cmd_tx.clone(), quit_tx));

    let cdp_cfg = CdpConfig {
        ws_url: browser.endpoint.ws_url(),
        native_notifications: cfg.native_notifications,
        start_minimized: cfg.start_minimized,
        custom_css: cfg.load_custom_css(),
    };
    let mut cdp_handle = tokio::spawn(run_cdp_loop(cdp_cfg, Arc::clone(&state), cmd_rx, event_tx));

    tokio::select! {
        status = browser.child.wait() => {
            info!(?status, "Teams browser window closed");
        }
        res = &mut cdp_handle => {
            if let Ok(Err(err)) = res {
                warn!(%err, "CDP loop terminated with error");
            }
        }
        _ = quit_rx.recv() => {
            info!("received quit command");
        }
        _ = shutdown_signal() => {
            info!("received shutdown signal");
        }
    }

    browser.shutdown().await;
    cdp_handle.abort();
    ipc_handle.abort();
    drop(cmd_tx);
    let _ = tokio::time::timeout(std::time::Duration::from_secs(2), desktop_handle).await;

    ExitCode::SUCCESS
}

async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    #[cfg(unix)]
    let terminate = async {
        if let Ok(mut sig) =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        {
            sig.recv().await;
        }
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        _ = ctrl_c => {},
        _ = terminate => {},
    }
}
