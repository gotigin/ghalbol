#!/usr/bin/env bash
# ghalbol.com packs: every catalogue table has every en.tsv key, in order.
# Hindi and Urdu must be real translations (not English, not @@EN@@).
# data-i18n / siteT / T keys in the static site must exist in en.tsv,
# and the inline English must match the source row.
# The checks live in tools/check-translations (Rust, std only).
set -euo pipefail

SITE="$(cd "$(dirname "$0")/.." && pwd)"
ROOT="$(cd "$SITE/../.." && pwd)"
exec cargo run -q --manifest-path "$ROOT/Cargo.toml" -p check-translations -- "$SITE"
