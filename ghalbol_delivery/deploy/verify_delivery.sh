#!/usr/bin/env bash
# Operator check for delivery.ghalbol.com (run on the home PC that keeps the mailbox).
# Home mailbox on loopback, reverse tunnel up, public front on the GCP VM answering.
#
#   ./ghalbol_delivery/deploy/verify_delivery.sh
set -euo pipefail

HOST="delivery.ghalbol.com"
HTTPS_PORT="55003"

failures=0
note() { echo ">> $*"; }
pass() { echo "PASS - $*"; }
fail() { echo "FAIL - $*" >&2; failures=$((failures + 1)); }

note "delivery on 127.0.0.1:8770"
if curl -fsS --connect-timeout 5 "http://127.0.0.1:8770/health" >/dev/null; then
  pass "http://127.0.0.1:8770/health"
else
  fail "http://127.0.0.1:8770/health - run install_delivery_home.sh"
fi

note "reverse tunnel to the GCP front"
if systemctl --user is-active --quiet ghalbol-delivery-tunnel.service; then
  pass "ghalbol-delivery-tunnel.service active"
else
  fail "ghalbol-delivery-tunnel.service not active - systemctl --user status ghalbol-delivery-tunnel"
fi

note "public https://${HOST}:${HTTPS_PORT}/health (GCP front -> tunnel -> this PC)"
if HEALTH_JSON="$(curl -fsS --connect-timeout 10 "https://${HOST}:${HTTPS_PORT}/health")"; then
  pass "https://${HOST}:${HTTPS_PORT}/health"
  if command -v jq >/dev/null 2>&1; then
    echo "     $(echo "${HEALTH_JSON}" | jq -c '{ok, instance_id, schema_version, pending_messages}')"
  fi
else
  fail "https://${HOST}:${HTTPS_PORT}/health - check the tunnel and setup_delivery_front_gcp.sh"
fi

echo ""
if [[ "${failures}" -eq 0 ]]; then
  echo "OK - ${HOST} delivery ready (WSS wss://${HOST}:${HTTPS_PORT}/v1/ws)."
  exit 0
fi

echo "FAILED - ${failures} check(s)." >&2
exit 1
