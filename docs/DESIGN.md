# GhalBol — system design

How the **GhalBol** messenger works today. **GhalBol** is the brand; **Gotigin** is the trademark; the company is **GOTIGIN SOFTWARE & HARDWARE PRIVATE LIMITED** ([GHALBOL_BRAND.md](GHALBOL_BRAND.md)). Wire detail is in [GHALBOL_DM_MSG_V1.md](GHALBOL_DM_MSG_V1.md). Invites are in [GHALBOL_URI_SCHEME.md](GHALBOL_URI_SCHEME.md). Connectivity is in [TRANSPORT.md](TRANSPORT.md). UI shell and faces: [MAKEPAD_UI.md](MAKEPAD_UI.md).

## Goals

- End-to-end encrypted **text messaging** via the delivery mailbox ([GHALBOL_DELIVERY.md](GHALBOL_DELIVERY.md)). Text is not a native-connect / LAN P2P product path.
- **Voice and video calls** use native connect: direct on LAN when possible, otherwise through the coord byte bridge.
- No server-side chat history. Each device keeps its own transcript. The delivery server stores ciphertext only until the recipient acknowledges it.
- The recipient decides delivery and read. The sender does not invent ticks.
- One process. `ghalbol_app` calls `ghalbol_core::host`. Debug data is `~/.local/share/com.ghalbol.debug/`. Release data is `~/.local/share/com.ghalbol/`.
- **Censorship:** do **not** replace delivery/coord with a different product model. Always try **direct** reachability first; go another way to the same servers (without the name, then Tor inside the app) only when failure looks like blocking (not offline / unrelated local network faults) — [REACHABILITY_PLAN.md](REACHABILITY_PLAN.md).

## Layers

```text
ghalbol_app (Makepad 2)
  unlock, hub peers (Chats · Contacts · Invite · Settings), chat, sheets, calls
  host::set_open_room, host::poll_event
        │ in-process
ghalbol_core
  keystore, contacts, transcript, delivery, native connect, outbox, acks
```

| Concern | Owner |
|---------|--------|
| Listen, dial, calls, call signaling | `ghalbol_core` (`connect/`) |
| Text mailbox send/recv and acks | `delivery_runtime.rs` |
| Apply events to disk | `dm_event_handler.rs` on poll |
| Contacts, unread, preview, trust | `contacts_v1.rs` |
| Transcript lines and `delivery` | `dm_transcript_store.rs` |
| Invites | `connect_invite_v1.rs` |
| Screens / hub peers / faces | `ghalbol_app` via `host` (see MAKEPAD_UI.md) |

The UI does not implement ack policy, the outbox, or transcript merge. It does not call coord HTTP.

## End-to-end encryption

Peer traffic uses the device identity and the contact’s identity wire.

| Channel | Mechanism |
|---------|-----------|
| Text messaging | `ghalbol_delivery` ciphertext (`delivery_msg_v1`) |
| Call signaling | `ghalbol_call_v1` with transport KEM on native connect |
| Call audio and video | Keys from the transport secret, AES-GCM per frame |

## Who scans whom

The guest scans the host QR and stores the host public key. The host may have zero contacts until the first inbound message. Both sides do not need each other’s key from a QR.

## Truthful ticks

The UI shows `delivery` only after the transcript on disk says so.

- Tick authority is the **delivery** path ([GHALBOL_DELIVERY.md](GHALBOL_DELIVERY.md)). The sender never invents ticks.
- Poll applies events for display. Poll does not send acks.
- Outbound `pending` while the peer already has the text is normal. Devices do not sync transcripts.
- A connection can die without a sign. While an answer of the mailbox is awaited and not one byte comes for 15 s (40 s through Tor, more behind a large upload), it is given up. A text then stays `pending`, the worker checks its own connection at once, and the text goes out again with the same id, before the later ones.
- Receipts are pushed only while the sender is connected. After every connect the client asks the mailbox for the state of its messages (`mailbox.outbox.list`), so receipts from while the app was closed still arrive.
- The recipient signs each receipt, and the sender's app checks it ([GHALBOL_DM_MSG_V1.md](GHALBOL_DM_MSG_V1.md) § Signed receipts).
- "Read" and "played" receipts are only queued when a chat is opened or left, or a voice note ends. The delivery worker sends them within about a second on the connection it already has; the UI thread never waits for the network. One that fails waits longer before each new try (1 s up to about 8 minutes) and does not hold up the others.
- State only moves forward: `pending` → `sent` → `delivered` → `read`. `read` never downgrades to `delivered`.

| Text (`GHALBOL_DELIVERY_URL` set) | Transcript | Meaning |
|-------------------------------------|------------|---------|
| No tick | `pending` | Not confirmed on the server |
| ✓ | `sent` | Server accepted the upload |
| ✓✓ | `delivered` | Recipient got it |
| ✓✓ in blue | `read` | Recipient had the room open |

Product chat uses this delivery tick model only. The line about a call has no tick: each device writes its own.

## Room open, leave, and read acks

**Open** means the hub has called `host::set_open_room(Some(peer))` and its messages are in sight. A highlighted roster row is not open, nor is a chat hidden by another tab (also beside the rail on a wide window), a page, a photo, the camera, the files before sending, the ⋮ menu where it leaves no room for a message, or a call on the whole window; a small call window hides nothing. Only `App::sync_open_room` (`app_open_room.rs`) decides this, after every event: whatever new thing can hide the chat belongs into its `InFront`.

Product text acks travel on the **delivery** path ([GHALBOL_DELIVERY.md](GHALBOL_DELIVERY.md)):

- Delivery ack is always sent for accepted inbound text.
- Read ack is sent for new inbound text only while that room is open and the app is showing it.
- On leave, `host::set_open_room(None)` freezes `chat_room_exit_at_ms` and drains pending read acks for messages received while the room was open. New mail after leave gets delivery ack only. If the app stopped before that drain, the next pass looks at every contact that was left, and reads the chats once for the whole pass. While the room stays open its time is saved every ten seconds, for an app that ends without leaving it.
- Receipts go out one at a time on the session that also brings the mail. When something new comes in between two of them, the rest waits until it is taken, so opening a chat with hundreds of unread messages does not hold up new ones.
- Linux: do not treat a brief focus loss as leaving the room. Android: when the app is not visible, do not send new read acks for the open room.

## Transcripts

One store, encrypted on disk (§ Encrypted storage), for LAN and WAN. Load a thread by peer id and public key together so the chat is not empty while the roster preview exists. The UI reloads. It does not append.

**Links.** A message is text from somebody else, so it reaches the system's opener in one way only: a web address that `web_links::find` recognised, that the person tapped, saw in full and chose to open (`web_links::open` checks it again). Fixed pages of ours go through `links.rs`. No page is fetched for a preview.

## Contact trust

`is_known` and `is_blocked` live on the contact row. They are not on the wire.

- A scanned or manually added contact starts `is_known: true`.
- A row created by the first inbound message starts `is_known: false`.
- Unknown peers still receive messages and still get `ack_received`.
- Add, or the first outbound send, sets `is_known: true`. Block sets `is_blocked: true`, and only Unblock takes it back: a blocked person can't be added, called or written to, renaming keeps the block, and removing the contact keeps it without the name. "Hide my address" for a contact is kept the same way: a removed contact is in no list, and the choice counts again when they are added or write.
- A blocked person gets no session with this device, neither direct nor through the bridge. Their calls don't ring, and nothing they send is stored. They are not told: a call and a message look as if the device were offline.
- Blocking ends a call with that person, ringing or running, and closes an open session with them within two seconds.
- What a blocked person sends is taken from the mailbox and dropped before anything is saved. The app uses `inbox.drop` for that: the sender sees "sent", and "failed" once the message expires. An earlier server doesn't offer it and gets the usual confirmation, so there it reads as delivered. What was dropped does not come back with Unblock; what the device had not fetched yet does come. They get no read or played marks and not our availability, and theirs is ignored. Availability never adds a contact.
- If the contacts can't be read, the last known list of blocked people counts. If there is none since the unlock, nothing is taken in: mail stays in the mailbox and direct messages stay unconfirmed, so both come again.
- An account that its own holder [blocked for good](ACCOUNT_BLOCK.md) counts as blocked too, whatever `is_blocked` says. Unblock doesn't change that, and the chat stays in the list with the reason.
- Trust does not change foreground order or ack policy.

### Categories

A person can sort contacts into categories of their own, such as Family or Work. They are for that person's overview only: nothing about them is sent to anyone, and no rule (trust, acks, notices, calls) depends on them. The names with their numbers are in the sealed part of the preferences, and each contact holds the numbers of its categories (`categories.rs`), so a new name changes no contact. Both go into the copies of the account ([ACCOUNT_COPY.md](ACCOUNT_COPY.md)) and not into a contacts file, which can be readable and passed on.

## Calls

`host::start_voice_call`, `host::start_video_call`, `host::accept_incoming_call`, `host::set_mic_muted`, `host::end_call`. While video is connected, `host::call_pictures` is the local and remote picture. Ending a call stops media. Log out stops the node, which ends an active call.

## Live

"Live" shows words while they are written and carries voice while a button is held (`file_transfer/live.rs`, `live_voice.rs`; screen: [MAKEPAD_UI.md](MAKEPAD_UI.md)).

- Off until both people turn it on for this chat. Each device says once a second that it is on; without that sign for 8 s it ends. Contacts only.
- It uses the ways of large files (`file_transfer/hub.rs`), message kind 9. Whether it is on may travel sealed through our server, which connects the devices first. Words and voice go **only** over a direct path or the same network, end-to-end encrypted, never through our server. Without such a way it ends and says so. The devices exchange their addresses for it only after both people have turned it on (`Hub::wants_path`): an invitation that is ignored, declined or runs out gives neither side an address.
- While "Hide my address" is on it cannot be started, except on the same network.
- Words that are not sent are kept in memory only and are neither stored nor logged. Voice is not recorded.
- The microphone is open only while a finger is known to hold the button. The app notes the finger before anything else hears of an event (`app_live.rs`, `Hold`); lifting it anywhere, a lost touch, a lost window focus, the background, a call, or anything that comes in front of the chat ends it. The voice thread also ends by itself: when the app has not confirmed the finger for 1.5 s, when a call begins, when Live ends, and after 60 s. When both begin at once, one of the two devices gives way (`Hub::leads`).
- The microphone closes first when the button is let go, and what it had heard is still sent.
- Apps from before it ignore kind 9; the person who asked reads "no answer" after a minute.

## Notifications

New inbound text, voice notes and files post a notification when they bump unread — that is, the message is new (not a poll replay) and the chat is not open with read receipts on. Whether it is open is asked again after the count is written (`count_inbound`): a chat may come into sight at that very moment, for example when a call ends. One notification per chat, replaced by newer mail and removed by `host::set_open_room(Some(peer))`. The body says what arrived ("New message", "Voice message", "File"), never the message text. Blocked contacts never notify, nor do muted ones: `muted_until_ms` on the contact (`host::set_muted`) stays on this device, the messages arrive and count as unread, and calls still ring. Code: `ghalbol_core/src/message_notify.rs`. Incoming calls keep their own notification (`incoming_call_notify.rs`): one per call, removed when it is answered, declined or over. A ring that ends without an answer leaves a missed call notification with the name and the time, also when the caller hung up, but not after **Decline**; `call_history.rs` posts it together with the line in the chat, once per call. If the account was closed, it learns of the call only after the password; then line, chat list and notification have the time that the caller signed, not that of the opening. The same goes for a call made while this device was off or offline: the caller's app leaves a sealed note in the mailbox (GHALBOL_VOICE_V1.md, "Missed while away").

**Several notices on Android** (`GhalbolChatNotices.java`, `GhalbolNoticeBundle.java`): Android folds notices without a group into a bundle of its own, together with the lasting "GhalBol is on", and a tap on that bundle only starts the app, on the last open chat. So message and missed call notices have a group with a summary of ours, posted also around a single one. A tap on the folded bundle opens the chat if all of them are of one person, and the list of chats otherwise. When Android has ended the app and makes its window anew, the tap that opened the earlier window is forgotten. Rules tried by `scripts/check_notice_bundle.sh`.

**Sound and vibration on Android** (`GhalbolChatNotices.channel`): messages, missed calls and the reminder to unlock share the channel `ghalbol_messages`, with GhalBol's own message sound (`res/raw/ghalbol_message.ogg`, made by `scripts/make_sounds.py`) and vibration. Android lets an app set these only when a channel is made, so later changes need a new channel. This one replaces `ghalbol` (up to 1.3.0, without vibration) and takes over its importance, and its sound if the person had chosen another one than the phone's standard, or none.

**Choice of sounds** (Settings, **Ringtone** and **Message sound**; `app_sounds.rs`, `ghalbol_core/src/sounds.rs`): GhalBol's own, the device's usual one, any sound that is on the device, a file of the person's own, or none. Every row can be listened to first. The choice belongs to the device, not to the account, and is not in an account copy. To start with, messages have GhalBol's sound; calls have the phone's ringtone on Android and GhalBol's on a computer, which has none of its own.
- **Android** (`GhalbolSounds.java`): another message sound is another channel (`ghalbol_messages_1`, …) with everything else as it was, and the one before is deleted. The page also shows a sound that was changed in Android's own settings. A file of their own, or a sound that they added to the phone, is copied into the app's private folder and read by Android's sound player through a provider that is open to nobody else. A call that rings while the account is closed has the chosen ringtone too.
- **Computer** (`desktop_sounds.rs`): a picked file is kept as a copy, the first 60 seconds for calls and 15 for messages. The app rings by itself. On Linux the desktop plays the message sound with the notice (`sound-file`), so its "do not disturb" holds; sounds that it can't play (only WAV and Ogg are safe) are handed over as a WAV copy, and where it plays none at all, the app does. Windows plays only its own sounds with a notice, so the app plays any other, and not while notices are turned off or held back. A Mac plays the message sound with the notice, so Focus holds: it takes only a file in `~/Library/Sounds`, where the app keeps the chosen one as `com.ghalbol.message-….wav`. The copy and the name of the file are not encrypted: they are no message, and the desktop has to read them.

**Answer from the notice** (`message_notify::reply_from_notice`): Android shows **Reply** with a field (`GhalbolReply.java`), and so do Windows and a Linux desktop whose notice server has the capability `inline-reply` (KDE). It is offered only for contacts, and only while the app is unlocked and not in "Show only this chat"; the same is checked again when the text comes back. Locking the app, or handing it over with one chat, takes the field off the notices already showing (`message_notify::take_replies`). On a locked phone Android 12 and newer ask for the screen lock first. A text that could not be sent brings the notice back. The answer sends no read receipt, because the message was not shown.

**Computer** (`desktop_notice.rs`): one thread posts and closes every notice and hears the clicks. The title counts the messages of a chat ("Asha (3)"). While another window is in front (`host::set_window_focused`), a call and a message for the open chat post a notice too; when the window comes to the front, both go. Opening or leaving a chat meanwhile, which also happens when the call screen comes and goes, closes none of them: nobody sees it. This decides about notices only, never about the open room or read acks. A click opens the call, the chat or the password screen and raises the window. An incoming call rings through the app itself (`call_tones.rs`; what a caller hears is in `call_dial.rs`) until it is answered or over. Unit tests and harness runs never post.

**Linux** (`linux_notice.rs`) has one bus connection for it. To raise the window, `host::take_window_raise` hands over the token of the click, and `patches/makepad/linux_raise_window.rs.patch` gives it to the compositor (`xdg_activation_v1`, on X11 `_NET_ACTIVE_WINDOW`). A build without the patch does everything but raise the window.

**Windows** (`windows_notice.rs`) shows toasts. A call stays on the screen until it is over, and a message has the answer field. Clicks and answers come back through a COM object of the app. The Store package names it in its manifest (`scripts/msix/pack_msix.sh`); for every other install the app writes it to the person's registry at each start (`AppUserModelId` and `CLSID` under `HKCU\Software\Classes`), and the uninstallers remove it. The toast carries only a number, never whose chat it is. The window is raised by `windows_window.rs`.

**One running copy** (`one_copy.rs`, Linux and Windows): two copies would answer the same mailbox and write the same files. A second start for the same account folder hands its invitation link over to the first, which comes to the front, and ends before it opens a window. The first copy is known by a lock file and a socket in `$XDG_RUNTIME_DIR/ghalbol`, on Windows by a named pipe; the system frees both also after a crash. A copy that is started while the old one closes waits for it. Without `XDG_RUNTIME_DIR` nothing is checked.

## Search

`host::search_messages` looks through the messages of every chat that is not blocked, for all words of the search, in any order and case. It runs over the decrypted chats in memory, on a thread of its own; no index is written and nothing leaves the device. The chat opens at the message with `host::load_transcript_until`, which loads a window around it.

## Invites

Invite wire **v3** carries `identity_wire` plus optional `global_alias` (v2 `public_key_hex` still parses). Encode and decode live in `connect_invite_v1.rs`. The desktop app registers `ghalbol://`. A link opened from outside the app (web page, another app, command line) shows who it is for after unlock; nobody is added before **Join**. A link pasted, also with the message around it (`parse_invite_in_text`), or a code scanned in the app joins at once.

## Persistence

| File | Contents |
|------|----------|
| Keystore | Encrypted identity |
| `ghalbol/contacts-{key id}.sealed` | Roster, alias, preview, unread, trust, `chat_room_exit_at_ms` |
| `ghalbol/chats-{key id}.sealed` | Lines, `delivery`, `received_at_ms`, `read_ack_sent`, the sender's signature of each message (`proof`), and the recipient's signed receipt (`receipt`); [GHALBOL_DM_MSG_V1.md](GHALBOL_DM_MSG_V1.md) § Lasting signature |
| `ghalbol/media/{hidden name}.sealed` | Voice notes, photos and files |
| `ghalbol/drafts-{key id}.sealed` | Text written and not sent yet, by chat (`drafts.rs`). Not in a copy of the account. Removed when there is none |
| `ghalbol/open/` | Unencrypted copy of the one file another app is showing (**Open**). Never used on Android; on Linux only without `XDG_RUNTIME_DIR` |
| `device_lock_v1.json` | How often this device asks for the password, and (on a phone always, on a computer for **Don't ask**) the private key, encrypted with a key that the system keeps ([IDENTITY.md](IDENTITY.md)). Not in a copy of the account |
| `preferences_v1.json` | Locale and coord URL, readable before unlock. Display name, whether the invitation carries it, availability and "Hide my address", sealed in `sealed_private`. If they do not open, the address stays hidden |

### Encrypted storage

Everything a person wrote, received or named is encrypted on the device. Code: `local_store.rs` (key, file format), `local_media.rs` (photos, files, voice notes), `local_upgrade.rs` (data of earlier versions).

- **Key.** HKDF-SHA256 of the identity secret, which only the app password opens (Argon2id keystore), or the system's key store if the person chose not to be asked on this device. Changing the password or opening a copy of the account keeps the key. Nothing else has to be kept safe, and without that choice there is no way in without the password or the private key.
- **The owner is never locked out.** The private key and its algorithm always open everything that is theirs. Forgotten password: `host::unlock_with_private_key` (**Forgot password?** on the unlock screen) checks that the key belongs to an identity on the device and sets a new password; the person can see the key and save it as plain text ([IDENTITY.md](IDENTITY.md#private-key-visibility)); starting anew puts the old account aside and never deletes it; a keystore too damaged to read is kept aside and replaced. New device or reinstall: import the key, and copied app data opens as before. Never bind stored data to anything else, such as the device, the password or a key that changes.
- **Format.** `GBSEAL1\0 ‖ nonce24 ‖ ciphertext ‖ tag16`, XChaCha20-Poly1305, with the file's purpose authenticated.
- **Large files** are sealed in pieces of 32 KB (`piece_file.rs`, magic `GBPIECE1`), so no file has to fit in memory. Each piece is bound to its file, its place and whether it is the last one. Until a file is complete its name ends in `.part`. Picked files on Android and everything read through `local_media::source` use this; `local_media::read` opens both formats.
- **One set of files per identity.** The key id in the name comes from the key. After **Delete identity** the files stay and only that identity opens them again; a new identity starts empty.
- **The window does not wait for the disk.** A save returns once the disk has it, which takes seconds on a busy one, and only one runs at a time. Files are replaced as a whole, so whoever only reads does so without waiting (`Document::read_at_once`) and gets the state before or after the save. Unsent text is saved in the background (`host::save_drafts_soon`), and directly when the app closes, pauses or logs out.
- **Contacts are read once.** The roster stays in memory with the mark of the file it came from (`contacts_v1::loaded`), and people are found through a map. Every save writes the whole file, so save many people in one step and nothing by the second. `tests/many_contacts.rs` holds this with 5,000 people.
- **Logged out** (`host::lock`) nothing can be read or written. Hiding the hub does not log out, so messages keep arriving.
- **Media paths.** Transcript rows hold the path a file would have without encryption (`…/voice/{id}.opus`, `…/attach/downloads/{id}-{name}`). Never open such a path directly: use `local_media::read`, `write` and `len`. The name on disk is derived from the key, so it does not give the file name away. A path from the device the data was moved from still finds its file.
- **Photos** are shown by the app itself, decoded in memory (`ghalbol_core::photo`), with no unencrypted copy.
- **Open and Save.** **Save** writes an ordinary file to Downloads, as asked. Android 9 and older let only apps that may read all files write there, so the system's save dialog asks for the place. On Android **Open** writes nothing: `OpenFileProvider` (`patches/makepad/MakepadActivity-open-file.java`) gives that one file from memory to the one app that shows it, until the next file is opened, on lock or on log out, or until the app ends. Desktop apps need a real file, so there an unencrypted copy is made, on Linux in `XDG_RUNTIME_DIR` (memory, this user only); it is removed at the same moments and when the app starts, before any password is entered. The own invitation's QR picture, given away with **Share invitation**, comes from memory through the same provider, but stays readable after a lock and for four more shares: some apps read it only when the person sends it.
- **A file that does not open** is moved aside (`.damaged-…`), never overwritten.
- **Data of earlier versions** (`contacts_v1.json`, `chat_transcript_v1.json`, plain media, a leftover `ghal_bol/` folder) is taken in on unlock: write the sealed file, read it back, then remove the old one. Each step can be repeated after a crash, and data in both places is merged. An old file that cannot be parsed is kept, sealed (`.unreadable.sealed`). Removing a file does not wipe flash memory; what earlier versions wrote may be recoverable by specialists until the space is reused.

Not encrypted, because it holds nothing private or is needed before unlock: locale, coord URL, and the translated notice texts for Android. Files a person sends on a computer stay where they are, as they are.

Contacts, the transcript and media live in the `ghalbol/` subfolder of the data directory. Builds from before the `ghal_bol` → `ghalbol` rename wrote `ghal_bol/` and sealed the keystore with a `ghal_bol.keystore.v1` AAD; `app_paths.rs` moves the old folder on first use (leaving a `ghal_bol` symlink on Unix so stored file paths still open) and `keystore_v1.rs` still unlocks the old AAD. Peers and servers from before the rename do **not** interoperate with new builds (handshake, KDF and signing domains changed) — redeploy coord and delivery from the same commit as the apps.

Do not cache live endpoints (coord presence, mDNS port, bridge tokens) on disk.

### App password

Everybody chooses their own password: any will do, as long as it is not empty (`require_app_password` in `host/identity.rs`). The line next to the field (`msg_password_advice`) only suggests a few unrelated words; it never refuses anything and needs no answer. Up to 1.1.0 a phone's keyboard changed a password while it was shown, but not while it was hidden: each sentence began with a capital, and two spaces became a full stop and a space. So a password that does not open is tried again with and without these changes, and only these (`as_a_keyboard_changes_it` in `keystore_v1.rs`). This holds for every way in that takes a password, copies of the account included.

Before a new account or a changed password is saved, the new lock is opened once with the password that was typed (`save_new_lock` in `storage.rs`). If it does not open, nothing is written and an account that is there stays as it was.

## Process

`host::unlock` installs the identity. `host::start_network` starts native connect. `host::poll_event` lets the UI refresh. Lock hides the hub and keeps the node running. Android can close the window and keep the process: a new window joins the account that is still open (`host::running_session`) and is as open or as locked as the last one was: it asks for the password only after **Lock**, **Show only this chat**, or a long time away if the person chose that (`host::new_window_is_locked`). On a device that doesn't ask, `host::open_without_password` opens the account when the app starts. A running call shows over its password screen. Log out calls `host::lock`, which stops the node.

On Linux, a **release** build writes `~/.config/autostart/com.ghalbol.desktop` at launch so the app starts at login; development builds never write autostart, the menu entry or the `ghalbol://` handler (`linux_desktop_launch::install_user_autostart` checks the profile the app compiled in). Installed as a system package, it leaves the menu entry to the package. On Windows the MSI and the Store package register the start at sign-in. If a keystore exists and the session is locked, the app asks for the password. A brief focus change does not turn read acks off. On Android, `host::set_app_visible(false)` runs when the app goes to the background: the open room stays, and new read acks wait until it is visible again.

## Always responsive (every GhalBol surface)

Layouts must fit the window — no cropped columns, no controls past the
right edge, no “designed for one width” grids. Hub chrome already switches
at **720** css px (bottom chips vs side rail); content inside each mode
still reflows ([MAKEPAD_UI.md](MAKEPAD_UI.md)).

**Responsive ≠ “looks OK on phone, stays phone on desk.”** Fitting a
narrow viewport is half the job. The other half is **graceful growth**:
when the content column has horizontal room, Fit chips and short paired
controls that can sit on one line **must** sit on one line. Empty white
space beside a forever-stacked toolbar on a 1280+ window is a bug — not
“safe responsiveness.” Agents that only verify a phone screenshot and
leave the desk layout as multi-row Fit stacks are wrong.

| Do | Don't |
|---|---|
| Stack / wrap **only** when measured width cannot hold the Fit children on one row | Hard-code `flow: Down` for a Fit chip toolbar because phone once broke |
| `apply_shell_layout` / width checks unlock to `Right` once wide enough | Ship a phone stack unchanged at every width |
| Check **320–390 and 1280 / 1920** | Ship after phone-only screenshots |

**Exceptions (judge intent):** graceful growth targets chrome / Fit
toolbars that waste horizontal space — not every stack on a wide window.
User-owned density is one clear class; other intentional layouts are
mostly obvious. Still take care — if unsure, leave it.

Same Gotigin-wide law as Kumkaj / Wadhu `docs/DESIGN.md` § Always
responsive — keep those files in sync when the rule tightens. Cursor:
[`.cursor/rules/responsive-graceful-wide.mdc`](../.cursor/rules/responsive-graceful-wide.mdc).

## Code map

| Area | Path |
|------|------|
| UI | `apps/ghalbol/src/main.rs` |
| UI API | `ghalbol_core/src/host.rs` |
| Connect and acks | `ghalbol_core/src/connect/` |
| Events to disk | `ghalbol_core/src/dm_event_handler.rs` |
| Contacts | `ghalbol_core/src/contacts_v1.rs` |
| Transcript | `ghalbol_core/src/dm_transcript_store.rs` |
| Delivery | `ghalbol_core/src/delivery_runtime.rs` |
