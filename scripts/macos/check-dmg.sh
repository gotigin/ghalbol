#!/usr/bin/env bash
# Opens the .dmg as a person would, looks at what is in it, and starts the app with an empty home
# folder up to its first page. It makes no account, so nothing reaches the live servers but the
# app's own first look at the network.
#
#   scripts/macos/check-dmg.sh dist/ghalbol-macos.dmg <out>
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
mkdir -p "$2"
OUT="$(cd "$2" && pwd)"
swiftc -O -o "$OUT/hand" "$ROOT/scripts/macos/hand.swift"
PLACE="$(mktemp -d)"
PID=
hdiutil attach -nobrowse -readonly -mountpoint "$PLACE" "$1"
trap '[[ -z "$PID" ]] || kill "$PID" 2>/dev/null || true; hdiutil detach "$PLACE" -force' EXIT
[[ -L "$PLACE/Applications" ]]
cp -R "$PLACE/GhalBol.app" "$OUT/"
APP="$OUT/GhalBol.app"
codesign --verify --strict --deep --verbose=2 "$APP"
echo "processors: $(lipo -archs "$APP/Contents/MacOS/ghalbol-app"), size: $(du -sh "$APP" | cut -f1)"
mkdir -p "$OUT/home"
HOME="$OUT/home" "$APP/Contents/MacOS/ghalbol-app" >"$OUT/app.log" 2>&1 &
PID=$!
"$OUT/hand" "$PID" wait 60 "Start with a new account"
"$OUT/hand" "$PID" shot "$OUT/package.png"
