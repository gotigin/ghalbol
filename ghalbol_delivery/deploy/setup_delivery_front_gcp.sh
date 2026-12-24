#!/usr/bin/env bash
# Set up (or refresh) the public delivery front on the GCP coord VM:
#   nginx :55003 (TLS) -> 127.0.0.1:18770 -> reverse tunnel -> home mailbox 127.0.0.1:8770
#
# The Let's Encrypt cert for delivery.ghalbol.com is issued ON the VM with the HTTP-01 webroot
# challenge (port 80), so no DNS provider API or token is needed. certbot's own renewal timer
# on the VM renews it and reloads nginx.
#
# Run from the repo root on a machine with gcloud access (needs CERTBOT_EMAIL the first time):
#   CERTBOT_EMAIL=you@example.com ./ghalbol_delivery/deploy/setup_delivery_front_gcp.sh
#
# Needs: DNS A record delivery.ghalbol.com -> the VM's static IP, and the VM firewall open on
# TCP 80 and 55003.
set -euo pipefail

DEPLOY_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"

# --- GCP target (same VM as coord.ghalbol.com; see ghalbol_coord/deploy/deploy_server.sh) ---
GCP_PROJECT="${GCP_PROJECT:-ghalbolcoord}"
GCP_ZONE="${GCP_ZONE:-us-central1-a}"
GCP_INSTANCE="${GCP_INSTANCE:-instance-20260531-113442}"
HOST="delivery.ghalbol.com"
EMAIL="${CERTBOT_EMAIL:-}"
# --- end config ---

if ! command -v gcloud >/dev/null 2>&1; then
  echo "error: gcloud not found — install Google Cloud SDK" >&2
  exit 1
fi

GCLOUD=(--project="${GCP_PROJECT}" --zone="${GCP_ZONE}")

echo "== copy nginx config to ${GCP_INSTANCE} =="
gcloud compute scp "${DEPLOY_DIR}/nginx-delivery-gcp.conf" "${GCP_INSTANCE}:/tmp/ghalbol-delivery-gcp.conf" "${GCLOUD[@]}"

echo "== issue / check cert and reload nginx on the VM =="
gcloud compute ssh "${GCP_INSTANCE}" "${GCLOUD[@]}" -- \
  sudo env HOST="${HOST}" EMAIL="${EMAIL}" bash -s <<'REMOTE_EOF'
set -euo pipefail
LIVE="/etc/letsencrypt/live/${HOST}"
CONF="/etc/nginx/conf.d/ghalbol-delivery.conf"
WEBROOT="/var/www/certbot"

if ! command -v certbot >/dev/null 2>&1; then
  apt-get update -qq && apt-get install -y -qq certbot
fi
mkdir -p "${WEBROOT}/.well-known/acme-challenge"

if [[ ! -f "${LIVE}/fullchain.pem" ]]; then
  if [[ -z "${EMAIL}" ]]; then
    echo "error: no cert at ${LIVE} yet — rerun with CERTBOT_EMAIL=you@example.com" >&2
    exit 1
  fi
  # Port 80 must answer the ACME challenge. The older front (cert copied from home into
  # /etc/ghalbol/delivery) already serves the challenge path, so keep it running; on a fresh VM
  # put up a port-80-only config first (the TLS config cannot load without a cert).
  if [[ ! -f /etc/ghalbol/delivery/fullchain.pem ]]; then
  cat >"${CONF}" <<NGINX
server {
    listen 80;
    listen [::]:80;
    server_name ${HOST};
    location ^~ /.well-known/acme-challenge/ { root ${WEBROOT}; }
    location / { return 404; }
}
NGINX
  fi
  nginx -t
  systemctl reload nginx
  certbot certonly --webroot -w "${WEBROOT}" -d "${HOST}" \
    -m "${EMAIL}" --agree-tos --no-eff-email --non-interactive \
    --deploy-hook "systemctl reload nginx"
fi

cp /tmp/ghalbol-delivery-gcp.conf "${CONF}"
rm -f /tmp/ghalbol-delivery-gcp.conf
nginx -t
systemctl reload nginx
certbot renew --dry-run --cert-name "${HOST}" >/dev/null && echo "renewal dry run OK"
echo "OK — https://${HOST}:55003 served from ${LIVE}"
REMOTE_EOF
