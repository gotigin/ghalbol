#!/usr/bin/env bash
# GhalBol for the Mac: dist/macos/GhalBol.app and, for the release, dist/ghalbol-macos.dmg.
# Runs on a Mac with Xcode's command line tools (docs/MAC_PLAN.md).
#
#   scripts/package_macos.sh [--dev] [--store] [--build-only | --built] [--target <rust target>]...
#
#   --dev     "GhalBol Dev": talks to the local dev servers only, no .dmg
#   --store   with the sandbox of the Mac App Store: dist/macos-store/GhalBol.app, and a .pkg
#   --build-only  stop before the packages; --built  start there. So that no certificate is on the
#             machine while it builds.
#   --target  aarch64-apple-darwin or x86_64-apple-darwin. Without it: both, in one app.
#
# Signing: GHALBOL_MAC_SIGN names the certificate in the Keychain. Without it the app is signed
# "ad hoc": it runs on the Mac that built it, and is not to be given to anybody.
# GHALBOL_MAC_NOTARY names the profile that `xcrun notarytool store-credentials` made; the .dmg is
# then checked by Apple, and the answer is attached to it. GHALBOL_MAC_KEYCHAIN: the keychain file
# that holds the profile, if it is not the usual one.
# With --store: GHALBOL_MAC_STORE_SIGN for the app, GHALBOL_MAC_INSTALLER for the package that is
# uploaded (dist/ghalbol-macos.pkg), GHALBOL_MAC_PROFILE the file of the store's profile.
#
# Written for the bash 3.2 that macOS has.
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"
export GHALBOL_ROOT="$ROOT" GHALBOL_APP_DIR="$ROOT/apps/ghalbol"
source "$ROOT/scripts/desktop-resources.sh"
source "$ROOT/scripts/cargo-target-dir.sh"
source "$ROOT/scripts/makepad-text-patches.sh"

export GHALBOL_ENV=production
APP_ID=com.ghalbol LABEL=GhalBol PROFILE=release STORE="" BUILD_ONLY="" IS_BUILT=""
TARGETS=()
while [[ $# -gt 0 ]]; do
  case "$1" in
    --dev) GHALBOL_ENV=development APP_ID=com.ghalbol.debug LABEL="GhalBol Dev" PROFILE=debug ;;
    --store) STORE=1 ;;
    --build-only) BUILD_ONLY=1 ;;
    --built) IS_BUILT=1 ;;
    --target) TARGETS+=("${2:?--target needs a name}"); shift ;;
    *) echo "unknown option: $1" >&2; exit 1 ;;
  esac
  shift
done
[[ ${#TARGETS[@]} -gt 0 ]] || TARGETS=(aarch64-apple-darwin x86_64-apple-darwin)

# The oldest macOS it starts on. The same in Info.plist.
export MACOSX_DEPLOYMENT_TARGET=12.0
# Fonts and pictures come from the app's own Resources folder.
export MAKEPAD=apple_bundle MAKEPAD_PACKAGE_DIR=.
export RUSTFLAGS="${RUSTFLAGS:--D warnings}"
VERSION="$(sed -n 's/^version = "\(.*\)"$/\1/p' "$GHALBOL_APP_DIR/Cargo.toml" | head -1)"
# Has to grow with every upload to the store: the same number as on Android.
BUILD="$(sed -n 's/^version_code = \([0-9]*\)$/\1/p' "$GHALBOL_APP_DIR/Cargo.toml" | head -1)"

BUILT=()
for target in "${TARGETS[@]}"; do
  BUILT+=("$(cargo_target_dir)/$target/$PROFILE/ghalbol-app")
  [[ -z "$IS_BUILT" ]] || continue
  # Not every one of our patches is for a Mac, but the ones for text are.
  if [[ "$PROFILE" == release ]]; then
    ensure_makepad_text_patches --release --target "$target"
    cargo build -p ghalbol_app --release --target "$target"
  else
    ensure_makepad_text_patches --target "$target"
    cargo build -p ghalbol_app --target "$target"
  fi
done
[[ -z "$BUILD_ONLY" ]] || exit 0

OUT="$ROOT/dist/macos${STORE:+-store}"
APP="$OUT/$LABEL.app"
rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
lipo -create -output "$APP/Contents/MacOS/ghalbol-app" "${BUILT[@]}"
makepad_copy_desktop_resources "$APP/Contents/Resources"
printf 'APPL????' >"$APP/Contents/PkgInfo"

ICONS="$(mktemp -d)"
trap 'rm -rf "$ICONS"' EXIT
mkdir "$ICONS/AppIcon.iconset"
for size in 16 32 128 256 512; do
  sips -z $size $size "$GHALBOL_APP_DIR/resources/icon_1024.png" \
    --out "$ICONS/AppIcon.iconset/icon_${size}x${size}.png" >/dev/null
  sips -z $((size * 2)) $((size * 2)) "$GHALBOL_APP_DIR/resources/icon_1024.png" \
    --out "$ICONS/AppIcon.iconset/icon_${size}x${size}@2x.png" >/dev/null
done
iconutil -c icns "$ICONS/AppIcon.iconset" -o "$APP/Contents/Resources/AppIcon.icns"

sed -e "s/@APP_ID@/$APP_ID/" -e "s/@LABEL@/$LABEL/" -e "s/@VERSION@/$VERSION/" -e "s/@BUILD@/$BUILD/" \
  -e "s/@OLDEST@/$MACOSX_DEPLOYMENT_TARGET/" "$ROOT/scripts/macos/Info.plist" >"$APP/Contents/Info.plist"
plutil -lint "$APP/Contents/Info.plist"

SIGN="${GHALBOL_MAC_SIGN:-}"
[[ -z "$STORE" ]] || SIGN="${GHALBOL_MAC_STORE_SIGN:-}"
STAMP="--timestamp=none"
[[ -z "$SIGN" ]] || STAMP=--timestamp
# Apple wants them without comments.
ENTITLEMENTS="$ICONS/entitlements.plist"
plutil -convert xml1 -o "$ENTITLEMENTS" "$ROOT/scripts/macos/entitlements${STORE:+-store}.plist"
if [[ -n "$STORE" && -n "${GHALBOL_MAC_PROFILE:-}" ]]; then
  cp "$GHALBOL_MAC_PROFILE" "$APP/Contents/embedded.provisionprofile"
  # The two that tie the app to its profile.
  security cms -D -i "$GHALBOL_MAC_PROFILE" >"$ICONS/profile.plist"
  TEAM="$(plutil -extract TeamIdentifier.0 raw "$ICONS/profile.plist")"
  /usr/libexec/PlistBuddy -c "Add :com.apple.application-identifier string $TEAM.$APP_ID" \
    -c "Add :com.apple.developer.team-identifier string $TEAM" "$ENTITLEMENTS"
fi
# The store refuses files with the mark of a download.
xattr -cr "$APP"
codesign --force --options runtime "$STAMP" --entitlements "$ENTITLEMENTS" --sign "${SIGN:--}" "$APP"
codesign --verify --strict --verbose=2 "$APP"
echo "Wrote ${APP#"$ROOT/"} $VERSION ($BUILD): $(lipo -archs "$APP/Contents/MacOS/ghalbol-app"), signed by ${SIGN:-nobody}"

if [[ -n "$STORE" ]]; then
  PKG="$ROOT/dist/ghalbol-macos.pkg"
  rm -f "$PKG"
  if [[ -n "${GHALBOL_MAC_INSTALLER:-}" ]]; then
    productbuild --component "$APP" /Applications --sign "$GHALBOL_MAC_INSTALLER" "$PKG"
  else
    productbuild --component "$APP" /Applications "$PKG"
  fi
  echo "Wrote ${PKG#"$ROOT/"}"
  exit 0
fi
[[ "$GHALBOL_ENV" == production ]] || exit 0

DMG="$ROOT/dist/ghalbol-macos.dmg"
STAGE="$ICONS/dmg"
mkdir "$STAGE"
cp -R "$APP" "$STAGE/"
ln -s /Applications "$STAGE/Applications"
rm -f "$DMG"
hdiutil create -quiet -volname GhalBol -srcfolder "$STAGE" -format UDZO "$DMG"
if [[ -n "${GHALBOL_MAC_SIGN:-}" ]]; then
  codesign --sign "$GHALBOL_MAC_SIGN" --timestamp "$DMG"
fi
if [[ -n "${GHALBOL_MAC_NOTARY:-}" ]]; then
  xcrun notarytool submit "$DMG" --keychain-profile "$GHALBOL_MAC_NOTARY" \
    ${GHALBOL_MAC_KEYCHAIN:+--keychain "$GHALBOL_MAC_KEYCHAIN"} --wait
  xcrun stapler staple "$DMG"
fi
# For the website: installed copies compare their version with it (update_check.rs).
echo "$VERSION" >"$ROOT/dist/mac-version.txt"
echo "Wrote dist/ghalbol-macos.dmg ($(du -h "$DMG" | awk '{print $1}'))"
