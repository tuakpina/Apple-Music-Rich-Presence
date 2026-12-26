#!/usr/bin/env sh
set -eu

REPO_URL="https://github.com/tuakpina/Apple-Music-Rich-Presence.git"
BIN_NAME="apple-music-rpc"

# Ensure cargo is on PATH if rustup is already installed
if [ -d "$HOME/.cargo/bin" ]; then
  export PATH="$HOME/.cargo/bin:$PATH"
fi

# Install Rust toolchain automatically if missing
if ! command -v cargo >/dev/null 2>&1; then
  echo "Rust (cargo) not found. Installing via rustup..."
  curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y
  export PATH="$HOME/.cargo/bin:$PATH"
fi

TMP_DIR=""
cleanup() {
  if [ -n "$TMP_DIR" ] && [ -d "$TMP_DIR" ]; then
    rm -rf "$TMP_DIR"
  fi
}
trap cleanup EXIT

# Use current directory if run inside a cloned repo; otherwise clone from GitHub
if [ -f "./Cargo.toml" ] && grep -q 'name = "apple-music-rpc"' ./Cargo.toml; then
  SRC_DIR="$(pwd)"
  echo "Building ${BIN_NAME} from local repository (${SRC_DIR})..."
else
  if ! command -v git >/dev/null 2>&1; then
    echo "Error: git is required to clone ${REPO_URL}" >&2
    exit 1
  fi
  TMP_DIR="$(mktemp -d)"
  SRC_DIR="${TMP_DIR}/repo"
  echo "Cloning ${REPO_URL}..."
  git clone --depth 1 "$REPO_URL" "$SRC_DIR"
fi

(cd "$SRC_DIR" && cargo build --release)

# Pick the best writable install directory already on PATH
if [ -n "${INSTALL_DIR:-}" ]; then
  TARGET_DIR="$INSTALL_DIR"
elif [ -w "/opt/homebrew/bin" ]; then
  TARGET_DIR="/opt/homebrew/bin"
elif [ -w "/usr/local/bin" ]; then
  TARGET_DIR="/usr/local/bin"
else
  TARGET_DIR="$HOME/.local/bin"
fi

mkdir -p "$TARGET_DIR"
# Atomic install to a new inode (prevents macOS Apple Silicon code-sign SIGKILL on upgrades
# and allows safe replacement even while the background service is running).
STAGE_BIN="${TARGET_DIR}/.${BIN_NAME}.tmp.$$"
cp "${SRC_DIR}/target/release/${BIN_NAME}" "$STAGE_BIN"
chmod +x "$STAGE_BIN"
mv -f "$STAGE_BIN" "${TARGET_DIR}/${BIN_NAME}"

echo ""
echo "Installed ${BIN_NAME} to ${TARGET_DIR}/${BIN_NAME}"

# Create clickable desktop app launcher so users can open the Control Center without Terminal
OS_NAME="$(uname -s)"
if [ "$OS_NAME" = "Darwin" ]; then
  APP_DIR="$HOME/Applications/Apple Music RPC.app"
  mkdir -p "${APP_DIR}/Contents/MacOS" "${APP_DIR}/Contents/Resources"
  cat > "${APP_DIR}/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key>
  <string>Apple Music RPC</string>
  <key>CFBundleDisplayName</key>
  <string>Apple Music RPC</string>
  <key>CFBundleIdentifier</key>
  <string>com.tuakpina.apple-music-rpc.ui</string>
  <key>CFBundleVersion</key>
  <string>0.1.0</string>
  <key>CFBundlePackageType</key>
  <string>APPL</string>
  <key>CFBundleExecutable</key>
  <string>launch</string>
  <key>CFBundleIconFile</key>
  <string>AppIcon</string>
  <key>LSUIElement</key>
  <true/>
</dict>
</plist>
PLIST
  cat > "${APP_DIR}/Contents/MacOS/launch" <<LAUNCH
#!/usr/bin/env sh
exec "${TARGET_DIR}/${BIN_NAME}" ui
LAUNCH
  chmod +x "${APP_DIR}/Contents/MacOS/launch"
  if [ -f "${SRC_DIR}/assets/badges/apple-music.png" ] && command -v sips >/dev/null 2>&1 && command -v iconutil >/dev/null 2>&1; then
    ICONSET="$(mktemp -d)/AppIcon.iconset"
    mkdir -p "$ICONSET"
    sips -z 16 16   "${SRC_DIR}/assets/badges/apple-music.png" --out "${ICONSET}/icon_16x16.png" >/dev/null 2>&1 || true
    sips -z 32 32   "${SRC_DIR}/assets/badges/apple-music.png" --out "${ICONSET}/icon_32x32.png" >/dev/null 2>&1 || true
    sips -z 128 128 "${SRC_DIR}/assets/badges/apple-music.png" --out "${ICONSET}/icon_128x128.png" >/dev/null 2>&1 || true
    sips -z 256 256 "${SRC_DIR}/assets/badges/apple-music.png" --out "${ICONSET}/icon_256x256.png" >/dev/null 2>&1 || true
    iconutil -c icns "$ICONSET" -o "${APP_DIR}/Contents/Resources/AppIcon.icns" >/dev/null 2>&1 || true
    rm -rf "$(dirname "$ICONSET")"
  fi
  echo "Created macOS app launcher: ${APP_DIR}"
elif [ "$OS_NAME" = "Linux" ]; then
  DESKTOP_DIR="${XDG_DATA_HOME:-$HOME/.local/share}/applications"
  ICON_DIR="${XDG_DATA_HOME:-$HOME/.local/share}/icons/hicolor/256x256/apps"
  mkdir -p "$DESKTOP_DIR" "$ICON_DIR"
  if [ -f "${SRC_DIR}/assets/badges/apple-music.png" ]; then
    cp "${SRC_DIR}/assets/badges/apple-music.png" "${ICON_DIR}/apple-music-rpc.png"
  fi
  cat > "${DESKTOP_DIR}/apple-music-rpc.desktop" <<DESKTOP
[Desktop Entry]
Name=Apple Music RPC
Comment=Apple Music Discord Rich Presence Control Center
Exec=${TARGET_DIR}/${BIN_NAME} ui
Icon=apple-music-rpc
Terminal=false
Type=Application
Categories=AudioVideo;Audio;Utility;
DESKTOP
  echo "Created Linux desktop entry: ${DESKTOP_DIR}/apple-music-rpc.desktop"
fi

case ":$PATH:" in
  *":${TARGET_DIR}:"*) ;;
  *)
    echo ""
    echo "NOTE: ${TARGET_DIR} is not in your PATH. Add this line to ~/.zshrc or ~/.bashrc:"
    echo "  export PATH=\"${TARGET_DIR}:\$PATH\""
    ;;
esac

echo ""
# If background service is already installed, reinstall/restart it so the new binary takes effect immediately.
if "${TARGET_DIR}/${BIN_NAME}" service status 2>/dev/null | grep -q "(installed)"; then
  echo "Restarting existing background service with updated binary..."
  "${TARGET_DIR}/${BIN_NAME}" service install
elif [ "${AMRP_NO_SETUP:-0}" != "1" ] && [ -r /dev/tty ]; then
  echo "Opening Control Center UI (close it anytime; background service stays running)..."
  "${TARGET_DIR}/${BIN_NAME}" ui
else
  echo "Next step: run '${BIN_NAME} ui' (or open 'Apple Music RPC') to configure and install the background service."
fi
