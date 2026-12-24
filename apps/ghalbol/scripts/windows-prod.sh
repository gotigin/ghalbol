#!/usr/bin/env bash
# Production Ghal Bol Windows package -> dist/windows/
exec "$(cd "$(dirname "$0")/../../.." && pwd)/scripts/package-windows.sh"
