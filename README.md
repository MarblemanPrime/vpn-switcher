# VPN Switcher

A lightweight, pure-Rust system tray and CLI selector for Linux that switches between **Cloudflare WARP** and **ProtonVPN**, automatically remembering and reconnecting to your **last ProtonVPN server** whenever you switch back from WARP.

## Highlights

- **Pure Rust, Zero GUI/Python Runtime Dependencies**: Uses `ksni` + `zbus` (pure Rust D-Bus `StatusNotifierItem` + `DBusMenu`), so the single compiled binary works across Ubuntu/GNOME, KDE Plasma, XFCE, Sway/Waybar, Hyprland, and any `StatusNotifierWatcher`-compatible tray without requiring GTK, Qt, or Python tray bindings.
- **Cross-Distro ProtonVPN Auto-Detection**:
  - Cleanly disconnects via ProtonVPN's running tray `DBusMenu` first, then falls back automatically to whichever ProtonVPN installation is present:
    1. **Native Python packages** (Debian/Ubuntu `.deb`, Fedora RPM, Arch AUR)
    2. **Snap** (`proton-vpn`)
    3. **Flatpak** (`com.protonvpn.www`)
    4. **Legacy/Standalone CLI** (`protonvpn-cli` / `protonvpn`)
    5. **NetworkManager / WireGuard** (`nmcli` + `/sys/class/net/proton0` fallback)
- **Tray Controls**:
  - **Left-click / Right-click**: Opens the selector menu showing current status, `⇄ Switch to ...`, checkmarks for `Cloudflare WARP` and `ProtonVPN (<last server>)`, a `Recent ProtonVPN` submenu (when multiple servers have been used), `Disconnect All`, `Refresh Status`, and `Quit`.
  - **Middle-click / Double-click** (single left-click on KDE/Waybar): Immediately toggles between Cloudflare WARP and your last ProtonVPN connection.
- **Last-Server Memory**: Persists `last_proton_server` and up to 5 `recent_proton_servers` atomically in `~/.config/vpn-switcher/state.json`.

## Install

### From Source (Any Linux Distro)

```bash
./install.sh                  # Builds release binary, installs ~/.local/bin/vpn-switcher, desktop entry & autostart
./install.sh --no-autostart   # Skip ~/.config/autostart entry
./install.sh --systemd        # Also install & enable ~/.config/systemd/user/vpn-switcher.service
```

Uninstall with:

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
vpn-switcher tray [--poll-interval 3]   # Run system tray selector (default)
vpn-switcher status [--json]            # Show current WARP, ProtonVPN & remembered server
vpn-switcher toggle                     # Switch WARP <-> last ProtonVPN server
vpn-switcher warp                       # Switch to Cloudflare WARP
vpn-switcher proton [SERVER]            # Switch to last ProtonVPN server (or e.g. FR#185)
vpn-switcher disconnect                 # Disconnect both VPNs
vpn-switcher detect                     # Show detected ProtonVPN backend
```

## Development

```bash
cargo fmt --all -- --check
cargo clippy --all-targets -- -D warnings
cargo test
cargo build --release
```
