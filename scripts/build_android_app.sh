#!/usr/bin/env bash
# Android install+run. **Default is DEBUG** (apps/ghalbol/env/development.env → the local dev
# stack, scripts/dev-servers.sh). Production (*.ghalbol.com) is opt-in via --release only.
# Dev = local, release = production: a development build is installed as its own app —
# package com.ghalbol.debug, label "GhalBol Dev" — so it never replaces com.ghalbol.
#
#   ./scripts/build_android_app.sh           # debug   → development.env
#   ./scripts/build_android_app.sh --debug   # same
#   ./scripts/build_android_app.sh --release # release → production.env
#   ./scripts/build_android_app.sh --aab     # Play App Bundle (release → production.env)
#
# apps/ghalbol/build.rs bakes the env file named by GHALBOL_ENV. This script sets it from the
# flag unless the caller already exported it (cargo ghalbol-android-dev exports development).
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
REV="1f60033ed3b1158cb7bf93accf1c91e0166c9373"
# cargo-makepad defaults to CARGO_MANIFEST_DIR (baked at install time). Always
# pass --sdk-path so a path-install from another machine cannot poison the NDK.
# Prefer a cache dir we own (some machines have a root-owned ~/.makepad).
SDK_DIR="${GHALBOL_MAKEPAD_ANDROID_SDK:-$HOME/.cache/ghalbol/makepad-android_33_linux_x64}"
NDK_DIR="$SDK_DIR/ndk/28.2.13676358"
MODE="run"
EXTRA=( )
case "${1:-}" in
  ""|--debug)
    MODE="run"
    EXTRA=( )
    ;;
  --release)
    MODE="run"
    EXTRA=(--release)
    ;;
  --aab|--apk)
    MODE="build-aab"
    EXTRA=(--release)
    if [[ "${1}" == "--apk" ]]; then
      MODE="build"
    fi
    ;;
  *)
    echo "usage: $0 [--debug|--release|--aab]" >&2
    exit 1
    ;;
esac
if [[ -z "${GHALBOL_ENV:-}" ]]; then
  if [[ "${#EXTRA[@]}" -eq 0 ]]; then
    export GHALBOL_ENV=development
  else
    export GHALBOL_ENV=production
  fi
fi
ENV_FILE="$ROOT/apps/ghalbol/env/${GHALBOL_ENV}.env"
if [[ ! -f "$ENV_FILE" ]]; then
  echo "Missing Android env file: $ENV_FILE (GHALBOL_ENV=${GHALBOL_ENV})" >&2
  exit 1
fi

# cargo-makepad always compiles with `rustup run stable`.
"$ROOT/scripts/require-android-rust.sh" rustup run stable

# Soft Back → moveTaskToBack, cold-start compile cover, mouse-back / MSDF patches.
MAKEPAD_SRC="$(ls -d "${CARGO_HOME:-$HOME/.cargo}"/git/checkouts/makepad-*/"${REV:0:7}" 2>/dev/null | head -1 || true)"
if [[ -z "$MAKEPAD_SRC" ]]; then
  cargo fetch
  MAKEPAD_SRC="$(ls -d "${CARGO_HOME:-$HOME/.cargo}"/git/checkouts/makepad-*/"${REV:0:7}" | head -1)"
fi
"$ROOT/scripts/apply-android-ux-bridge.sh"

# Cargo does not look for changes in a git dependency, so after a changed patch it would link the
# Makepad parts it compiled before the change. Everything compiled goes when the source differs.
MAKEPAD_STAMP="$ROOT/target/android/.makepad-source"
MAKEPAD_NOW="$(cd "$MAKEPAD_SRC" && {
  git rev-parse HEAD
  git diff HEAD
  git ls-files --others -z | sort -z | xargs -0 -r sha256sum
} | sha256sum)"
if [[ "$(cat "$MAKEPAD_STAMP" 2>/dev/null)" != "$MAKEPAD_NOW" ]]; then
  echo "Makepad's source has changed: compiling everything again." >&2
  rm -rf "$ROOT/target/android"
  mkdir -p "$ROOT/target/android"
  printf '%s\n' "$MAKEPAD_NOW" >"$MAKEPAD_STAMP"
fi

# cargo-makepad knows the Java files it compiles by name, so a tool installed before the step above
# leaves ours out without a word: no ringing, no restart notice, no fingerprint. Build our own from
# the patched source; the one in ~/.cargo/bin may serve other projects.
TOOL_DIR="$ROOT/target/cargo-makepad"
if [[ ! -x "$TOOL_DIR/bin/cargo-makepad" ]] \
  || [[ "$MAKEPAD_SRC/tools/cargo_makepad/src/android/compile.rs" -nt "$TOOL_DIR/bin/cargo-makepad" ]] \
  || [[ "$MAKEPAD_SRC/tools/cargo_makepad/src/android/sdk.rs" -nt "$TOOL_DIR/bin/cargo-makepad" ]] \
  || [[ "$MAKEPAD_SRC/tools/cargo_makepad/src/font_assets.rs" -nt "$TOOL_DIR/bin/cargo-makepad" ]]; then
  # From scratch: cargo does not look for changes in sources under ~/.cargo.
  rm -rf "$TOOL_DIR/target"
  CARGO_TARGET_DIR="$TOOL_DIR/target" cargo install --force --locked \
    --path "$MAKEPAD_SRC/tools/cargo_makepad" --root "$TOOL_DIR"
fi
export PATH="$TOOL_DIR/bin:$PATH"

# Stripped (default) NDK lacks cmake toolchain files; aws-lc-sys needs --full-ndk.
if [[ ! -f "$NDK_DIR/source.properties" || ! -f "$NDK_DIR/build/cmake/android.toolchain.cmake" ]]; then
  echo "Makepad full Android NDK missing under $SDK_DIR — running install-toolchain --full-ndk (once)." >&2
  mkdir -p "$(dirname "$SDK_DIR")"
  rm -rf "$SDK_DIR/ndk"
  cargo makepad android --sdk-path="$SDK_DIR" install-toolchain --full-ndk
fi

# The compile SDK named in the patched sdk.rs; an SDK folder installed earlier has an older one.
PLATFORM="$(sed -n 's/^    platform: "\(.*\)",$/\1/p' "$MAKEPAD_SRC/tools/cargo_makepad/src/android/sdk.rs" | head -1)"
if [[ ! -f "$SDK_DIR/platforms/$PLATFORM/android.jar" ]]; then
  PLATFORM_URL="$(sed -n 's/^    platform_dl: "\(.*\)",$/\1/p' "$MAKEPAD_SRC/tools/cargo_makepad/src/android/sdk.rs" | head -1)"
  echo "Fetching $PLATFORM (once)…" >&2
  PLATFORM_TMP="$(mktemp -d)"
  curl -fsSL "$PLATFORM_URL" -o "$PLATFORM_TMP/platform.zip"
  unzip -q "$PLATFORM_TMP/platform.zip" "$PLATFORM/android.jar" -d "$PLATFORM_TMP"
  mkdir -p "$SDK_DIR/platforms/$PLATFORM"
  mv "$PLATFORM_TMP/$PLATFORM/android.jar" "$SDK_DIR/platforms/$PLATFORM/android.jar"
  rm -rf "$PLATFORM_TMP"
fi

# Do NOT source android-ndk-env.sh here — it points CC_* / AR_* at Studio's NDK and
# fights cargo-makepad's ANDROID_NDK_ROOT / clang (breaks aws-lc-sys cmake).
unset ANDROID_NDK_HOME ANDROID_NDK_ROOT ANDROID_NDK_TOOLCHAIN_BIN ANDROID_NDK_HOST_TAG || true
unset CC_aarch64_linux_android CXX_aarch64_linux_android \
  CC_armv7_linux_androideabi CXX_armv7_linux_androideabi \
  CC_i686_linux_android CXX_i686_linux_android \
  CC_x86_64_linux_android CXX_x86_64_linux_android \
  AR_aarch64_linux_android AR_armv7_linux_androideabi \
  AR_i686_linux_android AR_x86_64_linux_android \
  RANLIB_aarch64_linux_android RANLIB_armv7_linux_androideabi \
  RANLIB_i686_linux_android RANLIB_x86_64_linux_android \
  CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER \
  CARGO_TARGET_ARMV7_LINUX_ANDROIDEABI_LINKER \
  CARGO_TARGET_I686_LINUX_ANDROID_LINKER \
  CARGO_TARGET_X86_64_LINUX_ANDROID_LINKER \
  CARGO_TARGET_AARCH64_LINUX_ANDROID_AR \
  CARGO_TARGET_ARMV7_LINUX_ANDROIDEABI_AR \
  CARGO_TARGET_I686_LINUX_ANDROID_AR \
  CARGO_TARGET_X86_64_LINUX_ANDROID_AR || true

cd "$ROOT"
if [[ "$GHALBOL_ENV" == "production" ]]; then
  cargo run -q --manifest-path "$ROOT/Cargo.toml" -p third-party-licences -- --check
fi
# Agent shells may set CARGO_TARGET_DIR to a sandbox cache; keep the repo target/.
unset CARGO_TARGET_DIR || true

echo "Android build: ${EXTRA[*]:-debug} · env=$GHALBOL_ENV (apps/ghalbol/env/$GHALBOL_ENV.env)." >&2
# A development APK is a separate app (package + label); production keeps the Cargo.toml
# packager identity com.ghalbol / "GhalBol".
ID_ARGS=()
if [[ "$GHALBOL_ENV" == "development" ]]; then
  ID_ARGS=(--package-name=com.ghalbol.debug "--app-label=GhalBol Dev")
  echo "Development APK: package com.ghalbol.debug, label \"GhalBol Dev\" — talks only to the local dev stack (scripts/dev-servers.sh up)." >&2
else
  echo "Production APK: package com.ghalbol — production endpoints (*.ghalbol.com) only." >&2
fi

# Default mode is install+run. If nothing is plugged in, build the APK only —
# do not fail the whole script after a successful compile.
ADB_BIN="$SDK_DIR/platform-tools/adb"
if [[ "$MODE" == "run" ]]; then
  has_device=0
  if [[ -x "$ADB_BIN" ]] && "$ADB_BIN" devices 2>/dev/null | awk 'NR>1 && $2=="device" { found=1 } END { exit !found }'; then
    has_device=1
  fi
  if [[ "$has_device" -eq 0 ]]; then
    echo "No Android device/emulator connected — building APK only (skipping adb install)." >&2
    MODE="build"
  fi
fi

# The fonts go into the package packed (tools/font-pack): the same fonts, about 7 MB less to download.
export MAKEPAD_PACKED_FONTS="$ROOT/target/packed-fonts"
cargo run --release -q -p ghalbol_font_pack -- "$MAKEPAD_PACKED_FONTS" \
  "makepad_widgets=$MAKEPAD_SRC/widgets" "ghalbol_app=$ROOT/apps/ghalbol"

export RUSTFLAGS="${RUSTFLAGS:--D warnings}"

# Play upload key. Defaults match sibling Gotigin apps: $HOME/ghalbol-release.jks
# plus a one-line ${keystore}.password (mode 600). Never print the password.
# Debug installs stay debug-signed. Missing keystore still builds, and Play will reject it.
SIGN_ARGS=()
if [[ "$GHALBOL_ENV" == "production" && ( "$MODE" == "build" || "$MODE" == "build-aab" ) ]]; then
  ks="${GHALBOL_ANDROID_KEYSTORE:-$HOME/ghalbol-release.jks}"
  if [[ -f "$ks" ]]; then
    if [[ -n "${GHALBOL_ANDROID_KEYSTORE_PASS:-}" ]]; then
      export MAKEPAD_KEYSTORE_PASS="$GHALBOL_ANDROID_KEYSTORE_PASS"
    elif [[ -f "${ks}.password" ]]; then
      MAKEPAD_KEYSTORE_PASS="$(awk 'NR==1{sub(/\r$/,""); print; exit}' "${ks}.password")"
      export MAKEPAD_KEYSTORE_PASS
    else
      echo "Release keystore at $ks has no password." >&2
      echo "  put it in ${ks}.password (mode 600) or set GHALBOL_ANDROID_KEYSTORE_PASS" >&2
      exit 1
    fi
    alias="${GHALBOL_ANDROID_KEY_ALIAS:-}"
    if [[ -z "$alias" && -f "${ks}.makepad" ]]; then
      alias="$(sed -n 's/^[[:space:]]*alias[[:space:]]*=[[:space:]]*"\{0,1\}\([^"]*\)"\{0,1\}[[:space:]]*$/\1/p' "${ks}.makepad" | head -1)"
    fi
    if [[ -z "$alias" ]] && command -v keytool >/dev/null; then
      # A keystore with one key says its name itself.
      alias="$(LC_ALL=C keytool -list -keystore "$ks" -storepass:env MAKEPAD_KEYSTORE_PASS 2>/dev/null \
        | sed -n 's/^\(.*\), [^,]*, [^,]*, PrivateKeyEntry, *$/\1/p')" \
        || { echo "The password does not open $ks." >&2; exit 1; }
      if [[ "$alias" == *$'\n'* ]]; then
        echo "$ks holds several keys: set GHALBOL_ANDROID_KEY_ALIAS." >&2
        exit 1
      fi
    fi
    alias="${alias:-upload}"
    SIGN_ARGS=(--keystore="$ks" --keystore-key-alias="$alias")
    echo "Play signing: $ks alias=$alias" >&2
  else
    echo "NOTE: no release keystore at $ks — this package is debug-signed. Play rejects it." >&2
    echo "      Create $ks and ${ks}.password, or set GHALBOL_ANDROID_KEYSTORE." >&2
  fi
fi

# With an id, Google Play finds the function names that belong to a crash report.
if [[ "${#EXTRA[@]}" -gt 0 ]]; then
  RUSTFLAGS+=" -C link-arg=-Wl,--build-id=sha1"
fi

# GHALBOL_ANDROID_ABIS=armv7 or aarch64,armv7,x86_64 for other processors; the store has aarch64 alone.
ABIS="${GHALBOL_ANDROID_ABIS:-aarch64}"
# The function names for Google Play: the whole library, one per processor. They travel in the bundle,
# where Play finds them by itself, and go to no device. The zip is for a second upload by hand.
SYMBOL_FILES=()
if [[ "$MODE" == "build-aab" ]]; then
  for abi in ${ABIS//,/ }; do
    case "$abi" in
      aarch64) triple=aarch64-linux-android folder=arm64-v8a ;;
      armv7) triple=armv7-linux-androideabi folder=armeabi-v7a ;;
      x86_64) triple=x86_64-linux-android folder=x86_64 ;;
      *) echo "error: no folder for the symbols of $abi" >&2; exit 1 ;;
    esac
    SYMBOL_FILES+=("$folder/libmakepad.so.sym:$ROOT/target/android/$triple/release/libghalbol_app.so")
  done
  GHALBOL_BUNDLE_METADATA="$(printf 'com.android.tools.build.debugsymbols/%s\n' "${SYMBOL_FILES[@]}")"
  export GHALBOL_BUNDLE_METADATA
fi
# cargo-makepad reads its own options, the signing ones too, only before the command.
cargo makepad android --sdk-path="$SDK_DIR" --abi="$ABIS" "${ID_ARGS[@]}" "${SIGN_ARGS[@]}" "$MODE" -p ghalbol_app "${EXTRA[@]}"
if [[ "$MODE" == "build" || "$MODE" == "build-aab" ]]; then
  echo "Finished. Artifacts under target/makepad-android-apk/."
fi

if [[ "$MODE" == "build-aab" ]]; then
  SYMBOLS="$(mktemp -d)"
  trap 'rm -rf "$SYMBOLS"' EXIT
  for file in "${SYMBOL_FILES[@]}"; do
    mkdir "$SYMBOLS/${file%%/*}"
    cp "${file#*:}" "$SYMBOLS/${file%%/*}/libmakepad.so"
  done
  rm -f "$ROOT/target/native-debug-symbols.zip"
  (cd "$SYMBOLS" && zip -qr "$ROOT/target/native-debug-symbols.zip" .)
  echo "Function names for Google Play: in the bundle, and in target/native-debug-symbols.zip."
fi
