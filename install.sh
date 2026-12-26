#!/usr/bin/env sh
set -eu

REPO="tuakpina/Apple-Music-Rich-Presence"
BIN_NAME="apple-music-rpc"
VERSION="${VERSION:-latest}"

detect_target() {
  os="$(uname -s)"
  arch="$(uname -m)"

  case "$os" in
    Darwin)
      case "$arch" in
        arm64|aarch64) echo "aarch64-apple-darwin" ;;
        x86_64) echo "x86_64-apple-darwin" ;;
        *) echo "Unsupported macOS architecture: $arch" >&2; exit 1 ;;
      esac
      ;;
    Linux)
      case "$arch" in
        x86_64|amd64) echo "x86_64-unknown-linux-gnu" ;;
        aarch64|arm64) echo "aarch64-unknown-linux-gnu" ;;
        *) echo "Unsupported Linux architecture: $arch" >&2; exit 1 ;;
      esac
      ;;
    *)
      echo "Unsupported OS: $os (use install.ps1 on Windows)" >&2
      exit 1
      ;;
  esac
}

TARGET="$(detect_target)"
ASSET="${BIN_NAME}-${TARGET}.tar.gz"

if [ "$VERSION" = "latest" ]; then
  DOWNLOAD_URL="https://github.com/${REPO}/releases/latest/download/${ASSET}"
else
  DOWNLOAD_URL="https://github.com/${REPO}/releases/download/${VERSION}/${ASSET}"
fi

INSTALL_DIR="${INSTALL_DIR:-$HOME/.local/bin}"
if [ -w "/usr/local/bin" ]; then
  INSTALL_DIR="${INSTALL_DIR_OVERRIDE:-/usr/local/bin}"
fi

mkdir -p "$INSTALL_DIR"
TMP_DIR="$(mktemp -d)"
trap 'rm -rf "$TMP_DIR"' EXIT

echo "Downloading ${BIN_NAME} (${TARGET})..."
curl -fsSL "$DOWNLOAD_URL" -o "${TMP_DIR}/${ASSET}"

tar -xzf "${TMP_DIR}/${ASSET}" -C "$TMP_DIR"
chmod +x "${TMP_DIR}/${BIN_NAME}"
mv "${TMP_DIR}/${BIN_NAME}" "${INSTALL_DIR}/${BIN_NAME}"

echo "Installed ${BIN_NAME} to ${INSTALL_DIR}/${BIN_NAME}"

case ":$PATH:" in
  *":${INSTALL_DIR}:"*) ;;
  *)
    echo ""
    echo "NOTE: ${INSTALL_DIR} is not in your PATH. Add this line to your shell profile (~/.zshrc or ~/.bashrc):"
    echo "  export PATH=\"${INSTALL_DIR}:\$PATH\""
    ;;
esac

echo ""
if [ "${AMRP_NO_SETUP:-0}" != "1" ] && [ -r /dev/tty ]; then
  echo "Launching quick setup..."
  "${INSTALL_DIR}/${BIN_NAME}" setup < /dev/tty
else
  echo "Next step: run '${BIN_NAME} setup' to configure and enable autostart."
fi
