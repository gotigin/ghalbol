# ghalbol_coord

Production **Tier 1 coordination** server for Ghal Bol: signed peer registration, SQLite presence, endpoint lookup, and a co-located **WAN call byte bridge** (pairs two outbound WebSockets and forwards opaque ciphertext — see [docs/GHALBOL_CONNECT_V1.md](../docs/GHALBOL_CONNECT_V1.md)).

The bridge does **not** store message bodies or transcripts, and is **not** the Tier 2 peer blob relay or the Tier 3 paid backup relay (see [docs/PREMIUM_SERVICES.md](../docs/PREMIUM_SERVICES.md)).

**Dev = local, release = production.** Development builds of the app talk only to a local coord started by `scripts/dev-servers.sh up` (`http://127.0.0.1:18865`); release builds only to `https://*.ghalbol.com`.

## Deployments

| Host | Install | Notes |
|------|---------|-------|
| **GCP** `coord.ghalbol.com` | `./deploy/deploy_server.sh` | See [deploy/GCP.md](deploy/GCP.md) |
| **Local dev** | `scripts/dev-servers.sh up` (coord + delivery) or `./deploy/run_server.sh` (coord only) | `127.0.0.1:18865`, data under `.dev/` |

Full walkthrough: **[deploy/README.md](deploy/README.md)**. How the servers and DNS fit together: [docs/SERVERS_AND_DNS.md](../docs/SERVERS_AND_DNS.md).

## Run (local dev)

```bash
scripts/dev-servers.sh up       # builds, then coord 127.0.0.1:18865 + delivery 127.0.0.1:18870
scripts/dev-servers.sh status
scripts/dev-servers.sh down     # stops only what `up` started
```

The dev coord runs with `GHALBOL_COORD_PUBLIC_URL=http://${GHALBOL_DEV_HOST:-127.0.0.1}:18865`, `GHALBOL_COORD_DB=.dev/coord/coord.db`, no TLS (`GHALBOL_DEV_LAN=1` listens on `0.0.0.0` for Wi-Fi phones). The coord alone: copy `.env.development.example` to `.env.development` and run `./deploy/run_server.sh`; it refuses to start without `GHALBOL_COORD_PUBLIC_URL`, without an explicit `GHALBOL_COORD_DB` outside the production data roots, or on ports 8765 / 8770 / 8443 / 55003. By hand: `cargo run -p ghalbol_coord --bin ghalbol-coord` with those three variables set.

Binary defaults (what a bare run uses — **never on a production server**, where they are the live coord):

| Setting | Default |
|---------|---------|
| Listen (`GHALBOL_COORD_LISTEN`) | `0.0.0.0:8765` (home/GCP units: `127.0.0.1:8765` behind nginx) |
| SQLite (`GHALBOL_COORD_DB`) | `~/.local/share/com.ghalbol.coord/ghalbol_server/coord.db` |
| Bridge base (`GHALBOL_COORD_PUBLIC_URL`) | `https://coord.ghalbol.com` |

Same data root namespace as the coord server only (`com.ghalbol.coord` — not the Makepad app `com.ghalbol`).

## Server smoke (no Makepad)

```bash
./ghalbol_coord/deploy/smoke_coord.sh
COORD_URL=http://127.0.0.1:18865 ./ghalbol_coord/deploy/smoke_coord.sh      # local dev coord
```

Manual CLI: `cargo build -p ghalbol_coord --release` then `./target/release/coord-client http://127.0.0.1:18865 demo-two-peers` (registers two throwaway peers on that server). See [docs/COORDINATION_SERVER.md](../docs/COORDINATION_SERVER.md).

## Test

```bash
cargo test -p ghalbol_coord --test http_api
cargo test -p ghalbol_coord
```

## Presence model (WAN directory)

| Source | What may appear in SQLite | When removed |
|--------|---------------------------|--------------|
| Client `POST /v1/register` | **Public routable IPv4 TCP** (peer’s own inbound DM listen) and capabilities | Heartbeat TTL expiry |
| **Never** | LAN RFC1918, CGNAT-only endpoints posted as “public” | Rejected at `POST` or filtered at store |

CGNAT/mobile peers reach each other for **calls** via the WAN bridge (`/v1/bridge/*`). See [docs/TRANSPORT.md](../docs/TRANSPORT.md) § “Hybrid coord presence”.

## HTTP API (v1)

| Method | Path | Body |
|--------|------|------|
| GET | `/health` | — (`database: true` when SQLite answers; `bridge: true`) |
| POST | `/v1/register/challenge` | `{ "public_key_hex": "<identity wire>" }` |
| POST | `/v1/register` | `public_key_hex`, `nonce_hex`, `signature_hex`, `endpoints[]`, optional `ipv4` / `ipv6` / `transport_capabilities` |
| POST | `/v1/session/challenge` | `{ "identity_wire": "<identity wire>" }` |
| POST | `/v1/session` | `identity_wire`, `nonce_hex`, `signature_hex`; returns the `token` for the requests marked "session" |
| POST | `/v1/heartbeat` | `{ "public_key_hex": "<identity wire>" }`, session |
| GET | `/v1/peers/{[algo:]public_key_hex}` | Identity wire in path (URL-encode `:` as `%3A`), session |
| POST | `/v1/bridge/challenge` | Bridge auth challenge |
| POST | `/v1/bridge/request` | Request a call bridge to a peer |
| GET | `/v1/bridge/pending` | Pending bridge offers for the signed-in identity (session) |
| GET | `/v1/bridge/connect` | WebSocket upgrade — opaque byte pipe |

## Environment

See [docs/COORDINATION_SERVER.md](../docs/COORDINATION_SERVER.md) and `deploy/README.md` for `GHALBOL_COORD_*` / bridge limits.
