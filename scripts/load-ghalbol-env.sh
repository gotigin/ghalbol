#!/usr/bin/env bash
set -euo pipefail
# Source from other scripts:  source "$ROOT/scripts/load-ghalbol-env.sh" development
# Exports keys from the Ghal Bol env file and sets GHALBOL_ENV.
#
# Product env files live with each app crate (apps/<app>/env/, not the
# workspace root) so every Ghal Bol product owns its own ids/labels.
# Which app: GHALBOL_ENV_DIR wins, else GHALBOL_APP_DIR, else apps/ghalbol.
load_ghalbol_env() {
  local name="${1:?usage: load_ghalbol_env development|production}"
  case "$name" in
    development|production) ;;
    *)
      echo "Invalid Ghal Bol env profile: $name (want development|production)" >&2
      return 1
      ;;
  esac
  local root="${GHALBOL_ROOT:-$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)}"
  local file="${GHALBOL_ENV_DIR:-${GHALBOL_APP_DIR:-$root/apps/ghalbol}/env}/${name}.env"
  if [[ ! -f "$file" ]]; then
    echo "Missing Ghal Bol env file: $file" >&2
    return 1
  fi
  # Do not inherit product ids from the caller shell — a stale export must not
  # satisfy required-key checks when the env file omits or misnames them. Endpoint
  # override knobs never come from the caller shell either (dev = local, release = production).
  unset GHALBOL_APP_ID GHALBOL_APP_LABEL GHALBOL_COORD_URLS GHALBOL_DELIVERY_URL \
    GHALBOL_VERBOSE_LOG GHALBOL_ENV \
    GHALBOL_DELIVERY_URL_LOCAL GHALBOL_COORD_URL GHALBOL_COORD_BASE GHALBOL_COORD_DIAL \
    GHALBOL_COORD_INSECURE_TLS
  local -A _ghalbol_env_from_file=()
  local file_ghalbol_env=""
  # Parse KEY=VALUE (don't `source` — unquoted spaces break bash, e.g. Ghal Bol Dev).
  while IFS= read -r line || [[ -n "$line" ]]; do
    line="${line#"${line%%[![:space:]]*}"}"
    [[ -z "$line" || "$line" == \#* ]] && continue
    [[ "$line" != *=* ]] && continue
    local key="${line%%=*}"
    local value="${line#*=}"
    key="${key%"${key##*[![:space:]]}"}"
    # Reject non-identifier keys so a malformed env line cannot `export` arbitrary shell.
    [[ "$key" =~ ^[A-Za-z_][A-Za-z0-9_]*$ ]] || continue
    value="${value#"${value%%[![:space:]]*}"}"
    value="${value%"${value##*[![:space:]]}"}"
    value="${value#\"}"
    value="${value%\"}"
    value="${value#\'}"
    value="${value%\'}"
    export "$key=$value"
    _ghalbol_env_from_file["$key"]=1
    if [[ "$key" == GHALBOL_ENV ]]; then
      file_ghalbol_env="$value"
    fi
  done <"$file"
  if [[ -n "$file_ghalbol_env" && "$file_ghalbol_env" != "$name" ]]; then
    echo "GHALBOL_ENV in $file is '$file_ghalbol_env' but load_ghalbol_env was called with '$name'" >&2
    return 1
  fi
  export GHALBOL_ENV="$name"
  for req in GHALBOL_APP_ID GHALBOL_APP_LABEL; do
    if [[ -z "${_ghalbol_env_from_file[$req]:-}" ]]; then
      echo "Missing ${req} in $file" >&2
      return 1
    fi
  done
  # GHALBOL_DEV_HOST (development only): the same 127.0.0.1 → dev host swap build.rs bakes,
  # so a `cargo run` from a script uses the URLs the binary was built with.
  local dev_host="${GHALBOL_DEV_HOST:-}"
  if [[ -n "$dev_host" ]]; then
    if [[ "$name" == production ]]; then
      echo "GHALBOL_DEV_HOST is set — it only applies to development builds; unset it for production" >&2
      return 1
    fi
    if ! ghalbol_env_is_dev_host "$dev_host"; then
      echo "GHALBOL_DEV_HOST='$dev_host' must be a loopback or RFC 1918 IPv4 address" >&2
      return 1
    fi
    local k
    for k in GHALBOL_COORD_URLS GHALBOL_DELIVERY_URL; do
      if [[ -n "${!k:-}" ]]; then
        export "$k=$(ghalbol_env_with_dev_host "${!k}" "$dev_host")"
      fi
    done
  fi
  echo "Ghal Bol env: $name (APP_ID=${GHALBOL_APP_ID} LABEL=${GHALBOL_APP_LABEL} COORD=${GHALBOL_COORD_URLS:-} DELIVERY=${GHALBOL_DELIVERY_URL:-})"
}

# Loopback or RFC 1918 IPv4 literal (mirrors ghalbol_core::endpoint_policy::check_dev_host).
ghalbol_env_is_dev_host() {
  local a b c d
  [[ "$1" =~ ^([0-9]{1,3})\.([0-9]{1,3})\.([0-9]{1,3})\.([0-9]{1,3})$ ]] || return 1
  a=$((10#${BASH_REMATCH[1]})) b=$((10#${BASH_REMATCH[2]}))
  c=$((10#${BASH_REMATCH[3]})) d=$((10#${BASH_REMATCH[4]}))
  (( a <= 255 && b <= 255 && c <= 255 && d <= 255 )) || return 1
  (( a == 127 || a == 10 || (a == 172 && b >= 16 && b <= 31) || (a == 192 && b == 168) ))
}

# Replace the 127.0.0.1 authority (followed by :port, /, a quote or the end) with the dev host
# (mirrors ghalbol_core::endpoint_policy::with_dev_host; 127.0.0.10 is left alone).
ghalbol_env_with_dev_host() {
  local value="$1" host="$2" out="" rest after
  rest="$value"
  while [[ "$rest" == *"://127.0.0.1"* ]]; do
    out+="${rest%%://127.0.0.1*}://"
    after="${rest#*://127.0.0.1}"
    case "${after:0:1}" in
      "" | ":" | "/" | '"' | "'" | "]" | "," | ";" | "?" | "#" | " " | $'\t') out+="$host" ;;
      *) out+="127.0.0.1" ;;
    esac
    rest="$after"
  done
  printf '%s' "$out$rest"
}
