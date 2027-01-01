#!/usr/bin/env bash
# Takes the pictures for the App Store from a DEVELOPMENT build in a simulated iPhone, in the size that
# Apple wants for the largest one (1320 x 2868), without transparency: <out>/store-*.jpg.
#
#   scripts/ios/store-pictures.sh "dist/ios/GhalBol Dev.app" <out>
#
# The people and chats in them are invented (ghalbol_core/tests/demo_account.rs). A is Noor in the light
# look, B is Mira in the dark one. Their keys are public, so there is no picture of an invitation.
set -uo pipefail
source "$(dirname "$0")/simulator.sh"

name_of() { echo "GhalBol"; }
before_start() { # <A|B> <id of the app>
  local who home data
  [[ "$1" == A ]] && who=noor || who=mira
  home="$OUT/home-$1"
  (cd "$ROOT" && GHALBOL_DEMO_HOME="$home" GHALBOL_DEMO_NAMESPACE="$2" \
    cargo test -p ghalbol_core --test demo_account "$who" -- --ignored) >"$OUT/demo-$1.log" 2>&1 ||
    { tail -n 30 "$OUT/demo-$1.log"; stop "$1: no account for the pictures"; }
  data="$(xcrun simctl get_app_container "$PHONE" "$2" data)/Library/Application Support"
  mkdir -p "$data"
  cp -R "$home/Library/Application Support/com.ghalbol" "$data/" || stop "$1: the account can't be put into the app"
}

# store <name>
store() {
  xcrun simctl io "$PHONE" screenshot "$OUT/$1.png" >/dev/null 2>&1
  sips -s format jpeg -s formatOptions 92 "$OUT/$1.png" --out "$OUT/store-$1.jpg" >/dev/null &&
    good "picture $1: $(sips -g pixelWidth -g pixelHeight "$OUT/store-$1.jpg" | awk '/pixel/ {print $2}' | xargs)" ||
    bad "picture $1"
}

# From the home screen, so that iOS doesn't write "back to the other app" above.
home() {
  xcrun simctl launch "$PHONE" com.apple.springboard >/dev/null 2>&1
  sleep 1
}

open_account() { # <A|B> <somebody in its list of chats>
  local x y
  phone "$1" wait 400 "Unlock" >/dev/null || stop "$1: password page"
  sleep 2
  read -r x y _ < <(phone "$1" read | grep -iE " (App )?password$" | sort -n -k2 | tail -1)
  [[ -n "$y" ]] && phone "$1" at "$x" "$y"
  for _ in $(seq 1 60); do
    grep -qE "typing: .*(DidShow|DidHide)" "$OUT/app-$1.err.log" && break
    sleep 2
  done
  sleep 2
  phone "$1" type "river lamp"
  for _ in $(seq 1 30); do
    (("$(letters "$1")" >= 20)) && break
    sleep 2
  done
  phone "$1" return
  phone "$1" click 60 "Allow" >/dev/null 2>&1
  phone "$1" wait 90 "$2" >/dev/null || { store "failed-$1"; stop "$1: list of chats"; }
  good "$1: account open"
}

MODEL="$(xcrun simctl list devicetypes | grep -oE 'com\.apple\.CoreSimulator\.SimDeviceType\.iPhone-1[67]-Pro-Max' | tail -1)"
say "$MODEL with $RUNTIME"
device "$MODEL"
xcrun simctl status_bar "$PHONE" override --dataNetwork wifi --wifiMode active --wifiBars 3 \
  --cellularMode active --cellularBars 4 --batteryState charged --batteryLevel 100

start A
open_account A "Mira"
measure A
sleep 3
store 1-chats
must "A: chat with Mira" phone A click 20 "Mira"
phone A wait 20 "the boat" >/dev/null || bad "A: the chat is empty"
sleep 2
store 2-chat
across A "Mira" 10

home
start B
open_account B "Noor"
must "B: chat with Noor" phone B click 20 "Noor"
sleep 3
store 5-chat-dark
# Each has to run once more after its pause before the other can find it, so the first call may come too late.
home
front A
sleep 20
RINGS=no
for try in 1 2 3; do
  home
  front B
  if ! phone B wait 3 "Speaker" >/dev/null 2>&1; then
    across B "Noor" 90
    sleep 1
    say "call $try"
    phone B click 20 "Voice call" >/dev/null || continue
  fi
  # Quickly: it rings for 45 seconds, and reading the screen takes this Mac several.
  home
  look A
  xcrun simctl launch "$PHONE" "$(id_of A)" >/dev/null
  # On the largest iPhone the words under the buttons are too small for the Mac to read.
  phone A wait 40 "Incoming call" >/dev/null 2>&1 && RINGS=yes && break
  store "failed-rings-$try"
done
if [[ "$RINGS" == yes ]]; then
  good "A: the call rings"
  store 3-rings
  across A "Incoming call" 74 -161
  sleep 10
  grep -q "kind=accept" "$OUT/app-A.err.log" && good "A: answered" || bad "A: answered"
  store 4-call
  hang_up A
else
  bad "A: the call rings"
fi
grep -h "panicked" "$OUT"/app-*.log
sort -s -k1,1 "$OUT"/times-*.log | grep -v "call_audio" | cut -c1-200 | grep -v "typing:" | tail -n 250

# For whoever can read the log but not download the pictures. Long lines would be cut there.
for file in "$OUT"/store-*.jpg; do
  base64 -i "$file" | tr -d '\n' | fold -w 6000 | sed "s/^/store $(basename "$file") /"
  echo
done
exit $FAILED
