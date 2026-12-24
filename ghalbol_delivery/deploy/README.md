# Ghal Bol delivery — deploy

| Piece | Where | Install |
|-------|-------|---------|
| Mailbox (`ghalbol-delivery`, loopback **8770**) | home PC | `install_delivery_home.sh` |
| Reverse tunnel (`ghalbol-delivery-tunnel`, home 8770 → VM 127.0.0.1:18770) | home PC | `install_delivery_home.sh` |
| Public front `delivery.ghalbol.com:55003` (nginx TLS + Let's Encrypt) | GCP coord VM | `setup_delivery_front_gcp.sh` |

DNS is a fixed A record `delivery.ghalbol.com` → the GCP VM. No DNS automation, no router port. See [docs/SERVERS_AND_DNS.md](../../docs/SERVERS_AND_DNS.md).

> **Redeploy with the apps.** Commit `2dd0f51` renamed `ghal_bol` → `ghalbol` in the session / upload signing domains, the envelope `ghalbol.share` value, env names (`GHALBOL_DELIVERY_*`) and the data dir (`com.ghalbol.delivery/ghalbol_delivery/`). Old and new servers and clients do not interoperate. Re-run the install scripts from the same commit as the apps. Mail still pending in the old mailbox was sealed in the old format and cannot be opened by current apps, so starting with an empty mailbox loses nothing usable.

```bash
./ghalbol_delivery/deploy/install_delivery_home.sh
CERTBOT_EMAIL=you@example.com ./ghalbol_delivery/deploy/setup_delivery_front_gcp.sh
./ghalbol_delivery/deploy/verify_delivery.sh
```

Full steps: **[DELIVERY_HOME.md](DELIVERY_HOME.md)**. Production app URL: `GHALBOL_DELIVERY_URL=wss://delivery.ghalbol.com:55003`
