#!/usr/bin/env bash
# Cut the CJK faces the ghalbol.com Makepad home needs for its language packs.
#
#   FONT_TOOLS=<font-tools binary> ./sites/ghalbol/scripts/site-cjk-font.sh
#
# Writes sites/ghalbol/resources/fonts/SiteCJK-{SC,TC,JP,KR}.otf: Noto Sans CJK
# Regular (OFL) cut to the characters of translations/zh.tsv, zh-Hant.tsv,
# ja.tsv and ko.tsv — one face per language so Han characters take their own
# regional shapes. Each loads only when a visitor picks that language
# (font_cjk_* in src/ui.rs). Rerun this whenever one of those packs changes:
# a character the face lacks draws as an empty box on the home page.
#
# Same cut as the Kumkaj / Wadhu / gotigin sites (their scripts/site-cjk-font.sh).
# This workspace has no font-tools crate of its own: FONT_TOOLS names the binary
# built from one of those workspaces' tools/font-tools (cargo build --release
# -p font-tools there); one on PATH is used otherwise.
#
# Source: the official notofonts/noto-cjk release Sans2.004 (pinned URL, checked
# against its SHA-256), downloaded once into ~/.cache/kumkaj-fonts (shared with
# the other workspaces). Never a copy from the machine's own font folders.
# NOTO_CJK_TTC=<file> uses a local copy of that same release instead.
set -euo pipefail
SITE="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
CJK_URL="https://raw.githubusercontent.com/notofonts/noto-cjk/Sans2.004/Sans/OTC/NotoSansCJK-Regular.ttc"
CJK_SHA256="b76b0433203017ca80401b2ee0dd69350349871c4b19d504c34dbdd80541690a"
FONT_TOOLS="${FONT_TOOLS:-$(command -v font-tools || true)}"
if [[ -z "$FONT_TOOLS" || ! -x "$FONT_TOOLS" ]]; then
  echo "error: set FONT_TOOLS to a font-tools binary (tools/font-tools in the Kumkaj or Wadhu workspace)" >&2
  exit 1
fi
if [[ -n "${NOTO_CJK_TTC:-}" ]]; then
  TTC="$NOTO_CJK_TTC"
else
  CACHE="${XDG_CACHE_HOME:-$HOME/.cache}/kumkaj-fonts"
  TTC="$CACHE/NotoSansCJK-Regular-Sans2.004.ttc"
  if [[ ! -f "$TTC" ]]; then
    mkdir -p "$CACHE"
    echo "Downloading Noto Sans CJK (Sans2.004, ~19 MB) from notofonts/noto-cjk…"
    curl -fL --retry 2 -o "$TTC.part" "$CJK_URL"
    mv "$TTC.part" "$TTC"
  fi
fi
[[ -f "$TTC" ]] || { echo "error: missing $TTC" >&2; exit 1; }
echo "$CJK_SHA256  $TTC" | sha256sum -c --quiet - \
  || { echo "error: $TTC is not the pinned Noto Sans CJK Sans2.004 release" >&2; exit 1; }
WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT
# face index in the collection: 0 JP, 1 KR, 2 SC, 3 TC
for spec in "zh:SC:2" "zh-Hant:TC:3" "ja:JP:0" "ko:KR:1"; do
  IFS=: read -r code tag index <<<"$spec"
  pack="$SITE/translations/$code.tsv"
  [[ -f "$pack" ]] || { echo "error: missing $pack" >&2; exit 1; }
  {
    cut -f2- "$pack"
    # Each language's own name (yue reads the Traditional pack and face).
    for lang in $code $([[ $code == zh-Hant ]] && echo yue); do
      grep -h "code: \"$lang\"" "$SITE/../_shared/i18n/languages.rs" \
        | sed -n 's/.*native_name: "\([^"]*\)".*/\1/p' || true
    done
    # Punctuation and digits the copy may use in full width.
    printf '，。、；：？！「」『』（）《》〈〉【】・…—～％０１２３４５６７８９'
  } | LC_ALL=C.UTF-8 grep -o . | LC_ALL=C.UTF-8 sort -u | tr -d '\n' > "$WORK/$tag.txt"
  out="$SITE/resources/fonts/SiteCJK-$tag.otf"
  "$FONT_TOOLS" subset "$TTC" --font-number="$index" --text-file="$WORK/$tag.txt" \
    --layout-features='*' --notdef-outline --output-file="$out"
  echo "SiteCJK-$tag.otf ($code): $(LC_ALL=C.UTF-8 wc -m < "$WORK/$tag.txt") characters, $(( $(stat -c %s "$out") / 1024 )) KB"
done
