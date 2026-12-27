#!/usr/bin/env bash
# Prepare the AUR package ghalbol-bin from the published GitHub release. Runs on Arch, as the person
# whose SSH key is in the AUR account.
#   ./scripts/linux/publish_aur.sh          # the version in apps/ghalbol/Cargo.toml
#   ./scripts/linux/publish_aur.sh --push   # the same, then puts it on the AUR
#   ./scripts/linux/publish_aur.sh --try <file.pkg.tar.zst>   # before a release, for the workflow
# Without --push nothing leaves this computer. It builds the package, but does not install it.
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
FILE=ghalbol-linux-x64.pkg.tar.zst
AUR=ssh://aur@aur.archlinux.org/ghalbol-bin.git

push=0
try=""
case "${1:-}" in
  "") ;;
  --push) push=1 ;;
  --try) try="$(realpath "${2:?file}")" ;;
  *) echo "usage: publish_aur.sh [--push | --try <file.pkg.tar.zst>]" >&2; exit 2 ;;
esac
for tool in makepkg git curl; do
  command -v "$tool" >/dev/null || { echo "error: $tool is required (this runs on Arch Linux)" >&2; exit 1; }
done

ver="$(sed -n 's/^version = "\(.*\)"$/\1/p' "$ROOT/apps/ghalbol/Cargo.toml" | head -1)"
work="$(mktemp -d "${TMPDIR:-/tmp}/ghalbol-aur.XXXXXX")"
trap 'rm -rf "$work"' EXIT

# write_package <folder> <checksum>: with the dependencies of the package that is inside.
write_package() {
  local depends text
  depends="$(sed -n '/^depends=(/,/^)/p' "$ROOT/scripts/linux/arch/PKGBUILD")"
  text="$(<"$ROOT/scripts/linux/aur/PKGBUILD")"
  text="${text//@VERSION@/$ver}"
  text="${text//@SHA256@/$2}"
  printf '%s\n' "${text//@DEPENDS@/$depends}" >"$1/PKGBUILD"
}
build() { SRCDEST="$work" BUILDDIR="$work" PKGDEST="$work" makepkg -f --nodeps --noconfirm; }

if [[ -n "$try" ]]; then
  mkdir "$work/repo"
  cp "$try" "$work/ghalbol-$ver.pkg.tar.zst"
  write_package "$work/repo" "$(sha256sum "$try" | cut -d' ' -f1)"
  cd "$work/repo"
  build
  makepkg --printsrcinfo
  # The same files as in the package that is inside.
  diff <(bsdtar -tf "$try" usr | sort) <(bsdtar -tf "$work"/ghalbol-bin-*.pkg.tar.zst usr | sort)
  exit 0
fi

sums="$(curl -fsSL "https://github.com/gotigin/ghalbol/releases/download/v$ver/SHA256SUMS")" || {
  echo "error: release v$ver is not published on GitHub yet" >&2
  exit 1
}
sha="$(awk -v f="$FILE" '$2 == f {print $1}' <<<"$sums")"
[[ "$sha" =~ ^[0-9a-f]{64}$ ]] || { echo "error: release v$ver has no checksum for $FILE" >&2; exit 1; }

# A name that nobody uses gives an empty repository, which becomes ours with the first push.
git clone -q "$AUR" "$work/repo"
if git -C "$work/repo" rev-parse -q --verify HEAD >/dev/null; then
  old="$(git -C "$work/repo" show HEAD:PKGBUILD)"
  if ! grep -q 'github.com/gotigin/ghalbol/' <<<"$old"; then
    echo "error: somebody else has a package named ghalbol-bin on the AUR" >&2
    exit 1
  fi
fi

write_package "$work/repo" "$sha"
cd "$work/repo"
build
makepkg --printsrcinfo >.SRCINFO
git add PKGBUILD .SRCINFO
if git diff --cached --quiet; then
  echo "The AUR already has version $ver."
  exit 0
fi
git diff --cached --stat
git commit -q -m "Version $ver"
if [[ "$push" == 1 ]]; then
  git push origin HEAD:master
  echo "Published: https://aur.archlinux.org/packages/ghalbol-bin"
else
  echo "Version $ver builds. To publish it: ./scripts/linux/publish_aur.sh --push"
fi
