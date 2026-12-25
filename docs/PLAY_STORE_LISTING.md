# Play Store listing — draft

Use in [Google Play Console](https://play.google.com/console) for `com.ghalbol`.

## App name

**Ghal Bol**

## Short description (≤80 chars)

Encrypted 1:1 chat & voice/video calls. No phone number. You own your identity.

## Full description

Ghal Bol is encrypted 1:1 messaging. Chat history stays on your device. You do not need a phone number or an email address.

**What you get**
- Encrypted 1:1 text, voice notes, and files with delivery, read, and played receipts
- Voice/video calls that prefer a direct peer connection
- Connect via QR code or invite link — no phone number or cloud account
- Your identity and chat history stay on your device

**How it works**
- Each install creates a local cryptographic identity you control
- Text, voice notes, and files are end-to-end encrypted and held in a delivery mailbox until the recipient acknowledges them — servers never see plaintext
- Voice and video calls connect peer-to-peer on the same network when possible, otherwise through a lightweight coordination bridge that never decrypts your media
- The app always tries Ghal Bol servers directly. If the network looks like it is blocking those hosts, it can use Tor when Tor is available

**Who it’s for**
- People who want private, direct messaging without a central chat cloud
- Developers and early adopters comfortable with peer-to-peer networking

Ghal Bol is a brand of GOTIGIN SOFTWARE & HARDWARE PRIVATE LIMITED. Gotigin is the trademark. Feedback: support@gotigin.com or ghalbol.com.

## Category

**Communication**

## Tags / keywords (internal notes)

P2P, encrypted chat, private messenger, QR invite, voice/video call, decentralized

## Content rating

Expect **Everyone** or **Teen** depending on questionnaire answers. No user-generated public content feeds; 1:1 chat only. For the user-content questions: terms are accepted on the first screen, and every chat has Block and Report in its menu.

## Data safety (Play Console form — guidance)

| Question | Answer |
|----------|--------|
| Collects data? | Yes — limited technical data |
| Personal info | Public key / device endpoints sent to coordination server for presence |
| Messages | Not collected as plaintext; text/voice notes/files are end-to-end sealed and stored only as opaque ciphertext on the delivery mailbox until the recipient acknowledges them |
| Encrypted in transit | Yes (peer encryption + HTTPS to coord) |
| Users can request deletion | Yes. Coord presence expires automatically; delivery records go after 30 days; local data deleted on uninstall; a copy in the Google backup when it is switched off |
| Data shared with third parties | No sale; QR scanning is on-device (no ML Kit / Play Services scanner dependency) |
| Device or other IDs / backups | Android's backup gets only an encrypted copy of the account that Google can't read, and only if the person chose it ([ACCOUNT_COPY.md](ACCOUNT_COPY.md)); otherwise the identity stays in app-private storage |

Link privacy policy URL: `https://ghalbol.com/privacy`. Also set support `https://ghalbol.com/support`, terms `https://ghalbol.com/terms`, and data deletion `https://ghalbol.com/data-deletion`. Paste answers from [DATA_SAFETY.md](DATA_SAFETY.md). Upload steps: [PUBLISH_PLAY_STORE.md](PUBLISH_PLAY_STORE.md).

## Contact details

- Developer / publisher: GOTIGIN SOFTWARE & HARDWARE PRIVATE LIMITED
- Website: `https://ghalbol.com`
- Email: support@gotigin.com

## Release notes (v1.1.0 build 10)

- Native encrypted voice and video calls (OpenH264 on desktop and Android)
- Multi-algorithm identity (secp256k1, ed25519, ecdsa-p256)
- Improved LAN and WAN connectivity, Wi‑Fi handover, and coord bridge stability
- Delivery / read receipts; call history lines; RGBA call tiles
- Getting your account back: an encrypted copy in your own Google backup, or a file you keep
- Lost the messages of a chat? The other person can send them again, if they agree

Previous: v1.0.1 — native calls and connectivity fixes. v1.0.0 — initial release (P2P encrypted chat, QR invites, coordination at coord.ghalbol.com).

## Android process

Native connect runs in the app process, which `GhalbolOnlineService` keeps from unlock to log out. An incoming call posts a notification. After a reboot or an app update, a notification asks the person to open and unlock the app; until then no messages or calls arrive.

Play Console asks for a declaration, with a short video, for each foreground service type (App content, Foreground service permissions):

| Type | Text |
| --- | --- |
| Remote messaging | Ghal Bol has no accounts and uses no push service, so messages and calls reach a person only over a connection that the app itself holds. The service starts when the person unlocks the app and ends when they log out. A notice shows that it is on. Without it, messages and calls would not arrive while another app is in front. |
| Microphone | During a voice or video call that the person started or answered, the microphone stays on when they switch to another app. It ends with the call. |

Video for the first: unlock the app, show the notice, switch to another app, and let a message and a call arrive. For the second: answer a call, switch to another app and keep talking.
