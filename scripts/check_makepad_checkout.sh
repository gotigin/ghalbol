#!/usr/bin/env bash
# Puts all our changes into a fresh Makepad checkout, as the store builds do: the Android parts, and
# the patches that the desktop builds apply, in both orders, and those of the website. Compiles nothing. Makepad must have been
# downloaded once (any cargo build of the app, or 'cargo fetch').
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
REV="${GHALBOL_MAKEPAD_REV:-1f60033ed3b1158cb7bf93accf1c91e0166c9373}"
# shellcheck source=makepad-text-patches.sh
source "$ROOT/scripts/makepad-text-patches.sh"

fail() {
  echo "check_makepad_checkout: $*" >&2
  exit 1
}

from=""
for d in "${CARGO_HOME:-$HOME/.cargo}"/git/checkouts/makepad-*/"${REV:0:7}"*; do
  [[ -d "$d/.git" ]] && from="$d" && break
done
[[ -n "$from" ]] || fail "Makepad $REV is not downloaded. Run 'cargo fetch' first."

tmpdir="$(mktemp -d)"
trap 'rm -rf "$tmpdir"' EXIT

# fresh <name>: an untouched checkout in a cargo home of its own; sets CHECKOUT and HOME_DIR.
fresh() {
  HOME_DIR="$tmpdir/$1"
  CHECKOUT="$HOME_DIR/git/checkouts/makepad-check/${REV:0:7}"
  mkdir -p "$(dirname "$CHECKOUT")"
  git clone -q --shared --no-checkout "$from" "$CHECKOUT"
  git -C "$CHECKOUT" checkout -q "$REV"
}
android() { CARGO_HOME="$HOME_DIR" "$ROOT/scripts/apply-android-ux-bridge.sh" >"$tmpdir/log" 2>&1 || { cat "$tmpdir/log" >&2; fail "$1"; }; }
desktop() { apply_makepad_text_patches "$CHECKOUT" "$ROOT/patches/makepad" || fail "$1"; }
state() { git -C "$CHECKOUT" add -A -- ':!.ghalbol-bridge' && git -C "$CHECKOUT" write-tree; }

fresh android-first
android "the Android parts do not go into a fresh checkout"
once="$(state)"
android "a second Android build stops"
[[ "$(state)" == "$once" ]] || fail "a second Android build changes the checkout again"
desktop "the desktop patches do not go in after the Android parts"
[[ "$(state)" == "$once" ]] || fail "the desktop build changes a checkout with the Android parts"

fresh desktop-first
desktop "the desktop patches do not go into a fresh checkout"
android "the Android parts do not go in after the desktop patches"
[[ "$(state)" == "$once" ]] || fail "the order of the builds changes the result"

fresh web
for run in first second; do
  MAKEPAD_ROOT="$CHECKOUT" "$ROOT/scripts/apply-makepad-web-patches.sh" >"$tmpdir/log" 2>&1 || {
    cat "$tmpdir/log" >&2
    fail "the web patches do not go in (the $run time)"
  }
  for p in "$ROOT"/sites/ghalbol/patches/makepad/*.patch; do
    git -C "$CHECKOUT" apply --reverse --check "$p" 2>/dev/null || git -C "$CHECKOUT" apply "$p" ||
      fail "site patch $(basename "$p") does not go in (the $run time)"
  done
done
echo "check_makepad_checkout: ok"
