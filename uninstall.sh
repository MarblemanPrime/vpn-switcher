#!/usr/bin/env bash
set -euo pipefail

BIN_TARGET="${HOME}/.local/bin/vpn-switcher"
APP_DESKTOP="${HOME}/.local/share/applications/vpn-switcher.desktop"
AUTOSTART_DESKTOP="${HOME}/.config/autostart/vpn-switcher.desktop"
ICON_TARGET="${HOME}/.local/share/icons/hicolor/scalable/apps/vpn-switcher.svg"
SYSTEMD_UNIT="${HOME}/.config/systemd/user/vpn-switcher.service"

if [ -x "$BIN_TARGET" ]; then
    "$BIN_TARGET" shortcut disable 2>/dev/null || true
fi

if command -v systemctl >/dev/null 2>&1; then
    systemctl --user stop vpn-switcher-tray.service 2>/dev/null || true
    systemctl --user disable --now vpn-switcher.service 2>/dev/null || true
fi
pkill -u "$(id -u)" -x vpn-switcher 2>/dev/null || true

rm -f "$BIN_TARGET" "$APP_DESKTOP" "$AUTOSTART_DESKTOP" "$ICON_TARGET" "$SYSTEMD_UNIT"

if command -v systemctl >/dev/null 2>&1; then
    systemctl --user daemon-reload 2>/dev/null || true
fi

echo "Uninstalled vpn-switcher binary, shortcut, desktop entries, icon, and systemd unit."
echo "State file (if any) kept at: ${HOME}/.config/vpn-switcher/state.json"
