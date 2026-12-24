// node sites/_shared/client/dev-mode.test.mjs — the dev/prod switch every site page uses.
import assert from "node:assert/strict";
import { isProductionHost, isLocalPage, localPageHost, authEmulatorOrigin, cloudApiBase } from "./dev-mode.js";

const SITE = { productionHosts: ["khaynjo.com", "www.khaynjo.com"], firebaseProject: "khaynjo-2b2a2" };
const at = (hostname) => ({ hostname });

// Production is decided positively: the site's own domains and Firebase Hosting names only.
for (const h of ["khaynjo.com", "www.khaynjo.com", "KHAYNJO.COM", "khaynjo.com.", "khaynjo-2b2a2.web.app",
  "khaynjo-2b2a2.firebaseapp.com", "khaynjo-2b2a2--preview-abc123.web.app"]) {
  assert.equal(isProductionHost(h, SITE), true, h);
  assert.equal(isLocalPage(SITE, at(h)), false, h);
}

// Everything else is local — including hosts the old rule sent to production (0.0.0.0, mDNS, CGNAT,
// link-local, IPv6 ULA/link-local, mapped loopback, a trailing-dot localhost) and look-alikes.
for (const h of ["localhost", "localhost.", "app.localhost", "127.0.0.1", "127.1.2.3", "::1", "[::1]", "10.0.0.5",
  "172.16.0.1", "172.31.255.1", "192.168.1.20", "0.0.0.0", "archbox.local", "100.101.102.103", "169.254.10.20",
  "[fd12:3456::1]", "[fe80::1]", "[::ffff:7f00:1]", "some.random.host", "evil-khaynjo.com", "khaynjo.com.evil.net",
  "api.khaynjo.com", "other-project.web.app", "khaynjo-2b2a2.web.app.evil.net", ""]) {
  assert.equal(isProductionHost(h, SITE), false, h);
  assert.equal(isLocalPage(SITE, at(h)), true, h);
}

// Production page: production only, overrides ignored.
const evil = { __SITE_AUTH_EMULATOR__: "http://127.0.0.1:1", __SITE_API_BASE__: "http://127.0.0.1:2", __KUMKAJ_CLOUD_API__: "http://x" };
for (const h of ["khaynjo.com", "www.khaynjo.com", "khaynjo-2b2a2.web.app"]) {
  assert.equal(authEmulatorOrigin(SITE, 9112, at(h), evil), "", h);
  assert.equal(cloudApiBase(SITE, "https://api.khaynjo.com/", 18080, at(h), evil), "https://api.khaynjo.com", h);
}

// Local page: local only, on the page's own host (phones on the LAN use the dev machine's address).
assert.equal(authEmulatorOrigin(SITE, 9112, at("127.0.0.1"), {}), "http://127.0.0.1:9112");
assert.equal(authEmulatorOrigin(SITE, 9112, at("192.168.1.20"), {}), "http://192.168.1.20:9112");
assert.equal(authEmulatorOrigin(SITE, 9112, at("::1"), {}), "http://[::1]:9112");
assert.equal(authEmulatorOrigin(SITE, 9112, at("[fd12:3456::1]"), {}), "http://[fd12:3456::1]:9112");
assert.equal(authEmulatorOrigin(SITE, 9112, at("archbox.local"), {}), "http://archbox.local:9112");
assert.equal(authEmulatorOrigin(SITE, 9112, at("localhost."), {}), "http://localhost:9112");
assert.equal(cloudApiBase(SITE, "https://api.khaynjo.com", 18080, at("192.168.1.20"), {}), "http://192.168.1.20:18080");
assert.equal(cloudApiBase(SITE, "https://api.khaynjo.com", 18080, at("0.0.0.0"), {}), "http://0.0.0.0:18080");
assert.equal(localPageHost(SITE, at("[::1]")), "[::1]");

// Test overrides apply to local pages only; the old names still work.
assert.equal(authEmulatorOrigin(SITE, 9112, at("127.0.0.1"), { __SITE_AUTH_EMULATOR__: "http://127.0.0.1:9199/" }), "http://127.0.0.1:9199");
assert.equal(authEmulatorOrigin(SITE, 9112, at("127.0.0.1"), { __KUMKAJ_AUTH_EMULATOR__: "http://127.0.0.1:9099" }), "http://127.0.0.1:9099");
assert.equal(cloudApiBase(SITE, "https://api.x", 18080, at("127.0.0.1"), { __KUMKAJ_CLOUD_API__: "http://127.0.0.1:19000" }), "http://127.0.0.1:19000");
// An empty override does not switch a local page to production.
assert.equal(authEmulatorOrigin(SITE, 9112, at("127.0.0.1"), { __SITE_AUTH_EMULATOR__: "" }), "http://127.0.0.1:9112");

// A site without a description is never production (fails closed).
assert.equal(isProductionHost("khaynjo.com", undefined), false);

console.log("dev-mode.test.mjs: ok");
