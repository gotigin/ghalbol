#!/usr/bin/env bash
# Signs the files of a release, so that installed copies can update themselves
# (ghalbol_core/src/signed_release.rs). Writes ghalbol-update.txt into the folder with the files.
#
#   scripts/linux/sign_update.sh <version> <folder with ghalbol-linux-x64.* and ghalbol-macos.dmg>
#
# Without the .dmg, copies for the Mac send people to the download page.
#
# The key lies only on the release computer: GHALBOL_UPDATE_KEY, or
# local/keys/update/ghalbol-update.pem in the repository's folder (git ignores it).
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
VERSION="${1:?usage: $0 <version> <folder>}"
FOLDER="${2:?usage: $0 <version> <folder>}"
KEY="${GHALBOL_UPDATE_KEY:-$ROOT/local/keys/update/ghalbol-update.pem}"
[[ "$VERSION" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || { echo "not a version: $VERSION" >&2; exit 1; }
[[ -f "$KEY" ]] || { echo "no key: $KEY" >&2; exit 1; }

public="$(openssl pkey -in "$KEY" -pubout -outform DER | tail -c 32 | od -An -tx1 | tr -d ' \n')"
if ! grep -qF "const SIGNED_BY: &str = \"$public\";" "$ROOT/ghalbol_core/src/signed_release.rs"; then
  echo "the app knows another key than $KEY" >&2
  exit 1
fi

work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
(
  cd "$FOLDER"
  for file in ghalbol-linux-x64.{tar.gz,deb,rpm}; do
    [[ -f "$file" ]] || { echo "missing: $FOLDER/$file" >&2; exit 1; }
  done
  # The package names its version itself; a list with the wrong one would be refused by every copy.
  inside="$(tar -xzOf ghalbol-linux-x64.tar.gz ghalbol/version.txt)"
  [[ "$inside" == "$VERSION" ]] || { echo "the archive holds version $inside, not $VERSION" >&2; exit 1; }
  printf 'ghalbol-update 1\nversion %s\n' "$VERSION"
  sha256sum ghalbol-linux-x64.{tar.gz,deb,rpm}
  if [[ -f ghalbol-macos.dmg ]]; then sha256sum ghalbol-macos.dmg
  else echo "WITHOUT the Mac: no $FOLDER/ghalbol-macos.dmg" >&2; fi
) >"$work/list"
openssl pkeyutl -sign -rawin -inkey "$KEY" -in "$work/list" -out "$work/signature"
openssl pkey -in "$KEY" -pubout -out "$work/public.pem"
openssl pkeyutl -verify -rawin -pubin -inkey "$work/public.pem" -in "$work/list" -sigfile "$work/signature" >/dev/null
{
  cat "$work/list"
  echo "signature $(base64 -w0 "$work/signature")"
} >"$FOLDER/ghalbol-update.txt"
echo "Wrote $FOLDER/ghalbol-update.txt"
