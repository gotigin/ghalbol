#!/usr/bin/env bash
# Server-focused smoke: in-process API tests, then optional live API against COORD_URL.
#
#   COORD_URL=http://127.0.0.1:18865 ./ghalbol_coord/deploy/smoke_coord.sh   # local dev coord
#   LIVE_ONLY=1 COORD_URL=... COORD_INSECURE_TLS=1 ./ghalbol_coord/deploy/smoke_coord.sh  # skip cargo test
#
# The live part runs `coord-client demo-two-peers`, which REGISTERS two throwaway peers on the
# server it is pointed at. Use the local dev coord (scripts/dev-servers.sh up), not production.
set -euo pipefail

DEPLOY_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
WORKSPACE_ROOT="$(cd "${DEPLOY_DIR}/../.." && pwd)"
cd "${WORKSPACE_ROOT}"

export RUSTFLAGS="${RUSTFLAGS:--D warnings}"

if [[ "${LIVE_ONLY:-0}" != "1" ]]; then
  echo "== ghalbol_coord: in-process API tests =="
  cargo test -p ghalbol_coord --test http_api
fi

echo "== build server + coord-client =="
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-${WORKSPACE_ROOT}/target}"
cargo build --release -p ghalbol_coord

COORD_URL="${COORD_URL:-}"
COORD_INSECURE_TLS="${COORD_INSECURE_TLS:-0}"

if [[ -z "${COORD_URL}" ]]; then
  echo "== live API smoke skipped (set COORD_URL to test a running server) =="
  echo "   Example: COORD_URL=http://127.0.0.1:18865 $0   (scripts/dev-servers.sh up first)"
  exit 0
fi

CLIENT="${CARGO_TARGET_DIR}/release/coord-client"
# -k must come before <base_url> (coord-client parse order).
CLIENT_ARGS=()
if [[ "${COORD_INSECURE_TLS}" == "1" ]]; then
  CLIENT_ARGS+=(-k)
fi
CLIENT_ARGS+=("${COORD_URL}")

run_client() {
  local subcmd="$1"
  echo ">> ${CLIENT} ${CLIENT_ARGS[*]} ${subcmd}"
  "${CLIENT}" "${CLIENT_ARGS[@]}" "${subcmd}"
}

echo "== live health: ${COORD_URL} =="
run_client health

echo "== live demo-two-peers: ${COORD_URL} =="
run_client demo-two-peers

echo "OK — coordination server smoke passed against ${COORD_URL}"
