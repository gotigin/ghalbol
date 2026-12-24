#!/usr/bin/env bash
# Put Ghal Bol's Android parts into the Makepad checkout the app is built from
# (rev 1f60033 under ~/.cargo/git/checkouts). Called by build_android_app.sh before it packages.
#
# Files that only the Android app uses are made anew on every run, from Makepad's own version plus
# our parts, so a part that has changed here can never stay old there. If a part no longer fits,
# the script stops before it touches the checkout. Files that the web build patches too are patched
# in place; one that has neither the old nor the new text stops the script as well.
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
REV="${GHALBOL_MAKEPAD_REV:-1f60033ed3b1158cb7bf93accf1c91e0166c9373}"
PATCHES="$ROOT/patches/makepad"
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
OS_ANDROID=platform/src/os/linux/android

# --- 1. Make the Android files in WORK ---------------------------------------------------------
WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT
for f in "$ACTIVITY" "$COMPILE_RS" "$OS_ANDROID/android.rs" "$OS_ANDROID/android_jni.rs"; do
  mkdir -p "$WORK/$(dirname "$f")"
  mgit show "$REV:$f" >"$WORK/$f" || die "Makepad $REV has no $f"
done

# android_stale_show_ime: a keyboard closed with Back must not be raised again by a queued request.
for name in android_back_and_shader_ghalbol_1f60033 android_stale_show_ime; do
  (cd "$WORK" && GIT_CEILING_DIRECTORIES="$(dirname "$WORK")" git apply "$PATCHES/$name.rs.patch") ||
    die "$name.rs.patch does not fit Makepad $REV"
done

# edit <what> <expected text> <awk arguments…>: change the activity, and check that it worked.
edit() {
  local what="$1" expected="$2" file="$WORK/$ACTIVITY"
  shift 2
  awk "$@" "$file" >"$file.new" && mv -f "$file.new" "$file"
  grep -qF -- "$expected" "$file" || die "$what does not fit MakepadActivity.java of $REV"
}

# after_back <snippet> <expected text>: insert methods below onBackPressed (its closing brace
# follows the MakepadNative call).
after_back() {
  # shellcheck disable=SC2016
  edit "$1" "$2" -v snip="$PATCHES/$1" '
    { print }
    /^        MakepadNative\.onBackPressed\(\);$/ { armed = 1; next }
    armed && /^    }$/ { while ((getline l < snip) > 0) print l; armed = 0 }
  '
}

# before <line start> <snippet> <expected text>: insert above a line and its annotations, which
# must stay with it.
before() {
  # shellcheck disable=SC2016
  edit "$2" "$3" -v start="$1" -v snip="$PATCHES/$2" '
    /^    @/ { held = held $0 "\n"; next }
    index($0, start) == 1 && !done { while ((getline l < snip) > 0) print l; done = 1 }
    { printf "%s", held; held = ""; print }
  '
}

after_back MakepadActivity-move-task-back.java 'public void moveTaskToBackFromNative()'
# One half in MakepadSurface (its fields are private), one in the activity.
before '    // Configure keyboard settings - called from Rust' MakepadSurface-leave-secret-field.java \
  '    void leaveSecretField()'
after_back MakepadActivity-leave-secret-field.java 'public void leaveSecretField()'
# With its content provider, which AndroidManifest.xml.template names.
after_back MakepadActivity-open-file.java 'class OpenFileProvider'

# The surface answers "handled" for every key while it has key focus, and the Rust side leaves
# Back to onBackPressed (one Back, one step). Without this, Back does nothing at all.
# shellcheck disable=SC2016
edit "Back key" 'Ghalbol: Back goes to onBackPressed' '
  { print }
  $0 == "    public boolean onKey(View v, int keyCode, KeyEvent event) {" {
    print "        // Ghalbol: Back goes to onBackPressed"
    print "        if (keyCode == KeyEvent.KEYCODE_BACK) {"
    print "            return false;"
    print "        }"
  }
'

# Shader compile screen: its fields beside the cover overlay, and its methods.
# shellcheck disable=SC2016
edit "shader compile screen fields" 'private MakepadShaderCompileScreen mShaderCompileScreen;' '
  { print }
  $0 == "    private FrameLayout mSurfaceCoverOverlay;" {
    print "    private boolean mIsCoverWaitingForFirstFrame = false;"
    print "    private MakepadShaderCompileScreen mShaderCompileScreen;"
    print "    private int mAppBackgroundColor = 0xFFF5F5F5;"
  }
'
before '    public void onBackPressed()' MakepadActivity-shader-compile-minimal.java \
  'public void showShaderCompileScreen()'

# Whole files, and their names in cargo-makepad's fixed list of Java sources.
registered=""
for j in MakepadShaderCompileScreen.java GhalbolBiometricHelper.java GhalbolBootReceiver.java; do
  cp "$PATCHES/$j" "$WORK/$JAVA_DIR/$j"
  registered+="\\n        makepad_java_classes_dir.join(\"$j\"),"
done
sed -i "s|^        makepad_java_classes_dir.join(\"MakepadActivity.java\"),\$|&$registered|" "$WORK/$COMPILE_RS"
grep -qF 'GhalbolBootReceiver.java' "$WORK/$COMPILE_RS" || die "the Java list in $COMPILE_RS has changed"
mkdir -p "$WORK/$ANDROID/res/values"
cp "$PATCHES"/makepad_shader_compile_{colors,strings}.xml "$WORK/$ANDROID/res/values/"

# --- 2. Patches in files that the web build changes too ------------------------------------------
# rtl_cluster_order_layouter: right-to-left text (Arabic, Urdu, Persian, Hebrew…) must not panic in
# Selectable / TextInput cursor maths (glyph clusters come in visual, descending order).

# has_all_lines <patch>: every line the patch adds is in its file. True for a patch that is in,
# also when a later web patch changed the lines around it.
has_all_lines() {
  local line file=""
  while IFS= read -r line; do
    case "$line" in
      '+++ b/'*) line="${line%%$'\t'*}"; file="$MAKEPAD_ROOT/${line#+++ b/}" ;;
      '+'*[![:space:]+]*) grep -qxF -- "${line#+}" "$file" || return 1 ;;
    esac
  done <"$1"
}
to_apply=()
for name in mouse_back_button android_slug_msdf_first_paint rtl_cluster_order_layouter; do
  p="$PATCHES/$name.rs.patch"
  if mgit apply --check "$p" >/dev/null 2>&1; then
    to_apply+=("$name")
  elif mgit apply --reverse --check "$p" >/dev/null 2>&1 || has_all_lines "$p"; then
    echo "  $name already applied"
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

# --- 4. Cargo never looks at a git dependency's sources again ------------------------------------
# So compiled copies of Makepad's changed Rust files would stay in use: drop them.
rust_files=("$OS_ANDROID/android.rs" "$OS_ANDROID/android_jni.rs")
for name in mouse_back_button android_slug_msdf_first_paint rtl_cluster_order_layouter; do
  while IFS= read -r f; do rust_files+=("$f"); done < <(sed -n 's|^+++ b/\([^\t]*\).*|\1|p' "$PATCHES/$name.rs.patch")
done
rust_now="$(cd "$MAKEPAD_ROOT" && sha256sum "${rust_files[@]}")"
TARGET="$ROOT/target"
STAMP="$TARGET/.ghalbol-bridge-rust"
if [[ -d "$TARGET" && "$rust_now" != "$(cat "$STAMP" 2>/dev/null || true)" ]]; then
  find "$TARGET" -maxdepth 5 -type d -path '*/.fingerprint/makepad-*' -prune -exec rm -rf {} +
  echo "  Makepad's Rust code changed: it is compiled again in the next build"
fi
mkdir -p "$TARGET"
printf '%s\n' "$rust_now" >"$STAMP"

echo "Ghalbol Android UX bridge done."
