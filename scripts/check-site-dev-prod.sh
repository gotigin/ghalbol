#!/usr/bin/env bash
# Owner rule (2026-12-10): dev = complete local, deploy = complete production. Static checks that
# ghalbol.com keeps the two apart — the same rules scripts/check-dev-prod-split.sh enforces for the
# Kumkaj sites. No network; nothing is started. deploy-firebase.sh runs it before every deploy.
#
#   scripts/check-site-dev-prod.sh
#
# 1. The shared rule (sites/_shared/client/dev-mode.js) passes its test.
# 2. client/site-env.js: SITE.productionHosts holds the host of the pages' canonical links;
#    SITE.firebaseProject is firebase-init's projectId and .firebaserc's project.
# 3. firebase-init.js uses the switch (Analytics only on production) and starts nothing but
#    Analytics: the site has no accounts; no other client file starts Firebase or names an endpoint.
# 4. static/js/*.js are exactly what client/ builds (previews serve them as they are).
# 5. No site script kills by name or port.
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
SITE="$ROOT/sites/ghalbol"
ENVF="$SITE/client/site-env.js"
INIT="$SITE/client/firebase-init.js"
fail=0
bad() { echo "FAIL $*"; fail=1; }

# 1.
node "$ROOT/sites/_shared/client/dev-mode.test.mjs" >/dev/null || bad "sites/_shared/client/dev-mode.test.mjs"

# 2.
host="$(sed -nE 's#.*rel="canonical" href="https://([^/"]+).*#\1#p' "$SITE/static/privacy/index.html" | head -1)"
project="$(sed -n 's/.*projectId: *"\([^"]*\)".*/\1/p' "$INIT" | head -1)"
[[ -n "$host" ]] && grep -qE "productionHosts: \[[^]]*\"${host//./\\.}\"" "$ENVF" \
  || bad "${host:-canonical host} is not in SITE.productionHosts ($ENVF)"
grep -q "firebaseProject: \"$project\"" "$ENVF" || bad "SITE.firebaseProject is not the projectId ${project:-?}"
grep -q "\"default\": \"$project\"" "$SITE/.firebaserc" || bad ".firebaserc's project is not the projectId ${project:-?}"

# 3.
grep -q 'from "./site-env.js"' "$INIT" || bad "firebase-init.js does not import ./site-env.js"
if grep -rqE 'firebase/(auth|firestore|database|functions|storage)' "$SITE/client/"; then
  bad "client/ uses a Firebase service other than Analytics"
fi
if grep -q 'getAnalytics(' "$INIT"; then
  grep -qE 'if \(!LOCAL_DEV( &&|\))' "$INIT" || bad "Analytics in firebase-init.js is not limited to production pages (!LOCAL_DEV)"
fi
for f in "$SITE/client/"*.js; do
  [[ "$f" == "$ENVF" ]] && continue
  if [[ "$f" != "$INIT" ]] && grep -qE 'initializeApp\(|getAnalytics\(|getAuth\(' "$f"; then
    bad "$(basename "$f") starts Firebase itself (only firebase-init.js may)"
  fi
  hits="$(grep -nE 'identitytoolkit|securetoken|:9099|(127\.0\.0\.1|localhost):[0-9]{4}' "$f" | grep -vE '^[0-9]+: *//' || true)"
  [[ -z "$hits" ]] || bad "endpoint outside site-env.js in $(basename "$f"): $hits"
done

# 4. Rebuild every esbuild bundle of package.json into a temp dir and compare byte for byte.
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT
n=0
while IFS=$'\t' read -r out cmd; do
  [[ -n "$out" ]] || continue
  n=$((n + 1))
  if ! (cd "$SITE" && PATH="$SITE/node_modules/.bin:$PATH" bash -c "${cmd//--outfile=static\/js\/$out/--outfile=$tmp/$out}") >/dev/null 2>&1; then
    bad "could not rebuild static/js/$out (run npm install in $SITE)"
    continue
  fi
  cmp -s "$tmp/$out" "$SITE/static/js/$out" \
    || bad "static/js/$out is not built from client/ — run npm run build in $SITE"
done < <(node -e '
  const s = require(process.argv[1]).scripts || {};
  for (const v of Object.values(s)) {
    const m = /\besbuild\b.*--outfile=static\/js\/([\w.-]+)/.exec(v);
    if (m) console.log(m[1] + "\t" + v);
  }' "$SITE/package.json")
(( n > 0 )) || bad "no esbuild bundle found in $SITE/package.json"

# 5.
hits="$(grep -nE '^[^#]*(pkill -f|killall|fuser -k)' "$SITE/scripts/"*.sh 2>/dev/null || true)"
[[ -z "$hits" ]] || bad "site scripts kill by name or port: $hits"

if [[ "$fail" -ne 0 ]]; then
  echo "check-site-dev-prod: FAILED"
  exit 1
fi
echo "check-site-dev-prod: ok (ghalbol.com: switch, bundles, scripts)"
