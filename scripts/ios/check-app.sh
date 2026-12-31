#!/usr/bin/env bash
# Starts a DEVELOPMENT build of GhalBol in the simulated iPhone of a test Mac and uses it as a person
# would. It taps on what it reads in pictures of the simulator's window, and leaves pictures and logs
# in <out>.
#
#   scripts/ios/check-app.sh "dist/ios/GhalBol Dev.app" <out>
#
# Everything stays on this Mac: the app talks to the servers that this script starts, and the
# simulated iPhone is made for it and deleted at the end. Written for the bash 3.2 that macOS has.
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

MODEL="$(xcrun simctl list devicetypes | grep -oE 'com\.apple\.CoreSimulator\.SimDeviceType\.iPhone-1[67]\b' | tail -1)"
RUNTIME="$(xcrun simctl list runtimes available | grep -oE 'com\.apple\.CoreSimulator\.SimRuntime\.iOS-[0-9-]+' | tail -1)"
say "$MODEL with $RUNTIME"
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
device "$MODEL"

id_of() { [[ "$1" == A ]] && echo "$APP_ID" || echo "${APP_ID}2"; }

# start <A|B>
start() {
  local copy="$OUT/copies/$1.app" id
  id="$(id_of "$1")"
  mkdir -p "$OUT/copies"
  cp -R "$APP" "$copy"
  plutil -replace CFBundleIdentifier -string "$id" "$copy/Info.plist"
  plutil -replace CFBundleDisplayName -string "GhalBol $1" "$copy/Info.plist"
  # The simulator gives a signal to the app only with this, and as a "fetch".
  plutil -insert UIBackgroundModes -string fetch -append "$copy/Info.plist"
  # A link opens B, the one that is invited.
  [[ "$1" == B ]] || plutil -remove CFBundleURLTypes "$copy/Info.plist"
  codesign --force --sign - --timestamp=none "$copy" 2>/dev/null
  xcrun simctl install "$PHONE" "$copy" || stop "$1: the app cannot be installed"
  # Without the question: iOS ends an app that runs when this changes.
  xcrun simctl privacy "$PHONE" grant microphone "$id"
  look "$1"
  SIMCTL_CHILD_GHALBOL_APP_ID="$id" xcrun simctl launch \
    --stdout="$OUT/app-$1.log" --stderr="$OUT/app-$1.err.log" "$PHONE" "$id" || stop "$1: the app does not start"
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

# out_of_chat <A|B>: the arrow beside the short key on top of a chat
out_of_chat() {
  local x y
  read -r x y _ < <(phone "$1" read | grep -E '[0-9a-f]{8}\.*…?\.*[0-9a-f]{4}$' | head -1)
  [[ -n "$y" ]] && phone "$1" at "$((x - 76))" "$y"
}

# beside <A|B> <words> <how far to the right>: a button without words, by the highest words of the page
# that contain these
beside() {
  local x y
  read -r x y _ < <(phone "$1" read | grep -F "$2" | sort -n -k2 | head -1)
  [[ -n "$y" ]] && phone "$1" at "$((x + $3))" "$y"
}

# menu_of <A|B> <words> <first|last>: what iOS offers after a long press on the highest or lowest place
# with these words
menu_of() {
  local x y
  read -r x y _ < <(phone "$1" read | grep -F "$2" | sort -n -k2 | if [[ "$3" == first ]]; then head -1; else tail -1; fi)
  [[ -n "$y" ]] || return 1
  phone "$1" hold "$x" "$y"
  phone "$1" read | grep -oiwE "Cut|Copy|Paste|Select All" | sort -u | tr '\n' ' '
}

# Apple's page for choosing a file. Its cross has no words: it stands at the end of the title's row, whose
# middle is "Recents"; the last of the three buttons below tells how large the window is.
close_files() {
  local x y right side
  for side in 1 -1 0; do
    phone "$1" wait 3 "Recents" >/dev/null 2>&1 || return 0
    read -r x y _ < <(phone "$1" read | grep -F "Recents" | sort -n -k2 | head -1)
    read -r right _ < <(phone "$1" read | grep -E "Brows" | sort -n -k2 | tail -1)
    if [[ $side == 0 || -z "$x" || -z "$right" ]]; then
      phone "$1" drag 16 92
    else
      phone "$1" at "$((x + side * (right - x) * 184 / 100))" "$y"
    fi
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
  must "$1: field \"$2\"" phone "$1" click 60 "$2"
  # The first field of all makes iOS load its keyboard. On a small Mac that takes up to half a
  # minute, and what is typed meanwhile is lost: a person would wait for the cursor as well.
  for _ in $(seq 1 60); do
    grep -qE "typing: .*(DidShow|DidHide)" "$OUT/app-$1.err.log" && break
    sleep 2
  done
  sleep 2
  local before now=0
  before="$(letters "$1")"
  phone "$1" type "$3"
  # On a busy Mac letters reach the app up to a minute later. The next tap would come before them.
  for _ in $(seq 1 60); do
    now="$(letters "$1")"
    # Each one is a key and a letter.
    ((now - before >= 2 * ${#3})) && break
    sleep 2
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

start A
account A
must "A: Invite" phone A click 60 "Invite"
sleep 2
picture A 5-invite
must "A: Copy link" phone A click 60 "Copy link"
# The simulator sometimes doesn't answer for the clipboard in time.
LINK=""
for _ in 1 2 3 4 5; do
  sleep 2
  LINK="$(xcrun simctl pbpaste "$PHONE" 2>/dev/null)" || true
  [[ "$LINK" == https://ghalbol.com/connect/* ]] && break
done
[[ "$LINK" == https://ghalbol.com/connect/* ]] && good "A: the link is on the clipboard" || stop "A: clipboard has \"$LINK\""

start B
account B
for _ in 1 2 3; do
  xcrun simctl openurl "$PHONE" "${LINK/https:\/\/ghalbol.com/ghalbol:/}" && break
done
sleep 2
picture B 5-link
phone B click 30 "Open" >/dev/null 2>&1
may "B: the link asks before it joins" phone B wait 60 "Join someone"
picture B 6-link-opened
phone B click 20 "Join" >/dev/null 2>&1
phone B wait 60 "Message" >/dev/null 2>&1 || phone B click 10 "Tap to open chat" >/dev/null 2>&1
if may "B: chat with A" phone B click 60 "Message"; then
  phone B type "Hello from one iPhone"
  picture B 7-writing
  phone B return
  sleep 5
  front A
  phone A click 20 "Back" >/dev/null 2>&1
  phone A click 20 "Chats" >/dev/null 2>&1
  may "A: the message is there" phone A click 180 "Hello from one"
  may "A: chat with B" phone A click 60 "Message"
  phone A type "And hello back"
  phone A return
  sleep 5
  picture A 6-chat
  front B
  may "B: the answer is there" phone B wait 180 "And hello back"
  picture B 8-chat
fi
# Apple's push service, played by the simulator: iOS shows the fixed words, and the app runs.
echo '{"aps":{"alert":{"loc-key":"new_message"},"sound":"message.wav","content-available":1}}' >"$OUT/push.json"
if may "A: a signal for a message" xcrun simctl push "$PHONE" "$(id_of A)" "$OUT/push.json"; then
  may "A: iOS shows it in words" phone B wait 15 "New message"
  picture B 8-signal
  # heard <how often>: iOS takes its time on a busy Mac
  heard() {
    local _
    for _ in $(seq 1 30); do
      (("$(cat "$OUT"/app-A*.log | grep -c "wake-up signal for a message")" >= $1)) && return 0
      sleep 2
    done
    echo "not in the log" >&2
    return 1
  }
  may "A: the paused app hears the signal" heard 1 || {
    xcrun simctl spawn "$PHONE" log show --last 3m --style compact 2>/dev/null \
      --predicate 'eventMessage CONTAINS "ghalbol.debug" AND (eventMessage CONTAINS[c] "push" OR eventMessage CONTAINS[c] "remote" OR eventMessage CONTAINS[c] "fetch" OR eventMessage CONTAINS[c] "wake" OR eventMessage CONTAINS[c] "background")' |
      cut -c1-330 | tail -n 50
    front A
    xcrun simctl push "$PHONE" "$(id_of A)" "$OUT/push.json"
    may "A: the app in front hears it" heard 1
  }
  grep -h "wake-up signal" "$OUT"/app-*.log
fi
# In B's chat: files, the camera, the menu, and a call to A, which comes to the front meanwhile.
front B
beside B "Message" -57
sleep 4
picture B 10-files
close_files B
beside B "Message" 106
sleep 4
picture B 10-camera
phone B click 5 "Back" >/dev/null 2>&1 || phone B click 5 "Close" >/dev/null 2>&1
front B
read -r x y _ < <(phone B read | grep -E '[0-9a-f]{8}\.*…?\.*[0-9a-f]{4}$' | sort -n -k2 | head -1)
[[ -n "$y" ]] && phone B at "$((x + 126))" "$y"
sleep 2
picture B 10-menu
if may "B: Voice call" phone B click 20 "Voice call"; then
  sleep 4
  picture B 11-calls
  front A
  if may "A: the call rings" phone A wait 40 "Accept"; then
    picture A 11-rings
    phone A click 20 "Accept" >/dev/null
    may "A: answered" phone A wait 40 "End call"
    sleep 8
    picture A 11-talks
    may "A: End call" phone A click 20 "End call"
    sleep 3
    picture A 11-over
  else
    picture A 11-no-call
  fi
  front B
  picture B 11-after
  phone B click 8 "End call" >/dev/null 2>&1 || phone B click 5 "Back" >/dev/null 2>&1
fi
grep -hE "\[call\]|call page|audio" "$OUT"/app-*.log | cut -c1-200 | tail -n 60
# The other pages, one look each.
for name in A B; do
  front "$name"
  out_of_chat "$name"
  for page in Contacts Settings; do
    may "$name: $page" phone "$name" click 30 "$page"
    sleep 3
    picture "$name" "9-$page"
  done
done
# Pages behind these, in one of the two.
# reach <words>: clicks on a button of a long page, which may lie further down
reach() {
  local _
  for _ in 1 2 3 4 5 6 7; do
    phone B click 6 "$1" && return 0
    phone B drag 75 35
  done
  return 1
}
leave() { phone B click 20 "Back" >/dev/null 2>&1; sleep 1; }
page() { # <words of the button> <picture>
  may "B: button $1" reach "$1" || return 1
  may "B: page $1" phone B wait 30 "Back"
  sleep 2
  picture B "9-$2"
}
tab() { phone B click 30 "$1" >/dev/null 2>&1; }
tab Contacts
page "Blocked contacts" blocked && leave
# "Add contact" and "New chat" lead to other tabs.
may "B: Add contact" phone B click 20 "Add contact"
may "B: it leads to Invite" phone B wait 20 "Join someone"
picture B 9-invite
page "Show QR invitation" qr && leave
page "Paste invitation link" paste && leave
tab Chats
may "B: New chat" phone B click 20 "New chat"
may "B: it leads to Contacts" phone B wait 20 "Add contact"
tab Chats
tab Settings
# From top to bottom, as they stand there.
page "Ringtone" ringtone && leave
if page "Message sound" message-sound; then
  may "B: no sound" phone B click 20 "No sound"
  may "B: GhalBol's sound" phone B click 20 "GhalBol"
  may "B: iOS lets choose a file" phone B click 20 "Choose file"
  sleep 4
  picture B 9-message-sound-file
  close_files B
  leave
fi
page "Getting your account back" account-back && leave
page "Show private key" key && leave
page "Change password" password && leave
page "Language" language && leave
if page "Write to us" write; then
  phone B click 20 "Message" >/dev/null 2>&1
  sleep 3
  phone B type "A letter of the test"
  may "B: the letter is written" phone B wait 60 "A letter of the"
  phone B click 20 "See what is sent" >/dev/null 2>&1
  sleep 2
  picture B 9-write-shown
  # A text that is only read offers no Cut and Paste, a field does.
  MENU="$(menu_of B "A letter of the" last)"
  picture B 9-write-menu-shown
  [[ "$MENU" == *Copy*Select* && "$MENU" != *Cut* && "$MENU" != *Paste* ]] &&
    good "B: the shown letter offers $MENU" || bad "B: the shown letter offers \"$MENU\""
  # Paste is only there when something was copied.
  phone B click 10 "Copy" >/dev/null 2>&1
  sleep 2
  MENU="$(menu_of B "A letter of the" first)"
  picture B 9-write-menu-field
  [[ "$MENU" == *Copy*Cut*Paste* ]] &&
    good "B: the field offers $MENU" || bad "B: the field offers \"$MENU\""
  # The menu goes with a tap beside it.
  phone B click 10 "Write to us" >/dev/null 2>&1
  sleep 1
  may "B: Send" phone B click 20 "Send"
  may "B: the letter has arrived" phone B wait 60 "It has reached us"
  picture B 9-write-sent
  leave
fi
page "App log" log && leave
# Last, because the account is locked then.
may "B: button Delete account" reach "Delete account"
may "B: it asks first, and offers the key" phone B wait 30 "Show private key"
picture B 9-delete-asks
for name in A B; do
  running "$name" && good "$name: still runs" || bad "$name: has ended"
done
"$HAND" screen shot "$OUT/screen.png"
xcrun simctl spawn "$PHONE" log show --last 20m --predicate 'process CONTAINS "ghalbol"' --style compact >"$OUT/system-A.log" 2>/dev/null
grep -hE "a link was opened|notice|device key|Storage|audio|panicked" "$OUT"/app-*.log | sort | uniq -c | sort -rn | head -40

# Apple's rule 2.4.1: an app for the iPhone has to run on an iPad too. With an account of its own.
xcrun simctl shutdown "$PHONE"
kill "$SIMULATOR"
sleep 5
device "$(xcrun simctl list devicetypes | grep -oE 'com\.apple\.CoreSimulator\.SimDeviceType\.iPad-Pro-11-inch[A-Za-z0-9-]*' | tail -1)"
start Pad
account Pad
may "Pad: Settings" phone Pad click 30 "Settings"
sleep 3
picture Pad 5-settings
exit $FAILED
