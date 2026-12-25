# Makepad 2 UI

`ghalbol_app` is the **Ghal Bol** messenger UI. **Ghal Bol** is the brand (not a camel-case “GhalBol”). It is Makepad 2: Splash `script_mod!`, `Script` / `ScriptHook`, and `AppMain::script_mod`. Face and shell lessons follow the same Makepad truths shipped in the Kumkaj sibling workspace (idle/active Overlay selection, intent→face, 720 breakpoint chrome) — see [`.cursor/rules/makepad-layout-faces.mdc`](../.cursor/rules/makepad-layout-faces.mdc). Each product keeps its own copy of faces; there is no shared UI crate.

The dependency is pinned in `apps/ghalbol/Cargo.toml` to a Makepad git revision (`makepad-widgets` 2.0.0; `scripts/build_android_app.sh` installs `cargo-makepad` from the same revision).

Screens call [`ghalbol_core::host`](../ghalbol_core/src/host.rs) in-process. Ack policy, outbox, and transcript merge stay in `ghalbol_core`.

Where Makepad 2 still lacks a widget or platform affordance (for example a native navigation rail), the shell fills the gap with Splash layout primitives (`SolidView`, `ScrollXView`, buttons) so product behaviour stays complete.

## What the shell does

Debug builds use the `com.ghalbol.debug` data directory.

**App icon / launcher:** Brand art is `docs/assets/app_icon.png`. Sized copies live under `apps/ghalbol/resources/` (`icon_{32,64,128,256,512,1024}.png`, `icon.ico`) and Android `resources/android/res/mipmap-*/ic_launcher.png` plus the start picture `drawable-nodpi/launch_logo.png`. The Android pictures have transparent corners; black ones show as a dark square on the light start picture, above all while it fades. The start picture shows the icon at 136 dp, the same as `drawable-v31/splash_icon.xml` on Android 12 and newer, where the system cuts it to a circle. The custom Android manifest sets `android:icon` / `android:roundIcon`; launch theme uses `makepad_launch_background`. Desktop window icons come from `MAKEPAD_APP_ICON_*` in `.cargo/config.toml`. Linux `.desktop` install writes `~/.local/share/icons/hicolor/128x128/apps/com.ghalbol*.png`.

- Create, import a private key, open a copy of the account, unlock, open with the private key when the password is forgotten (**Forgot password?**), or delete the device identity.
- After a newly generated identity, choose how to get it back: a copy in the Google backup, a file, both or none ([ACCOUNT_COPY.md](ACCOUNT_COPY.md)). Files are saved and chosen with the system's file dialogs. An account file that was chosen, or a copy that came back from Google, turns the first screen into **Welcome back**, which asks for its password.
- Start native connect and register saved contacts.
- Hub chrome: **≥720px** desktop = side rail + list/room (or peer pane); **&lt;720px** = scrollable bottom peer chips + stacked list/room. Until the first resize, the shell assumes the design desktop width so the rail is not hidden. Room stays hidden until a contact is opened. When a phone is turned upright, an open chat stays and takes the whole screen; Back leads to the list. Long lists, transcripts, sheets, peer panes, and unlock **scroll** (see Scrolling below).
- **Graceful growth (Gotigin-wide):** phone-safe stacking must unlock on wide content — Fit chip / short paired toolbars that fit one desk line **must** be one line. Forever-`Down` with empty horizontal space at 1280+ is a bug ([DESIGN.md](DESIGN.md) § Always responsive · [`.cursor/rules/responsive-graceful-wide.mdc`](../.cursor/rules/responsive-graceful-wide.mdc)). **Exceptions** (user-owned density and other intentional stacks — mostly obvious; still take care; if unsure leave alone). Verify 320–390 **and** 1280 / 1920.
- **Hub peers (no More hub):** **Chats · Contacts · Invite · Settings**, plus **Lock** chrome. Peers are roots (`set_hub_tab`); sheets drill down with Back / hub history. Selection is Overlay **idle + active** faces (`RailTab`/`RailTabOn`, `NavChip`/`NavChipOn`) painted from `hub_tab` via `paint_nav_tabs` — Makepad `Button` has no selected bit. Nav WebP marks live under `apps/ghalbol/resources/nav/`.
- **Hub list AppBar** (Chats): title **Ghal Bol** on its own row, then a full-width **`ActionBar` / `HScroll`** of labeled shortcuts (New chat, Invite, Join, Scan, Delivery, Lock on narrow). Do **not** put the title beside the scroller in one `flow: Right` row — on Android that leftover-width layout disables horizontal pan. The strip must pan when actions overflow. Wide layout also keeps **Lock** on the side rail.
- **Back / forward** (mouse side-buttons, Android system / gesture back via `Event::BackPressed`, Escape, Alt+Left / Alt+Right, on-screen Back): one shared `navigate_back` / `navigate_forward` over a browser-style hub history stack (`hub_tab`, open room, sheet page). Opening a tab, room, or sheet pins the UI underneath then pushes. Back/forward only walk that stack (skipping no-op duplicates). Guards outside the stack: active call (`call_back_nav`), the first choice of copies (must be answered), and Lock. While the app is locked only the password screen and a call may show (`screen_allowed`, and `hold_lock` after every event); Back closes "Forgot password?" or the delete question there, otherwise it leaves the app; finished jobs wait, and chats, contacts and sheet texts are wiped from the hidden screens. The identity and storage keys stay in memory, because messages and calls keep coming in. A shown private key leaves the screen when the screen changes or the app goes to the background (`hide_shown_key`), and typed passwords are emptied when their page closes. Incoming rings decline on back; a call being dialled or connected shrinks to the small window on back, and never hangs up. An open soft keyboard is closed first, as in other apps. On Android, Makepad's surface swallows the Back key while it has key focus, so `scripts/apply-android-ux-bridge.sh` lets that key through to `onBackPressed`. The script also drops a queued "show keyboard" request once the keyboard is down; without that the first Back leaves the keyboard up. With a call on, back at the root does nothing. At hub/identity root, mouse/Android back quits (Escape / Alt+Left do not).
- **Real keys on Android** (Bluetooth or built-in keyboard): the on-screen keyboard takes the press and writes the letter; a release that still reaches the app writes nothing (`apply-android-ux-bridge.sh`).
- Chat list with unread counts and availability text. Roster rows are rich `RosterRow` views (avatar initial, title, status, preview, Unknown chip, unread badge); **blue wash** for unread, **green wash** for the open room. Tap opens via `roster_list.on_item_tap` (rows have **no** `cursor`/Button — a drag scrolls, a plain tap opens). An empty list shows “No chats yet” with the next step; a search with no match shows “No matches / Try a different search.” In `roster_list.on_render` the empty view and the row loop are **two statements** (`if … { View{…} }` then `for …`): written as one `if … else for …` at the end of the closure, the empty view was dropped — a new identity saw a blank list and a search with no match kept the old rows. A highlighted roster row is not an open room (`host::set_open_room`).
- **All / Unread / Your turn** (`roster_filters`, `app_chat_list.rs`) stand under the search field and go away while somebody searches: a search looks at everybody. “Your turn · N” holds the chats where the other person wrote last, also those already read. It is kept as `your_turn` on the contact, on this device only; nothing about it is sent. A message or a reaction of one's own ends it, and so does “No reply needed” under a row, until they write again. Contacts saved by an earlier version start with the unread ones. A tap on “No reply needed” leaves the chat closed and its unread count alone.
- Chat room AppBar: **back · title** on one row; **call / video / ⋮** in an **`HScroll`** strip under it. The ⋮ menu covers Voice call / Video call / Share invitation / Join someone / Add contact / Rename / Hide my address (with a red warning under the switch) / Block / Report / Remove contact / Show only this chat / Lock. Add contact shows only for people who are not contacts yet; Rename, Hide my address and Remove contact only for contacts (`app_contact.rs`). Rename opens a page with the present name in the field, ready to type; Enter saves too. Remove contact asks first; it removes the contact, its unsent text and the ways Back to its chat, while the messages stay on the device. The menu sits below the bar, is as tall as its rows and scrolls when the window is shorter (`FitBound.Rel{base: Base.Unused}`). The same switch for everyone is in Settings. Trust banner (Add / Block) while `is_known: false`. Titles are **`Label`** (not `Selectable` — that steals IME focus).
- Bubbles: Flutter chat chrome — **outgoing** right-aligned (`align.x: 1`) with **left gutter ~48** / right ~8; **inbound** left-aligned with **right gutter ~48** / left ~8. Chip is **`width: Fit{max: ~280}`** (content-sized), never a shared full-width slab. Body + meta row (time sent + ticks, at the end) inside the chip; a row without a time shows **You** / the peer name. A **DayMark** stands above the first message of each day: Today, Yesterday, a weekday, else the date (`ghalbol_core::chat_time`, device time zone, app language). Delivery ticks use **FA PUA single glyphs** on WorldFonts (`\uf111` pending, `\uf00c` sent, `\uf560` check-double for delivered/read, `!` failed). Do **not** use Unicode `✓✓` — NotoSans has no ✓ so it falls through to two wide FA checks with a gap. **Failed / mailbox-expired** outbound text, voice, and attachments (with a local file) show `!` and **Tap to resend** (new upload — never extend after expiry). Attachments: Download / Open / Save. Voice bubbles tap to play. In-call **Flip camera** (Android) toggles front/back.
- Share an invitation (link and QR). **Invite** shows a real QR image and the https link with **Copy link**. **Scan QR** opens a sheet with a continuous live camera preview until a code is read or you go Back. **QR picture** (Invite peer) reads a code from a PNG or JPEG (Android: system document picker). Paste an invitation link; the same field takes a bare public key. Your own invitation adds nobody and says so (`host::is_own_key`); an own entry from an earlier version shows only when it holds messages. Every sheet opens with empty fields, unless it fills them itself. **New chat** and **Add contact** open the Invite pane, which has all of these.
- Password and private-key fields use Makepad `is_password` masking plus a **Show** / **Hide** control (`toggle_is_password`). Makepad does not ship a built-in eye glyph on `TextInput`, so the shell fills that gap beside each secret field. Turning a phone applies the screens anew, so the app says again which fields are passwords (`mask_fields_again`).
- **Show only this chat** (⋮ menu, `app_only_chat.rs`) is for handing somebody the phone: the open chat fills the window, to read only. Photos open, voice notes play, a quote jumps to its message and calls can still be answered. There is no list, tab, menu, message box, message option, Back into other chats, photo saving, opening of files, download or sending again. Whatever else would open something (a tapped notice, an invitation link, a finished job) waits for the password. **Unlock** in the title row is the ordinary lock and its password screen, "Forgot password?" included, so the owner always gets in; **Back** there returns to the one chat. Files stand without their buttons. Notices and calls name nobody but the person of the open chat (`host::name_only`): others stand there as "Ghal Bol", and a call from them can still be answered or declined. The state (`App::only_chat`) is in memory only: an app that starts again asks for the password. `screen_allowed`, `hold_lock`, `open_page` and `show_sheet` enforce it; anything new that opens a screen or changes the chat must go through them. New messages of this chat are marked as read, as in any open chat.
- Voice call and video call. Dial / accept / end open the call screen **immediately** (not on a later poll). See [Call screen](#call-screen). Video dials advertise `media: audio_video` + `video_engine: native_v1`. Answering a video call turns the camera on, as dialing one does; the camera never opens while a call is still ringing. **Accept / Decline** appear only on an **incoming** ring — never on the caller’s dial (`Calling…`). An incoming call plays a tone; a phone rings with its own ringtone and vibration, within its silent and do not disturb settings. An outgoing call plays a short ringback until it connects. **Speaker** routes the Android earpiece or loudspeaker; on the desktop it turns call playback on or off. **Add** marks an unknown contact as known. **Block** blocks the open chat. Sending a message also marks that contact known.
- Show the private key, look after the copies of the account ([ACCOUNT_COPY.md](ACCOUNT_COPY.md)), change the app password. Copying the public key is here too. Screens an ordinary user needs (Contacts, Invite, Blocked) go by names and invitations and do not mention keys. **Copy** (invite link, public key) uses the desktop clipboard tools on Linux, else Makepad's clipboard.
- New-message notifications come from `ghalbol_core` (`message_notify.rs`) whenever inbound mail bumps unread: one per chat, body "New message" / "Voice message" / "File" (never the text), replaced by newer mail and removed when that chat opens. A call nobody answered leaves "Missed Voice call" / "Missed Video call" of its own beside it. A tap on either opens the chat (`host::take_tapped_chat`), after the password if the app is locked. Linux uses desktop notifications; Android posts to the app's notification channel.
- Delivery storage and in-app log. **Contacts** is a list of the known contacts by name; a tap opens the chat, where the ⋮ menu renames and removes. **Blocked contacts** has an **Unblock** button beside each person, the only way to lift a block. Pages that are a list (`show_sheet_button`) have no button at the bottom. About saves availability: Available, Busy, Away, In a call, Clear, or custom text (64 characters).
- Terms, help, reports (`app_help.rs`): the first screen shows "By continuing, you accept…" with links while there is no identity yet. Settings ends with Help, Terms, Privacy, Open-source licences and the version. **Report** in the ⋮ menu and "Ghal Bol had a problem" (shown only while a problem note exists) open the person's mail app with a prepared mail; the app sends nothing itself. Web pages and mails open through `ghalbol_core::links`, because Makepad's `open_url` does nothing on Linux, Windows and Android.
- Problem note (`ghalbol_core::problem_note`): a panic writes version, system and source location to `problem_note.txt`, never the panic's message, which could hold private data.
- **Voice note** (`app_voice_note.rs`): hold the microphone, let go to send, let go beside it to throw the note away. A slide up to the lock above the microphone, or a short tap, records on without the finger: Discard · elapsed · **Stop** · Send. Stop keeps the note in that bar: Discard · **Play** · length · Send. It is only in memory (`VoiceNotes::waiting`, one per chat), it is not written to the device, and nobody is told of it. It waits in its chat while other chats are open; opening another chat, an incoming call, “Show only this chat” and the two-minute limit also stop a recording and keep it there. Locking or leaving the account forgets it. One that cannot be sent goes on waiting. Under ~400 ms: “Recording too short”. A slide that begins on the microphone is not the swipe back from the edge of the window (`on_microphone`). Tap a voice bubble to play it. A finished inbound playback sends a played receipt.
- **What came of an action** (“Saved to …”, “Recording too short”, a message that could not be sent) stands over the end of the chat for some seconds, longer for more words, errors in red (`show_call_line`, `show_chat_error`, `paint_chat_notice`). It moves nothing and takes no taps. The line above the oldest message is only for the call and the mailbox: whoever reads the newest messages doesn't see it.
- Chat status chrome uses `host::delivery_offline_hint`: queued mail, no network, local/captive network, likely Ghal Bol blocking, or alternate path. It does not treat every mailbox error as censorship.
- Choose a file to send (desktop picker; Android system document picker — `host::send_picked_attachment` copies the `content://` file into app storage first). Attachment bubbles: Download / Open / Save. A large file shows how far it is (`ChatLine::transfer`, `chat_helpers::transfer_words`); holding the message offers Pause / Continue / Cancel. A large photo shows its small copy (`ChatLine::photo`) until it has arrived.
- Older messages: **Older messages** chip, plus auto-load when the transcript is scrolled to the top. Opening a room and anything the person sends (text, voice, file, photo) go to the newest message. What arrives moves the view only when already near the end; scrolled up, `newest_button` over the chat goes there and shows how many arrived (`sync_newest_button`, `Fresh`). Poll refreshes the open transcript only when `host::transcript_revision` moves. Where the chat stands is decided in `chat_scroll.rs`: going to the end, or keeping one message in its place (older messages loaded, a photo closed, photos above that got their real size), is repeated each frame until the height of the chat stays the same, because texts and photos get their heights over several frames; touching or scrolling the chat ends it.
- Rows of `chat_log`: `render()` reuses the row drawn at the same place before, and a property that the new row does not name keeps its old value. Every kind of row therefore names all that another kind changes (margin, padding, flow, align, visible, tick color); otherwise a chat opened after another one shows hearts on the wrong side, bubbles that touch, or no ticks.
- The unread count of the open chat is cleared whenever the room is entered again (`enter_room`), also after unlocking and after coming back from another page.
- **Language** — worldwide catalogue (India Eighth Schedule + state languages, South/East/Southeast Asia, Middle East, Europe, Africa, Americas) with native names and English glosses, grouped by region. Bundled Noto script fonts (`resources/fonts`) plus Makepad LXGW WenKai cover Devanagari, Bengali, Tamil, Telugu, Gujarati, Kannada, Malayalam, Gurmukhi, Odia, Arabic, Hebrew, Thai, Sinhala, Myanmar, Khmer, Lao, Tibetan, Ethiopic, Thaana, Georgian, Armenian, Meetei Mayek, Ol Chiki, and CJK. Every catalogue language ships every UI string: the packs are `ghalbol_core/translations/<code>.tsv` (`en.tsv` is the source; `es-MX`, `yue`, `gom` read `es`, `zh-Hant`, `kok`), shared with the engine's notifications. Engine errors and status lines stay English in code and are translated at the screen (`i18n::shown` / `shown_error`: a `msg_*` key with the exact English, else only its `err_*` kind, with the English detail in the app log). New string → add the key to `en.tsv` and every pack, then `cargo test -p ghalbol_core --lib i18n`. Preference is saved.

## Call screen

Rule: a gesture people know from other call apps does the same thing here. Anything extra goes on top of it, never in its place.

| Gesture | What it does |
|---|---|
| Tap the small picture | It and the big one change places |
| Drag the small picture | It follows the finger and settles in the nearest corner |
| Tap the big picture | Buttons hide or come back; they also hide by themselves after 5 s in a connected video call |
| Double tap the big picture | It fills the screen, or shows whole again. Each side keeps its own choice during the call. Every picture starts whole: nothing is cut unless the person asks for it |
| Chevron, system back, or pull the big picture down | The call shrinks to a small window over the app, which stays in use |
| Tap / drag the small window | Back to the call / move it to another corner |
| Two-halves button | Both people the same size; tap one to make it big |
| Full-screen button | Desktop: the window fills the monitor, and again to go back. Android: the same as a double tap; the system bars go away with the call buttons |

- `call_stage.rs` (`CallStage`) draws both people, one quad each, straight from the I420 planes on the GPU. The space around a whole picture is a soft copy of that picture. `Arrange` is the pure layout and has the tests; moves last 0.24 s. A new picture repaints the pass, it does not lay out the window again.
- `app_call.rs` holds the state (`CallScreen`), the buttons and the small window. It reads `host::call_view()`. `call_button.rs` is the round button with its word.
- `call_view` lies over the other screens (`body` is an `Overlay`). Shrunk, only the stage is shown, and it takes touches only on the small window.
- The own picture is mirrored for the person themselves (front or desktop camera). The other person gets it unmirrored.
- **Direct** stands first in the status line, which has the full width under the buttons, when the media goes straight between the two devices, not over the bridge.
- The line says **Video call** while either camera is on and **Voice call** when both are off, so both devices say the same. The screen follows the same rule: with both cameras off it is the plain voice screen. In the chat, a call in which a camera was ever on is listed as a video call.
- When nothing arrives from the other side the line says **Connecting** and the buttons stay in sight.
- A side whose camera is off, or that has sent no picture yet, shows its avatar. Never draw the empty planes: zeroes in YUV are green.
- A voice call shows the avatar, and its buttons never hide. **Camera** turns it into a video call.
- End call ignores presses for 0.8 s after Accept, so a double tap on Accept cannot hang up.
- QR scanning is refused during a video call (one camera), and voice notes during any call (one microphone).
- Test: `scripts/dev-two-window-proof.sh --call video <dir>`.

## Incoming calls on Android

- `GhalbolCallActivity` (`patches/makepad/`, plain Android views) rings and, while the app is not on the screen, posts the notice. A dark or locked phone opens it as a page over the lock screen (`USE_FULL_SCREEN_INTENT`): name, Accept, Decline, then End, Mute and Speaker. **Never let the Makepad activity show over the lock screen**: it has the chats.
- A voice call can be held without unlocking. A video call asks for the phone's unlock before it is answered. Once the phone is unlocked the page opens the app's call screen.
- **Permissions are asked for when they are first needed**, never at the start: the microphone at the first call or voice note, the camera at the first video call or scan, notices when the chats first open (`host::ask_for_media`, `host::ask_for_notices`). `App::ask_first` keeps what was tapped and goes on with it after the answer, also after a "no". The call page asks by itself; over the lock screen it first asks for the phone's unlock, because Android shows no question there. Android 14 can turn calls over the lock screen off for an app; then the app opens that settings page once.
- **A call without the microphone** says so above its buttons (`call_not_heard`), and Mute shows as off. A tap on either asks again; when Android answers by itself, because it no longer asks, the app's page in Android's settings opens. Allowed there or here, the sound starts within two seconds.

## First start on Android

- The graphics driver compiles a program for every kind of thing the app draws, once per device: after an install, for the changed ones after an update, for all of them after an Android update. On an old tablet one takes seconds.
- The first screen waits only for the programs it draws with. Threads compile them (`patches/makepad/first_screen_shaders.rs.patch`, up to four, one core stays free), and the others afterwards, behind the open app. A later screen that is opened before its programs are ready appears in parts.
- The start picture (the "cover") lies over the app's own surface from `onCreate` until the first frame is drawn, on every start, because that surface is black until then. The bridge script stops the build when it can't put it there.
- While the first screen waits longer than 0.7 s, the cover shows `first_start_note` and a bar (`MakepadShaderCompileScreen.java`). Its language comes from `ghalbol_notice_texts.tsv`, so it is right on the very first start too.
- The log has one line per program: `Shader 12 (7889 + 8425 bytes) compiled in 340 ms, for this screen`. **Loops are what an old driver finds hard**: the text program had some for a way of drawing letters that Android never uses, and one took 45 s (`patches/makepad/android_text_without_curves.rs.patch`). To see the threads work on Linux: `MAKEPAD_SHADER_THREADS=1`, with `XDG_CACHE_HOME` set to an empty folder and `MESA_SHADER_CACHE_DISABLE=true`.

## Android chrome (safe area + keyboard)

- **Safe area:** root screens (`identity_view`, `hub_view`, `sheet_view`, `call_view`) pad with `mod.widgets.SAFE_INSET_PAD_{TOP,BOTTOM,LEFT,RIGHT}` so content clears the status bar / gesture nav. Makepad updates those heap values on `WindowGeomChange`.
- **Keyboard:** Messages must stay **above** the IME, never under it. `Window` body sets `keyboard_resize: true` so the IME **reflows** the hub (`chat_log` shrinks; `chat_bar` + composer stay visible above the keyboard). Do **not** use the default `KeyboardView` **pan** (that shoved the top bar and messages off-screen). Android 11 and newer **must** use `windowSoftInputMode="adjustNothing"` with that pairing (older ones `adjustPan`, set at start: there only it reports the keyboard, and nothing pans because the surface fills the window) — `adjustResize` plus `keyboard_resize` double-shrinks the surface and makes the IME dance on scroll. On IME show, pin `chat_log` scroll to the bottom so the latest messages remain in the shrunk viewport. IME appears only when a field is focused, and a finger focuses a field when it taps, not when it lands (`text_input_focus_on_tap`), so a scroll may start on a field; scrolling or swiping leaves the keyboard open, only a tap outside the field closes it (so nothing may take the key focus when a finger lands: `grab_key_focus: false` on the window and on every button); for the same reason a switch changes when the finger is lifted on it (`check_box_change_on_tap`); on soft-keyboard **DidHide**, release composer key focus so a focused `TextInput` does not re-request the IME. When less than 320 points stay free above it (landscape), the chat hides its row of call buttons and "Older messages", so that the composer stays in view while answering or editing. Pages with a field do the same (`field_room.rs`): below 320 points a sheet hides its Back row, the hub its bottom peers, and the chat list its title and its row of actions while searching; below 200 points a sheet also hides its button until the keyboard is down. A message of more lines takes the room of the chat's title when there is no other, and scrolls inside its field when even that is too little (`fit_composer`). Then the page scrolls to the field that has the cursor, also when the cursor moves to the next one. Add a new field on a scrolling page to `FIELDS` there. **Do not** hide the keyboard on send: a text field gives up the cursor when a press ends outside it, so `send_release` ends the press of the send button on the composer.

## Palette (from `docs/assets/app_icon.png`)

Cool communication shell — **not** WhatsApp teal. Sampled from the interlocking bubble mark:

| Token | Hex | Use |
|-------|-----|-----|
| Surface / clear | `#EEF2F8` | Window clear, bars, rail |
| Hub wash | `#E4EAF3` | Hub background |
| Panel | `#FFFFFF` | Cards / panes |
| Ink | `#0B1220` | Body text (always dark on light faces) |
| Muted | `#5A6B7D` / `#7A8B9C` | Secondary copy |
| Border | `#C5D0DE` | Quiet outlines |
| Primary | `#0183FB` | Submit / `Go` / selection band |
| Primary hover/down | `#0170D8` / `#015CB5` | |
| Chrome navy | `#10236D` | Active peer faces, brand wordmark |
| Soft online | `#01C98A` | Sparingly (presence), not CTAs |
| Danger | `#C62828` | `Stop` |

**Contrast law:** light faces → dark ink in every animator state; chrome/primary → white ink always. Never flip ink lightness mid-hover.

## Layout tokens

Shared Splash faces in `apps/ghalbol/src/splash_faces.rs` (registered on `mod.widgets`); window tree in `splash_ui.rs`. **Same job → same look** (intent→face):

**Two scripts, one scope rule.** `use mod.widgets.*` is read once, at the top of a script. So in `splash_faces.rs` every face is a `let` (a face built on another face, `let IconBtn = Quiet{`, needs that local name) and the script ends with one `mod.widgets.X = X` line per face for `splash_ui.rs` to import. `splash_ui.rs` opens with `let state = mod.state`; `App::script_mod` creates `mod.state` after the faces script and before the window tree. **Never** wrap a face in `set_type_default()`: that call replaces the default object of the whole widget type. A name that is not in scope is a **runtime** `[E] … variable X not found in scope` line, not a compile error — the 2026-11-08 module split shipped a blank window this way while `cargo test` stayed green. After any change to these two files, run the app and read the log for `[E]`.

| Intent | Face |
|--------|------|
| Quiet alt / secondary | **Quiet** / **StackSecondaryBtn** |
| Submit (one per form) | **Go** / **StackPrimaryBtn** |
| Destroy | **Stop** / **StackStopBtn** (full width) |
| Navigate elsewhere | **HubDestBtn** / **MenuRow** — never filled primary |
| Multi-word CTA stack | **ActionStack** (`flow: Down`) |
| Select peer (rail) | **RailTab** + **RailTabOn** Overlay |
| Select peer (phone) | **NavChip** + **NavChipOn** Overlay |
| Toolbar glyph | **IconBtn** / **IconGo** |
| Compact ActionBar chip | **BarChip** |
| Title row of a hub column | **HeadRow** |

- Always `padding` **and** `label_walk.margin` so labels are never flush on the face edge. Full-width CTAs wrap + center — **no** `max_lines:1` + Ellipsis on translated buttons.
- **Never** put a Fit CTA beside Fill fields in one `Right` row (Makepad has no flex-shrink — letters stack vertically). Fields in the row; CTAs in **ActionStack** under them.
- **Never** `flow: Right{wrap: true}` with Fill children (hang / turtle spam).
- **IconBtn / IconGo** — 44×44 Font Awesome toolbar controls. WorldFonts falls through to `makepad_widgets` FA; those fonts must be listed in `app_main!(… font_assets: …)` or Android shows boxes. **Never** `set_text` translated labels onto these glyphs.
- **HeadRow** — the 52-tall title row of the rail, the chat list and the open room. Columns that sit side by side must build their header from the same parts (**HeadRow**, then a 96-tall strip, 16 px side gutter), so titles, chips and icons share one line. Separate paddings per column put **New chat** 9 px above the phone icon on a tablet. **BarChip** is 44 tall for the same reason: it matches **IconBtn**.
- **Outlines** — `Quiet` / `Go` / `Stop` / `Field` set `draw_bg.border_color_2` to `vec4(-1.0, …)` (flat stroke). The Makepad theme's second stop otherwise fades the outline: an empty field had no bottom edge.
- **NavMark** — navy marks on the navy selected tab are lightened by `lit` (`paint_nav_tabs`).
- **HubDestBtn / MenuRow** need `flow: Right{wrap: true}`; without it `max_lines: 3` still cuts the label on line one.
- **Field** — rounded inputs; caret `#0B1220`; selection band uses primary `#0183FB` alpha.
- **Selectable** — read-only multiline `TextInput` for copyable body copy on Settings/sheets. **Do not** use Selectable in the chat log or as the room/hub title (it takes key focus and steals the IME). Chat bodies and titles use **`Label`** / **`TextBubble`**.
- **Rail** ≥176px (220px when wide); left pad clears **NavMark** WebP overlays (`resources/nav/*.webp`). Each mark sits in a **`NavMarkSlot`** laid over its tab; the slot's padding and align place it. `abs_pos` is window space and put every mark outside its tab.
- **PaneDivider** (`chat_divider`, `pane_divider.rs`) — the 12 px bar between chat list and open room. Drag it to share out the width; a double tap goes back to the usual one. `list_width` is the only place that decides: a share of the window, the list at most 45% of what it shares with the room, never under 240 px. The width the person chose is saved in the sealed part of the preferences and only cut to fit a smaller window, never overwritten by it. `App::divider_pointer` gives the bar the pointer before the list and the room, because their rows would capture a finger beside it.
- **RosterRow** — avatar + title/status/preview + Unknown chip + unread badge. No hit-capturing children.
- **TextBubble** — body Label + meta (caption + tick). **Bubble** (`Quiet`) only when the row must open/play media on tap. Bubble text is bounded by the row it sits in — `width: Fit{max: FitBound.Rel{base: Base.Line, factor: 1.0}}` — so it wraps inside the room at any width. A fixed `FitBound.Abs(280)` ran off a 320 px phone and off the room column of a narrow split window. Words start on the left, right-to-left ones on the right (`words_from`); `BubbleFoot` keeps the time at the end, because a column aligns all its rows the same way.
- **Photos** (jpg, png, webp, gif first frame) show in the chat as **PhotoBubble** and open full screen inside the app (`photo_view`: back, save). `chat_photo.rs` decodes them on a worker thread, straight from encrypted storage to the GPU, only near the screen, and forgets them on lock and log out. Never hand a photo to another app just to look at it.
- **One message** (`app_message.rs`): hold it (`Event::LongPress`) or right-click it for reactions, Reply, Copy, Edit (own text that got through), Pin and Remove; Remove asks for me or for everyone, the latter only for one's own message, and `message_told` says what the other person will see: nothing at all if the message has not arrived there (`host::has_arrived`), otherwise that a message was deleted. The options (`message_menu`) stand in the place of the composer, so the message stays in sight, and scroll in a low window; a press on the chat or Back closes them. Swipe a message right to answer it (`reply_bar` over the composer); a tap on a quote or on `pinned_button` goes to that message. Edit puts the text into the composer under the same bar (`Editing`), and the draft that was there comes back afterwards. Text that was typed but not sent waits in its own chat until the person logs out or the app is closed (`change_draft`), also when Back leaves the chat. An edited message shows its newest version marked `Edited`; a tap on it opens the earlier ones, with their times, inside the bubble (`history_of`), another tap closes them. `child_of_row` maps messages to `chat_log` children: keep it in step with `on_render` when a row gains a sibling.
- **Old messages** (`app_old_messages.rs`): **Get old messages back** in the ⋮ menu of a contact asks the other person for the chat. Their app shows **Tap to answer** beside the time of that message; the tap opens a page that warns before anything is sent. A voice note or file that came back without its content says so and has no button.
- **`render()` applies the declared properties again**, `visible: false` included. A view that Rust shows and hides must hold its `on_render` part in a child view.
- **Emoji before icons** in `WorldFonts`: Font Awesome has one-coloured shapes for many emoji.
- **Saving a file** always says that the saved copy is not encrypted (`saved_note`).
- **Label line limits are Label's own fields.** Write `max_lines:` and `text_overflow:` on the `Label`, not `draw_text.max_lines` / `draw_text.text_overflow`: `Label::draw_walk` copies its own two fields over `draw_text` on every draw, so the `draw_text.…` form does nothing on a Label (and a `Fit{max}` label is then laid out on one line and cut at the bound — long messages showed only their first words). `Button` and `TextInput` (**Selectable**, **Field**) have no such fields; there `draw_text.max_lines` is right. A bounded Label breaks lines only with `flow: Right{wrap: true}`; without it a long message is one line with `…`.
- Parent rows use `spacing: 10`–`14`. Hub list AppBar: title **stacked above** a full-width **`ActionBar`/`HScroll`**. Chat AppBar: title row, then **`HScroll`** call/video/⋮. Bottom peers are Fit chips inside a horizontal scroller (not equal Fill): centred labels, even padding, so all four fit a 360 px phone; a narrower window or a long translation scrolls.

Makepad 2 requires **`padding: Inset{…}` / `margin: Inset{…}`**. A plain `{left: …}` object does not apply and leaves labels flush to the border.

### Text overflow (never silent clip)

Makepad’s default `text_overflow` is **Clip** (hard cut, no “…”) — that is what produced “Identit”. The shell never relies on that default for constrained labels:

| Situation | Behaviour |
|-----------|-----------|
| Side rail / bottom tabs / menu rows / roster / bubbles | `label_walk` Fill + wrap; ellipsis after `max_lines` |
| Chat / roster titles | `Label` Fill + `max_lines: 1` + `text_overflow: Ellipsis` |
| Hub list AppBar | Title outside scroller + **`ActionBar`/`HScroll`** labeled actions |
| Chat action strip / algo | Full-width **`HScroll`**; mouse wheel pans via `use_vertical_finger_scroll` |
| Chat composer | Messenger-dense: **`spacing`/`padding` ~4**, mic/attach/send **40×40**, field padding **12×8**, **`height: Fit{max: FitBound.Abs(100)}`** so long drafts scroll instead of eating the transcript. **`View` `flow: Right`** with `Field` **`width: Fill`** — not `HScroll` with a Fixed-width field. Multiline: **`is_multiline: true`** + wrap. Desktop: **`submit_on_enter: true`**. Android: **do not** set `return_key_type: Send`. Composer **`IconGo` / `IconBtn`**: **`grab_key_focus: false`**. Wire send on **`pressed`**, not **`clicked`**. |
| Fit-width action buttons in a wrap row | grow with text; parent wraps to the next line |

Hard clipping without scroll or ellipsis is a bug. Do not put a title and an action strip in the same `flow: Right` row on narrow widths — stack the title above a full-width `HScroll`.

## Scrolling (fill Makepad gaps)

Makepad 2 does not give free scrolling. The shell fills that gap:

- **`VScroll` (`ScrollYView`)** — roster list, chat transcript, Contacts/Invite/Settings peer bodies, sheet body (languages, log, long forms), unlock screen. Content never truncates off-screen. A finger may start anywhere on the page, also on a button or a text: `App::page_drag` (`page_drag.rs`, table `PAGES`) waits until the finger has moved 8 px, then hands an up or down movement to the page and cancels the press without a tap, and leaves a sideways movement or a long press to the widget. Add a new scrolling page there.
- **`HScroll` / `ActionBar` (`ScrollXView`)** — action strips that can overflow (hub actions, chat call/video/⋮, algo chips). **Height ~96px with top/bottom padding ~20** so Android has a clear finger band above/below the chips to pan — a Fit-to-chip strip, or a strip the same height as full `Quiet` buttons, leaves nowhere to drag (every touch hits a button). `App::strip_pan` drags the strips in `STRIPS` (`app_shell.rs`: hub actions, bottom peers, algo chips) even when the touch starts on a button, and cancels the press so the drag cannot also click. Add a new overflowing strip there. Hub labeled actions use compact **`BarChip`** (not full `Quiet`; do **not** name the class `Chip` — that clashes with `RosterRow.side.chip` Unknown badge). Chips/`IconBtn` stay `height: Fit` (or 44) and `align.y: 0.5` inside the taller strip. Hub title **"Ghal Bol"** stays a short static label (tight padding, no HScroll) — vertical space goes to the ActionBar, not the title. Uses `ScrollBars{…}` and `scroll_bar_x.use_vertical_finger_scroll: true` for mouse wheel. Never nest the strip beside a title in one `Right` row.
- **Nesting rule:** fixed chrome (title bars, search, composer, sheet Back + primary action) stays **outside** the vertical scroller. Horizontal toolbars are **siblings**, not children, of vertical scrollers so list scroll does not fight toolbar pan.
- **IME:** see **Android chrome** above — reflow, do not pan.

## UI-thread rules

Heavy or unbounded host work must not run on the Makepad event loop. The shell uses named background threads in `apps/ghalbol/src/bg_jobs.rs`; finished jobs wake the UI with `SignalToUI` and `drain_events` applies the result.

| Work | Off UI thread? |
|------|----------------|
| Argon2 unlock / re-lock check | yes (`start_unlock`) |
| `start_network` after the first choice of copies | yes (`start_network_bg`; unlock path already starts network in the unlock worker) |
| Delivery mailbox summary | yes |
| Password change | yes |
| Extend mailbox TTL | yes |
| Accept invite (paste / QR text / deep link / pending argv) | yes (`start_accept_invite`) |
| QR **picture** decode + join | yes (`start_qr_picture_join`) |
| Attachment tap **Download** | yes (`start_attachment_fetch`; host uses `start_grace_ms: 0` so the worker does not block-wait) |

`host::poll_event` / `drain_events` cap work per signal (`MAX_HOST_POLL_PER_DRAIN`, poll skip cap in `ghalbol_core`) so a stuck queue cannot freeze the shell. Mutex locks in the app use poison recovery (`into_inner`) on swipe-exit and bg job slots.

## Run

```bash
cargo run -p ghalbol_app
./scripts/package_linux_release.sh
./scripts/build_android_app.sh --release   # device UX / navigation
./scripts/build_android_app.sh             # debug (unoptimized codegen — not a size excuse)
```

**Android navigation:** tab / screen switches must redraw **only the active root** and skip no-op `apply_shell_layout` work. Multi-second stalls from redrawing every pane (or blaming APK size) are bugs. Prefer `--release` for device builds; keep `pass.clear_color` / theme window background at `#F7F7F7` so GL init does not flash black.

**Desktop caption chrome:** Makepad’s default dark theme paints min/max/close with `color_label_inner` (near-white) on a transparent `color_app_caption_bar`. With a light `#F7F7F7` clear that makes the glyphs invisible under Wayland custom chrome. `main_window` overrides the caption bar to `#F7F7F7` and the DesktopButton glyphs to `#111B21` (close keeps the red hover).

Linux login start is installed on launch (`~/.config/autostart`). An incoming call plays a short tone. Android uses the same crate via cargo-makepad; see [PRODUCTION_RELEASE.md](PRODUCTION_RELEASE.md).

Linux packages needed to link Makepad are listed in the Makepad README (`libx11`, Wayland, EGL/GL, ALSA).
