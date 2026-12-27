#!/usr/bin/env bash
# On a system where a Ghal Bol package has just been installed: are all libraries there, is the menu
# entry valid, and does the app stay open? Needs Xvfb. Changes nothing outside a throwaway home.
set -euo pipefail
BIN=/usr/lib/ghalbol/ghalbol-app

missing="$(LC_ALL=C ldd "$BIN" 2>&1 | grep "not found" || true)"
if [[ -n "$missing" ]]; then
  echo "missing libraries:" >&2
  echo "$missing" >&2
  exit 1
fi
[[ "$(readlink -f "$(command -v ghalbol-app)")" == "$BIN" ]]
desktop-file-validate /usr/share/applications/com.ghalbol.desktop

HOME="$(mktemp -d)"
export HOME XDG_RUNTIME_DIR="$HOME" LIBGL_ALWAYS_SOFTWARE=1 GHALBOL_SKIP_DESKTOP_INSTALL=1
unset WAYLAND_DISPLAY
Xvfb :91 -screen 0 1000x800x24 >/dev/null 2>&1 &
xvfb=$!
trap 'kill "$xvfb" 2>/dev/null || true; rm -rf "$HOME"' EXIT
sleep 3
status=0
DISPLAY=:91 timeout 20 ghalbol-app >"$HOME/out.txt" 2>&1 || status=$?
if [[ "$status" -ne 124 ]]; then # 124: still open when the time was over
  echo "the app ended by itself (status $status):" >&2
  tail -40 "$HOME/out.txt" >&2
  exit 1
fi
echo "check_installed_package: OK"
