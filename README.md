# VPN Switcher

[![CI](https://github.com/MarblemanPrime/vpn-switcher/actions/workflows/ci.yml/badge.svg)](https://github.com/MarblemanPrime/vpn-switcher/actions/workflows/ci.yml)
[![Latest Release](https://img.shields.io/github/v/release/MarblemanPrime/vpn-switcher)](https://github.com/MarblemanPrime/vpn-switcher/releases/latest)
[![License: MIT OR Apache-2.0](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue.svg)](LICENSE-MIT)
[![unsafe forbidden](https://img.shields.io/badge/unsafe-forbidden-brightgreen.svg)](src/lib.rs)

A lightweight, pure-Rust system tray and CLI selector for Linux that switches between **Cloudflare WARP** and **ProtonVPN**, automatically remembering and reconnecting to your **last ProtonVPN server** whenever you switch back from WARP.

> [!NOTE]
> This project is **100% vibe-coded** — designed, written, and iterated end-to-end with AI assistance under human direction and tested on Linux. Please review the source code yourself before running it in sensitive or high-assurance environments.

## Quick Install (One Command)

Installs `vpn-switcher`, sets up autostart (systemd user service or XDG autostart), and starts the tray icon immediately. Prebuilt `x86_64` and `aarch64` GitHub Release binaries are downloaded and SHA-256 verified automatically; otherwise it builds from source.

```bash
curl -fsSL https://raw.githubusercontent.com/MarblemanPrime/vpn-switcher/main/install.sh | bash
```

To also register the **`Super+Ctrl+S`** global toggle shortcut:

```bash
curl -fsSL https://raw.githubusercontent.com/MarblemanPrime/vpn-switcher/main/install.sh | bash -s -- --shortcut
```

**From source:**

```bash
git clone https://github.com/MarblemanPrime/vpn-switcher.git
cd vpn-switcher
./install.sh --shortcut
```

## Highlights

- **Pure Rust, Zero GUI/Python Runtime Dependencies**: Uses `ksni` + `zbus` (pure-Rust D-Bus `StatusNotifierItem` + `DBusMenu`). Prebuilt `x86_64` and `aarch64` release binaries are statically linked with `musl` for broad Linux distro and glibc compatibility — no GTK, Qt, or Python tray bindings required.
- **Event-Driven NetworkManager D-Bus Monitoring**: Reads active connections directly over system D-Bus and coalesces `PropertiesChanged` signals (300 ms settle / 1 s max hold) for instant status updates without polling subprocesses (60 s safety fallback poll).
- **Tray Daemon IPC**: Exposes `io.github.vpnswitcher.Control` on the session bus so global shortcuts (`Super+Ctrl+S`) and CLI commands delegate directly to the running tray daemon for immediate `Switching...` feedback.
- **Cross-Distro ProtonVPN Auto-Detection**:
  1. Cleanly disconnects via ProtonVPN's running tray `DBusMenu` first.
  2. Falls back automatically to whichever ProtonVPN installation is available:
     - **Native Python packages** (Debian/Ubuntu `.deb`, Fedora RPM, Arch AUR)
     - **Snap** (`proton-vpn`)
     - **Flatpak** (`com.protonvpn.www`)
     - **Legacy/Standalone CLI** (`protonvpn-cli` / `protonvpn`)
     - **NetworkManager / WireGuard** (`nmcli` + `/sys/class/net/proton0` fallback)
- **ProtonVPN GUI Auto-Sync**: Re-syncs a running `protonvpn-app` tray/window when an external `ProtonVPNAPI` connect leaves the GUI out of sync.
- **Last-Server Memory & Recent Servers**: Atomically stores `last_proton_server` and up to 5 `recent_proton_servers` in `~/.config/vpn-switcher/state.json`.
- **Optional Global Shortcut** (default `Super+Ctrl+S`): Toggle from the tray menu, installer (`--shortcut`), or CLI (`vpn-switcher shortcut enable [KEY]`).
- **Silent Operation**: Updates state visually in the tray icon and menu without spamming desktop notifications.

## Tray Controls

- **Left-click / Right-click**: Opens the menu with current status, `⇄ Switch to ...`, checkmarks for `Cloudflare WARP` and `ProtonVPN (<last server>)`, a `Recent ProtonVPN` submenu (when multiple servers have been used), `Disconnect All`, `Refresh Status`, `Shortcut: Super+Ctrl+S` toggle, and `Quit`.
- **Middle-click / Double-click** (single left-click on KDE/Waybar): Immediately toggles between Cloudflare WARP and your last ProtonVPN connection.

## Desktop & Distro Compatibility

| Environment | System Tray | Global Shortcut Setup |
|---|---|---|
| Ubuntu / GNOME (`ubuntu-appindicators`) | Supported | Automatic (`gsettings`) |
| Vanilla GNOME (Fedora, Debian, Arch) | Requires `gnome-shell-extension-appindicator` | Automatic (`gsettings`) |
| Cinnamon | Supported | Automatic (`gsettings`) |
| XFCE | Supported | Automatic (`xfconf-query`) |
| KDE Plasma | Supported | Automatic (`kwriteconfig6` / `kwriteconfig5`) |
| Sway / i3 / Hyprland | Supported (Waybar/etc.) | Prints ready-to-paste config lines |

Autostart automatically selects `systemd --user` when `graphical-session.target` is active (GNOME, KDE Plasma) and falls back to XDG autostart (`~/.config/autostart`) on desktop environments that do not activate it (XFCE, Cinnamon, MATE, LXQt, Sway, Hyprland, i3).

## Security & Resource Footprint

- `#![forbid(unsafe_code)]` and `#![deny(clippy::unwrap_used, clippy::expect_used)]` enforced across the entire production crate.
- Shared, self-healing D-Bus connections with bounded timeouts (`2s`–`3s`) and a bounded tray command channel (`sync_channel(32)`).
- Release archives verified via strict SHA-256 matching and tar path-traversal checks in `install.sh`.
- Private `0700`/`0600` state & lock files with symlink/FIFO rejection, atomic writes, and cross-process locking.
- Systemd user unit runs with `UMask=0077`, `LimitCORE=0`, `TasksMax=64`, and restart rate limiting *(intentionally without `PrivateTmp=yes` or `NoNewPrivileges=yes` so Ubuntu AppArmor allows D-Bus IPC to `snap.proton-vpn` and `snap-confine`)*.
- **Measured footprint** (release build on Linux `x86_64`): ~2.2 MB binary, ~4.9 MB RSS (~0.75 MB anonymous heap), 10 threads, near-zero idle CPU.

## Installer Options & Packages

```bash
./install.sh --shortcut              # Register global toggle shortcut (Super+Ctrl+S)
./install.sh --shortcut=Ctrl+Alt+V   # Register a custom shortcut
./install.sh --no-start              # Install/enable without starting the tray now
./install.sh --no-autostart          # Do not enable autostart on login
./install.sh --no-systemd            # Use XDG autostart desktop entry instead of systemd --user
./install.sh --from-source           # Build from source instead of downloading a release binary
```

### Arch Linux (`PKGBUILD`)

```bash
cd packaging/arch && makepkg -si
```

### Nix / NixOS

```bash
nix build
```

### Uninstall

```bash
./uninstall.sh
```

## CLI Usage

```bash
vpn-switcher tray [--poll-interval 60]      # Run system tray selector (event-driven, 60s fallback poll)
vpn-switcher status [--json]                # Show current WARP, ProtonVPN & remembered server
vpn-switcher toggle                         # Switch WARP <-> last ProtonVPN server
vpn-switcher warp                           # Switch to Cloudflare WARP
vpn-switcher proton [SERVER]                # Switch to last ProtonVPN server (or e.g. FR#197)
vpn-switcher disconnect                     # Disconnect both VPNs
vpn-switcher shortcut enable [KEY]          # Enable global toggle shortcut (default Super+Ctrl+S)
vpn-switcher shortcut disable               # Disable global toggle shortcut
vpn-switcher shortcut status [--json]       # Show global shortcut status
vpn-switcher sync                           # Re-sync ProtonVPN GUI with an active tunnel
vpn-switcher detect                         # Show detected ProtonVPN backend
```

## Formal Verification (Lean 4)

Core logic invariants are formally modeled and machine-checked in Lean 4 under [`formal/`](formal/) (zero `sorry`, zero custom axioms, Lean core only — no Mathlib required):

- **[`State.lean`](formal/VpnSwitcherProofs/State.lean)**: Server-name validation (non-empty, length `≤ 64`, no leading `-`, no shell metacharacters), `recent_proton_servers` cap/dedup/validity, `last_proton_server ∈ recent_proton_servers`, `SwitcherState::normalized` idempotence, and `record_proton_server` invariant preservation.
- **[`Manager.lean`](formal/VpnSwitcherProofs/Manager.lean)**: WARP/ProtonVPN mutual exclusion, fail-safe abort on disconnect failure (no accidental double tunnel), ProtonVPN → WARP → ProtonVPN round-trip server memory, `disconnect_all` memory preservation, tray-to-toggle consistency, and icon bijection.
- **[`Shortcut.lean`](formal/VpnSwitcherProofs/Shortcut.lean)**: Modifier requirement, parse/format round-trips across Display/GNOME/XFCE/KDE, GVariant escape round-trip, and preservation of existing user shortcuts on add/remove.
- **[`SchedulerAndParsers.lean`](formal/VpnSwitcherProofs/SchedulerAndParsers.lean)**: Trailing-edge event coalescer boundedness (no starvation past `t0 + 1000 ms`), ANSI/control-char stripping and length bounding in `sanitize_output_snippet`, NetworkManager `pvpn-killswitch` exclusion, and sentinel JSON parsing.

Formal modeling caught a real bug in `SwitcherState::normalized` where `truncate(5)` could drop `last_proton_server` (breaking both membership and idempotence); this is now fixed in [src/state.rs](src/state.rs) with a regression test.

Run the proofs locally:

```bash
cd formal && lake build
```

## Development

```bash
cargo fmt --all -- --check
cargo clippy --all-targets -- -D warnings
cargo test --locked
cargo build --release --locked
bash -n install.sh uninstall.sh
```

See [CONTRIBUTING.md](CONTRIBUTING.md) for guidelines and [SECURITY.md](SECURITY.md) for reporting vulnerabilities.

## License

Licensed under either of:

- **MIT License** ([LICENSE-MIT](LICENSE-MIT))
- **Apache License, Version 2.0** ([LICENSE-APACHE](LICENSE-APACHE))

at your option.

Unless you explicitly state otherwise, any contribution intentionally submitted for inclusion in this repository by you, as defined in the Apache-2.0 license, shall be dual licensed as above, without any additional terms or conditions.
