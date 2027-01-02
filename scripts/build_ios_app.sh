#!/usr/bin/env bash
# GhalBol for iPhone: dist/ios/GhalBol.app. Runs on a Mac with Xcode (docs/IPHONE_PLAN.md).
#
#   scripts/build_ios_app.sh [--dev] [--simulator]
#
#   --dev         "GhalBol Dev": talks to the local dev servers only
#   --simulator   for the simulated iPhone of Xcode instead of a real one
#
# A real iPhone takes the app only after it is signed: scripts/package_ios.sh.
# Written for the bash 3.2 that macOS has.
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"
export GHALBOL_ROOT="$ROOT" GHALBOL_APP_DIR="$ROOT/apps/ghalbol"
source "$ROOT/scripts/desktop-resources.sh"
source "$ROOT/scripts/cargo-target-dir.sh"
source "$ROOT/scripts/makepad-text-patches.sh"

export GHALBOL_ENV=production
APP_ID=com.ghalbol LABEL=GhalBol PROFILE=release
TARGET=aarch64-apple-ios PLATFORM=iPhoneOS
while [[ $# -gt 0 ]]; do
  case "$1" in
    --dev) GHALBOL_ENV=development APP_ID=com.ghalbol.debug LABEL="GhalBol Dev" PROFILE=debug ;;
    --simulator) TARGET=aarch64-apple-ios-sim PLATFORM=iPhoneSimulator ;;
    *) echo "unknown option: $1" >&2; exit 1 ;;
  esac
  shift
done

# The oldest iOS it starts on. The same in Info.plist.
export IPHONEOS_DEPLOYMENT_TARGET=16.0
# aws-lc-sys builds for iPhone only with cmake.
export AWS_LC_SYS_CMAKE_BUILDER=1
VERSION="$(sed -n 's/^version = "\(.*\)"$/\1/p' "$GHALBOL_APP_DIR/Cargo.toml" | head -1)"
# Has to grow with every upload to the store: the same number as on Android.
BUILD="$(sed -n 's/^version_code = \([0-9]*\)$/\1/p' "$GHALBOL_APP_DIR/Cargo.toml" | head -1)"

if [[ "$PLATFORM" == iPhoneSimulator ]]; then
  # Built into the program, as Xcode does it: a simulated iPhone does not look at the signature.
  export GHALBOL_SIMULATOR_ENTITLEMENTS="$(cargo_target_dir)/simulator-entitlements"
  mkdir -p "$GHALBOL_SIMULATOR_ENTITLEMENTS"
  cp "$ROOT/scripts/ios/entitlements.plist" "$GHALBOL_SIMULATOR_ENTITLEMENTS/plain.plist"
  # On a real iPhone the profile brings it. Without it the Keychain refuses every key.
  plutil -insert application-identifier -string TEST.com.ghalbol "$GHALBOL_SIMULATOR_ENTITLEMENTS/plain.plist"
  xcrun derq query -f xml -i "$GHALBOL_SIMULATOR_ENTITLEMENTS/plain.plist" \
    -o "$GHALBOL_SIMULATOR_ENTITLEMENTS/der" --raw || echo "no derq: only the plain entitlements"
fi

"$ROOT/scripts/apply-ios-crate-patches.sh"
# The ones for touch, which scripts/apply-android-ux-bridge.sh explains, and the two for iOS alone.
MAKEPAD_TEXT_PATCHES+=(text_input_focus_on_tap check_box_change_on_tap keyboard_room_without_field
  ios_scene_and_links ios_text_of_each_field)
if [[ "$PROFILE" == release ]]; then
  ensure_makepad_text_patches --release --target "$TARGET"
  cargo build -p ghalbol_app --release --target "$TARGET"
else
  ensure_makepad_text_patches --target "$TARGET"
  cargo build -p ghalbol_app --target "$TARGET"
fi

OUT="$ROOT/dist/ios"
APP="$OUT/$LABEL.app"
rm -rf "$APP"
mkdir -p "$APP/makepad"
cp "$(cargo_target_dir)/$TARGET/$PROFILE/ghalbol-app" "$APP/ghalbol-app"
makepad_copy_desktop_resources "$APP/makepad"
cp "$ROOT/scripts/ios/PrivacyInfo.xcprivacy" "$APP/"
# The ringtones for Apple's call page, which takes them only from here.
cp "$GHALBOL_APP_DIR"/resources/ios/*.caf "$APP/"
printf 'APPL????' >"$APP/PkgInfo"
# The words of the notice that Apple's push service brings: iOS shows it without asking the app.
for file in "$ROOT"/ghalbol_core/translations/*.tsv; do
  language="$(basename "$file" .tsv)"
  words="$(sed -n "s/^notify_new_message$(printf '\t')//p" "$file")"
  [[ "$language" == zh ]] && language=zh-Hans
  [[ -n "$words" ]] || continue
  mkdir -p "$APP/$language.lproj"
  printf '"new_message" = "%s";\n' "$words" >"$APP/$language.lproj/Localizable.strings"
done
plutil -lint -s "$APP"/*.lproj/Localizable.strings
sed -e "s/@APP_ID@/$APP_ID/" -e "s/@LABEL@/$LABEL/" -e "s/@VERSION@/$VERSION/" -e "s/@BUILD@/$BUILD/" \
  -e "s/@OLDEST@/$IPHONEOS_DEPLOYMENT_TARGET/" -e "s/@PLATFORM@/$PLATFORM/" \
  "$ROOT/scripts/ios/Info.plist" >"$APP/Info.plist"

WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT
ICONS="$WORK/Assets.xcassets/AppIcon.appiconset"
mkdir -p "$ICONS"
# Without the black frame of the other systems' icon, and without transparency, which the store refuses.
cp "$GHALBOL_APP_DIR/resources/ios/icon_1024.png" "$ICONS/icon.png"
echo '{"info":{"author":"ghalbol","version":1}}' >"$WORK/Assets.xcassets/Contents.json"
echo '{"images":[{"filename":"icon.png","idiom":"universal","platform":"ios","size":"1024x1024"}],
  "info":{"author":"ghalbol","version":1}}' >"$ICONS/Contents.json"
xcrun actool "$WORK/Assets.xcassets" --compile "$APP" --app-icon AppIcon \
  --platform "$(echo "$PLATFORM" | tr '[:upper:]' '[:lower:]')" \
  --minimum-deployment-target "$IPHONEOS_DEPLOYMENT_TARGET" --target-device iphone \
  --output-partial-info-plist "$WORK/icon.plist" >"$WORK/actool" || { cat "$WORK/actool" >&2; exit 1; }
/usr/libexec/PlistBuddy -c "Merge $WORK/icon.plist" "$APP/Info.plist"
# With what it was built. Xcode writes this into every app, and the store looks at it.
SDK="$(echo "$PLATFORM" | tr '[:upper:]' '[:lower:]')"
fact() { xcrun --sdk "$SDK" "--show-sdk-$1"; }
XCODE="$(xcodebuild -version | awk '/^Xcode/ {split($2, v, "."); printf "%02d%d%d", v[1], v[2], v[3]}')"
XCODE_BUILD="$(xcodebuild -version | awk '/^Build/ {print $3}')"
while read -r name value; do
  /usr/libexec/PlistBuddy -c "Add :$name string $value" "$APP/Info.plist"
done <<FACTS
CFBundleIconName AppIcon
BuildMachineOSBuild $(sw_vers -buildVersion)
DTCompiler com.apple.compilers.llvm.clang.1_0
DTPlatformName $SDK
DTPlatformVersion $(fact version)
DTPlatformBuild $(fact build-version)
DTSDKName $SDK$(fact version)
DTSDKBuild $(fact build-version)
DTXcode $XCODE
DTXcodeBuild $XCODE_BUILD
FACTS
plutil -lint "$APP/Info.plist" "$APP/PrivacyInfo.xcprivacy"
[[ -f "$APP/Assets.car" ]] || { echo "error: the app has no icon" >&2; exit 1; }

# "Ad hoc": enough for the simulator.
codesign --force --sign - --timestamp=none "$APP"
echo "Wrote dist/ios/$LABEL.app $VERSION ($BUILD), $(du -sh "$APP" | awk '{print $1}')"
