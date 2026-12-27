#!/usr/bin/env bash
# Production GhalBol Windows package -> dist/windows/
exec "$(cd "$(dirname "$0")/../../.." && pwd)/scripts/package-windows.sh"
