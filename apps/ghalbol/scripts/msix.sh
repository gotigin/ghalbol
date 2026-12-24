#!/usr/bin/env bash
# Ghal Bol MSIX (Microsoft Store / sideload): dist/Ghal Bol-<ver>.msix
# Identity Name is stable — never change after Store publish.
#   apps/ghalbol/scripts/msix.sh        # prod
#   apps/ghalbol/scripts/msix.sh dev    # dev
set -euo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"
ROOT="$(cd "$HERE/../../.." && pwd)"
export GHALBOL_APP_DIR="$ROOT/apps/ghalbol"
export GHALBOL_BIN_NAME=ghalbol-app
export GHALBOL_MSIX_NAME="Ghal Bol"
# Store Identity Name — Partner Center Package/Identity/Name (never rename after publish).
# Spaces are not allowed; identifiers stay `ghalbol` (same as com.ghalbol).
# Confirm this exact string in Partner Center before the first upload.
export GHALBOL_MSIX_IDENTITY=MearajBhagad.Ghalbol
export GHALBOL_MSIX_IDENTITY_DEV=MearajBhagad.Ghalbol.Dev
export GHALBOL_MSI_PKG_PROD="$ROOT/dist/windows"
export GHALBOL_MSI_PKG_DEV="$ROOT/dist/windows-dev"
export GHALBOL_MSI_PACKAGE_PROD="$HERE/windows-prod.sh"
export GHALBOL_MSI_PACKAGE_DEV="$HERE/windows-dev.sh"
exec "$ROOT/scripts/build-msix.sh" "${1:-prod}"
