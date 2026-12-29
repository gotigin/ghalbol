#!/usr/bin/env bash
# What a tap on several notices opens (patches/makepad/GhalbolNoticeBundle.java). Needs a JDK only.
set -euo pipefail
JAVA="$(cd "$(dirname "$0")/../patches/makepad" && pwd)"
OUT="$(mktemp -d)"
trap 'rm -rf "$OUT"' EXIT
javac -d "$OUT" "$JAVA/GhalbolNoticeBundle.java" "$JAVA/tests/GhalbolNoticeBundleTest.java"
java -cp "$OUT" dev.makepad.android.GhalbolNoticeBundleTest
echo "a tap on several notices: OK"
