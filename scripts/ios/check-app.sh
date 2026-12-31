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
set +e # which that file sets: a step that fails is told of below, and the test goes on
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
  tail -n 60 "$OUT"/app-*.log | cut -c1-400
  # What the app does right now, and what iOS says about it.
  local pid
  for pid in $(pgrep -x ghalbol-app); do
    sample "$pid" 2 -mayDie -file "$OUT/sample-$pid.log" >/dev/null 2>&1
    head -n 160 "$OUT/sample-$pid.log" | cut -c1-240
    # The views on the page, and whether the one we draw on is resting.
    lldb -p "$pid" --batch \
      -o 'expression -l objc -O -- [[[UIApplication sharedApplication] keyWindow] recursiveDescription]' \
      -o 'expression -l objc -O -- [[[[[UIApplication sharedApplication] keyWindow] rootViewController] view] valueForKey:@"paused"]' \
      -o 'expression -l objc -O -- [[[UIApplication sharedApplication] keyWindow] performSelector:@selector(firstResponder)]' \
      2>&1 | cut -c1-300 | tail -n 40
  done
  xcrun simctl spawn "${PHONES[0]}" log show --last 10m --style compact \
    --predicate 'process == "ghalbol-app"' >"$OUT/system.log" 2>/dev/null
  grep -vE " Db | I  .*(CFNetwork|libxpc)" "$OUT/system.log" | cut -c1-260 | head -n 60
  tail -n 40 "$OUT/system.log" | cut -c1-260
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
  # The keys of the Mac are a keyboard connected to this iPhone.
  defaults write com.apple.iphonesimulator DevicePreferences -dict-add "$id" \
    '<dict><key>ConnectHardwareKeyboard</key><true/></dict>'
  open -a Simulator --args -CurrentDeviceUDID "$id"
  sleep 5
  SIMULATOR="$(pgrep -x Simulator)"
  xcrun simctl install "$id" "$APP" || stop "$1: the app cannot be installed"
  xcrun simctl launch --stdout="$OUT/app-$1.log" --stderr="$OUT/app-$1.err.log" "$id" "$APP_ID" ||
    stop "$1: the app does not start"
}
# running <A|B>
running() { xcrun simctl spawn "$(udid "$1")" launchctl list | grep -q "$APP_ID"; }

# fill <A|B> <words in the empty field> <text>
fill() {
  must "$1: field \"$2\"" phone "$1" click 60 "$2"
  # The first field of all makes iOS load its keyboard. On a small Mac that takes up to half a
  # minute, and what is typed meanwhile is lost: a person would wait for the cursor as well.
  for _ in $(seq 1 60); do
    grep -qE "typing: .*(DidShow|DidHide)" "$OUT/app-$1.err.log" && break
    sleep 2
  done
  sleep 2
  phone "$1" type "$3"
  sleep 3
}

account() { # <A|B>
  phone "$1" wait 400 "Start with a new account" >/dev/null || { picture "$1" 0-nothing; stop "$1: first screen"; }
  good "$1: first screen"
  picture "$1" 1-start
  # In this order, because the words of the first field are also in the second.
  fill "$1" "Confirm new password" "river lamp"
  picture "$1" 1-typed
  fill "$1" "New password" "river lamp"
  picture "$1" 2-password
  must "$1: new account" phone "$1" click 60 "Start with a new account"
  must "$1: copies offered" phone "$1" wait 120 "Continue without a copy"
  picture "$1" 3-copies
  must "$1: no copy" phone "$1" click 30 "Continue without a copy"
  # iOS asks for notices as soon as the chats are there.
  must "$1: iOS asks for notices" phone "$1" wait 120 "Send You Notifications"
  picture "$1" 4-asked
  must "$1: notices allowed" phone "$1" click 60 "Allow"
  must "$1: list of chats" phone "$1" wait 120 "No chats yet"
  picture "$1" 4-chats
}

# may <what> <command…>: goes on when it fails, and leaves a picture of both phones
may() {
  local name="$1"; shift
  if "$@" >/dev/null 2>"$OUT/why"; then good "$name"; return 0; fi
  bad "$name: $(head -c 600 "$OUT/why")"
  local at="${name//[^A-Za-z0-9]/-}"
  picture A "failed-$at"; picture B "failed-$at"
  return 1
}

start A light
account A
must "A: Invite" phone A click 60 "Invite"
sleep 2
picture A 5-invite
must "A: Copy link" phone A click 60 "Copy link"
# The simulator sometimes doesn't answer for the clipboard in time.
LINK=""
for _ in 1 2 3 4 5; do
  sleep 2
  LINK="$(xcrun simctl pbpaste "$PHONE_A" 2>/dev/null)" || true
  [[ "$LINK" == https://ghalbol.com/connect/* ]] && break
done
[[ "$LINK" == https://ghalbol.com/connect/* ]] && good "A: the link is on the clipboard" || stop "A: clipboard has \"$LINK\""

start B dark
account B
for _ in 1 2 3; do
  xcrun simctl openurl "$PHONE_B" "${LINK/https:\/\/ghalbol.com/ghalbol:/}" && break
done
sleep 2
picture B 5-link
phone B click 30 "Open" >/dev/null 2>&1
sleep 3
picture B 6-link-opened
phone B wait 60 "Message" >/dev/null 2>&1 || phone B click 10 "Tap to open chat" >/dev/null 2>&1
if may "B: chat with A" phone B click 60 "Message"; then
  phone B type "Hello from one iPhone"
  picture B 7-writing
  phone B return
  phone A click 10 "Chats" >/dev/null 2>&1 || phone A click 10 "Back" >/dev/null 2>&1
  may "A: the message is there" phone A click 180 "Hello from one"
  may "A: chat with B" phone A click 60 "Message"
  phone A type "And hello back"
  phone A return
  may "B: the answer is there" phone B wait 180 "And hello back"
  sleep 2
  picture A 6-chat
  picture B 8-chat
fi
for name in A B; do
  running "$name" && good "$name: still runs" || bad "$name: has ended"
done
"$HAND" screen shot "$OUT/screen.png"
xcrun simctl spawn "$PHONE_A" log show --last 20m --predicate 'process CONTAINS "ghalbol"' --style compact >"$OUT/system-A.log" 2>/dev/null
grep -hE "notice|device key|Storage|audio|panicked" "$OUT"/app-*.log | sort | uniq -c | sort -rn | head -40
exit $FAILED
