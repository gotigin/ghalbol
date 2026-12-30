#!/usr/bin/env bash
# Starts a DEVELOPMENT build of GhalBol in the simulated iPhone of a test Mac and uses it as a person
# would. It taps on what it reads in pictures of the simulator's window, and leaves pictures and logs
# in <out>.
#
#   scripts/ios/check-app.sh "dist/ios/GhalBol Dev.app" <out>
#
# Everything stays on this Mac: the app talks to the servers that this script starts, and the
# simulated iPhones are made for it and deleted at the end. Written for the bash 3.2 that macOS has.
set -uo pipefail
ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
source "$ROOT/scripts/cargo-target-dir.sh"
APP="$(cd "$1" && pwd)"
APP_ID=com.ghalbol.debug
mkdir -p "$2"
OUT="$(cd "$2" && pwd)"
[[ "$(plutil -extract CFBundleIdentifier raw "$APP/Info.plist")" == "$APP_ID" ]] ||
  { echo "only for a development build" >&2; exit 1; }
SERVERS="$(GHALBOL_ROOT="$ROOT" cargo_target_dir)/debug"
HAND="$OUT/hand"
FAILED=0
PIDS=()
PHONES=()
clean() {
  kill "${PIDS[@]}" 2>/dev/null
  for phone in ${PHONES[@]+"${PHONES[@]}"}; do
    xcrun simctl shutdown "$phone"; xcrun simctl delete "$phone"
  done
}
trap clean EXIT

say() { echo "$(date +%T) $*"; }
good() { say "ok      $*"; }
bad() { say "FAILED  $*"; FAILED=1; }
stop() {
  bad "$*"
  "$HAND" screen shot "$OUT/end.png"
  tail -n 40 "$OUT"/app-*.log
  exit 1
}
# phone <A|B> <what hand can do…>
phone() { local name="$1"; shift; "$HAND" "$SIMULATOR:GhalBol $name" "$@"; }
must() { local name="$1"; shift; "$@" >/dev/null && good "$name" || stop "$name"; }
udid() { eval "echo \$PHONE_$1"; }
picture() { xcrun simctl io "$(udid "$1")" screenshot "$OUT/$1-$2.png" >/dev/null 2>&1; }

swiftc -O -o "$HAND" "$ROOT/scripts/macos/hand.swift" || exit 1

mkdir -p "$OUT/servers"
env -i HOME="$OUT/servers" PATH=/usr/bin:/bin NO_COLOR=1 GHALBOL_COORD_LISTEN=127.0.0.1:18865 \
  GHALBOL_COORD_DB="$OUT/servers/coord.db" GHALBOL_COORD_PUBLIC_URL=http://127.0.0.1:18865 \
  "$SERVERS/ghalbol-coord" >"$OUT/coord.log" 2>&1 &
PIDS+=($!)
env -i HOME="$OUT/servers" PATH=/usr/bin:/bin NO_COLOR=1 GHALBOL_DELIVERY_LISTEN=127.0.0.1:18870 \
  GHALBOL_DELIVERY_DATA_DIR="$OUT/servers/delivery" GHALBOL_DELIVERY_INSTANCE_ID=dev-local \
  "$SERVERS/ghalbol-delivery" >"$OUT/delivery.log" 2>&1 &
PIDS+=($!)

MODEL="$(xcrun simctl list devicetypes | grep -oE 'com\.apple\.CoreSimulator\.SimDeviceType\.iPhone-1[67]\b' | tail -1)"
RUNTIME="$(xcrun simctl list runtimes available | grep -oE 'com\.apple\.CoreSimulator\.SimRuntime\.iOS-[0-9-]+' | tail -1)"
say "$MODEL with $RUNTIME"
defaults write com.apple.iphonesimulator ConnectHardwareKeyboard -bool true

# start <A|B> <light|dark>
start() {
  local id
  id="$(xcrun simctl create "GhalBol $1" "$MODEL" "$RUNTIME")" || stop "$1: no simulated iPhone"
  eval "PHONE_$1=$id"
  PHONES+=("$id")
  xcrun simctl bootstatus "$id" -b >/dev/null || stop "$1: the simulated iPhone does not start"
  xcrun simctl ui "$id" appearance "$2"
  open -a Simulator --args -CurrentDeviceUDID "$id"
  sleep 5
  SIMULATOR="$(pgrep -x Simulator)"
  xcrun simctl install "$id" "$APP" || stop "$1: the app cannot be installed"
  xcrun simctl launch --stdout="$OUT/app-$1.log" --stderr="$OUT/app-$1.err.log" "$id" "$APP_ID" ||
    stop "$1: the app does not start"
}
# running <A|B>
running() { xcrun simctl spawn "$(udid "$1")" launchctl list | grep -q "$APP_ID"; }

account() { # <A|B>
  phone "$1" wait 90 "Start with a new account" >/dev/null || { picture "$1" 0-nothing; stop "$1: first screen"; }
  good "$1: first screen"
  picture "$1" 1-start
  must "$1: password field" phone "$1" click 10 "New password"
  phone "$1" type "river lamp"
  must "$1: second password field" phone "$1" click 10 "Confirm new password"
  phone "$1" type "river lamp"
  picture "$1" 2-password
  must "$1: new account" phone "$1" click 10 "Start with a new account"
  must "$1: copies offered" phone "$1" wait 60 "Continue without a copy"
  picture "$1" 3-copies
  phone "$1" click 10 "Continue without a copy" >/dev/null
  must "$1: list of chats" phone "$1" wait 60 "No chats yet"
  picture "$1" 4-chats
}

start A light
account A
must "A: Invite" phone A click 20 "Invite"
sleep 2
picture A 5-invite
running A && good "A: still runs" || bad "A: has ended"
grep -hE "notice|device key|Storage|audio|panicked" "$OUT"/app-*.log | sort | uniq -c | sort -rn | head -40
exit $FAILED
