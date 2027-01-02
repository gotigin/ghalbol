#!/usr/bin/env bash
# Looks into a finished GhalBol.app for the things that Apple's store refuses at the upload or asks
# about afterwards. Needs no account.
#
#   scripts/ios/check-store.sh dist/ios/GhalBol.app
set -uo pipefail
APP="${1:?the .app}"
PROGRAM="$APP/ghalbol-app"
FAILED=0
good() { echo "ok      $*"; }
bad() { echo "FAILED  $*"; FAILED=1; }
is() { local name="$1"; shift; if "$@" >/dev/null 2>&1; then good "$name"; else bad "$name"; fi; }
said() { plutil -extract "$1" raw "$APP/Info.plist" 2>/dev/null; }

[[ "$(said CFBundleIdentifier)" == com.ghalbol ]] && good "com.ghalbol" || bad "is \"$(said CFBundleIdentifier)\""
[[ "$(said CFBundleShortVersionString)" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ && "$(said CFBundleVersion)" =~ ^[0-9]+$ ]] &&
  good "version $(said CFBundleShortVersionString) ($(said CFBundleVersion))" || bad "version"
for key in NSCameraUsageDescription NSMicrophoneUsageDescription NSFaceIDUsageDescription \
  NSLocalNetworkUsageDescription UILaunchScreen DTSDKName DTPlatformVersion DTXcode CFBundleIconName; do
  is "Info.plist has $key" plutil -type "$key" "$APP/Info.plist"
done

[[ "$(lipo -archs "$PROGRAM")" == arm64 ]] && good "for arm64 only" || bad "processors: $(lipo -archs "$PROGRAM")"
MADE="$(xcrun vtool -show-build "$PROGRAM")"
SDK="$(awk '$1 == "sdk" {print $2}' <<<"$MADE")"
[[ "$MADE" == *"platform IOS"* && "${SDK%%.*}" -ge 26 ]] && good "built for iPhone with SDK $SDK" || bad "built with: $MADE"
OLDEST="$(awk '$1 == "minos" {print $2}' <<<"$MADE")"
[[ "$OLDEST" == "$(said MinimumOSVersion)" ]] && good "starts on iOS $OLDEST and newer" ||
  bad "the program says iOS $OLDEST, Info.plist $(said MinimumOSVersion)"
OTHERS="$(otool -L "$PROGRAM" | awk 'NR > 1 {print $1}' | grep -vE '^(/System/Library/Frameworks|/usr/lib)/')"
[[ -z "$OTHERS" ]] && good "uses only Apple's public libraries" || bad "libraries: $OTHERS"

# Functions for which Apple wants a reason in PrivacyInfo.xcprivacy
# (developer.apple.com/documentation/bundleresources/describing-use-of-required-reason-api).
USED="$(nm -u "$PROGRAM" 2>/dev/null; otool -v -s __TEXT __objc_methname "$PROGRAM" 2>/dev/null)"
reason() { # <kind> <pattern of what belongs to it>
  local found
  found="$(grep -oE "$2" <<<"$USED" | sort -u | tr '\n' ' ')"
  if [[ -z "$found" ]]; then
    good "$1: not used"
  elif grep -q "NSPrivacyAccessedAPICategory$1<" "$APP/PrivacyInfo.xcprivacy"; then
    good "$1: reason given for $found"
  else
    bad "$1: no reason given for $found"
  fi
}
reason FileTimestamp '\b_(f?stat|lstat|fstatat|getattrlist|fgetattrlist|getattrlistat|getattrlistbulk)$|\b(creationDate|modificationDate|fileModificationDate)$'
reason SystemBootTime '\b_mach_absolute_time$|\bsystemUptime$'
reason DiskSpace '\b_f?statv?fs$|\bvolumeAvailableCapacity[A-Za-z]*'
reason ActiveKeyboards '\bactiveInputModes$'
reason UserDefaults '\b_OBJC_CLASS_\$_NSUserDefaults$|\bstandardUserDefaults$'

# Our own servers only.
grep -aqE '127\.0\.0\.1:188(65|70)' "$PROGRAM" && bad "knows the servers for development" || good "no servers for development"
SIZE="$(du -sm "$APP" | awk '{print $1}')"
[[ "$SIZE" -lt 200 ]] && good "$SIZE MB, less than what mobile data loads without a question (200)" || bad "$SIZE MB"
exit $FAILED
