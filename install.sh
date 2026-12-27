#!/usr/bin/env bash
set -euo pipefail

export PATH="${HOME}/.cargo/bin:${PATH}"

REPO_SLUG="MarblemanPrime/vpn-switcher"
BIN_DIR="${HOME}/.local/bin"
BIN_TARGET="${BIN_DIR}/vpn-switcher"
APP_DIR="${HOME}/.local/share/applications"
ICON_DIR="${HOME}/.local/share/icons/hicolor/scalable/apps"
AUTOSTART_DIR="${HOME}/.config/autostart"
SYSTEMD_USER_DIR="${HOME}/.config/systemd/user"
DESKTOP_NAME="vpn-switcher.desktop"

INSTALL_AUTOSTART=1
USE_SYSTEMD=1
EXPLICIT_SYSTEMD=0
START_NOW=1
ENABLE_SHORTCUT=0
SHORTCUT_KEY="Super+Ctrl+S"
FORCE_SOURCE=0
ALLOW_RUSTUP=1

for arg in "$@"; do
    case "$arg" in
        --no-autostart)
            INSTALL_AUTOSTART=0
            ;;
        --no-systemd)
            USE_SYSTEMD=0
            ;;
        --systemd)
            USE_SYSTEMD=1
            EXPLICIT_SYSTEMD=1
            ;;
        --no-start)
            START_NOW=0
            ;;
        --from-source)
            FORCE_SOURCE=1
            ;;
        --no-rustup)
            ALLOW_RUSTUP=0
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
Usage: install.sh [OPTIONS]

Zero-interaction installer for vpn-switcher (works from a prebuilt release
tarball, a cloned git repository, or piped directly via curl/gh).

Options:
  --shortcut[=KEY]   Register global toggle shortcut (default: Super+Ctrl+S)
  --no-start         Install/enable service without starting the tray now
  --no-autostart     Skip autostart setup (systemd & XDG autostart)
  --no-systemd       Use XDG autostart desktop entry instead of systemd --user
  --from-source      Build from source instead of downloading a release binary
  --no-rustup        Do not auto-install Rust toolchain if cargo is missing
  -h, --help         Show this help message
EOF
            exit 0
            ;;
        *)
            echo "Unknown option: $arg" >&2
            exit 1
            ;;
    esac
done

SCRIPT_DIR=""
if [ -n "${BASH_SOURCE[0]:-}" ] && [ -f "${BASH_SOURCE[0]}" ]; then
    SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
fi

WORK_TMP=""
cleanup() {
    if [ -n "$WORK_TMP" ] && [ -d "$WORK_TMP" ]; then
        rm -rf "$WORK_TMP"
    fi
}
trap cleanup EXIT

make_tmp_dir() {
    if [ -z "$WORK_TMP" ]; then
        WORK_TMP="$(mktemp -d)"
        chmod 700 "$WORK_TMP"
    fi
    echo "$WORK_TMP"
}

detect_arch() {
    case "$(uname -m)" in
        x86_64|amd64) echo "x86_64" ;;
        aarch64|arm64) echo "aarch64" ;;
        *) return 1 ;;
    esac
}

systemd_user_available() {
    command -v systemctl >/dev/null 2>&1 || return 1
    systemctl --user show-environment >/dev/null 2>&1
}

systemd_graphical_session_active() {
    systemd_user_available || return 1
    systemctl --user is-active --quiet graphical-session.target 2>/dev/null
}

rustc_supports_edition_2024() {
    command -v rustc >/dev/null 2>&1 || return 1
    local version major minor
    version="$(rustc --version 2>/dev/null | awk '{print $2}' || true)"
    major="${version%%.*}"
    minor="${version#*.}"
    minor="${minor%%.*}"
    minor="${minor%%-*}"
    case "$major" in ''|*[!0-9]*) return 1 ;; esac
    case "$minor" in ''|*[!0-9]*) return 1 ;; esac
    [ "$major" -gt 1 ] || { [ "$major" -eq 1 ] && [ "$minor" -ge 85 ]; }
}

stop_existing_instances() {
    if command -v systemctl >/dev/null 2>&1; then
        systemctl --user stop vpn-switcher-tray.service 2>/dev/null || true
        systemctl --user stop vpn-switcher.service 2>/dev/null || true
    fi
    pkill -u "$(id -u)" -x vpn-switcher 2>/dev/null || true
    sleep 0.2
}

download_release_into() {
    local dest_dir="$1"
    local arch
    arch="$(detect_arch)" || return 1
    local pattern="vpn-switcher-*-${arch}-linux.tar.gz"

    if command -v gh >/dev/null 2>&1 && gh auth status >/dev/null 2>&1; then
        echo "Downloading latest prebuilt release (${arch}) via gh..."
        if gh release download -R "$REPO_SLUG" -p "$pattern" -p "SHA256SUMS.txt" -D "$dest_dir" >/dev/null 2>&1; then
            verify_and_extract_tarball "$dest_dir" "$pattern"
            return $?
        fi
    fi

    if command -v curl >/dev/null 2>&1; then
        local api_json asset_url sums_url
        api_json="$(curl --proto '=https' --tlsv1.2 -fsSL "https://api.github.com/repos/${REPO_SLUG}/releases/latest" 2>/dev/null || true)"
        if [ -n "$api_json" ]; then
            asset_url="$(printf '%s\n' "$api_json" | grep -Eo "https://github\.com/${REPO_SLUG}/releases/download/[^\"]+/vpn-switcher-[^\"]*-${arch}-linux\.tar\.gz" | head -n 1 || true)"
            sums_url="$(printf '%s\n' "$api_json" | grep -Eo "https://github\.com/${REPO_SLUG}/releases/download/[^\"]+/SHA256SUMS\.txt" | head -n 1 || true)"
            if [ -n "$asset_url" ] && [ -n "$sums_url" ]; then
                echo "Downloading latest prebuilt release (${arch}) via curl..."
                curl --proto '=https' --tlsv1.2 -fsSL "$asset_url" -o "${dest_dir}/$(basename "$asset_url")"
                curl --proto '=https' --tlsv1.2 -fsSL "$sums_url" -o "${dest_dir}/SHA256SUMS.txt"
                verify_and_extract_tarball "$dest_dir" "$pattern"
                return $?
            fi
        fi
    fi

    return 1
}

verify_and_extract_tarball() {
    local dest_dir="$1"
    local pattern="$2"
    local tarball
    tarball="$(find "$dest_dir" -maxdepth 1 -type f -name "$pattern" | head -n 1 || true)"
    [ -n "$tarball" ] || return 1

    if [ ! -f "${dest_dir}/SHA256SUMS.txt" ] || [ -L "${dest_dir}/SHA256SUMS.txt" ] || ! command -v sha256sum >/dev/null 2>&1; then
        echo "Warning: SHA256SUMS.txt or sha256sum unavailable; refusing unverified binary." >&2
        return 1
    fi

    local base expected_line match_count
    base="$(basename "$tarball")"
    match_count="$(awk -v f="$base" '$0 ~ /^[0-9a-f]{64}  / && substr($0, 67) == f { c++ } END { print c+0 }' "${dest_dir}/SHA256SUMS.txt")"
    if [ "$match_count" -ne 1 ]; then
        echo "Warning: invalid or missing SHA256 entry for ${base}; refusing unverified binary." >&2
        return 1
    fi
    expected_line="$(awk -v f="$base" '$0 ~ /^[0-9a-f]{64}  / && substr($0, 67) == f { print; exit }' "${dest_dir}/SHA256SUMS.txt")"

    echo "Verifying SHA256 checksum for ${base}..."
    (cd "$dest_dir" && printf '%s\n' "$expected_line" | sha256sum -c -) || return 1

    if tar -tzf "$tarball" | awk '
        /^\// { exit 1 }
        /(^|\/)\.\.(\/|$)/ { exit 1 }
    '; then
        :
    else
        echo "Warning: archive contains unsafe path entries; refusing extraction." >&2
        return 1
    fi

    local extract_dir="${dest_dir}/extract"
    mkdir -p "$extract_dir"
    chmod 700 "$extract_dir"
    (umask 077 && tar --no-same-owner --no-same-permissions -xzf "$tarball" -C "$extract_dir")
    if [ -L "${extract_dir}/vpn-switcher" ] || [ ! -f "${extract_dir}/vpn-switcher" ]; then
        echo "Warning: extracted vpn-switcher binary missing or invalid." >&2
        return 1
    fi
    chmod 755 "${extract_dir}/vpn-switcher" 2>/dev/null || true
    [ -x "${extract_dir}/vpn-switcher" ] || return 1
    if ! "${extract_dir}/vpn-switcher" --version >/dev/null 2>&1; then
        echo "Warning: prebuilt vpn-switcher binary cannot run on this system; falling back to building from source." >&2
        return 1
    fi
}

ensure_cargo() {
    if command -v cargo >/dev/null 2>&1 && rustc_supports_edition_2024; then
        return 0
    fi
    if [ "$ALLOW_RUSTUP" -ne 1 ]; then
        echo "Rust >= 1.85 (edition 2024) is required to build vpn-switcher from source." >&2
        return 1
    fi
    if command -v rustc >/dev/null 2>&1; then
        echo "rustc is older than 1.85 (edition 2024 required); installing/updating Rust via rustup..."
    else
        echo "cargo not found; installing minimal Rust toolchain via rustup..."
    fi
    if command -v curl >/dev/null 2>&1; then
        curl --proto '=https' --tlsv1.2 -fsSL https://sh.rustup.rs | sh -s -- -y --profile minimal --no-modify-path
    elif command -v wget >/dev/null 2>&1; then
        wget --https-only --secure-protocol=TLSv1_2 -qO- https://sh.rustup.rs | sh -s -- -y --profile minimal --no-modify-path
    else
        echo "Cannot install rustup: neither curl nor wget found." >&2
        return 1
    fi
    export PATH="${HOME}/.cargo/bin:${PATH}"
    if command -v cargo >/dev/null 2>&1 && rustc_supports_edition_2024; then
        return 0
    fi
    echo "Rust >= 1.85 (edition 2024) is required to build vpn-switcher from source." >&2
    return 1
}

clone_source_into() {
    local dest_dir="$1"
    if command -v gh >/dev/null 2>&1 && gh auth status >/dev/null 2>&1; then
        echo "Cloning ${REPO_SLUG} via gh..."
        gh repo clone "$REPO_SLUG" "$dest_dir" -- --depth 1
        return 0
    fi
    if command -v git >/dev/null 2>&1; then
        echo "Cloning ${REPO_SLUG} via git..."
        git clone --depth 1 "https://github.com/${REPO_SLUG}.git" "$dest_dir"
        return 0
    fi
    echo "Neither gh nor git is available to fetch ${REPO_SLUG}." >&2
    return 1
}

SOURCE_ROOT=""
BUILT_BIN=""
ICON_SRC=""
SYSTEMD_SRC=""

if [ -n "$SCRIPT_DIR" ] && [ -x "${SCRIPT_DIR}/vpn-switcher" ] && [ ! -f "${SCRIPT_DIR}/Cargo.toml" ] && [ "$FORCE_SOURCE" -eq 0 ]; then
    # Context 1: Prebuilt release tarball
    if ! "${SCRIPT_DIR}/vpn-switcher" --version >/dev/null 2>&1; then
        echo "Error: prebuilt ${SCRIPT_DIR}/vpn-switcher cannot run on this system. Re-run with --from-source." >&2
        exit 1
    fi
    BUILT_BIN="${SCRIPT_DIR}/vpn-switcher"
    ICON_SRC="${SCRIPT_DIR}/icons/vpn-switcher.svg"
    SYSTEMD_SRC="${SCRIPT_DIR}/packaging/systemd/vpn-switcher.service"
elif [ -n "$SCRIPT_DIR" ] && [ -f "${SCRIPT_DIR}/Cargo.toml" ]; then
    # Context 2: Cloned git repository
    SOURCE_ROOT="$SCRIPT_DIR"
    if [ "$FORCE_SOURCE" -eq 0 ] && ! command -v cargo >/dev/null 2>&1; then
        TMP_DIR="$(make_tmp_dir)"
        if download_release_into "$TMP_DIR"; then
            BUILT_BIN="${TMP_DIR}/extract/vpn-switcher"
            ICON_SRC="${TMP_DIR}/extract/icons/vpn-switcher.svg"
            SYSTEMD_SRC="${TMP_DIR}/extract/packaging/systemd/vpn-switcher.service"
        fi
    fi
else
    # Context 3: Piped standalone installer
    TMP_DIR="$(make_tmp_dir)"
    if [ "$FORCE_SOURCE" -eq 0 ] && download_release_into "$TMP_DIR"; then
        BUILT_BIN="${TMP_DIR}/extract/vpn-switcher"
        ICON_SRC="${TMP_DIR}/extract/icons/vpn-switcher.svg"
        SYSTEMD_SRC="${TMP_DIR}/extract/packaging/systemd/vpn-switcher.service"
    else
        SRC_DIR="${TMP_DIR}/src"
        clone_source_into "$SRC_DIR"
        SOURCE_ROOT="$SRC_DIR"
    fi
fi

if [ -z "$BUILT_BIN" ]; then
    if ! ensure_cargo; then
        echo "cargo not found and prebuilt release unavailable. Install Rust from https://rustup.rs and re-run." >&2
        exit 1
    fi
    echo "Building vpn-switcher (release)..."
    cargo build --release --locked --manifest-path "${SOURCE_ROOT}/Cargo.toml"
    BUILT_BIN="${SOURCE_ROOT}/target/release/vpn-switcher"
    ICON_SRC="${SOURCE_ROOT}/icons/vpn-switcher.svg"
    SYSTEMD_SRC="${SOURCE_ROOT}/packaging/systemd/vpn-switcher.service"
fi

stop_existing_instances

mkdir -p "$BIN_DIR" "$APP_DIR" "$ICON_DIR"
install -m 755 "$BUILT_BIN" "$BIN_TARGET"
if [ -n "$ICON_SRC" ] && [ -f "$ICON_SRC" ] && [ ! -L "$ICON_SRC" ]; then
    install -m 644 "$ICON_SRC" "${ICON_DIR}/vpn-switcher.svg"
fi

desktop_tmp="$(mktemp "${APP_DIR}/.vpn-switcher.desktop.XXXXXX")"
cat > "$desktop_tmp" <<EOF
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
chmod 644 "$desktop_tmp"
mv -f "$desktop_tmp" "${APP_DIR}/${DESKTOP_NAME}"

if [ "$ENABLE_SHORTCUT" -eq 1 ]; then
    "$BIN_TARGET" shortcut enable "$SHORTCUT_KEY"
fi

STARTED_METHOD="not started (--no-start)"
if [ "$USE_SYSTEMD" -eq 1 ] && { systemd_graphical_session_active || { [ "$EXPLICIT_SYSTEMD" -eq 1 ] && systemd_user_available; }; }; then
    mkdir -p "$SYSTEMD_USER_DIR"
    if [ -n "$SYSTEMD_SRC" ] && [ -f "$SYSTEMD_SRC" ] && [ ! -L "$SYSTEMD_SRC" ]; then
        install -m 644 "$SYSTEMD_SRC" "${SYSTEMD_USER_DIR}/vpn-switcher.service"
    else
        unit_tmp="$(mktemp "${SYSTEMD_USER_DIR}/.vpn-switcher.service.XXXXXX")"
        cat > "$unit_tmp" <<'EOF'
[Unit]
Description=VPN Switcher System Tray (Cloudflare WARP / ProtonVPN)
After=graphical-session.target
PartOf=graphical-session.target
StartLimitIntervalSec=60
StartLimitBurst=5

[Service]
Type=simple
ExecStart=%h/.local/bin/vpn-switcher tray
Restart=on-failure
RestartSec=3
UMask=0077
LimitCORE=0
TasksMax=64

[Install]
WantedBy=graphical-session.target
EOF
        chmod 644 "$unit_tmp"
        mv -f "$unit_tmp" "${SYSTEMD_USER_DIR}/vpn-switcher.service"
    fi

    # Remove duplicate XDG autostart when systemd manages the tray
    rm -f "${AUTOSTART_DIR}/${DESKTOP_NAME}"

    systemctl --user daemon-reload
    if [ "$INSTALL_AUTOSTART" -eq 1 ] && [ "$START_NOW" -eq 1 ]; then
        systemctl --user enable --now vpn-switcher.service
        STARTED_METHOD="systemd user service (enabled & running)"
    elif [ "$INSTALL_AUTOSTART" -eq 1 ]; then
        systemctl --user enable vpn-switcher.service
        STARTED_METHOD="systemd user service (enabled)"
    elif [ "$START_NOW" -eq 1 ]; then
        systemctl --user start vpn-switcher.service
        STARTED_METHOD="systemd user service (running)"
    fi
else
    if [ "$USE_SYSTEMD" -eq 1 ] && systemd_user_available; then
        echo "Note: graphical-session.target is not active in this desktop session; using XDG autostart instead of systemd --user."
        if [ -f "${SYSTEMD_USER_DIR}/vpn-switcher.service" ]; then
            systemctl --user disable vpn-switcher.service 2>/dev/null || true
            rm -f "${SYSTEMD_USER_DIR}/vpn-switcher.service"
            systemctl --user daemon-reload 2>/dev/null || true
        fi
    fi
    if [ "$INSTALL_AUTOSTART" -eq 1 ]; then
        mkdir -p "$AUTOSTART_DIR"
        cp "${APP_DIR}/${DESKTOP_NAME}" "${AUTOSTART_DIR}/${DESKTOP_NAME}"
        echo "Installed autostart entry: ${AUTOSTART_DIR}/${DESKTOP_NAME}"
    fi
    if [ "$START_NOW" -eq 1 ]; then
        if command -v setsid >/dev/null 2>&1; then
            setsid -f "$BIN_TARGET" tray </dev/null >/dev/null 2>&1
        else
            nohup "$BIN_TARGET" tray </dev/null >/dev/null 2>&1 &
        fi
        STARTED_METHOD="background tray process"
    fi
fi

echo "Installed binary:        ${BIN_TARGET}"
echo "Installed desktop entry: ${APP_DIR}/${DESKTOP_NAME}"
echo "Tray status:             ${STARTED_METHOD}"

desktop_lc="$(printf '%s' "${XDG_CURRENT_DESKTOP:-}" | tr '[:upper:]' '[:lower:]')"
if [[ "$desktop_lc" == *gnome* ]] && "$BIN_TARGET" detect 2>/dev/null | grep -qi "Tray watcher:.*not detected"; then
    cat <<'EOF'
Note: No StatusNotifierItem tray watcher detected in this GNOME session.
To see the tray icon, install and enable "AppIndicator and KStatusNotifierItem Support":
  Fedora:        sudo dnf install gnome-shell-extension-appindicator
  Debian/Ubuntu: sudo apt install gnome-shell-extension-appindicator
Then log out and back in (or enable appindicatorsupport@rgcjonas.gmail.com).
EOF
fi

case ":${PATH}:" in
    *":${BIN_DIR}:"*) ;;
    *)
        echo "Note: ${BIN_DIR} is not currently in your PATH. Log out and back in, or add it to your shell profile."
        ;;
esac
