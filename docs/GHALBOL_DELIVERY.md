# GhalBol – Delivery Server Design

Implementation crate: [`ghalbol_delivery/`](../ghalbol_delivery/).

## Purpose

The delivery server exists **only** to provide reliable, temporary delivery of end-to-end encrypted messages.

It is **not** intended to become a cloud storage service, conversation archive, or identity provider.

The philosophy is:

- Device owns the identity.
- Device owns the private keys.
- Messages remain end-to-end encrypted.
- Server assists only with availability and reliable delivery.
- Domain/IP blocking is solved by **client reachability** to this same mailbox (without the name, then through Tor inside the app), not by replacing the mailbox — [REACHABILITY_PLAN.md](REACHABILITY_PLAN.md).

## Delivery Server

Responsibilities:

- Temporary encrypted message storage.
- Offline delivery.
- Delivery acknowledgements.
- TTL management. (TTL is actually decided by the user but there will be a minimum and maximum threshold values this server will allow)
- Quota management.
- Cleanup.

It does **not**:

- decrypt messages
- generate identities
- manage encryption keys
- permanently store conversations (in future it will provide cloud service based on tier)

---

# Messaging Philosophy

Messaging should prioritize:

- reliability
- simplicity
- predictable behaviour

instead of forcing native-connect messaging for **text**.

**Why text uses delivery:** realtime P2P required both peers online at once; offline or sleeping recipients lost messages; mobile CGNAT + handover made outbox/ack paths unreliable. Chat’s core job is **guaranteed delivery when the recipient returns** — a mailbox model fits; realtime P2P does not. **Privacy unchanged:** payloads are E2E encrypted with the same contact identity keys; the server stores opaque ciphertext and cannot read content.

Voice and video remain P2P-first because they are inherently realtime sessions.

---

# Message Flow

## Sending

1. Sender encrypts the message locally.
2. Sender uploads encrypted payload to the delivery server.
3. Server stores the encrypted payload.
4. Server returns success.
5. Sender is now free to go offline.

---

## Recipient

Recipient periodically connects to the delivery server.

If pending messages exist:

1. Download encrypted payload.
2. Decrypt locally.
3. Store locally.
4. Send delivery acknowledgement.

---

## Delivery Acknowledgement

After recipient acknowledges:

Server:

- marks message as delivered
- deletes the message but still keeps metadata to keep track of message state (recv ack and read ack)
- deletes that metadata 30 days after delivery or expiry


So 
Message flow is 
Sender ─────► Delivery Server ─────► Recipient

and the state flow is
Recipient ─────► Delivery Server ─────► Sender

---

# Outbound ticks (sender UI)

When **`GHALBOL_DELIVERY_URL`** is set, **chat text** uses the delivery server. The sender sees **four** outbound states. Makepad **displays** native transcript `delivery` only; it does not invent ticks.

| UI (sender) | Transcript `delivery` | Meaning | Authority / wire |
|-------------|----------------------|---------|------------------|
| **No tick** — clock / schedule icon | `pending` | Message saved locally; **not yet confirmed** on the delivery server | Local only until upload succeeds |
| **Single black tick** (`done`) | `sent` | Message **left the device** and the server accepted the upload | Server `message.upload.ok` → native `patch_outgoing_delivery(…, "sent")` |
| **Double black tick** (`done_all`, neutral) | `delivered` | Message **reached the recipient** (they decrypted and acked) | Recipient `inbox.ack` → server `message.ack_to_sender` → `delivery=delivered` |
| **Double blue tick** (`done_all`, blue) | `read` | Recipient **read** the message in the open chat room | Recipient `inbox.read` → server `message.read_to_sender` → `delivery=read` (wire: [GHALBOL_DELIVERY_WIRE_V1.md](GHALBOL_DELIVERY_WIRE_V1.md)) |

**Monotonic only:** `pending` → `sent` → `delivered` → `read`. Never downgrade.

**Product ticks:** delivery mode uses an explicit **server-received** step (`sent`) and **double black** for recipient delivery. See [DESIGN.md](DESIGN.md) § Truthful ticks.

**Truthful UI:** never show `sent` until the server returns `message.upload.ok`; never show `delivered` / `read` until the server relays recipient acks. Upload HTTP/WSS failure leaves `pending` (or `failed` on hard send error).

**Order:** the texts to one person leave one after another, over one connection, in the order they were written. When one cannot be sent, the later ones wait behind it. Photos, files and voice notes do not hold texts back.

**Mailbox unreachable:** when `GHALBOL_DELIVERY_URL` is set but the WSS worker cannot connect (timeout, DNS, firewall), the UI still queues outbound text locally (`pending` / `○`) and shows a **Delivery offline** banner via `host::delivery_offline_hint`. Outbox uploads retry when the worker reconnects. A dead **public** A record (home ISP, no port forward, no hairpin) looks like “messages never reach” and the host never auto-creates the guest contact (that only happens on **inbound** decrypt).

**Client dial:** the client connects to exactly the URL host (TLS/SNI use it too) — there is no dial override and no loopback / hairpin rewriting (`delivery_client.rs`); set the URL you mean. A home server whose public A record is not reachable from inside the LAN (no hairpin NAT) looks like “messages never reach” from that LAN; production should put delivery where the public A record answers.

**Which URL:** dev = local, release = production. Development builds use the local mailbox started by `scripts/dev-servers.sh up` (`ws://127.0.0.1:18870`, or `ws://<GHALBOL_DEV_HOST>:18870`); release builds only `wss://` on `*.ghalbol.com`. `GHALBOL_DELIVERY_URL_LOCAL` overrides the URL in development builds only (still local addresses only); a release build ignores it and any process-env / `env/.env.production` value — see [env/README.md](../env/README.md).

**Read receipts:** blue tick uses `inbox.read` → `message.read_to_sender` on the delivery worker (`delivery_read_acks.rs`), gated by hub UI session (`host::set_open_room` / `host::set_app_visible`). Makepad maps transcript `delivery=read` only — no UI ack logic.

---

# Temporary Storage Only

The server acts as a temporary mailbox.

It is NOT cloud storage.

Messages exist only until one of the following:

- delivered
- expired

---

# Free Users

Pending queue limit:

```
500 MB

```

TTL:

```
30 days

```

After 30 days:

- message expires
- server deletes it
- sender is informed that delivery expired

---

# Sender Behaviour

Sender always keeps the original message locally.

If message expires:

UI should indicate something like:

```
Expired
Tap to resend

```

Tapping resend:

- uploads encrypted message again
- starts a NEW delivery attempt
- resets TTL to another 30 days

---

# Extend TTL

While a message is still **queued** on the server, the sender may **extend TTL** (within server min/max bounds). Expired messages must be **resent** (new upload) — extend is rejected once `state=expired`. The app doesn't use it: the server keeps a message for 30 days from the start, the longest it allows.

# User-visible mailbox

The server tells each user about **their own** rows only: `message_id`, `size_bytes`, `expires_at`, `state`. The app's page **Delivery** shows none of that, only whether it is connected and how many of one's own messages have not arrived, counted on the device. The server never exposes plaintext or other users' quota/mailbox rows. See [`GHALBOL_DELIVERY_WIRE_V1.md`](GHALBOL_DELIVERY_WIRE_V1.md).

# Resend Behaviour

Resend MUST NOT create duplicate pending copies.

Instead:

If message is still pending:

- replace existing queued copy
- refresh TTL

If already expired:

- create new pending entry
- TTL starts from current time

Only one queued copy should ever exist.

---

# TTL

TTL is always based on the latest delivery attempt.

Example:

Day 1

Send

Expires Day 31

Day 3

Resend

Expires Day 33

Day 6

Resend

Expires Day 13

This prevents permanent server storage while allowing sender-controlled retries.

---

# Quota

Quota represents:

Maximum pending queue.

NOT allocated storage.

Example:

```
500 MB

```

means:

User may occupy at most 500 MB of pending messages.

It does NOT reserve 500 MB.

Storage is only consumed by actual pending messages.

---

# Cleanup Rules

Delete immediately after:

- Recipient has received the message.
- The sender's account was [blocked for good](ACCOUNT_BLOCK.md), except the notices to its contacts.
- Recipient doesn't want the message (a blocked sender). Only its contents go; the sender still sees it as waiting until it expires.

Delete after TTL:

- message expired

---

# Why TTL Exists

Without TTL:

- abandoned accounts
- deleted apps
- lost phones

would permanently consume storage.

TTL guarantees automatic space recovery.

---

# Why Quota Exists

Quota prevents:

- storage abuse
- infinite pending queues
- inactive users consuming unlimited storage

Queue is bounded.

---

# Server Philosophy

The delivery server is:

- temporary mailbox
- encrypted queue
- availability service

It is NOT:

- cloud backup
- archive
- conversation history

---

# Privacy Model

Server stores:

- encrypted payload
- delivery metadata
- expiry metadata
- the push address of a phone that is to be woken ("Waking a paused phone")

Metadata of a finished message is deleted after 30 days. Logs do not name senders or recipients.

Server never stores plaintext.

Server never possesses private keys.

Identity remains device-owned.

---

# Waking a paused phone

Phones pause apps to save battery, vivo one second after the screen goes dark. The connection of a paused app looks alive, but nobody reads it, so a message waits until the screen comes on. Only the phone's own push service can end the pause: on Android that is Google's (FCM).

- **The signal is empty.** Google learns that a device got a signal from us, and when. It gets no text, no name, no sender and no key of a person. A signal for a call is good for 30 seconds, one for a message for a day. The app wakes up and gets the message or the call the usual way.
- **Only when it is needed.** For a message the server first waits 3 seconds. If the app has taken it by then, there is no signal. One signal serves all messages that wait, and the next comes 15 seconds later at the earliest. For a call there is no time to wait: the caller's app asks the server, which signals at once, at most every 4 seconds. As long as the call has not arrived, the caller's app asks again every 5 seconds, for 30 seconds. iPhones ring for each signal, so there are limits for them: one call gives signals for a minute at most, and within ten minutes only 10 calls to the same person do and 40 calls to everybody. All callers to whom the called person has sent no message in the last 30 days share 3 calls.
- **The address** of a phone is given by Google to the app and by the app to the server, which keeps it with the identity: at most eight addresses, until Google says it is no longer valid or 60 days after the app was last connected. At log out the app has Google cancel it.
- **No Google library and no Firebase project.** The app asks Google Play services directly (`GhalbolWake.java`), as open-source push clients do, and the server uses Google's web push address with a signing key of its own (RFC 8030, RFC 8292). The key is made at the first start, `wake.key` in the data folder. If it is lost, the apps ask for new addresses by themselves.
- **Phones without Google Play services** get no address and work as before: the app tells the person which battery setting to change ([PRODUCTION_RELEASE.md](PRODUCTION_RELEASE.md)).
- **If the process has ended**, the signal starts a new one. The identity is locked then. For a message it shows the notice that asks for the password. For a call the phone rings ([PRODUCTION_RELEASE.md](PRODUCTION_RELEASE.md)): the app tells the two apart by how long the signal was good for, which Android hands over with it (`google.ttl`). Without that value it counts as a message. Where the person chose not to be asked on the device ([IDENTITY.md](IDENTITY.md)), it opens the account and fetches what waits.

**iPhones** get their signals from Apple, which wants something to show at once: a call page for a call, a notice with fixed words for a message ([IPHONE_PLAN.md](IPHONE_PLAN.md#the-wake-up-through-apple)). Apple learns that a device got a signal, when, and which of the two. An iPhone has two addresses, `apple:notice:…` and `apple:call:…`, so an identity can have eight in all. An upload that is no new message (`quiet`, or kept for a day at most) gives no signal to an iPhone. An iPhone also names the people its owner has blocked, who then cause no signal; the server keeps that list as long as the addresses.

The server sends signals to Android phones only if `GHALBOL_DELIVERY_WAKE_URL` is set, and to iPhones only if `GHALBOL_DELIVERY_APPLE_KEY_FILE` is. Wire: [GHALBOL_DELIVERY_WIRE_V1.md](GHALBOL_DELIVERY_WIRE_V1.md).

---

# Text vs calls

**Text messaging** uses this delivery server. Native-connect / LAN P2P is **not** the product chat path.

**Voice and video** stay on native connect (LAN direct or coord bridge). Delivery is not involved in call media. It carries one thing about calls: when a call never reached the other device, a sealed note for its missed call, which the server can't tell from a message ([GHALBOL_VOICE_V1.md](GHALBOL_VOICE_V1.md) § Missed while away).

---

# Voice / Video Calls

Remain on native connect (direct or coord byte bridge).

Coordination server continues handling:

- peer discovery / presence
- WAN call bridge pairing

Delivery server is not involved.

---

# Why Messaging Is Server-Assisted

Reasons:

- sender can immediately go offline
- recipient may come online later
- reliable delivery
- simpler messaging state machine
- simpler client retry logic

Trying to keep messaging purely P2P introduces many edge cases:

- sender offline
- recipient offline
- retry scheduling
- abandoned devices
- persistent availability

The delivery server solves these cleanly.

---

# Deployment and canonical hostname

**Users never configure the delivery host.** The app ships a single production URL:

`GHALBOL_DELIVERY_URL=wss://delivery.ghalbol.com:55003`

When the operator moves the backend to another server, **repoint the A record** for `delivery.ghalbol.com` (set by hand in the domain's DNS) — not the app. Clients reconnect to the same URL after a brief DNS propagation blip.

| Concern | Owner |
|---------|--------|
| Server: unit, nginx, certificate | [`ghalbol_coord/deploy/README.md`](../ghalbol_coord/deploy/README.md), one guide for both servers |
| Client URL | `apps/ghalbol/env/production.env` — canonical `delivery.ghalbol.com` |
| Calls / bridge | Unchanged — [`ghalbol_coord`](../ghalbol_coord/) only |

The mailbox listens on loopback **8770** on the same server as coord; nginx terminates TLS on `delivery.ghalbol.com:55003`. DNS is fixed: see [SERVERS_AND_DNS.md](SERVERS_AND_DNS.md).

---

# Mailbox migration (operator)

Pending ciphertext lives in SQLite (`mailbox.db`). All rows are opaque envelopes keyed by `(sender_wire, message_id)` — safe to export as a file.

Prepare the new server first, and let the old nginx pass coord on to it: [ghalbol_coord/deploy/README.md § Move to another server](../ghalbol_coord/deploy/README.md#move-to-another-server). Try steps 2 to 5 with a copy of the data before; the real pause is then under a minute.

| Step | Action |
|------|--------|
| 1 | Stop the old service. Its port must be closed. Run `ghalbol-delivery mailbox-stats` and keep the counts |
| 2 | `ghalbol-delivery export-mailbox --out archive.tar.zst`, note its `sha256sum` |
| 3 | Copy the archive to the new server and compare the checksum. The service there is stopped |
| 4 | `ghalbol-delivery import-mailbox --in archive.tar.zst --replace`, as the user of the service, with the same `GHALBOL_DELIVERY_DATA_DIR` as the unit |
| 5 | `mailbox-stats` must show the same counts. Then start the new service |
| 6 | Let the old nginx pass port 55003 on to the new server. The pause ends here |
| 7 | Change the A record of `delivery.ghalbol.com` |
| 8 | Disable the old service, delete the archives |

When a check fails before step 6, stop the new service and start the old one again: nothing was removed there. Never run both at once, or messages are lost.

Ephemeral WebSocket sessions are not migrated; clients reconnect automatically.

---

# Why Not Multiple Delivery Servers

Not adopted.

Reason:

Multiple delivery servers require:

- synchronization
- routing
- federation
- conflict handling
- duplicate suppression

This greatly increases protocol complexity.

Single delivery server keeps architecture simple.

---

# Overall Goals

The delivery server should provide:

- reliable delivery
- bounded storage
- bounded resource usage
- simple protocol
- minimal trust
- temporary encrypted storage only

The strongest privacy guarantees remain:

- device-owned identities
- end-to-end encryption
- local private keys
- no phone number
- no email
- server cannot decrypt user messages
- server stores messages only as long as necessary for delivery

