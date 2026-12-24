#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"

VERSION="$(awk -F'"' '/^version = / { print $2; exit }' Cargo.toml)"
OUT_DIR="${1:-$ROOT/dist}"
mkdir -p "$OUT_DIR"

build_target() {
  local rust_target="$1"
  local archive_arch="$2"
  local bin_path

  if [[ -n "$rust_target" ]]; then
    cargo build --release --locked --target "$rust_target"
    bin_path="target/${rust_target}/release/ferret"
  else
    cargo build --release --locked
    bin_path="target/release/ferret"
  fi

  local stage
  stage="$(mktemp -d "${TMPDIR:-/tmp}/ferret-pkg.XXXXXX")"
  cp "$bin_path" "$stage/ferret"
  chmod 0755 "$stage/ferret"

  local archive="ferret-darwin-${archive_arch}.tar.gz"
  tar -C "$stage" -czf "${OUT_DIR}/${archive}" ferret
  rm -rf "$stage"
}

INSTALLED_TARGETS="$(rustup target list --installed 2>/dev/null || true)"
BUILT=0

if printf '%s\n' "$INSTALLED_TARGETS" | grep -qx "aarch64-apple-darwin"; then
  build_target "aarch64-apple-darwin" "arm64"
  BUILT=1
fi
if printf '%s\n' "$INSTALLED_TARGETS" | grep -qx "x86_64-apple-darwin"; then
  build_target "x86_64-apple-darwin" "x86_64"
  BUILT=1
fi

if [[ "$BUILT" -eq 0 ]]; then
  ARCH="$(uname -m)"
  case "$ARCH" in
    arm64|aarch64) build_target "" "arm64" ;;
    x86_64)        build_target "" "x86_64" ;;
    *)
      echo "Unsupported macOS arch: $ARCH" >&2
      exit 1
      ;;
  esac
fi

(cd "$OUT_DIR" && shasum -a 256 ferret-darwin-*.tar.gz > SHA256SUMS)

echo "Packaged v${VERSION}:"
ls -lh "${OUT_DIR}"/ferret-darwin-*.tar.gz "${OUT_DIR}/SHA256SUMS"
cat "${OUT_DIR}/SHA256SUMS"
