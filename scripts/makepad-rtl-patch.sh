#!/usr/bin/env bash
# Desktop builds: right-to-left text (Arabic, Urdu, Persian, Hebrew…) needs
# patches/makepad/rtl_cluster_order_layouter.rs.patch in the Makepad checkout,
# or the app stops at the first such text. With sentence_marks_layouter.rs.patch
# the full stop of Hindi, Urdu, Chinese and others does not stand alone on a line.
# Source this and call
# `ensure_makepad_rtl_patch` before `cargo build`, with the same --release and
# --target. It applies a patch that is
# missing and fails when the checkout still lacks it, so no package ships
# without it. Android and web builds apply the same patches in their own scripts.
# Uses cargo_target_dir from cargo-target-dir.sh.

# True when the Makepad checkout $1 has the fix (also inside a larger hand-made change).
makepad_has_rtl_patch() {
  local file="$1/draw/src/text/layouter.rs"
  [[ -f "$file" ]] \
    && grep -qF 'fn cluster_end(' "$file" \
    && [[ "$(grep -cF 'let end = self.cluster_end(start);' "$file")" -ge 2 ]]
}

apply_makepad_rtl_patch() {
  local makepad="$1" patch="$2"
  if ! makepad_has_rtl_patch "$makepad"; then
    git -C "$makepad" apply "$patch" || true
  fi
  if ! makepad_has_rtl_patch "$makepad"; then
    echo "error: $makepad lacks the right-to-left text fix ($patch)" >&2
    return 1
  fi
}

apply_makepad_marks_patch() {
  local makepad="$1" patch="$2" file="$1/draw/src/text/layouter.rs"
  grep -qF "'\\u{0964}'" "$file" || git -C "$makepad" apply "$patch" || true
  if ! grep -qF "'\\u{0964}'" "$file"; then
    echo "error: $makepad lacks the line breaks before full stops of other scripts ($patch)" >&2
    return 1
  fi
}

ensure_makepad_rtl_patch() {
  local root manifest makepad stamp
  root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
  # The checkout this workspace builds with (downloads it when needed).
  manifest="$(cargo metadata --format-version 1 --manifest-path "$root/Cargo.toml" 2>/dev/null \
    | sed 's/\\\\/\//g' | grep -oE '"manifest_path":"[^"]*/draw/Cargo\.toml"' | cut -d'"' -f4 | sed -n 1p)"
  if [[ -z "$manifest" ]]; then
    echo "error: cargo does not know the Makepad checkout" >&2
    return 1
  fi
  makepad="$(dirname "$(dirname "$manifest")")"
  apply_makepad_rtl_patch "$makepad" "$root/patches/makepad/rtl_cluster_order_layouter.rs.patch" || return 1
  apply_makepad_marks_patch "$makepad" "$root/patches/makepad/sentence_marks_layouter.rs.patch" || return 1
  # Cargo does not look for changes in a git dependency: build it again once per kind of build.
  stamp="$(cargo_target_dir)/.makepad-text-patches$(IFS=; echo "$*")"
  if [[ ! -f "$stamp" ]]; then
    cargo clean --manifest-path "$root/Cargo.toml" -p makepad-draw "$@" || return 1
    mkdir -p "$(dirname "$stamp")"
    touch "$stamp"
  fi
}
