#!/usr/bin/env bash
# Regression checks for scripts/makepad-rtl-patch.sh (no cargo build).
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
# shellcheck source=makepad-rtl-patch.sh
source "$ROOT/scripts/makepad-rtl-patch.sh"

fail() {
  echo "check_makepad_rtl_patch: $*" >&2
  exit 1
}

tmpdir="$(mktemp -d)"
trap 'rm -rf "$tmpdir"' EXIT
mkdir -p "$tmpdir/draw/src/text"
git -C "$tmpdir" init -q
file="$tmpdir/draw/src/text/layouter.rs"

# The old lines of a patch, as a file the patch applies to.
cat >"$file" <<'RS'
one
two
RS
cat >"$tmpdir/good.patch" <<'PATCH'
--- a/draw/src/text/layouter.rs
+++ b/draw/src/text/layouter.rs
@@ -1,2 +1,5 @@
 one
+    fn cluster_end(&self, start: usize) -> usize {
+            let end = self.cluster_end(start);
+            let end = self.cluster_end(start);
 two
PATCH
makepad_has_rtl_patch "$tmpdir" && fail "found the fix in an unpatched checkout"
apply_makepad_rtl_patch "$tmpdir" "$tmpdir/good.patch" || fail "the patch was not applied"
makepad_has_rtl_patch "$tmpdir" || fail "the fix is not seen after patching"
apply_makepad_rtl_patch "$tmpdir" "$tmpdir/good.patch" || fail "a second run must change nothing"
[[ "$(grep -c cluster_end "$file")" == 3 ]] || fail "the patch was applied twice"

echo "something else" >"$file"
if apply_makepad_rtl_patch "$tmpdir" "$tmpdir/good.patch" 2>/dev/null; then
  fail "a checkout that cannot be patched must stop the packaging"
fi

# The real patch brings what the check looks for.
real="$ROOT/patches/makepad/rtl_cluster_order_layouter.rs.patch"
grep '^+' "$real" | grep -qF 'fn cluster_end(' || fail "the real patch lost its function"
[[ "$(grep '^+' "$real" | grep -cF 'let end = self.cluster_end(start);')" -ge 2 ]] || fail "the real patch lost a call"

# The second patch: the same.
marks="$ROOT/patches/makepad/sentence_marks_layouter.rs.patch"
sed -n 's/^[ -]//p' <(tail -n +4 "$marks") >"$file"
if apply_makepad_marks_patch "$tmpdir" "$tmpdir/good.patch" 2>/dev/null; then
  fail "a checkout without the second patch must stop the packaging"
fi
grep '^+' "$marks" | grep -qF "'\\u{0964}'" || fail "the second patch lost the Hindi full stop"

for script in scripts/package_linux_release.sh scripts/package-windows.sh apps/ghalbol/scripts/windows-dev.sh apps/ghalbol/scripts/dev.sh; do
  grep -q '^ensure_makepad_rtl_patch\b' "$ROOT/$script" || fail "$script does not call ensure_makepad_rtl_patch"
done
echo "check_makepad_rtl_patch: ok"
