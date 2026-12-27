#!/usr/bin/env bash
# Update the programs on the production server. Both run on the same machine:
# coord.ghalbol.com (ghalbol-coord) and delivery.ghalbol.com (ghalbol-delivery).
#
#   GHALBOL_SERVER=<ssh name> scripts/deploy_servers.sh --check          # look only, changes nothing
#   GHALBOL_SERVER=<ssh name> scripts/deploy_servers.sh coord            # one program
#   GHALBOL_SERVER=<ssh name> scripts/deploy_servers.sh coord delivery   # both
#
# The ssh name comes from your own ~/.ssh/config; the login needs sudo. Units and nginx are not
# touched: ghalbol_coord/deploy/README.md. When a new program does not answer, the one before it
# is put back.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

usage() { sed -n '5,7p' "${BASH_SOURCE[0]}" | sed 's/^#   //' >&2; exit 2; }

SERVER="${GHALBOL_SERVER:-}"
[[ -n "$SERVER" && $# -gt 0 ]] || usage
check=0
names=()
for arg in "$@"; do
  case "$arg" in
    --check) check=1 ;;
    coord | delivery) names+=("$arg") ;;
    *) usage ;;
  esac
done
if (( check )); then
  (( ${#names[@]} == 0 )) || usage
  names=(coord delivery)
fi

port_of() { [[ "$1" == coord ]] && echo 8765 || echo 8770; }
url_of() {
  [[ "$1" == coord ]] && echo https://coord.ghalbol.com/health || echo https://delivery.ghalbol.com:55003/health
}

# A coord without the monthly limit can cost any amount of money.
check_limit() {
  local env
  env="$(ssh "$SERVER" systemctl show -p Environment ghalbol-coord)"
  if [[ "$env" == *GHALBOL_COORD_MONTH_GB=[1-9]* ]]; then
    echo "coord: monthly traffic limit is set"
  else
    echo "error: GHALBOL_COORD_MONTH_GB is not set for ghalbol-coord on the server" >&2
    return 1
  fi
}

check_public() {
  local name="$1" answer
  answer="$(curl -fsS --connect-timeout 10 --max-time 20 "$(url_of "$name")")" || {
    echo "error: $(url_of "$name") does not answer" >&2
    return 1
  }
  if [[ "$answer" != *"\"service\":\"ghalbol_$name\""* ]]; then
    echo "error: $(url_of "$name") is not ghalbol_$name: $answer" >&2
    return 1
  fi
  echo "$name: $(url_of "$name") answers"
}

if (( check )); then
  failed=0
  check_limit || failed=1
  for name in "${names[@]}"; do
    check_public "$name" || failed=1
  done
  exit "$failed"
fi

if [[ -n "$(git status --porcelain)" ]]; then
  echo "error: there are uncommitted changes; deploy a commit" >&2
  exit 1
fi
for name in "${names[@]}"; do
  [[ "$name" != coord ]] || check_limit
done

export RUSTFLAGS="${RUSTFLAGS:--D warnings}"
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
echo "== build $(git rev-parse --short HEAD): ${names[*]} =="
for name in "${names[@]}"; do
  cargo build --release -p "ghalbol_$name" --bin "ghalbol-$name"
done

for name in "${names[@]}"; do
  echo "== $name =="
  sum="$(sha256sum "$CARGO_TARGET_DIR/release/ghalbol-$name" | cut -d' ' -f1)"
  scp -q "$CARGO_TARGET_DIR/release/ghalbol-$name" "$SERVER:/tmp/ghalbol-$name.new"
  ssh "$SERVER" bash -s -- "ghalbol-$name" "$(port_of "$name")" "$sum" <<'REMOTE'
set -euo pipefail
unit="$1" port="$2" sum="$3"
new="/tmp/$unit.new" live="/usr/local/bin/$unit" before="/usr/local/bin/$unit.before"
trap 'rm -f "$new"' EXIT
echo "$sum  $new" | sha256sum -c --quiet
chmod 755 "$new"
# A program built against a newer system library would not start here.
libs="$(ldd "$new" 2>&1)" || libs="not found: $libs"
if [[ "$libs" == *"not found"* ]]; then
  grep 'not found' <<<"$libs" >&2
  echo "error: $unit does not run on this server, nothing was changed" >&2
  exit 1
fi

answers() {
  local _
  for _ in $(seq 1 20); do
    if systemctl is-active --quiet "$unit" && curl -fsS --max-time 2 "http://127.0.0.1:$port/health" >/dev/null 2>&1; then
      return 0
    fi
    sleep 0.5
  done
  return 1
}

sudo cp -p "$live" "$before"
# Same folder, then rename: the running program is replaced in one step.
sudo install -o root -g root -m 755 "$new" "$live.new"
sudo mv "$live.new" "$live"
if sudo systemctl restart "$unit" && answers; then
  echo "$unit: runs"
  exit 0
fi
echo "error: $unit does not answer, putting the one before back" >&2
sudo journalctl -u "$unit" -n 20 --no-pager >&2 || true
sudo mv "$before" "$live"
sudo systemctl restart "$unit" || true
answers && echo "$unit: the one before runs again" >&2
exit 1
REMOTE
  check_public "$name"
done
echo "OK: $(git rev-parse --short HEAD) is live"
