use std::collections::HashMap;
use std::sync::Arc;

use futures_util::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use thiserror::Error;
use tokio::sync::{RwLock, mpsc};
use tokio_tungstenite::tungstenite::Message;
use tracing::{debug, info, warn};

const BRIDGE_JS: &str = include_str!("bridge.js");

#[derive(Debug, Error)]
pub enum CdpError {
    #[error("failed to connect to Chromium CDP WebSocket at {url}: {source}")]
    Connect {
        url: String,
        #[source]
        source: tokio_tungstenite::tungstenite::Error,
    },
    #[error("CDP WebSocket error: {0}")]
    WebSocket(#[from] tokio_tungstenite::tungstenite::Error),
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TeamsState {
    pub connected: bool,
    pub unread_count: u32,
    pub in_meeting: bool,
    pub muted: bool,
    pub attached_pages: usize,
}

#[derive(Debug, Clone)]
pub enum TeamsEvent {
    StateChanged(TeamsState),
    Notification {
        title: String,
        body: String,
        tag: String,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum TeamsCommand {
    BringToFront,
    ToggleMute,
    ToggleCamera,
    LeaveCall,
    Reload,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum BridgePayload {
    Ready {
        #[allow(dead_code)]
        url: String,
    },
    Unread {
        count: u32,
    },
    Meeting {
        in_meeting: bool,
        muted: bool,
    },
    Notification {
        title: String,
        body: String,
        #[serde(default)]
        tag: String,
    },
}

#[derive(Debug, Clone)]
struct PageSession {
    url: String,
    in_meeting: bool,
}

pub struct CdpConfig {
    pub ws_url: String,
    pub native_notifications: bool,
    pub custom_css: Option<String>,
}

pub fn build_bridge_script(native_notifications: bool, custom_css: Option<&str>) -> String {
    let css_json = custom_css
        .map(|c| serde_json::to_string(c).unwrap_or_else(|_| "null".to_owned()))
        .unwrap_or_else(|| "null".to_owned());
    format!(
        "window.__teamsRsMirrorNotifications = {native_notifications};\nwindow.__teamsRsCustomCss = {css_json};\n{BRIDGE_JS}"
    )
}

pub async fn run_cdp_loop(
    cfg: CdpConfig,
    state: Arc<RwLock<TeamsState>>,
    mut cmd_rx: mpsc::Receiver<TeamsCommand>,
    event_tx: mpsc::Sender<TeamsEvent>,
) -> Result<(), CdpError> {
    let (ws_stream, _) = tokio_tungstenite::connect_async(&cfg.ws_url)
        .await
        .map_err(|source| CdpError::Connect {
            url: cfg.ws_url.clone(),
            source,
        })?;

    info!(url = %cfg.ws_url, "connected to Chromium CDP");
    let (mut ws_tx, mut ws_rx) = ws_stream.split();
    let bridge_script = build_bridge_script(cfg.native_notifications, cfg.custom_css.as_deref());

    let mut next_id: u64 = 1;
    let mut sessions: HashMap<String, PageSession> = HashMap::new();

    {
        let mut st = state.write().await;
        st.connected = true;
        let _ = event_tx.send(TeamsEvent::StateChanged(st.clone())).await;
    }

    // Enable automatic flattened attachment to all main & popout Teams pages.
    send_cdp(
        &mut ws_tx,
        &mut next_id,
        None,
        "Target.setAutoAttach",
        json!({
            "autoAttach": true,
            "waitForDebuggerOnStart": false,
            "flatten": true
        }),
    )
    .await?;
    send_cdp(
        &mut ws_tx,
        &mut next_id,
        None,
        "Target.setDiscoverTargets",
        json!({ "discover": true }),
    )
    .await?;

    loop {
        tokio::select! {
            Some(cmd) = cmd_rx.recv() => {
                handle_command(&mut ws_tx, &mut next_id, &sessions, cmd).await?;
            }
            incoming = ws_rx.next() => {
                let Some(frame) = incoming else {
                    info!("CDP WebSocket closed by browser");
                    break;
                };
                match frame {
                    Ok(Message::Text(text)) => {
                        if let Ok(msg) = serde_json::from_str::<Value>(&text) {
                            handle_cdp_message(
                                &mut ws_tx,
                                &mut next_id,
                                &bridge_script,
                                &mut sessions,
                                &state,
                                &event_tx,
                                &msg,
                            ).await?;
                        }
                    }
                    Ok(Message::Ping(payload)) => {
                        let _ = ws_tx.send(Message::Pong(payload)).await;
                    }
                    Ok(Message::Close(_)) => {
                        info!("received CDP close frame");
                        break;
                    }
                    Ok(_) => {}
                    Err(err) => {
                        warn!(%err, "CDP WebSocket read error");
                        break;
                    }
                }
            }
        }
    }

    {
        let mut st = state.write().await;
        st.connected = false;
        st.in_meeting = false;
        st.attached_pages = 0;
        let _ = event_tx.send(TeamsEvent::StateChanged(st.clone())).await;
    }

    Ok(())
}

async fn send_cdp<S>(
    ws_tx: &mut S,
    next_id: &mut u64,
    session_id: Option<&str>,
    method: &str,
    params: Value,
) -> Result<(), CdpError>
where
    S: SinkExt<Message, Error = tokio_tungstenite::tungstenite::Error> + Unpin,
{
    let id = *next_id;
    *next_id += 1;

    let mut payload = json!({
        "id": id,
        "method": method,
        "params": params,
    });
    if let (Some(sid), Some(obj)) = (session_id, payload.as_object_mut()) {
        obj.insert("sessionId".to_owned(), Value::String(sid.to_owned()));
    }

    ws_tx
        .send(Message::Text(payload.to_string().into()))
        .await?;
    Ok(())
}

async fn handle_command<S>(
    ws_tx: &mut S,
    next_id: &mut u64,
    sessions: &HashMap<String, PageSession>,
    cmd: TeamsCommand,
) -> Result<(), CdpError>
where
    S: SinkExt<Message, Error = tokio_tungstenite::tungstenite::Error> + Unpin,
{
    let target_sid = select_target_session(sessions, &cmd);
    let Some(sid) = target_sid else {
        debug!(?cmd, "no attached Teams page session available for command");
        return Ok(());
    };

    match cmd {
        TeamsCommand::BringToFront => {
            send_cdp(ws_tx, next_id, Some(sid), "Page.bringToFront", json!({})).await?;
        }
        TeamsCommand::Reload => {
            send_cdp(ws_tx, next_id, Some(sid), "Page.reload", json!({})).await?;
        }
        TeamsCommand::ToggleMute => {
            eval_action(ws_tx, next_id, sid, "toggle-mute").await?;
        }
        TeamsCommand::ToggleCamera => {
            eval_action(ws_tx, next_id, sid, "toggle-camera").await?;
        }
        TeamsCommand::LeaveCall => {
            eval_action(ws_tx, next_id, sid, "leave-call").await?;
        }
    }
    Ok(())
}

async fn eval_action<S>(
    ws_tx: &mut S,
    next_id: &mut u64,
    sid: &str,
    action: &str,
) -> Result<(), CdpError>
where
    S: SinkExt<Message, Error = tokio_tungstenite::tungstenite::Error> + Unpin,
{
    let expr = format!("window.__teamsRsAction && window.__teamsRsAction('{action}')");
    send_cdp(
        ws_tx,
        next_id,
        Some(sid),
        "Runtime.evaluate",
        json!({
            "expression": expr,
            "userGesture": true
        }),
    )
    .await
}

fn select_target_session<'a>(
    sessions: &'a HashMap<String, PageSession>,
    cmd: &TeamsCommand,
) -> Option<&'a str> {
    let prefers_meeting = matches!(
        cmd,
        TeamsCommand::ToggleMute | TeamsCommand::ToggleCamera | TeamsCommand::LeaveCall
    );
    if prefers_meeting {
        if let Some((sid, _)) = sessions.iter().find(|(_, s)| s.in_meeting) {
            return Some(sid.as_str());
        }
    }
    if let Some((sid, _)) = sessions.iter().find(|(_, s)| {
        s.url.contains("teams.cloud.microsoft") || s.url.contains("teams.microsoft.com")
    }) {
        return Some(sid.as_str());
    }
    sessions.keys().next().map(String::as_str)
}

async fn handle_cdp_message<S>(
    ws_tx: &mut S,
    next_id: &mut u64,
    bridge_script: &str,
    sessions: &mut HashMap<String, PageSession>,
    state: &Arc<RwLock<TeamsState>>,
    event_tx: &mpsc::Sender<TeamsEvent>,
    msg: &Value,
) -> Result<(), CdpError>
where
    S: SinkExt<Message, Error = tokio_tungstenite::tungstenite::Error> + Unpin,
{
    let Some(method) = msg.get("method").and_then(Value::as_str) else {
        return Ok(());
    };
    let params = msg.get("params").unwrap_or(&Value::Null);

    match method {
        "Target.attachedToTarget" => {
            let target_type = params
                .pointer("/targetInfo/type")
                .and_then(Value::as_str)
                .unwrap_or("");
            if target_type != "page" {
                return Ok(());
            }
            let Some(sid) = params.get("sessionId").and_then(Value::as_str) else {
                return Ok(());
            };
            let url = params
                .pointer("/targetInfo/url")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned();
            debug!(session_id = sid, %url, "attached to page target");

            sessions.insert(
                sid.to_owned(),
                PageSession {
                    url,
                    in_meeting: false,
                },
            );
            install_bridge_on_session(ws_tx, next_id, sid, bridge_script).await?;
            sync_attached_count(sessions, state, event_tx).await;
        }
        "Target.detachedFromTarget" => {
            if let Some(sid) = params.get("sessionId").and_then(Value::as_str) {
                if sessions.remove(sid).is_some() {
                    debug!(session_id = sid, "detached from page target");
                    sync_meeting_and_count(sessions, state, event_tx).await;
                }
            }
        }
        "Target.targetInfoChanged" => {
            if let Some(url) = params.pointer("/targetInfo/url").and_then(Value::as_str) {
                if let Some(sid) = msg.get("sessionId").and_then(Value::as_str) {
                    if let Some(entry) = sessions.get_mut(sid) {
                        entry.url = url.to_owned();
                    }
                }
            }
        }
        "Runtime.bindingCalled" => {
            let name = params.get("name").and_then(Value::as_str).unwrap_or("");
            if name != "__teamsRsEmit" {
                return Ok(());
            }
            let Some(raw) = params.get("payload").and_then(Value::as_str) else {
                return Ok(());
            };
            let sid = msg.get("sessionId").and_then(Value::as_str);
            handle_bridge_payload(raw, sid, sessions, state, event_tx).await;
        }
        _ => {}
    }
    Ok(())
}

async fn install_bridge_on_session<S>(
    ws_tx: &mut S,
    next_id: &mut u64,
    sid: &str,
    bridge_script: &str,
) -> Result<(), CdpError>
where
    S: SinkExt<Message, Error = tokio_tungstenite::tungstenite::Error> + Unpin,
{
    send_cdp(ws_tx, next_id, Some(sid), "Runtime.enable", json!({})).await?;
    send_cdp(ws_tx, next_id, Some(sid), "Page.enable", json!({})).await?;
    send_cdp(
        ws_tx,
        next_id,
        Some(sid),
        "Runtime.addBinding",
        json!({ "name": "__teamsRsEmit" }),
    )
    .await?;
    send_cdp(
        ws_tx,
        next_id,
        Some(sid),
        "Page.addScriptToEvaluateOnNewDocument",
        json!({ "source": bridge_script }),
    )
    .await?;
    send_cdp(
        ws_tx,
        next_id,
        Some(sid),
        "Runtime.evaluate",
        json!({ "expression": bridge_script }),
    )
    .await?;
    Ok(())
}

async fn handle_bridge_payload(
    raw: &str,
    sid: Option<&str>,
    sessions: &mut HashMap<String, PageSession>,
    state: &Arc<RwLock<TeamsState>>,
    event_tx: &mpsc::Sender<TeamsEvent>,
) {
    let Ok(payload) = serde_json::from_str::<BridgePayload>(raw) else {
        debug!(%raw, "ignoring unrecognized bridge payload");
        return;
    };

    match payload {
        BridgePayload::Ready { url } => {
            if let Some(sid) = sid {
                if let Some(entry) = sessions.get_mut(sid) {
                    entry.url = url;
                }
            }
        }
        BridgePayload::Unread { count } => {
            let mut st = state.write().await;
            if st.unread_count != count {
                st.unread_count = count;
                let _ = event_tx.send(TeamsEvent::StateChanged(st.clone())).await;
            }
        }
        BridgePayload::Meeting { in_meeting, muted } => {
            if let Some(sid) = sid {
                if let Some(entry) = sessions.get_mut(sid) {
                    entry.in_meeting = in_meeting;
                }
            }
            let any_meeting = sessions.values().any(|s| s.in_meeting);
            let mut st = state.write().await;
            if st.in_meeting != any_meeting || st.muted != muted {
                st.in_meeting = any_meeting;
                st.muted = if any_meeting { muted } else { false };
                let _ = event_tx.send(TeamsEvent::StateChanged(st.clone())).await;
            }
        }
        BridgePayload::Notification { title, body, tag } => {
            let _ = event_tx
                .send(TeamsEvent::Notification { title, body, tag })
                .await;
        }
    }
}

async fn sync_attached_count(
    sessions: &HashMap<String, PageSession>,
    state: &Arc<RwLock<TeamsState>>,
    event_tx: &mpsc::Sender<TeamsEvent>,
) {
    let mut st = state.write().await;
    st.attached_pages = sessions.len();
    let _ = event_tx.send(TeamsEvent::StateChanged(st.clone())).await;
}

async fn sync_meeting_and_count(
    sessions: &HashMap<String, PageSession>,
    state: &Arc<RwLock<TeamsState>>,
    event_tx: &mpsc::Sender<TeamsEvent>,
) {
    let any_meeting = sessions.values().any(|s| s.in_meeting);
    let mut st = state.write().await;
    st.attached_pages = sessions.len();
    st.in_meeting = any_meeting;
    if !any_meeting {
        st.muted = false;
    }
    let _ = event_tx.send(TeamsEvent::StateChanged(st.clone())).await;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bridge_script_injects_flags_and_css() {
        let s = build_bridge_script(true, Some("body { background: #111; }"));
        assert!(s.contains("window.__teamsRsMirrorNotifications = true;"));
        assert!(s.contains("background: #111;"));
        assert!(s.contains("__teamsRsAction"));
    }

    #[test]
    fn prefers_meeting_session_for_call_controls() {
        let mut sessions = HashMap::new();
        sessions.insert(
            "main".to_owned(),
            PageSession {
                url: "https://teams.cloud.microsoft/v2/".to_owned(),
                in_meeting: false,
            },
        );
        sessions.insert(
            "popout".to_owned(),
            PageSession {
                url: "https://teams.cloud.microsoft/v2/meeting".to_owned(),
                in_meeting: true,
            },
        );
        assert_eq!(
            select_target_session(&sessions, &TeamsCommand::ToggleMute),
            Some("popout")
        );
    }
}
