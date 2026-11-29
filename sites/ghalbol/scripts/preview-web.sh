#!/usr/bin/env bash
# Stage the Hosting tree (wasm + static) and serve it locally. No deploy.
#
#   ./sites/ghalbol/scripts/preview-web.sh
#   ./sites/ghalbol/scripts/preview-web.sh --no-build
#   PORT=8080 ./sites/ghalbol/scripts/preview-web.sh
set -euo pipefail

SITE="$(cd "$(dirname "$0")/.." && pwd)"
OUT="$SITE/public"
PORT="${PORT:-8080}"
DO_BUILD=1

for arg in "$@"; do
  case "$arg" in
    --no-build) DO_BUILD=0 ;;
    -h|--help)
      sed -n '2,12p' "$0"
      exit 0
      ;;
    *)
      echo "Unknown arg: $arg" >&2
      exit 1
      ;;
  esac
done

if [[ "$DO_BUILD" -eq 1 ]]; then
  "$SITE/scripts/stage-public.sh"
else
  if [[ ! -f "$OUT/index.html" ]]; then
    echo "error: $OUT missing — run without --no-build first" >&2
    exit 1
  fi
fi

if command -v fuser >/dev/null 2>&1; then
  if fuser "${PORT}/tcp" >/dev/null 2>&1; then
    echo "Port ${PORT} in use — stopping previous listener."
    fuser -k "${PORT}/tcp" >/dev/null 2>&1 || true
    sleep 0.5
  fi
fi

echo "Serving $OUT at http://127.0.0.1:${PORT}/ (Ctrl+C to stop)"
echo "    / = Makepad; /privacy /connect/<hex> /download/linux = HTML"
DIR="$OUT"
ROOT="$(cd "$SITE/../.." && pwd)"
# Existing files win; directories with index.html work; Firebase-style rewrites
# for /connect/<hex> → /connect/index.html and unknown → /index.html.
exec cargo run -q --manifest-path "$ROOT/Cargo.toml" -p serve-dir -- "$DIR" --bind 127.0.0.1 --port "$PORT" \
  --rewrite /connect=/connect/index.html --rewrite /download/linux=/download/linux/index.html --fallback /index.html
