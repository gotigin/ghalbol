#!/usr/bin/env bash
# Small changes that some crates of others need before they compile for iPhone
# (patches/crates/<crate>-<version>.patch). Only the iPhone build calls this; the other systems build
# the crates as they are. Fails when Cargo.lock moved on to another version: look then whether the
# change is still needed.
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"

cargo fetch --quiet --manifest-path "$ROOT/Cargo.toml" --locked
for patch in "$ROOT"/patches/crates/*.patch; do
  crate="$(basename "$patch" .patch)"
  name="${crate%-*}" version="${crate##*-}"
  if ! grep -A1 "^name = \"$name\"$" "$ROOT/Cargo.lock" | grep -qx "version = \"$version\""; then
    echo "error: Cargo.lock has another version of $name than $patch" >&2
    exit 1
  fi
  found=0
  for dir in "${CARGO_HOME:-$HOME/.cargo}"/registry/src/*/"$crate"; do
    [[ -d "$dir" ]] || continue
    found=1
    patch --quiet --binary -p1 -R --dry-run --force -d "$dir" <"$patch" >/dev/null 2>&1 && continue
    patch --quiet --binary -p1 --forward -d "$dir" <"$patch"
  done
  if [[ $found == 0 ]]; then
    echo "error: $crate is not downloaded" >&2
    exit 1
  fi
done
echo "iPhone crate patches: ok"
