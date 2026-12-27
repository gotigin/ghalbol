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
# The three values of Partner Center, Product identity: Package/Identity/Name, Publisher and
# PublisherDisplayName. The Store refuses a package with others; the name never changes after the
# first publish.
export GHALBOL_MSIX_IDENTITY="${GHALBOL_MSIX_IDENTITY:-Gotigin.GhalBol}"
export GHALBOL_MSIX_PUBLISHER="${GHALBOL_MSIX_PUBLISHER:-CN=133AEBB7-60E1-4947-BB31-A7C8E52EAB8A}"
export GHALBOL_MSIX_PUBLISHER_DISPLAY="${GHALBOL_MSIX_PUBLISHER_DISPLAY:-Gotigin}"
export GHALBOL_MSIX_IDENTITY_DEV="$GHALBOL_MSIX_IDENTITY.Dev"
export GHALBOL_MSI_PKG_PROD="$ROOT/dist/windows"
export GHALBOL_MSI_PKG_DEV="$ROOT/dist/windows-dev"
export GHALBOL_MSI_PACKAGE_PROD="$HERE/windows-prod.sh"
export GHALBOL_MSI_PACKAGE_DEV="$HERE/windows-dev.sh"
exec "$ROOT/scripts/build-msix.sh" "${1:-prod}"
