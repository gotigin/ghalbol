# GhalBol calls — signaling (`ghalbol_call_v1`)

**Status:** Signaling implemented in Rust (`call_sig_v1.rs`, `call_state.rs`). **Voice and video media** run in Rust over native connect substreams — see [GHALBOL_CALL_NATIVE_V2.md](GHALBOL_CALL_NATIVE_V2.md) (voice) and [GHALBOL_VIDEO_NATIVE_V1.md](GHALBOL_VIDEO_NATIVE_V1.md) (video).

Read [DESIGN.md](DESIGN.md) and [AGENTS.md](../AGENTS.md): **Rust owns signaling and media**. Makepad is the call screen and permissions. It calls `ghalbol_core::host`.

---

## Product model

| Rule | Detail |
|------|--------|
| **One call type** | No separate “voice call” vs “video call” buttons. Tap **Call** → audio call. |
| **Default media** | Audio only (`media: "audio"` on invite). |
| **Video** | In-call **Video** toggle → `video_on` / `video_off` native signals; starts/stops `/ghalbol/call-video/1.0.0`. |
| **Signaling transport** | Same native connect DM stream as chat (`ghalbol_call_v1` frames). |
| **Media transport** | `/ghalbol/call/1.0.0` (voice) and `/ghalbol/call-video/1.0.0` (video) on the existing peer connection. |
| **Media encryption** | Identity-bound AES-GCM per frame (`call_media_key.rs` + `MediaCrypto`); native connect Noise on the wire. |

---

## Signaling kinds (`call_sig_v1`)

| Wire name | When |
|-----------|------|
| `invite` | Outbound ring; payload `{ "media": "audio" }` (or `"audio_video"`). May include `voice_engine` / `video_engine` capability tags. |
| `ringing` | Callee → caller, once the callee has taken the invite in and rings; again for a repeated invite while it rings (once answered, a repeated invite gets `accept` again: the first one may have been lost). Payload `{ "in_call": true }` when the callee is in a call with somebody else. 1.1.0 and 1.1.1 neither send nor know it: they ignore it, and a call to them stays at "Calling…". |
| `accept` | Callee accepts; may echo engine tags. |
| `reject` | Decline. |
| `hangup` | End call. |
| `video_on` | Start native video substream + camera; payload negotiates `{w,h,fps,codec}` caps (peer takes the min edge; shipping codec `h264`). The receiver opens a **receive-only** session: its camera device stays closed until its own user turns the camera on or answers a video invite (`spawn_gated_camera`). Android frames are rotated upright before encoding, so a portrait phone sends 480×640. |
| `video_off` | Stop camera + tear down video substream; voice continues. |
| `key_request` | RX → TX: force an immediate video keyframe (after loss / late join). |

All envelopes use `ghalbol.share = ghalbol_call_v1`, `ref_id` = `call_id`, encrypted inner JSON, secp256k1 signature (see `ghalbol_core/src/call_sig_v1.rs`).

---

## Call phases (Rust `call_state`)

| Phase | Meaning |
|-------|---------|
| `idle` | No call with this contact. |
| `outgoing_ringing` | We sent `invite`. |
| `incoming_ringing` | Peer sent `invite`. |
| `connected` | Accepted; native media may still be starting. |

A ring ends after 45 seconds without an answer (`end_unanswered_calls`, checked every second even
while the screen is off). The caller's microphone, camera and sound stop at that moment, the call
is written to the chat, and the caller sends `hangup`.

The chat's line about a call counts from the answer to the end (`call_state::call_facts`), as does
the clock on the call screen; ringing is not counted. A call nobody answered has no length: the
caller reads "no answer", "declined" or "cancelled", the person called reads "Missed" or "declined".
The line stands on the caller's side of the chat: on the right when we called, on the left when they did.

### Missed while away

`invite` and `hangup` wait only in the caller's memory. When the other device was off or offline for the whole
call, the caller's app leaves a note in the mailbox, and the other app shows an ordinary missed call once it is back.

- **When**: a call we made that ended with no answer, by our own hangup, or because no sound could be started, while
  the dial was still `Connecting` or `Sent`. A device that said `ringing` writes its own line, so there is no
  note, and none after an answered or declined call.
- **How it waits**: our own line about the call is stored with `delivery` `pending`. The outbox
  (`delivery_outbox_upkeep`) sends the note and sets it to `read`, also after a restart of the app or once we are back
  online ourselves. These lines show no ticks. A blocked contact gets no note.
- **What it says**: who called, voice or video, and when the caller gave up. It is signed and sealed like a message and
  waits at most 30 days from the call. The mailbox server sees one more sealed message, not that it is a call. Format:
  [GHALBOL_DM_MSG_V1.md](GHALBOL_DM_MSG_V1.md) § Missed calls.
- **At the other end** (`dm_event_handler::persist_missed_call`): the line has the time of the call, the chat
  counts it as unread, and the missed call notification comes. The line's id is `call-<call_id>`, so a
  late `invite` or `hangup` and the note make one missed call, not two. A call that is ringing here, was answered or was
  ours is left alone. Notes from blocked people are dropped. Muted chats: as with every missed call.

Code: `call_history.rs`; tried with two apps by `scripts/dev-two-window-proof.sh --call unanswered`.

### What the caller hears and reads (`call_dial.rs`)

The caller is never left with silence between **Call** and the answer.

| Stage | Reached when | Call screen | Sound |
|-------|--------------|-------------|-------|
| `Connecting` | The invite is made | "Connecting" and moving dots | Two soft, short notes every 1.5 s |
| `Sent` | The invite has left this device | "Calling" and moving dots | The same soft notes |
| `Ringing` | The other device sent `ringing` | "Ringing" and moving dots | A double ring every 3 s |
| `InOtherCall` | `ringing` with `in_call` | Says that the other person is in another call | One long and one short note every 3.5 s |

"Ringing" is never claimed on a guess: only the other device's own signal leads to it. When the connection that carried
the invite is lost before `ringing` came back, the dial is `Connecting` again. A call nobody
took ends with a short sound of its own (`DialEnd`: declined, no answer, not reachable; at most
1.4 s), and the call screen says why for about three seconds with **Back** as its only button.

The sounds are made in code, no files. They are mixed into the call's own playback
(`call_media/session.rs`), so they come from where the voice will come from, and stop with the answer
or the first received voice packet. Until then the caller sends silence instead of the microphone, so
the tones cannot reach the other side.

**Spoken steps** (`call_voice.rs`). While the dial is `Connecting` for more than 1.2 s, a voice says once
what the app is doing. It describes the call and decides nothing: a call goes the same way with and
without it.

| Said | True when |
|------|-----------|
| "Trying our server. Please wait." | The way to the other device is looked for through the coord bridge |
| "Our server can't be reached. Trying a hidden route." | `reachability` is on the alternate path (Tor) |

"Trying a direct call" is not among them, because the direct path is tried only after the answer.
A sentence that is no longer true fades out within 80 ms, and the answer cuts it off. The tones go on
under it, softer. The device's own speech makes the sound in the background, and nothing is sent out:

- Android: `GhalbolSpeech.java` with `TextToSpeech`, only voices that need no internet.
- Linux: `espeak-ng` (or `espeak`), if installed; the packages suggest it.
- Windows: `Windows.Media.SpeechSynthesis`.

Without a voice for the app's language there are only the tones and the words on the screen. The switch
**Voice announcements while calling** in Settings turns the voice off (`host::set_call_voice`).

`video_on` / `video_off` / `key_request` are only valid when a call exists for that `call_id`. Until the
call is connected, its invitation says whether it is a video call (`invited_video`): the `video_on` of
a new contact can come before the call exists here.

---

## Makepad API

- **Outbound:** `host::start_voice_call` / `host::start_video_call` → `p2p_call_signal` in-process.
- **Inbound:** poll `kind: call_signal`. The app shows `host::call_banner` and the call pictures.
- **Media:** `host::accept_incoming_call`, `host::set_mic_muted`, `host::end_call`, `host::call_pictures`.
- The UI does not build call signals itself.

---

## Permissions

- **Microphone** — required for all calls.
- **Camera** — only when user enables video.

---

## Media (native — not in this doc)

Voice pipeline, transport, `host::` call APIs, and device-test steps: [GHALBOL_CALL_NATIVE_V2.md](GHALBOL_CALL_NATIVE_V2.md).

Video pipeline, textures, and call end: [GHALBOL_VIDEO_NATIVE_V1.md](GHALBOL_VIDEO_NATIVE_V1.md).

**Debug:** Settings → **App log** → filter **Calls**. Lines use `[Call]`, `[Call/Media]`, `[Call/Video]`. Look for `call_media start`, `sent=N recv=M`, `call_video`, `media_e2ee` / identity key prefix.

**In-call UI:** Green lock chip when identity E2E is active: **End-to-end encrypted · contact key** `03a1f2b3…`. Media must not connect without a derived identity key (golden rule 7).

---

## Media encryption (E2EE)

| Layer | What it protects |
|-------|------------------|
| **DM signaling** (`ghalbol_call_v1`) | Invite, accept, video_on/off — transport KEM seal (`CALL_CIPHER_TRANSPORT_V2`) + identity signature. |
| **native transport** | Noise on connections and substreams. |
| **Per-frame seal** | Opus / video chunks sealed with `derive_call_media_keys_from_transport` before substream write. |

**Key derivation (both peers, same result):**

After `TransportKemHello` on the DM stream, both peers hold transport X25519 keys. Call media derives:

```text
ikm = transport ECDH(local_transport_sk, peer_transport_pk)
media_key     = HKDF-SHA256(salt = call_id, ikm, info = "ghalbol_call_media_transport_v2")
ratchet_salt  = HKDF-SHA256(salt = call_id, ikm, info = "ghalbol_call_media_ratchet_transport_v2")
```

Video uses a distinct HKDF `info` (e.g. `ghalbol_call_video_v1`) — see [GHALBOL_VIDEO_NATIVE_V1.md](GHALBOL_VIDEO_NATIVE_V1.md).

Rust: `ghalbol_core/src/call_media_key.rs`, `call_media/crypto.rs`. The app calls `host::start_voice_call`, `host::start_video_call`, `host::accept_incoming_call`, and `host::end_call`.

---

## Non-goals

- Group calls
- Server-side SFU
- ~~Call history in transcript~~ — **done** (local `call_event` lines via `call_history.rs`)
