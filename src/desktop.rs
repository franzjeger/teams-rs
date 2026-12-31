use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use futures_util::StreamExt;
use tokio::sync::{RwLock, mpsc};
use tracing::{debug, info, warn};
use zbus::object_server::SignalEmitter;
use zbus::zvariant::{OwnedObjectPath, Value};
use zbus::{Connection, interface};

use crate::cdp::{TeamsCommand, TeamsEvent, TeamsState};
use crate::config::Config;

const SNI_PATH: &str = "/StatusNotifierItem";

#[derive(Clone)]
struct TrayItem {
    state: Arc<RwLock<TeamsState>>,
    cmd_tx: mpsc::Sender<TeamsCommand>,
}

#[interface(name = "org.kde.StatusNotifierItem")]
impl TrayItem {
    #[zbus(property)]
    async fn category(&self) -> &'static str {
        "Communications"
    }

    #[zbus(property)]
    async fn id(&self) -> &'static str {
        "teams-rs"
    }

    #[zbus(property)]
    async fn title(&self) -> &'static str {
        "Microsoft Teams"
    }

    #[zbus(property)]
    async fn status(&self) -> String {
        let st = self.state.read().await;
        if st.in_meeting || st.unread_count > 0 {
            "NeedsAttention".to_owned()
        } else {
            "Active".to_owned()
        }
    }

    #[zbus(property)]
    async fn item_is_menu(&self) -> bool {
        false
    }

    #[zbus(property)]
    async fn icon_name(&self) -> &'static str {
        ""
    }

    #[zbus(property)]
    async fn icon_pixmap(&self) -> Vec<(i32, i32, Vec<u8>)> {
        let st = self.state.read().await;
        vec![render_tray_icon(
            24,
            st.unread_count > 0,
            st.in_meeting,
            st.muted,
        )]
    }

    #[zbus(property)]
    async fn tool_tip(&self) -> (String, Vec<(i32, i32, Vec<u8>)>, String, String) {
        let st = self.state.read().await;
        let subtitle = format_tooltip_subtitle(&st);
        (
            String::new(),
            Vec::new(),
            "Microsoft Teams (teams-rs)".to_owned(),
            subtitle,
        )
    }

    async fn activate(&self, _x: i32, _y: i32) {
        let _ = self.cmd_tx.send(TeamsCommand::BringToFront).await;
    }

    async fn secondary_activate(&self, _x: i32, _y: i32) {
        let _ = self.cmd_tx.send(TeamsCommand::ToggleMute).await;
    }

    async fn scroll(&self, _delta: i32, _orientation: &str) {}

    #[zbus(signal)]
    async fn new_icon(emitter: &SignalEmitter<'_>) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn new_tool_tip(emitter: &SignalEmitter<'_>) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn new_status(emitter: &SignalEmitter<'_>, status: &str) -> zbus::Result<()>;
}

fn format_tooltip_subtitle(st: &TeamsState) -> String {
    if !st.connected {
        return "Connecting…".to_owned();
    }
    if st.in_meeting {
        let mic = if st.muted { "muted" } else { "mic live" };
        if st.unread_count > 0 {
            return format!("In meeting ({mic}) · {} unread", st.unread_count);
        }
        return format!("In meeting ({mic}) · Middle-click to mute");
    }
    if st.unread_count > 0 {
        return format!("{} unread message(s) · Click to open", st.unread_count);
    }
    "Click to open · Middle-click to toggle mute".to_owned()
}

/// Renders a crisp ARGB32 (big-endian per StatusNotifierItem spec) Teams squircle icon
/// with an optional unread/meeting status dot in the bottom-right corner.
fn render_tray_icon(
    size: i32,
    has_unread: bool,
    in_meeting: bool,
    muted: bool,
) -> (i32, i32, Vec<u8>) {
    let s = size.max(16) as usize;
    let mut buf = vec![0u8; s * s * 4];
    let sf = s as f32;
    let pad = 1.5;
    let radius = sf * 0.22;

    for y in 0..s {
        for x in 0..s {
            let fx = x as f32 + 0.5;
            let fy = y as f32 + 0.5;
            let idx = (y * s + x) * 4;

            // Signed distance to rounded rectangle for crisp anti-aliased squircle.
            let half = sf * 0.5 - pad;
            let dx = (fx - sf * 0.5).abs() - (half - radius);
            let dy = (fy - sf * 0.5).abs() - (half - radius);
            let outside = (dx.max(0.0).hypot(dy.max(0.0))) + dx.max(dy).min(0.0) - radius;
            if outside > 0.75 {
                continue;
            }
            let alpha = ((0.75 - outside) / 1.5).clamp(0.0, 1.0);

            // Purple gradient base (#6264A7 -> #464775)
            let t = (fx + fy) / (2.0 * sf);
            let mut r = (98.0 + (70.0 - 98.0) * t) as u8;
            let mut g = (100.0 + (71.0 - 100.0) * t) as u8;
            let mut b = (167.0 + (117.0 - 167.0) * t) as u8;
            let mut a = (alpha * 255.0) as u8;

            // Crisp centered 'T' glyph
            let nx = fx / sf;
            let ny = fy / sf;
            let in_top_bar = (0.24..=0.76).contains(&nx) && (0.27..=0.39).contains(&ny);
            let in_stem = (0.44..=0.56).contains(&nx) && (0.39..=0.75).contains(&ny);
            if in_top_bar || in_stem {
                r = 255;
                g = 255;
                b = 255;
                a = 255;
            }

            // Bottom-right status dot: red/green for live meeting, amber-red for unread.
            if in_meeting || has_unread {
                let cx = sf * 0.77;
                let cy = sf * 0.77;
                let dist = (fx - cx).hypot(fy - cy);
                let dot_r = sf * 0.21;
                if dist <= dot_r + 1.0 {
                    if dist <= dot_r - 0.5 {
                        if in_meeting {
                            if muted {
                                (r, g, b) = (239, 68, 68); // red: muted in call
                            } else {
                                (r, g, b) = (34, 197, 94); // green: live mic in call
                            }
                        } else {
                            (r, g, b) = (249, 115, 22); // orange: unread messages
                        }
                        a = 255;
                    } else {
                        // Subtle dark ring around dot for contrast
                        (r, g, b, a) = (24, 24, 32, 230);
                    }
                }
            }

            // StatusNotifierItem expects network byte order ARGB32.
            buf[idx] = a;
            buf[idx + 1] = r;
            buf[idx + 2] = g;
            buf[idx + 3] = b;
        }
    }
    (s as i32, s as i32, buf)
}

pub struct DesktopHandles {
    inhibit_handle: Option<OwnedObjectPath>,
}

impl DesktopHandles {
    fn new() -> Self {
        Self {
            inhibit_handle: None,
        }
    }

    async fn release_inhibit(&mut self, conn: &Connection) {
        if let Some(handle) = self.inhibit_handle.take() {
            let res = conn
                .call_method(
                    Some("org.freedesktop.portal.Desktop"),
                    handle.as_str(),
                    Some("org.freedesktop.portal.Request"),
                    "Close",
                    &(),
                )
                .await;
            debug!(?res, "released XDG meeting idle inhibit lock");
        }
    }

    async fn acquire_inhibit(&mut self, conn: &Connection) {
        if self.inhibit_handle.is_some() {
            return;
        }
        let mut options: HashMap<&str, Value<'_>> = HashMap::new();
        options.insert("reason", Value::from("Active Microsoft Teams meeting"));
        // Portal Inhibit flags: 4 = Suspend, 8 = Idle
        let flags: u32 = 4 | 8;
        match conn
            .call_method(
                Some("org.freedesktop.portal.Desktop"),
                "/org/freedesktop/portal/desktop",
                Some("org.freedesktop.portal.Inhibit"),
                "Inhibit",
                &("", flags, options),
            )
            .await
        {
            Ok(reply) => {
                if let Ok(path) = reply.body().deserialize::<OwnedObjectPath>() {
                    info!("acquired XDG portal idle/suspend inhibit for active meeting");
                    self.inhibit_handle = Some(path);
                }
            }
            Err(err) => {
                debug!(%err, "XDG portal Inhibit unavailable");
            }
        }
    }
}

static TOKEN_COUNTER: AtomicU64 = AtomicU64::new(1);

fn next_portal_token(prefix: &str) -> String {
    // Relaxed ordering suffices: only uniqueness across portal calls is needed, not synchronization.
    let n = TOKEN_COUNTER.fetch_add(1, Ordering::Relaxed);
    format!("teams_rs_{prefix}_{}_{n}", std::process::id())
}

pub async fn run_desktop_loop(
    cfg: Config,
    state: Arc<RwLock<TeamsState>>,
    cmd_tx: mpsc::Sender<TeamsCommand>,
    mut event_rx: mpsc::Receiver<TeamsEvent>,
) {
    let conn = match Connection::session().await {
        Ok(c) => c,
        Err(err) => {
            warn!(%err, "failed to connect to session D-Bus; tray/portals disabled");
            while event_rx.recv().await.is_some() {}
            return;
        }
    };

    let tray_registered = if cfg.tray {
        register_tray(&conn, Arc::clone(&state), cmd_tx.clone()).await
    } else {
        false
    };

    if cfg.global_shortcuts {
        let shortcut_conn = conn.clone();
        let shortcut_tx = cmd_tx.clone();
        tokio::spawn(async move {
            run_global_shortcuts(shortcut_conn, shortcut_tx).await;
        });
    }

    if cfg.native_notifications {
        let notif_conn = conn.clone();
        let notif_tx = cmd_tx.clone();
        tokio::spawn(async move {
            listen_notification_actions(notif_conn, notif_tx).await;
        });
    }

    let mut handles = DesktopHandles::new();
    let mut last_in_meeting = false;

    while let Some(event) = event_rx.recv().await {
        match event {
            TeamsEvent::StateChanged(st) => {
                if tray_registered {
                    emit_tray_updates(&conn, &st).await;
                }
                if cfg.inhibit_in_meeting && st.in_meeting != last_in_meeting {
                    last_in_meeting = st.in_meeting;
                    if st.in_meeting {
                        handles.acquire_inhibit(&conn).await;
                    } else {
                        handles.release_inhibit(&conn).await;
                    }
                }
            }
            TeamsEvent::Notification { title, body, tag } => {
                if cfg.native_notifications {
                    send_desktop_notification(&conn, &title, &body, &tag).await;
                }
            }
        }
    }

    handles.release_inhibit(&conn).await;
}

async fn register_tray(
    conn: &Connection,
    state: Arc<RwLock<TeamsState>>,
    cmd_tx: mpsc::Sender<TeamsCommand>,
) -> bool {
    let item = TrayItem { state, cmd_tx };
    if let Err(err) = conn.object_server().at(SNI_PATH, item).await {
        warn!(%err, "failed to export StatusNotifierItem object");
        return false;
    }

    let service_name = format!("org.kde.StatusNotifierItem-{}-1", std::process::id());
    if let Err(err) = conn.request_name(service_name.as_str()).await {
        warn!(%err, "failed to acquire StatusNotifierItem bus name");
        return false;
    }

    match conn
        .call_method(
            Some("org.kde.StatusNotifierWatcher"),
            "/StatusNotifierWatcher",
            Some("org.kde.StatusNotifierWatcher"),
            "RegisterStatusNotifierItem",
            &(service_name.as_str(),),
        )
        .await
    {
        Ok(_) => {
            info!(%service_name, "registered StatusNotifierItem tray icon");
            true
        }
        Err(err) => {
            debug!(%err, "StatusNotifierWatcher unavailable; tray icon not shown");
            false
        }
    }
}

async fn emit_tray_updates(conn: &Connection, st: &TeamsState) {
    let Ok(iface_ref) = conn
        .object_server()
        .interface::<_, TrayItem>(SNI_PATH)
        .await
    else {
        return;
    };
    let emitter = iface_ref.signal_emitter();
    let status = if st.in_meeting || st.unread_count > 0 {
        "NeedsAttention"
    } else {
        "Active"
    };
    let _ = TrayItem::new_icon(emitter).await;
    let _ = TrayItem::new_tool_tip(emitter).await;
    let _ = TrayItem::new_status(emitter, status).await;
}

async fn send_desktop_notification(conn: &Connection, title: &str, body: &str, tag: &str) {
    let actions: Vec<&str> = vec!["default", "Open Teams"];
    let mut hints: HashMap<&str, Value<'_>> = HashMap::new();
    hints.insert("desktop-entry", Value::from("teams-rs"));
    hints.insert("category", Value::from("im.received"));
    if !tag.is_empty() {
        hints.insert("x-teams-rs-tag", Value::from(tag));
    }

    let res = conn
        .call_method(
            Some("org.freedesktop.Notifications"),
            "/org/freedesktop/Notifications",
            Some("org.freedesktop.Notifications"),
            "Notify",
            &(
                "Microsoft Teams",
                0u32,
                "teams-rs",
                title,
                body,
                actions,
                hints,
                5000i32,
            ),
        )
        .await;
    if let Err(err) = res {
        debug!(%err, "failed to deliver desktop notification");
    }
}

async fn listen_notification_actions(conn: Connection, cmd_tx: mpsc::Sender<TeamsCommand>) {
    let Ok(proxy) = zbus::Proxy::new(
        &conn,
        "org.freedesktop.Notifications",
        "/org/freedesktop/Notifications",
        "org.freedesktop.Notifications",
    )
    .await
    else {
        return;
    };
    let Ok(mut stream) = proxy.receive_signal("ActionInvoked").await else {
        return;
    };
    while let Some(sig) = stream.next().await {
        if let Ok((_id, action_key)) = sig.body().deserialize::<(u32, String)>() {
            if action_key == "default" {
                let _ = cmd_tx.send(TeamsCommand::BringToFront).await;
            }
        }
    }
}

async fn run_global_shortcuts(conn: Connection, cmd_tx: mpsc::Sender<TeamsCommand>) {
    let Ok(proxy) = zbus::Proxy::new(
        &conn,
        "org.freedesktop.portal.Desktop",
        "/org/freedesktop/portal/desktop",
        "org.freedesktop.portal.GlobalShortcuts",
    )
    .await
    else {
        return;
    };

    let session_token = next_portal_token("gs_session");
    let handle_token = next_portal_token("gs_create");
    let mut create_opts: HashMap<&str, Value<'_>> = HashMap::new();
    create_opts.insert("handle_token", Value::from(handle_token.as_str()));
    create_opts.insert("session_handle_token", Value::from(session_token.as_str()));

    let Some(unique) = conn.unique_name() else {
        return;
    };
    let sender = unique.trim_start_matches(':').replace('.', "_");
    let req_path = format!("/org/freedesktop/portal/desktop/request/{sender}/{handle_token}");
    let Ok(req_proxy) = zbus::Proxy::new(
        &conn,
        "org.freedesktop.portal.Desktop",
        req_path.as_str(),
        "org.freedesktop.portal.Request",
    )
    .await
    else {
        return;
    };
    let Ok(mut resp_stream) = req_proxy.receive_signal("Response").await else {
        return;
    };

    if let Err(err) = proxy.call_method("CreateSession", &(create_opts,)).await {
        debug!(%err, "XDG GlobalShortcuts portal unavailable");
        return;
    }

    let session_handle =
        match tokio::time::timeout(std::time::Duration::from_secs(5), resp_stream.next()).await {
            Ok(Some(sig)) => {
                match sig
                    .body()
                    .deserialize::<(u32, HashMap<String, zbus::zvariant::OwnedValue>)>()
                {
                    Ok((0, results)) => results
                        .get("session_handle")
                        .and_then(|v| v.downcast_ref::<String>().ok()),
                    _ => None,
                }
            }
            _ => None,
        };

    let Some(session_handle) = session_handle else {
        debug!("XDG GlobalShortcuts session creation declined or timed out");
        return;
    };

    let mut mute_props: HashMap<&str, Value<'_>> = HashMap::new();
    mute_props.insert(
        "description",
        Value::from("Toggle Microsoft Teams microphone mute"),
    );
    mute_props.insert("preferred_trigger", Value::from("CTRL+SHIFT+M"));

    let mut cam_props: HashMap<&str, Value<'_>> = HashMap::new();
    cam_props.insert("description", Value::from("Toggle Microsoft Teams camera"));
    cam_props.insert("preferred_trigger", Value::from("CTRL+SHIFT+O"));

    let shortcuts: Vec<(&str, HashMap<&str, Value<'_>>)> =
        vec![("toggle-mute", mute_props), ("toggle-camera", cam_props)];
    let bind_opts: HashMap<&str, Value<'_>> = HashMap::new();

    let Ok(session_obj) = OwnedObjectPath::try_from(session_handle) else {
        return;
    };

    if let Err(err) = proxy
        .call_method("BindShortcuts", &(session_obj, shortcuts, "", bind_opts))
        .await
    {
        debug!(%err, "XDG GlobalShortcuts BindShortcuts failed");
        return;
    }

    info!("registered XDG GlobalShortcuts for Teams mute and camera");
    let Ok(mut activated) = proxy.receive_signal("Activated").await else {
        return;
    };

    while let Some(sig) = activated.next().await {
        if let Ok((_session, shortcut_id, _timestamp, _options)) = sig.body().deserialize::<(
            OwnedObjectPath,
            String,
            u64,
            HashMap<String, zbus::zvariant::OwnedValue>,
        )>() {
            match shortcut_id.as_str() {
                "toggle-mute" => {
                    let _ = cmd_tx.send(TeamsCommand::ToggleMute).await;
                }
                "toggle-camera" => {
                    let _ = cmd_tx.send(TeamsCommand::ToggleCamera).await;
                }
                _ => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_valid_argb32_tray_icon() {
        let (w, h, bytes) = render_tray_icon(24, true, false, false);
        assert_eq!(w, 24);
        assert_eq!(h, 24);
        assert_eq!(bytes.len(), 24 * 24 * 4);
        assert!(bytes.iter().any(|&b| b > 0));
    }

    #[test]
    fn formats_tooltips_cleanly() {
        let st = TeamsState {
            connected: true,
            unread_count: 3,
            in_meeting: true,
            muted: true,
            attached_pages: 1,
        };
        assert_eq!(
            format_tooltip_subtitle(&st),
            "In meeting (muted) · 3 unread"
        );
    }
}
