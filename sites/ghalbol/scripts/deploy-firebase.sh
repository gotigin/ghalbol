#!/usr/bin/env bash
# Deploy ghalbol.com Hosting tree (Makepad home + legal/connect/linux HTML).
# Firebase project: ghalbol (.firebaserc). Custom domains: ghalbol.com, www.
#
#   ./sites/ghalbol/scripts/deploy-firebase.sh
#   ./sites/ghalbol/scripts/deploy-firebase.sh --dry-run
# Real upload: clean main + type Firebase project id at the prompt (deploy lock).
set -euo pipefail

SITE="$(cd "$(dirname "$0")/.." && pwd)"
ROOT="$(cd "$SITE/../.." && pwd)"
DRY=0

PROJECT="$(sed -n 's/.*"default"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p' "$SITE/.firebaserc" 2>/dev/null | head -1)"
if [[ -z "$PROJECT" ]]; then
  echo "error: no default project in sites/ghalbol/.firebaserc" >&2
  exit 1
fi

for arg in "$@"; do
  case "$arg" in
    --dry-run) DRY=1 ;;
    -h|--help)
      sed -n '2,12p' "$0"
      exit 0
      ;;
    *)
      echo "Unknown arg: $arg" >&2
      exit 1
      ;;
  esac
done

# Dev = complete local, deploy = complete production: refuse to deploy if the local/production
# switch is broken (scripts/check-site-dev-prod.sh — static, no network; also run on --dry-run).
"$ROOT/scripts/check-site-dev-prod.sh"

# Deploy lock before any staging/upload. Do not touch systemd units.
# shellcheck source=../../../scripts/require-deploy-lock.sh
source "$ROOT/scripts/require-deploy-lock.sh"
require_deploy_lock "$DRY" "$PROJECT" "$ROOT"

# The button "Write to me on GhalBol" needs the sharing link of the account that answers there.
# The same form as static/connect/index.html accepts.
if ! grep -qiE '^https://ghalbol\.com/connect/([a-z0-9-]+(:|%3A))?[0-9a-f]{64,66}(\?[a-z0-9=&%._~+-]*)?$' "$SITE/write-to-me.txt"; then
  if [[ "$DRY" -eq 1 ]]; then
    echo "note: write-to-me.txt has no sharing link yet; a real deploy stops here" >&2
  else
    echo "error: sites/ghalbol/write-to-me.txt has no sharing link (https://ghalbol.com/connect/…)" >&2
    exit 1
  fi
fi

export PATH="${HOME}/.local/bin:${PATH}"

if ! command -v firebase >/dev/null 2>&1; then
  echo "error: firebase CLI not found (npm i -g firebase-tools)" >&2
  exit 1
fi

"$SITE/scripts/stage-public.sh"

mkdir -p "$SITE/public/i18n"
cp "$SITE"/translations/*.tsv "$SITE/public/i18n/"
if [[ ! -f "$SITE/public/i18n/hi.tsv" || ! -f "$SITE/public/i18n/ur.tsv" ]]; then
  echo "error: public/i18n missing hi.tsv or ur.tsv" >&2
  exit 1
fi

if [[ ! -f "$SITE/public/index.html" || ! -f "$SITE/public/js/firebase-init.js" ]]; then
  echo "error: staging incomplete under $SITE/public" >&2
  exit 1
fi
if ! grep -qE 'ghalbol-site(\.[0-9a-f]+)?\.wasm|web_gl|full_canvas' "$SITE/public/index.html"; then
  echo "error: public/index.html is not the Makepad home" >&2
  exit 1
fi
if [[ ! -f "$SITE/public/.well-known/assetlinks.json" ]]; then
  echo "error: missing assetlinks.json in public/" >&2
  exit 1
fi
if [[ ! -f "$SITE/public/connect/index.html" || ! -f "$SITE/public/download/linux/index.html" || ! -f "$SITE/public/download/android/index.html" ]]; then
  echo "error: missing connect, download/linux or download/android after stage" >&2
  exit 1
fi
if ! grep -q 'lang-nav.js' "$SITE/public/index.html"; then
  echo "error: wasm shell missing lang-nav.js" >&2
  exit 1
fi

# Hosting serves exactly what is in public/: without the bundle, the Linux download that is online
# now would be gone after this deploy. It is git-ignored, so a fresh clone does not have it.
if [[ ! -s "$SITE/public/downloads/ghalbol-linux-x64.tar.gz" ]]; then
  if [[ "$DRY" -eq 1 ]]; then
    echo "note: public/downloads/ghalbol-linux-x64.tar.gz is missing; a real deploy stops here" >&2
  else
    echo "error: missing sites/ghalbol/static/downloads/ghalbol-linux-x64.tar.gz" >&2
    echo "  build it (./scripts/package_linux_release.sh) or fetch the one that is online now" >&2
    exit 1
  fi
fi

# Android copies that did not come from Google Play learn of a new version from this file only.
if [[ ! -s "$SITE/public/downloads/android-version.txt" ]]; then
  if [[ "$DRY" -eq 1 ]]; then
    echo "note: public/downloads/android-version.txt is missing; a real deploy stops here" >&2
  else
    echo "error: missing sites/ghalbol/static/downloads/android-version.txt" >&2
    echo "  write the version of ghalbol-android.apk on GitHub into it (docs/PUBLISH_PLAY_STORE.md)" >&2
    exit 1
  fi
fi

# The Mac app asks for its version here, and /download/iphone needs the app's number in the App Store.
missing=""
[[ -s "$SITE/public/downloads/mac-version.txt" ]] || missing="static/downloads/mac-version.txt"
if grep -q APP_STORE_ID "$SITE/firebase.json"; then missing="$missing APP_STORE_ID in firebase.json"; fi
if [[ -n "$missing" ]]; then
  if [[ "$DRY" -eq 1 ]]; then
    echo "note: missing: $missing; a real deploy stops here" >&2
  else
    echo "error: missing: $missing" >&2
    exit 1
  fi
fi

echo "Deploy Firebase Hosting → project $PROJECT"
cd "$SITE"
if [[ "$DRY" -eq 1 ]]; then
  firebase deploy --only hosting --project "$PROJECT" --dry-run
else
  firebase deploy --only hosting --project "$PROJECT"
fi

echo "Done → https://ghalbol.com/ (confirm /privacy, /connect/…, /download/linux, /.well-known/assetlinks.json)"
