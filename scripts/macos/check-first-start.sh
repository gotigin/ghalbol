#!/usr/bin/env bash
# Starts a DEVELOPMENT build many times as if it had never run on this Mac, and looks whether the
# first page is drawn whole. Once (2026-12-31) its words were there without the fields and buttons.
#
#   scripts/macos/check-first-start.sh "dist/macos/GhalBol Dev.app" <out> [times]
set -uo pipefail
APP="$(cd "$1" && pwd)"
mkdir -p "$2"
OUT="$(cd "$2" && pwd)"
ID="$(plutil -extract CFBundleIdentifier raw "$APP/Contents/Info.plist")"
[[ "$ID" == com.ghalbol.debug ]] || { echo "only for a development build" >&2; exit 1; }
HAND="$OUT/hand"
[[ -x "$HAND" ]] || swiftc -O -o "$HAND" "$(dirname "$0")/hand.swift" || exit 1
FAILED=0
PID=
trap '[[ -z "$PID" ]] || kill -9 "$PID" 2>/dev/null' EXIT

for n in $(seq 1 "${3:-36}"); do
  PLACE="$(mktemp -d)"
  LOG="$OUT/first-$n.log"
  ditto "$APP" "$PLACE/GhalBol Dev.app"
  mkdir "$PLACE/home"
  SECONDS=0
  if ((n % 6 == 1)); then
    how=new
    # What Metal has kept for this app: without it every shape is prepared again.
    rm -rf "$(getconf DARWIN_USER_CACHE_DIR)$ID"
    HOME="$PLACE/home" MAKEPAD_TRACE=gpu.hole "$PLACE/GhalBol Dev.app/Contents/MacOS/ghalbol-app" >"$LOG" 2>&1 &
    PID=$!
  else
    # As when the fault was seen: started by macOS, from another place than the copy before it,
    # with what Metal kept from that copy, which was killed.
    how=moved
    open -n "$PLACE/GhalBol Dev.app" --env HOME="$PLACE/home" --env MAKEPAD_TRACE=gpu.hole --stdout "$LOG" --stderr "$LOG"
    for _ in 1 2 3 4 5 6 7 8 9 10; do
      PID="$(pgrep -nf "$PLACE/GhalBol Dev.app/Contents/MacOS/")" && break
      sleep 0.5
    done
  fi
  "$HAND" "$PID" wait 60 "Choose a password" >/dev/null 2>&1; words=$SECONDS
  if "$HAND" "$PID" wait 25 "Confirm new password" >/dev/null 2>&1; then
    echo "start $n ($how): words after $words s, whole after $SECONDS s"
    # Whole only because everything was drawn once more: the fault was there for a moment.
    ((SECONDS - words <= 4)) || { echo "  late"; grep "gpu.hole" "$LOG" | cut -c1-300 | tail -5; }
  else
    FAILED=1
    echo "start $n ($how): FAILED, words after $words s, still not whole after $SECONDS s"
    "$HAND" "$PID" shot "$OUT/first-$n.png"
    # Does it only need to be drawn once more?
    "$HAND" "$PID" scroll 3
    "$HAND" "$PID" wait 5 "Confirm new password" >/dev/null 2>&1 && echo "  whole after the mouse moved"
    grep -E "Metal|panicked|rror|gpu.hole" "$LOG" | cut -c1-400 | head -8
    log show --last 1m --style compact --predicate 'process == "MTLCompilerService" OR (processID == '"$PID"' AND subsystem CONTAINS "metal")' 2>/dev/null | cut -c1-250 | tail -15
  fi
  kill -9 "$PID" 2>/dev/null; wait "$PID" 2>/dev/null
  PID=
  rm -rf "$PLACE"
done
exit $FAILED
