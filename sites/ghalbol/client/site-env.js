// Which services this page uses (rule: sites/_shared/client/dev-mode.js). A page on this site's
// own production hosts below uses only production; any other host — this machine, the LAN,
// anything unexpected — is a local page and uses only this site's local stack, never production.
// A new production domain must be added to SITE.productionHosts. Ports must match sites/ghalbol/scripts/dev-stack.sh.
import { authEmulatorOrigin, isLocalPage } from "../../_shared/client/dev-mode.js";

export const SITE = { productionHosts: ["ghalbol.com", "www.ghalbol.com"], firebaseProject: "ghalbol" };
export const LOCAL_DEV = isLocalPage(SITE);
export const AUTH_EMULATOR = authEmulatorOrigin(SITE, 9180);
