#!/usr/bin/env bash
# Run ghalbol.com locally — one tree like deploy:
#   1) apply Makepad web patches + build debug wasm
#   2) overlay legal/connect/linux beside Makepad home
#   3) local server (GET + POST /api/crash + connect rewrites)
#
# Serves at http://127.0.0.1:8080 (the same port as preview-web.sh; 8030 is gotigin.com's);
# pages served here load no Analytics. Ctrl+C stops it. A port already in use is refused, never taken.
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
# build panics on 1f60033 ("time not implemented on this platform").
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
cp "$SITE/static/css/lang-nav.css" "$PKG/css/lang-nav.css"

echo "Serving $PKG at http://127.0.0.1:${PORT}/ (Ctrl+C to stop)"
echo "    One tree: / = Makepad SPA; /privacy /connect /download/linux = HTML"
echo "    POST /api/crash accepted (Makepad crash reporter)"
# The server runs as a child, so a TERM to this script (not only Ctrl+C) stops it.
cargo run -q --manifest-path "$ROOT/Cargo.toml" -p serve-dir -- "$PKG" --bind 127.0.0.1 --port "$PORT" \
  --accept-post /api/crash --rewrite /connect=/connect/index.html \
  --rewrite /download/linux=/download/linux/index.html --rewrite /download/android=/download/android/index.html --rewrite /download/mac=/download/mac/index.html --not-found /json/version --fallback /index.html &
SERVER=$!
trap 'kill -TERM "$SERVER" 2>/dev/null || true; exit 130' INT TERM
wait "$SERVER"
