# Voice messages — implementation plan

**Status:** Implemented in Rust and Makepad; continue using this doc for limits and follow-up testing.

**Depends on:** [DESIGN.md](DESIGN.md), [GHALBOL_DM_MSG_V1.md](GHALBOL_DM_MSG_V1.md), [AGENTS.md](../AGENTS.md) (golden rules 1, 7).

**Related:** [ATTACHMENTS_PLAN.md](ATTACHMENTS_PLAN.md) — same E2E mailbox rail for normal-sized files; LAN mux only for oversized local transfers.

---

## Product goal

WhatsApp-style **voice notes** in 1:1 chat:

- User **records** a short clip in the composer.
- Clip is sent as **one DM message** (same path as text).
- Recipient sees a **voice bubble** (duration, play/pause).
- **Delivery and read ticks** use the same recipient-authority ack model as text.

**Not in scope:** live voice calls ([GHALBOL_VOICE_V1.md](GHALBOL_VOICE_V1.md), [GHALBOL_CALL_NATIVE_V2.md](GHALBOL_CALL_NATIVE_V2.md)) — those use call signaling + `/ghalbol/call/1.0.0` streaming media keys, not DM envelopes.

---

## Design principles

| Rule | Detail |
|------|--------|
| **Same rail as text** | One sealed envelope on the **delivery mailbox** (`delivery_msg_v1`, `delivery_send_voice_dm`); recipient acks drive ticks; transcript patch on poll. The native-connect `/ghalbol/msg/1.0.0` frame below is only the LAN mirror / no-delivery-URL path. |
| **Full payload in one send** | Entire encoded audio inside the sealed inner JSON — no chunking, no sender-served download link (v1). |
| **Same E2E as text** | Inner JSON → `seal_to_identity_public` → `ciphertext_hex` → signed envelope. **Not** call media keys. |
| **Rust owns behaviour** | Record policy, Opus encode/decode, send/retry, decrypt, transcript. Makepad calls `ghalbol_core::host`. |
| **Truthful ticks** | Makepad never promotes delivery/read; native transcript + poll only ([DESIGN.md](DESIGN.md)). |

---

## Limits (v1)

| Limit | Value | Rationale |
|-------|-------|-----------|
| **Max duration** | **120 seconds (2 min)** | Product minimum; WhatsApp in-chat notes have no short cap, but 2 min is comfortable for users and wire size. |
| **Max frame size** | **≤ 3 MB** sealed envelope body budget (hard stop before send) | DM `read_frame` rejects **> 4 MB** (`frames.rs`); leave headroom for JSON + hex overhead. |
| **Codec** | **Opus**, mono, voice-optimized bitrate | Reuse Opus expertise from `call_media/`; ~16–24 kbps target → ~240–360 KB audio for 2 min, well under cap. |
| **Channels** | 1:1 DM only | Same as current chat. |

Enforce **both** max duration (UI + native) and max encoded bytes (native reject before seal).

---

## Wire format

### Envelope (unchanged shell)

Product path: a `delivery_msg_v1` envelope, same shell as text ([GHALBOL_DELIVERY_WIRE_V1.md](GHALBOL_DELIVERY_WIRE_V1.md)). LAN mirror: the `ghalbol_msg_v1` envelope with `MsgKind::Voice` in `msg_v1.rs` (wire: `"voice"`):

| Field | Voice message |
|-------|----------------|
| `kind` | `voice` |
| `id` | Opaque message id (acks use this as `ref_id`) |
| `ciphertext_hex` | Sealed inner JSON (below) |
| `signature_hex` | secp256k1 over canonical envelope |

### Inner JSON (plaintext before seal)

```json
{
  "codec": "opus",
  "duration_ms": 45000,
  "sample_rate_hz": 48000,
  "channels": 1,
  "audio_b64": "<base64-encoded Opus payload>"
}
```

- **`audio_b64`** — full recording, one blob (v1).
- **`duration_ms`** — for UI waveform/duration label; also stored on transcript row.
- Version inner schema with a `"voice_msg_version": 1` field if future codecs are added.

### Encryption (same as text)

**Delivery mailbox (product path, `delivery_msg_v1.rs`):**

1. `serde_json` inner bytes  
2. Seal to the recipient identity with `offline_seal_v1::seal_to_identity_public` (ephemeral ECDH + AES-256-GCM; secp256k1 / ed25519 / ecdsa-p256) — see [MULTI_ALGO.md](MULTI_ALGO.md) § Implementation status.  
3. Hex-encode → `ciphertext_hex`  
4. Sign the envelope with the sender device key  

**Native connect (LAN mirror / no delivery URL):** same inner JSON sealed with transport KEM v2 (`DM_CIPHER_TRANSPORT_V2`) after `TransportKemHello` (`transport_kem_v1.rs`, `msg_v1.rs`).

Decrypt: verify signature → open the seal → parse inner JSON → decode Opus → play.

**Do not** use `derive_call_media_keys_from_transport` for voice notes — that is for live call media substreams only.

---

## Delivery, read, and transcript

Mirror text ([GHALBOL_DM_MSG_V1.md](GHALBOL_DM_MSG_V1.md), [DESIGN.md](DESIGN.md)):

| Concern | Voice (same as text) |
|---------|----------------------|
| Inbound delivery | Always `ack_received` with `received_at_ms` |
| Inbound read | `ack_read` only when read gate open (`may_send_in_room_read_ack`) |
| Outbound ticks | `pending` → `delivered` → `read` → `played` (played = voice heard to end; same blue tick as read) |
| Outbox | Retry whole message until `ack_received` or `ack_read`; dedupe by `message_id` |
| Leave backlog | Same `chat_room_exit_at_ms` / `dispatch_read_ack_pass` rules |

### Transcript row extensions

Extend `StoredChatLine` / poll JSON (Rust-owned):

| Field | Purpose |
|-------|---------|
| `msg_kind` | `"voice"` (or derive from envelope kind) |
| `duration_ms` | UI label |
| `audio_path` or `audio_ref` | Local file path after decrypt (per-device; not re-sent on wire) |

Hub preview: e.g. `"Voice message"` or `"🎤 0:45"` via `contacts_v1` preview helper (Rust).

---

## Layer ownership

| Concern | Owner | Notes |
|---------|--------|-------|
| Opus encode/decode | **Rust** (`ghalbol`) | New small module or reuse `call_media/codec.rs` traits without call session keys |
| Build/seal/send envelope | **Rust** `msg_v1.rs`, `outbound.rs`, outbox | Parallel to `build_text_envelope` |
| Inbound verify/open/decode | **Rust** `frames.rs`, `dm_event_handler.rs` | Treat `voice` like `text` for ack gating |
| Transcript append/patch | **Rust** `dm_transcript_store.rs` | Chronological insert (existing) |
| Record UI and play | **Makepad** | Composer: `host::voice_note_toggle` / `host::send_voice_note`; playback: `host::play_voice_note(peer, message_id, path)` (or `play_voice_file` without played receipt) |
| Ticks display | **Makepad** | Read `delivery` from native transcript only |

**Makepad must not:** send acks, own outbox, invent ticks, or re-implement seal/open.

---

## Makepad UX (v1)

- **Hold-to-record** on the composer mic: press starts (`host::voice_note_toggle`), release on the mic stops and sends (`host::send_voice_note`), slide/release off the mic cancels (`host::voice_note_cancel`). The composer stays visible while holding so FingerUp still hits the mic.
- **Listen before sending**: a slide up to the lock, or a short tap, records on without the finger; Stop keeps the note in memory, `host::play_voice_draft` plays it (no file, no played receipt), Send or Discard ends it. See `MAKEPAD_UI.md`.
- **Timer** visible (`mm:ss · release to send` while holding); hard stop at **2:00**.
- Outbound bubble: duration + sending spinner → ticks when native says so.
- Both bubbles: play/pause, a bar to drag along, and the speed (`voice_bar.rs`, `host::voice_play_place`, `voice_play_seek`, `voice_speed_next`). 1.5× and 2× keep the pitch of the voice: `voice_player.rs` puts overlapping pieces closer together (WSOLA) instead of playing the samples faster.
- **Loudness:** Android gives a recording app the bare microphone, without the gain of calls. `voice_level.rs` raises a note that is too quiet to about -18 dBFS (24 dB at most, peaks held below -1 dBFS) when it is played, never when it is recorded: old notes become loud enough too, and none is raised twice. Notes play as media: on the loudspeaker, or on connected headphones.
- **Loudspeaker** (`voice_output.rs`): Android sends every sound to the ear while any app has the phone in call mode, also when that app forgot to leave it. When nobody uses the microphone it is no call, and the note is sent to the loudspeaker by name (`note_track.rs`, Java's `AudioTrack`: Android closes an AAudio stream there again and again). In a real call it stays with the call's sound until the person chooses, because the other person would hear it from the loudspeaker. When the way of the sound changes during a note, such as at the end of a call, the note goes on with a new stream; after headphones are pulled out it pauses.
- **Ear or loudspeaker:** while a note plays on a phone with an earpiece, a button in its bar moves it to the ear and back (`host::voice_play_switch_ear`). It goes on from where it is. The choice holds for the open chat; in another chat notes are loud again. At the ear the screen goes dark, as in calls. With headphones there is no button.
- **Read receipts:** same as text — room open + read gate.
- **Played receipts:** `ack_played` / `inbox.played` when inbound voice **finishes playing** (natural end only); no room gate; sender tick upgrades to `played` (blue double-check).

---

## Native / poll events

Extend `dm_message` poll events:

```json
{
  "kind": "dm_message",
  "msg_kind": "voice",
  "id": "...",
  "duration_ms": 45000,
  "from": "...",
  "stores_updated": true
}
```

Do **not** put raw `audio_b64` in poll events — UI loads from transcript store / local audio file after native persists. On `voice` events, Makepad reloads the open transcript the same way as for text.

---

## Shipping

Voice notes are Opus, mono, 48 kHz, at most 120 seconds. The sealed inner stays within 3 MB. Audio is kept encrypted on the device (`local_media`), known by the path `voice/{message id}.opus`. Hold-to-record drives `host::voice_note_toggle` / `host::send_voice_note` / `host::voice_note_cancel`. Playback calls `host::play_voice_note` so played receipts fire on natural complete. Acks match text plus played. A two-device soak (Android and Linux, LAN and WAN) still belongs on real hardware.

---

## Testing checklist

| Case | Expect |
|------|--------|
| 5 s voice, room open | `ack_received` + `ack_read`; blue tick on sender after poll |
| 120 s voice | Sends one frame; under size cap |
| 121 s / oversize encode | Native reject before send; user-visible error |
| Recipient offline | Outbox retry; delivers on `chat_ready` without opening room |
| Duplicate resend | One bubble; monotonic ticks |
| WAN handover mid-send | Outbox eventually drains (existing transport) |

---

## Anti-patterns (do not ship)

- Sending voice on `/ghalbol/call/1.0.0` or call media keys.
- Chunked multi-frame voice in v1 (adds complexity; use attachments plan for large files).
- Plaintext audio in envelope or poll JSON.
- Makepad-side ack or tick promotion.
- gzip on inner JSON for v1 (Opus already compresses audio; text-style seal is enough).
- Separate transcript store or LAN/WAN message stores for voice.

---

## Settled

1. **Sample rate:** 48 kHz, same as calls.
2. **Bubble:** play, a plain bar to drag along, duration and speed. No waveform strip.
3. **Storage:** decrypted Opus on disk, metadata in the transcript.

---

## References

- Text wire: [GHALBOL_DM_MSG_V1.md](GHALBOL_DM_MSG_V1.md)
- Calls (out of scope): [GHALBOL_CALL_NATIVE_V2.md](GHALBOL_CALL_NATIVE_V2.md)
- Frame path: `ghalbol_core/src/connect/frames.rs`
- Seal: `ghalbol_core/src/transport_kem_v1.rs`, `ghalbol_core/src/msg_v1.rs`
