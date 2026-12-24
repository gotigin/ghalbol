# Ghal Bol — product story

**Gotigin** is the trademark. **GOTIGIN SOFTWARE & HARDWARE PRIVATE LIMITED** is the company. **Ghal Bol** is the communication brand. The product that ships is the **Ghal Bol messenger** (public name Ghal Bol, `com.ghalbol`).

The name means communication. The product is for two people who want to talk without handing a phone number to a cloud archive.

## What a person can do today

- Create a device identity (no phone number, no social login)
- Invite someone with a QR or `https://ghalbol.com/connect/…`
- Send 1:1 text, hold-to-record voice notes, and files. The delivery mailbox holds only ciphertext until the other device acknowledges it
- See delivery and read receipts when the other device actually sends them. A voice note also gets a played receipt when the other person hears it through
- Place a voice or video call. The call prefers a direct path and can use the coordination bridge when NAT requires it. The bridge does not decrypt media
- Keep the transcript on this device. The other person’s device has its own copy
- Unlock with the app password. On Android, optionally unlock with biometrics after the first password unlock
- Reach Ghal Bol’s own coord and delivery servers with no customer cloud plan. The app always tries those servers directly first. If the network looks like it is blocking Ghal Bol (and not merely offline), it can use Tor, including WebTunnel when that client is available

The free product runs on Ghal Bol-operated coordination and delivery. Premium backup relays and customer-hosted cloud are later work; they are not required to chat or call.

Guest scans host. Mutual QR is not required.

## What this is not

- Not a phone-number messenger and not an SMS app
- Not a group chat, feed, or public profile
- Not a cloud that keeps your chats. A copy goes only where you choose, your own Google backup or a file, encrypted ([ACCOUNT_COPY.md](ACCOUNT_COPY.md)). Without one, uninstall removes everything. We cannot restore a forgotten app password; your private key and its algorithm can set a new one
- Not a paid cloud mailbox. Production messaging uses the free Ghal Bol delivery service
- Not spelled **GhalBol**. That camel case is not a brand

## Where it runs

| Surface | Status |
| --- | --- |
| Android (`com.ghalbol`) | Play package path: [`PUBLISH_PLAY_STORE.md`](PUBLISH_PLAY_STORE.md). Version code **10** / **1.1.0** is the next upload after the earlier Flutter releases (codes through 9) |
| Linux x86_64 | Public tarball on ghalbol.com when packaged |
| Windows | Per-user MSI, folder `Setup.bat`, and Store MSIX — [`PUBLISH_WINDOWS_STORE.md`](PUBLISH_WINDOWS_STORE.md) |
| ghalbol.com | Brand site, invite handoff, privacy and store URLs |

Design detail lives in [`DESIGN.md`](DESIGN.md). Names live in [`GHALBOL_BRAND.md`](GHALBOL_BRAND.md).
