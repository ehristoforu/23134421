#!/usr/bin/env bash
set -euo pipefail

REPO="ehristoforu/23134421"
RAW_BASE="https://raw.githubusercontent.com/${REPO}/main"

if [[ "${EUID:-$(id -u)}" -ne 0 ]]; then
    echo "ramster installer must run as root."
    echo "Use: curl -fsSL ${RAW_BASE}/install.sh | sudo bash"
    exit 1
fi

if command -v systemctl >/dev/null 2>&1; then
    systemctl disable --now ramster.service >/dev/null 2>&1 || true
fi
rm -f /etc/systemd/system/ramster.service
if command -v systemctl >/dev/null 2>&1; then
    systemctl daemon-reload >/dev/null 2>&1 || true
fi

case "$(uname -m)" in
    x86_64 | amd64)
        ARCH="x86_64"
        ;;
    *)
        echo "Unsupported architecture: $(uname -m)"
        echo "Prebuilt ramster artifacts currently exist for x86_64 only."
        exit 1
        ;;
esac

if ! command -v curl >/dev/null 2>&1; then
    echo "curl is required."
    exit 1
fi

API_HEADERS=(-H "Accept: application/vnd.github+json" -H "User-Agent: ramster-installer")

if [[ -n "${RAMSTER_VERSION:-}" ]]; then
    RELEASE_URL="https://api.github.com/repos/${REPO}/releases/tags/${RAMSTER_VERSION}"
else
    RELEASE_URL="https://api.github.com/repos/${REPO}/releases?per_page=1"
fi

RELEASE_JSON="$(curl -fsSL "${API_HEADERS[@]}" "$RELEASE_URL")"
if [[ -z "${RAMSTER_VERSION:-}" ]]; then
    VERSION="$(printf '%s' "$RELEASE_JSON" | grep -m1 '"tag_name"' | sed -E 's/.*"tag_name": *"([^"]+)".*/\1/')"
else
    VERSION="$RAMSTER_VERSION"
fi

if [[ -z "${VERSION:-}" ]]; then
    echo "Cannot determine ramster release version."
    exit 1
fi

asset_url() {
    printf '%s' "$RELEASE_JSON" |
        grep -o '"browser_download_url": *"[^"]*"' |
        sed -E 's/.*"(https:[^"]+)".*/\1/' |
        grep -E "$1" |
        head -n1
}

TMP_DIR="$(mktemp -d)"
trap 'rm -rf "$TMP_DIR"' EXIT

installed=false
if command -v apt-get >/dev/null 2>&1 && command -v dpkg >/dev/null 2>&1; then
    DEB_URL="$(asset_url '\.deb$')"
    if [[ -n "$DEB_URL" ]]; then
        echo "Installing ramster ${VERSION} from .deb"
        curl -fsSL "$DEB_URL" -o "$TMP_DIR/ramster.deb"
        apt-get install -y "$TMP_DIR/ramster.deb"
        installed=true
    fi
fi

if [[ "$installed" != true ]]; then
    BIN_URL="$(asset_url "/ramster-linux-${ARCH}$")"
    if [[ -z "$BIN_URL" ]]; then
        echo "No Linux binary found in release ${VERSION}."
        exit 1
    fi
    echo "Installing ramster ${VERSION} binary to /usr/local/bin/ramster"
    curl -fsSL "$BIN_URL" -o "$TMP_DIR/ramster"
    install -Dm755 "$TMP_DIR/ramster" /usr/local/bin/ramster
fi

BIN_PATH="$(command -v ramster || true)"
if [[ -z "$BIN_PATH" ]]; then
    echo "ramster binary was not found after installation."
    exit 1
fi

ICON_DIR="/usr/share/icons/hicolor/256x256/apps"
mkdir -p "$ICON_DIR"
if curl -fsSL "${RAW_BASE}/assets/ramster.png" -o "${ICON_DIR}/ramster.png" 2>/dev/null; then
    chmod 644 "${ICON_DIR}/ramster.png"
    gtk-update-icon-cache -f -t /usr/share/icons/hicolor >/dev/null 2>&1 || true
fi

cat > /usr/share/applications/ramster.desktop <<EOF
[Desktop Entry]
Type=Application
Name=ramster
Comment=RAM manager and early-OOM guard
Exec=${BIN_PATH} tui
Icon=ramster
Terminal=true
Categories=System;Utility;
EOF

cat > /etc/xdg/autostart/ramster-tray.desktop <<EOF
[Desktop Entry]
Type=Application
Name=ramster tray
Comment=RAM guard tray icon
Exec=${BIN_PATH} __daemon
Icon=ramster
Terminal=false
NoDisplay=true
X-GNOME-Autostart-enabled=true
EOF
chmod 644 /usr/share/applications/ramster.desktop /etc/xdg/autostart/ramster-tray.desktop

if [[ ! -f /etc/ramster/config.toml ]]; then
    ramster config init --system || true
fi

ramster status || true

echo
echo "ramster ${VERSION} installed. The tray guard starts automatically in the graphical session."
echo "Open the dashboard with: ramster"
echo "Optional headless system service: sudo ramster service install --system"
