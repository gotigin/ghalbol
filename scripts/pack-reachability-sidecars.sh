#!/usr/bin/env bash
# Copy optional Tor / WebTunnel sidecars into a staged desktop package.
# Production packages work without them (direct coord/delivery). When the
# binaries exist on the build host, the app finds them next to ghalbol-app
# and can escalate after a classified censorship failure.
#
# Linux: copies host `tor` / `webtunnel-client` unless overridden.
# Windows: copies only when GHALBOL_PACK_TOR / GHALBOL_PACK_WEBTUNNEL point
# at Windows binaries (never a Linux ELF from PATH).
set -euo pipefail
OUT="${1:?package directory}"
OS="${2:-linux}"

copy_if() {
  local src="$1"
  local dest="$2"
  if [[ -f "$src" ]]; then
    cp -f "$src" "$dest"
    chmod +x "$dest" 2>/dev/null || true
    echo "  sidecar: $(basename "$dest")"
  fi
}

write_bridge() {
  local dest="$1"
  if [[ -n "${GHALBOL_PACK_WEBTUNNEL_BRIDGE_FILE:-}" && -f "${GHALBOL_PACK_WEBTUNNEL_BRIDGE_FILE}" ]]; then
    cp -f "$GHALBOL_PACK_WEBTUNNEL_BRIDGE_FILE" "$dest"
    echo "  sidecar: webtunnel.bridge"
  elif [[ -n "${GHALBOL_WEBTUNNEL_BRIDGE:-}" ]]; then
    printf '%s\n' "$GHALBOL_WEBTUNNEL_BRIDGE" >"$dest"
    echo "  sidecar: webtunnel.bridge"
  fi
}

if [[ "$OS" == "windows" ]]; then
  if [[ -n "${GHALBOL_PACK_TOR:-}" ]]; then
    copy_if "$GHALBOL_PACK_TOR" "$OUT/tor.exe"
  fi
  if [[ -n "${GHALBOL_PACK_WEBTUNNEL:-}" ]]; then
    copy_if "$GHALBOL_PACK_WEBTUNNEL" "$OUT/webtunnel-client.exe"
  fi
  write_bridge "$OUT/webtunnel.bridge"
else
  tor_src="${GHALBOL_PACK_TOR:-}"
  if [[ -z "$tor_src" ]]; then
    tor_src="$(command -v tor 2>/dev/null || true)"
  fi
  wt_src="${GHALBOL_PACK_WEBTUNNEL:-}"
  if [[ -z "$wt_src" ]]; then
    wt_src="$(command -v webtunnel-client 2>/dev/null || command -v webtunnel 2>/dev/null || true)"
  fi
  if [[ -n "$tor_src" ]]; then
    copy_if "$tor_src" "$OUT/tor"
  fi
  if [[ -n "$wt_src" ]]; then
    copy_if "$wt_src" "$OUT/webtunnel-client"
  fi
  write_bridge "$OUT/webtunnel.bridge"
fi
