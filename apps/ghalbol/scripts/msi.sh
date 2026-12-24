#!/usr/bin/env bash
# Ghal Bol MSI (per-user install, no admin): dist/Ghal Bol-<ver>.msi, or
# dist/Ghal Bol Dev-<ver>.msi for the development app id. Builds the Windows
# package first. Upgrade codes are unique to this product — never change them.
#   apps/ghalbol/scripts/msi.sh        # prod
#   apps/ghalbol/scripts/msi.sh dev    # dev
set -euo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"
ROOT="$(cd "$HERE/../../.." && pwd)"
export GHALBOL_APP_DIR="$ROOT/apps/ghalbol"
export GHALBOL_BIN_NAME=ghalbol-app
export GHALBOL_MSI_NAME="Ghal Bol"
export GHALBOL_MSI_UPGRADE_CODE="{C4E8A1F2-7B39-4D61-9A05-2E6F8C1D4B70}"
export GHALBOL_MSI_DEV_UPGRADE_CODE="{A91B3D58-2C47-4E10-8F6A-5D9C7E2B1A44}"
export GHALBOL_MSI_PKG_PROD="$ROOT/dist/windows"
export GHALBOL_MSI_PKG_DEV="$ROOT/dist/windows-dev"
export GHALBOL_MSI_PACKAGE_PROD="$HERE/windows-prod.sh"
export GHALBOL_MSI_PACKAGE_DEV="$HERE/windows-dev.sh"
exec "$ROOT/scripts/build-msi.sh" "${1:-prod}"
