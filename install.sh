#!/usr/bin/env bash
set -euo pipefail

export PATH="${HOME}/.cargo/bin:${PATH}"

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
BIN_DIR="${HOME}/.local/bin"
BIN_TARGET="${BIN_DIR}/vpn-switcher"
APP_DIR="${HOME}/.local/share/applications"
ICON_DIR="${HOME}/.local/share/icons/hicolor/scalable/apps"
AUTOSTART_DIR="${HOME}/.config/autostart"
SYSTEMD_USER_DIR="${HOME}/.config/systemd/user"
DESKTOP_NAME="vpn-switcher.desktop"

INSTALL_AUTOSTART=1
INSTALL_SYSTEMD=0
ENABLE_SHORTCUT=0
SHORTCUT_KEY="Super+Ctrl+S"

for arg in "$@"; do
    case "$arg" in
        --no-autostart)
            INSTALL_AUTOSTART=0
            ;;
        --systemd)
            INSTALL_SYSTEMD=1
            ;;
        --shortcut)
            ENABLE_SHORTCUT=1
            ;;
        --shortcut=*)
            ENABLE_SHORTCUT=1
            SHORTCUT_KEY="${arg#*=}"
            ;;
        -h|--help)
            cat <<'EOF'
Usage: ./install.sh [--no-autostart] [--systemd] [--shortcut[=KEY]]

Builds the Rust release binary and installs:
  - ~/.local/bin/vpn-switcher
  - ~/.local/share/icons/hicolor/scalable/apps/vpn-switcher.svg
  - ~/.local/share/applications/vpn-switcher.desktop
  - ~/.config/autostart/vpn-switcher.desktop (unless --no-autostart)
  - ~/.config/systemd/user/vpn-switcher.service (if --systemd is passed)
  - Global desktop toggle shortcut (if --shortcut is passed; default Super+Ctrl+S)
EOF
            exit 0
            ;;
        *)
            echo "Unknown option: $arg" >&2
            exit 1
            ;;
    esac
done

if ! command -v cargo >/dev/null 2>&1; then
    echo "cargo not found in PATH (tried \$HOME/.cargo/bin too). Install Rust from https://rustup.rs" >&2
    exit 1
fi

echo "Building vpn-switcher (release)..."
cargo build --release --manifest-path "${SCRIPT_DIR}/Cargo.toml"

mkdir -p "$BIN_DIR" "$APP_DIR" "$ICON_DIR"
install -m 755 "${SCRIPT_DIR}/target/release/vpn-switcher" "$BIN_TARGET"
install -m 644 "${SCRIPT_DIR}/icons/vpn-switcher.svg" "${ICON_DIR}/vpn-switcher.svg"

cat > "${APP_DIR}/${DESKTOP_NAME}" <<EOF
[Desktop Entry]
Type=Application
Name=VPN Switcher
Comment=Switch between Cloudflare WARP and your last ProtonVPN server
Exec=${BIN_TARGET} tray
Icon=vpn-switcher
Terminal=false
Categories=Network;Utility;
StartupNotify=false
EOF

if [ "$INSTALL_AUTOSTART" -eq 1 ]; then
    mkdir -p "$AUTOSTART_DIR"
    cp "${APP_DIR}/${DESKTOP_NAME}" "${AUTOSTART_DIR}/${DESKTOP_NAME}"
    echo "Installed autostart entry: ${AUTOSTART_DIR}/${DESKTOP_NAME}"
fi

if [ "$INSTALL_SYSTEMD" -eq 1 ] && command -v systemctl >/dev/null 2>&1; then
    mkdir -p "$SYSTEMD_USER_DIR"
    sed "s|%h/.local/bin/vpn-switcher|${BIN_TARGET}|g" \
        "${SCRIPT_DIR}/packaging/systemd/vpn-switcher.service" \
        > "${SYSTEMD_USER_DIR}/vpn-switcher.service"
    systemctl --user daemon-reload
    systemctl --user enable --now vpn-switcher.service
    echo "Enabled systemd user unit: ${SYSTEMD_USER_DIR}/vpn-switcher.service"
fi

if [ "$ENABLE_SHORTCUT" -eq 1 ]; then
    "$BIN_TARGET" shortcut enable "$SHORTCUT_KEY"
fi

echo "Installed binary:        ${BIN_TARGET}"
echo "Installed desktop entry: ${APP_DIR}/${DESKTOP_NAME}"
echo "Installed icon:          ${ICON_DIR}/vpn-switcher.svg"
