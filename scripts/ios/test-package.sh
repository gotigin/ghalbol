#!/usr/bin/env bash
# For test runs on GitHub: packs the app for the store with a certificate and a profile that only
# this Mac takes for real, so that everything but Apple's own check is tried without a membership.
set -euo pipefail
: "${GITHUB_ENV:?only for a test Mac: it changes what the Mac trusts}"
ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
cd "$ROOT"
WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT

echo "== Without a certificate it has to stop, and say why"
code=0
./scripts/package_ios.sh || code=$?
[[ $code == 3 ]] || { echo "FAILED  ended with $code" >&2; exit 1; }

echo "== Certificates in the form in which scripts/apple/setup.sh writes them"
new="$(brew --prefix openssl@3)/bin/openssl"
"$new" req -x509 -newkey rsa:2048 -nodes -days 2 -subj "/CN=Form" -keyout "$WORK/key" -out "$WORK/pem" 2>/dev/null
"$new" pkcs12 -export -legacy -inkey "$WORK/key" -in "$WORK/pem" -name form -passout pass:test -out "$WORK/form.p12"
security create-keychain -p test "$WORK/form.keychain-db"
security import "$WORK/form.p12" -k "$WORK/form.keychain-db" -P test
security delete-keychain "$WORK/form.keychain-db"

echo "== With them, the app of the first step"
./scripts/macos/test-certificate.sh
while read -r line; do export "${line?}"; done < <(grep '^GHALBOL_' "$GITHUB_ENV")
cat >"$WORK/profile.plist" <<'PROFILE'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>Name</key><string>Test</string>
<key>Entitlements</key><dict>
<key>application-identifier</key><string>TEST.com.ghalbol</string>
<key>com.apple.developer.team-identifier</key><string>TEST</string>
<key>aps-environment</key><string>production</string>
<key>beta-reports-active</key><true/>
<key>get-task-allow</key><false/>
<key>keychain-access-groups</key><array><string>TEST.*</string></array>
<key>com.apple.developer.associated-domains</key><string>*</string>
</dict></dict></plist>
PROFILE
/usr/bin/openssl smime -sign -nodetach -outform der -signer "$WORK/pem" -inkey "$WORK/key" \
  -in "$WORK/profile.plist" -out "$WORK/test.mobileprovision"
GHALBOL_IOS_SIGN="$GHALBOL_MAC_STORE_SIGN" GHALBOL_IOS_PROFILE="$WORK/test.mobileprovision" ./scripts/package_ios.sh --built

echo "== What is in the package"
unzip -q dist/ghalbol-ios.ipa -d "$WORK/out"
ls "$WORK/out/Payload/GhalBol.app" | grep -v '\.lproj$'
codesign --display --entitlements - "$WORK/out/Payload/GhalBol.app"
codesign --verify --strict "$WORK/out/Payload/GhalBol.app"
plutil -p "$WORK/out/Payload/GhalBol.app/Info.plist" | grep -E 'DT|Version|Icon'
