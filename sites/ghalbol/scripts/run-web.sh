#!/usr/bin/env bash
# Run ghalbol.com locally — one tree like deploy:
#   1) apply Makepad web patches + build debug wasm
#   2) overlay legal/connect/linux beside Makepad home
#   3) local server (GET + POST /api/crash + connect rewrites)
#
# Serves at http://127.0.0.1:8080 (the same port as preview-web.sh; 8030 is gotigin.com's) with this
# site's Auth Emulator (scripts/dev-stack.sh, :9180) running beside it; Ctrl+C stops what this run
# started. DEV_STACK=0 serves the files alone. A port already in use is refused, never taken.
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/../../.." && pwd)"
SITE="$ROOT/sites/ghalbol"
PKG="$ROOT/target/makepad-wasm-app/debug/ghalbol-site"
PORT="${PORT:-8080}"

# A port already in use (another preview or run-web of this site, or any other program) is
# refused, never taken — checked before any build.
if (exec 3<>"/dev/tcp/127.0.0.1/$PORT") 2>/dev/null; then
  echo "error: port $PORT is already in use (another preview of this site?) — stop that first" >&2
  exit 1
fi

# shellcheck source=makepad-tools.sh
source "$SITE/scripts/makepad-tools.sh"

cd "$ROOT"
# Single-threaded, like stage-public.sh and the deployed site: the threaded
# build panics on 1f60033 ("time not implemented on this platform") and needs
# COOP/COEP, which would break popup sign-in on /account.
cargo_makepad wasm --no-threads build -p ghalbol-site "$@"

if [[ ! -f "$PKG/index.html" ]]; then
  echo "error: missing $PKG/index.html" >&2
  exit 1
fi

"$SITE/scripts/overlay-legal-onto-pkg.sh" "$PKG"
mkdir -p "$PKG/i18n" "$PKG/js" "$PKG/css"
cp "$SITE"/translations/*.tsv "$PKG/i18n/"
cp "$SITE/static/js/lang-nav.js" "$PKG/js/lang-nav.js"
cp "$SITE/static/js/site-i18n.js" "$PKG/js/site-i18n.js"
cp "$SITE/static/css/auth-nav.css" "$PKG/css/auth-nav.css"

echo "Serving $PKG at http://127.0.0.1:${PORT}/ (Ctrl+C to stop)"
echo "    One tree: / = Makepad SPA; /privacy /connect /download/linux = HTML"
echo "    POST /api/crash accepted (Makepad crash reporter)"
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
cargo run -q --manifest-path "$ROOT/Cargo.toml" -p serve-dir -- "$PKG" --bind 127.0.0.1 --port "$PORT" \
  --accept-post /api/crash --rewrite /connect=/connect/index.html \
  --rewrite /download/linux=/download/linux/index.html --not-found /json/version --fallback /index.html &
SERVER=$!
trap 'kill -TERM "$SERVER" 2>/dev/null || true; exit 130' INT TERM
wait "$SERVER"
