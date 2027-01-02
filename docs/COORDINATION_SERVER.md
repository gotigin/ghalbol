# Coordination server (`ghalbol_coord`)

Signed peer **presence**, **endpoint lookup**, and a co-located **WAN call byte bridge**. No message bodies, transcripts, or DM mailboxes.

| Server | Role | Product path |
|------|------|----------------|
| **coord** | Who is online, dialable public TCP (when any), pair outbound WSS for calls | This doc |
| **delivery** | Mailbox for encrypted messages until they are delivered | [GHALBOL_DELIVERY.md](GHALBOL_DELIVERY.md) |

The Makepad app (`ghalbol_app`) calls **`ghalbol_core::host`** in-process. After unlock, **`host::start_network`** starts native connect (calls) and delivery (text); **`coord_runtime`** talks to coord over HTTPS. **Text** always uses the delivery server when configured; **voice/video calls** use native connect (LAN or coord bridge). See [DESIGN.md](DESIGN.md), [AGENTS.md](../AGENTS.md), and [TRANSPORT.md](TRANSPORT.md).

**Blocked domains:** keep this coord role; make it **reachable** (direct first, then without the name, then through Tor inside the app) rather than inventing a different discovery product — [REACHABILITY_PLAN.md](REACHABILITY_PLAN.md).

```text
                    ┌─────────────────────────────────────┐
                    │ ghalbol_coord (SQLite + in-memory) │
                    │  POST session / register / heartbeat│
                    │  GET  /v1/peers/{identity}          │
                    │  WSS  /v1/bridge/connect (calls)    │
                    └──────────────▲──────────────────────┘
           register / lookup      │        bridge request + WSS
                                  │
              ┌───────────────────┴───────────────────┐
              │ ghalbol_core (coord_runtime,       │
              │ connect bridge_ws, p2p_runtime)     │
              └───────────────────▲─────────────────┘
                                  │ host::
              ┌───────────────────┴───────────────────┐
              │ ghalbol_app (Makepad 2)                │
              └─────────────────────────────────────────┘
```

---

## Client configuration

Set coord base URLs in `apps/ghalbol/env/development.env` / `production.env` (baked into the app — see [env/README.md](../env/README.md)). **Dev = local, release = production:**

```bash
# development.env — the local dev stack (scripts/dev-servers.sh up)
GHALBOL_COORD_URLS=["http://127.0.0.1:18865"]
# production.env — only https on *.ghalbol.com
GHALBOL_COORD_URLS=["https://coord.ghalbol.com"]
```

JSON array or comma-separated list; no hardcoded URLs in the app binary. `apps/ghalbol/build.rs` refuses to bake anything else (production: `https://*.ghalbol.com` only and no `GHALBOL_COORD_DIAL` / `GHALBOL_DELIVERY_URL_LOCAL` / `GHALBOL_COORD_INSECURE_TLS` / `GHALBOL_COORD_URL` / `GHALBOL_COORD_BASE`; development: plain `http://` on loopback / RFC 1918 addresses only). At run time core applies the same rule (`ghalbol_core/src/endpoint_policy.rs`, `endpoint_guard.rs`) with the profile the app was compiled with: a release build ignores process-env / `env/.env.production` URL overrides, the override knobs above and stored coord settings that break the rule; a development build never uses a production URL. A bridge `connect_url` whose host is not the coord host it came from is refused. `GHALBOL_COORD_INSECURE_TLS=1` (development only) still exists for a local HTTPS coord with a self-signed cert.

**Which address:** where DNS gives IPv6 and IPv4, the app tries IPv6 first and IPv4 a quarter of a second later, uses the one that answers first, and keeps to it for a minute (`coord_dial::server_addrs`, for coord, bridge and mailbox server). Some networks hand out IPv6 addresses but carry nothing over them; waiting for that on each request made a call take 20 seconds to ring.

**Multi-server policy:** register and heartbeat on **every** URL in the list. **Lookup** (`GET /v1/peers/…`) tries servers **in order** and stops on the first success for that dial attempt; after a disconnect, repeat from the first server.

Broader connectivity rules: [TRANSPORT.md](TRANSPORT.md) § Connectivity lifecycle.

### Register and heartbeat (`coord_runtime.rs`)

**Goal:** stay present on coord with a **correct** row — steady, not spam. **The app no longer publishes its address** (see [TRANSPORT.md](TRANSPORT.md#who-may-see-this-devices-address)), so it has no endpoints and skips registration; rows come from older apps, and the table below applies only when there are endpoints. **`coord_registered`** in logs means a recent successful register or heartbeat on at least one configured server.

| Trigger | Action |
|---------|--------|
| Publishable **public TCP** endpoint set **changed** | Full `POST /v1/register` on **all** coord URLs (`schedule_register_presence_force`) |
| Last register **failed** or never succeeded | Retry register (min gap **2 s**) |
| **Network handover** (endpoints invalidated) | Re-register when a new publishable set is known |
| **Presence stale** — no successful heartbeat in **~70 s** (`PRESENCE_STALE_MS`; server TTL **90 s**) | Force re-register |
| **`host::start_network`** | Register when listen endpoints are known; do not trust a prior process |
| Endpoints **unchanged** and recently registered | **Throttle** full register (min gap **10 s** when registered); **`POST /v1/heartbeat` every 25 s** |

Implementation: `should_throttle_register`, `spawn_register_presence_inner`, `coord_register_tick` in `ghalbol_core/src/coord_runtime.rs`.

**CGNAT / mobile-only peers** often have **no** public routable IPv4 to post. They still place **WAN calls** via `POST /v1/bridge/*` + WSS; **text** uses delivery only.

---

## Presence model

| Source | Stored in SQLite | Removed |
|--------|------------------|---------|
| Client `POST /v1/register` | **Public routable IPv4** `tcp`/`quic` endpoints (peer inbound DM listen), capabilities, optional `ipv4`/`ipv6` hints | Heartbeat TTL expiry (~90 s without heartbeat) |
| **Rejected at POST** | RFC1918 LAN, loopback, CGNAT-only hosts posted as “public”, empty endpoint list | — |

Server validation mirrors the client: `tcp` and `quic` require a globally routable IPv4 host ([`routes.rs`](../ghalbol_coord/src/routes.rs) `validate_endpoints`). Stored rows are filtered again in [`presence.rs`](../ghalbol_coord/src/presence.rs).

**Heartbeat does not resurrect an expired row.** `POST /v1/heartbeat` updates `last_heartbeat_unix_ms` only while that row is still inside the TTL and still has a dialable endpoint. After expiry the response is **404**; the client signs `POST /v1/register` again. A slower in-flight register cannot move the stored heartbeat backwards (`MAX` of the stored stamp and the writer’s stamp). Purge deletes rows whose heartbeat is **strictly older** than the cutoff. Heartbeats are limited to 8 per 20 seconds per identity (**429**).

---

## WAN call bridge

Opaque byte pipe: coord pairs two **outbound** WebSocket connections; peers run the same Noise XX + mux as LAN inside the tunnel. Full pairing flow, Noise roles, and limits: [GHALBOL_CONNECT_V1.md](GHALBOL_CONNECT_V1.md) § WAN call bridge.

Summary:

1. Caller: `POST /v1/bridge/challenge` → `POST /v1/bridge/request` (signed).
2. Callee learns the offer via delivery push and/or `GET /v1/bridge/pending` (signed in; only its own offers).
3. Both dial `GET /v1/bridge/connect?bridge_id=…&token=…` (WebSocket upgrade).
4. Coord forwards binary frames until hangup, idle timeout, session max, or byte cap.

Bridge **`connect_url`** in JSON responses uses `GHALBOL_COORD_PUBLIC_URL` / `GHALBOL_COORD_BASE_URL` on the server (must match what clients use for HTTPS/WSS).

### Bridged media over UDP

The bridge is one ordered TCP stream, so one lost packet holds up everything behind it. The two sides
of a paired bridge may therefore also send UDP packets to the first port of the
[address service](#address-service-udp), and coord passes each one on to the other side unchanged
([`relay.rs`](../ghalbol_coord/src/relay.rs), client
[`call_relay.rs`](../ghalbol_core/src/call_relay.rs)). `relay_udp_port` in the bridge answers says
that a server does this; apps and servers without it stay on the TCP bridge.

- **Who:** only the two holders of a bridge's tokens, while the bridge is paired. A request carries an
  id made from the token, a rising number, a cookie and an HMAC with the token. The first answer
  brings the cookie for the sender's address and port; only a request that covers it takes the
  place. Forged source addresses, recorded requests and strangers get nowhere.
- **What the server sees:** the same as on the bridge. The apps run QUIC through it, with the
  certificates pinned in the signed call signal. Packets and addresses are not logged. The two ids
  differ, so they do not show who talks to whom.
- **Limits:** at most one packet out for one in; answers (49 bytes) are shorter than requests (64).
  700 KB/s per direction and 12.5 MB/s for all calls. Above 7.5 MB/s new bridges get no place here and
  keep their media on TCP. Every join number counts once. `GHALBOL_BRIDGE_MAX_BYTES` counts both ways of
  the bridge together. A peer's packet that looks like one of the server's own answers is dropped.
- UDP on port 3478 is easier to recognise as a call than the bridge on 443. Where it is blocked,
  media stays on the bridge.
- The server must answer from the address that was asked, so give it one address per IP version.

A slow receiver makes the bridge wait and the sender notice; the bridge closes only when nothing is
taken for 20 seconds.

### Several call servers

One coord knows who is online and who calls whom. Other servers can carry bridges for it, so that
two people far from coord need not send their call there and back
([`relays.rs`](../ghalbol_coord/src/relays.rs), app side
[`call_servers.rs`](../ghalbol_core/src/call_servers.rs)). Such a server is the same program with
`GHALBOL_COORD_RELAY_OF` set: it answers only `/health`, `/v1/bridge/connect` and UDP, and knows no
identities.

- **Choice:** each app measures the round trip to each server with the question of the
  [address service](#address-service-udp). Every bridge begins on coord. An app that finds
  `"others": true` in the answer connects with `near=<server>~<milliseconds>,…`, but only when the
  other person may see its address ([`address_privacy.rs`](../ghalbol_core/src/address_privacy.rs)),
  because the picked server tells roughly where someone is. It then waits for a text message:
  `"here"`, or `{"there": {…}}` with the ticket for another server. Coord sends it when both are
  there. It names another server only if both have said `near` and that one saves at least 20 ms for
  both together. Coord keeps none of these numbers. Older apps never say `near`, and stay.
- **Tickets:** the bridge id carries the kind and a time limit, and each side's token is an HMAC over
  it with the secret that the servers share. Another server takes nobody without one, and each
  ticket opens one bridge.
- **Reports:** every 15 seconds, and when a bridge starts or ends, the other server tells coord which
  bridges it carries. They count for the limit per identity. A server that is silent for 40 seconds
  gets no calls.
- **When it fails:** the app gives another server 5 seconds to connect and 8 until the peer is there.
  Then it asks for a new bridge and connects without `near`, and leaves out a server that it could not
  reach for 6 hours or until the network changes. A running call that lost its connection also
  goes without `near`.
- **Names:** production apps accept only `https://relay-<letters or digits>.ghalbol.com` besides coord's
  own host, and only from coord's answer ([`endpoint_guard.rs`](../ghalbol_core/src/endpoint_guard.rs)).

### Monthly traffic limit

A cloud provider does not stop at a limit, it bills more. With `GHALBOL_COORD_MONTH_GB` the server
counts what the machine's network interface sends and receives, and saves in steps
([`traffic.rs`](../ghalbol_coord/src/traffic.rs)). The allowance covers both ways, but beyond it only
what goes out is billed. So the first steps follow what the server sends, compared with half of the
allowance, and the last one begins when both ways together have used it up:

| Sent this month (UTC) | or in one day | One direction of a call | of a file transfer | Media over UDP |
|---|---|---|---|---|
| below 80 % | below 10 % | no limit | no limit | yes |
| from 80 % | from 10 % | 80 KB/s | 30 KB/s | no |
| from 92 % | from 15 % | 25 KB/s | 4 KB/s | no |
| allowance used up | | 12 KB/s while the money of the day lasts, see below | 4 KB/s | no |

- No bridge is refused, so calls still ring and find their direct path. The server slows a bridge down
  by reading later, and the sending app makes its picture smaller. The first 64 KB of a call and 256 KB
  of a file bridge are not slowed (16 KB when the allowance is used up). While the server saves, a
  message of more than 64 KB ends the bridge; the apps send 8 KB at most.
- When the allowance is used up, `GHALBOL_COORD_EXTRA_GB` is what may still be paid for in this month.
  Each day until its end gets an equal part of what is left. One voice call uses about 18 KB/s of
  it, or 65 MB an hour: 15 GB are about 230 hours. When the part of a day is used up, the bridges
  share the rate at which the rest would last until the end of the month (at least 3 KB/s for
  all). Bridges that hardly send anything have a quarter of it together. That is enough to ring and
  to find a direct path, but often not for voice.
- `video_kbps` in the bridge answers tells the app at once what fits; 0 means voice only, with few
  bytes. The app then also keeps files waiting for a direct connection. A direct path has no limit.
- The count is in `traffic.json` next to the database, and survives restarts of the program and the
  machine. Each server counts for itself. The mailbox is counted when it runs on the same machine,
  but never slowed down.

### Bridge limits (server env)

| Parameter | Default | Env |
|-----------|---------|-----|
| Session max duration | 4 h | `GHALBOL_BRIDGE_MAX_SECS` |
| Unpaired pending TTL | 90 s | `GHALBOL_BRIDGE_PENDING_SECS` |
| Max relayed bytes | unlimited (`0`) | `GHALBOL_BRIDGE_MAX_BYTES` |
| Max concurrent bridges per identity | 4 | `GHALBOL_BRIDGE_MAX_PER_PEER` |
| Idle timeout | 120 s | `GHALBOL_BRIDGE_IDLE_SECS` |
| Unpaired pre-pair buffer | 256 KiB / 64 frames | fixed |
| WebSocket message | 8 MiB | fixed |
| Pending poll | 40 / 10 s per identity | fixed |
| Pending poll response | 32 items per request | fixed |
| Global unpaired pending | 4096 | fixed |
| HTTP JSON body | 64 KiB | fixed |
| In-flight HTTP | 512 | fixed |
| Open questions for calls (`/v1/bridge/pending`) | 16,384 | fixed; not counted in the row above |
| Stored peers (SQLite) | 50 000 distinct rows | fixed |

The per-identity cap counts each bridge **once**, whether it is still pending or already active. It counts for the caller, and for the callee once they joined. Of the offers to one person the newest 32 are kept. Check-and-insert is one critical section. A new `POST /v1/bridge/request` for the same caller→callee (or same `call_id`) **replaces** an unpaired pending entry and any half-open socket so WSS retries are not blocked. When that pending TTL passes, the half-open socket is closed. A second connect for a role that is already attached is rejected. SIGINT/SIGTERM stops accepting and closes bridge sockets; a stuck connection is aborted after about 8 seconds.

---

## Address service (UDP)

Tells a device the public address and port of the packet it just sent, so that calls can go
directly over IPv4 through home routers and mobile carriers ([`addr.rs`](../ghalbol_coord/src/addr.rs),
client [`call_addr.rs`](../ghalbol_core/src/call_addr.rs)).

- Ports **3478 and 3479** (`GHALBOL_COORD_ADDR_PORTS`, comma separated; empty turns it off), open in the firewall
  for UDP. Two ports show whether the router uses a new port for each destination.
- Question 48 bytes, answer 42 bytes, so it cannot amplify a flood. No identity, storage or logging.
- When it does not answer, calls still try IPv6 and the local network, then the bridge.

---

## Run and smoke

### Local dev stack

```bash
scripts/dev-servers.sh up        # coord 127.0.0.1:18865 + delivery 127.0.0.1:18870, data in .dev/
curl -s http://127.0.0.1:18865/health | jq
scripts/dev-servers.sh down
```

The dev coord always runs with `GHALBOL_COORD_PUBLIC_URL=http://${GHALBOL_DEV_HOST:-127.0.0.1}:18865`, an explicit `GHALBOL_COORD_DB` under `.dev/`, no TLS (`GHALBOL_DEV_LAN=1` binds `0.0.0.0` for Wi-Fi phones). `ghalbol_coord/deploy/run_server.sh` runs the coord alone and refuses to start without `GHALBOL_COORD_PUBLIC_URL` or with a DB under the production data roots.

Binary defaults — **never run them on the production server**: listen **`0.0.0.0:8765`** (`GHALBOL_COORD_LISTEN`; the production unit uses **`127.0.0.1:8765`** behind nginx); SQLite under `~/.local/share/com.ghalbol.coord/ghalbol_server/coord.db` (namespace **`com.ghalbol.coord`**, not the app `com.ghalbol`) — on a production server that is the live database; `GHALBOL_COORD_PUBLIC_URL` defaults to `https://coord.ghalbol.com`, so a coord without it hands clients the production bridge.

### Automated smoke

```bash
./ghalbol_coord/deploy/smoke_coord.sh
COORD_URL=http://127.0.0.1:18865 ./ghalbol_coord/deploy/smoke_coord.sh     # local dev coord
```

Runs the in-process API tests, builds `coord-client`, then `health` + `demo-two-peers` against `COORD_URL` when set (`demo-two-peers` registers two throwaway peers on that server).

Manual CLI:

```bash
cargo build -p ghalbol_coord --release
./target/release/coord-client http://127.0.0.1:18865 demo-two-peers
```

Development builds of the app already point at the local coord (`development.env`). For a phone or another PC, build with `GHALBOL_DEV_HOST=<LAN IP>` and run the servers with `GHALBOL_DEV_LAN=1 GHALBOL_DEV_HOST=<LAN IP>` (see [env/README.md](../env/README.md)).

---

## Production (`coord.ghalbol.com`)

- **HTTPS:** nginx `:443` → `127.0.0.1:8765` ([`deploy/nginx-coord.conf`](../ghalbol_coord/deploy/nginx-coord.conf)).
- **Update:** `scripts/deploy_servers.sh`. Setup: [deploy/README.md](../ghalbol_coord/deploy/README.md).

```bash
GHALBOL_COORD_URLS=["https://coord.ghalbol.com"]
curl -fsS https://coord.ghalbol.com/health
```

**nginx:** must proxy **`/v1/bridge/connect`** with WebSocket upgrade headers (`Upgrade`, `Connection`) on the same vhost as coord HTTP, or WSS dials fail with HTTP 400.

---

## DNS

`coord.ghalbol.com` has fixed A and AAAA records for the server's address, set by hand — [SERVERS_AND_DNS.md](SERVERS_AND_DNS.md).

---

## HTTP API (v1)

Routes: [`ghalbol_coord/src/routes.rs`](../ghalbol_coord/src/routes.rs).

| Method | Path | Body / query | Purpose |
|--------|------|--------------|---------|
| GET | `/health` | — | `ok`, `service`, `database`, `bridge` |
| POST | `/v1/register/challenge` | `{ "public_key_hex" }` | Nonce for register signature |
| POST | `/v1/register` | `public_key_hex`, `nonce_hex`, `signature_hex`, `endpoints[]`, optional `ipv4` / `ipv6` / `transport_capabilities` | Upsert presence |
| POST | `/v1/blocks` | `identity_wire`, `at_ms`, `signature_hex` | [Blocks the account for good](ACCOUNT_BLOCK.md); no session. Afterwards **403** `account blocked` for it everywhere, and for calls to it. At most 10 new ones an hour from one address (**429**) |
| POST | `/v1/session/challenge` | `{ "identity_wire" }` | Nonce for signing in |
| POST | `/v1/session` | `identity_wire`, `nonce_hex`, `signature_hex` | Sign in; returns `token`, `expires_in_secs` |
| POST | `/v1/heartbeat` | `{ "public_key_hex" }` + session | Refresh own `last_heartbeat` |
| GET | `/v1/peers/{identity_wire}` | Path = identity wire (URL-encode `:` as `%3A`) + session | One online peer or **404** |
| POST | `/v1/bridge/challenge` | `{ "caller_identity_wire" }` | Nonce for bridge request |
| POST | `/v1/bridge/request` | `caller_identity_wire`, `peer_identity_wire`, `call_id`, `nonce_hex`, `signature_hex` | Create bridge; returns `bridge_id`, `token`, `connect_url`, `relay_udp_port`, `video_kbps`. and `others` ([several call servers](#several-call-servers)) |
| GET | `/v1/bridge/pending` | session; optional `?identity_wire=` must be the caller's own | Incoming bridge offers. With `?wait=<seconds>` (at most 50) the answer comes when there is an offer or the time is over (`waited: true`) |
| GET | `/v1/bridge/connect` | `?bridge_id=&token=`, `&near=` when there are [several call servers](#several-call-servers) | **WebSocket upgrade** — opaque byte pipe |
| GET | `/v1/relays` | session | The call servers with their UDP ports; empty when there is only this one |
| POST | `/v1/relay/report` | signed by another call server | Which bridges it carries |
| GET | `/internal/online` | — | Number of peers online, for the operator on the server itself; **404** through nginx |

### Sessions

"Session" in the table means the header `Authorization: Bearer <token>`. A device gets the token by signing `ghalbol:session:v1\n<nonce_hex>\n<identity_wire>` with its identity key. It lasts one hour. The server stores no sessions: the token carries the identity, the expiry and an HMAC with a key that is new at every server start ([`session.rs`](../ghalbol_coord/src/session.rs)). After a restart apps get **401** once and sign in again. `GHALBOL_COORD_REQUIRE_SESSION=0` also accepts requests without a token, for apps from before sessions. The app works with servers from before sessions too ([`coord.rs`](../ghalbol_core/src/coord.rs)).

The server log does not name identities or addresses of users. For a bridged call it holds the random bridge id, the time and the length. nginx keeps no access log; its error log can name the IP address of a connection that failed, for example in the TLS handshake. Neither log has a fixed date of deletion.

### Identity wire

Same string in JSON (`public_key_hex`) and in `/v1/peers/{…}` paths. **Bare hex** (no `:`) means implicit **`secp256k1`**; other algorithms use `algorithm:hex` (e.g. `ed25519:…` → path `ed25519%3A…`). Server: `normalize_identity_wire()` in [`identity.rs`](../ghalbol_coord/src/identity.rs).

**Register signature:** canonical message `ghalbol:register:v1\n<nonce_hex>\n<identity_wire>` (wire lowercased), signed with the device identity key — secp256k1 ECDSA DER, ed25519, or ecdsa-p256 DER per algorithm ([`auth.rs`](../ghalbol_coord/src/auth.rs)). Signing domains are not renamed.

Register and bridge challenges are stored separately. Repeating a challenge request returns the current unexpired nonce, so a second request does not invalidate a signature already in flight. A wrong nonce or a bad signature does not consume the challenge.

**Bridge request signature:** domain `ghalbol:bridge:request:v1` (see challenge response `message_domain`).

**`endpoints[]`:** dial addresses `{ scheme, host, port }` — not identity strings. Default capabilities if omitted: `tcp`, `sync-v1`.

---

## Server environment

| Variable | Purpose |
|----------|---------|
| `GHALBOL_COORD_LISTEN` / `GHALBOL_SERVER_LISTEN` | Bind address (default `0.0.0.0:8765`) |
| `GHALBOL_COORD_DB` / `GHALBOL_SERVER_DB` | SQLite path or directory |
| `GHALBOL_COORD_CHALLENGE_TTL_SECS` | Register/bridge challenge TTL (default 120 s) |
| `GHALBOL_COORD_PRESENCE_TTL_SECS` | Offline threshold (default 90 s) |
| `GHALBOL_COORD_REQUIRE_SESSION` | `1` (default): lookup, heartbeat and pending offers need a session; `0`: old apps may do without |
| `GHALBOL_COORD_RELAYS` | Other [call servers](#several-call-servers): `https://relay-us.ghalbol.com, …`; a UDP port other than 3478 follows after a space |
| `GHALBOL_COORD_RELAY_SECRET` | At least 32 characters, the same on all call servers |
| `GHALBOL_COORD_RELAY_OF` | On another call server: the URL of coord |
| `GHALBOL_COORD_MONTH_GB` | [Traffic per month](#monthly-traffic-limit), in and out (default: no limit) |
| `GHALBOL_COORD_EXTRA_GB` | What may be paid for beyond that (default 0) |
| `GHALBOL_COORD_NET_INTERFACE` | Interface to count (default: the one of the default route) |
| `GHALBOL_COORD_PURGE_INTERVAL_SECS` | Background purge (default 30 s) |
| `GHALBOL_COORD_ADDR_PORTS` | UDP ports of the address service (default `3478,3479`; empty: off). The first also carries [bridged media](#bridged-media-over-udp) |
| `GHALBOL_COORD_PUBLIC_URL` / `GHALBOL_COORD_BASE_URL` | Public base for `connect_url` in bridge JSON (default `https://coord.ghalbol.com` — always set it; clients refuse a `connect_url` on any host but this and our other [call servers](#several-call-servers)) |
| `GHALBOL_BRIDGE_*` | Bridge limits (table above) |

Deploy walkthrough: [ghalbol_coord/deploy/README.md](../ghalbol_coord/deploy/README.md), [ghalbol_coord/README.md](../ghalbol_coord/README.md).

---

## Troubleshooting

### HTTP access patterns

| Pattern | Likely cause | Action |
|---------|--------------|--------|
| `GET /v1/bridge/connect` **400**, client logs missing `upgrade` | nginx not forwarding WebSocket | Add `Upgrade` / `Connection` on `/v1/bridge/connect` (`nginx-coord.conf`) |
| `GET /v1/peers/…` **404** | Never registered, TTL expired, or wrong coord URL in app | Check register/heartbeat logs; verify `GHALBOL_COORD_URLS`; `curl /health` |
| Register **400** on `endpoints` | LAN/CGNAT host posted as public TCP | Expected on mobile-only; use bridge for calls, delivery for text |
| Heartbeat **404** / “peer not on coord” | Row expired or DB wiped | Client forces re-register; check server uptime and TTL |
| Bridge **400** “bad token” / “unknown bridge” | Expired pending, wrong token side, or second leg too slow | Retry `bridge/request`; check `GHALBOL_BRIDGE_PENDING_SECS` |
| Bridge **400** “bridge limit per identity” | Too many concurrent/pending bridges | Wait for idle close or hang up other calls |

### Session checklist

1. Coord process running (`ghalbol-coord` systemd unit on the server).
2. `curl -s https://…/health | jq` — `database: true`, `bridge: true`.
3. Before a deploy, smoke test on a local coord: `COORD_URL=http://127.0.0.1:18865 ./ghalbol_coord/deploy/smoke_coord.sh`.
4. App rebuilt with correct `GHALBOL_COORD_URLS`; unlock → `start_network`.
5. WSS reaches `/v1/bridge/connect` through nginx.

### Tests

```bash
cargo test -p ghalbol_coord --test http_api
cargo test -p ghalbol_coord --test e2e_production
cargo test -p ghalbol_coord
```
