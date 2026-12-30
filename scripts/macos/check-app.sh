#!/usr/bin/env bash
# Starts a DEVELOPMENT build of GhalBol on a test Mac and uses it as a person would: two accounts,
# a second start, an invitation, messages both ways, calls, and a link from outside. It clicks on
# what it reads in pictures of the windows, and leaves those pictures and the logs in <out>.
#
#   scripts/macos/check-app.sh "dist/macos/GhalBol Dev.app" <out>
#
# Everything stays on this Mac: the app talks to the servers that this script starts. Each account
# has a home folder of its own under <out>. Written for the bash 3.2 that macOS has.
set -uo pipefail
ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
source "$ROOT/scripts/cargo-target-dir.sh"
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
stop() { bad "$*"; "$HAND" screen shot "$OUT/end.png"; exit 1; }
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
  HOME="$OUT/home-$1" GHALBOL_LOOK="$2" "$BIN" >"$OUT/app-$1.log" 2>&1 &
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

account() { # <name> <pid>
  must "$1: first screen" hand "$2" wait 60 "Start with a new account"
  hand "$2" shot "$OUT/$1-1-start.png"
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

start A light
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
hand "$PID_B" click 10 "Copy invitation link" >/dev/null 2>&1 || must "B: copy the link" hand "$PID_B" click 10 "Copy link"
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
  should "$1 call: A hangs up" hand "$PID_A" click 10 "End call"
  sleep 4
  hand "$PID_A" shot "$OUT/call-$1-5-after.png"
}
call voice "Voice call"
call video "Video call"

# B ends. A link from outside comes to A, and after a new start the Keychain opens A's account.
kill "$PID_B"; wait "$PID_B" 2>/dev/null
hand "$PID_A" click 10 "Settings" >/dev/null
should "open a ghalbol:// link" open -a "$APP" "ghalbol://${LINK#https://ghalbol.com/}"
sleep 4
hand screen shot "$OUT/link.png"
kill -0 "$PID_A" 2>/dev/null && good "A still runs" || bad "A has ended"
kill "$PID_A"; wait "$PID_A" 2>/dev/null
start A light
should "A again: chats without the password" hand "$PID_A" wait 40 "New chat"
hand "$PID_A" shot "$OUT/A-7-again.png"

grep -hE "notice|device key|Storage|audio|panicked" "$OUT"/app-?.log | sort | uniq -c | sort -rn | head -40
exit $FAILED
