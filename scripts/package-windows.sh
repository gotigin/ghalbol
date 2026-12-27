#!/usr/bin/env bash
# Production Windows x86_64 package for the Ghal Bol messenger.
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"

export GHALBOL_APP_DIR="$ROOT/apps/ghalbol"
export GHALBOL_ENV_DIR="$GHALBOL_APP_DIR/env"

source "$ROOT/scripts/load-ghalbol-env.sh"
source "$ROOT/scripts/windows-env.sh"
source "$ROOT/scripts/desktop-resources.sh"
source "$ROOT/scripts/desktop-ids.sh"
source "$ROOT/scripts/stage-desktop-package.sh"
source "$ROOT/scripts/cargo-target-dir.sh"
source "$ROOT/scripts/makepad-text-patches.sh"

export GHALBOL_ROOT="$ROOT"
load_ghalbol_env production
makepad_enable_package_dir
export RUSTFLAGS="${RUSTFLAGS:--D warnings}"

OUT="$ROOT/dist/windows"
STAGE="$(mktemp -d "${TMPDIR:-/tmp}/ghalbol-windows.XXXXXX")"
trap '[[ -n "${STAGE:-}" ]] && rm -rf "$STAGE"' EXIT
TARGET="$(windows_default_target)"

if [[ "$(uname -s)" == MINGW* || "$(uname -s)" == MSYS* || "$(uname -s)" == CYGWIN* ]]; then
  if rustup target list --installed 2>/dev/null | grep -qx 'x86_64-pc-windows-msvc'; then
    TARGET=x86_64-pc-windows-msvc
  fi
else
  windows_ensure_toolchain
fi

# Runs on this machine, so without the linker options for Windows.
env -u RUSTFLAGS cargo run -q --manifest-path "$ROOT/Cargo.toml" -p third-party-licences -- --check
ensure_makepad_text_patches --release --target "$TARGET"
cargo build -p ghalbol_app --release --target "$TARGET"

TARGET_DIR="$(cargo_target_dir)"
EXE=""
for cand in \
  "$TARGET_DIR/$TARGET/release/ghalbol-app.exe" \
  "$TARGET_DIR/$TARGET/release/ghalbol-app" \
  "$TARGET_DIR/release/ghalbol-app.exe"
do
  if [[ -f "$cand" ]]; then
    EXE="$cand"
    break
  fi
done
if [[ -z "$EXE" ]]; then
  echo "Built binary not found under $TARGET_DIR/$TARGET/release/" >&2
  exit 1
fi

windows_check_dlls "$EXE"

WIN_EXE="$(desktop_bin_name).exe"
cp -f "$EXE" "$STAGE/$WIN_EXE"
makepad_copy_desktop_resources "$STAGE"
stage_desktop_package "$STAGE" windows

SIZE="$(du -h "$STAGE/$WIN_EXE" | awk '{print $1}')"

cat >"$STAGE/README.txt" <<EOF
Ghal Bol messenger — Windows (production)
=================================
App id:   ${GHALBOL_APP_ID}
Label:    ${GHALBOL_APP_LABEL}
Exe size: ${SIZE}
Target:   $TARGET (x86_64 — Windows 10 and 11)

Install (recommended MSI):
  apps/ghalbol/scripts/msi.sh → dist/Ghal Bol-<ver>.msi
  Per-user, no admin, into %LOCALAPPDATA%\\Programs\\Ghal Bol\\

Folder install (USB / no MSI):
  Double-click Setup.bat
→ %LOCALAPPDATA%\\Programs\\Ghal Bol\\

Portable run (no install):
  .\\${WIN_EXE}

Uninstall:
  Start Menu → Uninstall Ghal Bol
  or double-click Uninstall.bat

Publisher: GOTIGIN SOFTWARE & HARDWARE PRIVATE LIMITED
Trademark: Gotigin
Brand:     Ghal Bol
Privacy:   https://ghalbol.com/privacy
Support:   https://ghalbol.com/support
EOF

rm -rf "$OUT"
mkdir -p "$(dirname "$OUT")"
mv "$STAGE" "$OUT"
STAGE=""
trap - EXIT

echo "Windows production package: $OUT/"
