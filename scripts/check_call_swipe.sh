#!/usr/bin/env bash
# Tap and swipe on the call page (patches/makepad/GhalbolCallSwipe.java). Needs a JDK only.
set -euo pipefail
JAVA="$(cd "$(dirname "$0")/../patches/makepad" && pwd)"
OUT="$(mktemp -d)"
trap 'rm -rf "$OUT"' EXIT
javac -d "$OUT" "$JAVA/GhalbolCallSwipe.java" "$JAVA/tests/GhalbolCallSwipeTest.java"
java -cp "$OUT" dev.makepad.android.GhalbolCallSwipeTest
echo "tap and swipe on the call page: OK"
