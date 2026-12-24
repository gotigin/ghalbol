# shellcheck shell=bash
# Guards for local Ghal Bol dev servers — sourced by scripts/dev-servers.sh and
# ghalbol_coord/deploy/run_server.sh. Do not execute directly.
#
# A developer machine may also BE the production home mailbox: ghalbol-delivery
# (127.0.0.1:8770, reached from the GCP front through ghalbol-delivery-tunnel), with its data
# under ~/.local/share/com.ghalbol.delivery. A retired home coord may have left data under
# ~/.local/share/com.ghalbol.coord (pre-rename: com.ghal_bol.*). The production coord
# (coord.ghalbol.com) uses 8765 behind nginx on its own VM. Dev servers never use those ports
# or that data. Ports 18765-18767 belong to the Wadhu SMS gateway.

GHALBOL_DEV_FORBIDDEN_PORTS=(8765 8770 8443 55003 18765 18766 18767)

# ghalbol_dev_refuse_port <port> <what>
ghalbol_dev_refuse_port() {
  local port="$1" what="$2" p
  if [[ ! "$port" =~ ^[0-9]{1,5}$ ]] || (( 10#$port < 1 || 10#$port > 65535 )); then
    echo "refusing: $what port '$port' is not a TCP port" >&2
    return 1
  fi
  for p in "${GHALBOL_DEV_FORBIDDEN_PORTS[@]}"; do
    if (( 10#$port == p )); then
      echo "refusing: $what port $port is reserved (production server ports 8765/8770/8443/55003, Wadhu SMS gateway 18765-18767)" >&2
      return 1
    fi
  done
}

# Production data roots, with the (non-production) parent directory resolved.
ghalbol_dev_production_roots() {
  local share ns
  for share in "${XDG_DATA_HOME:-$HOME/.local/share}" "$HOME/.local/share"; do
    share="$(realpath -m -- "$share")"
    for ns in com.ghalbol.coord com.ghal_bol.coord com.ghalbol.delivery com.ghal_bol.delivery; do
      printf '%s\n' "$share/$ns"
    done
  done
}

# ghalbol_dev_refuse_prod_path <path> <what>: refuse a path at or under a production data
# root. Checked as written first (no filesystem access at all), then with symlinks resolved;
# the path need not exist yet.
ghalbol_dev_refuse_prod_path() {
  local path="$1" what="$2" candidate root mode
  if [[ -z "$path" ]]; then
    echo "refusing: $what is empty" >&2
    return 1
  fi
  for mode in -s ""; do
    # shellcheck disable=SC2086 # empty $mode = resolve symlinks
    candidate="$(realpath -m $mode -- "$path")"
    while IFS= read -r root; do
      case "$candidate/" in
        "$root/"*)
          echo "refusing: $what ($path) is production data under $root" >&2
          return 1
          ;;
      esac
    done < <(ghalbol_dev_production_roots)
  done
}

# ghalbol_dev_is_local_ipv4 <ip>: loopback (127/8) or RFC 1918 (10/8, 172.16/12, 192.168/16).
ghalbol_dev_is_local_ipv4() {
  local ip="$1" a b c d
  [[ "$ip" =~ ^([0-9]{1,3})\.([0-9]{1,3})\.([0-9]{1,3})\.([0-9]{1,3})$ ]] || return 1
  a=$((10#${BASH_REMATCH[1]})) b=$((10#${BASH_REMATCH[2]}))
  c=$((10#${BASH_REMATCH[3]})) d=$((10#${BASH_REMATCH[4]}))
  (( a <= 255 && b <= 255 && c <= 255 && d <= 255 )) || return 1
  (( a == 127 || a == 10 || (a == 172 && b >= 16 && b <= 31) || (a == 192 && b == 168) ))
}

# ghalbol_dev_check_host <ip>: GHALBOL_DEV_HOST must be a loopback or RFC 1918 IPv4 literal.
ghalbol_dev_check_host() {
  if ! ghalbol_dev_is_local_ipv4 "$1"; then
    echo "refusing: GHALBOL_DEV_HOST='$1' must be a loopback or RFC 1918 IPv4 address (127.0.0.1, 10.0.2.2, 192.168.x.y …)" >&2
    return 1
  fi
}

# ghalbol_dev_check_public_url <url> <what>: http://<loopback or RFC 1918 IPv4>:<allowed port>.
ghalbol_dev_check_public_url() {
  local url="$1" what="$2" host port
  if [[ ! "$url" =~ ^http://([0-9.]+):([0-9]+)/?$ ]]; then
    echo "refusing: $what='$url' must be http://<loopback or RFC 1918 IPv4>:<port> for a dev coord" >&2
    return 1
  fi
  host="${BASH_REMATCH[1]}" port="${BASH_REMATCH[2]}"
  ghalbol_dev_check_host "$host" || return 1
  ghalbol_dev_refuse_port "$port" "$what" || return 1
}

# RFC 1918 IPv4 addresses of the interface(s) carrying the default route — the Wi-Fi / LAN
# address phones use (docker / VM bridges are skipped). Reads the routing table; no traffic.
ghalbol_dev_lan_ipv4() {
  local dev addr
  command -v ip >/dev/null 2>&1 || return 0
  while read -r dev; do
    while read -r addr; do
      addr="${addr%%/*}"
      if ghalbol_dev_is_local_ipv4 "$addr" && [[ "$addr" != 127.* ]]; then
        printf '%s\n' "$addr"
      fi
    done < <(ip -4 -o addr show dev "$dev" scope global 2>/dev/null | awk '{print $4}')
  done < <(ip -4 route show default 2>/dev/null | awk '{for (i = 1; i < NF; i++) if ($i == "dev") print $(i + 1)}' | sort -u)
}
