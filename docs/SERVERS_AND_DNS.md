# Servers and DNS — plain guide

Status as of 2026-12-27. Keep this file current when a server, port or DNS record changes.

## The two servers

| Server | What it does | Program |
|--------|--------------|---------|
| **coord** | Phone book and call switchboard: who is online, how to reach them, and a link-up for calls when two devices cannot connect directly. Stores no messages. | `ghalbol_coord` |
| **delivery** | Mailbox for text messages (end-to-end encrypted) until the other side collects them. | `ghalbol_delivery` |

## Where they run

Both run on one server at AWS in Mumbai, since 2026-12-27.

| Name the app uses | On the server | Program |
|-------------------|---------------|---------|
| `https://coord.ghalbol.com` | nginx :443 | coord, `127.0.0.1:8765` |
| UDP 3478 and 3479 on `coord.ghalbol.com` | no nginx | coord: address service, media of calls through the server |
| `wss://delivery.ghalbol.com:55003` | nginx :55003 | delivery, `127.0.0.1:8770` |

More call servers in other parts of the world are possible: [COORDINATION_SERVER.md § Several call servers](COORDINATION_SERVER.md#several-call-servers). There is always one mailbox.

These two names are baked into release builds (`apps/ghalbol/env/production.env`). Nothing else is.

## DNS (domain `ghalbol.com`, managed at GoDaddy)

All records are set by hand once. Nothing in the repo changes DNS.

| Record | Points to |
|--------|-----------|
| `coord` A and AAAA | the server |
| `delivery` A | the same server |
| `ghalbol.com`, `www` | Firebase Hosting (web site, see [WEB_SITE.md](WEB_SITE.md)) |

Certificates: Let's Encrypt on the server, checked over plain HTTP on port 80 (no DNS API). certbot renews them.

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
| look, change nothing | `GHALBOL_SERVER=<ssh name> scripts/deploy_servers.sh --check` |
| coord, delivery or both | `GHALBOL_SERVER=<ssh name> scripts/deploy_servers.sh coord delivery` |

First setup, nginx, and moving to another server: [ghalbol_coord/deploy/README.md](../ghalbol_coord/deploy/README.md).

## History

Until 2026-12-21 there was a second coord, `coord1.ghalbol.com`, on a home PC with automatic DNS. Until 2026-12-27 coord ran on a Google server and the mailbox on the home PC, reached through a tunnel. Both are gone. An old checkout may still hold DNS token files (`ghalbol_*/deploy/godaddy-ddns-*.credentials`), so git keeps ignoring them. An old home PC may still hold the mailbox of that time; do not start it again.
