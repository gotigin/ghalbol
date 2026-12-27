#!/usr/bin/env bash
set -euo pipefail
# The files of a system-wide Linux package (.deb, .rpm, Arch), the same for all of them.
# /usr/lib/ghalbol holds the same payload as the Linux tarball.
#
# Needs a loaded production env (load-ghalbol-env.sh), desktop-ids.sh and desktop-resources.sh.
#   stage_linux_system_root <root folder> <built binary>
stage_linux_system_root() {
  local out="${1:?}" built="${2:?}"
  local root="${GHALBOL_ROOT:?GHALBOL_ROOT not set}"
  local bin id size icon
  bin="$(desktop_bin_name)"
  id="$(desktop_entry_id)"

  if [[ ! -f "$built" ]]; then
    echo "error: built binary not found: $built" >&2
    return 1
  fi

  install -Dm755 "$built" "$out/usr/lib/ghalbol/$bin"
  makepad_copy_desktop_resources "$out/usr/lib/ghalbol"
  # Tor is a package of its own everywhere; the app finds it on PATH. The build host's is not copied.
  mkdir -p "$out/usr/bin" "$out/usr/share/applications"
  ln -s "/usr/lib/ghalbol/$bin" "$out/usr/bin/$bin"

  cat >"$out/usr/share/applications/$id.desktop" <<EOF
[Desktop Entry]
Type=Application
Name=$GHALBOL_APP_LABEL
Exec=$bin %u
Icon=$id
Categories=Network;InstantMessaging;
StartupNotify=true
StartupWMClass=$bin
MimeType=x-scheme-handler/ghalbol;
EOF
  chmod 644 "$out/usr/share/applications/$id.desktop"

  for size in 32 64 128 256 512; do
    icon="$root/apps/ghalbol/resources/icon_${size}.png"
    if [[ -f "$icon" ]]; then
      install -Dm644 "$icon" "$out/usr/share/icons/hicolor/${size}x${size}/apps/$id.png"
    fi
  done
  find "$out/usr/lib/ghalbol" -type d -exec chmod 755 {} +
  find "$out/usr/lib/ghalbol" -type f ! -name "$bin" -exec chmod 644 {} +
}
