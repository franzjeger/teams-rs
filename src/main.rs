mod browser;
mod cdp;
mod config;
mod desktop;
mod install;
mod ipc;

use std::process::ExitCode;
use std::sync::Arc;

use clap::{Parser, Subcommand};
use tokio::sync::{RwLock, mpsc};
use tracing::{error, info, warn};
use tracing_subscriber::EnvFilter;

use crate::browser::{
    browser_version, discover_browser, is_wayland_session, launch_browser, list_available_backends,
};
use crate::cdp::{CdpConfig, TeamsCommand, TeamsEvent, TeamsState, run_cdp_loop};
use crate::config::Config;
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
    /// Override browser backend (e.g. "chromium", "google-chrome-stable", "flatpak:com.google.Chrome")
    #[arg(long, global = true)]
    browser: Option<String>,

    /// Override Teams URL (default: https://teams.cloud.microsoft)
    #[arg(long, global = true)]
    url: Option<String>,

    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Print live status from a running teams-rs instance
    Status,
    /// Bring the running Teams window to the front
    Raise,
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
    /// Inspect browser backends, Wayland/PipeWire session, and config paths
    Doctor,
    /// Write a default config.toml if one does not exist
    InitConfig,
    /// Install XDG desktop entry, icon, and systemd user service
    InstallDesktop,
    /// Remove XDG desktop entry, icon, and systemd user service
    UninstallDesktop,
}

#[tokio::main]
async fn main() -> ExitCode {
    init_tracing();
    let cli = Cli::parse();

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
    if let Some(url) = cli.url {
        cfg.url = url;
        if let Err(err) = cfg.validate() {
            eprintln!("error: {err}");
            return ExitCode::FAILURE;
        }
    }

    match cli.command {
        None => run_host(cfg).await,
        Some(Command::Status) => run_ipc_command(IpcRequest::Status).await,
        Some(Command::Raise) => run_ipc_command(IpcRequest::Raise).await,
        Some(Command::ToggleMute) => run_ipc_command(IpcRequest::ToggleMute).await,
        Some(Command::ToggleCamera) => run_ipc_command(IpcRequest::ToggleCamera).await,
        Some(Command::LeaveCall) => run_ipc_command(IpcRequest::LeaveCall).await,
        Some(Command::Reload) => run_ipc_command(IpcRequest::Reload).await,
        Some(Command::Quit) => run_ipc_command(IpcRequest::Quit).await,
        Some(Command::Doctor) => run_doctor(&cfg),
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
                println!("Installed icon:          {}", paths.icon_path.display());
                println!("Installed user unit:     {}", paths.systemd_unit.display());
                println!(
                    "Tip: run `systemctl --user daemon-reload` to enable autostart if desired."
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

async fn run_ipc_command(req: IpcRequest) -> ExitCode {
    match send_request(&req).await {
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

fn run_doctor(cfg: &Config) -> ExitCode {
    println!("teams-rs {}", env!("CARGO_PKG_VERSION"));
    println!("  Teams URL:       {}", cfg.url);
    println!("  Config path:     {}", Config::config_path().display());
    println!("  Profile dir:     {}", Config::profile_dir().display());
    println!(
        "  Control socket:  {}",
        Config::control_socket_path().display()
    );
    println!(
        "  Session:         {}",
        if is_wayland_session() {
            "Wayland"
        } else {
            "X11 / headless"
        }
    );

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

async fn run_host(cfg: Config) -> ExitCode {
    // Single-instance check: if an instance is already running, raise its window and exit.
    if send_request(&IpcRequest::Raise).await.is_ok() {
        info!("existing teams-rs instance raised");
        return ExitCode::SUCCESS;
    }

    let ipc_server = match IpcServer::bind() {
        Ok(s) => s,
        Err(err) => {
            error!(%err, "failed to bind control socket");
            eprintln!("error: {err}");
            return ExitCode::FAILURE;
        }
    };

    let mut browser = match launch_browser(&cfg).await {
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
    let (quit_tx, mut quit_rx) = mpsc::channel::<()>(1);

    let desktop_handle = tokio::spawn(run_desktop_loop(
        cfg.clone(),
        Arc::clone(&state),
        cmd_tx.clone(),
        event_rx,
    ));

    let ipc_handle = tokio::spawn(ipc_server.run(Arc::clone(&state), cmd_tx.clone(), quit_tx));

    let cdp_cfg = CdpConfig {
        ws_url: browser.endpoint.ws_url(),
        native_notifications: cfg.native_notifications,
        custom_css: cfg.load_custom_css(),
    };
    let cdp_handle = tokio::spawn(run_cdp_loop(cdp_cfg, Arc::clone(&state), cmd_rx, event_tx));

    let mut cdp_handle = cdp_handle;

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
            info!("received quit command over IPC");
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
