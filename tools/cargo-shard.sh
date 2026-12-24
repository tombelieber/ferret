#!/bin/sh
set -eu
if [ -z "${CARGO_HOME:-}" ] && command -v cargo >/dev/null 2>&1; then
  cargo_bin="$(command -v cargo)"
  CARGO_HOME="$(cd "$(dirname "$cargo_bin")/.." && pwd)"
  export CARGO_HOME
fi
if [ -z "${RUSTUP_HOME:-}" ] && [ -n "${CARGO_HOME:-}" ] && [ -d "$CARGO_HOME/../.rustup" ]; then
  RUSTUP_HOME="$(cd "$CARGO_HOME/../.rustup" && pwd)"
  export RUSTUP_HOME
fi
exec cargo "$@"
