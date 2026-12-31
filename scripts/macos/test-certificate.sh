#!/usr/bin/env bash
# For test runs on GitHub: makes certificates that only this Mac trusts, with the names of Apple's,
# so that signing goes the way of a release (use-certificate.sh) up to what only Apple can do.
set -euo pipefail
: "${GITHUB_ENV:?only for a test Mac: it changes what the Mac trusts}"
PLACE="$(mktemp -d)"
trap 'rm -rf "$PLACE"' EXIT
export APPLE_P12_PASSWORD=test
# make <name> <use>: prints the .p12 file as base64
make() {
  printf '%s\n' '[req]' 'distinguished_name=name' 'x509_extensions=use' 'prompt=no' '[name]' "CN=$1" \
    '[use]' 'basicConstraints=critical,CA:false' 'keyUsage=critical,digitalSignature' \
    "extendedKeyUsage=critical,$2" >"$PLACE/request"
  # macOS's own: the .p12 files of newer ones can't be read by its keychain.
  /usr/bin/openssl req -x509 -newkey rsa:2048 -nodes -days 2 -config "$PLACE/request" \
    -keyout "$PLACE/key" -out "$PLACE/certificate" 2>/dev/null
  sudo security add-trusted-cert -d -r trustRoot -k /Library/Keychains/System.keychain "$PLACE/certificate" >&2
  /usr/bin/openssl pkcs12 -export -inkey "$PLACE/key" -in "$PLACE/certificate" -name "$1" -passout pass:test | base64
}
APPLE_DEVELOPER_ID_P12="$(make "Developer ID Application: Test (TEST)" codeSigning)"
APPLE_DISTRIBUTION_P12="$(make "Apple Distribution: Test (TEST)" codeSigning)"
# 1.2.840.113635.100.4.9: "signs packages for the Mac App Store"
APPLE_MAC_INSTALLER_P12="$(make "3rd Party Mac Developer Installer: Test (TEST)" 1.2.840.113635.100.4.9)"
export APPLE_DEVELOPER_ID_P12 APPLE_DISTRIBUTION_P12 APPLE_MAC_INSTALLER_P12
"$(dirname "$0")/use-certificate.sh"
