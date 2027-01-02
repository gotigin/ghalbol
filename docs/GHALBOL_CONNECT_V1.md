# GhalBol Connect v1 — native transport wire spec

Status: **shipping** — the production native connect stack (mDNS + TCP + Noise + channel mux +
coord bridge) for **voice/video calls**. **Text messaging** is out of scope here: it always goes
through [`ghalbol_delivery`](GHALBOL_DELIVERY.md).

Scope of the connect layer:

- **LAN + WAN voice/video calls** — realtime media streams, E2E sealed on device.
- **Call signaling** — `ghalbol_call_v1` frames on the native mux (`/ghalbol/msg/1.0.0`).

Product **text** always uses the delivery mailbox (E2E encrypted, offline guarantee). Do not
treat native connect as a chat messaging path.

---

## Approved dependency stack (July 2026, pinned)

Only **popular, actively maintained** crates. Re-evaluate quarterly. As of **12 July 2026**:

| Concern | Crate | Version pin | Why |
|---|---|---|---|
| Async runtime | `tokio` | `1` | Workspace standard (core, coord, delivery) |
| LAN discovery | `mdns-sd` | `0.20` | Leading pure-Rust mDNS/DNS-SD; Android/Linux/desktop; no async-runtime lock-in |
| Transport encryption | `snow` | `0.10` | De facto Noise Protocol implementation (Noise spec rev 34) |
| Framing / buffers | `bytes` | `1` | Standard for length-prefixed mux |
| Bridge WSS client | `tokio-tungstenite` + `rustls` | workspace | Same stack as `delivery_client.rs` |
| Coord bridge server | `axum` | `0.8` | Already serving coord + delivery HTTP |
| Direct call path | `quinn` + `rustls` | `0.11` / `0.23` | Pure-Rust QUIC over a punched UDP path (`call_direct.rs`); the coord bridge is the fallback |

**Explicitly rejected:** obscure Noise forks, custom mDNS, `webrtc-rs` as default,
alpha (`0.0.x`) protocol crates.

**In-house only where no popular crate fits:** the channel mux (8-byte header, ~100 LOC) and the
coord bridge pairing logic (product-specific).

---

## Identity and session keying

There is **no PeerId and no Multiaddr**. A remote peer is keyed by its normalized contact
**`identity_wire`** string (`docs/MULTI_ALGO.md`): bare hex secp256k1 or `algorithm:hex`.

- Dial targets are `ip:port` (LAN, from mDNS) or a bridge token URL (WAN, from coord).
- Session tables, outbox rows, foreground/room state, transcript keys — all identity-wire keyed.
- The connect layer proves identity with a detached signature from the same device identity key
  used for `msg_v1` envelopes.

---

## LAN discovery (mDNS)

Service type: **`_ghalbol._tcp.local.`** via `mdns-sd` (`lan_discovery.rs`), IPv4 on private
addresses only. Everyone on the network can read what is announced, so it holds nothing that stays
the same from one network to the next:

- Instance name (`lan_name.rs`): 12 random bytes and a check value, together 56 hex characters:
  `random || SHA-256("ghalbol_connect_v1/lan-name" || random || identity_wire_normalized)[0..16]`.
  Each side computes the check value for its saved contacts.
- Host name: random. Never the device's own name.
- Port: that of a TCP listener opened for this announcement (never cached on disk; see
  TRANSPORT.md "Caching policy").
- TXT: `v=2`.

Name, host name, port and mDNS daemon are new whenever the device's LAN addresses change
(`keep_address_private` in `worker.rs`, checked every second). The old announcement is then
dropped without a goodbye, which would name it on the new network. With "Hide my address" on for
everyone there is no announcement and no search.

Only contacts who are announced now are dialed, never cached addresses:

- `ServiceResolved` for the name of a contact → open one LAN TCP connection (in-flight
  guard per identity; no parallel dial storm).
- Contacts count from the moment they change (`follow_contacts`, checked every second). Every
  announcement heard is remembered (at most 1,024), because whose it is can only be told once its
  owner is a contact: whoever is added, imported or unblocked is dialed at once, whoever is removed
  or blocked is forgotten. "Hide my address" is still asked before every dial.
- `ServiceRemoved` → close the LAN socket for that peer. **Delivery WS and WAN bridge are not
  touched** (see invariant below).

Discovery cadence comes from the `mdns-sd` browse refresh — do not rebind the TCP listener or
restart the node to force re-discovery.

### Knock (LAN connections only)

The listener is open to everyone on the network, so before it says who it is, the caller has to
show that it is a contact who may see this address (`lan_knock.rs`):

1. Called device sends 32 random bytes (`challenge`).
2. Caller sends `length u16 BE || sealed`, sealed to the called identity as in
   `offline_seal_v1.rs`. Inside, as JSON: `key_hex` (32 fresh random bytes), `identity_wire`, and
   `sig_hex` over `"ghalbol_connect_v1/lan-knock" || challenge || key || called identity_wire`.

Anything else closes the connection. The handshake below then runs as
`Noise_XXpsk0_25519_ChaChaPoly_BLAKE2s` with `key` as the PSK, so that only the two of them can
take part in it. Bridge sessions, and dials to an address that an older app registered with coord,
have no knock and use the plain pattern.

---

## Transport handshake (Noise + identity proof)

Pattern: **`Noise_XX_25519_ChaChaPoly_BLAKE2s`** (`snow`), prologue bytes
`"ghalbol_connect_v1"`. Static X25519 keys are generated **for every handshake** — they are
transport keys, not identity. Identity binding happens with an explicit proof inside the
encrypted handshake payloads:

1. TCP connect. Initiator sends Noise XX message 1 (`-> e`).
2. Responder sends message 2 (`<- e, ee, s, es`) with encrypted payload = **identity proof**.
3. Initiator sends message 3 (`-> s, se`) with encrypted payload = **identity proof**.
4. Both sides verify the peer proof; on failure the connection is closed immediately. The
   initiator does so before message 3, and also stops there if someone other than the contact it
   called has answered.

**Identity proof** (JSON, inside the Noise payload):

```json
{
  "identity_wire": "<normalized contact identity wire>",
  "sig_hex": "<identity signature over sign bytes>",
  "transport_x25519_hex": "<X25519 public key for the inner layer of calls>",
  "slow": false
}
```

`slow` is true while calls of this device take Tor. Both sides then wait three times as long before
they give a silent connection up ([REACHABILITY_PLAN.md](REACHABILITY_PLAN.md)). Older apps leave it
out and ignore it.

`transport_x25519_hex` is new at every start of the app and never stored. Call signals, call media
and `ghalbol_msg_v1` payloads on the session are sealed with keys derived from it. Apps from before
this field leave it out. Nobody on the way can remove it, because the proof is inside the encrypted
payload of a handshake that only the proven identity can complete.

Sign bytes: `"ghalbol_connect_v1/proof" || noise_handshake_hash || x25519_static_public`.

`noise_handshake_hash` is the Noise transcript hash **before** the proof-carrying message
is written/read (msg2 for the responder proof, msg3 for the initiator proof). The verifier
uses that same pre-message hash plus `get_remote_static()` (the peer’s X25519 static).
Payload buffers must be truncated to the length returned by `snow` decrypt — trailing
zeros after the JSON proof are a parse error.

The signature uses the device identity key (secp256k1/ed25519/ecdsa-p256 — same
`identity_sign` scheme as `msg_v1`). This binds the Noise session statics to the contact
identity: a MITM cannot splice sessions, and the E2E rule (golden rule 7) holds — the
transport session key is rooted in both device identity keys.

After the handshake all traffic is Noise transport-mode ciphertext. Each mux frame (below) is
one Noise message; max Noise message size 65535 bytes bounds the mux payload chunking.

**Simultaneous dial:** on the local network both peers often dial each other at the same moment, and
both connections may complete. Both sides then keep the one dialed by the lexicographically larger
`identity_wire` (`is_duplicate` in `peer_session.rs`), in whatever order the two come up. A direct
connection older than 10 seconds gives way to any new one, because it may be dead unnoticed. A
brief overlap is harmless (frame handling is idempotent by `message_id`).

**Dial again:** a contact who is still announced on the local network but not connected is dialed
again after 3 seconds, then after twice as long each time, up to 2 minutes (`LanDials` in
`worker.rs`). A new address is dialed at once.

---

## Channel mux

Replaces yamux/native-stream. Fixed 8-byte header per frame, inside the Noise transport
ciphertext:

```text
+----------------+----------------+------------------------+
| channel u32 BE | length u32 BE  | payload (length bytes) |
+----------------+----------------+------------------------+
```

| Channel | Contents | Max payload |
|---|---|---|
| `0` | Messaging + signaling JSON frames (existing envelopes) | 1 MiB |
| `1` | Call audio (sealed media frames, `GHALBOL_CALL_NATIVE_V2.md`) | 256 KiB |
| `2` | Call video (sealed media frames, `GHALBOL_VIDEO_NATIVE_V1.md`) | 256 KiB |
| `3`–`15` | Reserved | — |
| `0xFFFFFFFF` | Keepalive ping/pong (empty payload = ping, 1 byte `0x01` = pong) | 1 B |

Payloads larger than one Noise message (65519 bytes of plaintext) are split across consecutive
Noise messages by the writer and reassembled by length before frame dispatch.

Keepalive: ping every **20 s** of write inactivity (every **500 ms** while pictures are sent, to
measure the path); peer answers pong; session closed after
**120 s** without any inbound bytes. These are product-controlled guardrail timers, not policy
timers (TRANSPORT.md "Event-driven async").

### Channel 0 — messaging and signaling

Channel 0 carries the **unchanged** envelopes:

- `ghalbol_msg_v1` (text, `ack_received`, `ack_read`) — `docs/GHALBOL_DM_MSG_V1.md`,
  including transport-KEM v2 sealing with the keys from the handshake proof.
- `ghalbol_call_v1` signaling — `docs/GHALBOL_VOICE_V1.md`.

The connect layer moves bytes; message-level E2E, signatures, ack policy, outbox, and
transcript merge stay where they are today (Rust core, transport-agnostic modules).

### Channels 1–2 — call media

Same sealed frame bytes as today (`derive_call_media_keys_from_transport` + per-frame
AES-GCM). The 64 KiB yamux-era `CALL_MEDIA_MAX_FRAME` cap is lifted to 256 KiB per mux frame;
engines may keep smaller frames for latency.

The caller's media pump starts on dial, before the coord bridge exists. Packets with no
session yet are dropped and the call stays up. Once a packet has been delivered, a missing
session is a gap: the pump keeps dropping for up to 1000 packets (20 s of voice) and resends the stream header on the next session. If the
session is still gone after that, the pump stops and the call ends locally
(`peer_session_lost`). Hangup is not sent — there is no session to carry it. Meanwhile one fixed
side (the one that sorts first, as for the media keys) asks for a new bridge and the other accepts
it, so that the call goes on and can set up its next direct path.

Order of paths for media, checked again for as long as the call lasts (`call_direct.rs`): direct
IPv6, direct IPv4 (local network, or through routers with the coord
[address service](COORDINATION_SERVER.md#address-service-udp)), then UDP through the coord server
([relay](COORDINATION_SERVER.md#bridged-media-over-udp)), then the connect session, which is
the bridge on WAN. The server carries media only until a direct path is up, or while there is none.
A direct path is tried only when [both sides may show their address](TRANSPORT.md#who-may-see-this-devices-address);
otherwise the call stays on the server.

The relayed path is the same QUIC connection as a direct one, with its own certificates and probe
keys, on its own socket. Its offer (`relay_v1` in the `ice` signal) names no address, addresses
in the peer's offer are ignored, and the socket talks only to the server that the bridge is connected
to, so neither side can learn the other's address. It starts at once where a direct path is not allowed,
otherwise after 3 seconds without one. It joins again every 3 seconds, and every half second
while nothing arrives, so a new network address is followed without a new connection. A place ends with its bridge:
when nothing arrives and there is a new bridge, the next attempt starts at once. When the bridge
itself goes through Tor, the relay is not used.

Where a path loses packets and its round trip is 150 ms or more, every picture is sent two to four times,
70 ms apart (`NEXT_COPY_AFTER`), because a resend after a loss would come too late to be shown. How often, and
whether a smaller picture helps more, is decided from what the path does: see
[Congestion control](GHALBOL_VIDEO_NATIVE_V1.md#congestion-control--adaptive-quality). All copies together stay below
the server's limit for one call.

Voice packets also carry copies of earlier ones. On a good path that is the packet before. Where groups of packets
or many single ones get lost, the copies are up to 120 ms older (`voice_copies`), because packets that leave together
also get lost together.

A call's connection does not use the usual congestion control of QUIC (`call_pace.rs`). That one sends a large
picture almost in one go on a long way, more than a slow line on the way keeps waiting, or sends less for several
round trips after a loss. Here the packets are spread out at 1.5 to 4 times the speed of the video, and the video
quality decides the amount. Files keep QUIC's BBR.

Where the system has no IPv6, the call socket is an IPv4 one and direct IPv4 still works.

Each side makes a new certificate for every attempt and names its fingerprint in the `ice` signal,
which is signed with the identity key and sent inside the Noise session. The direct connection (TLS
1.3) comes up only when **both** sides show exactly that certificate. Versions without this stay on
the connect session.

A call also ends when the other side goes away without a hangup:

- The direct path closes with "call ended" as soon as the peer hangs up. That ends the call at
  once (`remote_hangup`), without waiting for the hangup signal through the server.
- No voice packet for 15 seconds after some had arrived, or none at all for 30 seconds after the
  answer (`peer_session_lost`): the peer's app or
  network is gone. Muted peers still send packets, and a lost network has time to come back. The call screen says
  "Connecting" after 2 seconds. A direct path that is silent for 1.5 seconds is set aside: media goes
  through the server until it works again. Silent means that the peer confirms nothing of what we send. Packets that
  arrive prove nothing: back in the peer's Wi-Fi, they still come over the mobile network for a while,
  and ours already get lost.
- Our own audio session stopped without being asked to, or the sound device did not start
  (`media_failed`). A hangup is sent and the
  call ends here too, so neither side stays on the call screen.

A network change during a call (`run_connect_upkeep`, `call_direct::receive`):

- When this device has other addresses than while the path last worked, and the path has been silent for 3 seconds on the
  connecting side (it may move by itself, QUIC migration) or 1.5 seconds on the other, the attempt ends and the next one
  starts at once. The peer joins it as soon as the new offer arrives.
- The lookup of our servers' names may hang for 5 seconds and more right after the change, although the new network
  works. After half a second the addresses that the same run found before are used (`coord_dial::look_up`,
  TRANSPORT.md "Caching policy").
- After 3 seconds in which nothing arrived, the call's session is closed although it still looks
  open: nothing reports that its TCP connection went with the old network. A new one is asked for
  at once. It has 6 seconds to bring the voice back before it is replaced as well.
- A connection on which the peer's system confirms nothing for 4 seconds is closed (Linux and
  Android). If a call still rings then, its invitation is sent again over a new path: the first one
  may have gone into a network the peer has left. A peer that has it already ignores the second.
- An invitation also goes out again when another connection has taken the place of the one it was
  sent on. The same holds for a hangup or a refusal for 10 seconds.
- For 10 seconds after an invitation, a hangup or a refusal, its sender asks twice a second whether
  the peer is still there, with the empty keep-alive that every version answers. After 3 seconds
  without an answer it closes the connection, and the signal goes out again as above. The peer's system can confirm
  an invitation that its app never reads, and then the 4 seconds alone find nothing.
- The same question goes to every connected peer when this device changes networks, and to a peer
  that asks for a connection through the server although one still looks open here.
  For the peer of a running call the limit is shorter then: half a second plus three times the slowest
  of the latest answers, but at least 1 and at most 3 seconds, and 3 seconds if no answer has come
  yet. The connection stays open as long as anything arrives. It also counts as no answer when a
  packet of up to 4 KB cannot be written for that long, because the question then waits behind it.
- Either device of a running call may ask the server for the new bridge. The one with the smaller key
  asks at once. The other one does so within 10 seconds of a change of its own network, and otherwise
  after 2 seconds without a session. A bridge offered for the running call replaces a session that
  still looks open, because the peer asks only when its own end is gone.
- When both ask at the same moment, the bridge of the larger key stays. The larger one does not join
  the other bridge while its own comes up, and turns it down in the first 2 seconds of the new
  session. In the first 4 seconds an offer does not replace a session; the peer is asked whether it
  is still there instead. The relay follows the bridge that carries the session. Older apps ask only
  as the smaller key, and join an offered bridge once their own session has ended.
- During a call, a request to coord without an answer after 1.2 seconds goes out again on a new
  connection, three times at most, and the first answer counts (`CoordHttpClient::ask_in_call`): the
  change may silence a connection that was only just made. While the call has no session, offers are
  asked for again and again instead of with one open question. A bridge that was coming up at the
  moment of the change is given up 1.5 seconds later.
- The relay is told the new address at once, and packets to it leave from whatever address the
  device has now. A new bridge replaces the path through the relay without waiting for silence.
- When the pictures move to a new session, the sender forgets the ones that were still on the way
  and begins with a complete picture (`VideoControls::new_session`).
- An invitation, a hangup or a refusal that finds no connection opens one, and only one at a time
  for each contact: two would replace each other's session. If that fails, it is tried again about
  every 2 seconds for as long as a call may ring. Without the hangup the peer would ring on.
- The direct path follows the connecting side to a new address by itself. The other side starts a
  new attempt after 1.5 seconds of silence when its addresses are no longer those it had while
  packets still arrived, and so does the connecting side after 3 seconds.

---

## WAN call bridge (coord bridge)

The coord server pairs two **outbound** client connections and pipes opaque bytes. No Multiaddr.

### Pairing flow

1. Caller: `POST /v1/bridge/request` `{ "peer_identity_wire": "...", "call_id": "..." }`,
   signed with the device identity (same auth model as delivery/coord presence).
   Response: `{ "bridge_id": "...", "token": "...", "connect_url": "wss://coord…/v1/bridge/connect" }`.
2. Coord notifies the callee (delivery WS push or coord presence poll) with the same
   `bridge_id` + a callee token.
3. Both peers open **outbound** `GET /v1/bridge/connect?bridge_id=…&token=…` upgraded to a
   WebSocket (binary frames), or plain TCP on the dedicated bridge port with a one-line token
   preamble.
4. Coord pairs the two sockets and forwards bytes bidirectionally until hangup, TTL, or byte
   budget.
5. Inside the bridged byte stream the peers run the exact **same Noise XX handshake + channel
   mux** as LAN — the bridge sees only ciphertext. **Caller = Noise initiator, callee =
   Noise responder** (both WSS dials are outbound to coord; Noise roles stay asymmetric).
   Coord **buffers** early binary frames until both sides are connected so Noise message 1
   is not dropped if the initiator dials first.

### Limits (product-controlled)

| Parameter | Default | Env |
|---|---|---|
| Session max duration | 4 h | `GHALBOL_BRIDGE_MAX_SECS` |
| Unpaired pending TTL | 90 s | `GHALBOL_BRIDGE_PENDING_SECS` |
| Max relayed bytes | unlimited (`0`) | `GHALBOL_BRIDGE_MAX_BYTES` |
| Max concurrent bridges per identity | 4 (8 on the live server) | `GHALBOL_BRIDGE_MAX_PER_PEER` |
| Idle timeout | 120 s (keepalive above) | `GHALBOL_BRIDGE_IDLE_SECS` |

A new `POST /v1/bridge/request` for the same caller→callee (or same `call_id`) **replaces**
prior unpaired pending entries so retries after a failed WSS connect are not blocked by
`bridge limit per identity`.

### Media over the bridge

Everything in a bridged call shares one ordered byte stream, so whatever is queued in front of a
packet delays it. The rules, for any device and network:

- **Queue where it can be sorted.** The app keeps the socket's own buffers small (a 4 KB pipe to
  the WebSocket, `TCP_NODELAY`, and `TCP_NOTSENT_LOWAT` on Linux and Android) and holds packets in
  the session's outbox (`peer_session.rs`). Signals leave first, then voice, then pictures and files.
  Voice older than 400 ms is dropped.
- **Skip pictures before encoding, not after.** When pictures have waited 100 ms for the socket, the
  camera's next ones are not encoded (`call_video/backlog.rs`).
- **Small pieces.** Pictures are cut into 4 KB pieces, so that voice never waits long behind one.
- **Know the path.** Pings give the round trip without a queue, also on long routes. See
  [Congestion control](GHALBOL_VIDEO_NATIVE_V1.md#congestion-control--adaptive-quality).

What this cannot change: one lost packet holds up everything behind it for a round trip. Media
therefore moves to UDP through the server where both sides and the server can do that.

---

## Calls vs text (critical)

| Path | Role |
|---|---|
| Delivery (text) | **Product chat path** whenever `GHALBOL_DELIVERY_URL` is set. Offline-capable mailbox. |
| Native connect (calls) | Voice/video + call signaling. LAN direct when possible; coord bridge on WAN. |

Concretely:

1. `send_text` uploads to delivery when the URL is set — native connect does not own chat text.
2. The delivery WebSocket worker keeps running on Wi‑Fi/LAN; mDNS discovery does not stop it.
3. mDNS `ServiceRemoved` closes only the LAN call socket; delivery + bridge are untouched.
4. A peer going offline mid-chat never strands the last messages on the sender's device — they sit in the mailbox.

---

## Non-goals

- DHT / gossip / mesh discovery — product WAN discovery is coord (+ delivery for text).
- WAN calls without a server — CGNAT reality; the bridge is the call-reachability
  equivalent of the delivery server for media.
- WebRTC/ICE — only reconsidered if quinn datagrams prove insufficient for media.
- Disk caching of ports, bridge tokens, or discovery results — live lookup only.
