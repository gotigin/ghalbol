#!/usr/bin/env bash
# Cross-build a static libopus.a for x86_64-pc-windows-gnu (mingw).
#
# audiopus_sys probes host pkg-config for Opus. On a Linux pack host that
# finds the Linux libopus and the Windows link then fails with `-lopus`.
# Same pattern as Android: build Opus ourselves and point audiopus_sys at
# the prebuilt static lib via LIBOPUS_LIB_DIR / LIBOPUS_STATIC / LIBOPUS_NO_PKG.
#
# Output: build/windows-opus/x86_64-pc-windows-gnu/lib/libopus.a
set -euo pipefail

trap '[ -t 1 ] && printf "\033[0m"' EXIT

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
WORKSPACE_DIR="$(dirname "$SCRIPT_DIR")"
OPUS_VERSION="${OPUS_VERSION:-1.5.2}"
OUT_DIR="$WORKSPACE_DIR/build/windows-opus"
SRC_DIR="$OUT_DIR/src"
TARBALL="$SRC_DIR/opus-$OPUS_VERSION.tar.gz"
OPUS_SRC="$SRC_DIR/opus-$OPUS_VERSION"
PREFIX="$OUT_DIR/x86_64-pc-windows-gnu"
LIB="$PREFIX/lib/libopus.a"

if [[ -f "$LIB" ]]; then
  echo "$LIB"
  exit 0
fi

for tool in cmake x86_64-w64-mingw32-gcc; do
  command -v "$tool" >/dev/null 2>&1 || { echo "ERROR: $tool not found." >&2; exit 1; }
done
GENERATOR=()
if command -v ninja >/dev/null 2>&1; then
  GENERATOR=(-G Ninja)
fi

mkdir -p "$SRC_DIR"

# Reuse the Android Opus tarball/tree when it is already on disk.
ANDROID_SRC="$WORKSPACE_DIR/build/android-opus/src"
if [[ ! -d "$OPUS_SRC" && -d "$ANDROID_SRC/opus-$OPUS_VERSION" ]]; then
  mkdir -p "$SRC_DIR"
  cp -a "$ANDROID_SRC/opus-$OPUS_VERSION" "$OPUS_SRC"
fi
if [[ ! -f "$TARBALL" && -f "$ANDROID_SRC/opus-$OPUS_VERSION.tar.gz" ]]; then
  cp -f "$ANDROID_SRC/opus-$OPUS_VERSION.tar.gz" "$TARBALL"
fi

if [[ ! -d "$OPUS_SRC" ]]; then
  if [[ ! -f "$TARBALL" ]]; then
    echo "==> Downloading Opus $OPUS_VERSION"
    URL="https://github.com/xiph/opus/releases/download/v$OPUS_VERSION/opus-$OPUS_VERSION.tar.gz"
    download_ok=0
    if command -v curl >/dev/null 2>&1; then
      for attempt in 1 2 3 4 5; do
        if curl -fL --http1.1 --retry 3 --retry-delay 2 --retry-all-errors \
          "$URL" -o "$TARBALL"; then
          download_ok=1
          break
        fi
        echo "WARN: Opus download attempt $attempt failed; retrying…" >&2
        rm -f "$TARBALL"
        sleep "$attempt"
      done
    elif command -v wget >/dev/null 2>&1; then
      if wget -O "$TARBALL" "$URL"; then
        download_ok=1
      fi
    fi
    if [[ "$download_ok" -ne 1 ]]; then
      echo "ERROR: failed to download Opus from $URL" >&2
      exit 1
    fi
  fi
  echo "==> Extracting Opus $OPUS_VERSION"
  tar --no-same-owner -xzf "$TARBALL" -C "$SRC_DIR"
fi

BUILD="$OUT_DIR/build/x86_64-pc-windows-gnu"
echo "==> CMake configure Opus (static, mingw x86_64)"
rm -rf "$BUILD"
cmake "${GENERATOR[@]}" \
  -DCMAKE_SYSTEM_NAME=Windows \
  -DCMAKE_SYSTEM_PROCESSOR=x86_64 \
  -DCMAKE_C_COMPILER=x86_64-w64-mingw32-gcc \
  -DCMAKE_CXX_COMPILER=x86_64-w64-mingw32-g++ \
  -DCMAKE_RC_COMPILER=x86_64-w64-mingw32-windres \
  -DCMAKE_BUILD_TYPE=Release \
  -DBUILD_SHARED_LIBS=OFF \
  -DOPUS_BUILD_SHARED_LIBRARY=OFF \
  -DCMAKE_INSTALL_PREFIX="$PREFIX" \
  -DOPUS_BUILD_PROGRAMS=OFF \
  -DOPUS_BUILD_TESTING=OFF \
  -S "$OPUS_SRC" -B "$BUILD"
cmake --build "$BUILD" --target install --config Release
if [[ ! -f "$LIB" ]]; then
  echo "ERROR: missing $LIB after build." >&2
  exit 1
fi
echo "==> OK: $LIB"
echo "$LIB"
