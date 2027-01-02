#!/usr/bin/env bash
# The patches in patches/makepad/ that every build needs in the Makepad checkout, most for text. The
# Android and web scripts take the list from here and apply it themselves. Desktop builds call
# `ensure_makepad_text_patches` before `cargo build`, with the same --release and --target: it
# applies what is missing and fails when the checkout still lacks something, so no package ships
# without it. Uses cargo_target_dir from cargo-target-dir.sh.
MAKEPAD_TEXT_PATCHES=(
  # Right-to-left text (Arabic, Urdu, Persian, Hebrew…) must not stop the app in text fields:
  # glyph clusters come in visual, descending order.
  rtl_cluster_order_layouter
  # A paragraph that begins with a right-to-left mark runs from the right (`i18n::rtl_marks`).
  rtl_paragraph_direction
  rtl_row_hanging_space
  # The full stop of Hindi, Urdu, Chinese… does not begin a line, a bracket does not end one, and
  # Thai, Lao, Khmer and Burmese do not break inside words. Nor do times and ratios (17:57, 1:1).
  line_break_script_punctuation
  line_break_more_scripts
  line_break_cjk_opening_brackets
  line_break_complex_runs_whole
  line_break_times
  # Deep and tall letters (Tamil, Khmer, Urdu…) are not cut off at the edge of a line, and the dots
  # and marks of Arabic, Khmer, Bengali… stand at the height their font gives.
  text_rows_fit_every_script
  # A centred line stands in the middle, without the space that ends it.
  rows_align_without_end_space
  # A hint that is too long for its field gets smaller instead of running out of it.
  field_hint_fits
  # The keyboard changes nothing in a password while the eye shows it: no capitals or corrections, no full stop.
  shown_password_as_typed
  # A long text is not cut off where the page is low, such as on a phone held sideways.
  read_only_text_whole
  # A long press on text that is only read offers Copy and Select all, not Cut and Paste.
  read_only_text_menu
  # No thin coloured lines around an emoji once many different ones have been shown.
  color_glyph_clean_edge
  # Letters and emoji stay whole when many different ones are on one screen.
  full_glyph_atlas
  # Looking for a missing value does not stop the app because its hint cuts a letter in two.
  script_hint_whole_letters
  # Not text: a click on a notice brings the window to the front (Linux, Wayland and X11).
  linux_raise_window
  # Not text: the app opens on a computer without a graphics card that fits (virtual, remote).
  windows_start_without_graphics_card
  # Not text: a click that brings the window to the front counts as "in front", so no notices then.
  windows_front_by_click
)

# has_all_lines <checkout> <patch>: every line the patch adds is in its file. True for a patch that
# is in, also when a later one changed the lines around it.
has_all_lines() {
  local line file=""
  while IFS= read -r line; do
    case "$line" in
      '+++ b/'*) line="${line%%$'\t'*}"; file="$1/${line#+++ b/}" ;;
      '+'*[![:space:]+]*) grep -qxF -- "${line#+}" "$file" || return 1 ;;
    esac
  done <"$2"
}

# apply_makepad_text_patches <checkout> <folder with the patches>
apply_makepad_text_patches() {
  local name patch
  for name in "${MAKEPAD_TEXT_PATCHES[@]}"; do
    patch="$2/$name.rs.patch"
    has_all_lines "$1" "$patch" && continue
    if ! git -C "$1" apply "$patch" || ! has_all_lines "$1" "$patch"; then
      echo "error: $1 lacks $patch and it does not fit. Delete that folder and run 'cargo fetch'." >&2
      return 1
    fi
  done
}

ensure_makepad_text_patches() {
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
  apply_makepad_text_patches "$makepad" "$root/patches/makepad" || return 1
  # Cargo does not look for changes in a git dependency: build it again once per kind of build and
  # set of patches.
  stamp="$(cargo_target_dir)/.makepad-text-patches$(IFS=; echo "$*")-$(
    cd "$root/patches/makepad" && cat "${MAKEPAD_TEXT_PATCHES[@]/%/.rs.patch}" | git hash-object --stdin | cut -c1-12)"
  if [[ ! -f "$stamp" ]]; then
    cargo clean --manifest-path "$root/Cargo.toml" -p makepad-draw -p makepad-platform -p makepad-script "$@" || return 1
    mkdir -p "$(dirname "$stamp")"
    touch "$stamp"
  fi
}
