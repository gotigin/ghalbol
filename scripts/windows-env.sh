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
  # The C++ library goes into the program: Windows has no libstdc++-6.dll, and without it the app
  # does not start. cc-rs reads the variable.
  local cxx_lib
  cxx_lib="$("$CXX_x86_64_pc_windows_gnu" -print-file-name=libstdc++.a)"
  if [[ ! -f "$cxx_lib" ]]; then
    echo "Missing the static C++ library of $CXX_x86_64_pc_windows_gnu" >&2
    return 1
  fi
  export CXXSTDLIB_x86_64_pc_windows_gnu="static=stdc++"
  # WACK binary analyzer: ASLR + high-entropy ASLR + DEP.
  local pe="-C link-arg=-Wl,--dynamicbase -C link-arg=-Wl,--high-entropy-va -C link-arg=-Wl,--nxcompat -L native=$(dirname "$cxx_lib")"
  # A mingw with POSIX threads (Arch) takes this one from a DLL of its own, too.
  if "$CXX_x86_64_pc_windows_gnu" -v 2>&1 | grep -q '^Thread model: posix'; then
    pe+=" -C link-arg=-l:libwinpthread.a"
  fi
  case " ${RUSTFLAGS:-} " in
    *" --high-entropy-va "*|*" -Wl,--high-entropy-va "*) ;;
    *) export RUSTFLAGS="${RUSTFLAGS:+$RUSTFLAGS }$pe" ;;
  esac
  echo "Windows cross: target=$target linker=$CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER"
}

# windows_check_dlls <exe>: false when it needs a library of the compiler, all named lib….dll.
windows_check_dlls() {
  local objdump foreign
  objdump="$(command -v x86_64-w64-mingw32-objdump || command -v objdump)"
  foreign="$("$objdump" -p "$1" | sed -n 's/.*DLL Name: \(lib.*\)/\1/p' | tr '\n' ' ')"
  [[ -z "$foreign" ]] && return 0
  echo "error: $1 needs ${foreign}which Windows does not have, so it would not start" >&2
  return 1
}
