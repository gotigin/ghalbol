#!/usr/bin/env bash
# Ghal Bol — per-user Linux install from an extracted package (no root).
# Copies the package to ~/.local/lib/<slug>/, links ~/.local/bin/<bin>, and adds the
# menu entry + icon. The app itself keeps the menu entry current and adds login
# autostart each time it starts.
set -euo pipefail
SRC="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
source "$SRC/desktop-ids.sh"
desktop_load_manifest "$SRC/install-manifest.env"

DEST="$(desktop_install_dir_linux)"
BIN_DIR="$(desktop_bin_dir_linux)"
APPS_DIR="$(desktop_applications_dir_linux)"
ICON_DIR="${XDG_DATA_HOME:-$HOME/.local/share}/icons/hicolor/128x128/apps"

desktop_assert_linux_install_dest "$DEST" || exit 1

for req in \
  "$BIN_NAME" \
  install-manifest.env \
  desktop-ids.sh \
  install.sh \
  uninstall.sh \
  ghalbol_app/resources/icon_128.png
do
  if [[ ! -e "$SRC/$req" ]]; then
    echo "Package incomplete: missing $req" >&2
    exit 1
  fi
done

# Say what is missing now, not with a loader error at the first start.
MISSING="$(LC_ALL=C ldd "$SRC/$BIN_NAME" 2>&1 | grep "not found" || true)"
if [[ "$MISSING" == *GLIBC* ]]; then
  echo "$GHALBOL_APP_LABEL needs a newer Linux, such as Ubuntu 24.04, Debian 13 or Fedora 39." >&2
  exit 1
elif [[ -n "$MISSING" ]]; then
  echo "$GHALBOL_APP_LABEL needs these libraries, which this computer does not have yet:" >&2
  awk '{ print "  " $1 }' <<<"$MISSING" | sort -u >&2
  echo "Install them with your system's software manager, then run ./install.sh again." >&2
  exit 1
fi

if [[ "$SRC" != "$DEST" ]]; then
  rm -rf "$DEST"
  mkdir -p "$DEST"
  cp -R "$SRC/." "$DEST/"
fi
mkdir -p "$BIN_DIR" "$APPS_DIR" "$ICON_DIR" "${XDG_CONFIG_HOME:-$HOME/.config}"
ln -sfn "$DEST/$BIN_NAME" "$BIN_DIR/$BIN_NAME"
cp -f "$DEST/ghalbol_app/resources/icon_128.png" "$ICON_DIR/$ENTRY_ID.png"
EXEC_LINE="$(desktop_exec_quoted "$DEST/$BIN_NAME")"
cat >"$APPS_DIR/$ENTRY_ID.desktop" <<EOF
[Desktop Entry]
Type=Application
Name=$GHALBOL_APP_LABEL
Exec=${EXEC_LINE} %u
Icon=$ENTRY_ID
StartupNotify=true
StartupWMClass=$BIN_NAME
MimeType=x-scheme-handler/ghalbol;
EOF
command -v xdg-mime >/dev/null 2>&1 \
  && xdg-mime default "$ENTRY_ID.desktop" x-scheme-handler/ghalbol || true
command -v update-desktop-database >/dev/null 2>&1 \
  && update-desktop-database "$APPS_DIR" >/dev/null 2>&1 || true

echo "$GHALBOL_APP_LABEL installed to $DEST"
echo "Start it from the app menu or run: $BIN_NAME"
case ":$PATH:" in
  *":$BIN_DIR:"*) ;;
  *) echo "Note: $BIN_DIR is not on your PATH." ;;
esac
