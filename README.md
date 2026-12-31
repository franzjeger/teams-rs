# teams-rs

A modern, zero-Electron, pure-Rust Linux desktop host for **Microsoft Teams 2.x** (`https://teams.cloud.microsoft`).

Instead of bundling a 250 MB copy of Electron + Node.js that inevitably falls behind Microsoft's browser version checks, `teams-rs` pairs an **isolated system Chromium/Chrome instance** (updated automatically by your package manager or Flatpak) with a **tiny, pure-Rust host daemon** speaking directly to:

- **Chrome DevTools Protocol (CDP)** over a private, user-only ephemeral `DevToolsActivePort` (zero Node.js, zero MV3 extension hacks, works identically with native `chromium` / `google-chrome` / `microsoft-edge` / `brave` and Flatpak `com.google.Chrome` / `org.chromium.Chromium`).
- **Native Wayland + PipeWire Camera & Screen Sharing + WebAuthn/Passkeys** (full hardware decode, screen sharing via `WebRTCPipeWireCapturer`, PipeWire camera pipeline via `WebRtcPipeWireCamera` so filters like Apple Silicon `aurora-camera-denoise` ANE/AVE denoising and Center Stage work instead of raw V4L2, plus Touch ID / FIDO2 passkeys).
- **D-Bus `org.kde.StatusNotifierItem`** dynamic system tray icon with unread badge and live meeting/mute indicator (works on KDE Plasma, GNOME AppIndicator, Waybar, Sway, Hyprland — zero GTK/C dependencies).
- **`org.freedesktop.portal.Inhibit`** to automatically prevent screen sleep/idle during active meetings (and release cleanly on hangup/exit).
- **`org.freedesktop.portal.GlobalShortcuts`** for native Wayland global mute (`Ctrl+Shift+M`) and camera toggle (`Ctrl+Shift+O`).
- **`org.freedesktop.Notifications`** for native desktop notifications with click-to-focus.
- **Single-instance Unix socket IPC** (`$XDG_RUNTIME_DIR/teams-rs/control.sock`) so CLI commands and keybindings control the live window immediately.

## Architecture

```text
teams-rs (Rust binary, ~5 MB)
  ├── Browser Supervisor  ──► System Chromium / Chrome / Edge / Flatpak Chrome
  │                            (--app=https://teams.cloud.microsoft, isolated profile, Wayland + PipeWire)
  ├── CDP Client (WS)     ◄──► Runtime.addBinding("__teamsRsEmit") + Page.addScriptToEvaluateOnNewDocument
  │                            (unread count, meeting/mute state, notification bridge, call controls)
  ├── D-Bus Desktop Layer ──► StatusNotifierItem tray, XDG Inhibit, XDG GlobalShortcuts, Notifications
  └── Unix Control Socket ◄── teams-rs {raise|toggle-mute|toggle-camera|leave-call|status|quit}
```

## Quick Start

```bash
cargo build --release
install -Dm755 target/release/teams-rs ~/.local/bin/teams-rs

# Check detected browser engine & session
teams-rs doctor

# Install desktop entry, icon, and systemd user service
teams-rs install-desktop

# Launch Teams
teams-rs
```

## CLI Commands

```bash
teams-rs                   # Launch Teams (or raise existing window)
teams-rs doctor            # Inspect detected browsers, Wayland, and paths
teams-rs status            # Print JSON status (connected, unread, in_meeting, muted)
teams-rs raise             # Bring Teams window to the front
teams-rs toggle-mute       # Toggle microphone mute in active call
teams-rs toggle-camera     # Toggle camera in active call
teams-rs leave-call        # Hang up active call
teams-rs reload            # Reload Teams page
teams-rs quit              # Gracefully stop Teams host
teams-rs init-config       # Write default ~/.config/teams-rs/config.toml
teams-rs install-desktop   # Install .desktop launcher, icon, and user unit
```

## Configuration

Generate `~/.config/teams-rs/config.toml` with `teams-rs init-config`:

```toml
url = "https://teams.cloud.microsoft"
browser = "auto" # or "chromium", "google-chrome-stable", "flatpak:com.google.Chrome"
wayland = true
pipewire = true
tray = true
inhibit_in_meeting = true
global_shortcuts = true
native_notifications = true
# custom_css_path = "/home/you/.config/teams-rs/custom.css"
extra_browser_args = []
```

## Arch Linux (`x86_64` & `aarch64`)

A ready-to-use `PKGBUILD` is included in `packaging/arch/PKGBUILD`.

## License

MIT
