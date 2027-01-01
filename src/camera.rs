use std::process::Command;

use serde::{Deserialize, Serialize};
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

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CameraStatus {
    pub available: bool,
    pub framing_supported: bool,
    pub framing: bool,
    pub background: String,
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

pub fn query_status() -> CameraStatus {
    if !has_aurora_denoise() {
        return CameraStatus::default();
    }
    match run_ctl("status") {
        Ok(raw) => parse_ctl_status(&raw),
        Err(_) => CameraStatus::default(),
    }
}

pub fn parse_ctl_status(raw: &str) -> CameraStatus {
    let mut status = CameraStatus {
        available: !raw.trim().is_empty(),
        framing_supported: false,
        framing: false,
        background: "off".to_owned(),
    };
    for token in raw.split_whitespace() {
        if let Some((k, v)) = token.split_once('=') {
            match k {
                "framing.supported" => status.framing_supported = v == "true",
                "framing" => status.framing = v == "on",
                "background" => status.background = v.to_owned(),
                _ => {}
            }
        }
    }
    status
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_aurora_ctl_status_line() {
        let line = "node=222 name=aurora_camera_denoise.v4l2_input.platform-580000000.isp source=/dev/video0 framing.supported=true framing=on zoom=0.000 zoom.min=1.000 zoom.max=3.000 zoom.default=1.500 background=blur";
        let st = parse_ctl_status(line);
        assert!(st.available);
        assert!(st.framing_supported);
        assert!(st.framing);
        assert_eq!(st.background, "blur");
    }
}
