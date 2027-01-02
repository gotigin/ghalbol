#!/usr/bin/env bash
# Starts a DEVELOPMENT build of GhalBol on a test Mac and uses it as a person would: two accounts,
# a second start, an invitation, messages both ways, calls, and a link from outside. It clicks on
# what it reads in pictures of the windows, and leaves those pictures and the logs in <out>.
#
#   scripts/macos/check-app.sh "dist/macos/GhalBol Dev.app" <out> [alone]
#
# "alone" leaves A and B out: in the sandbox of the store all copies share one folder, wherever the
# home folder is.
#
# Everything stays on this Mac: the app talks to the servers that this script starts. A and B
# have a home folder of their own under <out>; C uses that of the test Mac. Written for the bash 3.2 that macOS has.
set -uo pipefail
ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
source "$ROOT/scripts/cargo-target-dir.sh"
set +e # that file switches it on, and here a step may fail
APP="$(cd "$1" && pwd)"
BIN="$APP/Contents/MacOS/ghalbol-app"
mkdir -p "$2"
OUT="$(cd "$2" && pwd)"
[[ "$(plutil -extract CFBundleIdentifier raw "$APP/Contents/Info.plist")" == com.ghalbol.debug ]] ||
  { echo "only for a development build" >&2; exit 1; }
SERVERS="$(GHALBOL_ROOT="$ROOT" cargo_target_dir)/debug"
HAND="$OUT/hand"
FAILED=0
PIDS=()
trap 'kill "${PIDS[@]}" 2>/dev/null' EXIT

say() { echo "$(date +%T) $*"; }
good() { say "ok      $*"; }
bad() { say "FAILED  $*"; FAILED=1; }
stop() { bad "$*"; "$HAND" screen shot "$OUT/end.png"; logs; exit 1; }
logs() {
  grep -hE "notice|kept|Storage|audio|sounds|panicked|Metal|frame was not shown" "$OUT"/app-?.log | cut -c1-300 | sort | uniq -c | sort -rn | head -40
}
hand() { "$HAND" "$@"; }
# must <what it is> <command…>
must() { local name="$1"; shift; "$@" >/dev/null && good "$name" || stop "$name"; }
# Like must, but the rest goes on after a failure.
should() { local name="$1"; shift; "$@" >/dev/null && good "$name" || bad "$name"; }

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

# start <A|B>: sets PID_A or PID_B
start() {
  mkdir -p "$OUT/home-$1"
  HOME="$OUT/home-$1" GHALBOL_LOOK="$2" "$BIN" >>"$OUT/app-$1.log" 2>&1 &
  eval "PID_$1=$!"
  PIDS+=($!)
}

# field <pid> <words in the empty field> <text>. A click that comes too early does not reach the
# field, so it clicks twice, and says where.
field() {
  local first again
  first="$(hand "$1" click 10 "$2")" || return
  again="$(hand "$1" click 2 "$2" 2>/dev/null)"
  say "        \"$2\" at $first, then at ${again:-no place}" >&2
  hand "$1" type "$3"
  hand "$1" shot "$OUT/field-$1-${2// /-}.png"
}

# scroll_to <pid> <words>: down to them, and clicks
scroll_to() {
  for _ in 1 2 3 4 5 6 7 8; do
    hand "$1" click 1 "$2" >/dev/null 2>&1 && return
    hand "$1" scroll -8
  done
  return 1
}

account() { # <name> <pid>
  must "$1: first screen" hand "$2" wait 60 "Start with a new account"
  hand "$2" shot "$OUT/$1-1-start.png"
  # macOS prepares the shapes of a new app in the background; the words can be there before them.
  must "$1: the fields are drawn" hand "$2" wait 90 "Confirm new password"
  # The second one first: its words hold those of the first.
  must "$1: second password field" field "$2" "Confirm new password" "river lamp $1"
  must "$1: password field" field "$2" "New password" "river lamp $1"
  must "$1: new account" hand "$2" click 10 "Start with a new account"
  must "$1: copies offered" hand "$2" wait 60 "Continue without a copy"
  hand "$2" shot "$OUT/$1-2-copies.png"
  hand "$2" click 10 "Continue without a copy" >/dev/null
  must "$1: list of chats" hand "$2" wait 60 "No chats yet"
  hand "$2" shot "$OUT/$1-3-chats.png"
}

two_people() {
  # macOS shows notices only of an app that it knows.
  /System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister -f "$APP"
  start A light
  sleep 5
  hand screen shot "$OUT/A-0-screen.png"
  account A "$PID_A"

  # The same home again: this start must end by itself, and leave the first one running.
  HOME="$OUT/home-A" "$BIN" >"$OUT/app-second.log" 2>&1 &
  SECOND=$!
  for _ in $(seq 1 40); do kill -0 $SECOND 2>/dev/null || break; sleep 0.5; done
  if kill -0 $SECOND 2>/dev/null; then kill $SECOND; bad "a second copy goes on running"
  elif kill -0 "$PID_A" 2>/dev/null; then good "a second start ends and leaves the first copy"
  else bad "a second start ended the first copy"; fi

  start B dark
  account B "$PID_B"

  must "B: Invite" hand "$PID_B" click 20 "Invite"
  hand "$PID_B" shot "$OUT/B-4-invite.png"
  printf '' | pbcopy
  # The blue button below the picture.
  must "B: copy the link" hand "$PID_B" tap 50 94
  sleep 1
  LINK="$(pbpaste)"
  [[ "$LINK" == https://ghalbol.com/connect/* ]] && good "B: the link is on the clipboard" || stop "B: clipboard has \"$LINK\""

  must "A: Join" hand "$PID_A" click 20 "Join"
  must "A: field for the link" hand "$PID_A" click 10 "Invitation link"
  hand "$PID_A" type "$LINK"
  hand "$PID_A" shot "$OUT/A-4-join.png"
  # The button "Join" below; the eyes miss so short a word in white.
  must "A: join" hand "$PID_A" tap 50 94
  hand "$PID_A" wait 20 "Message" >/dev/null 2>&1 || hand "$PID_A" click 20 "Tap to open chat" >/dev/null 2>&1
  must "A: chat with B" hand "$PID_A" click 20 "Message"
  hand "$PID_A" type "Hello from a Mac"
  hand "$PID_A" return
  hand "$PID_B" click 5 "Chats" >/dev/null 2>&1 || hand "$PID_B" click 5 "Back" >/dev/null 2>&1
  must "B: the message is there" hand "$PID_B" click 60 "Hello from a Mac"
  must "B: chat with A" hand "$PID_B" click 20 "Message"
  hand "$PID_B" type "And hello back"
  hand "$PID_B" return
  must "A: the answer is there" hand "$PID_A" wait 60 "And hello back"
  sleep 3
  hand "$PID_A" shot "$OUT/A-5-chat.png"
  hand "$PID_B" shot "$OUT/B-5-chat.png"
  hand screen shot "$OUT/screen.png"

  # A sends a file: the paper clip, then the file window of macOS, where "/" asks for a path.
  echo "a file from a Mac" >/tmp/from-a-mac.txt
  hand "$PID_A" tap 54.9 96.3
  sleep 2
  hand screen shot "$OUT/file-1-window.png"
  hand "$PID_A" type "/"
  sleep 1
  hand "$PID_A" type "tmp/from-a-mac.txt"
  sleep 2
  hand screen shot "$OUT/file-2-path.png"
  hand "$PID_A" return
  sleep 2
  hand screen shot "$OUT/file-3-chosen.png"
  hand "$PID_A" return
  sleep 3
  hand screen shot "$OUT/file-4-before.png"
  hand "$PID_A" tap 84.2 95.2
  should "B: the file is there" hand "$PID_B" wait 30 "from-a-mac"
  hand screen shot "$OUT/file-5-after.png"
  # A file window that is still open would block the rest.
  [[ $FAILED == 0 ]] || { hand "$PID_A" escape; hand "$PID_A" escape; }

  # The buttons of a video call hide after a while, and come back when the mouse moves.
  hang_up() {
    for _ in 1 2 3 4; do
      hand "$PID_A" click 1 "End call" 2>/dev/null && return
      hand "$PID_A" scroll 1
      hand "$PID_A" shot "$OUT/call-buttons.png"
    done
    return 1
  }

  # call <voice|video> <words in the menu>: A calls B
  call() {
    hand "$PID_A" tap 97.5 7.5
    hand "$PID_A" shot "$OUT/A-6-menu.png"
    should "$1 call: menu" hand "$PID_A" click 10 "$2" || return
    sleep 2
    hand screen shot "$OUT/call-$1-1-ringing.png"
    should "$1 call: B accepts" hand "$PID_B" click 30 "Accept" || return
    sleep 10
    hand screen shot "$OUT/call-$1-2-screen.png"
    hand "$PID_A" shot "$OUT/call-$1-3-A.png"
    hand "$PID_B" shot "$OUT/call-$1-4-B.png"
    # A video call keeps the screen on, and its end lets go of it.
    pmset -g assertions | grep "pid $PID_A(" | tee "$OUT/awake-$1.txt"
    [[ "$1" == voice ]] || should "video call: the screen stays on" grep -q 'UserIdleDisplaySleep.*Video call' "$OUT/awake-$1.txt"
    should "$1 call: A hangs up" hang_up
    sleep 4
    hand "$PID_A" shot "$OUT/call-$1-5-after.png"
    pmset -g assertions | grep "pid $PID_A(" | grep -q "Video call" && bad "$1 call: the screen stays on after it"
  }
  call voice "Voice call"
  call video "Video call"

  # What came from somebody else is marked as a download, also the copy that another program opens.
  should "B: open the file" hand "$PID_B" click 10 "Open"
  sleep 3
  hand screen shot "$OUT/file-6-opened.png"
  local copy
  copy="$(find "$OUT/home-B" -path '*from-a-mac*' -type f | head -1)"
  [[ -n "$copy" ]] && xattr -p com.apple.quarantine "$copy" >/dev/null 2>&1 &&
    good "B: the opened file is marked" || bad "B: the opened file is not marked: ${copy:-none}"
  killall TextEdit 2>/dev/null

  # A puts B into a category of their own, out of the chat's menu.
  hand "$PID_A" tap 97.5 7.5
  should "A: Categories in the menu" scroll_to "$PID_A" "Categories"
  should "A: name of a category" hand "$PID_A" click 10 "New category"
  hand "$PID_A" type "Family"
  hand "$PID_A" return
  sleep 2
  hand "$PID_A" shot "$OUT/category-1-page.png"
  hand "$PID_A" escape
  sleep 1
  # Above the chats its button is the last one, out of sight in so narrow a list.
  hand "$PID_A" click 10 "Contacts" >/dev/null 2>&1
  should "A: the category is above the contacts" hand "$PID_A" click 10 "Family"
  sleep 1
  hand "$PID_A" shot "$OUT/category-2-contacts.png"
  hand "$PID_A" click 10 "Chats" >/dev/null 2>&1

  # B blocks their own account for good, as after a theft. It is an account of this test only.
  hand "$PID_B" escape
  hand "$PID_B" click 10 "Settings" >/dev/null 2>&1
  should "B: Block a stolen account" scroll_to "$PID_B" "Block a stolen account"
  should "B: password for it" field "$PID_B" "Current password" "river lamp B"
  # The red button below.
  hand "$PID_B" tap 50 94
  should "B: blocked for good" hand "$PID_B" wait 30 "blocked for good"
  hand "$PID_B" shot "$OUT/block-1-B.png"
  hand "$PID_A" click 5 "And hello back" >/dev/null 2>&1
  should "A: is told that B is blocked" hand "$PID_A" wait 90 "private key. Do not trust"
  hand "$PID_A" shot "$OUT/block-2-A.png"

  # B ends. A link from outside comes to A, and after a new start the Keychain opens A's account.
  kill "$PID_B"; wait "$PID_B" 2>/dev/null
  hand "$PID_A" click 10 "Settings" >/dev/null
  should "open a ghalbol:// link" open -a "$APP" "ghalbol://${LINK#https://ghalbol.com/}"
  sleep 4
  hand screen shot "$OUT/link.png"
  kill -0 "$PID_A" 2>/dev/null && good "A still runs" || bad "A has ended"
  kill "$PID_A"; sleep 3
  kill -9 "$PID_A" 2>/dev/null && bad "A does not end when it is asked to"
  wait "$PID_A" 2>/dev/null
}
[[ "${3:-}" == alone ]] || two_people

# As a person starts it: by macOS itself and with this Mac's own home folder and Keychain. Only so
# can macOS ask about notices, and only so is there a Keychain that opens the app the next time.
INSTALLED="/Applications/$(basename "$APP")"
rm -rf "$INSTALLED"
ditto "$APP" "$INSTALLED"
opened() {
  open -n "$INSTALLED" --stdout "$OUT/app-C.log" --stderr "$OUT/app-C.log"
  sleep 4
  PID_C="$(pgrep -nf "$INSTALLED/Contents/MacOS/")"
  PIDS+=("$PID_C")
}
opened
if codesign -d --entitlements - "$INSTALLED" 2>/dev/null | grep -q app-sandbox; then
  [[ -d "$HOME/Library/Containers/com.ghalbol.debug/Data" ]] && good "C: runs in the sandbox" || bad "C: no sandbox"
fi
account C "$PID_C"
sleep 3
hand screen shot "$OUT/C-1-questions.png"
# macOS asks about the local network: "Allow". A question about notices may follow.
hand screen tap 55.7 44
sleep 2
hand screen shot "$OUT/C-1-questions-2.png"
hand "$PID_C" click 10 "Settings" >/dev/null
in_settings() { scroll_to "$PID_C" "$1"; }
# One of the Mac's own sounds, for calls and for messages.
for page in "Ringtone" "Message sound"; do
  in_settings "$page"
  sleep 2
  hand "$PID_C" shot "$OUT/C-2-${page// /-}.png"
  should "C: $page" hand "$PID_C" click 10 "Blow"
  sleep 3
  hand "$PID_C" shot "$OUT/C-2-${page// /-}-chosen.png"
  hand "$PID_C" escape
  sleep 1
done
KEPT="$(find "$HOME/Library" -path '*sounds/chosen.json' 2>/dev/null | head -1)"
[[ "$(grep -o "Blow.aiff" "$KEPT" 2>/dev/null | wc -l)" -eq 2 ]] && good "C: both sounds are kept" ||
  bad "C: chosen sounds are $(cat "$KEPT" 2>/dev/null)"
xattr -p com.apple.quarantine "$KEPT" >/dev/null 2>&1 && good "C: files it writes are marked" ||
  bad "C: files it writes are not marked"
hand "$PID_C" scroll 80
in_settings "Write to us" && sleep 2
hand "$PID_C" shot "$OUT/C-2-write-to-us.png"
hand "$PID_C" escape
sleep 1
hand "$PID_C" scroll 80
in_settings "When to ask for the password"
hand "$PID_C" shot "$OUT/C-2-settings.png"
should "C: don't ask" hand "$PID_C" click 10 "Don't ask on this device"
sleep 2
hand screen shot "$OUT/C-3-ask.png"
kill "$PID_C"; sleep 3
opened
should "C again: chats without the password" hand "$PID_C" wait 40 "New chat"
hand screen shot "$OUT/C-4-again.png"

# Is there a ringtone of the Mac's own that an app may read?
find /System/Library -path '*Ringtones*' -name '*.m4r' 2>/dev/null | head -5

logs
exit $FAILED
