#!/usr/bin/env bash
set -euo pipefail

REPO="${FERRET_REPO:-tombelieber/ferret}"
INSTALL_DIR="${FERRET_INSTALL_DIR:-$HOME/.local/bin}"
VERSION="${FERRET_VERSION:-latest}"
MODE="release"

usage() {
  cat <<'EOF'
Ferret installer for macOS

Usage:
  install.sh [--dir <path>] [--version <tag>] [--from-source] [--uninstall]

Options:
  --dir <path>      Install directory (default: ~/.local/bin)
  --version <tag>   Release tag to install (default: latest)
  --from-source     Build and install locally with cargo instead of downloading a release
  --uninstall       Remove installed ferret binary (keeps ~/Library/Logs/Ferret)
  -h, --help        Show this help
EOF
}

while [[ $# -gt 0 ]]; do
  case "$1" in
    --dir)
      INSTALL_DIR="${2:?--dir requires a path}"
      shift 2
      ;;
    --version)
      VERSION="${2:?--version requires a tag}"
      shift 2
      ;;
    --from-source)
      MODE="source"
      shift
      ;;
    --uninstall)
      MODE="uninstall"
      shift
      ;;
    -h|--help)
      usage
      exit 0
      ;;
    *)
      echo "ferret install: unknown option: $1" >&2
      usage >&2
      exit 2
      ;;
  esac
done

if [[ "$(uname -s)" != "Darwin" ]]; then
  echo "ferret install: macOS (Darwin) is required." >&2
  exit 1
fi

if [[ "$MODE" == "uninstall" ]]; then
  removed=0
  for candidate in "$INSTALL_DIR/ferret" "$HOME/.cargo/bin/ferret" "/usr/local/bin/ferret"; do
    if [[ -f "$candidate" ]]; then
      rm -f "$candidate"
      echo "Removed $candidate"
      removed=1
    fi
  done
  if [[ "$removed" -eq 0 ]]; then
    echo "No ferret binary found in standard install paths."
  fi
  echo "Saved logs (if any) in ~/Library/Logs/Ferret were preserved."
  exit 0
fi

if [[ "$MODE" == "source" ]]; then
  if ! command -v cargo >/dev/null 2>&1; then
    echo "ferret install: cargo is required for --from-source (https://rustup.rs)." >&2
    exit 1
  fi
  if [[ -f "Cargo.toml" ]] && grep -q 'name = "ferret"' Cargo.toml; then
    cargo install --path . --locked --force
  else
    cargo install --git "https://github.com/${REPO}.git" --locked --force
  fi
  echo "Installed $(command -v ferret || echo "$HOME/.cargo/bin/ferret")"
  exit 0
fi

ARCH="$(uname -m)"
case "$ARCH" in
  arm64|aarch64) TARGET="darwin-arm64" ;;
  x86_64)        TARGET="darwin-x86_64" ;;
  *)
    echo "ferret install: unsupported macOS architecture: $ARCH" >&2
    exit 1
    ;;
esac

if [[ "$VERSION" == "latest" ]]; then
  BASE_URL="https://github.com/${REPO}/releases/latest/download"
else
  BASE_URL="https://github.com/${REPO}/releases/download/${VERSION}"
fi

ARCHIVE="ferret-${TARGET}.tar.gz"
TMP_DIR="$(mktemp -d "${TMPDIR:-/tmp}/ferret-install.XXXXXX")"
trap 'rm -rf "$TMP_DIR"' EXIT

echo "Downloading ${ARCHIVE} from ${REPO} (${VERSION})..."
if ! curl -fsSL "${BASE_URL}/${ARCHIVE}" -o "${TMP_DIR}/${ARCHIVE}"; then
  echo "ferret install: no prebuilt release tarball found at ${BASE_URL}/${ARCHIVE}." >&2
  echo "Fallback: run with --from-source (requires Rust 1.88+):" >&2
  echo "  cargo install --git https://github.com/${REPO}.git --locked" >&2
  exit 1
fi

if curl -fsSL "${BASE_URL}/SHA256SUMS" -o "${TMP_DIR}/SHA256SUMS" 2>/dev/null; then
  EXPECTED="$(awk -v file="$ARCHIVE" '$2 == file || $2 == "*" file { print $1; exit }' "${TMP_DIR}/SHA256SUMS")"
  if [[ -n "$EXPECTED" ]]; then
    ACTUAL="$(shasum -a 256 "${TMP_DIR}/${ARCHIVE}" | awk '{ print $1 }')"
    if [[ "$EXPECTED" != "$ACTUAL" ]]; then
      echo "ferret install: SHA-256 mismatch for ${ARCHIVE}!" >&2
      echo "  expected: ${EXPECTED}" >&2
      echo "  actual:   ${ACTUAL}" >&2
      exit 1
    fi
    echo "Verified SHA-256 (${ACTUAL:0:12}...)"
  fi
fi

tar -xzf "${TMP_DIR}/${ARCHIVE}" -C "${TMP_DIR}"
BIN_PATH="$(find "${TMP_DIR}" -maxdepth 2 -type f -name ferret | head -n 1)"
if [[ -z "$BIN_PATH" ]]; then
  echo "ferret install: archive did not contain a ferret binary." >&2
  exit 1
fi

mkdir -p "$INSTALL_DIR"
install -m 0755 "$BIN_PATH" "${INSTALL_DIR}/ferret"

echo "Installed ferret to ${INSTALL_DIR}/ferret"
"${INSTALL_DIR}/ferret" --version || true

case ":$PATH:" in
  *":${INSTALL_DIR}:"*) ;;
  *)
    echo ""
    echo "Add ${INSTALL_DIR} to your PATH:"
    echo "  export PATH=\"${INSTALL_DIR}:\$PATH\""
    ;;
esac

echo ""
echo "Next steps:"
echo "  ferret                      # Open Time-Machine live dashboard"
echo "  ferret monitor install      # Optional read-only 24h background monitor"
echo "  ferret completion zsh       # Optional shell completions"
