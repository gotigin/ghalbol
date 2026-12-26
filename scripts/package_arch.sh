#!/usr/bin/env bash
# Build the production Arch Linux package with makepkg. Does not install it.
# Writes dist/ghalbol-<ver>-<pkgrel>-x86_64.pkg.tar.zst
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
ARCH_DIR="$ROOT/scripts/linux/arch"
PKGBUILD="$ARCH_DIR/PKGBUILD"

if [[ ! -f "$PKGBUILD" ]]; then
  echo "error: missing $PKGBUILD" >&2
  exit 1
fi
if ! command -v makepkg >/dev/null 2>&1; then
  echo "error: makepkg is required (this package is for Arch Linux)" >&2
  exit 1
fi

ver="$(sed -n 's/^version = "\(.*\)"$/\1/p' "$ROOT/apps/ghalbol/Cargo.toml" | head -1)"
pkgver="$(sed -n 's/^pkgver=\(.*\)$/\1/p' "$PKGBUILD" | head -1)"
if [[ -z "$ver" || "$ver" != "$pkgver" ]]; then
  echo "error: PKGBUILD pkgver='$pkgver' must match apps/ghalbol/Cargo.toml version='$ver'" >&2
  exit 1
fi

mkdir -p "$ROOT/dist"
# Keep the built package in dist/; src/ and pkg/ stay under the Arch packaging dir.
(
  cd "$ARCH_DIR"
  PKGDEST="$ROOT/dist" makepkg -f --noconfirm
)
pkg=""
for candidate in "$ROOT/dist"/ghalbol-"$ver"-*-x86_64.pkg.tar.*; do
  if [[ -f "$candidate" ]]; then
    pkg="$candidate"
    break
  fi
done
if [[ -z "$pkg" ]]; then
  echo "error: makepkg did not write dist/ghalbol-$ver-*-x86_64.pkg.tar.*" >&2
  exit 1
fi
echo "Wrote dist/$(basename "$pkg")"
