#!/usr/bin/env bash
# Local dev stack for ghalbol.com. Owner rule: dev = complete local, deploy = complete production —
# nothing started here talks to production Firebase or to any other Google service.
#
#   sites/ghalbol/scripts/dev-stack.sh up       start (reuses the emulator this script already runs)
#   sites/ghalbol/scripts/dev-stack.sh down     stop what this script started
#   sites/ghalbol/scripts/dev-stack.sh status
#   sites/ghalbol/scripts/dev-stack.sh stop-recorded <file>
#                                       stop only what an `up` run with DEV_STACK_RECORD=<file> started
#
# What runs, on this machine: the Firebase Auth Emulator for the site's own project (ghalbol)
# on :9180, its hub on :4481 and logging on :4581 (firebase.localtest.json's Hosting emulator
# keeps 4480/4580). It listens on 127.0.0.1 only — this site's local servers serve
# 127.0.0.1 only (DEV_LAN=1 binds 0.0.0.0). Accounts made in it are kept between runs in
# sites/ghalbol/.dev/ (git-ignored). The site has no API, database or mail, so nothing else starts.
# The Firebase CLI runs with its own empty config in .dev/ (not your login, not your usage-reporting
# setting), CI=1 (no message-of-the-day download), no update check and no Google metadata-server
# probe, so the emulator makes no outside connection at all (checked: it works in a network
# namespace with only loopback).
#
# Pages pick local or production by their own address (sites/_shared/client/dev-mode.js); the
# port below must match client/site-env.js. scripts/preview-web.sh and scripts/run-web.sh start
# this stack before serving and stop what they started when they stop. Only what this script
# started is ever stopped: a port another program holds is refused, never freed.
#
# Env: FIREBASE_BIN  firebase CLI (default: `firebase` on PATH; install: npm i -g firebase-tools)
#      DEV_LAN=1     listen on 0.0.0.0 (for a phone on the LAN) instead of 127.0.0.1
#      DEV_STACK_RECORD=<file>  `up` appends what it started (for stop-recorded)
set -euo pipefail

SITE_DIR="$(cd "$(dirname "$0")/.." && pwd)"
CMD="${1:-up}"

PROJECT=ghalbol
AUTH_PORT=9180   # = AUTH_EMULATOR in client/site-env.js
HUB_PORT=4481
LOG_PORT=4581
DEV="$SITE_DIR/.dev"
PIDF="$DEV/emulator.pid"
if [[ "${DEV_LAN:-0}" == "1" ]]; then AUTH_HOST=0.0.0.0; else AUTH_HOST=127.0.0.1; fi

die() { echo "dev-stack (ghalbol): $*" >&2; exit 1; }
note() { echo "dev-stack (ghalbol): $*"; }

listening() { (exec 3<>"/dev/tcp/127.0.0.1/$1") 2>/dev/null; }

# True while <pidfile> names the emulator this script started: running and, where /proc shows
# it, still the session start_bg made for `firebase emulators:start … --project ghalbol`. A PID
# left behind by a crash or reboot and since given to another program is not taken for it, so
# nothing else is ever signalled.
alive() {
  local pid stat sid cmd
  [[ -s "$1" ]] || return 1
  pid="$(cat "$1")"
  [[ "$pid" =~ ^[0-9]+$ ]] || return 1
  kill -0 "$pid" 2>/dev/null || return 1
  [[ -r "/proc/$pid/stat" ]] || return 0
  stat="$(cat "/proc/$pid/stat" 2>/dev/null)" || return 1
  stat="${stat##*) }"                # drop "pid (comm) ": state ppid pgrp session …
  read -r _ _ _ sid _ <<< "$stat"
  [[ "$sid" == "$pid" ]] || return 1
  cmd="$(tr '\0' ' ' < "/proc/$pid/cmdline" 2>/dev/null)" || return 1
  [[ " $cmd " == *" emulators:start "* && " $cmd " == *" --project $PROJECT "* ]]
}

# What this `up` started itself; stopped again if the start fails or is interrupted part-way
# (an emulator that was already running before it is left alone), and written to
# $DEV_STACK_RECORD when it succeeds.
RUN_STARTED=()

# start_bg <pidfile> <logfile> <dir> <cmd…>: run in its own session (so stopping it stops its
# children too) and record the session leader's PID.
start_bg() {
  local pidf=$1 log=$2 dir=$3
  shift 3
  ( cd "$dir" && exec setsid bash -c 'echo $$ > "$0"; exec "$@"' "$pidf" "$@" ) >"$log" 2>&1 </dev/null &
  local i
  for i in $(seq 1 50); do [[ -s "$pidf" ]] && return 0; sleep 0.1; done
  die "could not start $*"
}

stop_bg() { # <pidfile> <name>
  local pidf=$1 name=$2 pid i
  if ! alive "$pidf"; then
    [[ -e "$pidf" ]] && note "$name was not running (removed its old pid file)"
    rm -f "$pidf"
    return 0
  fi
  pid="$(cat "$pidf")"
  kill -TERM -- "-$pid" 2>/dev/null || kill -TERM "$pid" 2>/dev/null || true
  # The emulator saves its accounts on the way out; give it time.
  for i in $(seq 1 150); do kill -0 "$pid" 2>/dev/null || break; sleep 0.1; done
  kill -0 "$pid" 2>/dev/null && kill -KILL -- "-$pid" 2>/dev/null || true
  rm -f "$pidf"
  note "stopped $name"
}

emulator_up() {
  if alive "$PIDF"; then note "Auth Emulator already running on :$AUTH_PORT"; return 0; fi
  local p
  for p in "$AUTH_PORT" "$HUB_PORT" "$LOG_PORT"; do
    if listening "$p"; then
      die "port $p is already used by another program; stop it first (this script only stops what it started)"
    fi
  done
  local fb="${FIREBASE_BIN:-$(command -v firebase || true)}"
  [[ -n "$fb" ]] || die "firebase CLI not found — install it once: npm install -g firebase-tools"
  mkdir -p "$DEV/emulator" "$DEV/firebase-cli-config"
  cat > "$DEV/emulator/firebase.json" <<EOF
{
  "emulators": {
    "auth": { "host": "$AUTH_HOST", "port": $AUTH_PORT },
    "hub": { "host": "127.0.0.1", "port": $HUB_PORT },
    "logging": { "host": "127.0.0.1", "port": $LOG_PORT },
    "ui": { "enabled": false },
    "singleProjectMode": true
  }
}
EOF
  local args=(emulators:start --only auth --project "$PROJECT" --config firebase.json --export-on-exit data)
  if [[ -f "$DEV/emulator/data/firebase-export-metadata.json" ]]; then args+=(--import data); fi
  rm -f "$PIDF"            # not alive, so whatever it named is not ours; start_bg waits for a new one
  RUN_STARTED+=(emulator)  # before the start: an interrupt just after it must still stop it
  start_bg "$PIDF" "$DEV/emulator.log" "$DEV/emulator" \
    env -u GOOGLE_APPLICATION_CREDENTIALS XDG_CONFIG_HOME="$DEV/firebase-cli-config" CI=1 \
    NO_UPDATE_NOTIFIER=1 METADATA_SERVER_DETECTION=none "$fb" "${args[@]}"
  local i ready=0
  for i in $(seq 1 360); do  # up to 90 s
    if curl -fs --max-time 2 "http://127.0.0.1:$AUTH_PORT/" 2>/dev/null | grep -Eq '"ready": *true'; then
      ready=1
      break
    fi
    alive "$PIDF" || break   # it exited: no use waiting
    sleep 0.25
  done
  if (( ! ready )) || ! alive "$PIDF"; then
    tail -30 "$DEV/emulator.log" >&2
    stop_bg "$PIDF" "Auth Emulator"
    RUN_STARTED=()
    die "Auth Emulator did not become ready on :$AUTH_PORT (log: $DEV/emulator.log)"
  fi
  note "Auth Emulator ready: http://127.0.0.1:$AUTH_PORT (project $PROJECT, listening on $AUTH_HOST)"
}

# EXIT trap of `up`: if it did not finish (an error, Ctrl+C, a kill), stop what this run started.
undo_failed_up() {
  local rc=$? i
  (( rc == 0 )) && return 0
  (( ${#RUN_STARTED[@]} )) || return 0
  echo "dev-stack (ghalbol): start did not finish — stopping what this start had started" >&2
  # Started an instant ago: give it the moment it needs to write its pid file.
  for i in $(seq 1 20); do [[ -s "$PIDF" ]] && break; sleep 0.1; done
  stop_bg "$PIDF" "Auth Emulator"
}

down() {
  stop_bg "$PIDF" "Auth Emulator"
}

# Stop only what one `up` (run with DEV_STACK_RECORD=<file>) started; the preview and run-web
# scripts use this so an emulator another run started keeps running.
stop_recorded() {
  local f="${1:-}"
  [[ -n "$f" && -f "$f" ]] || return 0
  if grep -qx emulator "$f"; then stop_bg "$PIDF" "Auth Emulator"; fi
}

status() {
  local s
  s=$(alive "$PIDF" && echo "running (pid $(cat "$PIDF"))" || echo stopped)
  echo "Auth Emulator :$AUTH_PORT ($PROJECT; hub :$HUB_PORT, logging :$LOG_PORT): $s"
}

case "$CMD" in
  up)
    trap undo_failed_up EXIT
    trap 'exit 130' INT TERM
    mkdir -p "$DEV"
    emulator_up
    if [[ -n "${DEV_STACK_RECORD:-}" ]] && (( ${#RUN_STARTED[@]} )); then
      printf '%s\n' "${RUN_STARTED[@]}" >> "$DEV_STACK_RECORD"
    fi
    trap - EXIT INT TERM
    ;;
  down) down ;;
  stop-recorded) stop_recorded "${2:-}" ;;
  status) status ;;
  -h|--help) sed -n '2,29p' "$0" ;;
  *) sed -n '5,10p' "$0" >&2; exit 2 ;;
esac
