#!/usr/bin/env bash
# For the release run on GitHub: puts the certificate and the key for Apple's check from the
# environment into a keychain of their own, and tells the next steps how package_macos.sh finds
# them. The test Mac is thrown away afterwards. Prints neither of them.
#
# Needs MAC_CERTIFICATE (the .p12 file as base64), MAC_CERTIFICATE_PASSWORD, MAC_NOTARY_KEY (the
# text of the .p8 file), MAC_NOTARY_KEY_ID and MAC_NOTARY_ISSUER (docs/MAC_PLAN.md).
set -euo pipefail
: "${GITHUB_ENV:?only for a run on GitHub}"
umask 077
PLACE="$(mktemp -d)"
trap 'rm -rf "$PLACE"' EXIT
KEYCHAIN="$RUNNER_TEMP/release.keychain-db"
WORD="$(openssl rand -hex 24)"
security create-keychain -p "$WORD" "$KEYCHAIN"
security set-keychain-settings -lut 21600 "$KEYCHAIN"
security unlock-keychain -p "$WORD" "$KEYCHAIN"

printf '%s' "$MAC_CERTIFICATE" | base64 --decode >"$PLACE/certificate.p12"
security import "$PLACE/certificate.p12" -k "$KEYCHAIN" -P "$MAC_CERTIFICATE_PASSWORD" -T /usr/bin/codesign >/dev/null
# Without this macOS would ask on the screen whether codesign may use it.
security set-key-partition-list -S apple-tool:,apple: -s -k "$WORD" "$KEYCHAIN" >/dev/null
security list-keychains -d user -s "$KEYCHAIN" login.keychain-db
NAME="$(security find-identity -v -p codesigning "$KEYCHAIN" | sed -n 's/.*"\(Developer ID Application: .*\)"$/\1/p' | head -1)"
[[ -n "$NAME" ]] || { echo "the certificate is not a valid \"Developer ID Application\"" >&2; exit 1; }

printf '%s\n' "$MAC_NOTARY_KEY" >"$PLACE/notary.p8"
xcrun notarytool store-credentials ghalbol --keychain "$KEYCHAIN" --key "$PLACE/notary.p8" \
  --key-id "$MAC_NOTARY_KEY_ID" --issuer "$MAC_NOTARY_ISSUER" >/dev/null
{
  echo "GHALBOL_MAC_SIGN=$NAME"
  echo "GHALBOL_MAC_NOTARY=ghalbol"
  echo "GHALBOL_MAC_KEYCHAIN=$KEYCHAIN"
} >>"$GITHUB_ENV"
