#!/usr/bin/env bash
# Desktop live-dev for THIS app (Ghal Bol messenger): loads
# apps/ghalbol/env/development.env then runs with --hot --remote.
# Usage: ./apps/ghalbol/scripts/dev.sh   or: cargo ghalbol-dev
#
# Dev = local, release = production: this build talks only to the local dev stack
# (scripts/dev-servers.sh up — coord :18865, delivery :18870).
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/../../.." && pwd)"
cd "$ROOT"
source "$ROOT/scripts/load-ghalbol-env.sh"
source "$ROOT/scripts/cargo-target-dir.sh"
source "$ROOT/scripts/makepad-text-patches.sh"
export GHALBOL_ROOT="$ROOT"
export GHALBOL_APP_DIR="$ROOT/apps/ghalbol"
export GHALBOL_ENV_DIR="$GHALBOL_APP_DIR/env"
load_ghalbol_env development
if ! "$ROOT/scripts/dev-servers.sh" status >/dev/null 2>&1; then
  echo "note: local dev servers are not running — start them with scripts/dev-servers.sh up" >&2
fi
ensure_makepad_text_patches
exec cargo run -p ghalbol_app -- "$@" --hot --remote
