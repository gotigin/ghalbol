# GhalBol — Privacy Policy

**Last updated:** 2 January 2027

| | |
| --- | --- |
| **Trademark** | **Gotigin** |
| **Company** | **GOTIGIN SOFTWARE & HARDWARE PRIVATE LIMITED** (“we”, “us”) |
| **Brand** | **GhalBol** — [ghalbol.com](https://ghalbol.com) |
| **Product** | GhalBol messenger (`com.ghalbol`) |
| CIN | U62011GJ2026PTC179660 |
| Udyam | UDYAM-GJ-20-0301312 |
| Registered office | C/O Mearaj AB, Gosiya Manzil, Darbargadh, Dhoraji, Rajkot, Gujarat 360410, India |
| Contact | [support@gotigin.com](mailto:support@gotigin.com) |

This Privacy Policy explains how the GhalBol mobile and desktop applications (“the app”) and the optional **coordination** and **delivery** services we operate handle information. GhalBol keeps **chat history on devices**; the delivery server holds temporary E2E ciphertext only until delivery is acknowledged. **Calls** are designed to travel peer-to-peer (or through an opaque coord bridge) and are not stored as call content on our servers.

---

## Summary

| Topic | What we do |
|--------|------------|
| Account | **No** phone number, email, or cloud account required |
| Messages | End-to-end encrypted on your device; the delivery server holds only **ciphertext it cannot read**, until the recipient acknowledges it |
| Identity | **Local** cryptographic key on your device; public key used for invites and discovery |
| Coordination server | Tells your app that a call is coming and helps the two devices connect. It stores **no** messages and no call content (see below) |
| Copies of your account | **Only if you choose one:** in your own Google backup or in a file you keep. Encrypted before it leaves the app, except a file without a password, if you choose one: it holds only your private key, or only your contacts. We never receive it |
| Ads / analytics | **No** advertising SDKs; **no** third-party analytics in the core app. The public website ([ghalbol.com](https://ghalbol.com)) may use Firebase Analytics for page metrics only |
| Sale of data | **We do not sell** your personal information |

---

## Who this applies to

This policy applies to anyone who installs or uses GhalBol and, where relevant, to data processed by the servers we operate for it (`https://coord.ghalbol.com`, the delivery server and, where we run some, further servers that only pass on calls). The app we publish uses only those servers. If you build the app yourself from its source code and point it at other servers, their operator’s practices apply to what is sent there.

---

## What GhalBol is (and is not)

GhalBol provides **encrypted 1:1 text chat**, **voice notes**, **files**, **delivery/read receipts**, and **voice/video calls** between people who connect via **QR code or invite link**. It is **not** a traditional cloud messenger: there is **no central chat archive** operated by us. When the recipient is offline, a message waits on the delivery server as end-to-end encrypted ciphertext and is removed once the recipient's device acknowledges it (or when it expires). Each device keeps its own chat history. The app uses GhalBol-operated coordination and delivery.

---

## Information stored on your device

The app keeps data **locally** under your control, including:

- **Cryptographic identity** — a local key pair (`secp256k1`, `ed25519`, or `ecdsa-p256`). The private key is stored in an encrypted **keystore** (`keystore_v1.json`, protected with your **app password** using Argon2id and ChaCha20-Poly1305).
- **Contacts** — names, public keys, chat previews, unread counts, trust/block flags, and the categories you sort them into, encrypted on the device.
- **Chat transcripts** — message text, voice notes, files, timestamps, and delivery state on **your device**, encrypted, and in a copy only if you keep one (next section). They open with your app password. Text you wrote but did not send yet is kept the same way, on this device only, never in a copy. If you **open** a file in another app, that app can read that one file until you open another file, lock the app or log out. On Android nothing unencrypted is written for this; on a computer a temporary unencrypted copy is made, and also removed when the app next starts; if you **save** a file, it goes to your Downloads unencrypted. **Delete for everyone** erases your message from both devices once the other device gets the request; an old version of the app or a saved copy can still keep it.
- **Preferences** — such as your language and whether to hide your address.
- **In-app diagnostic log** (optional, for troubleshooting) — kept in app memory. It leaves the app **only if you choose** so, for example when you add it to what you write to us.
- **Problem note** — if the app fails, it writes down its version, your system, and the place in the program that failed. It holds no messages, names, or keys, and is never sent by itself: Settings offers to send it to us, and it is deleted once you have done so.

Your **app password** is used to unlock the keystore on the device. It is **not** transmitted to GhalBol servers. On Android you may enable biometric unlock; the password is then wrapped with a key in Android Keystore and still never sent to our servers. On Android and on an iPhone, and on a computer if you choose that the app does not ask for the password, your private key is also kept on the device, encrypted with a key held by the system’s own key store (Android Keystore, the Linux desktop’s key store, Windows data protection, or Apple’s Keychain); it never leaves the device that way.

You may keep a **copy of your account** (next section) or (after re-entering your password) view/copy your private key. You may **delete** the local identity from the app or remove all app data by **uninstalling**.

---

## Copies of your account

So that you can get your account back after losing a device or removing the app, you can keep a copy. Nothing is saved until you confirm it. From version 1.3.0 the app suggests a file with a password for a new account; you choose the place, and you can go on without a copy. You can change your choice in Settings at any time. We never receive a copy.

A copy holds your identity, your contacts and your settings. It also holds your **messages**, unless you switch that off. A photo, voice recording or other file is only named in it; the file itself is left out. Your app password locks the identity in the copy. Your private key, together with its algorithm, encrypts the rest, so nobody without your password or your private key can read it.

- **Copy in your Google backup** (Android 9 or later). The app hands the encrypted copy to Android, which stores it with the other backups in **your own Google account**. Android encrypts it once more with your screen lock; without a screen lock the app hands over nothing, except when Android copies your apps straight to a new phone. Google can see that you use GhalBol, and the time and size of the copy, but not what is in it. Google handles the backup under [its own privacy policy](https://policies.google.com/privacy). If you turn the copy off or delete your identity in the app, the app asks Android to delete it with the next backup. After you uninstall the app, the copy stays in your Google account, so that you can get it back. Google says that it erases the backup of a phone that was not used for 57 days, or when you turn off backup on the phone.
- **A file with a password.** You choose where to save it. Whoever has the file can see when it was made, but not whose it is or what is in it. It stays wherever you put it until you delete it.
- **A file without a password**, or a copy of your private key on the clipboard. It holds only your private key and its algorithm, as plain text, and no contacts or messages. The app makes it only when you ask for it, after your password or fingerprint. **Anyone who has this file can open your account.** We never receive it.
- **A file with your contacts**, to take them to a new account. It holds their names and public keys, whom you blocked, and for whom you hide your address; no messages and no key of yours. You choose between a file with a password and one without. **Anyone who has the file without a password can read your contacts.** The app makes it only when you ask for it, and we never receive it.

**Delete for everyone** does not reach into copies: a message stays in the copy in the Google backup until the next one is made, and in a file for good.

**Old messages from the other person.** Somebody who lost the messages of your chat can ask you for them in the app. Your app sends them only if you agree each time, encrypted like every message, and only the messages of that chat. Voice notes, photos and files are not sent again.

---

## How chat and calls move

When you send a **chat message**:

1. Your device encrypts the payload with keys derived from your identity and the recipient’s.
2. Opaque ciphertext is uploaded to the **GhalBol delivery server** (temporary mailbox), where it waits for the recipient for up to 30 days. The server cannot decrypt it.
3. The recipient downloads, decrypts locally, and sends delivery/read signals through the same mailbox path.

**Signatures:** Each message you send carries your digital signature. It is stored with the message on your device and on the recipient's device, inside the encrypted part, so our servers don't see it. It lets the recipient be sure the message is from you, and it could also let them prove to others what you wrote. Deleting a message for everyone also asks the recipient's app to erase its signature.

**Large files** (above about 2 MB) don't go to the mailbox; it gets only an encrypted note about them, for a photo with a small picture. They go straight from one device to the other: on the same local network, and in versions of the app that can do it, also over the internet. In those versions, if the two devices can't reach each other directly, if one side hides its address, or if you are not in each other's contacts, a file of up to 50 MB can pass through our bridge. It stays encrypted, and the bridge stores nothing. Until both devices are online, the file stays on yours.

**Live.** When you and a contact both turn on "Live" in a chat, in versions of the app that have it, each of you sees what the other writes while it is being written, before it is sent, and hears the other while the talk button is held. The words and the sound go only straight from one device to the other, end-to-end encrypted, never through our servers. Our bridge may first help the devices find each other and pass on, encrypted, that Live was turned on or off. The app keeps neither the words nor the sound; what you then send is an ordinary message. Either of you can end it at any time, and it ends when one leaves the chat. While it is on, your contact can see your IP address; with **Hide my address** on, it works only on the same local network.

When you place a **voice or video call**:

1. Signaling and media use **native connect** (direct on LAN when possible, otherwise the coord byte bridge).
2. Media remains end-to-end encrypted on device. Coordination does not decrypt call content.
3. If the call could not reach the other device, in versions of the app that can do it, your app leaves an encrypted note in the delivery mailbox, so that the other person sees a missed call later. It says that you called, when, and whether it was a video call. It waits for up to 30 days, like a message, and the server cannot read it.

**Delivery and read receipts** for chat are decided by the **recipient’s device** and returned through the delivery path; the sender’s app updates ticks only when those signals arrive.

**LAN discovery:** On local networks, the app may use **mDNS** so **calls** can find configured contacts without the coordination server.

**NAT traversal (calls):** If a direct connection is not possible, the app may use the **coord byte bridge** on **GhalBol coordination servers** (for example `coord.ghalbol.com`). Traffic remains encrypted at the transport/protocol layers. Chat text uses the **delivery mailbox**, not the bridge.

**Reachability:** The app always tries GhalBol servers **directly** first. If the device is online, general internet works, and our hosts still look blocked, the app looks for another way to the same servers: first without showing their name, if need be after asking **Cloudflare** or **Google** (public name services) for the address of our servers, then through **Tor**, which is part of the app in versions that have it. For that it may ask the **Tor Project** for entrances and use one of them. These services see your internet address and that you use Tor or ask for our servers, never your messages or who you write to. To tell a block from a fault of our servers, it may ask **Google** or **Cloudflare** whether a connection that names our servers gets through. Offline or local Wi‑Fi login failures do not start Tor. From version 1.3.0, a call that already runs directly between the two devices does not start it either. Call media stays on the direct/peer path when that path works.

---

## Coordination server (presence only)

To help peers find each other on the internet, the app registers with a **coordination server** (default: `https://coord.ghalbol.com`). This service is for **finding people only** — it does **not** store chats or call content.

When your app is online and registered, the server may store:

| Data | Purpose |
|------|---------|
| **Public key** (66-character hex identity) | Identify your peer for lookup |
| **Reachable endpoints and IP hints** — older versions of the app only | Allowed other peers to dial you |
| **Last heartbeat timestamp** | Know whether you are currently reachable |

Registration uses a **challenge–response**: you sign a server nonce with your private key so only the holder of that identity can register that public key. The current app no longer registers your IP address, so nobody can look it up there. It signs in with your public key to make and receive calls.

**Retention:** Presence records are **ephemeral**. Entries expire after heartbeats stop (short TTL; stale peers are purged). There is **no** message archive on the server. The server does not log who asked for whom.

**Server logs:** Our servers keep no log of ordinary visits. If something fails, such as a secure connection, the web server can write down the time, the error and the IP address the connection came from. In rare cases such an entry can also hold the web address that was asked for, which can contain a public key. When a call goes through our bridge, the coordination server writes down a random number, the time and the length of the connection, without public keys, names or IP addresses. No log holds messages or what is said or shown in a call. These logs have no fixed date of deletion: old entries go as new ones come in, which can take months.

**Nearest server:** Where we run more than one server for calls, versions of the app that support this measure how many milliseconds away each one is. When a call or a large file with one of your contacts goes through our servers, your app may tell the coordination server these times, so that the one nearest to both of you can be used. It does so only for contacts who may see your IP address, and not when you hide it. The server uses the times for that one connection and does not store them.

**Who can ask:** Only a device that has signed in with its own identity can ask whether a given public key is online. There is no list of people who are online.

**HTTPS:** The app we publish talks to the coordination server only over TLS.

---

## Voice and video calls

Calls use **native encrypted media** over native connect (`/ghalbol/call/1.0.0` for voice, `/ghalbol/call-video/1.0.0` for video). **Call signaling** (invite, accept, hangup, video on/off) is exchanged over the **native connect** path, not through the delivery mailbox; only an encrypted note about a call that could not reach the other device goes there. **Chat text** uses the delivery server.

Media is intended to flow **peer-to-peer** (direct over the internet or LAN, or through the coord byte bridge when no direct path works). **Who sees your IP address:** only people in your contacts, during a call, while "Live" is on or while a large file goes straight between your devices. Calls and files with anyone else go through our bridge, so they do not see it. **Hide my address** in Settings sends all calls and files between devices through the bridge, and the same switch in a contact's menu does so for that contact; the contact is not told. Calls through the bridge stay end-to-end encrypted, and the bridge sees the IP address of both devices. On a shared Wi-Fi the app announces itself so that contacts there can connect directly, unless Hide my address in Settings is on.

To find a direct path, the two devices of an answered call, a large file or "Live" that both of you have turned on exchange their IP addresses in an encrypted message, and each asks the coordination server which public address it is seen at. The server does not store that question. We do not operate a media server that decrypts call content.

---

## Invite links and QR codes

Invites (e.g. `https://ghalbol.com/connect/<public_key_hex>` or `ghalbol://connect/...`) contain your **public key** and optional display alias. They do **not** embed your private key. Anyone you share an invite with can add you as a contact and attempt to connect while you are online.

**Installing from an invitation (Android):** if you tap **Google Play** on the page of an invitation, the invitation (the public key and the display alias of the person who invites you) is part of the link to Google Play, so that the new app can open it by itself. Google sees it and handles it under [its own privacy policy](https://policies.google.com/privacy). The app asks Google Play for it on this device only while it has no account yet, and does not send it to us. If you do not want that, tap **Install without showing this invitation to Google Play** there and open the invitation again after the installation.

---

## Android background processing

On Android, a background service keeps the app connected from unlock until you log out, so that messages and calls arrive while you use other apps or after you swipe the app away. A quiet notice shows that it is on. During a call it also keeps the microphone on when you switch to another app, until the call ends. Incoming calls, new messages and a locked keystore post notifications. A new-message notification shows the contact's name and only "New message", "Voice message" or "File" — never the message text. You can answer from it; what you type there passes through Android's notification system to the app, which then encrypts and sends it. After a phone restart, an app update, or when Android ended the app, your account opens by itself, so that messages and calls arrive; the screen still asks for your password, unless you chose otherwise. For this the key of your account is kept on the device, encrypted by Android's protected key storage; it never leaves the device. After you log out it stays closed. **Waking a paused app:** phones pause apps to save battery. If a message is not picked up within a few seconds, or somebody calls you, our delivery server sends an **empty signal** through Google's push service so that the app wakes up and connects. Google learns that your device got a signal from GhalBol, and when. It can also tell whether the signal was for a call or for a message, because one for a call is valid only for seconds. It gets no message, no name, no public key, and not who wrote or called. For this Google gives the app an address for your device, which the delivery server keeps with your public key until you log out and Google reports the address as cancelled, or until 60 days after your app was last connected. On phones without Google Play services this is not used, and battery limits may delay messages until you open the app. Android's backup gets nothing from the app except the encrypted copy described under "Copies of your account", and only if you chose it.

---

## iPhone

**Waking a paused app:** An iPhone pauses every app shortly after you leave it. If a message is not picked up within a few seconds, or somebody calls you, our delivery server sends a **signal** through Apple's push service. For a message it makes the iPhone show the words "New message", and for a call it makes the iPhone ring; the app then connects and gets the rest itself. Apple learns that your device got a signal from GhalBol, when, and whether it was for a call or for a message. It gets no message, no name, no public key, and not who wrote or called. For this Apple gives the app addresses for your device, which the delivery server keeps with your public key until you log out and Apple reports them as cancelled, or until 60 days after your app was last connected. So that the iPhone stays quiet for a read mark or a reaction, the app of the person who writes tells the delivery server that such a delivery needs no notice; it does not say what it is. An iPhone has to show something for each signal before the app can know from whom it is. So the app tells the delivery server **whom you blocked**: their messages and calls give no signal for you. The server keeps the public keys of these people until you unblock them, or until 60 days after your app was last connected. So that nobody can make an iPhone ring without end, the server also counts the calls to iPhones of the last ten minutes, by who calls whom. It does so only in its memory and writes none of it down.

Face ID, Touch ID and the key that opens your account without a password stay with the iPhone (Apple's Keychain); we never get them. When you save a file, the share sheet of the iPhone opens and you choose the place. The app keeps its folder out of the iPhone's own backups, in iCloud and on a computer: a copy of your account exists only where you make one. A copied private key stays on this iPhone and can be pasted for two minutes.

---

## When you write to us

Settings → **Write to us**, **Report** (in a chat's menu) and the problem report send what you wrote from inside the app, in versions that have it (older ones open your own mail app). Nothing goes out until you tap **Send**, and you can read all of it before. It holds your words, the version of the app, your system and its processor type. A report about a person also names their public key, never your messages. A problem report names the place in the program that failed. The **app log** goes with it only if you switch it on for that letter: it says what the app did lately, without messages, names, keys or addresses.

It is encrypted on your device so that only we can open it, and travels through our delivery server, which keeps it for up to 30 days until we fetch it. It is sent with a key made for this one letter, so we do not learn whose it is unless you write it. If you want an answer, write how we can reach you. We keep a letter, an email and what you told us about yourself only as long as we need it to answer and to handle the matter.

---

## Permissions

The app requests OS permissions only for features you use:

| Permission | Why |
|------------|-----|
| **Internet / network state** | P2P connections and coordination lookups |
| **Wi‑Fi multicast** (Android) | Local (LAN) peer discovery via mDNS |
| **Camera** | Scan invitation QR codes; video calls; photos you take in a chat (kept encrypted in the app, not in the gallery) |
| **Microphone** | Voice and video calls; voice messages |
| **Notifications** (Android) | Incoming calls, new messages, unlock reminder |

You can deny permissions; related features may not work (e.g. no QR scan without camera). Files you send, back up or import are chosen in the system file picker, which needs no storage permission.

---

## Third-party services

| Service | Role | Data involved |
|---------|------|----------------|
| **GhalBol coordination server** | Presence, endpoint lookup, WAN call byte bridge | Public key, endpoints, heartbeats; opaque bridged call bytes (not decrypted) |
| **GhalBol delivery server** | Temporary text mailbox | Opaque E2E ciphertext until delivery, at most 30 days; metadata for acks/TTL, deleted 30 days after delivery or expiry |
| **On-device camera / QR decode** | Decode invitation QR | Processing is **on-device** |
| **Apple's push service** (iPhone only) | Signals that wake the app for a message or a call | An address of your device, the time, and whether it is a call or a message; no content, no names, no keys |
| **Google backup** (Android, only if you choose it) | Stores the copy of your account in your own Google account | Encrypted copy, its time and size; Google cannot read it |
| **Neutral connectivity probe** | `connectivitycheck.gstatic.com`, or `cp.cloudflare.com` if that does not answer, when a GhalBol host failed | Whether general HTTPS works; not used for ads |
| **Google Play**, the **Microsoft Store** or Apple’s **App Store** (if the app came from there) | At most once an hour while you use the app: is there a newer version for you? After you tap **Update**, the store gets and installs it, or its page opens | The store app on your device learns that GhalBol asks, and which version it is; Apple’s App Store learns your internet address and that somebody there asks about GhalBol; nothing about you or your chats from us |
| **ghalbol.com** (Linux package, the Mac’s download, and an Android app that Google Play did not install) | At most once an hour while you use the app: is there a newer version to download? | Your internet address, as with any website; nothing about you or the app |
| **GitHub** (Linux package and the Mac’s download) | Downloads the newer version: after you tap **Update**, or by itself while **Download new versions automatically** is on in Settings | Your internet address and which file is fetched; nothing about you or your chats |
| **Tor network** and the **Tor Project's** list of entrances (only while a network blocks our servers) | Another way to the **same** coord/delivery | The entrance sees your internet address and encrypted Tor traffic, not chat plaintext or where it goes |
| **Cloudflare** or **Google** name service (only while a network blocks our servers) | The address of our servers, and whether connections that name them get through | Your internet address and the name of our servers |

We do **not** integrate advertising networks or third-party analytics SDKs in the core application code paths described in our open-source tree. The **public website** may load Firebase Analytics for aggregate page metrics; that does not apply to chat or call content in the app.

**Google Play:** Distribution through Google Play is subject to [Google’s policies](https://policies.google.com/) in addition to this document.

---

## What we do not do

- We do **not** require a phone number, email address, or social login.
- We do **not** store your chat transcripts or call recordings on GhalBol coordination servers.
- We do **not** sell your personal information.
- We do **not** use your messages to train machine-learning models.

---

## Children

GhalBol is **not directed at children under 13**. We do not knowingly collect personal information from children. If you believe a child has provided information through the app, contact us and we will take appropriate steps.

---

## Security

We use industry-standard cryptography for identity and message sealing on the wire. No system is perfectly secure; you are responsible for your **app password**, **device security**, and **who you share invites, account files or your private key with**. Importing a private key from another system (e.g. a cryptocurrency wallet) is discouraged because it can put unrelated funds at risk.

---

## Blocking a stolen account

In versions of the app that offer it, whoever has the private key of an account can block it for good. Both of our servers then keep its **public key**, the **time** and the **signature** that proves it, **without an end date**, because the block would otherwise stop working. Nothing else is kept with it, and it can't be undone. Your app tells your contacts, and the apps of other people can ask our delivery server whether an account is blocked. They send only the first characters of a checksum of each contact's public key, so the question does not tell us who your contacts are. To prevent misuse, the servers count for about an hour how many blocks come from one internet address, in memory only.

---

## Your choices

- **Keep a copy of your account, or none**, with or without messages (Settings, **Getting your account back**).
- **Export or delete** local identity and data as described above.
- **Block contacts** locally (`is_blocked`; for iPhones see [above](#iphone)); this affects your device’s behavior, not a global account system.
- **Block your own account for good**, in versions of the app that offer it, if somebody else may have your private key. See “Blocking a stolen account”.
- **Uninstall** the app to remove local data from your device (coordination presence will expire on its own; a copy you chose to keep stays, see “Copies of your account”).

Because there is no central chat account, **“delete my messages from the cloud”** does not apply to us — we do not host them. Peers may retain their own copy of conversations on their devices.

---

## International users

If you use GhalBol from outside the country where our coordination infrastructure is hosted, your **public key and network endpoints** will be processed where that server runs (and on peers’ devices worldwide). P2P traffic routes according to the internet path between devices.

---

## Changes to this policy

We may update this Privacy Policy from time to time. The **“Last updated”** date at the top will change when we do. Continued use of the app after an update means you accept the revised policy. Material changes may also be noted in release notes or on [ghalbol.com](https://ghalbol.com).

---

## Contact

Questions or privacy requests:

- **Email:** [support@gotigin.com](mailto:support@gotigin.com)
- **Product site:** https://ghalbol.com
- **Company site:** https://gotigin.com

---

## Play Store / repository hosting

For **Google Play Console**, the public URL is [https://ghalbol.com/privacy](https://ghalbol.com/privacy). Keep that URL stable across releases.
