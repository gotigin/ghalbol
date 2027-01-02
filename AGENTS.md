# AI agent guide — GhalBol workspace

**Read this file first** in a new session. Then **`docs/DESIGN.md`** before changing P2P, acks, invites, or persistence. Transport: **`docs/TRANSPORT.md`** — especially § **Connectivity lifecycle**, § **Network truth**, § **Asymmetric LAN↔WAN mux recovery**. UI shell: **`docs/MAKEPAD_UI.md`**. Names: **`docs/GHALBOL_BRAND.md`**. Makepad faces (selection / wrap / intent): **`.cursor/rules/makepad-layout-faces.mdc`**. Responsive (narrow **and** graceful growth on wide): **`.cursor/rules/responsive-graceful-wide.mdc`** · DESIGN § Always responsive.

**Names:** **Gotigin** = trademark. **GOTIGIN SOFTWARE & HARDWARE PRIVATE LIMITED** = company. **GhalBol** = communication brand (parallel to Kumkaj’s BOS brand). The shipping product is the **GhalBol messenger** under `apps/ghalbol/` (public app name GhalBol, `com.ghalbol`). Write the name as one word, **GhalBol**; “Ghal Bol” only in a title. UI is per-product; `ghalbol_core` is the shared communication logic stack. Identifiers (`ghalbol_*`, `ghalbol://`, on-disk names) stay one word.

**Connectivity policy (agents):** `docs/TRANSPORT.md` § **Connectivity lifecycle**, § **Network truth**, § **Parallel LAN + WAN transport**. Do **not** throttle coord bridge lookup or WAN recovery ticks because of informal “don’t flood” notes — throttle **storms** only. Register when **publishable endpoints change**, not every tick.

| Misread | Wrong agent behaviour (breaks WAN) | Correct meaning |
|---------|----------------------------------|-----------------|
| “Don’t register again and again” | Skip coord lookup or WAN recovery ticks | Throttle redundant **`POST /v1/register`** when endpoints unchanged (`should_throttle_register`); **force** register on endpoint change, failed register, handover, or bridge accepted |
| “Full eye on the network” | Register/coord HTTP on every tick; or tear down steady links | Continuous profile watch; register when **publishable endpoint changes** — not spam |
| “`if_addrs` shows Wi‑Fi / rmnet” | `profile=lan` minutes after mobile-data switch; wrong dial path | **OS default route** (`os=cell` / `os=wifi` in `Native/flow`) — TRANSPORT.md § **Network truth** |

## Golden rules

0. **Prime directive — instant call connect at any roster size.** Whenever two peers have *any*
 technically reachable path (LAN or coord bridge), a **voice/video call** must connect within a
 few seconds. **Text messaging** uses `ghalbol_delivery` (mailbox), not native-connect P2P.
 Coord upkeep serves **calls** and presence. See `text_transport.rs` and [DESIGN.md](docs/DESIGN.md) § Goals.
 **Censorship / blocked domains:** do **not** redesign delivery or coord. Always try **direct**
 first; the same server without its name, then the built-in Tor, only when failure is classified as
 censorship-shaped (not offline / local ISP breakage, never for loopback / LAN / IP-literal endpoints) — `ghalbol_core::reachability`,
 [docs/REACHABILITY_PLAN.md](docs/REACHABILITY_PLAN.md).
1. **`ghalbol_core` (Rust) owns all product logic** — crypto, keystore, **text** (`delivery_runtime`), **calls** (native connect), contacts, transcripts, invite codec. The app calls **`ghalbol_core::host`** in-process.
2. **`ghalbol_app` (Makepad 2) is the only GhalBol UI.** Screens, navigation, hub, composer, and delivery ticks. Hub peers are **Chats · Contacts · Invite · Settings** (+ Lock) — no More hub; selection is idle+active Overlay (`paint_nav_tabs`). Intent→face: navigate = `HubDestBtn`, submit = `Go`/`StackPrimaryBtn`, destroy = `Stop`. **Do not re-implement ack policy, outbox, or transcript merge in the UI.** The open room is **`host::set_open_room`**. App visibility (read gate) is **`host::set_app_visible`**. **Do not** HTTP coord lookup or register from the UI. Splash is `script_mod!`. Where Makepad 2 lacks a widget, fill the gap in Splash. See `docs/MAKEPAD_UI.md`.
3. **`docs/DESIGN.md` is canonical** for architecture; **`docs/TRANSPORT.md`** for transport and connectivity policy. Wire detail: `docs/GHALBOL_DM_MSG_V1.md`. Invites: `docs/GHALBOL_URI_SCHEME.md`. If code and agent-editable docs disagree, **fix both in the same change**.
4. **Guest scans host QR** — guest stores host `public_key_hex` and dials. **Host may have zero contacts** until first inbound. **Never** require mutual QR or “both sides need each other’s key from QR”.
5. **Do not stop / restart native connect on every contact change** — use `register_dm_peer` / `sync_contacts` hot-register only.
6. **One process.** The Makepad app and native connect share a process. **Lock** hides the hub and leaves the node running. **Log out** stops it. Do not start a second node for the same identity.
7. **E2E for all peer-key traffic** — Any product communication between two contacts must use **end-to-end** crypto tied to the device identity key and the peer’s contact identity wire. Includes: **text** (`delivery_msg_v1` on the mailbox), call signaling (`ghalbol_call_v1` + **transport KEM** `CALL_CIPHER_TRANSPORT_V2`), call **audio and video** media (`derive_call_media_keys_from_transport` + per-frame AES-GCM seal on `/ghalbol/call/*` substreams). Do **not** ship peer-facing plaintext payloads or disable media/signaling E2E for “performance” without an explicit product decision.
8. **Caching — immutable only on disk** — Persist to disk only data that is **user-owned and does not change meaningfully without user action** (keystore, contacts, transcript, preferences). If a value **can change** (coord presence, mDNS LAN port, bridge endpoints) and relying on a stale copy **could break chat or WAN**, **do not cache it** — refetch live (`GET /v1/peers/…`, mDNS events, bridge pending). In-memory session mirrors and short storm throttles are OK when cleared on failure. New cache only with an explicit documented exception in TRANSPORT.md § “Caching policy”.
9. **Avoid assumed timers for async P2P work** — When policy (A) depends on work with unknown duration, a worker (B) owns it until the stack reports an outcome; B **notifies subscribers** and A reacts **instantly** — never “wait N seconds then retry.” Timers only for guardrails (in-flight observation, storm throttles, keepalive, register dedupe). See [TRANSPORT.md](docs/TRANSPORT.md) § “Event-driven async — avoid assumed timers”.

## Repository layout

| Path | Role |
|------|------|
| `ghalbol_core/` | Rust library (`rlib`). Product logic. UI entry: `host` |
| `apps/ghalbol/` | Makepad 2 UI (GhalBol chat). Calls `ghalbol_core::host` in-process |
| `ghalbol_coord/` | Coordination + WAN call bridge |
| `ghalbol_delivery/` | Delivery server (text mailbox) |
| `tools/` | Per-product cargo entrypoints (`ghalbol-dev`, `ghalbol-windows-dev`, `ghalbol-android-dev`) |
| `dist/` | Packaged builds (windows, windows-dev, linux) — gitignored |
| `docs/` | Design + wire specs (source of truth with code) |
| `scripts/` | Shared build/pack tooling (`load-ghalbol-env.sh`, `desktop-ids.sh`, `windows-env.sh`, `package-windows.sh`, `build-msi.sh`, `build-msix.sh`, `build_android_app.sh`) |

**Workspace root** = directory containing root `README.md` and `Cargo.toml`.

## Architecture (one picture)

```text
┌──────────────────────────────────────────────────────────────┐
│  ghalbol_app — Makepad 2                                     │
│  Identity, hub, chat, invites, calls. Poll refreshes UI only │
│  MUST NOT: send acks, own outbox, merge transcripts          │
└────────────────────────────┬─────────────────────────────────┘
                             │ ghalbol_core::host
┌────────────────────────────▼─────────────────────────────────┐
│  ghalbol_core                                                │
│  delivery_runtime — text messaging                                │
│  native connect — voice/video calls (+ call signaling)            │
│  dm_event_handler, contacts, transcripts, invites             │
│  p2p_runtime                                                  │
└──────────────────────────────────────────────────────────────┘
```

## Where to put new code

| Concern | Owner | Primary files |
|---------|--------|----------------|
| Text send/recv, delivery acks | **Rust** | `ghalbol_core/src/delivery_runtime.rs`, `delivery_client.rs`, `delivery_read_acks.rs` |
| Call connect, signaling, media | **Rust** | `ghalbol_core/src/connect/` |
| Apply events → JSON stores | **Rust** | `ghalbol_core/src/dm_event_handler.rs` |
| Contacts / unread / preview / **`is_known` / `is_blocked`** | **Rust** (`contacts_v1.rs`); trust UI **Makepad** — `docs/DESIGN.md` § Contact trust |
| Transcript lines, `delivery` | **Rust** | `ghalbol_core/src/dm_transcript_v1.rs`, `dm_transcript_store.rs` |
| Invites format 2 | **Rust** | `connect_invite_v1.rs` |
| Hub, roster, which room is open | **Makepad** | `apps/ghalbol/src/app_open_room.rs` via `host::set_open_room`, only while the messages are in sight |
| Display ticks (no policy) | **Makepad** | transcript `delivery` rendered in the chat column |
| Start network / dm peers | **Rust** | `host::start_network` |
| Poll loop (UI refresh only) | **Makepad** | `App::drain_events` |
| OS network hints (Wi‑Fi link, default route) | **Rust** | `android_network.rs`, `linux_network.rs`, `windows_network.rs`, `network_transport.rs` |
| New-message notifications | **Rust** | `message_notify.rs` (fired from `dm_event_handler` when unread bumps; cleared by `set_open_room`); a computer posts them through `desktop_notice.rs` (`linux_notice.rs`, `windows_notice.rs`) |
| One running copy on a computer | **Rust** | `one_copy.rs`; the app asks `host::is_first_copy` before it opens a window |
| UI words, notification words, error/status translation | **Rust** | `ghalbol_core/translations/<code>.tsv` (every key in every pack), `ghalbol_core/src/i18n.rs`; app calls `i18n::tr` / `shown` / `shown_error` — never a bare English literal on screen |
| Android camera (calls + QR scan), document picker reads | **Rust** | `android_camera.rs`, `android_qr.rs`, `incoming_call_android.rs` (`read_content_uri`) |

## Message state (do not break this)

Read **`docs/DESIGN.md`** before touching acks, ticks, the open room, or transcripts — especially **Truthful ticks**, **Room open, leave, and read acks**, and **Transcripts**.

- **Recipient decides** delivery/read; sender never invents ticks or sends `ack_request`.
- **Truthful UI only** — show `delivery` / read ticks after native transcript patch on poll; never optimistic UI state.
- **No sync between devices** — each side has its own transcript; disagreement is normal until acks arrive.
- **Delivery always** (`ack_received`); **read only** when the hub has the room open for **new** inbound and the app is visible (Android).
- **After leave:** no **new** `ack_read` for **new** mail; **must keep** retrying `ack_read` for messages seen while the room was open until the sender confirms.
- **Hub room close:** `host::set_open_room(None)` — leave drain runs in native.
- **Hub room open:** `host::set_app_visible(true)` when resumed (Android) then `host::set_open_room(Some(peer))` — native opens the read gate then the foreground room.
- **Android inactive:** `host::set_app_visible(false)` — no new read receipts; do not clear the open room solely because the app is backgrounded.
- **Linux desktop:** do **not** treat brief focus loss as leaving the room or turning the read gate off while the chat pane is open. Open order: visible, then `set_open_room(peer)`.
- **Makepad poll refreshes UI only** — never sends acks. Ack transmission does not depend on poll.
- **Read acks are near-single-shot:** one immediate `ack_read` per text id in-room, then ~1 s retries **only until** peer `ack_received` confirms — see DESIGN.md § Room open. Duplicate `ack_read` floods are **bugs**.
- **Transcript load:** merge **peer id + public key** conversation keys so chat is not empty while the roster preview exists.

## Process

Native connect runs **in the same process** as `ghalbol_app`. `host::unlock` installs the identity. `host::start_network` starts the node. `host::poll_event` lets the UI refresh.

**Lock** keeps the node running. **Log out** calls `host::lock`, which stops the node.

## Build & run

```bash
# Local dev servers — development builds talk ONLY to these (dev = local, release = production)
scripts/dev-servers.sh up      # ghalbol_coord 127.0.0.1:18865 + ghalbol_delivery 127.0.0.1:18870, data in .dev/
scripts/dev-servers.sh down    # stops only what `up` started
scripts/dev-two-window-proof.sh  # two dev app windows text each other via these servers — README § Two-window proof

# App aliases (from any directory in the workspace)
cargo ghalbol-dev              # desktop live-dev (hot reload + F12 Tweaker)
cargo ghalbol-windows-dev      # Windows dev .exe → dist/windows-dev/
cargo ghalbol-android-dev      # Android debug APK

# Direct cargo
cargo run -p ghalbol_app
cargo test -p ghalbol_core
cargo test --workspace                                   # everything CI tests (Linux)
cargo check -p ghalbol_app --target x86_64-pc-windows-gnu # Windows (CI)
./scripts/check_android.sh                               # Android, as cargo-makepad compiles it (CI)

# Packaging
./scripts/package-windows.sh          # production Windows folder → dist/windows/
./apps/ghalbol/scripts/msi.sh         # per-user MSI → dist/GhalBol-<ver>.msi
./apps/ghalbol/scripts/msix.sh        # Store MSIX → dist/GhalBol-<ver>.msix
./scripts/package_linux_release.sh    # Linux tarball
./scripts/package_linux_deb_rpm.sh    # .deb and .rpm from the same build → dist/
./scripts/package_arch.sh             # Arch Linux package (makepkg) → dist/
./scripts/build_android_app.sh        # Android (cargo-makepad; --release / --aab for Play)
```

CI (`.github/workflows/ci.yml`) builds with `-D warnings` on Linux, Windows and Android — a warning anywhere fails it. `packages.yml` builds, installs and starts the Linux packages and the Store MSIX when packaging files change. `cargo check` of the app **bin** for Android always fails (`main` not found); use `scripts/check_android.sh`.

Per-app env: `apps/ghalbol/env/{development,production}.env`, baked by `apps/ghalbol/build.rs` into `$OUT_DIR/ghalbol.env` (`GHALBOL_ENV`, else the Cargo profile) and loaded once at startup by `load_env_once` in `main.rs` (process env → optional `env/.env.<profile>` → baked). **Dev = local, release = production:** `build.rs` fails the bake unless production has only `https` / `wss` URLs on `*.ghalbol.com` (no `GHALBOL_COORD_DIAL` / `GHALBOL_DELIVERY_URL_LOCAL` / `GHALBOL_COORD_INSECURE_TLS` / `GHALBOL_COORD_URL` / `GHALBOL_COORD_BASE`) and development only `http` / `ws` on loopback / RFC 1918 (`GHALBOL_DEV_HOST` swaps 127.0.0.1 at build time). `load_env_once` hands the compile-time profile to core (`host::install_build_profile`); core (`endpoint_policy.rs`, `endpoint_guard.rs`) then ignores endpoint overrides in release builds and refuses policy-breaking coord / delivery / bridge URLs in both. Never point a dev build at production or a release build at a local server — see `env/README.md`. `GHALBOL_APP_ID` picks the data namespace (`host::default_app_namespace`). Keep `build = "build.rs"` inside `[package]` of `apps/ghalbol/Cargo.toml` — cargo-makepad's Android wrapper needs it. Scripts export the env via `scripts/load-ghalbol-env.sh`.

Linux debug data: `~/.local/share/com.ghalbol.debug/` (release: `~/.local/share/com.ghalbol/`).

## Anti-patterns (do not reintroduce)

- **Rust warning suppressions** — no `#[allow(dead_code)]` / `RUSTFLAGS=-A warnings` to hide build warnings; delete unused code or wire it up.
- **Renaming protocol strings as "cleanup"** — Noise prologue, HKDF / AAD info, signing domains, `ghalbol.share` values, mDNS service names and on-disk folder names are protocol and storage formats. Changing them breaks every existing peer, server and keystore. The `ghal_bol` → `ghalbol` rename did exactly that; `LEGACY_KEYSTORE_V1_AAD_PREFIX` (`keystore_v1.rs`) and `LEGACY_UI_DATA_DIR_NAME` (`app_paths.rs`) keep old data working and must **not** be "fixed" to the new spelling.
- Mutual-QR requirement or “both need each other’s public key from QR”.
- UI filtering that drops inbound events.
- Hub `stores_updated` → full roster reload storm (preview debounce on inbound text; **roster** bump on `peer_identified` only — not every text).
- Restarting full native connect on each contact upsert.
- Sender sending `ack_request`.
- In-room **only** `ack_read` with **no** `ack_received`.
- Read-ack **burst/upkeep storms** (retry every poll tick, emit every wire ack to UI, `stores_updated` on no-op patch).
- **Outbox burst double-send** — `resync_outbox_burst_for_peer` must skip rows sent within `OUTBOX_RESEND_INTERVAL_MS`; backlog/new rows still drain on stream-open.
- **Dual transcript writers** — opening the chat file outside `dm_transcript_store`.
- **Unencrypted private data on disk** — anything a person wrote, received or named goes through `local_store` / `local_media` (`docs/DESIGN.md` § Encrypted storage), never `fs::write`.
- Empty reload that clears the open chat when a merged load returns 0 rows during same-room refresh.
- Contact trust UI that changes **ack policy**, **foreground order**, or blocks **`ack_received`** for `is_known: false` peers — see DESIGN.md § Contact trust.
- A second UI stack or out-of-process RPC for the Makepad app.

## Debugging checklist (one message, two devices)

**Logs:** In-app App log shows `Native/flow` connectivity snapshots every ~30s and numbered `P2P` `step=` journey lines. Full native detail on stderr/logcat: `grep ghalbol`. Optional: `GHALBOL_VERBOSE_LOG=1` before start.

**Dial — parallel LAN + WAN:** On Wi‑Fi, coord/bridge and mDNS/direct TCP **both run** for configured contacts (TRANSPORT.md § “Both links active”). **`profile=lan` vs `mobile-data` follows OS default route** (`os=` in `Native/flow`).

| Step | Sender | Receiver |
|------|--------|----------|
| 1 | `send_text_dm queued` | — |
| 2 | `peer_connected` / `chat_ready` on poll | same |
| 3 | — | inbound text + `ack_received sent` |
| 4 | poll: `ack_received` → outbound `delivered` | `stores_updated` on poll |

| Symptom | Check |
|---------|--------|
| `queued` forever, no `chat_ready` | peers registered? guest has host `public_key_hex`? `host::start_network`? |
| Receiver gets text, sender no tick | delivery ack logs? stale open-room suppressing delivery? |
| Many `ack_read` same `ref=` | Broken confirm loop or retry throttle — DESIGN.md § Room open |
| Blue tick missing | Sender not getting `ack_read`; room open + visible? |
| False blue tick | Read-ack seed without `received_at_ms` or past `chat_room_exit_at_ms` |
| Read tick missing after leave | Leave drain: `set_open_room(None)`; queue not cleared |
| Hub preview OK, chat empty | Transcript key split; merged load (peer id + public key) |
| Ticks without peer ack | Fake state — Makepad must not promote |
| Wire OK, empty roster | unlock then `host::start_network` with `app_namespace` |
| Host no contact after scan | `peer_identified` / inbound text → roster bump |
| Call still active after window close | `host::end_call`; node shares the process |
| Wrong `profile=` / missing `os=` | Rebuild; `os=wifi\|cell/…` must flip ~1s — TRANSPORT.md § Network truth |
| Password asked although **Don't ask on this device** is on | app log: `device key: …` — the system's key store is closed, empty or missing; after Lock or Log out it is meant |
| Coord lookup 404 | Peer not on coord yet |
| "Wrong password" for a keystore that used to unlock | Pre-rename keystore — `keystore_v1.rs` must still try `LEGACY_KEYSTORE_V1_AAD_PREFIX` |
| Empty roster after an upgrade | Pre-rename `ghal_bol/` store folder — `app_paths::ui_data_dir` adopts it |
| Coord register / bridge 401 after an upgrade | Server older than the client's signing domains — redeploy coord + delivery from the same commit |
| Android: read on screen, sender single tick | `set_app_visible(false)` while backgrounded; resume must reopen the read gate |
| Android: no messages after reboot or update until app opened | Activity is the process and the key is locked; `GhalbolBootReceiver` posts a "tap to open" notification (id 71002). Android 10+ forbids the app opening itself |
| Android: no messages with screen off | The phone paused the app. App log: "the phone paused the app for … s" (`background.rs`); Settings → "Messages and calls with the screen off"; [PRODUCTION_RELEASE.md](docs/PRODUCTION_RELEASE.md) |
| Android: squares instead of letters | A font in the package did not open: `app_unpack_asset` in `main.rs`, `tools/font-pack` (`cargo test -p ghalbol_font_pack`), or it is missing in `font_assets` |
| Linux: quiet after login | Autostart `~/.config/autostart/com.ghalbol.desktop` starts `ghalbol-app` (release builds only — dev builds never install autostart) |
| Linux: click on a notice does not raise the window | `linux_notice.rs`; Makepad built without `patches/makepad/linux_raise_window.rs.patch` (`cargo ghalbol-dev` and the package scripts apply it) |
| Windows: the app does not start, or asks for `libstdc++-6.dll` | Built without `windows_ensure_toolchain` (`scripts/windows-env.sh`), which puts the C++ library into the program. `wack-precheck.sh` finds it |
| Windows: the app closes at the start on a virtual or remote computer | Makepad built without `patches/makepad/windows_start_without_graphics_card.rs.patch`: without a card with Direct3D 11 it draws with the processor |
| Windows: notices although GhalBol is in front | Makepad built without `patches/makepad/windows_front_by_click.rs.patch`: a click into the window counted as leaving it |

## Doc index

| File | Use |
|------|-----|
| `docs/DESIGN.md` | Layers, ticks, room open/close, transcripts, trust |
| `docs/MAKEPAD_UI.md` | Makepad 2 shell (`ghalbol_app`) |
| `docs/IDENTITY.md` | Local identity model |
| `docs/MULTI_ALGO.md` | Multi-algorithm identity wire |
| `docs/GHALBOL_DM_MSG_V1.md` | Wire + ack kinds + upkeep |
| `docs/GHALBOL_URI_SCHEME.md` | QR / `ghalbol://` invites |
| `docs/GHALBOL_VOICE_V1.md` | Call signaling |
| `docs/GHALBOL_CALL_NATIVE_V2.md` | Native voice engine |
| `docs/GHALBOL_VIDEO_NATIVE_V1.md` | Native video engine |
| `docs/COORDINATION_SERVER.md` | Coord server |
| `docs/TRANSPORT.md` | Native transport policy |
| `docs/REACHABILITY_PLAN.md` | Other ways to the same coord/delivery when they are blocked: without the name, Tor in the app |
| `docs/IPHONE_PLAN.md` | iPhone version: plan and gaps, not started |
| `docs/README.md` | Full doc index |
