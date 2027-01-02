#!/usr/bin/env bash
# What the scripts share that use GhalBol in a simulated iPhone: the servers, the simulated iPhone, and a
# hand and eyes for it. Sourced by check-app.sh and store-pictures.sh with their two arguments, the app and
# the folder for pictures and logs. Written for the bash 3.2 that macOS has.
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
phone() { shift; "$HAND" "$SIMULATOR:GhalBol test" "$@"; }
must() { local name="$1"; shift; "$@" >/dev/null && good "$name" || stop "$name"; }
picture() { xcrun simctl io "$PHONE" screenshot "$OUT/$1-$2.png" >/dev/null 2>&1; }

swiftc -O -o "$HAND" "$ROOT/scripts/macos/hand.swift" || exit 1

mkdir -p "$OUT/servers"
env -i HOME="$OUT/servers" PATH=/usr/bin:/bin NO_COLOR=1 GHALBOL_COORD_LISTEN=127.0.0.1:18865 \
  GHALBOL_COORD_DB="$OUT/servers/coord.db" GHALBOL_COORD_PUBLIC_URL=http://127.0.0.1:18865 \
  "$SERVERS/ghalbol-coord" >"$OUT/coord.log" 2>&1 &
PIDS+=($!)
# With a key made for this test and nobody at the address of the push service: enough for the app to ask
# iOS for its own addresses.
openssl ecparam -name prime256v1 -genkey -noout | openssl pkcs8 -topk8 -nocrypt >"$OUT/servers/push.pem"
env -i HOME="$OUT/servers" PATH=/usr/bin:/bin NO_COLOR=1 GHALBOL_DELIVERY_LISTEN=127.0.0.1:18870 \
  GHALBOL_DELIVERY_APPLE_KEY_FILE="$OUT/servers/push.pem" GHALBOL_DELIVERY_APPLE_KEY_ID=TEST \
  GHALBOL_DELIVERY_APPLE_TEAM=TEST GHALBOL_DELIVERY_APPLE_APP=test \
  GHALBOL_DELIVERY_APPLE_URL=http://127.0.0.1:18899/3/device/ \
  GHALBOL_DELIVERY_DATA_DIR="$OUT/servers/delivery" GHALBOL_DELIVERY_INSTANCE_ID=dev-local \
  "$SERVERS/ghalbol-delivery" >"$OUT/delivery.log" 2>&1 &
PIDS+=($!)

RUNTIME="$(xcrun simctl list runtimes available | grep -oE 'com\.apple\.CoreSimulator\.SimRuntime\.iOS-[0-9-]+' | tail -1)"
defaults write com.apple.iphonesimulator ConnectHardwareKeyboard -bool true

# One simulated iPhone with two copies of the app, A and B, each with its own account: two
# simulated iPhones at once are too much for GitHub's small Macs.
# device <model>
device() {
  PHONE="$(xcrun simctl create "GhalBol test" "$1" "$RUNTIME")" || stop "no simulated $1"
  PHONES+=("$PHONE")
  xcrun simctl bootstatus "$PHONE" -b >/dev/null || stop "the simulated $1 does not start"
  # The keys of the Mac are a keyboard connected to it.
  defaults write com.apple.iphonesimulator DevicePreferences -dict-add "$PHONE" \
    '<dict><key>ConnectHardwareKeyboard</key><true/></dict>'
  open -a Simulator --args -CurrentDeviceUDID "$PHONE"
  sleep 5
  SIMULATOR="$(pgrep -x Simulator)"
}

# name_of <A|B>: what stands under the icon
name_of() { echo "GhalBol $1"; }
id_of() { [[ "$1" == A ]] && echo "$APP_ID" || echo "${APP_ID}2"; }

# hang_up <A|B>: the words "End call" are too small to be read for sure, those beside them are not
hang_up() { across "$1" "Speaker" 87 10; }

# before_start <A|B> <id of the app>: for a script that has something to put into the installed app
before_start() { :; }

# start <A|B>
start() {
  local copy="$OUT/copies/$1.app" id
  id="$(id_of "$1")"
  mkdir -p "$OUT/copies"
  cp -R "$APP" "$copy"
  plutil -replace CFBundleIdentifier -string "$id" "$copy/Info.plist"
  plutil -replace CFBundleDisplayName -string "$(name_of "$1")" "$copy/Info.plist"
  # The simulator gives a signal to the app only with this, and as a "fetch".
  plutil -insert UIBackgroundModes -string fetch -append "$copy/Info.plist"
  # A link opens B, the one that is invited.
  [[ "$1" == B ]] || plutil -remove CFBundleURLTypes "$copy/Info.plist"
  codesign --force --sign - --timestamp=none "$copy" 2>/dev/null
  xcrun simctl install "$PHONE" "$copy" || stop "$1: the app cannot be installed"
  before_start "$1" "$id"
  # Without the question: iOS ends an app that runs when this changes.
  xcrun simctl privacy "$PHONE" grant microphone "$id"
  look "$1"
  launch "$1" ""
  # What GhalBol tells, with the time of each line.
  tail -n +1 -F "$OUT/app-$1.err.log" 2>/dev/null |
    perl -MPOSIX -ne 'BEGIN { $| = 1 } print strftime("%H:%M:%S ", localtime), "'"$1"' ", $_' >"$OUT/times-$1.log" &
  PIDS+=($!)
}
# launch <A|B> <addition to the names of its logs>: the installed app, which is not running
launch() {
  local id
  id="$(id_of "$1")"
  SIMCTL_CHILD_GHALBOL_APP_ID="$id" xcrun simctl launch \
    --stdout="$OUT/app-$1$2.log" --stderr="$OUT/app-$1$2.err.log" "$PHONE" "$id" || stop "$1: the app does not start"
}
# unlock <A|B> <addition to the names of its logs>: types the password of `account` and the demo accounts
unlock() {
  local x y log="$OUT/app-$1$2.err.log"
  phone "$1" wait 400 "Unlock" >/dev/null || stop "$1: password page"
  sleep 2
  read -r x y _ < <(phone "$1" read | grep -iE " (App )?password$" | sort -n -k2 | tail -1)
  [[ -n "$y" ]] && phone "$1" at "$x" "$y"
  for _ in $(seq 1 60); do
    grep -qE "typing: .*(DidShow|DidHide)" "$log" && break
    sleep 2
  done
  sleep 2
  phone "$1" type "river lamp"
  for _ in $(seq 1 30); do
    (("$(grep -c "typing: .*letters" "$log")" >= 20)) && break
    sleep 2
  done
  phone "$1" return
}
# A in the light look, B in the dark one.
look() { xcrun simctl ui "$PHONE" appearance "$([[ "$1" == A ]] && echo light || echo dark)"; }
# front <A|B>: brings the copy that already runs to the front
front() {
  look "$1"
  xcrun simctl launch "$PHONE" "$(id_of "$1")" >/dev/null || bad "$1: does not come to the front"
  sleep 5
}
# running <A|B>
running() { [[ "$(xcrun simctl spawn "$PHONE" launchctl list 2>/dev/null)" == *"UIKitApplication:$(id_of "$1")["* ]]; }

# The Mac asks once whether the simulator may use the local network, and its question lies over the upper
# half of the iPhone: taps there would never arrive.
mac_question() {
  "$HAND" screen read 2>/dev/null | grep -qi "devices on local networks" || return 0
  "$HAND" screen click 3 "Allow" >/dev/null 2>&1 && good "the Mac's question about the local network"
  sleep 1
}

# measure <A|B>: where the page is on the screen, from two of the words at its lower end
LEFT=""
measure() {
  local words chats settings
  mac_question
  words="$(phone "$1" read)"
  chats="$(grep -E " Chats$" <<<"$words" | sort -n -k2 | tail -1 | cut -d' ' -f1)"
  settings="$(grep -E " Settings$" <<<"$words" | sort -n -k2 | tail -1 | cut -d' ' -f1)"
  if [[ -n "$chats" && -n "$settings" ]]; then
    # They stand at 13 and 87 hundredths of the width.
    WIDE=$(((settings - chats) * 100 / 74))
    LEFT=$((chats - WIDE * 13 / 100))
  fi
  [[ -n "$LEFT" ]] || stop "$1: Chats and Settings are not at the lower end"
}

# across <A|B> <words, as an expression> <hundredths of the width> [<how far above, the same>]: a button
# without words, in the line of the highest words of the page that match, or above it
across() {
  local x y
  mac_question
  # The Mac sometimes takes a letter or number for a Cyrillic one that looks the same.
  read -r x y < <(phone "$1" read | perl -CSD -Mutf8 -pe 'tr/ОЗСАВЕасеоб/03CABEaceo6/' | grep -E "$2" | sort -n -k2 | head -1 | cut -d' ' -f1,2)
  [[ -n "$y" ]] || return 1
  if [[ "$3" == here ]]; then
    phone "$1" at "$x" "$y"
  else
    phone "$1" at "$((LEFT + WIDE * $3 / 100))" "$((y - WIDE * ${4:-0} / 100))"
  fi
}
# The short key on top of a chat with somebody who has no name.
KEY='[0-9a-fOoSl]{8}\.*…?\.*[0-9a-fOoSl]{4}$'

# menu_of <A|B> <words> <first|last>: what iOS offers after a long press on the highest or lowest place
# with these words
menu_of() {
  local x y
  read -r x y _ < <(phone "$1" read | grep -F "$2" | sort -n -k2 | if [[ "$3" == first ]]; then head -1; else tail -1; fi)
  [[ -n "$y" ]] || return 1
  phone "$1" hold "$x" "$y"
  phone "$1" read | grep -oiwE "Cut|Copy|Paste|Select All" | sort -u | tr '\n' ' '
}

# close_files <A|B>: Apple's page for files, with its cross. It has no words, and is at the edge or, beside
# another button, a little further in; the menu of that button goes with a tap. Otherwise the page is pulled down.
close_files() {
  local place
  mac_question
  for place in 90 76 76 10 pull; do
    phone "$1" wait 3 "Recents" >/dev/null 2>&1 || return 0
    if [[ $place == pull ]]; then phone "$1" drag 16 92; else across "$1" "Recents" $place; fi
    sleep 3
  done
  phone "$1" wait 3 "Recents" >/dev/null 2>&1 || return 0
  picture "$1" failed-files
  stop "$1: the page for files stays, and everything else is behind it"
}

# letters <A|B>: how often typing has reached the app
letters() { grep -c "typing: .*letters" "$OUT/app-$1.err.log" || true; }

# fill <A|B> <words in the empty field> <text>
fill() {
  local before now=0
  before="$(letters "$1")"
  # When the Mac stands still in the middle of a tap, it is a long one for iOS, and the field stays as it was.
  for _ in 1 2 3; do
    must "$1: field \"$2\"" phone "$1" click 60 "$2"
    # The first field of all makes iOS load its keyboard. On a small Mac that takes up to half a
    # minute, and what is typed meanwhile is lost: a person would wait for the cursor as well.
    for _ in $(seq 1 30); do
      grep -qE "typing: .*(DidShow|DidHide)" "$OUT/app-$1.err.log" && break
      sleep 2
    done
    sleep 2
    phone "$1" type "$3"
    # On a busy Mac letters reach the app up to a minute later. The next tap would come before them.
    for _ in $(seq 1 30); do
      now="$(letters "$1")"
      # Each one is a key and a letter.
      ((now - before >= 2 * ${#3})) && break
      sleep 2
    done
    ((now > before)) && break
  done
  sleep 1
  say "$1: \"$2\" got $((now - before)) letters"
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
  must "$1: iOS asks for notices" phone "$1" wait 120 "Notifications may include"
  picture "$1" 4-asked
  must "$1: notices allowed" phone "$1" click 60 "Allow"
  must "$1: list of chats" phone "$1" wait 120 "No chats yet"
  measure "$1"
  picture "$1" 4-chats
}

# may <what> <command…>: goes on when it fails, and leaves a picture
may() {
  local name="$1"; shift
  if "$@" >/dev/null 2>"$OUT/why"; then good "$name"; return 0; fi
  bad "$name: $(head -c 600 "$OUT/why")"
  local at="${name//[^A-Za-z0-9]/-}"
  picture "${name%%:*}" "failed-$at"
  return 1
}

