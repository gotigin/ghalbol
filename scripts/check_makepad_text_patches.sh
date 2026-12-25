#!/usr/bin/env bash
# Regression checks for scripts/makepad-text-patches.sh (no cargo build).
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
# shellcheck source=makepad-text-patches.sh
source "$ROOT/scripts/makepad-text-patches.sh"

fail() {
  echo "check_makepad_text_patches: $*" >&2
  exit 1
}

for name in "${MAKEPAD_TEXT_PATCHES[@]}"; do
  [[ -f "$ROOT/patches/makepad/$name.rs.patch" ]] || fail "patches/makepad/$name.rs.patch is missing"
done

tmpdir="$(mktemp -d)"
trap 'rm -rf "$tmpdir"' EXIT
mkdir -p "$tmpdir/draw" "$tmpdir/patches"
git -C "$tmpdir" init -q
file="$tmpdir/draw/text.rs"
printf 'one\ntwo\nthree\n' >"$file"
MAKEPAD_TEXT_PATCHES=(first second)
cat >"$tmpdir/patches/first.rs.patch" <<'PATCH'
--- a/draw/text.rs
+++ b/draw/text.rs
@@ -1,3 +1,4 @@
 one
+    first fix
 two
 three
PATCH
cat >"$tmpdir/patches/second.rs.patch" <<'PATCH'
--- a/draw/text.rs
+++ b/draw/text.rs
@@ -2,2 +2,3 @@
 two
+    second fix
 three
PATCH
has_all_lines "$tmpdir" "$tmpdir/patches/first.rs.patch" && fail "found a fix in an unpatched checkout"
apply_makepad_text_patches "$tmpdir" "$tmpdir/patches" || fail "the patches were not applied"
apply_makepad_text_patches "$tmpdir" "$tmpdir/patches" || fail "a second run must change nothing"
[[ "$(grep -c fix "$file")" == 2 ]] || fail "a patch is missing or was applied twice"

echo "something else" >"$file"
if apply_makepad_text_patches "$tmpdir" "$tmpdir/patches" 2>/dev/null; then
  fail "a checkout that cannot be patched must stop the packaging"
fi

for script in scripts/package_linux_release.sh scripts/package-windows.sh apps/ghalbol/scripts/windows-dev.sh apps/ghalbol/scripts/dev.sh; do
  grep -q '^ensure_makepad_text_patches\b' "$ROOT/$script" || fail "$script does not call ensure_makepad_text_patches"
done
echo "check_makepad_text_patches: ok"
