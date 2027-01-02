# GhalBol data deletion

_Last updated: 25 December 2026_

This page is the **data deletion** URL for the GhalBol messenger (Google Play and Microsoft Store). Privacy: [ghalbol.com/privacy](https://ghalbol.com/privacy).

There is no cloud chat account to close. Transcripts live on each device. The delivery server keeps only temporary ciphertext until the recipient acknowledges it or it expires. Coordination presence expires when heartbeats stop.

## On the device

1. In the app, delete the local identity (Settings), **or**
2. Android: **Settings → Apps → GhalBol → Storage → Clear data**, **or** uninstall. Uninstall removes that install’s private storage.
3. Linux: uninstall, then delete `~/.local/share/com.ghalbol/` if it remains (debug builds: `com.ghalbol.debug`).
4. Windows: run Uninstall and choose to remove local data when the uninstaller asks. If a folder remains under your user profile for `com.ghalbol`, delete it.

Keep a copy first if you still need that account (**Settings → Getting your account back**), or save your private key and its algorithm.

## Copies you chose to keep

- **Copy in your Google backup:** turn it off in **Settings → Getting your account back**, or delete your identity in the app; Android then removes it from your Google account with the next backup. After an uninstall, install the app again, open your account and turn the copy off. Or delete the whole backup of the phone in your Google account. Google also erases it when the phone was not used for 57 days.
- **Account file:** delete the file where you saved it.

We never have either of them.

## Servers we operate

- **Coordination** (`coord.ghalbol.com`): public key and endpoints, short TTL. No deletion request is required for presence; it expires.
- **Both:** if an account was [blocked for good](../ACCOUNT_BLOCK.md) because its private key was stolen, everything else of it is deleted, and its public key and the signed block stay without an end date. Otherwise the block would stop working. The notices to its contacts stay until they are fetched, at most 30 days.
- **Delivery** (`delivery.ghalbol.com`): opaque ciphertext until ack or expiry. We cannot decrypt it and we do not keep a transcript.

If you pointed the app at a coordination server you run yourself, that operator’s practices apply.

## Email we received

To delete a specific support thread, email [support@gotigin.com](mailto:support@gotigin.com) with the subject `GhalBol data deletion`. We will delete or anonymise that mailbox thread within **30 days**, except records we must keep for legal or abuse prevention.

## Contact

GOTIGIN SOFTWARE & HARDWARE PRIVATE LIMITED  
[support@gotigin.com](mailto:support@gotigin.com)  
Gosiya Manzil, Darbargadh, Dhoraji, Rajkot, Gujarat 360410, India
