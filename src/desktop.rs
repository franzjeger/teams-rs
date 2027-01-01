use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};

use futures_util::StreamExt;
use serde::Serialize;
use tokio::sync::{RwLock, mpsc};
use tracing::{debug, info, warn};
use zbus::object_server::SignalEmitter;
use zbus::zvariant::{ObjectPath, OwnedObjectPath, OwnedValue, Value};
use zbus::{Connection, interface};

use crate::camera::{self, CameraStatus};
use crate::cdp::{TeamsCommand, TeamsEvent, TeamsState};
use crate::config::{Config, DEFAULT_PROFILE};

const SNI_PATH: &str = "/StatusNotifierItem";
const MENU_PATH: &str = "/MenuBar";
pub const DBUS_BUS_NAME: &str = "io.github.franzjeger.TeamsRs";
pub const DBUS_OBJECT_PATH: &str = "/io/github/franzjeger/TeamsRs";
pub const PLASMOID_ID: &str = "io.github.franzjeger.TeamsRs";

const MENU_ID_ROOT: i32 = 0;
const MENU_ID_SHOW_HIDE: i32 = 1;
const MENU_ID_STATUS: i32 = 2;
const MENU_ID_SEP_1: i32 = 3;
const MENU_ID_MUTE: i32 = 4;
const MENU_ID_CAMERA: i32 = 5;
const MENU_ID_LEAVE: i32 = 6;
const MENU_ID_SEP_2: i32 = 7;
const MENU_ID_RELOAD: i32 = 8;
const MENU_ID_QUIT: i32 = 9;

type DbusMenuItem = (i32, HashMap<String, OwnedValue>, Vec<OwnedValue>);

#[derive(Debug, Clone, Serialize)]
struct AppletSnapshot {
    profile: String,
    connected: bool,
    unread_count: u32,
    in_meeting: bool,
    muted: bool,
    minimized: bool,
    attached_pages: usize,
    camera_available: bool,
    camera_framing_supported: bool,
    camera_framing: bool,
    camera_background: String,
}

impl AppletSnapshot {
    fn build(profile: &str, st: &TeamsState, cam: &CameraStatus) -> Self {
        Self {
            profile: profile.to_owned(),
            connected: st.connected,
            unread_count: st.unread_count,
            in_meeting: st.in_meeting,
            muted: st.muted,
            minimized: st.minimized,
            attached_pages: st.attached_pages,
            camera_available: cam.available,
            camera_framing_supported: cam.framing_supported,
            camera_framing: cam.framing,
            camera_background: cam.background.clone(),
        }
    }

    fn to_json(&self) -> String {
        serde_json::to_string(self).unwrap_or_else(|_| "{}".to_owned())
    }
}

struct TeamsDbusService {
    profile: String,
    state: Arc<RwLock<TeamsState>>,
    cam_state: Arc<RwLock<CameraStatus>>,
    cmd_tx: mpsc::Sender<TeamsCommand>,
    quit_tx: mpsc::Sender<()>,
}

impl TeamsDbusService {
    async fn snapshot_json(&self) -> String {
        let st = self.state.read().await.clone();
        let cam = self.cam_state.read().await.clone();
        AppletSnapshot::build(&self.profile, &st, &cam).to_json()
    }
}

#[interface(name = "io.github.franzjeger.TeamsRs")]
impl TeamsDbusService {
    async fn get_state(&self) -> String {
        let fresh_cam = camera::query_status();
        {
            let mut c = self.cam_state.write().await;
            *c = fresh_cam;
        }
        self.snapshot_json().await
    }

    async fn raise(&self) {
        let _ = self.cmd_tx.send(TeamsCommand::BringToFront).await;
    }

    async fn hide(&self) {
        let _ = self.cmd_tx.send(TeamsCommand::Hide).await;
    }

    async fn toggle_visibility(&self) {
        let _ = self.cmd_tx.send(TeamsCommand::ToggleVisibility).await;
    }

    async fn toggle_mute(&self) {
        let _ = self.cmd_tx.send(TeamsCommand::ToggleMute).await;
    }

    async fn toggle_camera(&self) {
        let _ = self.cmd_tx.send(TeamsCommand::ToggleCamera).await;
    }

    async fn leave_call(&self) {
        let _ = self.cmd_tx.send(TeamsCommand::LeaveCall).await;
    }

    async fn reload(&self) {
        let _ = self.cmd_tx.send(TeamsCommand::Reload).await;
    }

    async fn quit(&self) {
        let _ = self.quit_tx.send(()).await;
    }

    async fn set_camera_framing(
        &self,
        enabled: bool,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) -> String {
        let arg = if enabled { "framing=on" } else { "framing=off" };
        if let Ok(raw) = camera::run_ctl(arg) {
            let parsed = camera::parse_ctl_status(&raw);
            let mut c = self.cam_state.write().await;
            *c = parsed;
        }
        let json = self.snapshot_json().await;
        let _ = Self::state_changed(&emitter, &json).await;
        json
    }

    async fn set_camera_background(
        &self,
        mode: String,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) -> String {
        let arg = match mode.as_str() {
            "blur" => "background=blur",
            _ => "background=off",
        };
        if let Ok(raw) = camera::run_ctl(arg) {
            let parsed = camera::parse_ctl_status(&raw);
            let mut c = self.cam_state.write().await;
            *c = parsed;
        }
        let json = self.snapshot_json().await;
        let _ = Self::state_changed(&emitter, &json).await;
        json
    }

    #[zbus(signal)]
    async fn state_changed(emitter: &SignalEmitter<'_>, state_json: &str) -> zbus::Result<()>;
}

#[derive(Clone)]
struct TrayItem {
    profile: String,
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
    async fn id(&self) -> String {
        Config::wm_class(&self.profile)
    }

    #[zbus(property)]
    async fn title(&self) -> String {
        tray_title(&self.profile)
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
    async fn menu(&self) -> ObjectPath<'static> {
        ObjectPath::from_static_str_unchecked(MENU_PATH)
    }

    #[zbus(property)]
    async fn icon_name(&self) -> &'static str {
        ""
    }

    #[zbus(property)]
    async fn icon_pixmap(&self) -> Vec<(i32, i32, Vec<u8>)> {
        let st = self.state.read().await;
        vec![render_tray_icon(
            32,
            st.unread_count,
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
            tray_title(&self.profile),
            subtitle,
        )
    }

    async fn activate(&self, _x: i32, _y: i32) {
        let _ = self.cmd_tx.send(TeamsCommand::ToggleVisibility).await;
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

struct TrayMenu {
    state: Arc<RwLock<TeamsState>>,
    cmd_tx: mpsc::Sender<TeamsCommand>,
    quit_tx: mpsc::Sender<()>,
    revision: AtomicU32,
}

impl TrayMenu {
    fn next_revision(&self) -> u32 {
        // Relaxed ordering suffices: monotonic counter for DBusMenu revision notifications.
        self.revision.fetch_add(1, Ordering::Relaxed) + 1
    }

    fn current_revision(&self) -> u32 {
        // Relaxed ordering suffices: informational menu revision tag.
        self.revision.load(Ordering::Relaxed)
    }

    async fn build_layout(&self, parent_id: i32) -> DbusMenuItem {
        let st = self.state.read().await.clone();
        if parent_id != MENU_ID_ROOT {
            return (parent_id, item_props(parent_id, &st), Vec::new());
        }

        let ids = [
            MENU_ID_SHOW_HIDE,
            MENU_ID_STATUS,
            MENU_ID_SEP_1,
            MENU_ID_MUTE,
            MENU_ID_CAMERA,
            MENU_ID_LEAVE,
            MENU_ID_SEP_2,
            MENU_ID_RELOAD,
            MENU_ID_QUIT,
        ];
        let children = ids
            .into_iter()
            .filter_map(|id| {
                OwnedValue::try_from(Value::from((
                    id,
                    item_props(id, &st),
                    Vec::<OwnedValue>::new(),
                )))
                .ok()
            })
            .collect();

        let mut root_props = HashMap::new();
        if let Ok(v) = OwnedValue::try_from(Value::from("submenu")) {
            root_props.insert("children-display".to_owned(), v);
        }
        (MENU_ID_ROOT, root_props, children)
    }
}

#[interface(name = "com.canonical.dbusmenu")]
impl TrayMenu {
    #[zbus(property)]
    async fn version(&self) -> u32 {
        3
    }

    #[zbus(property)]
    async fn text_direction(&self) -> &'static str {
        "ltr"
    }

    #[zbus(property)]
    async fn status(&self) -> &'static str {
        "normal"
    }

    #[zbus(property)]
    async fn icon_theme_path(&self) -> Vec<String> {
        Vec::new()
    }

    async fn get_layout(
        &self,
        parent_id: i32,
        _recursion_depth: i32,
        _property_names: Vec<String>,
    ) -> (u32, DbusMenuItem) {
        (self.current_revision(), self.build_layout(parent_id).await)
    }

    async fn get_group_properties(
        &self,
        ids: Vec<i32>,
        _property_names: Vec<String>,
    ) -> Vec<(i32, HashMap<String, OwnedValue>)> {
        let st = self.state.read().await.clone();
        ids.into_iter()
            .map(|id| (id, item_props(id, &st)))
            .collect()
    }

    async fn get_property(&self, id: i32, name: String) -> OwnedValue {
        let st = self.state.read().await.clone();
        item_props(id, &st)
            .remove(&name)
            .unwrap_or_else(|| OwnedValue::from(0i32))
    }

    async fn event(&self, id: i32, event_id: String, _data: OwnedValue, _timestamp: u32) {
        if event_id != "clicked" {
            return;
        }
        match id {
            MENU_ID_SHOW_HIDE => {
                let _ = self.cmd_tx.send(TeamsCommand::ToggleVisibility).await;
            }
            MENU_ID_MUTE => {
                let _ = self.cmd_tx.send(TeamsCommand::ToggleMute).await;
            }
            MENU_ID_CAMERA => {
                let _ = self.cmd_tx.send(TeamsCommand::ToggleCamera).await;
            }
            MENU_ID_LEAVE => {
                let _ = self.cmd_tx.send(TeamsCommand::LeaveCall).await;
            }
            MENU_ID_RELOAD => {
                let _ = self.cmd_tx.send(TeamsCommand::Reload).await;
            }
            MENU_ID_QUIT => {
                let _ = self.quit_tx.send(()).await;
            }
            _ => {}
        }
    }

    async fn about_to_show(&self, _id: i32) -> bool {
        true
    }

    #[zbus(signal)]
    async fn layout_updated(
        emitter: &SignalEmitter<'_>,
        revision: u32,
        parent: i32,
    ) -> zbus::Result<()>;
}

fn insert_str(map: &mut HashMap<String, OwnedValue>, k: &str, v: &str) {
    if let Ok(ov) = OwnedValue::try_from(Value::from(v)) {
        map.insert(k.to_owned(), ov);
    }
}

fn insert_bool(map: &mut HashMap<String, OwnedValue>, k: &str, v: bool) {
    map.insert(k.to_owned(), OwnedValue::from(v));
}

fn item_props(id: i32, st: &TeamsState) -> HashMap<String, OwnedValue> {
    let mut map = HashMap::new();
    match id {
        MENU_ID_SHOW_HIDE => {
            let label = if st.minimized {
                "Show Microsoft Teams"
            } else {
                "Hide Microsoft Teams"
            };
            insert_str(&mut map, "label", label);
            insert_bool(&mut map, "enabled", true);
            insert_bool(&mut map, "visible", true);
        }
        MENU_ID_STATUS => {
            insert_str(&mut map, "label", &format_status_header(st));
            insert_bool(&mut map, "enabled", false);
            insert_bool(&mut map, "visible", true);
        }
        MENU_ID_SEP_1 | MENU_ID_SEP_2 => {
            insert_str(&mut map, "type", "separator");
            insert_bool(&mut map, "visible", true);
        }
        MENU_ID_MUTE => {
            let label = if st.in_meeting && st.muted {
                "Unmute Microphone"
            } else {
                "Mute / Unmute Microphone"
            };
            insert_str(&mut map, "label", label);
            insert_bool(&mut map, "enabled", true);
            insert_bool(&mut map, "visible", true);
        }
        MENU_ID_CAMERA => {
            insert_str(&mut map, "label", "Toggle Camera");
            insert_bool(&mut map, "enabled", true);
            insert_bool(&mut map, "visible", true);
        }
        MENU_ID_LEAVE => {
            insert_str(&mut map, "label", "Leave Call");
            insert_bool(&mut map, "enabled", st.in_meeting);
            insert_bool(&mut map, "visible", true);
        }
        MENU_ID_RELOAD => {
            insert_str(&mut map, "label", "Reload Teams");
            insert_bool(&mut map, "enabled", true);
            insert_bool(&mut map, "visible", true);
        }
        MENU_ID_QUIT => {
            insert_str(&mut map, "label", "Quit Microsoft Teams");
            insert_bool(&mut map, "enabled", true);
            insert_bool(&mut map, "visible", true);
        }
        _ => {}
    }
    map
}

fn tray_title(profile: &str) -> String {
    if profile == DEFAULT_PROFILE {
        "Microsoft Teams".to_owned()
    } else {
        format!("Microsoft Teams ({profile})")
    }
}

fn format_status_header(st: &TeamsState) -> String {
    if !st.connected {
        return "Status: Connecting…".to_owned();
    }
    if st.in_meeting {
        let mic = if st.muted { "muted" } else { "mic live" };
        return format!("Status: In meeting ({mic})");
    }
    if st.unread_count > 0 {
        return format!("Status: {} unread", st.unread_count);
    }
    "Status: Ready".to_owned()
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
        return format!(
            "{} unread message(s) · Click to toggle window",
            st.unread_count
        );
    }
    "Click to toggle window · Middle-click to mute".to_owned()
}

fn glyph_3x5(ch: char) -> [u8; 5] {
    match ch {
        '1' => [0b010, 0b110, 0b010, 0b010, 0b111],
        '2' => [0b111, 0b001, 0b111, 0b100, 0b111],
        '3' => [0b111, 0b001, 0b111, 0b001, 0b111],
        '4' => [0b101, 0b101, 0b111, 0b001, 0b001],
        '5' => [0b111, 0b100, 0b111, 0b001, 0b111],
        '6' => [0b111, 0b100, 0b111, 0b101, 0b111],
        '7' => [0b111, 0b001, 0b010, 0b010, 0b010],
        '8' => [0b111, 0b101, 0b111, 0b101, 0b111],
        '9' => [0b111, 0b101, 0b111, 0b001, 0b111],
        _ => [0b000, 0b010, 0b111, 0b010, 0b000],
    }
}

fn render_tray_icon(
    size: i32,
    unread_count: u32,
    in_meeting: bool,
    muted: bool,
) -> (i32, i32, Vec<u8>) {
    let s = size.max(24) as usize;
    let mut buf = vec![0u8; s * s * 4];
    let sf = s as f32;
    let pad = 1.5;
    let radius = sf * 0.22;

    let badge_cx = (sf * 0.72).round();
    let badge_cy = (sf * 0.72).round();
    let badge_r = if in_meeting { sf * 0.21 } else { sf * 0.26 };

    for y in 0..s {
        for x in 0..s {
            let fx = x as f32 + 0.5;
            let fy = y as f32 + 0.5;
            let idx = (y * s + x) * 4;

            let half = sf * 0.5 - pad;
            let dx = (fx - sf * 0.5).abs() - (half - radius);
            let dy = (fy - sf * 0.5).abs() - (half - radius);
            let outside = dx.max(0.0).hypot(dy.max(0.0)) + dx.max(dy).min(0.0) - radius;
            if outside > 0.75 {
                continue;
            }
            let alpha = ((0.75 - outside) / 1.5).clamp(0.0, 1.0);

            let t = (fx + fy) / (2.0 * sf);
            let mut r = (107.0 + (58.0 - 107.0) * t) as u8;
            let mut g = (115.0 + (63.0 - 115.0) * t) as u8;
            let mut b = (255.0 + (158.0 - 255.0) * t) as u8;
            let mut a = (alpha * 255.0) as u8;

            let nx = fx / sf;
            let ny = fy / sf;
            let in_top_bar = (0.22..=0.76).contains(&nx) && (0.25..=0.37).contains(&ny);
            let in_stem = (0.43..=0.55).contains(&nx) && (0.37..=0.74).contains(&ny);
            if in_top_bar || in_stem {
                (r, g, b, a) = (255, 255, 255, 255);
            }

            if in_meeting || unread_count > 0 {
                let dist = (fx - badge_cx).hypot(fy - badge_cy);
                if dist <= badge_r + 1.0 {
                    if dist <= badge_r - 0.5 {
                        if in_meeting {
                            (r, g, b) = if muted { (239, 68, 68) } else { (34, 197, 94) };
                        } else {
                            (r, g, b) = (234, 88, 12);
                        }
                        a = 255;
                    } else {
                        (r, g, b, a) = (20, 20, 28, 235);
                    }
                }
            }

            buf[idx] = a;
            buf[idx + 1] = r;
            buf[idx + 2] = g;
            buf[idx + 3] = b;
        }
    }

    if !in_meeting && unread_count > 0 {
        let ch = match unread_count {
            1..=9 => char::from(b'0' + unread_count as u8),
            _ => '+',
        };
        let bitmap = glyph_3x5(ch);
        let scale = if s >= 32 { 2usize } else { 1usize };
        let gw = 3 * scale;
        let gh = 5 * scale;
        let origin_x = (badge_cx as usize).saturating_sub(gw / 2);
        let origin_y = (badge_cy as usize).saturating_sub(gh / 2);
        for (row_idx, &row_bits) in bitmap.iter().enumerate() {
            for col_idx in 0..3 {
                if (row_bits >> (2 - col_idx)) & 1 == 1 {
                    for dy in 0..scale {
                        for dx in 0..scale {
                            let px = origin_x + col_idx * scale + dx;
                            let py = origin_y + row_idx * scale + dy;
                            if px < s && py < s {
                                let idx = (py * s + px) * 4;
                                buf[idx] = 255;
                                buf[idx + 1] = 255;
                                buf[idx + 2] = 255;
                                buf[idx + 3] = 255;
                            }
                        }
                    }
                }
            }
        }
    }

    (s as i32, s as i32, buf)
}

fn is_kde_with_plasma_applet(profile: &str) -> bool {
    if profile != DEFAULT_PROFILE {
        return false;
    }
    let is_kde = std::env::var("XDG_CURRENT_DESKTOP")
        .map(|v| v.to_ascii_uppercase().contains("KDE"))
        .unwrap_or(false);
    if !is_kde {
        return false;
    }
    let user_plasmoid = dirs::data_local_dir()
        .unwrap_or_else(|| PathBuf::from(".local/share"))
        .join("plasma/plasmoids")
        .join(PLASMOID_ID)
        .join("metadata.json");
    let sys_plasmoid = PathBuf::from("/usr/share/plasma/plasmoids")
        .join(PLASMOID_ID)
        .join("metadata.json");
    user_plasmoid.exists() || sys_plasmoid.exists()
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
    profile: String,
    state: Arc<RwLock<TeamsState>>,
    cmd_tx: mpsc::Sender<TeamsCommand>,
    quit_tx: mpsc::Sender<()>,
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

    let cam_state = Arc::new(RwLock::new(camera::query_status()));
    let dbus_service_registered = register_applet_service(
        &conn,
        profile.clone(),
        Arc::clone(&state),
        Arc::clone(&cam_state),
        cmd_tx.clone(),
        quit_tx.clone(),
    )
    .await;

    // Avoid duplicating the tray icon when our native KDE Plasma 6 applet is installed on KDE.
    let use_sni = cfg.tray && !is_kde_with_plasma_applet(&profile);
    let tray_registered = if use_sni {
        register_tray(
            &conn,
            profile.clone(),
            Arc::clone(&state),
            cmd_tx.clone(),
            quit_tx,
        )
        .await
    } else {
        if cfg.tray {
            info!("KDE Plasma applet detected; serving native Plasma 6 applet via {DBUS_BUS_NAME}");
        }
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
                if dbus_service_registered {
                    emit_applet_state(&conn, &profile, &st, &cam_state).await;
                }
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
                    send_desktop_notification(&conn, &profile, &title, &body, &tag).await;
                }
            }
        }
    }

    handles.release_inhibit(&conn).await;
}

async fn register_applet_service(
    conn: &Connection,
    profile: String,
    state: Arc<RwLock<TeamsState>>,
    cam_state: Arc<RwLock<CameraStatus>>,
    cmd_tx: mpsc::Sender<TeamsCommand>,
    quit_tx: mpsc::Sender<()>,
) -> bool {
    let bus_name = if profile == DEFAULT_PROFILE {
        DBUS_BUS_NAME.to_owned()
    } else {
        format!("{DBUS_BUS_NAME}.{profile}")
    };
    let svc = TeamsDbusService {
        profile,
        state,
        cam_state,
        cmd_tx,
        quit_tx,
    };
    if let Err(err) = conn.object_server().at(DBUS_OBJECT_PATH, svc).await {
        warn!(%err, "failed to export TeamsRs D-Bus service object");
        return false;
    }
    if let Err(err) = conn.request_name(bus_name.as_str()).await {
        warn!(%err, %bus_name, "failed to acquire TeamsRs D-Bus service name");
        return false;
    }
    info!(%bus_name, path = DBUS_OBJECT_PATH, "registered D-Bus applet service");
    true
}

async fn emit_applet_state(
    conn: &Connection,
    profile: &str,
    st: &TeamsState,
    cam_state: &Arc<RwLock<CameraStatus>>,
) {
    let Ok(iface_ref) = conn
        .object_server()
        .interface::<_, TeamsDbusService>(DBUS_OBJECT_PATH)
        .await
    else {
        return;
    };
    let cam = cam_state.read().await.clone();
    let json = AppletSnapshot::build(profile, st, &cam).to_json();
    let _ = TeamsDbusService::state_changed(iface_ref.signal_emitter(), &json).await;
}

async fn register_tray(
    conn: &Connection,
    profile: String,
    state: Arc<RwLock<TeamsState>>,
    cmd_tx: mpsc::Sender<TeamsCommand>,
    quit_tx: mpsc::Sender<()>,
) -> bool {
    let menu = TrayMenu {
        state: Arc::clone(&state),
        cmd_tx: cmd_tx.clone(),
        quit_tx,
        revision: AtomicU32::new(1),
    };
    if let Err(err) = conn.object_server().at(MENU_PATH, menu).await {
        warn!(%err, "failed to export DBusMenu object");
        return false;
    }

    let item = TrayItem {
        profile,
        state,
        cmd_tx,
    };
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
            info!(%service_name, "registered StatusNotifierItem tray icon + DBusMenu");
            true
        }
        Err(err) => {
            debug!(%err, "StatusNotifierWatcher unavailable; tray icon not shown");
            false
        }
    }
}

async fn emit_tray_updates(conn: &Connection, st: &TeamsState) {
    if let Ok(iface_ref) = conn
        .object_server()
        .interface::<_, TrayItem>(SNI_PATH)
        .await
    {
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

    if let Ok(menu_ref) = conn
        .object_server()
        .interface::<_, TrayMenu>(MENU_PATH)
        .await
    {
        let rev = menu_ref.get().await.next_revision();
        let _ = TrayMenu::layout_updated(menu_ref.signal_emitter(), rev, MENU_ID_ROOT).await;
    }
}

async fn send_desktop_notification(
    conn: &Connection,
    profile: &str,
    title: &str,
    body: &str,
    tag: &str,
) {
    let actions: Vec<&str> = vec!["default", "Open Teams"];
    let mut hints: HashMap<&str, Value<'_>> = HashMap::new();
    hints.insert("desktop-entry", Value::from("teams-rs"));
    hints.insert("category", Value::from("im.received"));
    if !tag.is_empty() {
        hints.insert("x-teams-rs-tag", Value::from(tag));
    }

    let app_name = tray_title(profile);
    let res = conn
        .call_method(
            Some("org.freedesktop.Notifications"),
            "/org/freedesktop/Notifications",
            Some("org.freedesktop.Notifications"),
            "Notify",
            &(
                app_name.as_str(),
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
                    .deserialize::<(u32, HashMap<String, OwnedValue>)>()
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
        if let Ok((_session, shortcut_id, _timestamp, _options)) =
            sig.body()
                .deserialize::<(OwnedObjectPath, String, u64, HashMap<String, OwnedValue>)>()
        {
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
    fn renders_valid_argb32_tray_icon_with_numeric_badge() {
        let (w, h, bytes_empty) = render_tray_icon(32, 0, false, false);
        let (w2, h2, bytes_unread) = render_tray_icon(32, 5, false, false);
        assert_eq!((w, h), (32, 32));
        assert_eq!((w2, h2), (32, 32));
        assert_eq!(bytes_empty.len(), 32 * 32 * 4);
        assert_ne!(bytes_empty, bytes_unread);
    }

    #[test]
    fn formats_tooltips_and_applet_snapshot() {
        let st = TeamsState {
            connected: true,
            unread_count: 3,
            in_meeting: true,
            muted: true,
            attached_pages: 1,
            minimized: true,
        };
        let cam = CameraStatus {
            available: true,
            framing_supported: true,
            framing: true,
            background: "off".to_owned(),
        };
        assert_eq!(
            format_tooltip_subtitle(&st),
            "In meeting (muted) · 3 unread"
        );
        let json = AppletSnapshot::build("default", &st, &cam).to_json();
        assert!(json.contains("\"unread_count\":3"));
        assert!(json.contains("\"camera_framing\":true"));
    }
}
