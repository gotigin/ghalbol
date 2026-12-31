#!/usr/bin/env bash
# Sets up everything at Apple that GhalBol's releases need, for iPhone and Mac: names of the app,
# certificates, store profiles. Then puts what the release run needs into the GitHub environment
# "apple-release", which only version tags can use. The owner runs it on their own computer, once a
# year (docs/APPLE_STEPS.md). It can be started again at any time and goes on where it stopped.
#
#   scripts/apple/setup.sh <admin key AuthKey_….p8> <issuer id> <key for GitHub AuthKey_….p8>
#   scripts/apple/setup.sh --try <admin key> <issuer id>      only asks Apple whether the key works
#
# The admin key stays on this computer. The keys and certificates that it makes stay in
# ~/.config/ghalbol-apple (GHALBOL_APPLE_DIR); keep a copy of that folder where the other keys are.
# Nothing secret is printed. Needs openssl, curl, jq, and gh with access to the repository.
set -euo pipefail
umask 077
TRY=""
[[ "${1:-}" == --try ]] && { TRY=1; shift; }
KEY="${1:?the admin key: AuthKey_….p8}"
ISSUER="${2:?the issuer id, above the list of keys at Apple}"
CI_KEY="${3:-}"
APP=com.ghalbol
REPO=gotigin/ghalbol
API="${GHALBOL_APPLE_API:-https://api.appstoreconnect.apple.com}"
DIR="${GHALBOL_APPLE_DIR:-$HOME/.config/ghalbol-apple}"

stop() { echo "$*" >&2; exit 1; }
for tool in openssl curl jq; do command -v $tool >/dev/null || stop "$tool is missing"; done
# Apple puts the id of a key into the name of its file.
key_id() {
  local name
  name="$(basename "$1" .p8)"
  [[ -f "$1" && "$name" =~ ^AuthKey_[A-Z0-9]+$ ]] || stop "\"$1\" is not a file AuthKey_….p8 as Apple names it"
  echo "${name#AuthKey_}"
}
KEY_ID="$(key_id "$KEY")"
if [[ -z "$TRY" ]]; then
  [[ -n "$CI_KEY" ]] || stop "the key for GitHub is missing: a second one with the role App Manager"
  CI_KEY_ID="$(key_id "$CI_KEY")"
  [[ "$CI_KEY_ID" != "$KEY_ID" ]] || stop "GitHub must not get the admin key: make a second one with the role App Manager"
  command -v gh >/dev/null || stop "gh is missing"
fi
mkdir -p "$DIR"
WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT

url64() { base64 -w0 | tr '+/' '-_' | tr -d '='; }
# A pass for Apple's API, good for ten minutes. openssl writes the signature as two numbers of
# varying length, Apple wants 32 bytes for each.
pass() {
  local now head body part
  now="$(date +%s)"
  head="$(jq -nc --arg k "$KEY_ID" '{alg: "ES256", kid: $k, typ: "JWT"}' | url64)"
  body="$(jq -nc --arg i "$ISSUER" --argjson n "$now" '{iss: $i, iat: $n, exp: ($n + 600), aud: "appstoreconnect-v1"}' | url64)"
  part="$(printf '%s' "$head.$body" | openssl dgst -sha256 -sign "$KEY" | openssl asn1parse -inform DER |
    sed -n 's/.*INTEGER *:\([0-9A-F]*\)$/\1/p' | while read -r n; do printf '%64s' "$n" | tr ' ' 0; done |
    basenc --base16 -d | url64)"
  printf '%s.%s.%s' "$head" "$body" "$part"
}
# ask <GET|POST|DELETE> <path> [body]: the answer, or Apple's own words when it says no
ask() {
  local code
  printf 'header = "Authorization: Bearer %s"\n' "$(pass)" >"$WORK/pass"
  code="$(curl -sS -g -K "$WORK/pass" -X "$1" -H 'Content-Type: application/json' ${3:+--data "$3"} \
    -o "$WORK/answer" -w '%{http_code}' "$API$2")" || stop "no connection to Apple"
  if [[ "$code" != 2* ]]; then
    echo "Apple refuses \"$1 ${2%%\?*}\" ($code):" >&2
    jq -r '.errors[]? | "  " + .title + ": " + .detail' "$WORK/answer" >&2 || true
    exit 1
  fi
  cat "$WORK/answer"
}
say() { echo "✓ $*"; }

found="$(ask GET "/v1/bundleIds?filter[identifier]=$APP&limit=200")"
say "the key works"
[[ -z "$TRY" ]] || exit 0

# ---- The name of the app and what it may do ----
bundle="$(jq -r --arg a "$APP" '[.data[] | select(.attributes.identifier == $a)][0] // empty' <<<"$found")"
if [[ -z "$bundle" ]]; then
  bundle="$(ask POST /v1/bundleIds "$(jq -nc --arg a "$APP" \
    '{data: {type: "bundleIds", attributes: {identifier: $a, name: "GhalBol", platform: "UNIVERSAL"}}}')" | jq .data)"
fi
BUNDLE="$(jq -r .id <<<"$bundle")"
TEAM="$(jq -r .attributes.seedId <<<"$bundle")"
say "$APP belongs to the team $TEAM"
able="$(ask GET "/v1/bundleIds/$BUNDLE/bundleIdCapabilities" | jq -r '.data[].attributes.capabilityType')"
# Signals from Apple's push service, and (for later) links of ghalbol.com that open the app.
for one in PUSH_NOTIFICATIONS ASSOCIATED_DOMAINS; do
  grep -qx "$one" <<<"$able" || ask POST /v1/bundleIdCapabilities "$(jq -nc --arg c "$one" --arg b "$BUNDLE" \
    '{data: {type: "bundleIdCapabilities", attributes: {capabilityType: $c, settings: []},
      relationships: {bundleId: {data: {type: "bundleIds", id: $b}}}}}')" >/dev/null
  say "may use $one"
done

# ---- Certificates ----
# request <name>: a key of our own, and the request for a certificate for it
request() {
  [[ -s "$DIR/$1.key" ]] || openssl genrsa -out "$DIR/$1.key" 2048 2>/dev/null
  openssl req -new -key "$DIR/$1.key" -subj "/CN=GhalBol $1/O=Gotigin/C=IN" -out "$DIR/$1.csr" 2>/dev/null
}
# good_for_long <file.cer>: still valid in 30 days
good_for_long() { [[ -s "$1" ]] && openssl x509 -inform DER -in "$1" -noout -checkend 2592000 >/dev/null 2>&1; }
# certificate <name> <Apple's word for the kind>
certificate() {
  local made
  if ! good_for_long "$DIR/$1.cer"; then
    request "$1"
    made="$(ask POST /v1/certificates "$(jq -nc --arg t "$2" --rawfile c "$DIR/$1.csr" \
      '{data: {type: "certificates", attributes: {certificateType: $t, csrContent: $c}}}')")"
    jq -r .data.id <<<"$made" >"$DIR/$1.id"
    jq -r .data.attributes.certificateContent <<<"$made" | base64 -d >"$DIR/$1.cer"
  fi
  say "certificate \"$1\", valid until $(openssl x509 -inform DER -in "$DIR/$1.cer" -noout -enddate | cut -d= -f2)"
}
certificate distribution DISTRIBUTION
certificate mac-installer MAC_INSTALLER_DISTRIBUTION

# ---- Profiles for the store ----
# profile <file> <name> <kind>: made anew each time, so that it fits the certificate and the rights
profile() {
  local old
  old="$(ask GET "/v1/profiles?filter[name]=$(jq -rn --arg n "$2" '$n | @uri')&limit=200" |
    jq -r --arg n "$2" '.data[] | select(.attributes.name == $n) | .id')"
  for one in $old; do ask DELETE "/v1/profiles/$one" >/dev/null; done
  ask POST /v1/profiles "$(jq -nc --arg n "$2" --arg t "$3" --arg b "$BUNDLE" --arg c "$(cat "$DIR/distribution.id")" \
    '{data: {type: "profiles", attributes: {name: $n, profileType: $t}, relationships: {
      bundleId: {data: {type: "bundleIds", id: $b}}, certificates: {data: [{type: "certificates", id: $c}]}}}}')" |
    jq -r .data.attributes.profileContent | base64 -d >"$DIR/$1"
  say "profile \"$2\""
}
profile ios.mobileprovision "GhalBol iPhone store" IOS_APP_STORE
profile mac.provisionprofile "GhalBol Mac store" MAC_APP_STORE

# ---- Developer ID, for the Mac's .dmg: Apple gives it only on its page, and only to the Account Holder ----
if ! good_for_long "$DIR/developer-id.cer"; then
  request developer-id
  for file in "${XDG_DOWNLOAD_DIR:-$HOME/Downloads}"/developerID_application*.cer; do
    [[ -s "$file" ]] || continue
    # Only the one that belongs to our key.
    if [[ "$(openssl x509 -inform DER -in "$file" -noout -pubkey)" == "$(openssl rsa -in "$DIR/developer-id.key" -pubout 2>/dev/null)" ]]; then
      cp "$file" "$DIR/developer-id.cer"
    fi
  done
fi
DEVELOPER_ID=""
if good_for_long "$DIR/developer-id.cer"; then
  DEVELOPER_ID=1
  say "certificate \"developer-id\", valid until $(openssl x509 -inform DER -in "$DIR/developer-id.cer" -noout -enddate | cut -d= -f2)"
fi

# ---- GitHub ----
[[ -s "$DIR/p12-password" ]] || openssl rand -hex 24 >"$DIR/p12-password"
# p12 <name>: key and certificate in one file. In the old way of writing it, which a Mac's keychain reads.
p12() {
  openssl x509 -inform DER -in "$DIR/$1.cer" -out "$WORK/$1.pem"
  openssl pkcs12 -export -legacy -inkey "$DIR/$1.key" -in "$WORK/$1.pem" -name "$1" \
    -passout "file:$DIR/p12-password" | base64 -w0
}
gh api -X PUT "repos/$REPO/environments/apple-release" --input - >/dev/null <<'BODY'
{"deployment_branch_policy": {"protected_branches": false, "custom_branch_policies": true}}
BODY
policies="repos/$REPO/environments/apple-release/deployment-branch-policies"
gh api "$policies" --jq '.branch_policies[].name' | grep -qxF 'v*' ||
  gh api -X POST "$policies" -f name='v*' -f type=tag >/dev/null
secret() { gh secret set "$1" --repo "$REPO" --env apple-release >/dev/null; }
printf '%s' "$(<"$CI_KEY")" | secret APPLE_API_KEY
printf '%s' "$CI_KEY_ID" | secret APPLE_API_KEY_ID
printf '%s' "$ISSUER" | secret APPLE_API_ISSUER
printf '%s' "$(<"$DIR/p12-password")" | secret APPLE_P12_PASSWORD
p12 distribution | secret APPLE_DISTRIBUTION_P12
p12 mac-installer | secret APPLE_MAC_INSTALLER_P12
base64 -w0 "$DIR/ios.mobileprovision" | secret APPLE_IOS_PROFILE
base64 -w0 "$DIR/mac.provisionprofile" | secret APPLE_MAC_PROFILE
[[ -z "$DEVELOPER_ID" ]] || p12 developer-id | secret APPLE_DEVELOPER_ID_P12
say "GitHub has what a release needs, for version tags only"

if [[ -z "$DEVELOPER_ID" ]]; then
  cat <<TEXT

One thing is left, for the Mac's download from ghalbol.com. Apple gives this certificate only on its page:
  1. Open https://developer.apple.com/account/resources/certificates/add
  2. Choose "Developer ID Application" and Continue. If it asks for a kind, take "G2 Sub-CA"
  3. Choose this file: $DIR/developer-id.csr
  4. Continue, then Download, and leave the file in your Downloads folder
  5. Start this command once more
TEXT
fi
