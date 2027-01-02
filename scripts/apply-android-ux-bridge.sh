#!/usr/bin/env bash
# Put GhalBol's Android parts into the Makepad checkout the app is built from
# (rev 1f60033 under ~/.cargo/git/checkouts). Called by build_android_app.sh before it packages.
#
# Files that the web build leaves alone are made anew on every run, from Makepad's own version plus
# our parts, so a part that has changed here can never stay old there. If a part no longer fits,
# the script stops before it touches the checkout. Files that the web build patches too are patched
# in place; one that has neither the old nor the new text stops the script as well.
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
REV="${GHALBOL_MAKEPAD_REV:-1f60033ed3b1158cb7bf93accf1c91e0166c9373}"
PATCHES="$ROOT/patches/makepad"
# shellcheck source=makepad-text-patches.sh
source "$ROOT/scripts/makepad-text-patches.sh"
CHECKOUTS="${CARGO_HOME:-$HOME/.cargo}/git/checkouts"

die() {
  echo "error: Android bridge: $*" >&2
  exit 1
}

MAKEPAD_ROOT=""
for d in "$CHECKOUTS"/makepad-*/"${REV:0:7}"*; do
  if [[ -d "$d/platform" ]]; then
    MAKEPAD_ROOT="$d"
    break
  fi
done
[[ -n "$MAKEPAD_ROOT" ]] || die "Makepad $REV is not under $CHECKOUTS. Run 'cargo fetch' in $ROOT first."
mgit() { git -C "$MAKEPAD_ROOT" "$@"; }
mgit cat-file -e "$REV^{commit}" 2>/dev/null ||
  die "$MAKEPAD_ROOT has no git history to start from. Delete that folder and run 'cargo fetch'."

echo "Ghalbol Android UX bridge → $MAKEPAD_ROOT"

ANDROID=tools/cargo_makepad/src/android
JAVA_DIR=$ANDROID/java/dev/makepad/android
ACTIVITY=$JAVA_DIR/MakepadActivity.java
COMPILE_RS=$ANDROID/compile.rs
SDK_RS=$ANDROID/sdk.rs

# android_stale_show_ime: a keyboard closed with Back must not be raised again by a queued request.
# text_input_focus_on_tap: a finger that scrolls from a text field must not open the keyboard.
# check_box_change_on_tap: nor may one that scrolls from a switch change it.
# keyboard_room_without_field: the page makes room for the keyboard also when no field is known yet.
# first_screen_shaders: the first screen waits only for the GL programs it draws with; threads compile
# them, and the others behind it. An old tablet took minutes for all of them.
# android_text_without_curves: the text program leaves out drawing letters from their curves (loops for
# up to 16 points per pixel), as on Linux. Android never uses it, and an old tablet compiled it for 45 s.
# android_window_made_anew: when Android closes the window and opens the next at once in the same process,
# the next one waits until the drawing thread of the last has ended, which swallowed its first messages.
# android_rest_out_of_sight: without a window in sight the drawing loop ticks 4 times a second, not at the
# pace of the screen, which used the processor day and night.
# android_file_answer_kept: the answer of a file dialog waits for the new window when Android has closed
# the one that asked. A new document gets its exact type.
# android_display_size: a new display size counts as soon as the app is in front again.
# android_touch_cancelled: a finger that a gesture of Android takes away, such as Back, counts as lifted
# beside everything. Its widget held it for good, and the next tap did nothing.
# arm32_no_gap_in_draw_vars: on 32-bit ARM the numbers of every letter were read one place too early: no text.
# packed_fonts: the fonts in the package are packed smaller (tools/font-pack), and the app opens them.
# aab_resource_numbers: the app in a Play bundle finds its resources (docs/PUBLISH_PLAY_STORE.md).
OWN_PATCHES=(mouse_back_button android_back_and_shader_ghalbol_1f60033 android_stale_show_ime
  first_screen_shaders android_text_without_curves text_input_focus_on_tap check_box_change_on_tap
  keyboard_room_without_field aab_resource_numbers android_window_made_anew android_display_size
  android_file_answer_kept android_rest_out_of_sight android_touch_cancelled
  arm32_no_gap_in_draw_vars packed_fonts)
# Also patches of every platform, in a file that is made anew here.
OWN_PATCHES+=(field_hint_fits shown_password_as_typed read_only_text_whole read_only_text_menu
  menu_of_the_field_in_focus)
# apply-makepad-web-patches.sh patches the files of these as well.
SHARED_PATCHES=(android_slug_msdf_first_paint)
for name in "${MAKEPAD_TEXT_PATCHES[@]}"; do
  [[ " ${OWN_PATCHES[*]} " == *" $name "* ]] || SHARED_PATCHES+=("$name")
done

# --- 1. Make our files in WORK -------------------------------------------------------------------
WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT
from_makepad() {
  [[ -f "$WORK/$1" ]] && return
  mkdir -p "$WORK/$(dirname "$1")"
  mgit show "$REV:$1" >"$WORK/$1" || die "Makepad $REV has no $1"
}
for name in "${OWN_PATCHES[@]}"; do
  p="$PATCHES/$name.rs.patch"
  # A file that the patch itself adds has no "--- a/" line.
  while IFS= read -r f; do from_makepad "$f"; done < <(sed -n 's|^--- a/\([^\t]*\).*|\1|p' "$p")
  (cd "$WORK" && GIT_CEILING_DIRECTORIES="$(dirname "$WORK")" git apply "$p") ||
    die "$name.rs.patch does not fit Makepad $REV"
done
for f in "$ACTIVITY" "$COMPILE_RS" "$SDK_RS"; do from_makepad "$f"; done

# edit <file> <what> <expected text> <command…>: pass the file through a command, and check that
# it worked.
edit() {
  local file="$WORK/$1" what="$2" expected="$3"
  shift 3
  "$@" <"$file" >"$file.new" && mv -f "$file.new" "$file"
  grep -qF -- "$expected" "$file" || die "$what does not fit ${file##*/} of $REV"
}

# after_back <snippet> <expected text>: insert methods below onBackPressed (its closing brace
# follows the MakepadNative call).
after_back() {
  # shellcheck disable=SC2016
  edit "$ACTIVITY" "$1" "$2" awk -v snip="$PATCHES/$1" '
    { print }
    /^        MakepadNative\.onBackPressed\(\);$/ { armed = 1; next }
    armed && /^    }$/ { while ((getline l < snip) > 0) print l; armed = 0 }
  '
}

# before <line start> <snippet> <expected text>: insert above a line and its annotations, which
# must stay with it.
before() {
  # shellcheck disable=SC2016
  edit "$ACTIVITY" "$2" "$3" awk -v start="$1" -v snip="$PATCHES/$2" '
    /^    @/ { held = held $0 "\n"; next }
    index($0, start) == 1 && !done { while ((getline l < snip) > 0) print l; done = 1 }
    { printf "%s", held; held = ""; print }
  '
}

# A window that is made again must not open the chat of an old tap.
edit "$ACTIVITY" "old tap on a notice" '        GhalbolChatNotices.windowMade(this, savedInstanceState);' \
  sed 's|^        super\.onCreate(savedInstanceState);$|&\n        GhalbolChatNotices.windowMade(this, savedInstanceState);|'
after_back MakepadActivity-move-task-back.java 'public void moveTaskToBackFromNative()'
# One half in MakepadSurface (its fields are private), one in the activity.
before '    // Configure keyboard settings - called from Rust' MakepadSurface-leave-secret-field.java \
  '    void leaveSecretField()'
after_back MakepadActivity-leave-secret-field.java 'public void leaveSecretField()'
# A gesture of Android's own takes the fingers away (ACTION_CANCEL). The Rust side hears that they were
# lifted (android_touch_cancelled). Whoever has to tell the two apart, such as a voice note, asks this count.
# shellcheck disable=SC2016
edit "$ACTIVITY" "lost touches" 'sTouchesLost++;' perl -0pe \
  's{(    \@Override\n    public boolean onTouch\(View view, MotionEvent event\) \{\n)}{    static volatile int sTouchesLost;\n\n$1        if (event.getActionMasked() == MotionEvent.ACTION_CANCEL) {\n            sTouchesLost++;\n        }\n}'
after_back MakepadActivity-touches-lost.java 'public int touchesLost()'
after_back MakepadActivity-secret-shown.java 'public void secretShown(final boolean shown)'
edit "$ACTIVITY" "leaving the front" '        coverSecret();' \
  sed 's|^        prepareSurfaceSnapshotOverlayForPause();$|        coverSecret();\n&|'
edit "$ACTIVITY" "coming to the front" '        if (hasWindowFocus()) uncoverSecret();' \
  sed 's|^        MakepadNative\.activityOnResume();$|        if (hasWindowFocus()) uncoverSecret();\n&|'
# shellcheck disable=SC2016
edit "$ACTIVITY" "window focus" '            uncoverSecret();' perl -0pe \
  's{(        super\.onWindowFocusChanged\(hasFocus\);\n)}{$1        if (hasFocus) {\n            uncoverSecret();\n        } else {\n            coverSecret();\n        }\n}'
# The answer of a file dialog can come to a new activity (see android_file_answer_kept).
edit "$ACTIVITY" "file dialog requests" 'private static final HashSet<Integer> mFileDialogRequests' \
  sed 's|private final HashSet<Integer> mFileDialogRequests|private static final HashSet<Integer> mFileDialogRequests|'
after_back MakepadActivity-remove-document.java 'private void removeEmptyDocument('
edit "$ACTIVITY" "document without content" '        removeEmptyDocument(requestCode, resultCode, data);' \
  sed 's|^        //% MAIN_ACTIVITY_ON_ACTIVITY_RESULT$|        removeEmptyDocument(requestCode, resultCode, data);\n&|'
# With its content provider, which AndroidManifest.xml.template names.
after_back MakepadActivity-open-file.java 'class OpenFileProvider'

# The surface answers "handled" for every key while it has key focus, and the Rust side leaves
# Back to onBackPressed (one Back, one step). Without this, Back does nothing at all.
# shellcheck disable=SC2016
edit "$ACTIVITY" "Back key" 'Ghalbol: Back goes to onBackPressed' awk '
  { print }
  $0 == "    public boolean onKey(View v, int keyCode, KeyEvent event) {" {
    print "        // Ghalbol: Back goes to onBackPressed"
    print "        if (keyCode == KeyEvent.KEYCODE_BACK) {"
    print "            return false;"
    print "        }"
  }
'

# A keyboard with real keys: the on-screen keyboard takes a key's press and writes the letter itself, but
# the release can still arrive here, where it wrote the letter once more. So a release writes only when
# its press came here too.
# shellcheck disable=SC2016
edit "$ACTIVITY" "real keys, the release" 'Ghalbol: presses seen here' perl -0pe \
  's{(        if \(event\.getAction\(\) == KeyEvent\.ACTION_UP) \|\| (event\.getAction\(\) == KeyEvent\.ACTION_MULTIPLE\) \{\n)}{        // Ghalbol: presses seen here\n        if (event.getAction() == KeyEvent.ACTION_DOWN) {\n            mPressedKeys.add(keyCode);\n        }\n        boolean pressedHere = event.getAction() == KeyEvent.ACTION_UP && mPressedKeys.remove(keyCode);\n        if (pressedHere || $2}'
# shellcheck disable=SC2016
edit "$ACTIVITY" "real keys, the pressed ones" 'HashSet<Integer> mPressedKeys' perl -0pe \
  's{(    \@SuppressWarnings\("deprecation"\)\n    \@Override\n    public boolean onKey\()}{    private final java.util.HashSet<Integer> mPressedKeys = new java.util.HashSet<>();\n\n$1}'

# Enter and Tab are done when they are pressed. Written again on release, Enter left an empty line in the
# message box after the message had gone.
# shellcheck disable=SC2016
edit "$ACTIVITY" "real keys, Enter" '!Character.isISOControl(character)' \
  sed 's|^            if (character != 0) {$|            if (character != 0 \&\& !Character.isISOControl(character)) {|'

# Before Android 15 the system bars have a colour of their own, read once when the window is made. After a
# change between light and dark they kept the old one, and over the dark pages (a call, a photo) the light
# signs stood on a light bar. So it follows the signs: dark signs on the light colour, and the other way.
# shellcheck disable=SC2016
edit "$ACTIVITY" "colour of the system bars" 'private void colourSystemBars(' perl -0pe '
  s{(    private void applySystemBarAppearance\(\) \{\n        Window window = getWindow\(\);\n        if \(window == null\) \{\n            return;\n        \}\n)}{$1        colourSystemBars(window);\n};
  s{(?=    // Applies the currently desired system-bar icon tint)}{    \@SuppressWarnings("deprecation")\n    private void colourSystemBars(Window window) {\n        android.content.res.Configuration look =\n            new android.content.res.Configuration(getResources().getConfiguration());\n        look.uiMode = (look.uiMode & ~android.content.res.Configuration.UI_MODE_NIGHT_MASK)\n            | (mSystemBarDarkIcons\n                ? android.content.res.Configuration.UI_MODE_NIGHT_NO\n                : android.content.res.Configuration.UI_MODE_NIGHT_YES);\n        int colour = createConfigurationContext(look).getColor(R.color.start_background);\n        window.setStatusBarColor(colour);\n        window.setNavigationBarColor(colour);\n    }\n\n};
'

# The keyboard before Android 11: with "adjust nothing" the system tells nobody that it is there, so it
# covers the message box and its closing goes unnoticed. "Pan" reports it, and moves nothing here:
# the field Android sees is the whole surface, which is taller than the room left.
# shellcheck disable=SC2016
edit "$ACTIVITY" "keyboard before Android 11" 'Ghalbol: keyboard before Android 11' perl -0pe \
  's{( +)LayoutParams\.SOFT_INPUT_ADJUST_NOTHING\n}{$1// Ghalbol: keyboard before Android 11\n$1(Build.VERSION.SDK_INT < 30 ? LayoutParams.SOFT_INPUT_ADJUST_PAN : LayoutParams.SOFT_INPUT_ADJUST_NOTHING)\n}'

# InputDevice.isEnabled came with Android 8.1; on 8.0 (our oldest) the app stopped at launch.
edit "$ACTIVITY" "Android 8.0 keyboard check" '(Build.VERSION.SDK_INT < 27 || device.isEnabled())' \
  sed -E 's/^( *&& )device\.isEnabled\(\)$/\1(Build.VERSION.SDK_INT < 27 || device.isEnabled())/'

# What the cover says while the first screen waits for its programs: fields beside the cover overlay,
# the methods, and the end of it together with the cover.
edit "$ACTIVITY" "first start fields" 'private MakepadShaderCompileScreen mShaderCompileScreen;' \
  sed 's|^    private FrameLayout mSurfaceCoverOverlay;$|&\n    private MakepadShaderCompileScreen mShaderCompileScreen;|'
before '    public void onBackPressed()' MakepadActivity-shader-compile-minimal.java \
  'public void showFirstStartProgress('
edit "$ACTIVITY" "first start end" '            removeShaderCompileScreen();' \
  sed 's|^    private void applySurfaceCoverVisibility(boolean visible) {$|&\n        if (!visible) {\n            removeShaderCompileScreen();\n        }|'

# The start picture covers the app's own surface, which is black, from the first moment until the
# first frame is drawn. Only the line in onCreate, just before the cover joins the layout.
COVER_JOINS='        mRootLayout.addView(mSurfaceCoverOverlay);'
edit "$ACTIVITY" "start picture" "$COVER_JOINS" \
  sed -z "s|        mSurfaceCoverOverlay.setVisibility(View.GONE);\n$COVER_JOINS|        mSurfaceCoverOverlay.setVisibility(View.VISIBLE);\n$COVER_JOINS|"
grep -B1 -xF -- "$COVER_JOINS" "$WORK/$ACTIVITY" | grep -qxF '        mSurfaceCoverOverlay.setVisibility(View.VISIBLE);' ||
  die "the start picture could not be put over the first frame"

# Whole files (first start, fingerprint, restart notice, call page and its swipe, background service, power saving,
# wake-up signal, link of the installation, newer version, backup agent, answer to a notice, key store,
# start without a window, call to a closed account, what a tap on a notice opens, chosen sounds,
# an app that has stopped),
# and their names in cargo-makepad's fixed list of Java sources.
registered=""
for j in MakepadShaderCompileScreen GhalbolBiometricHelper GhalbolBootReceiver GhalbolCallActivity GhalbolCallSwipe GhalbolOnlineService GhalbolBattery GhalbolWake GhalbolInstallLink GhalbolUpdate GhalbolBackupAgent GhalbolReply GhalbolSpeech GhalbolDeviceKey GhalbolStart GhalbolClosedCall GhalbolClosedCallTimes GhalbolChatNotices GhalbolNoticeBundle GhalbolSounds GhalbolOff; do
  cp "$PATCHES/$j.java" "$WORK/$JAVA_DIR/$j.java"
  registered+="\\n        makepad_java_classes_dir.join(\"$j.java\"),"
done
edit "$COMPILE_RS" "the list of Java files" 'GhalbolInstallLink.java' \
  sed "s|^        makepad_java_classes_dir.join(\"MakepadActivity.java\"),\$|&$registered|"

# Google Play takes only apps that target Android 16 (API 36) since 2026-08-31.
edit "$SDK_RS" "target API 36" '    target_sdk_version: 36,' \
  sed -E 's/^    target_sdk_version: 35,$/    target_sdk_version: 36,/'
# Compile with Android 14's android.jar: the first that knows the service type `remoteMessaging`
# (AndroidManifest.xml.template). build_android_app.sh fetches it.
edit "$SDK_RS" "compile SDK 34" '    platform: "android-34",' \
  sed 's|^    platform: "android-33-ext4",$|    platform: "android-34",|'
edit "$SDK_RS" "download of compile SDK 34" 'platform-34-ext7_r03.zip' \
  sed 's|platform-33-ext4_r01\.zip|platform-34-ext7_r03.zip|'

# D8 has to know Android's own classes as the system library and the oldest version the app runs on.
# Without that it sends the default methods of their interfaces to helper classes that no device has:
# holding a finger on the screen ended the app on Android 14 and newer.
edit "$COMPILE_RS" "Android's classes for D8" '"--min-api",' sed -E '/^fn build_dex\(/,/^}/{
  s|^( +)let android_jar = android_jar_path\(sdk_dir, urls\);$|&\n\1let min_api = urls.sdk_version.to_string();|
  s|^( +)"--classpath",$|\1"--min-api",\n\1\&min_api,\n\1"--lib",|
}'
for text in 'let min_api = urls.sdk_version.to_string();' '"--lib",'; do
  grep -qF -- "$text" "$WORK/$COMPILE_RS" || die "Android's classes for D8 do not fit compile.rs of $REV"
done

# jarsigner gets the passwords of the signing key through its environment: arguments of a program
# can be read by every other program on the computer.
edit "$COMPILE_RS" "signing passwords" '("SIGN_KEYPASS", &opts.keypass)' sed -E '/^fn sign_aab\(/,/^}/{
  s|^( +)"-storepass",$|\1"-storepass:env",|
  s|^( +)&opts\.storepass,$|\1"SIGN_STOREPASS",|
  s|^( +)"-keypass",$|\1"-keypass:env",|
  s|^( +)&opts\.keypass,$|\1"SIGN_KEYPASS",|
  s|^( +)&\[\("JAVA_HOME", java_home\.to_str\(\)\.unwrap\(\)\)\],$|\1\&[("JAVA_HOME", java_home.to_str().unwrap()), ("SIGN_STOREPASS", \&opts.storepass), ("SIGN_KEYPASS", \&opts.keypass)],|
}'
for text in '"-storepass:env",' '"SIGN_STOREPASS",' '"-keypass:env",' '"SIGN_KEYPASS",'; do
  grep -qF -- "$text" "$WORK/$COMPILE_RS" || die "signing passwords do not fit compile.rs of $REV"
done

# The NDK keeps the C++ library of 32-bit ARM in "arm-linux-androideabi", not under the compiler's
# name. Without this the package lacks libc++_shared.so for armeabi-v7a, and the app ends at start.
edit "$COMPILE_RS" "C++ library of 32-bit ARM" 'let clang_triple = android_target._sys_dir();' \
  sed 's|^    let clang_triple = android_target\.clang();$|    let clang_triple = android_target._sys_dir();|'
! grep -qF 'let clang_triple = android_target.clang();' "$WORK/$COMPILE_RS" ||
  die "the C++ library of 32-bit ARM does not fit compile.rs of $REV"

# A release package carries the library without the names of its functions, which makes it smaller. The
# whole one stays in target/, for native-debug-symbols.zip (build_android_app.sh).
edit "$COMPILE_RS" "the smaller library" 'fn strip_library(' perl -0pe '
  s{(        cp\(&src_lib, &dst_lib, false\)\?;\n)(?=\n        (?:shell_env_cap|stage_ndk_shared_deps_for_so)\()}{$1        if profile == "release" {\n            strip_library(sdk_dir, host_os, urls, &dst_lib)?;\n        }\n}g;
  s{(?=fn add_rust_library\()}{fn strip_library(\n    sdk_dir: &Path,\n    host_os: HostOs,\n    urls: &AndroidSDKUrls,\n    library: &Path,\n) -> Result<(), String> {\n    let (_, ndk_prebuilt_root) =\n        resolve_ndk_prebuilt_root(sdk_dir, host_os, urls.ndk_version_full)?;\n    let strip = ndk_prebuilt_root.join("bin").join("llvm-strip");\n    shell_env_cap(\n        &[],\n        library.parent().unwrap(),\n        strip.to_str().unwrap(),\n        &["--strip-unneeded", library.to_str().unwrap()],\n    )\n    .map(|_| ())\n}\n\n};
'
[[ "$(grep -cF 'strip_library(sdk_dir, host_os, urls, &dst_lib)?;' "$WORK/$COMPILE_RS")" == 2 ]] ||
  die "the smaller library does not fit compile.rs of $REV"

# The C++ library of the NDK comes with the names of its functions too, five times as large.
edit "$COMPILE_RS" "the smaller C++ library" 'strip_library(sdk_dir, host_os, urls, &dst_lib)?;' perl -0pe '
  s{( +)(cp\(&candidate, &dst_lib, false\)\?;\n)(?=(?:(?!cp\().)*?Bundled NDK shared dep)}{$1$2$1strip_library(sdk_dir, host_os, urls, &dst_lib)?;\n}gs;
'
[[ "$(grep -cF 'strip_library(sdk_dir, host_os, urls, &dst_lib)?;' "$WORK/$COMPILE_RS")" == 4 ]] ||
  die "the smaller C++ library does not fit compile.rs of $REV"

# The icon files next to the other resources are for the computer versions; Android has its own in res/.
edit "$COMPILE_RS" "no computer icons" 'starts_with("icon_")' \
  sed -E '/^fn cp_android_runtime_assets\(/,/^}/s/^( +)\|relative\| relative\.starts_with\("android"\) \|\| relative\.starts_with\("ios"\),$/\1|relative| {\n\1    let name = relative.to_string_lossy();\n\1    relative.starts_with("android")\n\1        || relative.starts_with("ios")\n\1        || name.starts_with("icon_")\n\1        || name == "icon.ico"\n\1},/'

# Extra files for the Play bundle that no device gets, one "folder/name:file" per line in
# GHALBOL_BUNDLE_METADATA: the function names (build_android_app.sh).
edit "$COMPILE_RS" "function names in the bundle" 'GHALBOL_BUNDLE_METADATA' perl -0pe '
  s{(    let output_arg = format!\("--output=\{\}", aab_path\.display\(\)\);\n)}{$1    let metadata: Vec<String> = std::env::var("GHALBOL_BUNDLE_METADATA")\n        .unwrap_or_default()\n        .lines()\n        .map(|file| format!("--metadata-file={file}"))\n        .collect();\n    let mut bundle_args = vec![\n        "-jar",\n        bundletool.to_str().unwrap(),\n        "build-bundle",\n        &modules_arg,\n        &output_arg,\n    ];\n    bundle_args.extend(metadata.iter().map(String::as_str));\n};
  s{&\[\n +"-jar",\n +bundletool\.to_str\(\)\.unwrap\(\),\n +"build-bundle",\n +&modules_arg,\n +&output_arg,\n +\],}{&bundle_args,};
'
grep -qF '&bundle_args,' "$WORK/$COMPILE_RS" ||
  die "the function names in the bundle do not fit compile.rs of $REV"

# --- 2. Patches in files that the web build changes too ------------------------------------------
# Tried out in order on copies of the files, because a patch may build on those before it.
TRIAL="$(mktemp -d)"
trap 'rm -rf "$WORK" "$TRIAL"' EXIT
to_apply=()
for name in "${SHARED_PATCHES[@]}"; do
  p="$PATCHES/$name.rs.patch"
  while IFS= read -r f; do
    [[ -f "$MAKEPAD_ROOT/$f" && ! -f "$TRIAL/$f" ]] || continue
    mkdir -p "$TRIAL/$(dirname "$f")"
    cp "$MAKEPAD_ROOT/$f" "$TRIAL/$f"
  done < <(sed -n 's|^+++ b/\([^\t]*\).*|\1|p' "$p")
  if has_all_lines "$TRIAL" "$p" 2>/dev/null; then
    echo "  $name already applied"
  elif (cd "$TRIAL" && GIT_CEILING_DIRECTORIES="$(dirname "$TRIAL")" git apply "$p") >/dev/null 2>&1 &&
    has_all_lines "$TRIAL" "$p"; then
    to_apply+=("$name")
  else
    die "$name.rs.patch neither fits nor is already in $MAKEPAD_ROOT (an older version of it, or a change by hand). Delete that folder, run 'cargo fetch' and build again; the web build puts its own patches back."
  fi
done

# --- 3. Everything fits: change the checkout -----------------------------------------------------
STATE="$MAKEPAD_ROOT/.ghalbol-bridge"
for name in "${to_apply[@]+"${to_apply[@]}"}"; do
  mgit apply "$PATCHES/$name.rs.patch"
  echo "  applied $name"
done
while IFS= read -r f; do
  now="$MAKEPAD_ROOT/$f"
  if ! cmp -s "$WORK/$f" "$now"; then
    # Keep what this script did not write itself: it may be a change by hand.
    if [[ -f "$now" ]] && ! cmp -s "$now" "$STATE/written/$f" &&
      ! mgit show "$REV:$f" 2>/dev/null | cmp -s - "$now"; then
      kept="$STATE/replaced-$(date +%Y%m%d-%H%M%S)/$f"
      mkdir -p "$(dirname "$kept")"
      cp "$now" "$kept"
      echo "  the version before is kept in $kept"
    fi
    mkdir -p "$(dirname "$now")"
    cp "$WORK/$f" "$now"
    echo "  updated $f"
  fi
  mkdir -p "$STATE/written/$(dirname "$f")"
  cp "$WORK/$f" "$STATE/written/$f"
done < <(cd "$WORK" && find . -type f | sed 's|^\./||' | sort)

echo "Ghalbol Android UX bridge done."
