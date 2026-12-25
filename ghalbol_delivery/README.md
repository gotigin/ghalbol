# ghalbol_delivery

Temporary encrypted message mailbox for Ghal Bol text delivery.

Design: [docs/GHALBOL_DELIVERY.md](../docs/GHALBOL_DELIVERY.md)

**Dev = local, release = production.** Development builds of the app use a local mailbox
started by `scripts/dev-servers.sh up` (`ws://127.0.0.1:18870`); release builds only
`wss://delivery.ghalbol.com:55003`.

## Home deploy (`delivery.ghalbol.com`)

See [deploy/DELIVERY_HOME.md](deploy/DELIVERY_HOME.md) and [deploy/README.md](deploy/README.md).

```bash
./ghalbol_delivery/deploy/install_delivery_home.sh        # home mailbox + reverse tunnel
./ghalbol_delivery/deploy/setup_delivery_front_gcp.sh     # GCP front: nginx :55003 + cert
./ghalbol_delivery/deploy/verify_delivery.sh
```

Production app URL: `GHALBOL_DELIVERY_URL=wss://delivery.ghalbol.com:55003`

## Run (local dev)

```bash
scripts/dev-servers.sh up       # builds, then delivery ws://127.0.0.1:18870 + coord :18865
scripts/dev-servers.sh down
```

The dev mailbox lives in `.dev/delivery/` (git-ignored), plain `ws://` (no TLS)
(`GHALBOL_DEV_LAN=1` listens on `0.0.0.0` for Wi-Fi phones). By hand:
`GHALBOL_DELIVERY_LISTEN=127.0.0.1:18870 GHALBOL_DELIVERY_DATA_DIR=.dev/delivery cargo run -p ghalbol_delivery`.

Never run the binary with its defaults on a production home server: it listens on
`0.0.0.0:8770` and opens (and migrates) `~/.local/share/com.ghalbol.delivery/ghalbol_delivery/`,
which there is the live mailbox.

## Operator CLI (migration)

```bash
ghalbol-delivery mailbox-stats
ghalbol-delivery export-mailbox --out mailbox-export.tar.zst
ghalbol-delivery import-mailbox --in mailbox-export.tar.zst --replace
```

## Env

| Variable | Default |
|----------|---------|
| `GHALBOL_DELIVERY_LISTEN` | `0.0.0.0:8770` (dev stack: `127.0.0.1:18870`) |
| `GHALBOL_DELIVERY_DATA_DIR` | `~/.local/share/com.ghalbol.delivery/ghalbol_delivery/` (dev stack: `.dev/delivery`) |
| `GHALBOL_DELIVERY_TLS_CERT` / `GHALBOL_DELIVERY_TLS_KEY` | unset — plain `ws://` (production: TLS in nginx on the GCP front) |
| `GHALBOL_DELIVERY_INSTANCE_ID` | hostname — exposed in `/health` for ops |
| `GHALBOL_DELIVERY_MAX_WS_MESSAGE_BYTES` | `12582912` (12 MiB) |
| `GHALBOL_DELIVERY_MAX_CONNECTIONS` | `4096` |
| `GHALBOL_DELIVERY_MAX_FRAMES_PER_SEC` | `200` |
| `GHALBOL_DELIVERY_AUTH_TIMEOUT_SECS` | `30` |
| `GHALBOL_DELIVERY_MAX_HELD_BYTES` | `134217728` (128 MiB) for messages on their way, all devices together |

SIGTERM and Ctrl-C stop new work, close mailbox sockets, stop the TTL sweeper, checkpoint SQLite, and then exit.

## Test

```bash
cargo test -p ghalbol_delivery
```
