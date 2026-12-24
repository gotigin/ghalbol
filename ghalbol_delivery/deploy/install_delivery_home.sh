#!/usr/bin/env bash
# Install home delivery server for delivery.ghalbol.com (user systemd, no root for server).
#
#   ./ghalbol_delivery/deploy/install_delivery_home.sh
#
# See DELIVERY_HOME.md.
set -euo pipefail

DEPLOY_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
WORKSPACE_ROOT="$(cd "${DEPLOY_DIR}/../.." && pwd)"

DELIVERY_USER="$(id -un)"
DELIVERY_BIN="/home/${DELIVERY_USER}/bin/ghalbol-delivery"
GHALBOL_DELIVERY_LISTEN="127.0.0.1:8770"

export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-${WORKSPACE_ROOT}/build/ghalbol_delivery-target}"
BIN="${CARGO_TARGET_DIR}/release/ghalbol-delivery"
DEST="${DELIVERY_BIN}"
UNIT_NAME="ghalbol-delivery"
USER_UNIT_DIR="${HOME}/.config/systemd/user"

render_unit() {
  sed -e "s|REPLACE_DELIVERY_USER|${DELIVERY_USER}|g" \
    -e "s|REPLACE_DELIVERY_BIN|${DELIVERY_BIN}|g" \
    -e "s|REPLACE_GHALBOL_DELIVERY_LISTEN|${GHALBOL_DELIVERY_LISTEN}|g" \
    "${DEPLOY_DIR}/ghalbol-delivery.user.service"
}

cd "${WORKSPACE_ROOT}"

echo "== build ghalbol_delivery (release) =="
export RUSTFLAGS="${RUSTFLAGS:--D warnings}"
cargo build --release -p ghalbol_delivery --bin ghalbol-delivery

if [[ ! -x "${BIN}" ]]; then
  echo "error: ${BIN} missing after build" >&2
  exit 1
fi

echo "== install binary -> ${DEST} =="
mkdir -p "$(dirname "${DEST}")"
cp "${BIN}" "${DEST}.new"
chmod +x "${DEST}.new"
mv "${DEST}.new" "${DEST}"

mkdir -p "${USER_UNIT_DIR}"
render_unit > "${USER_UNIT_DIR}/${UNIT_NAME}.service"
echo "wrote ${USER_UNIT_DIR}/${UNIT_NAME}.service"

for legacy in ghal-bol-delivery ghalbol-delivery-home; do
  if systemctl --user is-enabled --quiet "${legacy}.service" 2>/dev/null \
    || systemctl --user is-active --quiet "${legacy}.service" 2>/dev/null; then
    echo "stopping legacy unit ${legacy}.service (same ports as ${UNIT_NAME})"
    systemctl --user disable --now "${legacy}.service" || true
  fi
done

# Retired: GoDaddy DNS updater timer and UPnP helper from the old home-server setup.
for legacy in godaddy-ddns.timer godaddy-ddns.service upnp-home.timer upnp-home.service; do
  systemctl --user disable --now "${legacy}" 2>/dev/null || true
done

echo "== install reverse tunnel to GCP front =="
TUNNEL_KEY="${HOME}/.ssh/ghalbol-delivery-tunnel"
if [[ ! -f "${TUNNEL_KEY}" ]]; then
  mkdir -p "${HOME}/.ssh"
  chmod 700 "${HOME}/.ssh"
  ssh-keygen -t ed25519 -f "${TUNNEL_KEY}" -N "" -C "ghalbol-delivery-tunnel" >/dev/null
fi
sed -e "s|REPLACE_DELIVERY_USER|${DELIVERY_USER}|g" \
  -e "s|REPLACE_GCP_USER|mearaj|g" \
  -e "s|REPLACE_GCP_HOST|34.30.211.249|g" \
  "${DEPLOY_DIR}/ghalbol-delivery-tunnel.user.service" > "${USER_UNIT_DIR}/ghalbol-delivery-tunnel.service"

echo "== restart ${UNIT_NAME} =="
systemctl --user daemon-reload
systemctl --user enable "${UNIT_NAME}.service"
systemctl --user enable --now ghalbol-delivery-tunnel.service
systemctl --user restart "${UNIT_NAME}.service"
systemctl --user restart ghalbol-delivery-tunnel.service
sleep 2
if ! systemctl --user is-active --quiet "${UNIT_NAME}.service"; then
  echo "error: ${UNIT_NAME} failed to start" >&2
  systemctl --user status "${UNIT_NAME}.service" --no-pager >&2 || true
  exit 1
fi

echo ""
echo "OK - delivery on ${GHALBOL_DELIVERY_LISTEN}, tunnel to the GCP front"
echo "     First time only: add ${TUNNEL_KEY}.pub to the GCP VM user's authorized_keys,"
echo "     and set up the front: ./ghalbol_delivery/deploy/setup_delivery_front_gcp.sh"
echo "     Check: ./ghalbol_delivery/deploy/verify_delivery.sh"
