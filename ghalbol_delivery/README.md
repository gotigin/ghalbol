# ghalbol_delivery

Temporary encrypted message mailbox for GhalBol text delivery.

Design: [docs/GHALBOL_DELIVERY.md](../docs/GHALBOL_DELIVERY.md)

**Dev = local, release = production.** Development builds of the app use a local mailbox
started by `scripts/dev-servers.sh up` (`ws://127.0.0.1:18870`); release builds only
`wss://delivery.ghalbol.com:55003`.

## Production (`delivery.ghalbol.com`)

Same server as coord: [ghalbol_coord/deploy/README.md](../ghalbol_coord/deploy/README.md).

```bash
GHALBOL_SERVER=<ssh name> scripts/deploy_servers.sh delivery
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

Never run the binary with its defaults on the production server: it listens on
`0.0.0.0:8770` and opens (and migrates) `~/.local/share/com.ghalbol.delivery/ghalbol_delivery/`,
not the folder of the live mailbox.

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
| `GHALBOL_DELIVERY_TLS_CERT` / `GHALBOL_DELIVERY_TLS_KEY` | unset — plain `ws://` (production: TLS in nginx) |
| `GHALBOL_DELIVERY_INSTANCE_ID` | hostname — exposed in `/health` for ops |
| `GHALBOL_DELIVERY_MAX_WS_MESSAGE_BYTES` | `12582912` (12 MiB) |
| `GHALBOL_DELIVERY_MAX_CONNECTIONS` | `4096` |
| `GHALBOL_DELIVERY_MAX_FRAMES_PER_SEC` | `200` |
| `GHALBOL_DELIVERY_AUTH_TIMEOUT_SECS` | `30` |
| `GHALBOL_DELIVERY_MAX_HELD_BYTES` | `134217728` (128 MiB) for messages on their way, all devices together |
| `GHALBOL_DELIVERY_WAKE_URL` | unset: no wake-up signals for paused phones. Production: `https://fcm.googleapis.com/fcm/send/` ([docs](../docs/GHALBOL_DELIVERY.md#waking-a-paused-phone)). The server then makes `wake.key` in its data folder and needs to reach that address |
| `GHALBOL_DELIVERY_APPLE_KEY_FILE`, `_APPLE_KEY_ID`, `_APPLE_TEAM` | unset: no wake-up signals for iPhones ([docs](../docs/IPHONE_PLAN.md#the-wake-up-through-apple)) |

SIGTERM and Ctrl-C stop new work, close mailbox sockets, stop the TTL sweeper, checkpoint SQLite, and then exit.

## Test

```bash
cargo test -p ghalbol_delivery
```
