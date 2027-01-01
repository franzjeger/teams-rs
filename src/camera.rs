use std::process::Command;

use thiserror::Error;
use tracing::debug;

use crate::browser::find_in_path;

#[derive(Debug, Error)]
pub enum CameraError {
    #[error("aurora-camera-denoise not found in PATH (Apple Silicon Aurora camera pipeline)")]
    ToolNotFound,
    #[error("failed to execute aurora-camera-denoise: {0}")]
    Io(#[from] std::io::Error),
    #[error("aurora-camera-denoise failed: {0}")]
    Failed(String),
}

pub fn has_aurora_denoise() -> bool {
    find_in_path("aurora-camera-denoise").is_some()
}

pub fn run_ctl(arg: &str) -> Result<String, CameraError> {
    let bin = find_in_path("aurora-camera-denoise").ok_or(CameraError::ToolNotFound)?;
    let out = Command::new(bin).args(["--ctl", arg]).output()?;
    let stdout = String::from_utf8_lossy(&out.stdout).trim().to_owned();
    let stderr = String::from_utf8_lossy(&out.stderr).trim().to_owned();
    if !out.status.success() {
        let msg = if stderr.is_empty() { stdout } else { stderr };
        return Err(CameraError::Failed(msg));
    }
    Ok(stdout)
}

pub fn print_denoise_config() -> Option<String> {
    let bin = find_in_path("aurora-camera-denoise")?;
    let out = Command::new(bin).arg("--print-config").output().ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout).trim().to_owned();
    if text.is_empty() { None } else { Some(text) }
}

pub fn sync_center_stage(enabled: bool) {
    if !has_aurora_denoise() {
        return;
    }
    let arg = if enabled { "framing=on" } else { "framing=off" };
    match run_ctl(arg) {
        Ok(line) => debug!(%line, "synced aurora-camera-denoise Center Stage setting"),
        Err(err) => debug!(%err, "could not sync aurora-camera-denoise Center Stage setting"),
    }
}
