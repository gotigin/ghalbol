#!/usr/bin/env bash
# Regression checks for the Arch Linux package files (no makepkg, no cargo build).
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
PKGBUILD="$ROOT/scripts/linux/arch/PKGBUILD"
INSTALL="$ROOT/scripts/linux/arch/ghalbol.install"
PACK="$ROOT/scripts/package_arch.sh"

fail() {
  echo "check_arch_pkgbuild: $*" >&2
  exit 1
}

[[ -f "$PKGBUILD" ]] || fail "missing $PKGBUILD"
[[ -f "$INSTALL" ]] || fail "missing $INSTALL"
[[ -x "$PACK" ]] || fail "package_arch.sh must be executable"

bash -n "$PKGBUILD" || fail "PKGBUILD is not valid bash"
bash -n "$INSTALL" || fail "ghalbol.install is not valid bash"
bash -n "$PACK" || fail "package_arch.sh is not valid bash"

ver="$(sed -n 's/^version = "\(.*\)"$/\1/p' "$ROOT/apps/ghalbol/Cargo.toml" | head -1)"
pkgver="$(sed -n 's/^pkgver=\(.*\)$/\1/p' "$PKGBUILD" | head -1)"
[[ -n "$ver" && "$ver" == "$pkgver" ]] || fail "pkgver='$pkgver' must match Cargo.toml version='$ver'"

grep -q 'pkgname=ghalbol' "$PKGBUILD" || fail "pkgname must be ghalbol"
grep -q "arch=('x86_64')" "$PKGBUILD" || fail "arch must be x86_64"
grep -q 'install=ghalbol.install' "$PKGBUILD" || fail "PKGBUILD must use ghalbol.install"
grep -q "!lto" "$PKGBUILD" || fail "PKGBUILD must disable makepkg lto for the native static libraries"
grep -q 'stage_linux_system_root' "$PKGBUILD" || fail "must install the same files as the .deb and .rpm"
grep -q 'com.ghalbol' "$ROOT/apps/ghalbol/env/production.env" || fail "production app id must stay com.ghalbol"
grep -q 'update-desktop-database' "$INSTALL" || fail "install script must refresh the desktop database"

# A script that was renamed would only be missed when somebody builds the package.
while read -r script; do
  [[ -f "$ROOT/$script" ]] || fail "PKGBUILD uses $script, which does not exist"
done < <(grep -oE 'scripts/[A-Za-z0-9_/-]+\.sh' "$PKGBUILD" | sort -u)

echo "check_arch_pkgbuild: OK"
