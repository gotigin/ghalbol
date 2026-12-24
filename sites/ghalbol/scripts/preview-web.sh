#!/usr/bin/env bash
# Stage the Hosting tree (wasm + static) and serve it locally. No deploy.
# While it serves, the site's local sign-in service runs too: the Firebase Auth Emulator on
# :9180 (scripts/dev-stack.sh). Pages served here sign in only there, never in production, and
# load no Analytics. Ctrl+C stops the server and the emulator it started. DEV_STACK=0 serves the files alone.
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
      sed -n '2,9p' "$0"
      exit 0
      ;;
    *)
      echo "Unknown arg: $arg" >&2
      exit 1
      ;;
  esac
done

# A port already in use (another preview or run-web of this site, or any other program) is
# refused, never taken — checked before any build.
if (exec 3<>"/dev/tcp/127.0.0.1/$PORT") 2>/dev/null; then
  echo "error: port $PORT is already in use (another preview of this site?) — stop that first" >&2
  exit 1
fi

if [[ "$DO_BUILD" -eq 1 ]]; then
  "$SITE/scripts/stage-public.sh"
else
  if [[ ! -f "$OUT/index.html" ]]; then
    echo "error: $OUT missing — run without --no-build first" >&2
    exit 1
  fi
fi

echo "Serving $OUT at http://127.0.0.1:${PORT}/ (Ctrl+C to stop)"
echo "    / = Makepad; /privacy /connect/<hex> /download/linux = HTML"
DIR="$OUT"
ROOT="$(cd "$SITE/../.." && pwd)"
# Dev = complete local: this site's Firebase Auth Emulator (scripts/dev-stack.sh) runs while
# this server does; pages served here sign in only there and load no Analytics. When this
# script stops (Ctrl+C, or a TERM to it), it stops only what its own start started — an
# emulator that was already running (another preview, a manual dev-stack.sh up) keeps running.
# DEV_STACK=0 serves the files alone (then nothing can sign in).
STACK="$SITE/scripts/dev-stack.sh"
if [[ "${DEV_STACK:-1}" != "0" ]]; then
  mkdir -p "$SITE/.dev"
  STACK_RECORD="$SITE/.dev/started-by-$$"
  : > "$STACK_RECORD"
  trap '"$STACK" stop-recorded "$STACK_RECORD"; rm -f "$STACK_RECORD"' EXIT
  trap 'exit 130' INT TERM
  DEV_STACK_RECORD="$STACK_RECORD" "$STACK" up
fi
# The server runs as a child, so a TERM to this script (not only Ctrl+C) stops it and the stack.
cargo run -q --manifest-path "$ROOT/Cargo.toml" -p serve-dir -- "$DIR" --bind 127.0.0.1 --port "$PORT" \
  --rewrite /connect=/connect/index.html --rewrite /download/linux=/download/linux/index.html --fallback /index.html &
SERVER=$!
trap 'kill -TERM "$SERVER" 2>/dev/null || true; exit 130' INT TERM
wait "$SERVER"
