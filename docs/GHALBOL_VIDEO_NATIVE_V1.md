# GhalBol video calls — native video over the P2P link

**Status:** **Shipping** on Linux desktop and Android when both peers negotiate `video_engine: native_v1`. Up to 1280x720 at 30 pictures a second, with the hardware codecs on Android — see § Implementation status.

**Read first:** [AGENTS.md](../AGENTS.md) (golden rules — esp. #1 Rust owns product
logic, #7 identity E2EE), [DESIGN.md](DESIGN.md), [TRANSPORT.md](TRANSPORT.md) (native connect
stack), and [GHALBOL_CALL_NATIVE_V2.md](GHALBOL_CALL_NATIVE_V2.md) (the shipping
native **voice** engine this extends). This doc reuses that engine's pipeline,
crypto and transport — video is an **additional media track**, not a
new stack.

---

## Goal & principles

Smooth, WhatsApp-grade **video** where the media engine lives in **Rust** and rides
the **direct peer connection we already establish**. Same identity, same crypto, same
transport as native voice.

| Principle | Consequence for video |
|-----------|-----------------------|
| **Rust owns media** (golden rule #1) | Capture, encode, seal, transport, jitter, and decode happen in Rust. Makepad shows the call screen, camera permission, and the local and remote pictures from `host::call_pictures`. |
| **Reuse the link** | Video frames ride the **same native connection** as chat + voice (a media substream), so we inherit NAT traversal, coord bridge for WAN, Noise, discovery, urgent-reconnect, keepalive, and LAN-shift work in native connect. |
| **One E2E story** (golden rule #7) | Video frames are sealed with the transport media key (`derive_call_media_keys_from_transport`). Per-frame AES-GCM; key never on the wire. |
| **No new servers** | Direct when possible; coord bridge only as WAN fallback — same as voice. |
| **Truthful UI** | "Video connected" only when decoded frames actually flow (mirrors voice + DESIGN.md truthful-status rule). |

**Why not MoQ:** see [GHALBOL_CALL_NATIVE_V2.md](GHALBOL_CALL_NATIVE_V2.md) § "Why not MoQ". For 1:1 interactive video we want the existing peer link + an unreliable-friendly media path, not a pub/sub broadcast protocol.

---

## What we reuse vs add

| Piece | Native voice today | Native video (this doc) |
|-------|--------------------|-------------------------|
| **Signaling** (`invite`/`accept`/`hangup`, `call_id`, phases) | `call_sig_v1.rs`, `call_state.rs` over the DM stream | **Reuse.** Add `video_engine: native_v1` negotiation; `video_on`/`video_off` + `key_request` (keyframe) signals. |
| **Identity media key** | `call_media_key.rs` `derive_call_media_keys_from_transport` | **Reuse**, with a distinct HKDF `info` for the video stream (key separation from audio — see § E2E). |
| **Per-frame crypto** | `call_media/crypto.rs` `MediaCrypto` (AES-256-GCM, `dir‖counter‖ct`) | **Reuse the construction**; separate `MediaCrypto` instance/counter per media kind so audio and video never share a nonce space. |
| **Transport** | `/ghalbol/call/1.0.0` substream (`connect/`) | **New `/ghalbol/call-video/1.0.0` substream** on the **same** connection (parallel to audio so a large video frame never head-of-line-blocks a 20 ms audio packet). Same two-streams-per-call (TX open / RX accept) + length-prefix framing + drop-oldest backpressure. |
| **Session lifecycle** | `call_media/session.rs`, `MediaControls`, `OutboundCmd::CallMedia*` | **Extend** `MediaControls` with camera on/off + a `VideoCodec` path; add `OutboundCmd::CallVideoStart/Stop/SetCameraEnabled`. |
| **Codec** | `call_media/codec.rs` `AudioCodec` (Opus) | **New `VideoCodec` trait** + encoder/decoder (see § Codec). |
| **Jitter / sync** | `call_media/jitter.rs` (20 ms audio frames) | **New frame-aware video jitter** (keyframe/delta aware) + A/V sync using `MediaFrame.ts` (already reserved, `mod.rs`). |
| **Capture / render** | `nokhwa` on desktop; Camera2 on Android | Camera frames stay in Rust. On Android a camera is closed only after the picture being read is done, so switching cameras or ending a call cannot freeze the app. The call screen shows I420 pictures from `host::call_pictures`. |
| **Controls** | `host::start_video_call`, `host::end_call` | The UI does not pass pixel buffers. |
| **Call UI** | `call_view` in `ghalbol_app` | Local and remote picture, either one big (`CallStage`). |

---

## Architecture

```text
┌───────────────────────── ghalbol_app (Makepad) ─────────────────────────┐
│ Call UI, camera-permission prompt, local PiP + remote video surface      │
│ local and remote pictures from host::call_pictures                    │
│ Calls ghalbol_core::host ; refreshes from poll                             │
└───────────────────────────────┬─────────────────────────────────────────┘
                                 │ ghalbol_core::host
┌───────────────────────────────▼─────────────────────────────────────────┐
│ ghalbol (Rust)                                                          │
│  call_sig_v1 / call_state   — signaling on the DM stream (unchanged)     │
│  call_media (voice, shipping) — audio pipeline + /ghalbol/call/1.0.0     │
│  call_video (NEW)            — video pipeline + session                   │
│    camera capture → scale → encode(keyframe/delta) → seal → SEND          │
│    RECV → unseal → reorder/jitter(keyframe-aware) → decode → render       │
│    A/V sync via MediaFrame.ts vs the audio clock                          │
│  call media keys            — derive_call_media_keys_from_transport        │
│  connect/             — the peer connection + /ghalbol/call-video  │
│                               substream (parallel to audio + DM)          │
└──────────────────────────────────────────────────────────────────────────┘
```

Camera capture + the render surface are platform code; **encode/decode/jitter/sync/
crypto/transport/packetization are Rust** and shared across platforms.

---

## Media pipeline (video)

```text
TX:  camera frame (NV12/I420) ─▶ scale/rotate to negotiated WxH@fps
        ─▶ encode (intra=keyframe / inter=delta, target bitrate from CC)
        ─▶ packetize (fragment > MAX_MEDIA_FRAME_BYTES into ordered chunks)
        ─▶ seal each chunk (identity video key) ─▶ packet{frame_seq, chunk_idx,
           chunk_cnt, flags(keyframe), ts, payload} ─▶ transport.send (drop-oldest)

RX:  transport.recv ─▶ unseal ─▶ reassemble frame (by frame_seq) ─▶ video jitter
        (reorder, bounded delay, **drop incomplete delta frames**, hold for keyframe
         after loss, request keyframe if stalled) ─▶ decode (skip undecodable until
         next keyframe) ─▶ render to texture; A/V sync against audio playout clock
```

**Defaults to validate, then adapt** (start conservative, scale with CC):

| Knob | Start | Notes |
|------|-------|-------|
| Resolution | long edge 640 | 320 to 1280 (`call_video/quality.rs`), at most what the peer accepts |
| Frame rate | 30 fps | 15 or 10 on the lowest steps |
| Bitrate | 900 kbps | 100 kbps to 2.5 Mbps (§ Congestion) |
| Keyframe interval | 10 s + on-demand | `key_request` signal forces an immediate IDR after loss/join |
| Jitter target | 100–200 ms | larger than audio; video tolerates more buffering than glitching |

The **audio path is unchanged and independent** — voice stays on `/ghalbol/call/1.0.0`
with its own adaptive jitter buffer; video runs on its own substream so a big I-frame
never delays an audio packet.

---

## Codec

The codec layer is the part where 2026 Rust has caught up hard — there are now **proven, hardware-accelerated, FFmpeg-free** codec crates, so we do **not** hand-roll a codec.

| Concern | Plan (proven crates, June 2026) |
|---------|------|
| **Codec choice** | Negotiate **best mutually-supported codec** per call: prefer **AV1** (royalty-free, best quality/bitrate) where HW or fast SW is available; **H.264** as the universal fallback (HW encode on essentially every phone). The `VideoCodec` trait abstracts this so codecs slot in. |
| **HW-accelerated codec crates** | **`cros-codecs`** (Google/ChromeOS; VAAPI + V4L2 **H.264/HEVC/VP8/VP9/AV1 decode**, **H.264/VP9/AV1 encode**; ~1.1M downloads, production in crosvm — the mature Linux pick). **`yscv-video`** (2026, **pure-Rust, no FFmpeg**: H.264/HEVC/AV1 decode + HW via **VideoToolbox/VAAPI/NVDEC/MediaFoundation** + **`nokhwa` camera** in one crate — strong cross-platform pick). **`rav1e`** (AV1 encode) + **`rav1d`** (memory-safe `dav1d` AV1 decode) and **`openh264`** for SW/portable paths. |
| **HW acceleration by platform** | **Android:** `MediaCodec` (Surface in/out) — essential for battery/thermals; reachable via `yscv-video` MediaFoundation-equivalent path is Windows-only, so on Android drive `MediaCodec` directly (JNI, like the audio Oboe path) or via `cros-codecs` V4L2 where the SoC exposes it. **iOS:** VideoToolbox (via `yscv-video` or direct). **Linux/desktop:** `cros-codecs` VAAPI (Intel/AMD) / `yscv-video` NVDEC (NVIDIA), SW `rav1e`+`rav1d`/`openh264` fallback. |
| **Reference** | The iroh team's **`rusty-codecs`** (part of `iroh-live`) already wraps **H.264 (openh264) + AV1 (rav1e/rav1d) + Opus** with **VAAPI/V4L2/VideoToolbox HW accel and `wgpu` rendering** behind one API — a strong reference (and possible direct dependency) for the exact `VideoCodec`/render abstraction we need. |
| **Trait shape** | Mirror `AudioCodec` (`codec.rs`): `VideoEncoder { encode(&mut self, frame: &VideoFrame, force_keyframe: bool) -> Vec<EncodedChunk> }`, `VideoDecoder { decode(&mut self, chunk: Option<&[u8]>) -> Option<VideoFrame> }` with a `NullVideoCodec` for tests (passthrough), exactly like `NullCodec`. Each concrete impl wraps `cros-codecs` / `yscv-video` / `rav1e`+`rav1d`. |
| **Resilience** | Long-term-reference / temporal layering if the chosen codec supports it; otherwise periodic keyframes + keyframe-on-request. **No inter-frame decode across an unrecovered loss** — wait for the next keyframe instead of showing corruption. |

---

**Transport anchor:** video rides the **same proven model the voice engine started
from** — Opus/media over a **direct peer QUIC connection**, with **each media track on
its own channel** so a dropped video packet never blocks audio (the `voicemcu` /
`proscenium` / `iroh-live` insight). We deliberately do **not** adopt a MoQ relay/CDN;
we keep MoQ's *per-track-independent-stream* idea but run it over **our own** direct
native connect/QUIC connection. Two phases, same as voice's Option A → Option B:

- **Phase-1 transport — native connect substream `/ghalbol/call-video/1.0.0`** — a third
  protocol on the same native connection (`connect/`), opened/accepted exactly
  like `/ghalbol/call/1.0.0` (CALL_STREAM_PROTOCOL): each side **opens TX** and
  **accepts RX**, first message is a `{"call_id"}` header (with `"receive_only": true` from a side that only watches, so it does not count as a camera that is on; a header repeated after a lost connection carries the present camera state), then length-prefixed sealed
  packets. Register in a `SessionState::call_video` map keyed by `call_id` (parallel to
  `call_media`), peer-verified inbound. Keeps a large I-frame off the audio + DM streams
  (no HOL blocking of a 20 ms voice packet or an ack); audio + DM behaviour untouched.
- **Phase-2 transport — raw QUIC unreliable datagrams (`quinn`, RFC 9221)** — the
  **preferred end state for video**, even more than for voice: video is loss-tolerant
  and frames are large, so retransmits (reliable streams) are exactly what causes
  freeze/HOL stalls. A parallel `quinn` connection (addresses learned from
  coord/native connect) carries **audio datagrams + video datagrams as separate flows** — the
  `voicemcu` recipe (capped datagram size vs MTU, CBR/bitrate ceiling) extended with
  fragmentation for video. Control/signaling stays on the reliable DM stream. See
  [GHALBOL_CALL_NATIVE_V2.md](GHALBOL_CALL_NATIVE_V2.md) § "Transport decision".
- **Packetization:** the substream frame cap is `MAX_MEDIA_FRAME_BYTES` (64 KiB,
  `connect/`) and a UDP datagram is far smaller, so fragment each encoded frame
  into ordered chunks `{frame_seq, chunk_idx, chunk_cnt, keyframe, ts}`; reassemble on
  RX; drop the whole frame if any chunk is missing (then request a keyframe if it was a
  reference frame).
- **Camera on again:** the peer's session may have run on meanwhile. Frame numbers and capture
  times start at random values for each call. All senders of a call share them and go on from one
  clock of the app run, so the peer does not take the new frames for old ones.
- **Backpressure = drop-oldest** (same as voice `session.rs`): the encoder must never
  block on a slow link; a fresh frame supersedes a stuck one. Prefer dropping delta
  frames over keyframes.

---

## Congestion control & adaptive quality

A 1:1 link still needs basic congestion control or video will bufferbloat the audio.

The quality is measured during each call. Nothing is chosen by device model.

- **Link:** every complete frame is acknowledged. The delay above the path's own round trip is
  what waits on the way. The round trip is learned from frames that travelled alone, and through
  the server also from keep-alive pings, so a lasting queue is never taken for a long path. A
  growing queue lowers the quality to what the link delivered in the last seconds, at once and not
  one step at a time, then waits for the queue to drain. A clear link raises it again, first as a
  trial; a failed trial goes back to the quality that worked.
- **A longer way is not a queue.** The way itself can become longer during a call. When less is sent
  and the frames take just as long, the delay is none of ours: the new time counts from then on, and
  the picture goes back to the quality before. Until that is known, some pictures still go out.
- **A pause is not a queue.** A radio can be away for a moment and then deliver at once what it held
  back. When nothing at all has been confirmed over UDP for 250 ms, the quality stays as it is until
  shortly after the pause, and ten pictures a second still go out, so that the picture moves as soon
  as the network is back.
- **Acknowledgements go first.** Over UDP they leave before our own pictures (`send_ack`) and are not
  given up with them. Otherwise a slow way out would also stop the picture that comes in.
- **The playout delay grows gently**, by at most a fifth of the time that passes. All at once, the
  picture would stand still for as long.
- **Pictures are shown at even moments.** A picture that comes 15 ms early or late makes motion
  tremble, although none is missing. So nothing on the way may decide when it is shown:
  - The capture time is the camera's (Android: the picture's own timestamp, `CameraClock`; elsewhere
    the moment the camera delivers it), not the moment the session gets around to it.
  - The receiver evens the capture times out to the camera's rhythm (`playout.rs`, `Rhythm`), by at
    most 15 ms. That also helps with older versions on the other side.
  - 98 % of the pictures should be in time. They go to the decoder up to 16 ms before their turn, on
    arrival as well as at the 16 ms clock.
  - A decoded picture waits until its turn plus the time in which 98 % are decoded (`even.rs`), at
    most 40 ms more than the fastest. A decoder that slows down lengthens that wait gently too.
  - The `picture` line in the log counts pictures that came more than 8 ms too early or too late after
    the one before (`uneven=`).
- **Losses** (`loss.rs`): some paths lose packets however little is sent, others because they are
  full, without any queue that would show it. Against the first only copies help, against the
  second only a smaller picture. Each change is a test: more that brings more losses is taken back,
  and at 8 % loss less is sent for a moment, which goes on only if it helps. On a round trip of
  150 ms or more, the room for a better picture is tested beforehand with extra copies of the present
  one, so a test that fails costs no picture.
- **Nothing piles up before the socket.** When encoded pictures have waited 100 ms to be written,
  new captures are skipped before they are encoded. See
  [Media over the bridge](GHALBOL_CONNECT_V1.md#media-over-the-bridge).
- **Decoder:** each acknowledgement says whether the receiver's decoder was full while a frame
  was due. The sender skips captures then, for as long as the receiver keeps repeating it. If it keeps happening, the picture gets smaller and
  stays so for 30 seconds before a larger one is tried again (doubling to 4 minutes).
  For half a second after the network has delivered many pictures at once, a full decoder does not
  count: it is not slow, and a smaller picture would not help.
- **Encoder:** captures skipped because our own encoder is busy count the same way.
- **Late pictures are never played out.** More than 900 ms behind, the receiver drops the
  backlog and continues from a keyframe.
- **Keyframe on recovery:** after a back-off or detected unrecovered loss, the RX side
  emits a `key_request` signal; the TX encoder forces an IDR so the picture recovers
  fast instead of staying frozen.
- **The keyframe has to arrive.** The `key_request` signal travels over the connect session, which
  may be gone; so the acknowledgements repeat the wish (`FLAG_NEEDS_KEYFRAME`) until a keyframe
  is there. While one is still on its way, no second one is sent.
- **Pictures that are stuck are given up** (`session.rs`, over UDP). When a quarter of a second of
  pictures has been on the way for 0.7 s longer than the path takes, although other packets
  arrive, the path has become much slower. The sender stops sending the old pictures, goes down to
  what arrives at that moment and starts anew with a small keyframe. During an outage nothing is
  given up: only when packets have arrived steadily for a second does the rule apply.
- **A change of the way** (direct, relay, connect session, in any direction) starts the measurement
  anew with a keyframe. What still waits in the socket of the connect session counts only while
  the pictures go that way.
- **Audio priority:** under contention, **audio wins** — video bitrate/fps drop first;
  audio (its own stream + jitter buffer) is never starved.

---

## A/V sync

- Each `MediaFrame` already carries a `ts` field reserved "for A/V sync + diagnostics"
  (`call_media/mod.rs`). Stamp audio and video frames from a **shared monotonic call
  clock** at capture.
- The video jitter buffer releases a frame to the decoder/renderer aligned to the
  **audio playout clock** (audio is the master clock — humans tolerate video lag more
  than audio glitches). Bounded skew correction: drop/duplicate video frames rather
  than stretch audio.

---

## End-to-end encryption

- Video key derives from **`derive_call_media_keys_from_transport(call_id, transport_kem)`**
  as voice/chat (golden rule #7), but with a **distinct HKDF `info`** (e.g. `call_id:video`)
  so the video stream key ≠ audio stream key — separate keys + separate `MediaCrypto`
  counters guarantee no AES-GCM nonce reuse across the two media kinds.
- Each chunk is sealed with `MediaCrypto` (`dir‖counter‖ciphertext`) before it hits the
  substream; the substream is also Noise-encrypted peer-to-peer (defense in depth — a
  bridge/path never sees plaintext). Key never on the wire.
- Keys derive in parallel with camera open; **failure to derive must fail the video
  E2E or surface it — never silently fall back to plaintext video** (golden rule #7).
  Audio and the call itself continue regardless.

---

## Signaling changes

Reuse `call_sig_v1.rs` / `call_state.rs`. Native video signaling:

| Kind | Native v1 meaning |
|------|-------------------|
| `invite` / `accept` | Carry inner JSON `voice_engine`/`video_engine` capability tags (alongside `media`). Both sides supporting `video_engine: native_v1` ⇒ native video is available in-call. |
| `video_on` | Start the native video substream + camera; payload negotiates `{w,h,fps,codec,slow}` caps (peer takes the min edge; `slow`: see [Calls through Tor](REACHABILITY_PLAN.md#calls); shipping codec `h264`). Switching the camera on again takes the same path, so it also works after both cameras were off and the substream was closed. |
| `video_off` | Stop camera; tear down the video substream when the local camera is already off (receive-only), otherwise keep decode while voice continues. |
| `key_request` (**new**) | RX → TX: force an immediate keyframe (after loss / late join). |

`call_state.rs` tracks `video_enabled` per call and which **video engine** is active.
Negotiation mirrors `voice_engine: native_v2` in `host call controls` (advertise →
parse remote → decide `_willUseNativeVideo`).

---

## Call screen

`host::start_video_call` starts the camera and the video substream. `host::call_pictures` returns the local and remote pictures (I420) that changed. `host::end_call` stops both video and voice. `host::call_view` says what the call screen shows (phase, camera, remote video, direct path, start time). The gestures are in [MAKEPAD_UI.md](MAKEPAD_UI.md#call-screen).

---

## Platform capture / render (the real platform work)

Rust owns codec/jitter/sync/crypto/transport/packetization on all platforms;
**camera capture, hardware codec, and the render surface** need per-OS integration:

| Platform | Camera capture | HW codec | Render to Makepad |
|----------|----------------|----------|-------------------|
| **Android** | Camera2 / CameraX → `Surface`/`ImageReader` (NV12) | `MediaCodec` (Surface in/out) | Decode into a `SurfaceTexture` → Makepad external `Texture` |
| **iOS** | `AVCaptureSession` (`CVPixelBuffer`) | VideoToolbox (`yscv-video`) | `CVPixelBuffer` → Makepad `Texture` (Metal/CVMetalTexture) |
| **Linux/desktop** | `nokhwa` (V4L2) — cpal's video analog | `cros-codecs` VAAPI / `yscv-video` NVDEC; SW `rav1e`+`rav1d`/`openh264` | Decode → BGRA/`wgpu` → Makepad `Texture` (pixel-buffer registrar) |

**Crates that shrink this work:** **`nokhwa`** gives cross-platform camera capture on
desktop (and is the camera path inside `yscv-video`); the iroh team's **`rusty-capture`**
(part of `iroh-live`) already does cross-platform camera + screen capture (PipeWire,
V4L2, X11, ScreenCaptureKit/AVFoundation) and **`rusty-codecs`** pairs HW decode with
**`wgpu`** rendering — both are reference (or direct-dependency) candidates. Even so this
is the **largest chunk of new platform code** and the main quality/perf risk (camera
orientation, HW codec quirks, zero-copy texture paths, thermals). Mirror the voice
engine's split: a small `VideoBackend` trait (`start`/`stop`/`on_frame(cb)` for capture,
`present(frame)` for render) with platform impls and a `NullVideoBackend` for headless
tests.

### Starting again without the person

- **Starting and stopping the video of a call happens one after the other** (`call_video_switch`).
  Answering a call and the other side's first picture come at the same moment and both start video;
  without the order they replaced each other, and a camera stayed dark until it was switched off
  and on.
- **A camera that is on but gives no pictures is opened again**, after half a second, then less
  often, up to every 16 s (`capture.rs`). It may still be in use, not be allowed yet, or have been
  taken away. Only the video session that opened a camera closes it. After two seconds without
  pictures the other side gets `video_off`, and `video_on` when they are back. A camera that is off
  stays off.
- **A switch between the cameras that fails** goes back to the one before.
- **A codec that fails is replaced** (`recover.rs`, Android): from `MediaCodec` to the software
  codec, and back to the hardware after 5, 20 and 60 s. No picture for ten pictures and two seconds
  counts as a failure too. A codec call that never returns gets a new thread.
- **The camera rests while the app is not on the screen** (`rest_call_camera`, Android): Android
  takes it away then. The other side sees that it is off, and it comes back with the app unless the
  app is locked. That holds for a new window too (bold text): it says that it is open before it says
  that it is on the screen.

---

## Phased rollout

| Phase | Scope | Exit criteria |
|-------|-------|---------------|
| **V0** | `VideoCodec` trait + `NullVideoCodec` + packetizer/reassembler + video jitter (keyframe-aware) + `MediaCrypto` video key — **engine core, no camera/transport**, unit-tested like the voice P0 | Round-trip + reorder/loss/keyframe-recovery unit tests pass (mirrors `call_media` tests) |
| **V1** | `/ghalbol/call-video/1.0.0` substream in `connect/` + SW codec (H.264) + **desktop** camera (`nokhwa`) + render texture; CLI/test harness | Two Linux desktops hold a clear 2-way video call over a real native connect link; measured rtt/fps/bitrate; audio stays native voice |
| **V2** | Wire into Makepad via **`host::start_video_call`** / `host::call_pictures`; congestion + `key_request` | Linux↔Linux native video |
| **V3** | **Android** Camera2 + `MediaCodec` HW encode/decode + SurfaceTexture render; switch-camera; route toggles | Android↔Android and Android↔Linux video solid on Wi-Fi + cellular within battery/thermal budget |
| **V4** | **iOS** AVFoundation + VideoToolbox | iOS interop |
| **V5** | Option B (QUIC datagrams) for video if substream HOL hurts on lossy cellular | Lower jitter / faster recovery on lossy links |

---

## Risks & open questions

- **HW codec variance** (Android `MediaCodec` across vendors; color formats, latency).
- **Zero-copy render** to a Makepad `Texture` on each platform (avoid per-frame CPU copies/thermals).
- **Congestion control quality** for 1:1 (GCC-lite vs something more principled).
- **Battery/CPU/thermal** of camera + encode + decode + render on mobile.
- **Substream HOL** under cellular loss (mitigation: drop-oldest, keyframe-on-request; escape hatch: Option B datagrams).
- **Build size / NDK**: adding a video codec (+ HW codec glue) to the Android native build.

## Non-goals (v1)

- Group video / SFU.
- Screen share, recording, virtual backgrounds.
- Browser/web video.
- Replacing video on all platforms at once (phased; iOS: [IPHONE_PLAN.md](IPHONE_PLAN.md)).
- MoQ.

---

## Implementation status

| Phase | State |
|-------|-------|
| **V0 engine core** | **Done.** `ghalbol_core/src/call_video/` — `RawVideoFrame`/`EncodedVideoFrame`, `VideoEncoder`/`VideoDecoder` traits + `NullVideoCodec`, frame **fragmentation/reassembly** (`packet.rs`, `Reassembler`), **keyframe-aware jitter** (`jitter.rs`, `VideoJitter` — waits for a keyframe, jumps to the next keyframe on a gap, raises a throttled `key_request` call signal), and per-chunk **AES-256-GCM seal** reusing `call_media::MediaCrypto` with a distinct video key. `VideoEngine` drives `on_capture → wires`, `on_wire → reassemble+jitter`, `on_render → decoded frame`. Wired into shipping `/ghalbol/call-video` via `start_call_video_for_peer`; inbound `key_request` forces a local IDR. |
| **V1 codec** | **Done (desktop + Android SW).** `call_video/codec_h264.rs` — `H264Encoder`/`H264Decoder` over **OpenH264** (`openh264` 0.9, bundled source built via `cc`; realtime config: 2 Mbps / 30 fps, accurate keyframe flag via Annex-B NAL scan). I420 in/out. `VideoEngine::new_h264()`. Pipeline tests cover encode → fragment → seal → wire → reassemble → keyframe-aware jitter → decode. The decoder first marks a Main or High stream as scalable Baseline (`h264_nal::without_reordering`): otherwise OpenH264 waits for B-frames, and asked for the picture anyway it runs out of memory after a few pictures with the numbering that phone encoders write. |
| **V1 transport + capture/render** | **Done (Linux desktop + Android).** `/ghalbol/call-video/1.0.0` substream and `host::start_video_call`. **Desktop:** `nokhwa` camera → I420. **Android:** NDK Camera2 in this process → I420. Invite/accept advertise `video_engine: native_v1`; local camera start emits `video_on` with `{w,h,fps,codec}` caps; stop/camera-off emit `video_off`. Inbound `CallStreamHeader` / `video_on` opens a receive-side session (`camera_enabled: false`). Adaptive quality: see § Congestion. The call screen paints live textures from `host::call_pictures`. Camera on/off is `host::set_call_camera_enabled`. If the camera cannot be opened, the video call reports that capture is unavailable — except in a **development** build (compile-time `GHALBOL_ENV`, via `host::install_build_profile`), which sends a moving test pattern instead (`call_video/test_pattern.rs`: colour bars + a moving square, 640x480 at 15 fps, no text), so two dev apps can hold a video call without a camera (`scripts/dev-two-window-proof.sh --call video`). Production builds never send it. |
| **V2 Android HW codec** | **Done, the default.** `call_video/codec_mediacodec.rs` — NDK `AMediaCodec` H.264: I420 or NV12 in, Annex-B out and in, SPS/PPS with every IDR, low-latency mode where offered. Decoder output size comes from the SPS. When the hardware encoder cannot be configured, OpenH264 encodes at up to 640. Encoder and decoder have their own threads, and so has making a picture smaller before it is encoded (`call_video/workers.rs`). Zero bytes between NAL units (padding of constant-bitrate encoders, often most of the data) are removed before sending and before decoding: some hardware decoders stop at them. A hardware decoder first works on the side while OpenH264 shows the pictures, and takes over after 30 of its own. A decoder that keeps 8 pictures back for half a second is replaced by OpenH264 from the next keyframe, and that is remembered for later calls (`call_video/recover.rs`). |
| **V2 Linux wiring** | **Done.** Native video when both peers advertise `native_v1` (Linux↔Linux, Linux↔Android, Android↔Android). |
| **V5 QUIC** | **Done.** `call_direct.rs`: a direct `quinn` connection, one stream per frame, voice as datagrams; the same connection runs through the server where no direct path is possible or allowed; `/ghalbol/call-video` on the bridge is the last fallback. |
| **V4 iOS** | Not started: [IPHONE_PLAN.md](IPHONE_PLAN.md). |

### Makepad video textures and call end (Linux + Android)

| Rule | Detail |
|------|--------|
| **Pictures** | In-memory frames. `host::call_pictures` returns a track only when it changed; the picture's arrival wakes the UI, which uploads the three I420 planes and converts them on the GPU (`CallStage`). |
| **End** | `host::end_call` stops video and voice; Decline on an incoming ring sends `reject`, otherwise `hangup`. Quit and shutdown call it too. |

**Current shipping reality:** native **voice** (`native_v2`) + **native video** (`native_v1`) when both peers negotiate the tags. Voice detail: [GHALBOL_CALL_NATIVE_V2.md](GHALBOL_CALL_NATIVE_V2.md).

## References (June 2026)

- **Native voice engine:** [GHALBOL_CALL_NATIVE_V2.md](GHALBOL_CALL_NATIVE_V2.md). Video reuses its identity key, per-frame seal, and substream transport.
- **HW-accelerated Rust video codecs (no FFmpeg):** **`cros-codecs`** (Google/ChromeOS, VAAPI/V4L2 H.264/HEVC/VP8/VP9/AV1 dec + H.264/VP9/AV1 enc, ~1.1M downloads), **`yscv-video`** (pure-Rust H.264/HEVC/AV1 + VideoToolbox/VAAPI/NVDEC/MediaFoundation HW + `nokhwa` camera), **`rav1e`** (AV1 enc) + **`rav1d`** (safe `dav1d` AV1 dec), **`openh264`** (H.264). Android `MediaCodec` / iOS VideoToolbox for mobile HW.
- **Camera / capture:** `nokhwa` (desktop), the iroh team's **`rusty-capture`** (PipeWire/V4L2/X11/ScreenCaptureKit/AVFoundation), Camera2/CameraX (Android), AVFoundation (iOS).
- **Reference architecture (full P2P A/V pipeline in Rust over QUIC):** **`iroh-live`** (n0-computer) and its `moq-media` (capture/encode/decode/playout + **adaptive bitrate**), `rusty-codecs` (codecs + HW + `wgpu` render), `rusty-capture` — validates the per-track-stream + adaptive-bitrate design we adopt over our own direct connection.
- **Proven 1:1 P2P voice references the audio engine started from:** `voicemcu` (Opus over **unreliable QUIC datagrams**, `quinn`), `proscenium` (P2P voice over a dedicated QUIC protocol).
- **Transport shape:** native connect substream (Phase 1) / `quinn` **QUIC unreliable datagrams** RFC 9221 (Phase 2, preferred end state). **Congestion:** GCC-lite / AIMD for 1:1; `moq-media` adaptive bitrate as reference.
