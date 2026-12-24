#!/usr/bin/env bash
# MSIX packager for the Ghal Bol Windows messenger (Store / sideload).
# Called by apps/ghalbol/scripts/msix.sh after it exports:
#   GHALBOL_APP_DIR, GHALBOL_BIN_NAME, GHALBOL_MSIX_NAME (display label),
#   GHALBOL_MSIX_IDENTITY (Identity Name — never change once published),
#   GHALBOL_MSI_PKG_PROD / GHALBOL_MSI_PKG_DEV (reuse Windows package dirs),
#   GHALBOL_MSI_PACKAGE_PROD (script that builds the Windows folder package).
#
#   ./apps/ghalbol/scripts/msix.sh        # prod → dist/Ghal Bol-<ver>.msix
#   ./apps/ghalbol/scripts/msix.sh dev    # → dist/Ghal Bol Dev-<ver>.msix
#
# Packs with Microsoft makemsix on Linux (valid AppxBlockMap for Partner Center).
# Bash + ImageMagick.
#
# Publisher CN must match Partner Center. Override:
#   GHALBOL_MSIX_PUBLISHER='CN=…' GHALBOL_MSIX_PUBLISHER_DISPLAY='…'
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
MODE="${1:-prod}"

: "${GHALBOL_APP_DIR:?set by apps/ghalbol/scripts/msix.sh}"
: "${GHALBOL_BIN_NAME:?}"
: "${GHALBOL_MSIX_NAME:?}"
: "${GHALBOL_MSIX_IDENTITY:?}"
: "${GHALBOL_MSI_PKG_PROD:?}"
: "${GHALBOL_MSI_PKG_DEV:?}"
: "${GHALBOL_MSI_PACKAGE_PROD:?}"

# Defaults match the same Partner Center account as the other Gotigin desktop
# apps. Override if Partner Center Product identity shows a different CN /
# display name — those values must match the Store listing exactly.
PUBLISHER="${GHALBOL_MSIX_PUBLISHER:-CN=373E2948-B702-453F-A991-0E7B4F78F562}"
PUBLISHER_DISPLAY="${GHALBOL_MSIX_PUBLISHER_DISPLAY:-GOTIGIN SOFTWARE & HARDWARE PRIVATE LIMITED}"

case "$MODE" in
  prod|production)
    PKG="$GHALBOL_MSI_PKG_PROD"
    PACKAGE_SCRIPT="$GHALBOL_MSI_PACKAGE_PROD"
    IDENTITY="$GHALBOL_MSIX_IDENTITY"
    LABEL="$GHALBOL_MSIX_NAME"
    BIN="$GHALBOL_BIN_NAME"
    ;;
  dev|development)
    PKG="$GHALBOL_MSI_PKG_DEV"
    if [[ -n "${GHALBOL_MSI_PACKAGE_DEV:-}" ]]; then
      PACKAGE_SCRIPT="$GHALBOL_MSI_PACKAGE_DEV"
    else
      PACKAGE_SCRIPT="$(dirname "$GHALBOL_MSI_PACKAGE_PROD")/windows-dev.sh"
    fi
    IDENTITY="${GHALBOL_MSIX_IDENTITY_DEV:-$GHALBOL_MSIX_IDENTITY}"
    LABEL="${GHALBOL_MSIX_NAME} Dev"
    BIN="${GHALBOL_BIN_NAME}-dev"
    ;;
  *)
    echo "usage: msix.sh [prod|dev]" >&2
    exit 2
    ;;
esac

echo "==> Building Windows package for MSIX ($MODE)"
if [[ "$PACKAGE_SCRIPT" == *.sh ]]; then
  bash "$PACKAGE_SCRIPT"
else
  "$PACKAGE_SCRIPT"
fi

EXE="${BIN}.exe"
if [[ ! -f "$PKG/$EXE" ]]; then
  echo "missing $PKG/$EXE — package step failed?" >&2
  exit 1
fi

# Cargo package version
VER="$(
  grep -E '^version[[:space:]]*=' "$GHALBOL_APP_DIR/Cargo.toml" | head -1 \
    | sed -E 's/^version[[:space:]]*=[[:space:]]*"([^"]+)".*/\1/'
)"
if [[ -z "$VER" ]]; then
  echo "no version in $GHALBOL_APP_DIR/Cargo.toml" >&2
  exit 1
fi

ICON=""
for cand in \
  "$GHALBOL_APP_DIR/resources/icon_512.png" \
  "$GHALBOL_APP_DIR/resources/icon_1024.png" \
  "$GHALBOL_APP_DIR/resources/icon_256.png"
do
  if [[ -f "$cand" ]]; then ICON="$cand"; break; fi
done
if [[ -z "$ICON" ]]; then
  echo "no icon_*.png under $GHALBOL_APP_DIR/resources" >&2
  exit 1
fi

OUT="$ROOT/dist/${LABEL}-${VER}.msix"
LAYOUT="$ROOT/dist/${LABEL}-${VER}-msix-layout"

echo "==> Packing MSIX (makemsix)"
bash "$ROOT/scripts/msix/pack_msix.sh" \
  --payload "$PKG" \
  --out "$OUT" \
  --layout "$LAYOUT" \
  --name "$IDENTITY" \
  --publisher "$PUBLISHER" \
  --publisher-display "$PUBLISHER_DISPLAY" \
  --display "$LABEL" \
  --version "$VER" \
  --exe "$EXE" \
  --description "Ghal Bol — end-to-end encrypted messenger" \
  --icon-png "$ICON"

# Optional: sign when a PFX is provided (sideload only; Store re-signs).
if [[ -n "${GHALBOL_MSIX_PFX:-}" ]]; then
  if command -v signtool >/dev/null 2>&1; then
    echo "==> Signing with signtool"
    SIGN_ARGS=(sign /fd SHA256 /a /f "$GHALBOL_MSIX_PFX")
    if [[ -n "${GHALBOL_MSIX_PFX_PASSWORD:-}" ]]; then
      SIGN_ARGS+=(/p "$GHALBOL_MSIX_PFX_PASSWORD")
    fi
    if [[ -n "${GHALBOL_MSIX_TIMESTAMP_URL:-}" ]]; then
      SIGN_ARGS+=(/tr "$GHALBOL_MSIX_TIMESTAMP_URL" /td SHA256)
    fi
    signtool "${SIGN_ARGS[@]}" "$OUT"
  else
    echo "GHALBOL_MSIX_PFX set but signtool not in PATH — left unsigned: $OUT" >&2
  fi
fi

echo
echo "Done: $OUT"
echo "Layout: $LAYOUT"
echo "Publisher: $PUBLISHER  Identity: $IDENTITY"
echo "Store upload: Identity/Publisher must match Partner Center; unsigned MSIX OK (Store re-signs)."
