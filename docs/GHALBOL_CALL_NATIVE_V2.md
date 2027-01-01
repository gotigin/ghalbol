# GhalBol calls — native voice over the P2P link

**Status:** **Shipping** on Linux desktop and Android when both peers negotiate `voice_engine: native_v2`. iOS not started: [IPHONE_PLAN.md](IPHONE_PLAN.md).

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
                       delay follows the network) ─▶ playback queue ─▶ speaker
```

While nobody has answered, the caller's playback carries the dialing tones (`call_dial.rs`) and TX
sends silence instead of the microphone, see [GHALBOL_VOICE_V1.md](GHALBOL_VOICE_V1.md).

Defaults to validate, then tune: 48 kHz mono; 20 ms frames; Opus 16–40 kbps VBR
with **in-band FEC** + **DTX**; receive delay adapts (`neteq` crate, a Rust port of WebRTC NetEq); AEC3
analysis fed the render (playback) stream as the echo reference.

**Crates (proven 1:1-P2P-over-QUIC references, June 2026): `voicemcu`, `proscenium`, `aura`, `occupyashanti/echo`.** All four run **Opus over a direct QUIC connection** (datagrams or length-prefixed streams) with a small jitter buffer + Opus PLC — i.e. exactly this engine's shape. The GhalBol voice engine was built from this pattern (`audiopus` + `cpal` + `ringbuf` + in-house jitter + per-frame AES-GCM).

| Concern | Crate | Notes |
|---------|-------|-------|
| Codec | `ropus` (Opus in pure Rust) | Same format as libopus, no C build. On an Android 8 tablet it takes about 1.6 ms per 20 ms frame, against 1.1 ms for libopus. **Shipped.** |
| AEC / NS / AGC | **`sonora`** (pure-Rust AEC3 + NS + AGC2, [crates.io](https://crates.io/crates/sonora) v0.3; 0.1 panicked when the echo delay changed, MSRV 1.91) — optional C++ APM bindings fallback | `sonora` is benchmarked at **C++ parity** (≈13 µs per 48 kHz mono frame) and is **pure Rust → no C++/NDK dep**, so it cross-compiles cleanly for the Android NDK builds. Prefer the OS voice-comm AEC on mobile where available; `sonora` is the desktop + fallback canceller. |
| Desktop capture/playback | `cpal` | Linux/macOS/Windows. **Shipped.** |
| Lock-free buffers | `ringbuf` | SPSC mic/speaker rings off the realtime thread |
| Jitter buffer | small in-house | seq/ts reorder + PLC trigger (modeled on `voicemcu`). **Shipped.** |

---

### Loudness on a phone's loudspeaker

`call_media/loudness.rs`, Android only. The sender evens out the voice (AGC2), but leaves its peaks at
about -5 dB of full scale and its words far below, so the loudspeaker is never used fully. Before the
echo canceller sees the sound, words are raised by up to 6 dB and peaks are held at -1 dB, 5 ms ahead.
It was 9 dB in 1.3.0. On a small loudspeaker that distorts, those last 3 dB made it only about 1 dB
louder, but brought much more echo.

- **Only from the loudspeaker** (`loudspeaker_on()`): never at the ear, in a headset, for the dial tones
  or on a computer.
- **Not while our own side is heard** (`on_sent`): a loudspeaker that distorts makes echo which the
  canceller cannot predict, and to hide it, it also silences the person who talks at the same time. So
  the extra loudness is gone as soon as more than the noise of the room leaves this device, be it a voice
  or echo. It comes back 0.8 s after that, by 12 dB a second. On Android the canceller also counts echo as audible
  from a lower level on (`AUDIBLE_ECHO_WHEN_LOUD`).
- **Not hiss:** sound below -50 dB is not raised, sound above -38 dB fully.
- **Not between near devices**, which could whistle: `nearness.rs` compares the rhythm of the microphone
  with what arrives. *Near*: nothing is raised. *Not known yet*: nothing is raised while the call goes
  directly inside one network. After *near*, and after sound that stays equally loud for 0.8 s, as a
  whistle does, it stays away for a minute, twice as long after each further whistle (8 minutes at
  most). Then it comes back by 3 dB a second.
  Each side decides for itself, and that is enough: a whistle goes from one loudspeaker to the other
  microphone and back to the same loudspeaker, so only the side that whistles must hear its own sound
  come back.
- The report line in the log has `other_device=` with the nearness and `extra_db=`.

Simulated echo of a loudspeaker that distorts, as the share of time in which it is louder than -50 dB,
and the loudest of it: 0 % without extra loudness, 2.7 to 7.8 % and up to -42 dB in 1.3.0, 1 to 2.2 % and up to -53 dB
now. Near devices
that both hear the voices
in the room, in one network: no change. Devices that hear each other's loudspeaker but not each
other's voices (a thin wall): the extra loudness can let one whistle of 2 to 5 s begin, then it stays away. Near devices in different networks can whistle somewhat longer in the first
seconds, until they are recognized (5 to 10 s of talk). Not measured: what a maker's own sound
processing does with a call at full volume.

Voice notes are raised as a whole when played, to -15 dB (`voice_level.rs`).

### Delay after a network pause

What a pause held back arrives all at once and is played from its start, so the call is late by the length
of the pause. NetEq alone makes up for that by a tenth of the time that passes, and pauses that
come back raised its target to 750 ms: both people then talk over each other. So:

- **No more than 300 ms is held back on purpose** (`MAX_DELAY_MS` in `jitter.rs`). The price: where the
  network often pauses for longer than that, more of these pauses are heard as gaps.
- **`catch_up.rs` hurries** while 100 ms more than the target waits: NetEq's own shortening of speech by whole
  pitch periods, without its breaks in between. No word is left out.

Simulated calls, mouth to ear on average, before and after: 795 and 540 ms with pauses of 0.8 s every 12 s,
520 and 410 ms with 0.6 s every 15 s, 695 and 605 ms with 0.4 s every 8 s (there, concealed sound
rises from 0.6 to 1.4 s a minute). Without long pauses nothing changes.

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
| **P3** | iOS VPIO path ([IPHONE_PLAN.md](IPHONE_PLAN.md)) | iOS interop |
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
| **Missing devices** | **Done.** No speaker or microphone is no reason to end a call: after two seconds it starts without, looks for a device every two seconds, and uses the one that comes (`open_some_speaker`, `mic_thread_main`). A device that hangs is not waited for longer than five seconds. A speaker or microphone that goes quiet without an error for three seconds is opened again. `missing_sound.rs` tells the call screen; on Linux it also counts the dummy output of PulseAudio and PipeWire as missing. Only a sound session that breaks ends a call (`media_failed`), and the caller's history then says "no sound", not "no answer". |
| **P3 host controls** | **Done.** `host::start_voice_call`, `accept_incoming_call`, `set_mic_muted`, `set_speaker`, `end_call`. Stats are `native_log` `call_media` lines (`sent=/recv=` every 3 s). |
| **P4 desktop audio** | **Done.** `cpal` capture/playback on a dedicated audio thread (cpal `Stream` is `!Send`); down-mix to mono + linear resample to/from 48 kHz. The speaker asks the session for each frame (`playout_want`), so its clock sets the pace and only as much sound waits as the device needs (`PlayoutPacer`). On Linux an ordinary sound card is opened with a 40 ms buffer instead of cpal's 100 ms, for less delay; Bluetooth, network and virtual devices, and computers where `pactl` cannot name the device, keep the usual size, and so does everything after the first trouble, until the app ends (`sound_blocks.rs`). Speaker audio is fed to Sonora AEC3 before the microphone frame is encoded. Sonora also reduces steady noise and raises quiet voices (`aec.rs`). |
| **P5 Makepad** | **Done.** The call screen calls `host::start_voice_call`, `accept_incoming_call`, `set_mic_muted`, `set_speaker`, and `end_call`. |
| **P6 Android** | **Done.** `host::install_android_context` gives Oboe the Java VM and activity. Streams open as a voice call (`VoiceCommunication`, 48 kHz). `CallAudioRoute` sets the phone's call mode and follows Bluetooth, wired and USB headsets. Where the sound goes is decided in `call_media/loudspeaker.rs`, for each call afresh: a connected headset; else a voice call at the ear and a video call (invited as one, or our own camera was turned on) from the loudspeaker; the speaker button before all of these. The other side's camera alone does not make a call loud, because the phone may be at the ear. Without an earpiece it is always the loudspeaker, and without a headset there the button is hidden. While the sound comes from the earpiece, the phone darkens its screen at the ear (`PROXIMITY_SCREEN_OFF_WAKE_LOCK`). Sonora AEC3 runs on each microphone frame. The camera is NDK Camera2 in this process. Build with `./scripts/build_android_app.sh`. |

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
