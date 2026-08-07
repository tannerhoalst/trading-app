#!/usr/bin/env bash

set -Eeuo pipefail

SCRIPT_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
PROJECT_ROOT="$(cd -- "$SCRIPT_DIR/.." && pwd)"
FRONTEND_DIR="$PROJECT_ROOT/frontend"

fail() {
  printf '[launcher] %s\n' "$1" >&2
  exit 1
}

require_command() {
  command -v "$1" >/dev/null 2>&1 || fail "Required command not found: $1"
}

toml_value() {
  local section="$1"
  local key="$2"
  local fallback="$3"
  local value

  value="$({
    awk -v wanted_section="[$section]" -v wanted_key="$key" '
      /^[[:space:]]*\[/ {
        current = $0
        sub(/[[:space:]]*#.*/, "", current)
        gsub(/[[:space:]]/, "", current)
        next
      }
      current == wanted_section {
        line = $0
        sub(/[[:space:]]*#.*/, "", line)
        if (line ~ "^[[:space:]]*" wanted_key "[[:space:]]*=") {
          sub("^[[:space:]]*" wanted_key "[[:space:]]*=[[:space:]]*", "", line)
          sub(/[[:space:]]*$/, "", line)
          print line
          exit
        }
      }
    ' "$CONFIG_PATH"
  } || true)"

  if [[ -z "$value" ]]; then
    value="$fallback"
  fi
  value="${value#\"}"
  value="${value%\"}"
  printf '%s' "$value"
}

port_is_listening() {
  local port="$1"
  if command -v lsof >/dev/null 2>&1; then
    lsof -nP -iTCP:"$port" -sTCP:LISTEN >/dev/null 2>&1
    return
  fi
  return 1
}

assert_port_available() {
  local service="$1"
  local port="$2"
  if port_is_listening "$port"; then
    fail "$service port $port is already in use. Stop the existing process and try again."
  fi
}

require_command awk
require_command bash
require_command cargo
require_command npm
require_command setsid

CONFIG_PATH="${CONFIG_PATH:-$PROJECT_ROOT/backend/config.toml}"
if [[ "$CONFIG_PATH" != /* ]]; then
  CONFIG_PATH="$PWD/$CONFIG_PATH"
fi
[[ -f "$CONFIG_PATH" ]] || fail "Backend configuration not found: $CONFIG_PATH"
[[ -d "$FRONTEND_DIR/node_modules" ]] || fail "Frontend dependencies are missing. Run: cd frontend && npm ci"

export CONFIG_PATH
export TRADING_DATA_DIR="${TRADING_DATA_DIR:-$PROJECT_ROOT/trade_data}"

BACKEND_PROFILE="${BACKEND_PROFILE:-release}"
FRONTEND_HOST="${FRONTEND_HOST:-127.0.0.1}"
FRONTEND_PORT="${FRONTEND_PORT:-5173}"

SERVER_HOST="$(toml_value server host 127.0.0.1)"
API_PORT="$(toml_value server port 3000)"
WS_PORT="$(toml_value server ws_port 3001)"
METRICS_ENABLED="$(toml_value monitoring metrics_enabled true)"
METRICS_PORT="$(toml_value monitoring metrics_port 9090)"

case "$BACKEND_PROFILE" in
  release)
    BACKEND_BUILD_ARGS=(--release)
    BACKEND_BINARY="$PROJECT_ROOT/target/release/backend"
    ;;
  debug)
    BACKEND_BUILD_ARGS=()
    BACKEND_BINARY="$PROJECT_ROOT/target/debug/backend"
    ;;
  *)
    fail "BACKEND_PROFILE must be either 'release' or 'debug'."
    ;;
esac

assert_port_available "Backend API" "$API_PORT"
assert_port_available "Backend WebSocket" "$WS_PORT"
if [[ "$METRICS_ENABLED" == "true" ]]; then
  assert_port_available "Metrics" "$METRICS_PORT"
fi
assert_port_available "Frontend" "$FRONTEND_PORT"

DISPLAY_HOST="$SERVER_HOST"
if [[ "$DISPLAY_HOST" == "0.0.0.0" || "$DISPLAY_HOST" == "::" ]]; then
  DISPLAY_HOST="127.0.0.1"
fi

child_pids=()
child_pgids=()
pgid_files=()
shutting_down=false
LAST_PID=""
LAST_PGID=""
RUNTIME_DIR="$(mktemp -d "${TMPDIR:-/tmp}/market-observatory.XXXXXX")"

launch_service() {
  local label="$1"
  shift
  local pgid_file="$RUNTIME_DIR/$label.pgid"

  setsid --wait bash -c '
    pgid_file="$1"
    shift
    printf "%s\n" "$$" > "$pgid_file"
    exec "$@"
  ' launcher "$pgid_file" "$@" > >(sed -u "s/^/[$label] /") 2>&1 &
  LAST_PID=$!
  child_pids+=("$LAST_PID")
  pgid_files+=("$pgid_file")

  for _ in {1..100}; do
    [[ -s "$pgid_file" ]] && break
    kill -0 "$LAST_PID" >/dev/null 2>&1 || fail "$label failed before initialization."
    sleep 0.01
  done
  [[ -s "$pgid_file" ]] || fail "Timed out while starting $label."
  LAST_PGID="$(<"$pgid_file")"
  child_pgids+=("$LAST_PGID")
}

stop_services() {
  if [[ "$shutting_down" == "true" ]]; then
    return
  fi
  shutting_down=true

  if [[ ${#child_pids[@]} -gt 0 ]]; then
    printf '\n[launcher] Stopping services...\n'
  fi
  for pgid in "${child_pgids[@]}"; do
    if kill -0 "$pgid" >/dev/null 2>&1; then
      # Mirror the user's Ctrl+C so the backend takes its checkpoint-and-flush shutdown path.
      kill -INT "$pgid" >/dev/null 2>&1 || true
    fi
    if kill -0 -- "-$pgid" >/dev/null 2>&1; then
      kill -INT -- "-$pgid" >/dev/null 2>&1 || true
    fi
  done

  for _ in {1..50}; do
    local running=false
    for pid in "${child_pids[@]}"; do
      if kill -0 "$pid" >/dev/null 2>&1; then
        running=true
        break
      fi
    done
    [[ "$running" == "false" ]] && break
    sleep 0.1
  done

  for pid in "${child_pids[@]}"; do
    if kill -0 "$pid" >/dev/null 2>&1; then
      local index
      for index in "${!child_pids[@]}"; do
        if [[ "${child_pids[$index]}" == "$pid" ]]; then
          kill -KILL -- "-${child_pgids[$index]}" >/dev/null 2>&1 || true
          break
        fi
      done
    fi
    wait "$pid" >/dev/null 2>&1 || true
  done
  if [[ ${#pgid_files[@]} -gt 0 ]]; then
    rm -f -- "${pgid_files[@]}"
  fi
  rmdir -- "$RUNTIME_DIR" >/dev/null 2>&1 || true
  if [[ ${#child_pids[@]} -gt 0 ]]; then
    printf '[launcher] Services stopped.\n'
  fi
}

trap stop_services EXIT
trap 'exit 130' INT
trap 'exit 143' TERM

printf '\nBitcoin Market Observatory\n'
printf '%-12s %s\n' 'Dashboard' "http://$DISPLAY_HOST:$FRONTEND_PORT/"
printf '%-12s %s\n' 'API' "http://$DISPLAY_HOST:$API_PORT/api/status"
printf '%-12s %s\n' 'WebSocket' "ws://$DISPLAY_HOST:$WS_PORT/ws"
if [[ "$METRICS_ENABLED" == "true" ]]; then
  printf '%-12s %s\n' 'Metrics' "http://$DISPLAY_HOST:$METRICS_PORT/metrics"
fi
printf '%-12s %s\n' 'Data' "$TRADING_DATA_DIR"
printf '%-12s %s\n\n' 'Shutdown' 'Press Ctrl+C'

launch_service backend bash -c '
  project_root="$1"
  backend_binary="$2"
  shift 2
  cd "$project_root"
  cargo build --locked -p backend "$@"
  exec "$backend_binary"
' launcher "$PROJECT_ROOT" "$BACKEND_BINARY" "${BACKEND_BUILD_ARGS[@]}"
backend_pid="$LAST_PID"

launch_service frontend bash -c 'cd "$1"; shift; exec "$@"' launcher "$FRONTEND_DIR" \
  npm run dev -- --host "$FRONTEND_HOST" --port "$FRONTEND_PORT" --strictPort
frontend_pid="$LAST_PID"

set +e
wait -n "$backend_pid" "$frontend_pid"
exit_status=$?
set -e

printf '\n[launcher] A service exited; shutting down the remaining process.\n' >&2
if [[ $exit_status -eq 0 ]]; then
  exit_status=1
fi
exit "$exit_status"
