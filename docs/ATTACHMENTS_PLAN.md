# Attachments (1:1) — product + implementation plan

**Status:** small files ride the same sealed rail as voice/text. Large files (above about 2 MB, `attach_v1::is_large`) go from device to device — § Large files.
**Our servers never store a large file.** The mailbox holds only its offer; the bridge passes at most 50 MB per file on, encrypted, without keeping it.

---

## Goal

User A shares a **file** with user B in 1:1 chat:

1. A encrypts the file **to B’s identity** (same offline/delivery seal as text and voice).
2. For normal sizes, A puts the file inside the sealed DM/delivery inner (`file_b64`).
3. B decrypts offline, writes a local copy, and acks like any other DM.
4. A large file stays on A's device; B's device gets it from there when both are online.

**Not in scope:** storing large files on our servers ([dropped](PREMIUM_SERVICES.md)), group shares.

---

## Architecture (aligned with DESIGN.md)

| Rule | Choice |
|------|--------|
| **E2E for WAN content** | Full file in sealed delivery envelope — same as voice notes. |
| **P2P only where product allows** | Voice/video **calls**. Text and normal attachments use delivery. |
| **Direct first** | Large files use the paths of calls: IPv6, IPv4, then the bridge. The bridge never stores them. |
| **Recipient authority** | Delivery/read ticks from B; optional `attachment_complete` for LAN mux. |
| **Rust owns policy** | Pack, seal, upload, persist, size caps — Makepad is picker + bubble. |

```text
WAN (delivery URL set):
  A: pack AttachmentInner → seal → delivery upload
  B: open envelope → write downloads/ → transcript local_path set (no download tap)

LAN (peer on native connect):
  Same sealed DM inner up to 20 KiB; above that see § Small files ahead of the mailbox
  Oversized only: stage ciphertext + attach mux fetch on CHANNEL_ATTACH
```

---

## Control / data plane

### Mailbox inner (`attachment_version: 2`)

```json
{
  "attachment_version": 2,
  "file_name": "report.pdf",
  "mime_type": "application/pdf",
  "size_plaintext": 123456,
  "sha256_plaintext": "<hex>",
  "file_b64": "<plaintext file bytes>"
}
```

- Sealed to recipient identity for **delivery** (same as text/voice notes). Cap: `ATTACH_MAX_SEALED_INNER_BYTES` = **3 MB** sealed inner.
- `caption`, when the sender wrote something below the file: [GHALBOL_DM_MSG_V1.md](GHALBOL_DM_MSG_V1.md) § Attachments. The transcript row keeps it as `caption` (`text` stays the line with the file's name). Chat list, notices and quotes show it instead of the name; it comes back with old messages and is erased with the message.
- Wire kind remains `attachment_offer` for transcript/`msg_kind` compatibility.

### Large files

Code: `ghalbol_core/src/file_transfer/`.

1. **Offer.** The mailbox inner above without `file_b64`, with `"direct": true` and a `text` for versions that do not know offers. It is signed like any other file, so the hash, name and size are proven. An offered photo also carries `small_b64`, a JPEG of at most 400 KB without camera data; the chat shows it until the photo itself is there.
2. **Way.** `hub.rs` opens a connect session (LAN or bridge) and, for a contact who may see our address (`address_privacy`), looks for a direct QUIC path on it like a call does (`call_direct`). Strangers and "Hide my address" stay on the bridge. Above `SERVER_MAX_BYTES` (50 MB) the bridge is not used; the chat says that there is no direct way.
3. **Exchange.** B asks for pieces of 32 KiB from the point it has reached (`Want`), A sends them, B confirms. Messages on `CHANNEL_ATTACH` or the QUIC stream: `0xF1 ‖ kind ‖ key16 ‖ body` (`wire.rs`); everything else on that channel is the JSON of the LAN mux.
4. **Pace.** The pieces under way follow the delay (`pace.rs`), so that a call on the same line is not held up. During a call nothing goes through the bridge. At most 24 pieces are under way there, because it closes a leg whose queue of 64 frames is full.
5. **Breaks.** Unfinished transfers are kept in the sealed document `file-transfers`, what has arrived in an encrypted piece file. Both go on after a restart, a lost connection or a change of network. B checks the hash of the whole file before the chat shows it as there.
6. **Who starts it.** From a known contact a file starts by itself; from anyone else after a tap. Either side can pause, continue and cancel. What the sender cancels is over for both and what had arrived is removed; what the receiver cancels is removed there and can be fetched again from the start while the sender still has it. A blocked person can neither offer nor send nor fetch a file, on any path, and what is running stops with the block; to them it looks as if this device were offline. Deleting the message, on either device, ends the transfer and removes what has arrived.
7. **In the background (Android).** `GhalbolOnlineService` keeps the process, not the processor or the Wi-Fi radio. While pieces move, and for a minute after, the app holds both awake (`android_network::Awake::for_files`). A file that only waits holds nothing.

### Small files ahead of the mailbox

Code: `ghalbol_core/src/file_transfer/small.rs`.

The mailbox may be slow. When the two devices are connected at the moment a small file is sent, it goes directly first:

1. **When.** Both are contacts, a connect session or a direct path for files is up (during a call, during or shortly after a large file), and there is a direct path or the same network within 10 seconds. Never through the bridge. No connection is opened for it.
2. **What.** A sends `Small`: the message sealed and signed as for the mailbox, but without `file_b64`, and the size. B asks for the pieces like for a large file, checks sender, signature and hash, and saves it. An older version does not answer.
3. **Once.** Both copies have the same message id. The one that comes second changes nothing, also after the message was deleted (`delivery_runtime::keep_attachment`).
4. **Mailbox.** The upload waits up to 5 seconds for B to ask and then up to 30 for B to confirm that the file is saved and in the chat. After that only the message without the file is uploaded, so that the server can pass on that it was read. In every other case (no answer, a broken way, too slow) the mailbox gets the whole file. Until one of the two has happened the message is `pending`, so a restart sends the whole file.

On the same network, text, voice notes and files up to 20 KiB go as one frame on channel 0 instead. A frame above `MAX_MUX_PAYLOAD` is refused, because it would end the session.

### LAN mux (without a delivery server, or from older versions)

Protocol `/ghalbol/attach/1.0.0` on native connect `CHANNEL_ATTACH`:

- Offer JSON carries `blob_id`, `content_key_b64`, hashes, TTL — **no** `file_b64`.
- Recipient taps Download → `host::fetch_attachment` → chunks over LAN session.
- Max plaintext **100 MB** (`MAX_FILE_SIZE_BYTES`).
- Requires a live **LAN** connect session — never coord bridge for bytes.

### `host::fetch_attachment`

Starts the fetch and returns immediately. The transfer continues in the node. Returns:

| Result | Meaning |
|--------|---------|
| `{ ok, local_path }` | Done inside start grace |
| `{ ok, downloading: true }` | LAN mux transfer in progress |
| `{ error }` | No offer / expired / no LAN session |

---

## Makepad

- Inbound mailbox attachments arrive with `local_path` already set → show **Downloaded**.
- Download button only when `local_path` empty (transfer still in progress).
- Send → `host::send_attachment` with the caption (Rust chooses mailbox vs LAN stream).

### Page before sending

Code: `apps/ghalbol/src/app_send_files.rs`, `send_files_view`.

- The picker lets the person choose several photos and files. All of them go to this page first: the picture large (a file as a sign with its name), a row of small ones to choose from (or swipe), `+` for more, the bin for the one on screen, and below it the caption. **Each has its own caption.** They are sent one after the other, so that they arrive in that order.
- Android gives access to a picked file only for now, so `host::keep_picked_file` first copies it, encrypted, to `attach/outgoing/`, off the UI thread. Send waits until all are kept. What is taken out, or left behind when the page closes, is removed again (`host::drop_picked_file`).
- Files that another app shares can go to several people at once; the names stand at the top. The first one gets the kept file, the others a copy each (`host::send_attachment_to`), as with Forward.
- A photo taken in the chat (`ghalbol_core::photo_camera`) comes to this page as well. It is written straight to `attach/outgoing/`, encrypted, never to the gallery, and carries no place, time or device name. The screen shows a small copy of the camera's pictures; the photo is the next whole one after the press, upright and not mirrored. Upright goes by how the phone is held (`android_held.rs`, the position sensor, read only while the page is open), so it is right with Android's automatic rotation switched off as well. It is a JPEG that normally fits into the mailbox.
- On Android the system can close the window while its picker is in front. The new window opens the same chat with the page as it was, and adds what was chosen (`take_picked_files`). If it asks for the password by then, the page is gone, but the chosen files wait and appear after unlocking. They never go to another chat or account, and nothing is sent without a tap.
- The page closes with Back, when another chat opens, and on lock and log out. An incoming call covers it; after the call it is there again.

### Forward

`host::forward_message` sends a photo or file on to other contacts, with its caption. A file in our own encrypted store is copied for each of them to `attach/outgoing/`, piece by piece and encrypted; a file elsewhere on the device is sent from where it is. A file that has not arrived cannot be forwarded.

---

## Ownership

| Concern | Owner |
|---------|--------|
| Pack / size reject / seal / upload | **Rust** `attach_v1`, `delivery_*`, `msg_v1`, `p2p_runtime` |
| Transcript + `local_path` | **Rust** `dm_event_handler` / `dm_transcript_store` |
| LAN mux serve/fetch | **Rust** `attach_v1` + `connect/frames` |
| Picker / bubble / download UI | **Makepad** |

---

## Explicit non-goals

- Uploading attachment bytes to **coord**.
- Do not invent a second attachment transfer path over coord for bytes.
- Putting large files into the mailbox, or on any other server of ours. They go straight between two devices that are online together.

---

## References

- Product split: [DESIGN.md](DESIGN.md) § Goals
- Wire: [GHALBOL_DM_MSG_V1.md](GHALBOL_DM_MSG_V1.md) § Attachments
- Delivery: [GHALBOL_DELIVERY.md](GHALBOL_DELIVERY.md)
- Voice (same mailbox pattern): [VOICE_MESSAGES_PLAN.md](VOICE_MESSAGES_PLAN.md)
