#!/usr/bin/env bash
# ghalbol.com home: the Desktop-site clamp + hardened viewport
# (shell/mobile-viewport-guard.js, inlined by patch-web-shell.sh) must be in
# the staged Makepad index.html. The home is no longer static/index.html.
#
#   ./sites/ghalbol/scripts/check-web-mobile-layout.sh [path/to/index.html]
#   (default: public/index.html, written by stage-public.sh)
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
INDEX="${1:-$ROOT/public/index.html}"
if [[ ! -f "$INDEX" ]]; then
  echo "error: missing $INDEX — run ./sites/ghalbol/scripts/stage-public.sh first" >&2
  exit 1
fi
fail=0
grep -q 'maximum-scale=1' "$INDEX" || { echo "error: $INDEX missing maximum-scale=1" >&2; fail=1; }
grep -q 'Math.min.apply' "$INDEX" || { echo "error: $INDEX missing Desktop-site width clamp" >&2; fail=1; }
grep -q 'ontouchstart' "$INDEX" || { echo "error: $INDEX missing touch Desktop-site guard" >&2; fail=1; }
grep -q '<canvas maxdpr=' "$INDEX" || { echo "error: $INDEX missing maxdpr on the canvas (blurred on phones)" >&2; fail=1; }
[[ "$fail" -eq 0 ]] || { echo "check-web-mobile-layout: FAILED" >&2; exit 1; }
echo "check-web-mobile-layout: OK"
