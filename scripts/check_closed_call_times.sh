#!/usr/bin/env bash
# When a closed account rings on Android (patches/makepad/GhalbolClosedCallTimes.java). Needs a JDK only.
set -euo pipefail
JAVA="$(cd "$(dirname "$0")/../patches/makepad" && pwd)"
OUT="$(mktemp -d)"
trap 'rm -rf "$OUT"' EXIT
javac -d "$OUT" "$JAVA/GhalbolClosedCallTimes.java" "$JAVA/tests/GhalbolClosedCallTimesTest.java"
java -cp "$OUT" dev.makepad.android.GhalbolClosedCallTimesTest
echo "ringing of a closed account: OK"
