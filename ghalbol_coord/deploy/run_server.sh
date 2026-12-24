#!/usr/bin/env bash
# Local dev — run ghalbol_coord alone on this machine. For the whole dev stack (coord +
# delivery, what development builds of the app use) prefer `scripts/dev-servers.sh up`.
#
# Config: ghalbol_coord/.env.development (copy from .env.development.example once).
# Refuses to start without GHALBOL_COORD_PUBLIC_URL (bridge connect_url; without it the
# server would hand clients wss://coord.ghalbol.com) and without an explicit GHALBOL_COORD_DB
# outside the production data roots (the binary's default database path).
# Also refuses the production / reserved ports.
#
#   ./ghalbol_coord/deploy/run_server.sh
set -euo pipefail

DEPLOY_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
SERVER_DIR="$(cd "${DEPLOY_DIR}/.." && pwd)"
WORKSPACE_ROOT="$(cd "${DEPLOY_DIR}/../.." && pwd)"
# shellcheck source=load_env.sh
source "${DEPLOY_DIR}/load_env.sh"
# shellcheck source=../../scripts/dev-guards.sh
source "${WORKSPACE_ROOT}/scripts/dev-guards.sh"
load_server_env "${SERVER_DIR}" ".env.development"

if [[ -z "${GHALBOL_COORD_PUBLIC_URL:-}" ]]; then
  echo "refusing: set GHALBOL_COORD_PUBLIC_URL (e.g. http://127.0.0.1:18865) in ${SERVER_DIR}/.env.development — bridge connect_url is built from it" >&2
  exit 1
fi
ghalbol_dev_check_public_url "${GHALBOL_COORD_PUBLIC_URL}" GHALBOL_COORD_PUBLIC_URL || exit 1

DB="${GHALBOL_COORD_DB:-${GHALBOL_SERVER_DB:-}}"
if [[ -z "${DB}" ]]; then
  echo "refusing: set GHALBOL_COORD_DB (e.g. .dev/coord/coord.db) in ${SERVER_DIR}/.env.development — the default path is production data" >&2
  exit 1
fi
case "${DB}" in
  /*) ;;
  *) DB="${WORKSPACE_ROOT}/${DB}" ;;
esac
ghalbol_dev_refuse_prod_path "${DB}" GHALBOL_COORD_DB || exit 1
export GHALBOL_COORD_DB="${DB}"
unset GHALBOL_SERVER_DB

# Loopback by default. Phones on Wi-Fi need a routable bind (0.0.0.0:18865) and a matching
# GHALBOL_COORD_PUBLIC_URL on the LAN address.
LISTEN="${GHALBOL_COORD_LISTEN:-${GHALBOL_SERVER_LISTEN:-127.0.0.1:18865}}"
ghalbol_dev_refuse_port "${LISTEN##*:}" GHALBOL_COORD_LISTEN || exit 1
export GHALBOL_COORD_LISTEN="${LISTEN}"
unset GHALBOL_SERVER_LISTEN

export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-${WORKSPACE_ROOT}/build/ghalbol_coord-target}"
BIN="${CARGO_TARGET_DIR}/release/ghalbol-coord"

cd "${WORKSPACE_ROOT}"

need_build=0
if [[ ! -x "${BIN}" ]]; then
  need_build=1
elif [[ "${WORKSPACE_ROOT}/Cargo.toml" -nt "${BIN}" ]] \
  || [[ "${WORKSPACE_ROOT}/ghalbol_coord/Cargo.toml" -nt "${BIN}" ]]; then
  need_build=1
elif find "${WORKSPACE_ROOT}/ghalbol_coord/src" -name '*.rs' -newer "${BIN}" -print -quit | grep -q .; then
  need_build=1
fi

if [[ "${need_build}" -eq 1 ]]; then
  export RUSTFLAGS="${RUSTFLAGS:--D warnings}"
  cargo build --release -p ghalbol_coord --bin ghalbol-coord
fi

if [[ ! -x "${BIN}" ]]; then
  echo "error: ${BIN} missing after build" >&2
  exit 1
fi

mkdir -p "$(dirname "${GHALBOL_COORD_DB}")"
echo "coord listen: ${GHALBOL_COORD_LISTEN}  public base: ${GHALBOL_COORD_PUBLIC_URL}  db: ${GHALBOL_COORD_DB}" >&2
exec "${BIN}"
