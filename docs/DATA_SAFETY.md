# Play Data safety — Ghal Bol

Paste guidance for Play Console. The public policy is https://ghalbol.com/privacy ([`PRIVACY_POLICY.md`](PRIVACY_POLICY.md)).

| Question | Answer |
| --- | --- |
| Collects data? | Yes — limited technical data for presence and temporary delivery |
| Account / phone / email | Not required. No cloud account |
| Messages | Not collected as plaintext. Text, voice notes, and files are end-to-end sealed. The delivery server stores opaque ciphertext until ack or expiry |
| Contacts | Stored on the device, encrypted, and in a copy of the account if the person keeps one (Backups below). We never receive them |
| Audio / video | Call media and voice notes are end-to-end encrypted. The coordination bridge does not decrypt call media. Voice notes ride the mailbox as ciphertext. Not stored as plaintext on our servers |
| Location | No location permission. Optional IP hints are connection endpoints, not a location product |
| Encrypted in transit | Yes |
| Data sold | No |
| Ads / analytics in the app | No advertising SDK and no third-party analytics in the app. ghalbol.com may use Firebase Analytics for page views only |
| Crash logs / diagnostics | Not collected. After a failure the app keeps a short note on the device (version, system, place in the program); the person can send it by email |
| Deletion | Uninstall or clear app storage. Presence expires; records on the delivery server are deleted 30 days after delivery or expiry. A copy in the Google backup goes when it is switched off or the identity is deleted in the app. See https://ghalbol.com/data-deletion |
| Backups | Off until the person chooses it. The app then hands Android's backup one copy of the account, contacts and (can be switched off) messages with the names of files, stored in the person's own Google account. It is encrypted so that neither Google nor we can read it. Nothing else of the app is backed up. An account file is the person's own file; we never receive it. See [ACCOUNT_COPY.md](ACCOUNT_COPY.md) |
| Children | Not directed at children under 13 |

Device or other IDs: the identity is a local key pair. The public key is registered for presence. We do not use the Android advertising ID.

## Copies of the account in the form

The copies change no answer about collected or shared data. [Play's rules](https://support.google.com/googleplay/android-developer/answer/10787469) (read 2026-12-25) say that data sent off the device is not "collected" when it is encrypted end to end, so that nobody but the sender and the recipient can read it, the developer included. Here both are the person. The rules also don't count as "shared" what a person sends on purpose. So leave **Contacts** and **Files and docs** undeclared for the copies, and do not name Google as a receiver.

- **Encrypted in transit:** Yes. The copy is encrypted before it leaves the app, and by Android once more.
- **Can users request that their data is deleted:** Yes. What our servers hold is deleted by itself within 90 days, which the rules accept.
- The privacy policy that the form links to must already show "Copies of your account". Order: publish the website, save the form, then release the app version with the copies.
