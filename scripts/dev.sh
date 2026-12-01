#!/usr/bin/env bash

set -Eeuo pipefail
# Keep background jobs in our group until setsid creates their service group.
# This guarantees that $! is also the service's process-group ID.
set +m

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

DISPLAY_HOST="$SERVER_HOST"
if [[ "$DISPLAY_HOST" == "0.0.0.0" || "$DISPLAY_HOST" == "::" ]]; then
  DISPLAY_HOST="127.0.0.1"
fi

if port_is_listening "$API_PORT"; then
  fail "Backend API port $API_PORT is already in use. If the observatory service is serving the dashboard, open http://$DISPLAY_HOST:$API_PORT/. Otherwise, check the listener with: lsof -nP -iTCP:$API_PORT -sTCP:LISTEN"
fi
assert_port_available "Backend WebSocket" "$WS_PORT"
if [[ "$METRICS_ENABLED" == "true" ]]; then
  assert_port_available "Metrics" "$METRICS_PORT"
fi
assert_port_available "Frontend" "$FRONTEND_PORT"

child_pids=()
shutting_down=false
LAST_PID=""

launch_service() {
  local label="$1"
  shift
  setsid bash -c '
    label="$1"
    shift
    # Keep the log reader in the service group, alive until its writer closes.
    exec "$@" > >(trap "" INT TERM HUP; exec sed -u "s/^/[$label] /") 2>&1
  ' launcher "$label" "$@" &
  LAST_PID=$!
  child_pids+=("$LAST_PID")
}

stop_services() {
  if [[ "$shutting_down" == "true" ]]; then
    return
  fi
  shutting_down=true
  # A second Ctrl+C or terminal hangup must not interrupt cleanup. A closed
  # output pipe must not prevent us from releasing the service ports either.
  trap '' INT TERM HUP PIPE

  if [[ ${#child_pids[@]} -gt 0 ]]; then
    printf '\n[launcher] Stopping services...\n' || true
  fi
  for pid in "${child_pids[@]}"; do
    # Background shells can inherit SIGINT ignored. SIGTERM also invokes the
    # backend's checkpoint-and-flush path and reliably reaches npm/build tools.
    # The PID fallback covers shutdown before setsid has created the group.
    kill -TERM -- "-$pid" 2>/dev/null || kill -TERM "$pid" 2>/dev/null || true
  done

  for _ in {1..100}; do
    local running=false
    for pid in "${child_pids[@]}"; do
      # Descendants can keep listening after their parent (npm/setsid) exits.
      if kill -0 -- "-$pid" 2>/dev/null || kill -0 "$pid" 2>/dev/null; then
        running=true
        break
      fi
    done
    [[ "$running" == "false" ]] && break
    sleep 0.1
  done

  for pid in "${child_pids[@]}"; do
    if kill -0 -- "-$pid" 2>/dev/null || kill -0 "$pid" 2>/dev/null; then
      printf '[launcher] Forcing remaining processes in service group %s to stop.\n' "$pid" || true
      kill -KILL -- "-$pid" 2>/dev/null || kill -KILL "$pid" 2>/dev/null || true
    fi
    wait "$pid" >/dev/null 2>&1 || true
  done
  if [[ ${#child_pids[@]} -gt 0 ]]; then
    printf '[launcher] Services stopped.\n' || true
  fi
}

trap stop_services EXIT
trap 'exit 130' INT
trap 'exit 143' TERM
trap 'exit 129' HUP

printf '\nBitcoin Market Observatory\n'
printf '%-12s %s\n' 'Dashboard' "http://$DISPLAY_HOST:$FRONTEND_PORT/"
printf '%-12s %s\n' 'API' "http://$DISPLAY_HOST:$API_PORT/api/status"
printf '%-12s %s\n' 'WebSocket' "ws://$DISPLAY_HOST:$WS_PORT/ws"
if [[ "$METRICS_ENABLED" == "true" ]]; then
  printf '%-12s %s\n' 'Metrics' "http://$DISPLAY_HOST:$METRICS_PORT/metrics"
fi
printf '%-12s %s\n' 'Data' "$TRADING_DATA_DIR"
printf '%-12s %s\n\n' 'Shutdown' 'Press Ctrl+C'

launch_service backend bash -e -c '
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
