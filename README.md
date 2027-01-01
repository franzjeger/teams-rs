# teams-rs

A modern, zero-Electron, pure-Rust Linux desktop host for **Microsoft Teams 2.x** (`https://teams.cloud.microsoft`).

Instead of bundling a 250 MB copy of Electron + Node.js that falls behind Microsoft's browser version checks, `teams-rs` pairs an **isolated system Chromium/Chrome instance** (kept up to date automatically by your package manager or Flatpak) with a **~3.5 MB pure-Rust host daemon** speaking directly to:

- **Chrome DevTools Protocol (CDP)** over a private, user-only (`0700`) ephemeral `DevToolsActivePort` (zero Node.js, zero MV3 extension hacks, works with native `chromium` / `google-chrome` / `microsoft-edge` / `brave` and Flatpak `com.google.Chrome` / `org.chromium.Chromium`).
- **Native Wayland + PipeWire Camera & Screen Sharing + WebAuthn/Passkeys** (`WebRTCPipeWireCapturer` + `WebRtcPipeWireCamera`, so PipeWire camera pipelines like libcamera and Apple Silicon `aurora-camera-denoise` ANE/AVE denoising + Center Stage face tracking work out of the box instead of raw V4L2).
- **Native KDE Plasma 6 System Tray Applet (`io.github.franzjeger.TeamsRs`)** backed by a signal-driven D-Bus service (live unread badge, meeting/mic indicator, Show/Hide, Call Controls, Center Stage & Background Blur switches, and one-click Launch), plus automatic **`StatusNotifierItem` + `DBusMenu`** fallback on GNOME, Hyprland, Sway, and Waybar (zero duplicate tray icons).
- **`msteams://` deep-link handler** — clicking meeting/chat links in browsers or email routes straight into your active Teams window (strictly allowlisted to Microsoft Teams hosts).
- **Multi-profile / multi-tenant isolation (`--profile`)** — run work and client M365 accounts side by side with isolated browser profiles, sockets, WM classes, and tray icons.
- **`org.freedesktop.portal.Inhibit`** to automatically prevent screen sleep/idle during active meetings (and release cleanly on hangup/exit).
- **`org.freedesktop.portal.GlobalShortcuts`** for native Wayland global mute (`Ctrl+Shift+M`) and camera toggle (`Ctrl+Shift+O`).
- **`org.freedesktop.Notifications`** for native desktop notifications with click-to-focus.

## Architecture

```text
teams-rs (Rust binary, ~3.5 MB)
  ├── Browser Supervisor  ──► System Chromium / Chrome / Edge / Flatpak Chrome
  │                            (--app=https://teams.cloud.microsoft, isolated profile, Wayland + PipeWire)
  ├── CDP Client (WS)     ◄──► Runtime.addBinding("__teamsRsEmit") + Browser.setWindowBounds + Page.navigate
  │                            (unread count, meeting/mute state, notification bridge, show/hide, call controls)
  ├── D-Bus Desktop Layer ──► StatusNotifierItem + DBusMenu, XDG Inhibit, XDG GlobalShortcuts, Notifications
  └── Unix Control Socket ◄── teams-rs {raise|hide|toggle|open|toggle-mute|toggle-camera|leave-call|status|quit}
```

## Quick Start

```bash
cargo build --release
install -Dm755 target/release/teams-rs ~/.local/bin/teams-rs

# Inspect detected browser engine, Wayland session, and PipeWire camera pipeline
teams-rs doctor

# Install .desktop launcher (%u msteams:// handler), icon, and systemd user unit
teams-rs install-desktop

# Launch Teams
teams-rs
```

## CLI Commands

```bash
teams-rs                            # Launch Teams (or raise existing window)
teams-rs --minimized                # Start minimized in the system tray
teams-rs --profile client           # Run a second isolated M365 tenant side by side
teams-rs "msteams://..."            # Open a meeting link directly in the running window
teams-rs doctor                     # Inspect browsers, PipeWire/ANE camera, Wayland, paths
teams-rs status                     # Print JSON state (connected, unread, in_meeting, muted, minimized)
teams-rs raise | hide | toggle      # Show, minimize, or toggle the Teams window
teams-rs toggle-mute                # Toggle microphone mute in active call
teams-rs toggle-camera              # Toggle camera in active call
teams-rs leave-call                 # Hang up active call
teams-rs reload                     # Reload Teams page
teams-rs quit                       # Gracefully stop Teams host
teams-rs camera status              # Inspect Apple Silicon aurora-camera-denoise status
teams-rs camera framing on|off|toggle   # Control Center Stage automatic face tracking
teams-rs camera background off|blur     # Control hardware PipeWire background blur
teams-rs init-config                # Write default ~/.config/teams-rs/config.toml
teams-rs install-desktop            # Install .desktop entry, msteams:// MIME handler, icon, systemd unit
```

## Configuration

Generate `~/.config/teams-rs/config.toml` with `teams-rs init-config`:

```toml
url = "https://teams.cloud.microsoft"
browser = "auto" # or "chromium", "google-chrome-stable", "flatpak:com.google.Chrome"
wayland = true
pipewire = true
tray = true
start_minimized = false
inhibit_in_meeting = true
global_shortcuts = true
native_notifications = true
# center_stage = true # optional: sync aurora-camera-denoise Center Stage on launch
# custom_css_path = "/home/you/.config/teams-rs/custom.css"
extra_browser_args = []
```

## Notes on PipeWire Camera & Flatpak

- Native `chromium` (e.g. `sudo pacman -S chromium`) gets automatic PipeWire camera access with zero sandbox friction and is automatically preferred by `teams-rs` when installed.
- If using Flatpak `com.google.Chrome` with PipeWire camera filters (like `aurora-camera-denoise`), grant XDG camera portal access once:
  ```bash
  flatpak permission-set devices camera com.google.Chrome yes
  ```

## Arch Linux (`x86_64` & `aarch64`)

A ready-to-use `PKGBUILD` is included in `packaging/arch/PKGBUILD`.

## License

MIT
