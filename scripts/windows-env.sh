#!/usr/bin/env bash
set -euo pipefail
# Ghal Bol Windows cross-compile helpers.
# Resource staging (MAKEPAD_PACKAGE_DIR layout) lives in desktop-resources.sh.

windows_default_target() {
  echo "x86_64-pc-windows-gnu"
}

windows_ensure_toolchain() {
  local target
  target="$(windows_default_target)"
  if ! rustup target list --installed 2>/dev/null | grep -qx "$target"; then
    echo "Installing Rust target $target …"
    rustup target add "$target"
  fi
  if ! command -v x86_64-w64-mingw32-gcc >/dev/null 2>&1; then
    echo "Missing x86_64-w64-mingw32-gcc (Arch: pacman -S mingw-w64-gcc)" >&2
    return 1
  fi
  export CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER="${CC_x86_64_pc_windows_gnu:-x86_64-w64-mingw32-gcc}"
  export CC_x86_64_pc_windows_gnu="${CC_x86_64_pc_windows_gnu:-x86_64-w64-mingw32-gcc}"
  export CXX_x86_64_pc_windows_gnu="${CXX_x86_64_pc_windows_gnu:-x86_64-w64-mingw32-g++}"
  export WINDRES="${WINDRES:-x86_64-w64-mingw32-windres}"
  # WACK binary analyzer: ASLR + high-entropy ASLR + DEP.
  local pe="-C link-arg=-Wl,--dynamicbase -C link-arg=-Wl,--high-entropy-va -C link-arg=-Wl,--nxcompat"
  case " ${RUSTFLAGS:-} " in
    *" --high-entropy-va "*|*" -Wl,--high-entropy-va "*) ;;
    *) export RUSTFLAGS="${RUSTFLAGS:+$RUSTFLAGS }$pe" ;;
  esac
  windows_ensure_opus
  echo "Windows cross: target=$target linker=$CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER"
}

# Static Opus for the Windows exe (audiopus_sys must not pick up host libopus).
windows_ensure_opus() {
  local root="${GHALBOL_ROOT:-$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)}"
  local libdir="$root/build/windows-opus/x86_64-pc-windows-gnu/lib"
  if [[ ! -f "$libdir/libopus.a" ]]; then
    echo "Building static libopus.a for Windows x86_64…" >&2
    bash "$root/scripts/build_windows_opus.sh" >/dev/null
  fi
  if [[ ! -f "$libdir/libopus.a" ]]; then
    echo "Missing $libdir/libopus.a" >&2
    return 1
  fi
  export LIBOPUS_LIB_DIR="$libdir"
  export LIBOPUS_STATIC=1
  export LIBOPUS_NO_PKG=1
  export OPUS_LIB_DIR="$libdir"
  export OPUS_STATIC=1
  export OPUS_NO_PKG=1
}
