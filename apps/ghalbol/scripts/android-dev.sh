#!/usr/bin/env bash
# Android dev APK build for THIS app (Ghal Bol messenger): loads
# apps/ghalbol/env/development.env then builds the debug APK.
# Usage: ./apps/ghalbol/scripts/android-dev.sh   or: cargo ghalbol-android-dev
#
# Dev = local, release = production. The APK is its own app — package com.ghalbol.debug,
# label "Ghal Bol Dev" (scripts/build_android_app.sh passes both to cargo-makepad) — so it
# can never replace the production com.ghalbol install. It talks only to the local dev stack
# (scripts/dev-servers.sh up): with the default 127.0.0.1 host, a USB phone or emulator
# reaches it through `adb reverse` (set up below when a device is attached); for a Wi-Fi
# phone build with GHALBOL_DEV_HOST=<this machine's LAN IP> and run the servers with
# GHALBOL_DEV_LAN=1 and the same GHALBOL_DEV_HOST.
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/../../.." && pwd)"
cd "$ROOT"
source "$ROOT/scripts/load-ghalbol-env.sh"
export GHALBOL_ROOT="$ROOT"
export GHALBOL_APP_DIR="$ROOT/apps/ghalbol"
export GHALBOL_ENV_DIR="$GHALBOL_APP_DIR/env"
load_ghalbol_env development

echo "Building Ghal Bol debug APK..."
echo "  App ID:   ${GHALBOL_APP_ID:-com.ghalbol.debug} (Android package com.ghalbol.debug)"
echo "  Label:    ${GHALBOL_APP_LABEL:-Ghal Bol Dev}"
echo "  Coord:    ${GHALBOL_COORD_URLS:-}"
echo "  Delivery: ${GHALBOL_DELIVERY_URL:-}"

# adb reverse tcp:18865 / tcp:18870 on every attached device, so 127.0.0.1 in the app reaches
# the dev servers on this machine. Best effort: never fails the build.
adb_reverse_dev_ports() {
  local host="${GHALBOL_DEV_HOST:-127.0.0.1}" adb="" cand serial port serials
  if [[ "$host" != 127.* ]]; then
    echo "  dev host $host — no adb reverse needed"
    return 0
  fi
  for cand in "${GHALBOL_MAKEPAD_ANDROID_SDK:-$HOME/.cache/ghalbol/makepad-android_33_linux_x64}/platform-tools/adb" \
    "$(command -v adb 2>/dev/null || true)"; do
    if [[ -n "$cand" && -x "$cand" ]]; then
      adb="$cand"
      break
    fi
  done
  if [[ -z "$adb" ]]; then
    echo "  adb not found — skipping adb reverse"
    return 0
  fi
  serials="$("$adb" devices 2>/dev/null | awk 'NR > 1 && $2 == "device" { print $1 }')" || serials=""
  if [[ -z "$serials" ]]; then
    echo "  no Android device attached — skipping adb reverse (run it after plugging in:"
    echo "    adb reverse tcp:18865 tcp:18865 && adb reverse tcp:18870 tcp:18870)"
    return 0
  fi
  for serial in $serials; do
    for port in 18865 18870; do
      if "$adb" -s "$serial" reverse "tcp:$port" "tcp:$port" >/dev/null 2>&1; then
        echo "  adb -s $serial reverse tcp:$port tcp:$port"
      else
        echo "  warning: adb reverse tcp:$port failed on $serial"
      fi
    done
  done
}
adb_reverse_dev_ports || true

# Existing workspace Android flow (cargo-makepad).
"$ROOT/scripts/build_android_app.sh" "$@"
