# Servers and DNS — plain guide

Status as of 2026-12-21. Keep this file current when a server, port or DNS record changes.

## The two servers

| Server | What it does | Program |
|--------|--------------|---------|
| **coord** | Phone book and call switchboard: who is online, how to reach them, and a link-up for calls when two devices cannot connect directly. Stores no messages. | `ghalbol_coord` |
| **delivery** | Mailbox for text messages (end-to-end encrypted) until the other side collects them. | `ghalbol_delivery` |

## Where they run

| Name the app uses | Lands on | Then goes to |
|-------------------|----------|--------------|
| `https://coord.ghalbol.com` | GCP VM (`ghalbolcoord` project, `us-central1-a`), nginx :443 | coord on the VM, `127.0.0.1:8765` |
| `wss://delivery.ghalbol.com:55003` | the same GCP VM, nginx :55003 | VM `127.0.0.1:18770` → reverse SSH tunnel opened from the home PC → mailbox on the home PC, `127.0.0.1:8770` |

These two names are baked into release builds (`apps/ghalbol/env/production.env`). Nothing else is.

## DNS (domain `ghalbol.com`, managed at GoDaddy)

All records are set by hand once. Nothing in the repo changes DNS.

| Record | Points to |
|--------|-----------|
| `coord` A | GCP VM static IP |
| `delivery` A | GCP VM static IP (the same VM) |
| `ghalbol.com`, `www` | Firebase Hosting (web site, see [WEB_SITE.md](WEB_SITE.md)) |

Certificates: Let's Encrypt on the VM, checked over plain HTTP on port 80 (no DNS API).
Delivery: [`setup_delivery_front_gcp.sh`](../ghalbol_delivery/deploy/setup_delivery_front_gcp.sh).

## History: coord1 and GoDaddy automation (removed 2026-12-21)

There used to be a second coord, **coord1** (`coord1.ghalbol.com:8443`), on the home PC. Because a home internet address changes, a GoDaddy token kept its A record current (in-process "DDNS" plus a `godaddy-ddns.timer`), asked the router to open port 8443 (UPnP), and wrote `_acme-challenge` TXT records for certificates. No app build used coord1. All of it was removed so DNS stays fixed and no DNS token is needed. Leftovers on an old home install (not in git): `ghalbol-coord1` and `godaddy-ddns` user units, `~/bin/ghalbol-coord`, nginx `/etc/nginx/conf.d/ghalbol-coord1.conf`, the `coord1` A record, and the token files `ghalbol_*/deploy/godaddy-ddns-*.credentials` (still git-ignored).

## Running locally (development)

```bash
scripts/dev-servers.sh up      # coord http://127.0.0.1:18865, delivery ws://127.0.0.1:18870, data in .dev/
scripts/dev-servers.sh status
scripts/dev-servers.sh down
```

Development builds already point there (`apps/ghalbol/env/development.env`). For a phone on the same Wi-Fi:
`GHALBOL_DEV_LAN=1 GHALBOL_DEV_HOST=<PC Wi-Fi IP> scripts/dev-servers.sh up`, and build the app with the same `GHALBOL_DEV_HOST`. No DNS, no certificates, never touches production.

## Updating production

| What | Command |
|------|---------|
| coord on the VM | `./ghalbol_coord/deploy/deploy_server.sh` |
| home mailbox + tunnel | `./ghalbol_delivery/deploy/install_delivery_home.sh` |
| delivery front + cert on the VM | `CERTBOT_EMAIL=… ./ghalbol_delivery/deploy/setup_delivery_front_gcp.sh` |
| check delivery end to end | `./ghalbol_delivery/deploy/verify_delivery.sh` |
| check coord | `COORD_URL=https://coord.ghalbol.com ./ghalbol_coord/deploy/smoke_coord.sh` |
