#!/usr/bin/env bash
# GhalBol for Apple's store: dist/ghalbol-ios.ipa. Runs on a Mac with Xcode (docs/APPLE_STEPS.md).
#
#   scripts/package_ios.sh [--build-only | --built] [--upload]
#
#   --build-only  stop before the signing; --built  start there. So that no certificate is on the
#              machine while it builds.
#   --upload   has Apple check the package and sends it to App Store Connect. There it is a test
#              version at first: a person publishes it.
#
# Builds the app, looks for what the store refuses, and signs it. From the environment:
#   GHALBOL_IOS_SIGN     name of the certificate "Apple Distribution: …" in the Keychain
#   GHALBOL_IOS_PROFILE  file of the store's profile for com.ghalbol
#   APPLE_API_KEY_ID, APPLE_API_ISSUER   for --upload; the key itself is where altool looks for it
#                        (scripts/macos/use-certificate.sh puts it there)
# Without certificate and profile it stops after the check, with a sentence that says so.
#
# Written for the bash 3.2 that macOS has.
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"
UPLOAD=""
BUILD_ONLY=""
IS_BUILT=""
for option in "$@"; do
  case "$option" in
    --upload) UPLOAD=1 ;;
    --build-only) BUILD_ONLY=1 ;;
    --built) IS_BUILT=1 ;;
    *) echo "unknown option: $option" >&2; exit 1 ;;
  esac
done

[[ -n "$IS_BUILT" ]] || ./scripts/build_ios_app.sh
APP="$ROOT/dist/ios/GhalBol.app"
./scripts/ios/check-store.sh "$APP"
[[ -z "$BUILD_ONLY" ]] || exit 0

missing=""
[[ -n "${GHALBOL_IOS_SIGN:-}" ]] || missing="$missing GHALBOL_IOS_SIGN"
[[ -n "${GHALBOL_IOS_PROFILE:-}" ]] || missing="$missing GHALBOL_IOS_PROFILE"
if [[ -n "$missing" ]]; then
  echo "The app is built and checked, but not signed. Missing:$missing (docs/APPLE_STEPS.md)" >&2
  exit 3
fi

WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT
# The rights of the app are the ones that Apple wrote into the profile.
security cms -D -i "$GHALBOL_IOS_PROFILE" -o "$WORK/profile.plist"
plutil -extract Entitlements xml1 -o "$WORK/entitlements.plist" "$WORK/profile.plist"
right() { /usr/libexec/PlistBuddy -c "Print :$1" "$WORK/entitlements.plist" 2>/dev/null || true; }
[[ "$(right application-identifier)" == *.com.ghalbol ]] ||
  { echo "error: the profile is for \"$(right application-identifier)\", not for com.ghalbol" >&2; exit 1; }
[[ "$(right aps-environment)" == production ]] ||
  { echo "error: the profile does not allow signals from Apple's push service" >&2; exit 1; }
[[ "$(right get-task-allow)" == false ]] ||
  { echo "error: the profile is one for development, not for the store" >&2; exit 1; }
# A right that is asked for but not used makes the store ask back, and this one needs a website file.
/usr/libexec/PlistBuddy -c "Delete :com.apple.developer.associated-domains" "$WORK/entitlements.plist" 2>/dev/null || true

cp "$GHALBOL_IOS_PROFILE" "$APP/embedded.mobileprovision"
codesign --force --sign "$GHALBOL_IOS_SIGN" --timestamp=none --generate-entitlement-der \
  --entitlements "$WORK/entitlements.plist" "$APP"
codesign --verify --strict --verbose=2 "$APP"

IPA="$ROOT/dist/ghalbol-ios.ipa"
rm -f "$IPA"
mkdir "$WORK/Payload"
cp -R "$APP" "$WORK/Payload/"
(cd "$WORK" && /usr/bin/zip -qry -X "$IPA" Payload)
echo "Wrote dist/ghalbol-ios.ipa ($(du -h "$IPA" | awk '{print $1}'))"

[[ -n "$UPLOAD" ]] || exit 0
for step in --validate-app --upload-app; do
  xcrun altool $step -f "$IPA" -t ios --apiKey "${APPLE_API_KEY_ID:?}" --apiIssuer "${APPLE_API_ISSUER:?}"
done
