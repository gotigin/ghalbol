// Dev = complete local, deploy = complete production (owner decision, 2026-12-10).
//
// One rule for every site page. Production is decided POSITIVELY: a page is a production page
// only when its host is one of the site's own production hosts — its domains (e.g. example.com,
// www.example.com) or its Firebase Hosting names (<project>.web.app, <project>.firebaseapp.com
// and preview channels <project>--<channel>.web.app). A production page uses only production.
// Every other host — localhost, 127/8, ::1, a LAN address, 0.0.0.0, <machine>.local, a Tailscale
// or IPv6 address, anything unexpected — is a local page: it uses only local services, the
// site's Firebase Auth Emulator and its product's local cloud API on the page's own host (a
// phone on the LAN reaches them through the dev machine's address), and no Analytics. A wrong
// guess therefore fails closed: it can break a local sign-in, never reach production. Never
// both. (A new production domain must be added to the site's client/site-env.js.)
//
// Overrides for isolated tests, set before the bundle runs (local pages only — a production page
// ignores them, so nothing set in a browser can send a production page to an emulator):
//   window.__SITE_AUTH_EMULATOR__ = "http://127.0.0.1:9199"   (emulator origin)
//   window.__SITE_API_BASE__      = "http://127.0.0.1:18999"  (cloud API origin)
// The older names __KUMKAJ_AUTH_EMULATOR__ / __KUMKAJ_CLOUD_API__ are still read.
//
// A site is described by { productionHosts: ["example.com", "www.example.com"],
// firebaseProject: "example-123" }. Plain module, no imports: bundled into each site's client
// scripts (esbuild) and tested by sites/_shared/client/dev-mode.test.mjs.

/** Host name as compared here: lower case, no IPv6 brackets, no trailing dot. */
export function normalizeHost(host) {
  return String(host || "").trim().toLowerCase().replace(/^\[|\]$/g, "").replace(/\.$/, "");
}

/** True only for this site's own production hosts. */
export function isProductionHost(host, site) {
  const h = normalizeHost(host);
  if (!h || !site) return false;
  const hosts = (site.productionHosts || []).map(normalizeHost);
  if (hosts.includes(h)) return true;
  const p = String(site.firebaseProject || "").toLowerCase();
  if (!p) return false;
  const esc = p.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
  return new RegExp(`^${esc}(--[a-z0-9-]+)?\\.(web\\.app|firebaseapp\\.com)$`).test(h);
}

function pageHost(loc) {
  if (loc) return String(loc.hostname || "");
  if (typeof location === "undefined") return "";
  return String(location.hostname || "");
}

/** Host part for a URL on the same machine as a local page ("" on a production page). */
export function localPageHost(site, loc) {
  const raw = pageHost(loc);
  if (isProductionHost(raw, site)) return "";
  const bare = normalizeHost(raw) || "127.0.0.1";
  return bare.includes(":") ? `[${bare}]` : bare;
}

/** True when this page must use the local stack only (any host that is not production). */
export function isLocalPage(site, loc) {
  return localPageHost(site, loc) !== "";
}

function override(names, win) {
  const w = win || (typeof window !== "undefined" ? window : undefined);
  if (!w) return null;
  for (const n of names) {
    if (typeof w[n] === "string" && w[n].trim()) return w[n].trim().replace(/\/+$/, "");
  }
  return null;
}

/** Auth Emulator origin for a local page, "" for a production page. */
export function authEmulatorOrigin(site, port, loc, win) {
  const host = localPageHost(site, loc);
  if (!host) return "";
  return override(["__SITE_AUTH_EMULATOR__", "__KUMKAJ_AUTH_EMULATOR__"], win) || `http://${host}:${port}`;
}

/** Cloud API origin: the product's local API on a local page, production otherwise. */
export function cloudApiBase(site, productionBase, localPort, loc, win) {
  const host = localPageHost(site, loc);
  if (!host) return String(productionBase).replace(/\/+$/, "");
  return override(["__SITE_API_BASE__", "__KUMKAJ_CLOUD_API__"], win) || `http://${host}:${localPort}`;
}
