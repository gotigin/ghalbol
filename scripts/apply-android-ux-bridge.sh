#!/usr/bin/env bash
# Apply Gotigin Android UX bridges onto the Makepad git checkout used by Ghalbol
# (rev 1f60033 under ~/.cargo/git/checkouts). Idempotent.
# Called from build_android_app.sh / android-dev before cargo-makepad packages.
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
REV="${GHALBOL_MAKEPAD_REV:-1f60033ed3b1158cb7bf93accf1c91e0166c9373}"
PATCHES="$ROOT/patches/makepad"
CHECKOUTS="${CARGO_HOME:-$HOME/.cargo}/git/checkouts"

MAKEPAD_ROOT=""
for d in "$CHECKOUTS"/makepad-*/"${REV:0:7}"*; do
  if [[ -d "$d/platform" ]]; then
    MAKEPAD_ROOT="$d"
    break
  fi
done
# Prefer exact short hash folder name used by cargo
if [[ -z "$MAKEPAD_ROOT" && -d "$CHECKOUTS/makepad-ec2f134f34cd9f98/1f60033" ]]; then
  MAKEPAD_ROOT="$CHECKOUTS/makepad-ec2f134f34cd9f98/1f60033"
fi
if [[ -z "$MAKEPAD_ROOT" || ! -d "$MAKEPAD_ROOT" ]]; then
  echo "warn: Makepad checkout for $REV not found — skip UX bridge" >&2
  exit 0
fi

echo "Ghalbol Android UX bridge → $MAKEPAD_ROOT"

# Rust patches (best-effort; may already be applied by hand)
# rtl_cluster_order_layouter: right-to-left text (Arabic, Urdu, Persian, Hebrew…) must not panic in
# Selectable / TextInput cursor maths (glyph clusters come in visual, descending order).
# android_stale_show_ime: a keyboard closed with Back must not be raised again by a queued request.
# text_input_focus_on_tap: a finger that scrolls from a text field must not open the keyboard.
# check_box_change_on_tap: nor may one that scrolls from a switch change it.
# first_screen_shaders: the first screen waits only for the GL programs it draws with; threads compile
# them, and the others behind it. An old tablet took minutes for all of them.
# android_text_without_curves: the text program leaves out drawing letters from their curves (loops for
# up to 16 points per pixel), as on Linux. Android never uses it, and an old tablet compiled it for 45 s.
for name in mouse_back_button android_slug_msdf_first_paint android_back_and_shader_ghalbol_1f60033 android_stale_show_ime first_screen_shaders android_text_without_curves rtl_cluster_order_layouter text_input_focus_on_tap check_box_change_on_tap; do
  p="$PATCHES/${name}.rs.patch"
  [[ -f "$p" ]] || continue
  if git -C "$MAKEPAD_ROOT" apply --reverse --check "$p" >/dev/null 2>&1; then
    echo "  $name already applied"
  elif git -C "$MAKEPAD_ROOT" apply --check "$p" >/dev/null 2>&1; then
    git -C "$MAKEPAD_ROOT" apply "$p"
    echo "  applied $name"
  else
    echo "  warn: $name does not apply cleanly (may already be hand-ported)" >&2
  fi
done

# The Java part below calls for its Rust half. A folder patched before `open_window` crashes when the
# app is opened again in the same process.
if ! grep -qs 'fn open_window' "$MAKEPAD_ROOT/platform/src/os/linux/shader_workers.rs"; then
  echo "error: the newest first_screen_shaders.rs.patch is not in $MAKEPAD_ROOT. Delete that folder, run 'cargo fetch' and build again." >&2
  exit 1
fi

JAVA="$MAKEPAD_ROOT/tools/cargo_makepad/src/android/java/dev/makepad/android/MakepadActivity.java"
[[ -f "$JAVA" ]] || { echo "warn: MakepadActivity.java missing" >&2; exit 0; }

# moveTaskToBackFromNative
if ! grep -qF 'moveTaskToBackFromNative' "$JAVA"; then
  # Insert after onBackPressed (its closing brace follows the MakepadNative call).
  if grep -qF '        MakepadNative.onBackPressed();' "$JAVA"; then
    awk -v snip="$PATCHES/MakepadActivity-move-task-back.java" '
      { print }
      /^        MakepadNative\.onBackPressed\(\);$/ { armed = 1; next }
      armed && /^    }$/ { while ((getline l < snip) > 0) print l; armed = 0 }
    ' "$JAVA" > "$JAVA.new" && mv -f "$JAVA.new" "$JAVA"
    echo "  injected moveTaskToBackFromNative"
  else
    echo "  warn: onBackPressed anchor missing" >&2
  fi
else
  echo "  moveTaskToBackFromNative already present"
fi

# Back key: the surface answers "handled" for every key while it has key focus, and the Rust side
# leaves Back to onBackPressed (one Back, one step). Without this, Back does nothing at all.
if ! grep -qF 'Ghalbol: Back goes to onBackPressed' "$JAVA"; then
  if grep -qF '    public boolean onKey(View v, int keyCode, KeyEvent event) {' "$JAVA"; then
    sed -i 's|^    public boolean onKey(View v, int keyCode, KeyEvent event) {$|&\n        // Ghalbol: Back goes to onBackPressed\n        if (keyCode == KeyEvent.KEYCODE_BACK) {\n            return false;\n        }|' "$JAVA"
    echo "  Back key goes to onBackPressed"
  else
    echo "  warn: onKey anchor missing" >&2
  fi
else
  echo "  Back key already goes to onBackPressed"
fi

# A keyboard with real keys: the on-screen keyboard takes a key's press and writes the letter itself, but
# the release can still arrive here, where it wrote the letter once more. So a release writes only when
# its press came here too.
if ! grep -qF 'Ghalbol: presses seen here' "$JAVA"; then
  perl -0pi -e 's{(        if \(event\.getAction\(\) == KeyEvent\.ACTION_UP) \|\| (event\.getAction\(\) == KeyEvent\.ACTION_MULTIPLE\) \{\n)}{        // Ghalbol: presses seen here\n        if (event.getAction() == KeyEvent.ACTION_DOWN) {\n            mPressedKeys.add(keyCode);\n        }\n        boolean pressedHere = event.getAction() == KeyEvent.ACTION_UP && mPressedKeys.remove(keyCode);\n        if (pressedHere || $2}; s{(    \@SuppressWarnings\("deprecation"\)\n    \@Override\n    public boolean onKey\()}{    private final java.util.HashSet<Integer> mPressedKeys = new java.util.HashSet<>();\n\n$1}' "$JAVA"
  { grep -qF 'Ghalbol: presses seen here' "$JAVA" && grep -qF 'HashSet<Integer> mPressedKeys' "$JAVA"; } || { echo "keyboard letters patch did not apply" >&2; exit 1; }
  echo "  a released key writes only what was pressed here"
fi

# The keyboard before Android 11: with "adjust nothing" the system tells nobody that it is there, so it
# covers the message box and its closing goes unnoticed. "Pan" reports it, and moves nothing here:
# the field Android sees is the whole surface, which is taller than the room left.
if ! grep -qF 'Ghalbol: keyboard before Android 11' "$JAVA"; then
  perl -0pi -e 's{( +)LayoutParams\.SOFT_INPUT_ADJUST_NOTHING\n}{$1// Ghalbol: keyboard before Android 11\n$1(Build.VERSION.SDK_INT < 30 ? LayoutParams.SOFT_INPUT_ADJUST_PAN : LayoutParams.SOFT_INPUT_ADJUST_NOTHING)\n}' "$JAVA"
  grep -qF 'Ghalbol: keyboard before Android 11' "$JAVA" || { echo "keyboard patch did not apply" >&2; exit 1; }
  echo "  keyboard before Android 11 is reported"
fi

# Shader compile screen Java + register
SHADER_DST="$MAKEPAD_ROOT/tools/cargo_makepad/src/android/java/dev/makepad/android/MakepadShaderCompileScreen.java"
if [[ -f "$PATCHES/MakepadShaderCompileScreen.java" ]]; then
  cp "$PATCHES/MakepadShaderCompileScreen.java" "$SHADER_DST"
fi
COMPILE_RS="$MAKEPAD_ROOT/tools/cargo_makepad/src/android/compile.rs"
if [[ -f "$COMPILE_RS" ]] && ! grep -qF 'MakepadShaderCompileScreen.java' "$COMPILE_RS"; then
  sed -i 's|makepad_java_classes_dir.join("MakepadActivity.java"),|makepad_java_classes_dir.join("MakepadActivity.java"),\n        makepad_java_classes_dir.join("MakepadShaderCompileScreen.java"),|' "$COMPILE_RS"
  echo "  registered MakepadShaderCompileScreen.java"
fi

# What the cover says while the first screen waits for its programs.
if grep -qF 'showShaderCompileScreen' "$JAVA"; then
  echo "error: $MAKEPAD_ROOT has older parts of the first start. Delete that folder, run 'cargo fetch' and build again." >&2
  exit 1
fi
if ! grep -qF 'showFirstStartProgress' "$JAVA"; then
  # Fields beside the cover overlay, then the methods before onBackPressed.
  if ! grep -qF 'MakepadShaderCompileScreen mShaderCompileScreen;' "$JAVA" && grep -qF '    private FrameLayout mSurfaceCoverOverlay;' "$JAVA"; then
    sed -i 's|^    private FrameLayout mSurfaceCoverOverlay;$|    private FrameLayout mSurfaceCoverOverlay;\n    private MakepadShaderCompileScreen mShaderCompileScreen;\n    private int mAppBackgroundColor = 0xFFF5F5F5;|' "$JAVA"
  fi
  if grep -qF '    public void onBackPressed()' "$JAVA"; then
    # Above the annotations of onBackPressed: they must stay on that method.
    awk -v snip="$PATCHES/MakepadActivity-shader-compile-minimal.java" '
      /^    @/ { held = held $0 "\n"; next }
      index($0, "    public void onBackPressed()") == 1 && !done { while ((getline l < snip) > 0) print l; done = 1 }
      { printf "%s", held; held = ""; print }
    ' "$JAVA" > "$JAVA.new" && mv -f "$JAVA.new" "$JAVA"
    echo "  injected showFirstStartProgress"
  else
    echo "  warn: showFirstStartProgress anchor missing"
  fi
else
  echo "  showFirstStartProgress already present"
fi
if ! grep -qF '            removeShaderCompileScreen();' "$JAVA"; then
  sed -i 's|^    private void applySurfaceCoverVisibility(boolean visible) {$|&\n        if (!visible) {\n            removeShaderCompileScreen();\n        }|' "$JAVA"
fi

# The start picture covers the app's own surface, which is black, from the first moment until the
# first frame is drawn. Only the line in onCreate, just before the cover joins the layout.
sed -i -z 's|        mSurfaceCoverOverlay.setVisibility(View.GONE);\n        mRootLayout.addView(mSurfaceCoverOverlay);|        mSurfaceCoverOverlay.setVisibility(View.VISIBLE);\n        mRootLayout.addView(mSurfaceCoverOverlay);|' "$JAVA"
if ! grep -zqP 'mSurfaceCoverOverlay\.setVisibility\(View\.VISIBLE\);\n        mRootLayout\.addView\(mSurfaceCoverOverlay\);' "$JAVA"; then
  echo "error: the start picture could not be put over the first frame in $JAVA" >&2
  exit 1
fi

# InputDevice.isEnabled came with Android 8.1; on 8.0 (our oldest) the app stopped at launch.
if grep -qE '^ *&& device\.isEnabled\(\)$' "$JAVA"; then
  sed -i -E 's/^( *&& )device\.isEnabled\(\)$/\1(Build.VERSION.SDK_INT < 27 || device.isEnabled())/' "$JAVA"
  echo "  Android 8.0: keyboard check without isEnabled"
fi

# Biometric helper, boot receiver, call page, background service
for j in GhalbolBiometricHelper.java GhalbolBootReceiver.java GhalbolCallActivity.java GhalbolOnlineService.java; do
  if [[ -f "$PATCHES/$j" ]]; then
    cp "$PATCHES/$j" "$MAKEPAD_ROOT/tools/cargo_makepad/src/android/java/dev/makepad/android/$j"
    echo "  copied $j"
  fi
done
if [[ -f "$COMPILE_RS" ]] && ! grep -qF 'GhalbolBiometricHelper.java' "$COMPILE_RS"; then
  sed -i 's|makepad_java_classes_dir.join("MakepadActivity.java"),|makepad_java_classes_dir.join("MakepadActivity.java"),\n        makepad_java_classes_dir.join("GhalbolBiometricHelper.java"),\n        makepad_java_classes_dir.join("GhalbolBootReceiver.java"),|' "$COMPILE_RS"
  echo "  registered Ghalbol biometric + boot Java"
fi
if [[ -f "$COMPILE_RS" ]] && ! grep -qF 'GhalbolCallActivity.java' "$COMPILE_RS"; then
  sed -i 's|makepad_java_classes_dir.join("MakepadActivity.java"),|makepad_java_classes_dir.join("MakepadActivity.java"),\n        makepad_java_classes_dir.join("GhalbolCallActivity.java"),|' "$COMPILE_RS"
  echo "  registered GhalbolCallActivity.java"
fi
if [[ -f "$COMPILE_RS" ]] && ! grep -qF 'GhalbolOnlineService.java' "$COMPILE_RS"; then
  sed -i 's|makepad_java_classes_dir.join("MakepadActivity.java"),|makepad_java_classes_dir.join("MakepadActivity.java"),\n        makepad_java_classes_dir.join("GhalbolOnlineService.java"),|' "$COMPILE_RS"
  echo "  registered GhalbolOnlineService.java"
fi

# Google Play takes only apps that target Android 16 (API 36) since 2026-08-31.
SDK_RS="$MAKEPAD_ROOT/tools/cargo_makepad/src/android/sdk.rs"
if grep -qE '^    target_sdk_version: 35,$' "$SDK_RS"; then
  sed -i -E 's/^    target_sdk_version: 35,$/    target_sdk_version: 36,/' "$SDK_RS"
  echo "  target API 36"
elif ! grep -qE '^    target_sdk_version: 36,$' "$SDK_RS"; then
  echo "  warn: target API line missing in sdk.rs" >&2
fi
# Compile with Android 14's android.jar: the first that knows the service type `remoteMessaging`
# (AndroidManifest.xml.template). build_android_app.sh fetches it.
if grep -qF '    platform: "android-33-ext4",' "$SDK_RS"; then
  sed -i -e 's|^    platform: "android-33-ext4",$|    platform: "android-34",|' \
    -e 's|platform-33-ext4_r01\.zip|platform-34-ext7_r03.zip|' "$SDK_RS"
  echo "  compile SDK 34"
fi

# jarsigner gets the passwords of the signing key through its environment: arguments of a program
# can be read by every other program on the computer.
if grep -qE '^ +"-storepass",$' "$COMPILE_RS"; then
  sed -i -E '/^fn sign_aab\(/,/^}/{
    s|^( +)"-storepass",$|\1"-storepass:env",|
    s|^( +)&opts\.storepass,$|\1"SIGN_STOREPASS",|
    s|^( +)"-keypass",$|\1"-keypass:env",|
    s|^( +)&opts\.keypass,$|\1"SIGN_KEYPASS",|
    s|^( +)&\[\("JAVA_HOME", java_home\.to_str\(\)\.unwrap\(\)\)\],$|\1\&[("JAVA_HOME", java_home.to_str().unwrap()), ("SIGN_STOREPASS", \&opts.storepass), ("SIGN_KEYPASS", \&opts.keypass)],|
  }' "$COMPILE_RS"
  echo "  signing passwords stay off the command line"
fi

# leaveSecretField: one half in MakepadSurface (its fields are private), one in the activity
if ! grep -qF 'leaveSecretField' "$JAVA"; then
  if grep -qF '    // Configure keyboard settings - called from Rust before showing keyboard' "$JAVA" \
    && grep -qF '    public void onBackPressed()' "$JAVA"; then
    awk -v surface="$PATCHES/MakepadSurface-leave-secret-field.java" -v activity="$PATCHES/MakepadActivity-leave-secret-field.java" '
      index($0, "    // Configure keyboard settings - called from Rust") == 1 && !s { while ((getline l < surface) > 0) print l; s = 1 }
      { print }
      /^        MakepadNative\.onBackPressed\(\);$/ { armed = 1; next }
      armed && /^    }$/ { while ((getline l < activity) > 0) print l; armed = 0 }
    ' "$JAVA" > "$JAVA.new" && mv -f "$JAVA.new" "$JAVA"
    echo "  injected leaveSecretField"
  else
    echo "  warn: leaveSecretField anchors missing" >&2
  fi
else
  echo "  leaveSecretField already present"
fi

# openPrivateFile + its content provider (named in AndroidManifest.xml.template)
if ! grep -qF 'openPrivateFile' "$JAVA"; then
  if grep -qF '        MakepadNative.onBackPressed();' "$JAVA"; then
    awk -v snip="$PATCHES/MakepadActivity-open-file.java" '
      { print }
      /^        MakepadNative\.onBackPressed\(\);$/ { armed = 1; next }
      armed && /^    }$/ { while ((getline l < snip) > 0) print l; armed = 0 }
    ' "$JAVA" > "$JAVA.new" && mv -f "$JAVA.new" "$JAVA"
    echo "  injected openPrivateFile"
  else
    echo "  warn: openPrivateFile anchor missing; the app would stop at launch" >&2
  fi
else
  echo "  openPrivateFile already present"
fi

echo "Ghalbol Android UX bridge done."
