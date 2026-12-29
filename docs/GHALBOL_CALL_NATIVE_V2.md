# GhalBol calls — native voice over the P2P link

**Status:** **Shipping** on Linux desktop and Android when both peers negotiate `voice_engine: native_v2`. iOS not started.

**Goal:** Voice where the media engine lives in **Rust** and rides the **direct peer connection we already establish** — no separate STUN/TURN/SDP stack, no MoQ. One identity, one crypto story, one transport.

Read first: [AGENTS.md](../AGENTS.md) (golden rules), [DESIGN.md](DESIGN.md) (layers + E2E), [TRANSPORT.md](TRANSPORT.md) (native connect stack), [GHALBOL_VOICE_V1.md](GHALBOL_VOICE_V1.md) (signaling). Video: [GHALBOL_VIDEO_NATIVE_V1.md](GHALBOL_VIDEO_NATIVE_V1.md).

---

## Why native over the existing link

| Driver | Detail |
|--------|--------|
| **Golden rule #1** | `ghalbol_core` (Rust) owns product logic — capture, codec, transport, jitter, and E2E live in Rust (`call_media/`). |
| **We already have the link** | native connect provides encrypted connections (Noise + mux; LAN direct or WAN coord bridge). Calls reuse that link via `/ghalbol/call/1.0.0`. |
| **No new servers** | Direct when possible; coord bridge only as WAN fallback — same as other realtime paths. |
| **One E2E story** | `derive_call_media_keys_from_transport` + per-frame AES-GCM seal (transport KEM with the keys from the handshake). |

**Why not MoQ.** Media-over-QUIC broadcast protocols target one-to-many fan-out, not 1:1 interactive calls. Not used here.

---

## Architecture pieces

| Piece | Implementation |
|-------|----------------|
| **Signaling** | `call_sig_v1.rs`, `call_state.rs`, `host call controls` over the DM stream |
| **Media key** | `call_media_key.rs` (`derive_call_media_keys_from_transport`) |
| **Media engine** | Rust: capture → APM → Opus → seal → transport → jitter → decode → playback |
| **Media transport** | `/ghalbol/call/1.0.0` on the existing native connect peer connection |
| **Makepad** | Call screen, incoming-call notification, `ghalbol_core::host` |

---

## Architecture

```text
┌───────────────────────── ghalbol_app (Makepad) ─────────────────────────┐
│ Call UI, ring/back tones, mute/speaker/video toggles, device picker      │
│ Calls native via host::call_* ; renders state from poll events    │
└───────────────────────────────┬─────────────────────────────────────────┘
                                 │ ghalbol_core::host
┌───────────────────────────────▼─────────────────────────────────────────┐
│ ghalbol (Rust)                                                          │
│  call_sig_v1 / call_state   — signaling on the DM stream (unchanged)     │
│  call_media (NEW)           — pipeline + jitter + session lifecycle      │
│    capture → APM(AEC/NS/AGC) → Opus enc → seal → SEND                    │
│    RECV → unseal → jitter buffer → Opus dec(PLC) → mix → playback        │
│  call media keys            — derive_call_media_keys_from_transport       │
│  connect/             — the peer connection + a media substream    │
│                               (/ghalbol/call/1.0.0) or QUIC datagrams   │
└──────────────────────────────────────────────────────────────────────────┘
```

Audio device I/O is platform code (below), but **encode/decode/jitter/crypto/
transport are all Rust** and shared across platforms.

---

## Media pipeline (voice)

Per 20 ms frame (48 kHz mono, Opus):

```text
TX:  mic frame ─▶ APM (echo-cancel using the speaker/render reference,
                       noise-suppress, auto-gain) ─▶ Opus encode (FEC+DTX)
                  ─▶ seal (identity media key) ─▶ packet{seq,ts,payload}
                  ─▶ transport.send (unreliable-preferred)

RX:  transport.recv ─▶ unseal ─▶ NetEq (reorder, Opus decode, conceal gaps,
                       delay follows the network) ─▶ feedback guard ─▶ playback queue ─▶ speaker
```

While nobody has answered, the caller's playback carries the dialing tones (`call_dial.rs`) and TX
sends silence instead of the microphone, see [GHALBOL_VOICE_V1.md](GHALBOL_VOICE_V1.md).

Defaults to validate, then tune: 48 kHz mono; 20 ms frames; Opus 16–40 kbps VBR
with **in-band FEC** + **DTX**; receive delay adapts (`neteq` crate, a Rust port of WebRTC NetEq); AEC3
analysis fed the render (playback) stream as the echo reference.

### Two devices close together

When two devices in one call are near each other, each microphone hears the other loudspeaker. The
sound goes round (speaker, air, the other microphone, network, speaker) and grows into a whistle as
soon as a lap makes it louder. AEC3 cannot remove it, because its reference is only the device's own
speaker. WebRTC has nothing against it either; meeting apps find out that devices share a room and
mute one of them. Each device works by itself, in two parts.

**Can the devices hear each other?** `call_media/nearness.rs` only listens. A voice between two near
devices reaches this microphone directly and arrives from the other device one network delay later. And
when the other device hears our loudspeaker, the received sound repeats itself after one lap. Rooms,
microphones and noise reduction change the wave too much to compare it, so the rhythm is compared: how
the loudness of 20 pitch ranges from 300 to 3400 Hz changes. Once a second the last 3 s of received
sound are looked for in what was heard or received up to 1.5 s earlier (after a Wi-Fi pause the jitter
buffer adds up to 0.8 s). Two matches with the same delay among five looks mean *near*, five looks in a
row without a match mean *apart*. The echo of the own speaker does not count, because it comes after the
received sound. A muted microphone tells nothing.

**Stop the whistle:** `call_media/feedback.rs` works on the sound that is about to be played, and only
while the devices are *near*, or while that is not known yet and the call goes directly inside one
local network. After about 4 s of nothing but a steady tone, *apart* is no longer trusted, because the
devices may have been brought together. **All other calls are played exactly as they arrive.**

1. **Suspect:** a clear tone holds its pitch, or the last second repeats itself after one lap. While
   the devices are not known to be near, a tone below -10 dB of full scale must last for 1.2 s.
2. **Prove:** playback moves up by 12 Hz. A whistle moves up again with every lap, because it is our
   own sound that comes back. Near devices need less proof, because a whistle with a long lap comes in
   short pulses. Any other tone stays where it is and is left alone for a while. In music
   the pauses between tests grow to 40 s. Near devices are tested again after 1 to 10 s, because a
   whistle that jumps between pitches can fail a test. A sound that repeats steadily can make distant
   devices look near; it is then tested about twice a minute, but not lowered.
3. **Lower:** playback gets 20 dB quieter, and 10 dB more while the whistle does not fade. After 8 s
   the volume comes back by 1 dB per second. If the whistle returns, the wait doubles, up to a minute,
   and the volume waits once more just before the point where it returned.

The dialing tones do not pass the guard. The App log says `the two devices hear each other, … ms
apart` or `the two devices do not hear each other`, and `whistle between two devices: … Hz, … ms a lap,
speaker lowered by … dB`. The `voice in` line every 10 s has `other_device=` with the state, the best match
(0 to 1, 0.35 counts) and its delay. There is no setting.

Each device protects its own loudspeaker, so with an older version on one side the whistle can go on
there.

Measured in a simulation (both canceller chains, Opus, the real jitter buffer, a call through the
server, Wi-Fi pauses of 1.8 s every 16 s, rooms with echo and random resonances):

- Distant devices, 4 hours of received sound: never lowered. No 12 Hz test in 64 minutes of speech,
  5 in 32 minutes of music, 11 in 64 minutes of alarms and noises, 42 in 80 minutes of single notes.
  Each takes about two seconds.
- Near devices that both hear speech were all recognized, usually after 5 to 10 s, some after 20 s.
- Near devices, speaker turned up during the talk: about 4 s of whistle in 35 s instead of 21 to 23 s,
  also when only one of the two is loud. High whistles that pulse: about 1 s in 18 s instead of 8 to 10 s.
- **Limit:** near devices that are not in one network (one on mobile data, or a call through the
  server) are protected only once they were recognized as near. A whistle that begins before anybody
  has spoken goes on as it did without the guard.

**Crates (proven 1:1-P2P-over-QUIC references, June 2026): `voicemcu`, `proscenium`, `aura`, `occupyashanti/echo`.** All four run **Opus over a direct QUIC connection** (datagrams or length-prefixed streams) with a small jitter buffer + Opus PLC — i.e. exactly this engine's shape. The GhalBol voice engine was built from this pattern (`audiopus` + `cpal` + `ringbuf` + in-house jitter + per-frame AES-GCM).

| Concern | Crate | Notes |
|---------|-------|-------|
| Codec | `ropus` (Opus in pure Rust) | Same format as libopus, no C build. On an Android 8 tablet it takes about 1.6 ms per 20 ms frame, against 1.1 ms for libopus. **Shipped.** |
| AEC / NS / AGC | **`sonora`** (pure-Rust AEC3 + NS + AGC2, [crates.io](https://crates.io/crates/sonora) v0.3; 0.1 panicked when the echo delay changed, MSRV 1.91) — optional C++ APM bindings fallback | `sonora` is benchmarked at **C++ parity** (≈13 µs per 48 kHz mono frame) and is **pure Rust → no C++/NDK dep**, so it cross-compiles cleanly for the Android NDK builds. Prefer the OS voice-comm AEC on mobile where available; `sonora` is the desktop + fallback canceller. |
| Desktop capture/playback | `cpal` | Linux/macOS/Windows. **Shipped.** |
| Lock-free buffers | `ringbuf` | SPSC mic/speaker rings off the realtime thread |
| Jitter buffer | small in-house | seq/ts reorder + PLC trigger (modeled on `voicemcu`). **Shipped.** |

---

## Transport decision (the one big choice)

A call wants an **unreliable** datagram channel: drop a late audio packet, never
retransmit (retransmits = head-of-line latency = "robot voice"). Our native connect stack
gives **reliable, ordered streams** (`/ghalbol/msg/1.0.0` via `native-stream`
over QUIC/TCP+yamux). So there are two options:

### Option A — media over a native connect substream (recommended v1)
Open a second protocol `/ghalbol/call/1.0.0` on the **same** native connection
(mirrors how `/ghalbol/msg/1.0.0` is opened in `connect/`).

- ➕ Reuses **everything**: NAT traversal, coord bridge for WAN, Noise, peer auth,
  coord discovery, the urgent-reconnect/keepalive work already in `connect/`.
- ➕ Fastest path to a working call; least new transport code.
- ➖ Reliable+ordered → under packet loss, latency can build (HOL blocking).
  Mitigate: tiny frames, send-queue bounded with **drop-oldest** so we never
  block; a fresh frame supersedes a stuck one. Good on healthy/LAN links; the
  weak case is lossy cellular.

### Option B — raw QUIC unreliable datagrams (v2 optimization)
A dedicated **`quinn`** QUIC connection between the peers (addresses learned from
coord/native connect), audio as **unreliable datagrams** (RFC 9221) — **the exact shape
`voicemcu` / `proscenium` use** and the path this engine was conceptually started
from.

- ➕ Ideal media transport: no HOL blocking, lowest jitter — a late audio packet is
  dropped, never retransmitted (retransmit = head-of-line latency = "robot voice").
- ➕ Field-proven recipe (from `voicemcu`): CBR Opus, a **hard ceiling on encoded
  frame size** + capped `quinn` MTU discovery so each datagram stays under tight
  VPN/CGNAT MTUs (e.g. Tailscale); same jitter-buffer + Opus PLC on both ends.
- ➖ `rust-stack`'s QUIC does **not** expose datagrams to the app, so this is a
  *parallel* transport: we own connection setup for hard NATs. More code, more failure modes.
  Reuse coord-learned addresses for the `quinn` dial; signaling stays on the
  reliable DM stream.

**Plan:** ship **A** first (reuse the link, prove the media engine), measure loss
behaviour, then add **B** as an opt-in fast path if cellular jitter demands it.
Control/signaling stays on the reliable DM stream either way.

---

## End-to-end encryption

- Media key = `derive_call_media_keys_from_transport(call_id, transport_kem)` — same
  handshake keys as DM text and call signaling (golden rule #7).
- The sound and picture engines start when we dial, but their key is set only once the peer has
  answered (`CallKey`). Before that nothing can be sealed, so no sound or picture leaves the device.
- The nonce holds the direction and a packet counter. The counter starts from the clock, so camera or
  microphone switched off and on again in one call never uses a value twice.
- **Option A:** the native stream is already Noise-encrypted peer-to-peer; we add
  a thin per-frame seal with the transport media key so a bridge/path never sees
  plaintext (defense in depth, matches chat's seal-then-transport model).
- **Option B:** datagrams are sealed with the transport media key (QUIC TLS also
  wraps them); key never on the wire.
- Connect-time: media keys derive in parallel with device open; failure to derive
  must **not** silently drop to plaintext — fail the call's E2E or surface it
  (no peer-facing plaintext, per golden rule #7).

---

## Call controls

The Makepad call screen calls `ghalbol_core::host`. Media stays in Rust.

| Host | Purpose |
|------|---------|
| `start_voice_call` / `start_video_call` / `accept_incoming_call` | Open the call. |
| `set_mic_muted` / `set_speaker` | Mute and speaker. |
| `end_call` | Hang up and stop media. |
| `call_banner` / `call_pictures` | Status line and video pictures. |
| `poll_event` | UI refresh. An `incoming_call_wake` event brings the call screen forward after a notification tap. |

---

## Mobile audio (the real platform work)

Rust handles codec/jitter/crypto/transport on all platforms; **capture/playback +
hardware AEC** need per-OS integration:

| Platform | Capture/playback | Echo cancellation |
|----------|------------------|-------------------|
| Linux/macOS/Windows | `cpal` | software (`sonora`/`aec3`) — no system AEC |
| **Android** | Oboe / AAudio (`VOICE_COMMUNICATION` source) | **hardware** AEC/NS via the OS voice-comm path when available; software fallback |
| **iOS** | Voice-Processing AudioUnit (`kAudioUnitSubType_VoiceProcessingIO`) | **hardware** AEC built into the VPIO unit |

On mobile, the OS voice-comm audio path already gives AEC/NS — so prefer it and
treat `sonora` as the desktop/fallback canceller. This is the largest chunk of
new platform code and the main quality risk (echo on speakerphone, threading).

---

## Phased rollout

| Phase | Scope | Exit criteria |
|-------|-------|---------------|
| **P0** | Rust voice PoC, desktop, Option A transport | Two desktops clear 2-way call |
| **P1** | Wire into Makepad via **`host::`** call APIs on Linux | Linux↔Linux production voice |
| **P2** | Android capture/playback + AEC; speaker/route | Android↔Android and Android↔Linux |
| **P3** | iOS VPIO path | iOS interop |
| **P4** | Option B (QUIC datagrams) if cellular needs it | Lower jitter on lossy links |
| **P5** | Video — [GHALBOL_VIDEO_NATIVE_V1.md](GHALBOL_VIDEO_NATIVE_V1.md) | Native video substream |

---

## Risks & open questions

- **Loss behaviour of Option A** on cellular — must measure before committing;
  drop-oldest send queue is the mitigation, Option B is the escape hatch.
- **AEC quality** cross-platform, especially desktop speakerphone and Bluetooth.
- **Mobile realtime audio threading** (xruns, latency) — Oboe/AudioUnit tuning.
- **Battery/CPU** of a Rust APM on mobile vs OS-accelerated voice paths.
- **Build size / NDK** — the codec and APM in the Android build.
- **Video** — [GHALBOL_VIDEO_NATIVE_V1.md](GHALBOL_VIDEO_NATIVE_V1.md).

## Non-goals (v2)

- Group calls / SFU.
- Replacing **video** in the first releases.
- Browser/web calls.
- MoQ.

---

## Implementation status

| Phase | State |
|-------|-------|
| **P0 engine core** | **Done.** `ghalbol_core/src/call_media/` — `MediaFrame`, `MediaCrypto` (AES-256-GCM, per-direction nonce), `VoiceReceiver` in `jitter.rs` (reorder, conceal, and a delay that shrinks again after a network pause, on the `neteq` crate), `AudioCodec` trait + `NullCodec`. |
| **P1 Opus** | **Done.** `OpusEncoderCodec`/`OpusDecoderCodec` (`ropus`, Voip + in-band FEC). `MediaEngine::new_opus`. Opus round-trip test. |
| **P2 transport** | **Done.** `/ghalbol/call/1.0.0` substream in `connect/`: a second `control.accept(...)` loop + per-call TX `open_stream`. **Two streams per call** (each side opens its TX, accepts its RX) to avoid glare; first frame is a `{"call_id"}` header, then length-prefixed sealed packets. Registry `SessionState::call_media` maps `call_id → {peer_id, controls, wire_in_tx}`; inbound RX is peer-verified. `OutboundCmd::CallMediaStart/Stop/SetMicMuted` (priority 0). Stopped on node shutdown. |
| **Steady voice** | **Done.** While the microphone is away (sound route change, or none at all) silence is sent, because a gap looks like a slow network to the peer and delays its sound. While the speaker is away, received voice is skipped. On the direct path every packet repeats the one before; while the path loses several in a row, also one from up to 120 ms earlier (`LossGroups` in `call_direct.rs`). On Android a call keeps Wi-Fi out of power saving (`CallWifi`). |
| **P3 host controls** | **Done.** `host::start_voice_call`, `accept_incoming_call`, `set_mic_muted`, `set_speaker`, `end_call`. Stats are `native_log` `call_media` lines (`sent=/recv=` every 3 s). |
| **P4 desktop audio** | **Done.** `cpal` capture/playback on a dedicated audio thread (cpal `Stream` is `!Send`); down-mix to mono + linear resample to/from 48 kHz. The speaker asks the session for each frame (`playout_want`), so its clock sets the pace and only as much sound waits as the device needs (`PlayoutPacer`). Speaker audio is fed to Sonora AEC3 before the microphone frame is encoded. Sonora also reduces steady noise and raises quiet voices (`aec.rs`). |
| **P5 Makepad** | **Done.** The call screen calls `host::start_voice_call`, `accept_incoming_call`, `set_mic_muted`, `set_speaker`, and `end_call`. |
| **P6 Android** | **Done.** `host::install_android_context` gives Oboe the Java VM and activity. Streams open as a voice call (`VoiceCommunication`, 48 kHz). `CallAudioRoute` sets the phone's call mode and follows Bluetooth, wired and USB headsets. Sonora AEC3 runs on each microphone frame. The camera is NDK Camera2 in this process. Build with `./scripts/build_android_app.sh`. |

### UI session and privacy (do not regress)

See [DESIGN.md](DESIGN.md) § Calls and § Process. Summary:

- **`host::end_call`** stops voice and video, sends hangup, clears call state, and dismisses the incoming-call notification.
- **Quit and shutdown** call `host::end_call` before the process exits.
- **Incoming notification tap** is kept for the next poll. `host::poll_event` returns `incoming_call_wake`, and the call screen opens.
- **Lock** hides the hub and leaves the node running. In a video call it turns the camera off, and only the button on the call screen turns it on again. **Log out** stops the node.

**Never ship:** the window gone while native media is still up and the peer is still in the call.

### Desktop device-test steps (Linux↔Linux)

1. Quit any running GhalBol app.
2. `cargo build -p ghalbol_app --release`.
3. `cargo run -p ghalbol_app --release` on each desktop.
4. Place a voice call between the two contacts. Prefer headphones on at least one side.
5. In the in-app App log, filter `call_media`. Expect on both sides: `start call_id=…`, `inbound media stream`, then `sent=N recv=M` ticking up. Audio should be two-way.
6. Toggle mute → peer's `recv` keeps climbing but audio goes silent; hang up → streams close.

### Android device-test steps (Android↔Android / Android↔Linux)

1. Build and install with `./scripts/build_android_app.sh`. Grant the microphone and camera when asked.
2. Place a voice call. Sonora reduces speaker echo in the microphone path.
3. In the App log, look for `call_media` `start … / inbound media stream / sent=N recv=M`.
4. If the peer hears nothing, grant the microphone permission and place the call again.
5. Put both devices next to each other on loudspeaker at full volume. A whistle must fade within a few
   seconds, and the volume must come back after the devices are apart. With the devices in different
   rooms, the log must say that they do not hear each other, and nothing may be lowered.

**Engine ↔ platform contract (for P2/P4):** the engine is driven by three calls —
`on_capture(pcm)->wire` (from the audio capture callback), `on_wire(bytes)` (from
the media stream reader), `on_playout(&mut pcm)` (from the audio playback callback,
every 20 ms). Audio I/O and transport are the only platform-specific pieces.

## References (June 2026)

- **1:1 P2P-call-over-QUIC stacks (proven):** `voicemcu` (Opus over **unreliable QUIC datagrams**, `quinn` + `ringbuf` + jitter/PLC), `proscenium` (P2P 1:1 voice over a dedicated QUIC protocol, `cpal`+Opus 48 kHz mono 20 ms, length-prefixed streams), `aura`, `occupyashanti/echo`.
- **Rust audio processing (AEC/NS/AGC):** **`sonora`** (pure-Rust AEC3 + NS + AGC2, ≈C++ parity) — fallback C++ AEC bindings (v2.1.0 May 2026).
- **Codec:** Opus via `ropus`. **Transport shape:** QUIC unreliable datagrams (RFC 9221).
- **Reference architecture for the broader pipeline** (camera, HW codecs, adaptive bitrate, per-track streams): the iroh team's **`iroh-live`** (`moq-media` / `rusty-codecs` / `rusty-capture`) — see [GHALBOL_VIDEO_NATIVE_V1.md](GHALBOL_VIDEO_NATIVE_V1.md).
- **Why not MoQ/CDN for 1:1:** industry writeups on MoQ vs interactive 1:1 calls; Cloudflare MoQ. (We borrow MoQ's *per-track independent stream* idea but run it over our **own direct** connection — no relay/CDN fan-out.)
