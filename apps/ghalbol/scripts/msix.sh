#!/usr/bin/env bash
# GhalBol MSIX (Microsoft Store / sideload): dist/GhalBol-<ver>.msix
# Identity Name is stable — never change after Store publish.
#   apps/ghalbol/scripts/msix.sh        # prod
#   apps/ghalbol/scripts/msix.sh dev    # dev
set -euo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"
ROOT="$(cd "$HERE/../../.." && pwd)"
export GHALBOL_APP_DIR="$ROOT/apps/ghalbol"
export GHALBOL_BIN_NAME=ghalbol-app
export GHALBOL_MSIX_NAME="GhalBol"
# Store Identity Name — Partner Center Package/Identity/Name (never rename after publish).
# Copied from Partner Center on 2026-12-27.
export GHALBOL_MSIX_IDENTITY=MearajBhagad.GhalBol
export GHALBOL_MSIX_IDENTITY_DEV=MearajBhagad.GhalBol.Dev
export GHALBOL_MSI_PKG_PROD="$ROOT/dist/windows"
export GHALBOL_MSI_PKG_DEV="$ROOT/dist/windows-dev"
export GHALBOL_MSI_PACKAGE_PROD="$HERE/windows-prod.sh"
export GHALBOL_MSI_PACKAGE_DEV="$HERE/windows-dev.sh"
exec "$ROOT/scripts/build-msix.sh" "${1:-prod}"
