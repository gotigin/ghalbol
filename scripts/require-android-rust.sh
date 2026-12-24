#!/usr/bin/env bash
# Refuse a Rust compiler that is too old for the Android app.
#
# Do not lower MIN. A C function that returns `bool` leaves the upper bits of the ARM register
# undefined. Rust 1.97.0 compared the whole register, so the "no" of JNI's ExceptionCheck could read
# as "yes": every call to Android then failed, and the app started without its data folder. Rust
# 1.100.1 looks at the lowest bit only (compared in both libmakepad.so files, and on Android 16 in
# the emulator). The versions between them were not tried.
#
# Usage: scripts/require-android-rust.sh [command before `rustc`…], e.g. `rustup run stable`.
set -euo pipefail
MIN="1.100.1"
version="$("$@" rustc --version)"
have="$(awk '{print $2}' <<<"$version")"
if [[ "$(printf '%s\n' "$MIN" "${have%%-*}" | sort -V | head -1)" != "$MIN" ]]; then
  echo "The Android app needs Rust $MIN or newer, this is $version." >&2
  echo "  rustup update stable" >&2
  exit 1
fi
