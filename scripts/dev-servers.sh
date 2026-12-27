#!/usr/bin/env bash
# Local Ghal Bol messenger servers for DEVELOPMENT builds. Dev = local, release = production:
# apps/ghalbol/env/development.env points at these servers, production.env at *.ghalbol.com.
#
#   scripts/dev-servers.sh up       build, then start ghalbol_coord on :18865 and
#                                   ghalbol_delivery on :18870
#   scripts/dev-servers.sh down     stop what `up` started (recorded, verified PIDs only)
#   scripts/dev-servers.sh status
#
# Knobs (environment):
#   GHALBOL_DEV_LAN=1      listen on 0.0.0.0 so Wi-Fi phones / other PCs can connect
#                          (default 127.0.0.1: this machine, plus devices via `adb reverse`)
#   GHALBOL_DEV_HOST=<ip>  address clients use (loopback or RFC 1918 IPv4, default 127.0.0.1).
#                          The coord hands it out as GHALBOL_COORD_PUBLIC_URL (bridge
#                          connect_url), so build the app with the same GHALBOL_DEV_HOST.
#
# Everything lives under <repo>/.dev/ (git-ignored): coord DB, delivery mailbox, logs, PIDs.
# The servers run with a clean environment (no TLS, no inherited GHALBOL_* values)
# and HOME inside .dev/, so even a default data path stays local.
#
# This machine may hold a retired production mailbox (units ghalbol-delivery and
# ghalbol-delivery-tunnel, port 8770). This script never uses the production ports (8765 / 8770 / 8443 /
# 55003), production data (~/.local/share/com.ghalbol.{coord,delivery}, com.ghal_bol.*),
# those systemd units or nginx.
# 18765-18767 are the Wadhu SMS gateway's. Only processes this script started are signalled.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
# shellcheck source=dev-guards.sh
source "$ROOT/scripts/dev-guards.sh"

CMD="${1:-status}"
DEV_DIR="$ROOT/.dev"
RUN_DIR="$DEV_DIR/run"
LOG_DIR="$DEV_DIR/logs"
SERVER_HOME="$DEV_DIR/home"
COORD_DB="$DEV_DIR/coord/coord.db"
DELIVERY_DATA="$DEV_DIR/delivery"
COORD_PORT=18865
DELIVERY_PORT=18870
DEV_HOST="${GHALBOL_DEV_HOST:-127.0.0.1}"
case "${GHALBOL_DEV_LAN:-0}" in
  1) BIND=0.0.0.0 ;;
  0 | "") BIND=127.0.0.1 ;;
  *) echo "dev-servers: GHALBOL_DEV_LAN must be 0 or 1" >&2; exit 1 ;;
esac

die() { echo "dev-servers: $*" >&2; exit 1; }
note() { echo "dev-servers: $*"; }

# shellcheck source=cargo-target-dir.sh
source "$ROOT/scripts/cargo-target-dir.sh"
TARGET_DIR="$(GHALBOL_ROOT="$ROOT" cargo_target_dir)"
COORD_BIN="$TARGET_DIR/debug/ghalbol-coord"
DELIVERY_BIN="$TARGET_DIR/debug/ghalbol-delivery"

# Who listens on <port> (any address). `ss` only — no connection is made.
listeners() { ss -ltnH "sport = :$1" 2>/dev/null | awk '{print $4}' | sort -u | paste -sd' ' -; }

server_bin() { case "$1" in coord) echo "$COORD_BIN" ;; delivery) echo "$DELIVERY_BIN" ;; esac; }
server_port() { case "$1" in coord) echo "$COORD_PORT" ;; delivery) echo "$DELIVERY_PORT" ;; esac; }

# True while .dev/run/<name>.pid names the server this script started: alive, the leader of the
# session `start_server` made, running our binary, with our .dev marker in its environment.
# A stale PID (crash, reboot) now used by another program is never taken for ours.
alive() {
  local name="$1" pidf="$RUN_DIR/$1.pid" pid stat sid exe
  [[ -s "$pidf" ]] || return 1
  pid="$(<"$pidf")"
  [[ "$pid" =~ ^[0-9]+$ ]] || return 1
  [[ -r "/proc/$pid/stat" ]] || return 1
  stat="$(cat "/proc/$pid/stat" 2>/dev/null)" || return 1
  stat="${stat##*) }"
  read -r _ _ _ sid _ <<<"$stat"
  [[ "$sid" == "$pid" ]] || return 1
  exe="$({ tr '\0' '\n' <"/proc/$pid/cmdline"; } 2>/dev/null | head -1)" || return 1
  [[ "$exe" == "$(server_bin "$name")" ]] || return 1
  { tr '\0' '\n' <"/proc/$pid/environ"; } 2>/dev/null | grep -qxF "GHALBOL_DEV_SERVERS_DIR=$DEV_DIR"
}

preflight() {
  ghalbol_dev_check_host "$DEV_HOST" || exit 1
  ghalbol_dev_refuse_port "$COORD_PORT" coord || exit 1
  ghalbol_dev_refuse_port "$DELIVERY_PORT" delivery || exit 1
  local p
  for p in "$DEV_DIR" "$RUN_DIR" "$LOG_DIR" "$SERVER_HOME" "$COORD_DB" "$DELIVERY_DATA"; do
    ghalbol_dev_refuse_prod_path "$p" "dev data path" || exit 1
  done
  if [[ "$DEV_HOST" != 127.* && "$BIND" == 127.0.0.1 ]]; then
    note "warning: GHALBOL_DEV_HOST=$DEV_HOST but the servers listen on 127.0.0.1 only — set GHALBOL_DEV_LAN=1 for LAN clients"
  fi
}

# start_server <name> <env assignments…>: own session, clean environment, PID recorded by the
# session leader itself (bash writes $$, then execs env -i … <binary>: same PID throughout).
start_server() {
  local name="$1" bin pidf log
  shift
  bin="$(server_bin "$name")"
  pidf="$RUN_DIR/$name.pid"
  log="$LOG_DIR/$name.log"
  rm -f "$pidf"
  {
    printf '\n=== %s: dev-servers up (%s) ===\n' "$(date -Is)" "$name"
  } >>"$log"
  # Recorded before the launch: an `up` interrupted from here on still stops this server.
  STARTED+=("$name")
  (
    cd "$DEV_DIR"
    exec setsid bash -c 'echo $$ >"$0"; bin="$1"; shift; exec env -i "$@" "$bin"' \
      "$pidf" "$bin" \
      "HOME=$SERVER_HOME" \
      "XDG_DATA_HOME=$SERVER_HOME/.local/share" \
      "XDG_CONFIG_HOME=$SERVER_HOME/.config" \
      "XDG_CACHE_HOME=$SERVER_HOME/.cache" \
      "PATH=/usr/bin:/bin" \
      "NO_COLOR=1" \
      "GHALBOL_DEV_SERVERS_DIR=$DEV_DIR" \
      "$@"
  ) >>"$log" 2>&1 </dev/null &
  local i pid
  for i in $(seq 1 100); do
    [[ -s "$pidf" ]] && break
    sleep 0.1
  done
  [[ -s "$pidf" ]] || return 1
  pid="$(<"$pidf")"
  # Until bash has exec'd into the server binary, `alive` cannot recognise it yet.
  for i in $(seq 1 100); do
    alive "$name" && return 0
    kill -0 "$pid" 2>/dev/null || return 1
    sleep 0.1
  done
  return 1
}

# wait_listening <name>: up to 30 s for our process to listen on its port.
wait_listening() {
  local name="$1" port i
  port="$(server_port "$name")"
  for i in $(seq 1 150); do
    if ! alive "$name"; then
      echo "dev-servers: $name exited during start — last log lines:" >&2
      tail -n 15 "$LOG_DIR/$name.log" >&2 || true
      return 1
    fi
    if [[ -n "$(listeners "$port")" ]]; then
      return 0
    fi
    sleep 0.2
  done
  echo "dev-servers: $name is not listening on :$port after 30 s" >&2
  return 1
}

stop_server() {
  local name="$1" pidf="$RUN_DIR/$1.pid" pid i
  if ! alive "$name"; then
    if [[ -e "$pidf" ]]; then
      note "$name: stale pidfile (process gone or not ours) — removed, nothing signalled"
      rm -f "$pidf"
    fi
    return 0
  fi
  pid="$(<"$pidf")"
  kill -TERM "$pid" 2>/dev/null || true
  for i in $(seq 1 75); do
    alive "$name" || break
    sleep 0.2
  done
  if alive "$name"; then
    note "$name (pid $pid) ignored SIGTERM for 15 s — SIGKILL"
    kill -KILL "$pid" 2>/dev/null || true
    sleep 0.3
  fi
  rm -f "$pidf"
  note "$name stopped (pid $pid)"
}

STARTED=()
UP_OK=0

# settle <name>: give a server launched a moment ago up to 3 s to record its PID and exec its
# binary, so `stop_server` can recognise it (and never signals anything it cannot).
settle() {
  local name="$1" pidf="$RUN_DIR/$1.pid" i pid
  for i in $(seq 1 30); do
    if [[ -s "$pidf" ]]; then
      pid="$(<"$pidf")"
      alive "$name" && return 0
      kill -0 "$pid" 2>/dev/null || return 0
    fi
    sleep 0.1
  done
}

up_cleanup() {
  if [[ "$UP_OK" != 1 && "${#STARTED[@]}" -gt 0 ]]; then
    echo "dev-servers: up did not finish — stopping what it started: ${STARTED[*]}" >&2
    local name
    for name in "${STARTED[@]}"; do
      settle "$name"
      stop_server "$name"
    done
  fi
}

print_client_help() {
  local lan
  echo
  echo "Dev clients (apps/ghalbol/env/development.env):"
  echo "  coord     http://$DEV_HOST:$COORD_PORT   (bridge connect_url ws://$DEV_HOST:$COORD_PORT/v1/bridge/connect)"
  echo "  delivery  ws://$DEV_HOST:$DELIVERY_PORT"
  echo "USB phone / emulator, keeping 127.0.0.1 in the app:"
  echo "  adb reverse tcp:$COORD_PORT tcp:$COORD_PORT"
  echo "  adb reverse tcp:$DELIVERY_PORT tcp:$DELIVERY_PORT"
  lan="$(ghalbol_dev_lan_ipv4 | paste -sd' ' -)"
  if [[ -n "$lan" ]]; then
    echo "LAN IPv4 of this machine: $lan"
    echo "  Wi-Fi phone / other PC: GHALBOL_DEV_LAN=1 GHALBOL_DEV_HOST=<one of them> $0 up"
    echo "  and build the app with the same GHALBOL_DEV_HOST."
  else
    echo "LAN IPv4 of this machine: none found"
  fi
  if [[ "$BIND" == 0.0.0.0 ]]; then
    echo "Listening on 0.0.0.0: reachable from the LAN. Never forward $COORD_PORT/$DELIVERY_PORT on the router."
  fi
}

cmd_status() {
  local name port state
  for name in coord delivery; do
    port="$(server_port "$name")"
    if alive "$name"; then
      state="running (pid $(<"$RUN_DIR/$name.pid"))"
    else
      state="stopped"
    fi
    printf '%-9s %-22s port %s  listeners: %s\n' "$name" "$state" "$port" "$(listeners "$port")"
  done
  echo "data: $DEV_DIR   logs: $LOG_DIR"
  alive coord && alive delivery
}

cmd_up() {
  preflight
  local name port
  for name in coord delivery; do
    port="$(server_port "$name")"
    if ! alive "$name" && [[ -n "$(listeners "$port")" ]]; then
      die "port $port is already in use by a process this script did not start ($(listeners "$port")) — refusing"
    fi
  done
  mkdir -p "$RUN_DIR" "$LOG_DIR" "$SERVER_HOME" "$(dirname "$COORD_DB")" "$DELIVERY_DATA"
  chmod 700 "$DEV_DIR"

  note "building ghalbol-coord and ghalbol-delivery (dev profile)…"
  (cd "$ROOT" && RUSTFLAGS="${RUSTFLAGS:--D warnings}" cargo build -q \
    -p ghalbol_coord -p ghalbol_delivery --bin ghalbol-coord --bin ghalbol-delivery)
  [[ -x "$COORD_BIN" && -x "$DELIVERY_BIN" ]] || die "server binaries missing under $TARGET_DIR/debug"

  trap up_cleanup EXIT
  trap 'exit 130' INT
  trap 'exit 143' TERM

  if alive coord; then
    note "coord already running (pid $(<"$RUN_DIR/coord.pid"))"
  else
    start_server coord \
      "RUST_LOG=info,tower_http=debug" \
      "GHALBOL_COORD_LISTEN=$BIND:$COORD_PORT" \
      "GHALBOL_COORD_DB=$COORD_DB" \
      "GHALBOL_COORD_PUBLIC_URL=http://$DEV_HOST:$COORD_PORT" ||
      die "coord did not start"
    wait_listening coord || exit 1
  fi
  if alive delivery; then
    note "delivery already running (pid $(<"$RUN_DIR/delivery.pid"))"
  else
    start_server delivery \
      "RUST_LOG=info,ghalbol_delivery=debug" \
      "GHALBOL_DELIVERY_LISTEN=$BIND:$DELIVERY_PORT" \
      "GHALBOL_DELIVERY_DATA_DIR=$DELIVERY_DATA" \
      "GHALBOL_DELIVERY_INSTANCE_ID=dev-local" ||
      die "delivery did not start"
    wait_listening delivery || exit 1
  fi
  UP_OK=1
  trap - EXIT INT TERM
  cmd_status || true
  print_client_help
}

cmd_down() {
  stop_server delivery
  stop_server coord
  local name port
  for name in coord delivery; do
    port="$(server_port "$name")"
    if [[ -n "$(listeners "$port")" ]]; then
      note "warning: port $port still has a listener not started by this script: $(listeners "$port")"
    else
      note "port $port closed"
    fi
  done
}

case "$CMD" in
  up) cmd_up ;;
  down) cmd_down ;;
  status) cmd_status ;;
  *)
    echo "usage: $0 up|down|status" >&2
    exit 2
    ;;
esac
