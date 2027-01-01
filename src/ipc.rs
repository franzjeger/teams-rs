use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use thiserror::Error;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::{RwLock, mpsc};
use tracing::{debug, warn};

use crate::cdp::{TeamsCommand, TeamsState};
use crate::config::Config;

#[derive(Debug, Error)]
pub enum IpcError {
    #[error("teams-rs is not currently running (no socket at {0})")]
    NotRunning(PathBuf),
    #[error("IPC I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("invalid IPC payload: {0}")]
    Json(#[from] serde_json::Error),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum IpcRequest {
    Raise,
    Hide,
    ToggleVisibility,
    Navigate { url: String },
    ToggleMute,
    ToggleCamera,
    LeaveCall,
    Reload,
    Status,
    Quit,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "ok", rename_all = "snake_case")]
pub enum IpcResponse {
    Ack,
    Status { state: TeamsState },
    Error { message: String },
}

pub struct IpcServer {
    listener: UnixListener,
    socket_path: PathBuf,
}

impl Drop for IpcServer {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.socket_path);
    }
}

impl IpcServer {
    pub fn bind(profile: &str) -> Result<Self, IpcError> {
        let runtime_dir = Config::runtime_dir();
        std::fs::create_dir_all(&runtime_dir)?;
        std::fs::set_permissions(&runtime_dir, std::fs::Permissions::from_mode(0o700))?;

        let socket_path = Config::control_socket_path(profile);
        if socket_path.exists() {
            let _ = std::fs::remove_file(&socket_path);
        }

        let listener = UnixListener::bind(&socket_path)?;
        std::fs::set_permissions(&socket_path, std::fs::Permissions::from_mode(0o600))?;

        Ok(Self {
            listener,
            socket_path,
        })
    }

    pub async fn run(
        self,
        state: Arc<RwLock<TeamsState>>,
        cmd_tx: mpsc::Sender<TeamsCommand>,
        quit_tx: mpsc::Sender<()>,
    ) {
        loop {
            match self.listener.accept().await {
                Ok((stream, _)) => {
                    let st = Arc::clone(&state);
                    let tx = cmd_tx.clone();
                    let qtx = quit_tx.clone();
                    tokio::spawn(async move {
                        handle_client(stream, st, tx, qtx).await;
                    });
                }
                Err(err) => {
                    warn!(%err, "IPC accept error");
                    break;
                }
            }
        }
    }
}

async fn handle_client(
    stream: UnixStream,
    state: Arc<RwLock<TeamsState>>,
    cmd_tx: mpsc::Sender<TeamsCommand>,
    quit_tx: mpsc::Sender<()>,
) {
    let (reader, mut writer) = stream.into_split();
    let mut lines = BufReader::new(reader).lines();
    let Ok(Some(line)) = lines.next_line().await else {
        return;
    };

    let response = match serde_json::from_str::<IpcRequest>(&line) {
        Ok(req) => match req {
            IpcRequest::Raise => {
                let _ = cmd_tx.send(TeamsCommand::BringToFront).await;
                IpcResponse::Ack
            }
            IpcRequest::Hide => {
                let _ = cmd_tx.send(TeamsCommand::Hide).await;
                IpcResponse::Ack
            }
            IpcRequest::ToggleVisibility => {
                let _ = cmd_tx.send(TeamsCommand::ToggleVisibility).await;
                IpcResponse::Ack
            }
            IpcRequest::Navigate { url } => {
                let _ = cmd_tx.send(TeamsCommand::Navigate(url)).await;
                IpcResponse::Ack
            }
            IpcRequest::ToggleMute => {
                let _ = cmd_tx.send(TeamsCommand::ToggleMute).await;
                IpcResponse::Ack
            }
            IpcRequest::ToggleCamera => {
                let _ = cmd_tx.send(TeamsCommand::ToggleCamera).await;
                IpcResponse::Ack
            }
            IpcRequest::LeaveCall => {
                let _ = cmd_tx.send(TeamsCommand::LeaveCall).await;
                IpcResponse::Ack
            }
            IpcRequest::Reload => {
                let _ = cmd_tx.send(TeamsCommand::Reload).await;
                IpcResponse::Ack
            }
            IpcRequest::Status => {
                let st = state.read().await.clone();
                IpcResponse::Status { state: st }
            }
            IpcRequest::Quit => {
                let _ = quit_tx.send(()).await;
                IpcResponse::Ack
            }
        },
        Err(err) => IpcResponse::Error {
            message: err.to_string(),
        },
    };

    if let Ok(mut encoded) = serde_json::to_string(&response) {
        encoded.push('\n');
        let _ = writer.write_all(encoded.as_bytes()).await;
    }
}

pub async fn send_request(profile: &str, req: &IpcRequest) -> Result<IpcResponse, IpcError> {
    let socket_path = Config::control_socket_path(profile);
    let stream = UnixStream::connect(&socket_path)
        .await
        .map_err(|_| IpcError::NotRunning(socket_path))?;

    let (reader, mut writer) = stream.into_split();
    let mut line = serde_json::to_string(req)?;
    line.push('\n');
    writer.write_all(line.as_bytes()).await?;
    writer.shutdown().await?;

    let mut lines = BufReader::new(reader).lines();
    let Some(resp_line) = lines.next_line().await? else {
        return Err(IpcError::Io(std::io::Error::new(
            std::io::ErrorKind::UnexpectedEof,
            "empty IPC response",
        )));
    };
    debug!(%resp_line, "received IPC response");
    Ok(serde_json::from_str(&resp_line)?)
}
