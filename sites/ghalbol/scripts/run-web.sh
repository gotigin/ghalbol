#!/usr/bin/env bash
# Run ghalbol.com locally — one tree like deploy:
#   1) apply Makepad web patches + build debug wasm
#   2) overlay legal/connect/linux beside Makepad home
#   3) local server (GET + POST /api/crash + connect rewrites)
#
# Serves at http://127.0.0.1:8030
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/../../.." && pwd)"
SITE="$ROOT/sites/ghalbol"
PKG="$ROOT/target/makepad-wasm-app/debug/ghalbol-site"
PORT="${PORT:-8030}"

# shellcheck source=makepad-tools.sh
source "$SITE/scripts/makepad-tools.sh"

free_port() {
  local port="$1"
  local pids=""
  if command -v ss >/dev/null 2>&1; then
    # rg exits 1 when nothing matches; keep going under pipefail when the port is free.
    pids="$(ss -ltnp "( sport = :${port} )" 2>/dev/null | rg -o 'pid=[0-9]+' | cut -d= -f2 | sort -u | tr '\n' ' ' || true)"
  fi
  if [[ -z "${pids// }" ]] && command -v fuser >/dev/null 2>&1; then
    pids="$(fuser "${port}/tcp" 2>/dev/null || true)"
  fi
  if [[ -n "${pids// }" ]]; then
    echo "Port ${port} in use (pids:${pids}) — stopping."
    # shellcheck disable=SC2086
    kill -TERM ${pids} 2>/dev/null || true
    sleep 0.4
    # shellcheck disable=SC2086
    kill -KILL ${pids} 2>/dev/null || true
    if command -v fuser >/dev/null 2>&1; then
      fuser -k "${port}/tcp" >/dev/null 2>&1 || true
    fi
    sleep 0.3
  fi
  if command -v ss >/dev/null 2>&1; then
    if ss -ltn "( sport = :${port} )" 2>/dev/null | rg -q ":${port}"; then
      echo "error: port ${port} still in use after kill" >&2
      ss -ltnp "( sport = :${port} )" 2>/dev/null || true
      exit 1
    fi
  fi
}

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

free_port "$PORT"

echo "Serving $PKG at http://127.0.0.1:${PORT}/ (Ctrl+C to stop)"
echo "    One tree: / = Makepad SPA; /privacy /connect /download/linux = HTML"
echo "    POST /api/crash accepted (Makepad crash reporter)"
DIR="$PKG"
exec cargo run -q --manifest-path "$ROOT/Cargo.toml" -p serve-dir -- "$DIR" --bind 127.0.0.1 --port "$PORT" \
  --accept-post /api/crash --rewrite /connect=/connect/index.html \
  --rewrite /download/linux=/download/linux/index.html --not-found /json/version --fallback /index.html
