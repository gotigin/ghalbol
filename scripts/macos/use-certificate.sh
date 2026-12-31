#!/usr/bin/env bash
# For runs on GitHub: puts the certificates and Apple's key from the environment into a keychain of
# their own, and tells the next steps how package_macos.sh finds them. The Mac is thrown away
# afterwards. Prints none of them.
#
# APPLE_P12_PASSWORD opens these three files, given as base64. What is not there is left out:
#   APPLE_DEVELOPER_ID_P12   "Developer ID Application", for the .dmg
#   APPLE_DISTRIBUTION_P12   "Apple Distribution", for the app in Apple's store
#   APPLE_MAC_INSTALLER_P12  "3rd Party Mac Developer Installer", for the package that is uploaded
# APPLE_API_KEY (the text of the .p8 file of a team key), APPLE_API_KEY_ID and APPLE_API_ISSUER:
# without them the app is signed, but not checked by Apple.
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
for file in "${APPLE_DEVELOPER_ID_P12:-}" "${APPLE_DISTRIBUTION_P12:-}" "${APPLE_MAC_INSTALLER_P12:-}"; do
  [[ -n "$file" ]] || continue
  printf '%s' "$file" | base64 --decode >"$PLACE/certificate.p12"
  security import "$PLACE/certificate.p12" -k "$KEYCHAIN" -P "$APPLE_P12_PASSWORD" \
    -T /usr/bin/codesign -T /usr/bin/productbuild >/dev/null
done
# Without this macOS would ask on the screen whether codesign may use them.
security set-key-partition-list -S apple-tool:,apple: -s -k "$WORD" "$KEYCHAIN" >/dev/null
security list-keychains -d user -s "$KEYCHAIN" login.keychain-db

# tell <variable> <policy> <start of the certificate's name>
tell() {
  local name
  name="$(security find-identity -v -p "$2" "$KEYCHAIN" | sed -n "s/.*\"\\($3: .*\\)\"\$/\\1/p" | head -1)"
  [[ -n "$name" ]] || { echo "no valid certificate \"$3\"" >&2; security find-identity "$KEYCHAIN" >&2; exit 1; }
  echo "$1=$name" >>"$GITHUB_ENV"
  echo "ready: $3"
}
[[ -z "${APPLE_DEVELOPER_ID_P12:-}" ]] || tell GHALBOL_MAC_SIGN codesigning "Developer ID Application"
[[ -z "${APPLE_DISTRIBUTION_P12:-}" ]] || tell GHALBOL_MAC_STORE_SIGN codesigning "Apple Distribution"
[[ -z "${APPLE_MAC_INSTALLER_P12:-}" ]] || tell GHALBOL_MAC_INSTALLER basic "3rd Party Mac Developer Installer"

if [[ -z "${APPLE_API_KEY:-}" ]]; then
  echo "APPLE_API_KEY is missing: signed, but not checked by Apple"
  exit 0
fi
# Where altool looks for it.
KEY="$HOME/.appstoreconnect/private_keys/AuthKey_${APPLE_API_KEY_ID:?}.p8"
mkdir -p "$(dirname "$KEY")"
printf '%s\n' "$APPLE_API_KEY" >"$KEY"
xcrun notarytool store-credentials ghalbol --keychain "$KEYCHAIN" --key "$KEY" \
  --key-id "$APPLE_API_KEY_ID" --issuer "${APPLE_API_ISSUER:?}" >/dev/null
{
  echo "GHALBOL_MAC_NOTARY=ghalbol"
  echo "GHALBOL_MAC_KEYCHAIN=$KEYCHAIN"
} >>"$GITHUB_ENV"
echo "ready: Apple's check"
