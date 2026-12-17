# VPN Switcher

A lightweight, pure-Rust system tray and CLI selector for Linux that switches between **Cloudflare WARP** and **ProtonVPN**, automatically remembering and reconnecting to your **last ProtonVPN server** whenever you switch back from WARP.

## Quick Install (One Command)

Installs `vpn-switcher`, configures autostart (systemd user service or XDG autostart), and starts the tray icon immediately with no manual steps. When a prebuilt GitHub Release is available for `x86_64` or `aarch64`, it downloads and SHA-256 verifies it automatically; otherwise it clones and builds from source.

**Private repo (via GitHub CLI `gh`):**

```bash
gh api repos/MarblemanPrime/vpn-switcher/contents/install.sh -H "Accept: application/vnd.github.raw" | bash
```

Or with the **`Super+Ctrl+S`** global shortcut enabled automatically:

```bash
gh api repos/MarblemanPrime/vpn-switcher/contents/install.sh -H "Accept: application/vnd.github.raw" | bash -s -- --shortcut
```

**From a cloned repo:**

```bash
git clone https://github.com/MarblemanPrime/vpn-switcher.git && cd vpn-switcher && ./install.sh --shortcut
```

*(If the repository is public, `curl -fsSL https://raw.githubusercontent.com/MarblemanPrime/vpn-switcher/main/install.sh | bash -s -- --shortcut` also works without `gh`.)*

## Highlights

- **Event-Driven D-Bus Architecture & Tray IPC**:
  - Reads NetworkManager active connections directly over system D-Bus and subscribes to `PropertiesChanged` signals for instant (<250 ms) status updates without 3-second subprocess polling (60 s safety fallback poll).
  - Exposes `io.github.vpnswitcher.Control` on the session bus so global shortcuts (`Super+Ctrl+S`) delegate directly to the running tray daemon for immediate `Switching...` feedback.
- **Pure Rust, Zero GUI/Python Runtime Dependencies**: Uses `ksni` + `zbus` (pure Rust D-Bus `StatusNotifierItem` + `DBusMenu`), so the single compiled binary works across Ubuntu/GNOME, KDE Plasma, XFCE, Sway/Waybar, Hyprland, and any `StatusNotifierWatcher`-compatible tray without requiring GTK, Qt, or Python tray bindings.
- **Cross-Distro ProtonVPN Auto-Detection**:
  - Cleanly disconnects via ProtonVPN's running tray `DBusMenu` first, then falls back automatically to whichever ProtonVPN installation is present:
    1. **Native Python packages** (Debian/Ubuntu `.deb`, Fedora RPM, Arch AUR)
    2. **Snap** (`proton-vpn`)
    3. **Flatpak** (`com.protonvpn.www`)
    4. **Legacy/Standalone CLI** (`protonvpn-cli` / `protonvpn`)
    5. **NetworkManager / WireGuard** (`nmcli` + `/sys/class/net/proton0` fallback)
- **Tray Controls**:
  - **Left-click / Right-click**: Opens the selector menu showing current status, `⇄ Switch to ...`, checkmarks for `Cloudflare WARP` and `ProtonVPN (<last server>)`, a `Recent ProtonVPN` submenu (when multiple servers have been used), `Disconnect All`, `Refresh Status`, `Shortcut: Super+Ctrl+S` toggle, and `Quit`.
  - **Middle-click / Double-click** (single left-click on KDE/Waybar): Immediately toggles between Cloudflare WARP and your last ProtonVPN connection.
- **Optional Global Keyboard Shortcut** (default `Super+Ctrl+S`):
  - Register via `./install.sh --shortcut`, the tray menu (`Shortcut: Super+Ctrl+S`), or `vpn-switcher shortcut enable [KEY]`.
  - Automatically configures GNOME, Cinnamon, XFCE, or KDE Plasma without touching existing user shortcuts (and prints ready-to-paste config lines for Sway/i3 and Hyprland).
- **Last-Server Memory**: Persists `last_proton_server` and up to 5 `recent_proton_servers` atomically in `~/.config/vpn-switcher/state.json`.

## Installer Options & Alternative Packages

```bash
./install.sh --shortcut              # Register global toggle shortcut (Super+Ctrl+S)
./install.sh --shortcut=Ctrl+Alt+V   # Register a custom shortcut
./install.sh --no-start              # Install/enable without starting the tray immediately
./install.sh --no-autostart          # Do not enable autostart on login
./install.sh --no-systemd            # Use XDG autostart desktop entry instead of systemd --user
./install.sh --from-source           # Build from source instead of downloading a release binary
```

Uninstall cleanly with:

```bash
./uninstall.sh
```

### Arch Linux (`PKGBUILD`)

```bash
cd packaging/arch && makepkg -si
```

### Nix / NixOS

```bash
nix build
```

## CLI Usage

```bash
vpn-switcher tray [--poll-interval 60]      # Run system tray selector (event-driven, 60s fallback poll)
vpn-switcher status [--json]                # Show current WARP, ProtonVPN & remembered server
vpn-switcher toggle [--notify]              # Switch WARP <-> last ProtonVPN server
vpn-switcher warp [--notify]                # Switch to Cloudflare WARP
vpn-switcher proton [SERVER] [--notify]     # Switch to last ProtonVPN server (or e.g. FR#197)
vpn-switcher disconnect [--notify]          # Disconnect both VPNs
vpn-switcher shortcut enable [KEY]          # Enable global toggle shortcut (default Super+Ctrl+S)
vpn-switcher shortcut disable               # Disable global toggle shortcut
vpn-switcher shortcut status [--json]       # Show global shortcut status
vpn-switcher sync                           # Re-sync ProtonVPN GUI with an active tunnel
vpn-switcher detect                         # Show detected ProtonVPN backend
```

## Development

```bash
cargo fmt --all -- --check
cargo clippy --all-targets -- -D warnings
cargo test
cargo build --release
```
