#!/usr/bin/env bash
# .deb and .rpm from the binary that ./scripts/package_linux_release.sh built just before.
# Writes dist/ghalbol-linux-x64.deb and dist/ghalbol-linux-x64.rpm. Installs nothing.
#
# The packages run on Linux systems at least as new as the one they are built on. The workflow
# "Packages" (.github/workflows/packages.yml) builds them on Ubuntu 22.04 for that reason.
# Needs dpkg-deb, dpkg-shlibdeps and rpmbuild (Ubuntu: dpkg-dev rpm).
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"

export GHALBOL_ROOT="$ROOT"
export GHALBOL_APP_DIR="$ROOT/apps/ghalbol"
export GHALBOL_ENV_DIR="$GHALBOL_APP_DIR/env"

source "$ROOT/scripts/load-ghalbol-env.sh"
source "$ROOT/scripts/desktop-resources.sh"
source "$ROOT/scripts/desktop-ids.sh"
source "$ROOT/scripts/cargo-target-dir.sh"
source "$ROOT/scripts/linux/stage-system-root.sh"

for tool in dpkg-deb dpkg-shlibdeps rpmbuild; do
  command -v "$tool" >/dev/null || { echo "error: $tool is required" >&2; exit 1; }
done

load_ghalbol_env production
VER="$(sed -n 's/^version = "\(.*\)"$/\1/p' "$GHALBOL_APP_DIR/Cargo.toml" | head -1)"
VENDOR='GOTIGIN SOFTWARE & HARDWARE PRIVATE LIMITED'
SUMMARY='Private messages, voice and video calls'
ABOUT='Encrypted one-to-one messenger. No phone number or email address needed.'

WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT
FILES="$WORK/root"
mkdir -p "$FILES" "$ROOT/dist"
stage_linux_system_root "$FILES" "$(cargo_target_dir)/release/ghalbol-app"
BIN="$FILES/usr/lib/ghalbol/$(desktop_bin_name)"

# --- .deb ---
DEB="$WORK/deb"
mkdir -p "$DEB/debian"
cp -a "$FILES" "$DEB/root"
printf 'Source: ghalbol\n\nPackage: ghalbol\nArchitecture: amd64\n' >"$DEB/debian/control"
LIBS="$(cd "$DEB" && dpkg-shlibdeps -O "$BIN" | sed -n 's/^shlibs:Depends=//p')"
[[ -n "$LIBS" ]] || { echo "error: dpkg-shlibdeps found no libraries" >&2; exit 1; }
DOC="$DEB/root/usr/share/doc/ghalbol"
mkdir -p "$DOC" "$DEB/root/DEBIAN"
{
  echo "GhalBol, https://github.com/gotigin/ghalbol"
  echo "Licence: MIT or Apache-2.0, as you choose."
  echo
  cat "$ROOT/LICENSE-MIT"
  echo
  cat "$ROOT/LICENSE-APACHE"
} >"$DOC/copyright"
# libEGL is opened while the app runs, so dpkg-shlibdeps can't see it.
cat >"$DEB/root/DEBIAN/control" <<EOF
Package: ghalbol
Version: $VER
Architecture: amd64
Maintainer: $VENDOR <support@gotigin.com>
Installed-Size: $(du -sk "$DEB/root/usr" | cut -f1)
Depends: $LIBS, libegl1, xdg-utils
Suggests: tor, espeak-ng
Section: net
Priority: optional
Homepage: https://ghalbol.com
Description: $SUMMARY
 $ABOUT
EOF
dpkg-deb --root-owner-group --build "$DEB/root" "$ROOT/dist/ghalbol-linux-x64.deb"

# --- .rpm --- (rpmbuild finds the linked libraries itself)
cat >"$WORK/ghalbol.spec" <<EOF
%global debug_package %{nil}
%global __os_install_post %{nil}
%global _build_id_links none
Name: ghalbol
Version: $VER
Release: 1
Summary: $SUMMARY
License: MIT OR Apache-2.0
Vendor: $VENDOR
URL: https://ghalbol.com
Requires: libEGL.so.1()(64bit)
Requires: xdg-utils
Suggests: tor
Suggests: espeak-ng
%description
$ABOUT
%install
cp -a "$FILES/." "%{buildroot}/"
install -Dm644 "$ROOT/LICENSE-MIT" "%{buildroot}/usr/share/licenses/ghalbol/LICENSE-MIT"
install -Dm644 "$ROOT/LICENSE-APACHE" "%{buildroot}/usr/share/licenses/ghalbol/LICENSE-APACHE"
%files
%defattr(-,root,root,-)
/usr/bin/$(desktop_bin_name)
/usr/lib/ghalbol
/usr/share/applications/$(desktop_entry_id).desktop
/usr/share/icons/hicolor/*/apps/$(desktop_entry_id).png
%license /usr/share/licenses/ghalbol
EOF
rpmbuild -bb --quiet --target x86_64 \
  --define "_topdir $WORK/rpm" --define "_binary_payload w19.zstdio" "$WORK/ghalbol.spec"
mv -f "$WORK/rpm/RPMS/x86_64/"ghalbol-*.rpm "$ROOT/dist/ghalbol-linux-x64.rpm"

echo "Wrote dist/ghalbol-linux-x64.deb and dist/ghalbol-linux-x64.rpm ($VER)"
