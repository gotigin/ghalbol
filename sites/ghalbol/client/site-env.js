// Whether this page may use Analytics (rule: sites/_shared/client/dev-mode.js). Only a page on
// this site's own production hosts below does; any other host — this machine, the LAN, anything
// unexpected — is a local page and contacts no Firebase service.
// A new production domain must be added to SITE.productionHosts.
import { isLocalPage } from "../../_shared/client/dev-mode.js";

export const SITE = { productionHosts: ["ghalbol.com", "www.ghalbol.com"], firebaseProject: "ghalbol" };
export const LOCAL_DEV = isLocalPage(SITE);
