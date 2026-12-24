#!/usr/bin/env bash
# Regression checks for scripts/load-ghalbol-env.sh (no cargo build).
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
# shellcheck source=load-ghalbol-env.sh
source "$ROOT/scripts/load-ghalbol-env.sh"

fail() {
  echo "check_load_ghalbol_env: $*" >&2
  exit 1
}

tmpdir=""
cleanup() {
  [[ -n "$tmpdir" ]] && rm -rf "$tmpdir"
}
trap cleanup EXIT
tmpdir="$(mktemp -d)"

export GHALBOL_ROOT="$ROOT"
export GHALBOL_APP_DIR="$ROOT/apps/ghalbol"
export GHALBOL_ENV_DIR="$tmpdir/env"
mkdir -p "$GHALBOL_ENV_DIR"

# Stale shell exports must not satisfy a file that omits GHALBOL_APP_ID.
export GHALBOL_APP_ID=com.stale.from.shell
export GHALBOL_APP_LABEL="Stale label"
printf '%s\n' 'GHALBOL_APP_LABEL="Only label"' >"$GHALBOL_ENV_DIR/development.env"
if load_ghalbol_env development 2>/dev/null; then
  fail "expected load to fail when env file omits GHALBOL_APP_ID"
fi
unset GHALBOL_APP_ID GHALBOL_APP_LABEL

# Wrong GHALBOL_ENV line in the file must fail.
printf '%s\n' \
  'GHALBOL_ENV=production' \
  'GHALBOL_APP_ID=com.ghalbol.debug' \
  'GHALBOL_APP_LABEL="Ghal Bol Dev"' \
  >"$GHALBOL_ENV_DIR/development.env"
if load_ghalbol_env development 2>/dev/null; then
  fail "expected load to fail on GHALBOL_ENV profile mismatch"
fi

# Shipped development.env loads cleanly (keys come from the file, not the shell).
cp -f "$GHALBOL_APP_DIR/env/development.env" "$GHALBOL_ENV_DIR/development.env"
export GHALBOL_APP_ID=com.stale.from.shell
load_ghalbol_env development >/dev/null
[[ "${GHALBOL_APP_ID}" == "com.ghalbol.debug" ]] \
  || fail "APP_ID should come from env file, got ${GHALBOL_APP_ID}"

# Endpoint override knobs never leak in from the caller shell.
export GHALBOL_COORD_DIAL=203.0.113.9 GHALBOL_DELIVERY_URL_LOCAL=wss://delivery.ghalbol.com:55003 \
  GHALBOL_COORD_URL=https://coord.ghalbol.com GHALBOL_COORD_BASE=https://coord.ghalbol.com \
  GHALBOL_COORD_INSECURE_TLS=1
load_ghalbol_env development >/dev/null
for k in GHALBOL_COORD_DIAL GHALBOL_DELIVERY_URL_LOCAL GHALBOL_COORD_URL GHALBOL_COORD_BASE \
  GHALBOL_COORD_INSECURE_TLS; do
  [[ -z "${!k+set}" ]] || fail "$k should be unset by load_ghalbol_env"
done

# GHALBOL_DEV_HOST swaps 127.0.0.1 in the dev URLs (same as build.rs), and only for development.
GHALBOL_DEV_HOST=192.168.1.20 load_ghalbol_env development >/dev/null
[[ "$GHALBOL_COORD_URLS" == *"http://192.168.1.20:"* && "$GHALBOL_DELIVERY_URL" == "ws://192.168.1.20:"* ]] \
  || fail "GHALBOL_DEV_HOST not applied: $GHALBOL_COORD_URLS $GHALBOL_DELIVERY_URL"
if GHALBOL_DEV_HOST=8.8.8.8 load_ghalbol_env development 2>/dev/null; then
  fail "expected a public GHALBOL_DEV_HOST to be refused"
fi
cp -f "$GHALBOL_APP_DIR/env/production.env" "$GHALBOL_ENV_DIR/production.env"
if GHALBOL_DEV_HOST=127.0.0.1 load_ghalbol_env production 2>/dev/null; then
  fail "expected GHALBOL_DEV_HOST to be refused for production"
fi
[[ "$(ghalbol_env_with_dev_host 'ws://127.0.0.10:1 http://127.0.0.1' 10.0.2.2)" \
  == 'ws://127.0.0.10:1 http://10.0.2.2' ]] || fail "dev host swap touched another host"

# Dev = local, release = production (the bake-time policy in build.rs, checked without cargo).
env_urls() { grep -v '^[[:space:]]*#' "$1" | grep -oE '[a-z]+://[^]"'"'"'[:space:],;]+' || true; }
dev_env="$GHALBOL_APP_DIR/env/development.env"
prod_env="$GHALBOL_APP_DIR/env/production.env"
if grep -qi 'ghalbol\.com' "$dev_env"; then
  fail "development.env names a production host (*.ghalbol.com)"
fi
n=0
while read -r url; do
  [[ "$url" =~ ^(http|ws)://([0-9.]+):[0-9]+(/.*)?$ ]] \
    && ghalbol_env_is_dev_host "${BASH_REMATCH[2]}" \
    || fail "development.env URL is not plain http/ws on a loopback / RFC 1918 address: $url"
  n=$((n + 1))
done < <(env_urls "$dev_env")
(( n >= 2 )) || fail "development.env should name the local coord and delivery URLs"
n=0
while read -r url; do
  [[ "$url" =~ ^(https|wss)://([a-z0-9-]+\.)+ghalbol\.com(:[0-9]+)?(/.*)?$ ]] \
    || fail "production.env URL is not https/wss on *.ghalbol.com: $url"
  n=$((n + 1))
done < <(env_urls "$prod_env")
(( n >= 2 )) || fail "production.env should name the coord and delivery URLs"
if grep -qE '^[[:space:]]*(export[[:space:]]+)?(GHALBOL_COORD_DIAL|GHALBOL_DELIVERY_URL_LOCAL|GHALBOL_COORD_INSECURE_TLS|GHALBOL_COORD_URL|GHALBOL_COORD_BASE)[[:space:]]*=' "$prod_env"; then
  fail "production.env carries an endpoint override knob"
fi

echo "check_load_ghalbol_env: OK"
