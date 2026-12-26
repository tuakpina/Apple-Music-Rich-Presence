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
  echo "Launching quick setup..."
  "${TARGET_DIR}/${BIN_NAME}" setup < /dev/tty
else
  echo "Next step: run '${BIN_NAME} setup' to configure and enable autostart."
fi
