# Deploy `ghalbol_coord`

| | **Production** (`coord.ghalbol.com`, GCP VM) | **Local dev** |
|---|----------------------------------|---------------|
| **Coord HTTP + bridge WSS** | nginx `:443` → `127.0.0.1:8765` | plain HTTP / WS on `127.0.0.1:18865` (never 8765) |
| **DNS** | fixed A record → the VM's static IP (set by hand) | none |
| **Install** | `deploy_server.sh` | `scripts/dev-servers.sh up` (or `run_server.sh`, coord only) |

There is one production coord. The old home copy (`coord1.ghalbol.com`) and its GoDaddy DNS updater were removed; see [docs/SERVERS_AND_DNS.md](../../docs/SERVERS_AND_DNS.md).

> **Redeploy with the apps.** Commit `2dd0f51` renamed `ghal_bol` → `ghalbol` in the register / bridge signing domains (`ghalbol:register:v1`, `ghalbol:bridge:request:v1`), env names (`GHALBOL_COORD_*`) and the data dir (`com.ghalbol.coord/ghalbol_server/`). A coord built before it rejects current clients, and current coord rejects older clients. Redeploy from the same commit as the apps; the old presence DB is not needed (rows expire anyway).

## Production GCP

```bash
./ghalbol_coord/deploy/deploy_server.sh
```

See [GCP.md](GCP.md). nginx: [`nginx-coord.conf`](nginx-coord.conf) (must forward WebSocket `Upgrade` / `Connection` for `/v1/bridge/connect`).

## Smoke

```bash
COORD_URL=https://coord.ghalbol.com ./ghalbol_coord/deploy/smoke_coord.sh
```
