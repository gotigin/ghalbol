#!/usr/bin/env bash
# Resolve cargo-makepad for Makepad rev 1f60033 (same as ghalbol apps).
# Source from other scripts:  source "$SITE/scripts/makepad-tools.sh"
REV="${GHALBOL_MAKEPAD_REV:-1f60033ed3b1158cb7bf93accf1c91e0166c9373}"
SHORT="${REV:0:7}"
CHECKOUTS="${CARGO_HOME:-$HOME/.cargo}/git/checkouts"

resolve_makepad_root() {
  if [[ -n "${MAKEPAD_ROOT:-}" && -d "$MAKEPAD_ROOT/tools/cargo_makepad" ]]; then
    return 0
  fi
  MAKEPAD_ROOT=""
  local d
  for d in "$CHECKOUTS"/makepad-*/"$SHORT"; do
    if [[ -d "$d/tools/cargo_makepad" ]]; then
      MAKEPAD_ROOT="$d"
      break
    fi
  done
  if [[ -z "$MAKEPAD_ROOT" && -d "$CHECKOUTS/makepad-ec2f134f34cd9f98/$SHORT" ]]; then
    MAKEPAD_ROOT="$CHECKOUTS/makepad-ec2f134f34cd9f98/$SHORT"
  fi
  if [[ -z "$MAKEPAD_ROOT" || ! -d "$MAKEPAD_ROOT/tools/cargo_makepad" ]]; then
    echo "error: Makepad checkout $SHORT not found under $CHECKOUTS" >&2
    echo "  cargo check -p ghalbol-site once to fetch it, or set MAKEPAD_ROOT" >&2
    return 1
  fi
}

# Site-only Makepad fixes (sites/ghalbol/patches/makepad), applied in name
# order after the workspace web patches. Cargo never re-checks a git
# dependency's sources, so when the set of site patches changes, the wasm
# copies of the patched crates are cleaned and rebuilt from the patched
# checkout. The app builds from the same checkout and picks a patch up on its
# next compile of that crate (docs/WEB_SITE.md § Makepad patches lists what
# each one changes there). A patch is checked on its own against the tree as
# it stands, both on a fresh checkout and on one that has the others: no hunk
# may change a line another patch changes or uses as context.
apply_site_makepad_patches() {
  local root="$1"
  local dir
  dir="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)/patches/makepad"
  [[ -d "$dir" ]] || return 0
  local p name
  for p in "$dir"/*.patch; do
    [[ -f "$p" ]] || continue
    name="$(basename "$p")"
    if git -C "$MAKEPAD_ROOT" apply --reverse --check "$p" >/dev/null 2>&1; then
      echo "  site patch $name already applied"
    elif git -C "$MAKEPAD_ROOT" apply --check "$p" >/dev/null 2>&1; then
      git -C "$MAKEPAD_ROOT" apply "$p"
      echo "  applied site patch $name"
    else
      echo "error: site patch $name does not apply to $MAKEPAD_ROOT" >&2
      return 1
    fi
  done
  # cargo-makepad builds wasm into target/wasm32-unknown-unknown/<profile> with
  # the target spec it writes under target/makepad-wasm-target/<threads|single>;
  # both specs share that one directory, so one clean per profile is enough.
  # The site patches touch makepad-platform (draw_vars, resource log),
  # makepad-draw (text direction, line breaks, glyph atlas), makepad-widgets
  # (paragraph alignment), sdfer (glyph distance fields) and
  # makepad-script-derive (the script_mod! macro: wasm manifest paths without
  # the build machine's folders). All five are cleaned — the macro is a host
  # build, which `cargo clean -p` removes for these specs too, so every crate
  # that expands it is expanded again — and the site above them rebuilds. A
  # patch to another crate adds it here.
  local stamp_dir="$root/target/makepad-wasm-target"
  local stamp="$stamp_dir/.ghalbol-site-patches"
  local want spec
  local crates=(-p makepad-platform -p makepad-draw -p makepad-widgets -p sdfer -p makepad-script-derive)
  want="$(cat "$dir"/*.patch "$root"/patches/makepad/{rtl,line_break}_*.patch | sha256sum | cut -c1-16)"
  if [[ "$(cat "$stamp" 2>/dev/null)" != "$want" ]]; then
    for spec in "$stamp_dir"/{single,threads}/wasm32-unknown-unknown.json; do
      [[ -f "$spec" ]] || continue
      echo "  site patches changed: rebuilding the patched Makepad crates for wasm"
      (cd "$root" && rustup run nightly cargo clean -q "${crates[@]}" --target "$spec" -Z json-target-spec \
        && rustup run nightly cargo clean -q "${crates[@]}" --release --target "$spec" -Z json-target-spec) || return 1
      break
    done
    mkdir -p "$stamp_dir"
    printf '%s\n' "$want" >"$stamp"
  fi
}

cargo_makepad() {
  resolve_makepad_root || return 1
  # Web Instant panic fix (and any other site wasm patches) before build.
  local ROOT_FOR_PATCH
  ROOT_FOR_PATCH="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd)"
  if [[ -x "$ROOT_FOR_PATCH/scripts/apply-makepad-web-patches.sh" ]]; then
    MAKEPAD_ROOT="$MAKEPAD_ROOT" "$ROOT_FOR_PATCH/scripts/apply-makepad-web-patches.sh"
  fi
  apply_site_makepad_patches "$ROOT_FOR_PATCH" || return 1
  # Prefer a built cargo-makepad binary so we do not rebuild the tool (and its
  # upstream deprecation noise) on every site run.
  local BIN="$MAKEPAD_ROOT/target/debug/cargo-makepad"
  if [[ ! -x "$BIN" ]]; then
    cargo build -q --manifest-path "$MAKEPAD_ROOT/tools/cargo_makepad/Cargo.toml"
  fi
  "$BIN" "$@"
}
