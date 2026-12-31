#!/usr/bin/env bash
# Pictures for the Mac App Store, from a DEVELOPMENT build with invented people
# (ghalbol_core/tests/demo_account.rs) and local servers. 1440 x 900, or 1280 x 800 on a small screen,
# or twice that on one with fine dots: all are sizes that Apple takes.
#
#   scripts/macos/store-pictures.sh "dist/macos/GhalBol Dev.app" <out>
#
# Prints them too, as "part <name> <piece of the PNG in base64>", for whoever can read only the log.
set -uo pipefail
ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
source "$ROOT/scripts/cargo-target-dir.sh"
set +e
BIN="$(cd "$1" && pwd)/Contents/MacOS/ghalbol-app"
mkdir -p "$2"
OUT="$(cd "$2" && pwd)"
SERVERS="$(GHALBOL_ROOT="$ROOT" cargo_target_dir)/debug"
WORK="$(mktemp -d)"
PIDS=()
# Also what is there when it stops early.
printed() {
  for picture in "$OUT"/mac-*.png; do
    base64 -i "$picture" | tr -d '\n' | fold -w 60000 | sed "s/^/part $(basename "$picture") /"
    echo
  done
}
trap 'kill "${PIDS[@]}" 2>/dev/null; rm -rf "$WORK"; printed' EXIT
hand() { "$WORK/hand" "$@"; }
must() { local name="$1"; shift; "$@" >/dev/null || { echo "FAILED  $name"; hand screen shot "$OUT/end.png"; exit 1; }; }

swiftc -O -o "$WORK/hand" "$ROOT/scripts/macos/hand.swift" || exit 1
SCREEN="$(hand screen larger)"
echo "screen: $SCREEN"
WINDOW=(1280 800) PAPER=(1440 900) CALL=88.4
[[ "${SCREEN%% *}" -ge 1440 ]] || { WINDOW=(1000 650); PAPER=(1280 800) CALL=85.8; }
for person in noor mira; do
  (cd "$ROOT" && GHALBOL_DEMO_HOME="$WORK/$person" cargo test -q -p ghalbol_core --test demo_account "$person" -- --ignored) || exit 1
done

env -i HOME="$WORK/servers" PATH=/usr/bin:/bin GHALBOL_COORD_LISTEN=127.0.0.1:18865 \
  GHALBOL_COORD_DB="$WORK/coord.db" GHALBOL_COORD_PUBLIC_URL=http://127.0.0.1:18865 \
  "$SERVERS/ghalbol-coord" >"$WORK/coord.log" 2>&1 &
PIDS+=($!)
env -i HOME="$WORK/servers" PATH=/usr/bin:/bin GHALBOL_DELIVERY_LISTEN=127.0.0.1:18870 \
  GHALBOL_DELIVERY_DATA_DIR="$WORK/delivery" GHALBOL_DELIVERY_INSTANCE_ID=dev-local \
  "$SERVERS/ghalbol-delivery" >"$WORK/delivery.log" 2>&1 &
PIDS+=($!)

# start <noor|mira> <light|dark>: sets PID and opens the account
start() {
  HOME="$WORK/$1" GHALBOL_LOOK="$2" "$BIN" >"$WORK/$1.log" 2>&1 &
  PID=$!
  PIDS+=("$PID")
  must "$1: password page" hand "$PID" wait 60 "Unlock"
  hand "$PID" size "${WINDOW[@]}"
  sleep 12 # later the app draws everything once more
  must "$1: password" hand "$PID" click 20 "Password"
  hand "$PID" type "river lamp"
  hand "$PID" return
  hand "$PID" click 2 "Unlock" >/dev/null 2>&1
  must "$1: chats" hand "$PID" wait 60 "New chat"
}
keep() { sleep 2; must "$1" hand "$PID" picture "$OUT/$1.png" "${PAPER[@]}"; }

start mira light
MIRA=$PID
start noor light
NOOR=$PID
must "open the chat" hand "$NOOR" click 10 "Mira"
keep mac-1-chat

must "search" hand "$NOOR" click 10 "Search"
hand "$NOOR" type "seven"
keep mac-2-search
hand "$NOOR" escape

# The telephone at the top of the chat.
hand "$NOOR" click 5 "Chats" >/dev/null
hand "$NOOR" click 5 "See you on Saturday!" >/dev/null
hand "$NOOR" shot "$OUT/before-the-call.png"
hand "$NOOR" tap "$CALL" 6.8
must "Mira accepts" hand "$MIRA" click 30 "Accept"
sleep 14
PID=$NOOR
keep mac-3-call
hand "$NOOR" click 5 "End call" >/dev/null
sleep 4

must "Settings" hand "$NOOR" click 10 "Settings"
keep mac-5-settings
kill "$NOOR"
wait "$NOOR" 2>/dev/null
start noor dark
must "open the chat, dark" hand "$PID" click 10 "Mira"
keep mac-4-dark
