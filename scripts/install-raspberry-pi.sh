#!/usr/bin/env bash

set -Eeuo pipefail

SCRIPT_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
PROJECT_ROOT="$(cd -- "$SCRIPT_DIR/.." && pwd)"
FRONTEND_DIR="$PROJECT_ROOT/frontend"
CONFIG_PATH="$PROJECT_ROOT/deploy/raspberry-pi/config.toml"
SERVICE_TEMPLATE="$PROJECT_ROOT/deploy/raspberry-pi/bitcoin-market-observatory.service.in"
BACKEND_BINARY="$PROJECT_ROOT/target/release/backend"
DATA_DIR="${1:-$PROJECT_ROOT/trade_data}"

fail() {
  printf '[pi-install] %s\n' "$1" >&2
  exit 1
}

require_command() {
  command -v "$1" >/dev/null 2>&1 || fail "Required command not found: $1"
}

escape_sed_replacement() {
  printf '%s' "$1" | sed 's/[&|]/\\&/g'
}

for command in cargo node npm sed systemctl; do
  require_command "$command"
done

ARCHITECTURE="$(uname -m)"
case "$ARCHITECTURE" in
  aarch64|arm64) ;;
  *) printf '[pi-install] Warning: expected a 64-bit ARM OS, found %s.\n' "$ARCHITECTURE" >&2 ;;
esac

mkdir -p -- "$DATA_DIR"
DATA_DIR="$(cd -- "$DATA_DIR" && pwd -P)"

printf '[pi-install] Building the static dashboard...\n'
npm --prefix "$FRONTEND_DIR" ci
npm --prefix "$FRONTEND_DIR" run build

# Limit parallel compilation on low-memory boards. This affects installation only,
# not the number of asynchronous market feeds used by the running service.
MEMORY_KIB="$(awk '/^MemTotal:/ { print $2 }' /proc/meminfo)"
if [[ "${MEMORY_KIB:-0}" -lt 3000000 ]]; then
  export CARGO_BUILD_JOBS=1
fi

printf '[pi-install] Building the optimized ARM64 backend...\n'
cargo build --manifest-path "$PROJECT_ROOT/Cargo.toml" --package backend --release --locked

USER_CONFIG_ROOT="${XDG_CONFIG_HOME:-${HOME:?HOME is not set}/.config}"
SERVICE_DIR="$USER_CONFIG_ROOT/systemd/user"
SERVICE_PATH="$SERVICE_DIR/bitcoin-market-observatory.service"
mkdir -p -- "$SERVICE_DIR"

PROJECT_ROOT_ESCAPED="$(escape_sed_replacement "$PROJECT_ROOT")"
CONFIG_PATH_ESCAPED="$(escape_sed_replacement "$CONFIG_PATH")"
DATA_DIR_ESCAPED="$(escape_sed_replacement "$DATA_DIR")"
BACKEND_BINARY_ESCAPED="$(escape_sed_replacement "$BACKEND_BINARY")"

sed \
  -e "s|@@PROJECT_ROOT@@|$PROJECT_ROOT_ESCAPED|g" \
  -e "s|@@CONFIG_PATH@@|$CONFIG_PATH_ESCAPED|g" \
  -e "s|@@DATA_DIR@@|$DATA_DIR_ESCAPED|g" \
  -e "s|@@BACKEND_BINARY@@|$BACKEND_BINARY_ESCAPED|g" \
  "$SERVICE_TEMPLATE" > "$SERVICE_PATH"

if command -v systemd-analyze >/dev/null 2>&1; then
  systemd-analyze --user verify "$SERVICE_PATH" || fail "Generated systemd service is invalid."
fi
systemctl --user daemon-reload
systemctl --user enable bitcoin-market-observatory.service
systemctl --user restart bitcoin-market-observatory.service

printf '\n[pi-install] The collector is installed and running.\n'
printf '[pi-install] Data directory: %s\n' "$DATA_DIR"
printf '[pi-install] Dashboard: http://%s.local:3000/\n' "$(hostname -s)"
printf '[pi-install] Logs: journalctl --user -u bitcoin-market-observatory -f\n'
printf '[pi-install] To start automatically before login, run once:\n'
printf '  sudo loginctl enable-linger %q\n' "${USER:?USER is not set}"
