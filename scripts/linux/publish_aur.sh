#!/usr/bin/env bash
# Prepare a package for the AUR from the published GitHub release. Runs on Arch, as the person whose
# SSH key is in the AUR account.
#   ./scripts/linux/publish_aur.sh ghalbol               # builds from source on the person's computer
#   ./scripts/linux/publish_aur.sh ghalbol-bin           # installs the ready Arch file
#   ./scripts/linux/publish_aur.sh <package> --push      # the same, then puts it on the AUR
#   ./scripts/linux/publish_aur.sh <package> --try <file>   # for the workflow, with this source
#       archive (ghalbol) or Arch file (ghalbol-bin). PKGDEST=<folder> keeps the package.
#   ./scripts/linux/publish_aur.sh <package> --print     # the PKGBUILD without a checksum
# The version is the one in apps/ghalbol/Cargo.toml. Without --push nothing leaves this computer. It
# builds the package, but does not install it.
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
FILE=ghalbol-linux-x64.pkg.tar.zst

usage() { sed -n 's/^#   \(\.\/.*\)/\1/p' "${BASH_SOURCE[0]}" >&2; exit 2; }
name="${1:-}"
case "$name" in ghalbol | ghalbol-bin) ;; *) usage ;; esac
push=0
try=""
print=0
case "${2:-}" in
  "") ;;
  --push) push=1 ;;
  --try) try="$(realpath "${3:?file}")" ;;
  --print) print=1 ;;
  *) usage ;;
esac

ver="$(sed -n 's/^version = "\(.*\)"$/\1/p' "$ROOT/apps/ghalbol/Cargo.toml" | head -1)"

# list_of <name>: this list of packages in the PKGBUILD that made the published Arch file.
list_of() { sed -n "/^$1=(/,/^)/p" "$ROOT/scripts/linux/arch/PKGBUILD"; }
# pkgbuild <checksum>
pkgbuild() {
  local text
  text="$(<"$ROOT/scripts/linux/aur/$name/PKGBUILD")"
  text="${text//@VERSION@/$ver}"
  text="${text//@SHA256@/$1}"
  text="${text//@DEPENDS@/$(list_of depends)}"
  printf '%s\n' "${text//@MAKEDEPENDS@/$(list_of makedepends)}"
}
if [[ "$print" == 1 ]]; then
  pkgbuild SKIP
  exit 0
fi

for tool in makepkg git curl; do
  command -v "$tool" >/dev/null || { echo "error: $tool is required (this runs on Arch Linux)" >&2; exit 1; }
done
# Not in /tmp, which is memory on Arch: a build from source needs several gigabytes.
work="$(mktemp -d "${TMPDIR:-/var/tmp}/ghalbol-aur.XXXXXX")"
trap 'rm -rf "$work"' EXIT
out="${PKGDEST:-$work}"

write_package() { # <folder> <checksum>
  pkgbuild "$2" >"$1/PKGBUILD"
  if [[ "$name" == ghalbol ]]; then
    cp "$ROOT/scripts/linux/arch/ghalbol.install" "$1/"
  fi
}
build() {
  # The ready file needs nothing to be packed again; a build from source needs its tools.
  local deps=--syncdeps
  [[ "$name" == ghalbol ]] || deps=--nodeps
  SRCDEST="$work" BUILDDIR="$work" PKGDEST="$out" makepkg -f "$deps" --noconfirm
}

if [[ -n "$try" ]]; then
  mkdir "$work/repo"
  if [[ "$name" == ghalbol ]]; then
    cp "$try" "$work/ghalbol-$ver.tar.gz"
  else
    cp "$try" "$work/ghalbol-$ver.pkg.tar.zst"
  fi
  write_package "$work/repo" "$(sha256sum "$try" | cut -d' ' -f1)"
  cd "$work/repo"
  build
  makepkg --printsrcinfo
  if [[ "$name" == ghalbol ]]; then
    echo "Disk space of the build: $(du -sh "$work" | cut -f1)"
  else
    # The same files as in the package that is inside.
    diff <(bsdtar -tf "$try" usr | sort) <(bsdtar -tf "$out"/ghalbol-bin-"$ver"-*.pkg.tar.zst usr | sort)
  fi
  exit 0
fi

if [[ "$name" == ghalbol ]]; then
  curl -fsSL -o "$work/ghalbol-$ver.tar.gz" "https://github.com/gotigin/ghalbol/archive/refs/tags/v$ver.tar.gz" || {
    echo "error: version v$ver is not published on GitHub yet" >&2
    exit 1
  }
  sha="$(sha256sum "$work/ghalbol-$ver.tar.gz" | cut -d' ' -f1)"
else
  sums="$(curl -fsSL "https://github.com/gotigin/ghalbol/releases/download/v$ver/SHA256SUMS")" || {
    echo "error: release v$ver is not published on GitHub yet" >&2
    exit 1
  }
  sha="$(awk -v f="$FILE" '$2 == f {print $1}' <<<"$sums")"
fi
[[ "$sha" =~ ^[0-9a-f]{64}$ ]] || { echo "error: no checksum for version v$ver" >&2; exit 1; }

# A name that nobody uses gives an empty repository, which becomes ours with the first push.
git clone -q "ssh://aur@aur.archlinux.org/$name.git" "$work/repo"
if git -C "$work/repo" rev-parse -q --verify HEAD >/dev/null; then
  old="$(git -C "$work/repo" show HEAD:PKGBUILD)"
  if ! grep -q 'github.com/gotigin/ghalbol/' <<<"$old"; then
    echo "error: somebody else has a package named $name on the AUR" >&2
    exit 1
  fi
fi

write_package "$work/repo" "$sha"
cd "$work/repo"
build
makepkg --printsrcinfo >.SRCINFO
git add PKGBUILD .SRCINFO
[[ "$name" != ghalbol ]] || git add ghalbol.install
if git diff --cached --quiet; then
  echo "The AUR already has version $ver of $name."
  exit 0
fi
git diff --cached --stat
# The public name and address, whatever the git settings of this computer say.
export GIT_AUTHOR_NAME=Gotigin GIT_AUTHOR_EMAIL=support@gotigin.com
export GIT_COMMITTER_NAME=Gotigin GIT_COMMITTER_EMAIL=support@gotigin.com
git commit -q --no-gpg-sign -m "Version $ver"
if [[ "$push" == 1 ]]; then
  git push origin HEAD:master
  echo "Published: https://aur.archlinux.org/packages/$name"
else
  echo "Version $ver of $name builds. To publish it: ./scripts/linux/publish_aur.sh $name --push"
fi
