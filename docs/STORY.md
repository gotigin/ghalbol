# GhalBol — product story

**Gotigin** is the trademark. **GOTIGIN SOFTWARE & HARDWARE PRIVATE LIMITED** is the company. **GhalBol** is the communication brand. The product that ships is the **GhalBol messenger** (public name GhalBol, `com.ghalbol`).

The name means communication. The product is for two people who want to talk without handing a phone number to a cloud archive.

## What a person can do today

- Create a device identity (no phone number, no social login)
- Invite someone with a QR or `https://ghalbol.com/connect/…`
- Send 1:1 text, hold-to-record voice notes, and files. The delivery mailbox holds only ciphertext until the other device acknowledges it
- See delivery and read receipts when the other device actually sends them. A voice note also gets a played receipt when the other person hears it through
- Place a voice or video call. The call prefers a direct path and can use the coordination bridge when NAT requires it. The bridge does not decrypt media
- Keep the transcript on this device. The other person’s device has its own copy
- Unlock with the app password. On Android the app offers the fingerprint or face instead, once, and asks for it on the password screen
- Reach GhalBol’s own coord and delivery servers. The app always tries those servers directly first. If the network looks like it is blocking GhalBol (and not merely offline), it looks for another way to the same servers: without showing their name, then through Tor, which is part of the app

GhalBol is free and runs on GhalBol-operated coordination and delivery. There is no paid plan, and none is planned ([why](PREMIUM_SERVICES.md)).

Guest scans host. Mutual QR is not required.

## What this is not

- Not a phone-number messenger and not an SMS app
- Not a group chat, feed, or public profile
- Not a cloud that keeps your chats. A copy goes only where you choose, your own Google backup or a file, encrypted ([ACCOUNT_COPY.md](ACCOUNT_COPY.md)). Without one, uninstall removes everything; the messages of a chat can still come back from the other person, if they agree. We cannot restore a forgotten app password; your recovery code (or your private key and its algorithm) can set a new one
- Not a paid service. There is nothing to buy or cancel
- One word, **GhalBol**, as in the stores. “Ghal Bol” only in a title

## Where it runs

| Surface | Status |
| --- | --- |
| Android (`com.ghalbol`) | Play package path: [`PUBLISH_PLAY_STORE.md`](PUBLISH_PLAY_STORE.md). **1.1.0** (version code 11) is live; **1.1.1** (12) is the next upload |
| Linux x86_64 | .deb, .rpm, Arch package and archive — [`PUBLISH_LINUX.md`](PUBLISH_LINUX.md) |
| Windows | Per-user MSI, folder `Setup.bat`, and Store MSIX — [`PUBLISH_WINDOWS_STORE.md`](PUBLISH_WINDOWS_STORE.md) |
| ghalbol.com | Brand site, invite handoff, privacy and store URLs |

Design detail lives in [`DESIGN.md`](DESIGN.md). Names live in [`GHALBOL_BRAND.md`](GHALBOL_BRAND.md).
