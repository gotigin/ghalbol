# GhalBol delivery wire — v1

Canonical WebSocket + HTTP contract for [`ghalbol_delivery`](../ghalbol_delivery/).

Product intent: [`GHALBOL_DELIVERY.md`](GHALBOL_DELIVERY.md).

## Transport

| Endpoint | Purpose |
|----------|---------|
| `GET /health` | Liveness + aggregate mailbox metrics (no auth) |
| `GET /v1/challenge?identity_wire=…` | Issue one-time session nonce (optional; may also inline in WS) |
| `WS /v1/ws` | Persistent bidirectional session — **clients connect; server never dials** |

All WebSocket payloads are **one JSON object per text frame** (UTF-8).

Common envelope fields:

| Field | Type | Notes |
|-------|------|-------|
| `type` | string | Frame discriminator (required) |
| `request_id` | string | Optional client correlation id; echoed on responses |

## Session authentication

Mirror coord challenge signing ([`coord_register_auth.rs`](../ghalbol_core/src/coord_register_auth.rs)).

### Challenge bytes

```
ghalbol:delivery:session:v1\n<nonce_hex>\n<identity_wire_lower>
```

Sign with the device identity key (algorithm-specific, same rules as `POST /v1/register`).

### Handshake (client → server)

1. `session.open` — `{ "type": "session.open", "identity_wire": "…" }`
2. Server → `session.challenge` — `{ "type": "session.challenge", "nonce_hex": "…" }`
3. `session.auth` — `{ "type": "session.auth", "signature_hex": "…" }`
4. Server → `session.ready` — policy + quota snapshot (see below), and `features`: optional requests this server knows (`inbox.drop`, `account.block`). `blocked` is there if this account was [blocked](ACCOUNT_BLOCK.md): the signed text. It can still fetch what waits for it. `wake_key` (base64url, P-256) is there if the server can wake a paused Android phone, `wake_apple: true` if it can wake an iPhone

After `session.ready`, the connection is bound to `identity_wire`. All mailbox operations on this socket are scoped to that identity.

The session challenge is bound to the WebSocket that sent `session.open`. A signature for that nonce is accepted only on that connection. Parallel connections for the same identity each have their own challenge and `op_nonce_hex`, so one upload cannot invalidate another.

### Per-operation signatures (upload / extend)

Sensitive mutating ops include an inline proof even on an authenticated socket:

| Domain | Used by |
|--------|---------|
| `ghalbol:delivery:upload:v1\n<nonce_hex>\n<message_id>\n<recipient_wire_lower>` | `message.upload` |
| `ghalbol:delivery:extend:v1\n<nonce_hex>\n<message_id>` | `mailbox.ttl.extend` |

Server issues a fresh `op_nonce_hex` in `session.ready` and rotates it after each **successful** signed op (or TTL 60s). A failed upload or extend leaves the same `op_nonce_hex` valid so the client can retry. The nonce is per connection.

## Policy and quota (server → client)

### `policy.limits`

```json
{
  "type": "policy.limits",
  "min_ttl_secs": 3600,
  "max_ttl_secs": 2592000,
  "default_ttl_secs": 2592000
}
```

### `quota.status`

```json
{
  "type": "quota.status",
  "allocated_bytes": 524288000,
  "used_bytes": 12345,
  "pending_count": 2
}
```

Sent on `session.ready` and after upload/delete/expiry. Client may request with `quota.status` (no extra fields).

## Delivery message envelope (E2E)

Share tag: **`ghalbol_delivery_msg_v1`**.

Stored and transmitted as opaque JSON; server **must not** decrypt.

```json
{
  "ghalbol.share": "ghalbol_delivery_msg_v1",
  "format_version": 1,
  "message_id": "uuid-or-monotonic-id",
  "sender_wire": "<identity>",
  "recipient_wire": "<identity>",
  "created_at_ms": 1710000000000,
  "ciphertext_hex": "<identity-sealed inner JSON>",
  "signature_hex": "<identity sig over canonical body>"
}
```

**Inner plaintext** (before seal): `{"text":"…","proof":{…}}` — same as the DM v1 text body. `proof` is the sender's lasting signature over the message ([GHALBOL_DM_MSG_V1.md](GHALBOL_DM_MSG_V1.md) § Lasting signature). Old messages and the note about a missed call have a `kind` and other fields there; the server sees no difference.

**Cipher (v1 shipping):** [`offline_seal_v1.rs`](../ghalbol_core/src/offline_seal_v1.rs) — `0x10` secp256k1 ECDH, `0x11` ed25519 (X25519 after birational map), `0x12` ecdsa-p256 ECDH. See [`MULTI_ALGO.md`](MULTI_ALGO.md).

**Outer signature** covers canonical JSON of `{ message_id, sender_wire, recipient_wire, created_at_ms, ciphertext_hex }` (sorted keys, no whitespace).

Server validates:

- `sender_wire` matches authenticated session identity
- `recipient_wire` parses as known algorithm
- `signature_hex` verifies
- `message_id` unique per sender (resend-replace rules below)

Server stores `envelope` blob + metadata only.

## Client → server frames

### `message.upload`

```json
{
  "type": "message.upload",
  "envelope": { … },
  "ttl_secs": 2592000,
  "op_nonce_hex": "…",
  "signature_hex": "…"
}
```

| Field | Notes |
|-------|-------|
| `ttl_secs` | Optional; clamped to `[min_ttl_secs, max_ttl_secs]`; default `default_ttl_secs` |
| Resend-replace | Same `message_id` while row `state=queued` replaces blob and refreshes `expires_at` |
| After expiry | New upload creates new queued row |

Optional `quiet: true`: no new message to show, such as an edit or a status. The server then sends no notice to an iPhone.

Responses: `message.upload.ok` or `error` (`quota_exceeded`, `invalid_envelope`, `forbidden`).

### `inbox.ack`

Recipient acknowledges delivery (deletes ciphertext, retains metadata for 30 days).

The app sends it only once the message is saved on the device. If that fails, for example on a full disk, the message stays in the mailbox; the app connects again after 10 minutes at the latest and gets it again.

```json
{
  "type": "inbox.ack",
  "message_id": "…",
  "sender_wire": "…",
  "receipt": { "at_ms": 1710000001000, "sig": "<hex>" }
}
```

`receipt` is the recipient's signature ([GHALBOL_DM_MSG_V1.md](GHALBOL_DM_MSG_V1.md) § Signed receipts). It is optional
in `inbox.ack`, `inbox.read` and `inbox.played`. The server checks only its shape, keeps the furthest one with the
row and passes it on; the sender's app checks the signature. A malformed one is `bad_request`.

Scoped: `recipient_wire == session identity` and the row matches `(recipient_wire, message_id, sender_wire)` (two senders may reuse the same `message_id` for one recipient). Wrong `sender_wire` → `not_found` (no row leak).

Response: `inbox.ack.ok`.

### `inbox.read`

Recipient read receipt — see § `message.read_to_sender` above.

### `inbox.played`

Recipient **voice played** receipt — see § `message.played_to_sender` below. No chat-room gate; one shot per message when playback ends naturally.

### `inbox.drop`

```json
{ "type": "inbox.drop", "message_id": "…", "sender_wire": "…" }
```

The recipient doesn't want the message. The server deletes its contents and answers `inbox.drop.ok`. The row stays `queued` until it expires, and the sender gets no receipt. A second `inbox.drop` of the same waiting row is also `inbox.drop.ok`. `not_found` if no such message is waiting. After a drop, `inbox.ack` of that row is `not_found`, so the sender still hears nothing. A client sends it only if `session.ready` lists it in `features`; earlier servers don't know it.

### `mailbox.outbox.list`

Sender views **own** pending + recent metadata (no ciphertext).

```json
{ "type": "mailbox.outbox.list", "include_expired": true }
```

A row has `receipt` (`state`, `at_ms`, `sig`) if the recipient signed one. Its `state` can be behind the row's `state`.

### `mailbox.ttl.extend`

```json
{
  "type": "mailbox.ttl.extend",
  "message_id": "…",
  "extend_secs": 86400,
  "op_nonce_hex": "…",
  "signature_hex": "…"
}
```

Rules:

- Row must be `queued` and owned by session sender
- `new_expires_at = min(now + extend_secs, uploaded_at + max_ttl_secs)`
- Reject if already `expired` (client must `message.upload` resend)

### `quota.status`

```json
{ "type": "quota.status" }
```

### `ping`

```json
{ "type": "ping" }
```

### `wake.set`, `wake.refuse`, `wake.call`

```json
{ "type": "wake.set", "address": "…" }
{ "type": "wake.refuse", "senders": ["…"] }
{ "type": "wake.call", "recipient_wire": "…" }
```

Only if `session.ready` has a `wake_key` or `wake_apple`. `wake.set` gives the push address of this phone, for Android made for that key; a client sends it once per connection. An iPhone sends two: `apple:notice:<token>` and `apple:call:<token>`. An address belongs to the identity that sent it last. `wake.refuse`: the people (at most 1000 identity wires) who are to cause no signal for this identity, in place of the list before; sent by iPhones only, to a server with `wake_apple`. `wake.call`: the client is calling `recipient_wire`, whose phone may need an empty signal. None has an answer, except `error` if the frame is wrong: a caller does not learn whether there is an address. See [GHALBOL_DELIVERY.md](GHALBOL_DELIVERY.md) § Waking a paused phone.

### `account.block`, `account.find`

```json
{ "type": "account.block", "identity_wire": "…", "at_ms": 1798875000000, "signature_hex": "…", "keep": ["message id"] }
```

Blocks the account for good; see [ACCOUNT_BLOCK.md](ACCOUNT_BLOCK.md) for the signed text. Needs **no** session, because the signature says it all. Answer `account.block.ok`, also if it was blocked before; the first block stays. Everything of the account that waits for others expires at once, except the messages in `keep`, which counts only in a session of that account. At most 10 new blocks an hour from one internet address (`rate_limited`).

```json
{ "type": "account.find", "starts": ["ab", "c41"] }
{ "type": "account.find.ok", "blocks": [ { "identity_wire": "…", "at_ms": 0, "signature_hex": "…" } ], "more": ["ab"] }
```

Which accounts are blocked, among those whose SHA-256 of the `identity_wire` begins like this (2 to 64 hex characters, at most 256 starts). `more` lists the starts with over 20 blocked accounts: ask again with one more character. The client compares the keys and checks the signatures itself. Both frames only if `session.ready` lists `account.block`.

## Server → client frames

### `account.blocked`

```json
{ "type": "account.blocked", "block": { "identity_wire": "…", "at_ms": 0, "signature_hex": "…" } }
```

To every open connection of an account, when it was blocked.

### `message.inbound`

Push to **recipient** when a queued message exists (on connect and after upload).

```json
{
  "type": "message.inbound",
  "envelope": { … },
  "expires_at_ms": 1710604800000
}
```

### `message.ack_to_sender`

Push to **sender** when recipient acks.

```json
{
  "type": "message.ack_to_sender",
  "message_id": "…",
  "recipient_wire": "…",
  "delivered_at_ms": 1710000001000,
  "receipt": { "state": "delivered", "at_ms": 1710000001000, "sig": "<hex>" }
}
```

`receipt` is in all three `message.*_to_sender` frames when the recipient signed one.

Client patches outbound transcript `delivery=delivered`, mapping `delivered_at_ms` →
transcript `received_at_ms` (first value wins, but the signed time of a receipt replaces it). Replayed `inbox.ack` after the row is
already `delivered`/`read` is idempotent: `inbox.ack.ok` with **no** second push,
except once when the signature comes only with the replay.

### `message.read_to_sender` (read receipt)

Push to **sender** when recipient sends `inbox.read` (chat room open on recipient — same product intent as P2P `ack_read`).

```json
{
  "type": "message.read_to_sender",
  "message_id": "…",
  "recipient_wire": "…",
  "read_at_ms": 1710000002000
}
```

Client patches outbound transcript `delivery=read` (implies `delivered`; monotonic rank in `dm_transcript_store`).

Response: `inbox.read.ok`.

Replayed `inbox.read` when the row is already `read` returns `inbox.read.ok` and does not push another `message.read_to_sender`.

### `message.played_to_sender` (voice played receipt)

Push to **sender** when recipient sends `inbox.played` after hearing a voice note to the end (same product intent as P2P `ack_played`).

```json
{
  "type": "message.played_to_sender",
  "message_id": "…",
  "recipient_wire": "…",
  "played_at_ms": 1710000003000
}
```

Client patches outbound transcript `delivery=played` (rank above `read`; UI: blue double-check like read).

Response: `inbox.played.ok`.

Replayed `inbox.played` when the row is already `played` returns `inbox.played.ok` and does not push another `message.played_to_sender`.

## Outbound transcript states (delivery mode)

Canonical sender-side `delivery` values when `GHALBOL_DELIVERY_URL` is set:

| `delivery` | UI tick | Set when |
|------------|---------|----------|
| `pending` | Clock / no tick | Local append; upload not confirmed |
| `sent` | Single black ✓ | `message.upload.ok` |
| `delivered` | Double black ✓✓ | `message.ack_to_sender` |
| `read` | Double blue ✓✓ | `message.read_to_sender` |
| `played` | Double blue ✓✓ (voice) | `message.played_to_sender` |

P2P native connect DM (no delivery URL) keeps `pending` → `delivered` → `read` (and `played` for voice) via `ack_received` / `ack_read` / `ack_played` on `/ghalbol/msg/1.0.0` — see [GHALBOL_DM_MSG_V1.md](GHALBOL_DM_MSG_V1.md).

### `inbox.read` (client → server)

Recipient read receipt (scoped like `inbox.ack`):

```json
{
  "type": "inbox.read",
  "message_id": "…",
  "sender_wire": "…",
  "receipt": { "at_ms": 1710000002000, "sig": "<hex>" }
}
```

Server relays `message.read_to_sender` to the sender's connected session(s). Metadata row retains read state after ciphertext delete (same as delivery ack).

### `message.expired`

Push to **sender** when TTL sweeper deletes a row.

```json
{
  "type": "message.expired",
  "message_id": "…",
  "recipient_wire": "…",
  "expired_at_ms": 1710604800000
}
```

### `mailbox.outbox.snapshot`

Response to `mailbox.outbox.list`:

```json
{
  "type": "mailbox.outbox.snapshot",
  "rows": [
    {
      "message_id": "…",
      "recipient_wire": "…",
      "size_bytes": 512,
      "uploaded_at_ms": 1710000000000,
      "expires_at_ms": 1710604800000,
      "state": "queued"
    }
  ]
}
```

`state`: `queued` | `delivered` | `read` | `expired` (metadata rows remain for 30 days after delivery or expiry).

### `quota.warning`

Proactive notice to the sender when `used_bytes / allocated_bytes >= 0.9` (after upload, and on `session.ready` if already over the line).

```json
{
  "type": "quota.warning",
  "allocated_bytes": 524288000,
  "used_bytes": 480000000,
  "pending_count": 12
}
```

### `error`

```json
{
  "type": "error",
  "code": "quota_exceeded",
  "message": "human readable",
  "request_id": "optional"
}
```

| Code | Meaning |
|------|---------|
| `unauthorized` | Auth failed |
| `rate_limited` | Socket exceeded the per-second frame budget |
| `forbidden` | Cross-peer access; or message `forbidden: account blocked` (earlier versions give up sending because of the first word) with the signed text in `block`, when the sender or the recipient is [blocked](ACCOUNT_BLOCK.md) |
| `quota_exceeded` | Upload would exceed byte allocation or per-peer pending message count |
| `invalid_envelope` | Parse/sig/cipher failure |
| `not_found` | Unknown message_id |
| `ttl_invalid` | Extend/upload TTL out of bounds |
| `expired` | Extend on expired row |

## Access control summary

| Operation | Allowed when |
|-----------|----------------|
| `mailbox.outbox.list` | `sender_wire == session identity` |
| `mailbox.ttl.extend` | Sender owns row, `state=queued` |
| `message.upload` | `envelope.sender_wire == session identity` |
| `quota.status` | Own quota row only |
| `inbox.ack` | `envelope.recipient_wire == session identity` |
| `inbox.read` | Same scope as `inbox.ack`; replay after `read` does not re-notify |
| `inbox.played` | Same scope as `inbox.ack`; replay after `played` does not re-notify |
| `inbox.drop` | Same scope as `inbox.ack`, `state=queued`; never notifies |
| `account.block` | Whoever has the account's signature |
| `account.find` | Any signed-in identity |
| `wake.set`, `wake.refuse` | Own identity only |
| `wake.call` | Any signed-in identity; at most one signal per callee every 4 seconds; none if the callee refuses the caller. iPhones: a minute per call, and within 10 minutes 10 calls to one person, 40 to everybody, 3 of all people together to whom the callee has not written |

**Never** return another peer's quota, mailbox rows, or ciphertext to the wrong session.

## HTTP `/health`

```json
{
  "ok": true,
  "service": "ghalbol_delivery",
  "instance_id": "home-pc",
  "schema_version": 2,
  "connected_peers": 3,
  "live_sockets": 4,
  "pending_messages": 12,
  "pending_bytes": 45678,
  "oldest_pending_age_secs": 42,
  "rejected_frames": 0,
  "auth_failures": 0,
  "uploads_total": 10,
  "messages_expired": 1
}
```

`instance_id` and `schema_version` are for **operator migration verification** — not shown in the Makepad UI.

## Logging (server)

Structured fields only: `identity_wire`, `message_id`, `bytes`, `state`, `reject_reason`. **Never** log `ciphertext_hex`, inner plaintext, or private keys.

## Environment

| Variable | Default |
|----------|---------|
| `GHALBOL_DELIVERY_LISTEN` | `0.0.0.0:8770` |
| `GHALBOL_DELIVERY_DATA_DIR` | platform data dir |
| `GHALBOL_DELIVERY_MIN_TTL_SECS` | `3600` |
| `GHALBOL_DELIVERY_MAX_TTL_SECS` | `2592000` (30d) |
| `GHALBOL_DELIVERY_DEFAULT_TTL_SECS` | `2592000` (30d) |
| `GHALBOL_DELIVERY_QUOTA_BYTES_PER_PEER` | `524288000` (500 MB) |
| `GHALBOL_DELIVERY_MAX_WS_MESSAGE_BYTES` | `12582912` (12 MiB; hard cap 32 MiB) |
| `GHALBOL_DELIVERY_MAX_CONNECTIONS` | `4096` |
| `GHALBOL_DELIVERY_MAX_FRAMES_PER_SEC` | `200` |
| `GHALBOL_DELIVERY_AUTH_TIMEOUT_SECS` | `30` |
| `GHALBOL_DELIVERY_MAX_HELD_BYTES` | `134217728` (128 MiB) |
| `GHALBOL_DELIVERY_WAKE_URL` | unset: no wake-up signals. Production: `https://fcm.googleapis.com/fcm/send/` |
| `GHALBOL_DELIVERY_APPLE_KEY_FILE` | unset: no wake-up signals for iPhones. The signing key (`.p8`) from Apple |
| `GHALBOL_DELIVERY_APPLE_KEY_ID`, `_TEAM` | What Apple shows beside the key, and the id of the team; both needed with the key |
| `GHALBOL_DELIVERY_APPLE_APP` | `com.ghalbol` |
| `GHALBOL_DELIVERY_APPLE_URL` | `https://api.push.apple.com/3/device/` |

WebSocket text frames larger than `GHALBOL_DELIVERY_MAX_WS_MESSAGE_BYTES` are rejected (and the socket is closed). Envelope ciphertext is capped at 4 MiB (8 MiB hex), matching the client. Unauthenticated sockets are closed after `GHALBOL_DELIVERY_AUTH_TIMEOUT_SECS`. Frames above `GHALBOL_DELIVERY_MAX_FRAMES_PER_SEC` get a `rate_limited` error and are dropped for that second; the socket stays open.

`GHALBOL_DELIVERY_MAX_HELD_BYTES` limits what the server holds for all sockets together: frames a device has not taken yet, and messages a client has sent until they are answered. A waiting message above 128 KiB is read from the mailbox in pieces, so that a slow device takes little of it. Above the limit, sockets are closed, first those that have gone longest without progress. Their messages stay in the mailbox and come after the next connect.

A socket is also closed if

- a message larger than 16 KiB comes before sign-in,
- something waits for it, or it has sent part of a message, and nothing moved for 3 minutes,
- it sends far more frames without contents than any client needs (1,000 at once, then 100 a second),
- its waiting messages can't be read (`1011`).

The server may send a long message in several WebSocket frames, and it reads while it writes, so a client may send a message before it takes the ones that wait for it.

Client: `GHALBOL_DELIVERY_URL` (`ws://` or `wss://` base, path `/v1/ws`).
