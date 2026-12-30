#!/usr/bin/env bash
# Draw the site's two large pictures from sites/ghalbol/pictures/:
#
#   ./sites/ghalbol/scripts/make-pictures.sh
#
#   link-preview.html → static/media/link-preview.jpg, what chat apps and social
#     sites show when someone pastes a ghalbol.com link: 1200x630 (the size all of
#     them accept for a large preview), a JPEG under 300 KB (some drop bigger
#     pictures, some cannot read WebP).
#   feature.html → the home page's picture: feature.webp in static/media and
#     resources/media, and feature.png for old links to it.
#
# Needs google-chrome-stable (or $CHROME), ImageMagick and the font Inter.
set -euo pipefail

SITE="$(cd "$(dirname "$0")/.." && pwd)"
MAX_BYTES=300000

BROWSER=""
for b in "${CHROME:-}" google-chrome-stable google-chrome; do
  if [[ -n "$b" ]] && command -v "$b" >/dev/null 2>&1; then BROWSER="$b"; break; fi
done
[[ -n "$BROWSER" ]] || { echo "error: google-chrome-stable required (or set CHROME)" >&2; exit 1; }
MAGICK="$(command -v magick || command -v convert || true)"
[[ -n "$MAGICK" ]] || { echo "error: ImageMagick required" >&2; exit 1; }
[[ "$(fc-match -f '%{family}' Inter)" == *Inter* ]] || { echo "error: the font Inter is required" >&2; exit 1; }

WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT

# draw <name> <width> <height>
draw() {
  "$BROWSER" --headless=new --no-first-run --user-data-dir="$WORK/profile" \
    ${CHROME_FLAGS:-} --hide-scrollbars --force-device-scale-factor=1 \
    --default-background-color=00000000 --window-size="$2,$3" \
    --screenshot="$WORK/$1.png" "file://$SITE/pictures/$1.html" >/dev/null 2>&1 || true
  [[ -s "$WORK/$1.png" ]] || { echo "error: $1.html was not drawn" >&2; exit 1; }
  [[ "$("$MAGICK" "$WORK/$1.png" -format '%wx%h' info:)" == "$2x$3" ]] \
    || { echo "error: $1.png is not $2x$3" >&2; exit 1; }
  # Without the screens of the app a picture has few colours.
  (( $("$MAGICK" "$WORK/$1.png" -format '%k' info:) > 5000 )) \
    || { echo "error: $1.html has a picture missing" >&2; exit 1; }
}

draw link-preview 1200 630
draw feature 1072 714

"$MAGICK" "$WORK/link-preview.png" -background white -alpha remove -strip \
  -interlace Plane -sampling-factor 4:4:4 -quality 90 "$WORK/link-preview.jpg"
if (( $(stat -c %s "$WORK/link-preview.jpg") > MAX_BYTES )); then
  echo "error: link-preview.jpg is over $MAX_BYTES bytes" >&2
  exit 1
fi
"$MAGICK" "$WORK/feature.png" -strip -quality 88 "$WORK/feature.webp"

cp "$WORK/link-preview.jpg" "$WORK/feature.webp" "$WORK/feature.png" "$SITE/static/media/"
cp "$WORK/feature.webp" "$SITE/resources/media/"
ls -l "$SITE/static/media/link-preview.jpg" "$SITE/static/media/feature.webp" "$SITE/static/media/feature.png"
