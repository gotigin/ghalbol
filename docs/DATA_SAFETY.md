# Play Data safety — GhalBol

Paste guidance for Play Console. The public policy is https://ghalbol.com/privacy ([`PRIVACY_POLICY.md`](PRIVACY_POLICY.md)).

| Question | Answer |
| --- | --- |
| Collects data? | Yes — limited technical data for presence and temporary delivery |
| Account / phone / email | Not required. No cloud account |
| Messages | Not collected as plaintext. Text, voice notes, and files are end-to-end sealed. The delivery server stores opaque ciphertext until ack or expiry |
| Contacts | Stored on the device, encrypted, and in a copy of the account or a contacts file if the person keeps one (Backups below). We never receive them |
| Audio / video | Call media and voice notes are end-to-end encrypted. The coordination bridge does not decrypt call media. Voice notes ride the mailbox as ciphertext. With "Live" on, words being written and speech go only from device to device and are not kept. Large files go from device to device, or through the bridge without being stored, end-to-end encrypted. Not stored as plaintext on our servers |
| Location | No location permission. Optional IP hints are connection endpoints, not a location product |
| Encrypted in transit | Yes |
| Data sold | No |
| Ads / analytics in the app | No advertising SDK and no third-party analytics in the app. ghalbol.com may use Firebase Analytics for page views only |
| Crash logs / diagnostics | Only what the person sends themselves with "Write to us" (from 1.4.0): a note about a failure (version, system, place in the program), and the app log if they switch it on. Never by itself. See [WRITE_TO_US.md](WRITE_TO_US.md) |
| Deletion | Uninstall or clear app storage. Presence expires; records on the delivery server are deleted 30 days after delivery or expiry. A copy in the Google backup goes when it is switched off or the identity is deleted in the app. See https://ghalbol.com/data-deletion |
| Backups | Off until the person chooses it. The app then hands Android's backup one copy of the account, contacts and (can be switched off) messages with the names of files, stored in the person's own Google account. It is encrypted so that neither Google nor we can read it. Nothing else of the app is backed up. An account file is the person's own file, suggested for a new account and saved only where they say; we never receive it. One kind of it is locked with their password; the other holds their private key as plain text and is written only when they ask for it. See [ACCOUNT_COPY.md](ACCOUNT_COPY.md) |
| Children | Not directed at children under 13 |

## What to choose in the form

| Screen | Choice |
| --- | --- |
| Does your app collect or share required data types? | Yes |
| Is all data encrypted in transit? | Yes |
| Account creation | "Other": an account that the app makes on the device, opened with a password. Page for deletion: https://ghalbol.com/data-deletion |
| Can users request that data is deleted? | Yes |
| Personal info: **User IDs** | Collected, not shared, not ephemeral, required. Purpose: App functionality. It is the public key |
| Contacts: **Contacts** | Collected, not shared, not ephemeral, required. Purpose: App functionality. Not the address book, which the app never reads: until 30 days after delivery the delivery server keeps which public key wrote to which, when, and the size. Play counts such records ("social graph", "contact recency") as contacts |
| Device or other IDs: **Device or other IDs** | Collected, not shared, not ephemeral, required. Purpose: App functionality. It is the address that Google's push service gives the app for the empty wake-up signal. Google handles it for us, which Play does not count as sharing |
| App info and performance: **Crash logs**, **Diagnostics** (from 1.4.0) | Collected, not shared, not ephemeral, optional. Purpose: App functionality. Only with a letter that the person sends from "Write to us" |
| App activity: **Other user-generated content** (from 1.4.0) | Collected, not shared, not ephemeral, optional. Purpose: App functionality. The words of such a letter |
| Everything else | Not collected: messages, voice notes, photos, files and calls are end-to-end encrypted |

"Show only this chat" sends nothing and changes no answer.

Since 1.1.1 an app without an account asks the Play Store app on the same phone for the invitation it was installed from ([ANDROID_APP_LINKS.md](ANDROID_APP_LINKS.md)). That changes no answer either: the app sends it to nobody, so it is not "collected". The invitation page of the website puts it into the link to Play, and the privacy policy says so.

Version 1.2.1 changes no answer (1.2.0 was never on Google Play):

- **Another way during a block** (Tor, name services of Cloudflare and Google). They pass on or look up the way to our servers. They see an internet address, no data type of the form, and get no messages, names or public keys. Everything in it stays encrypted in transit.
- **Files that the person saves** (private key, contacts, with or without a password) go where the person puts them. We don't get them.
- **"Don't ask for the password"** keeps the key on the device, encrypted by Android Keystore. From 1.4.0 on this is so for everybody, so that messages and calls arrive after a restart or an update; it changes no answer, because the key never leaves the device.
- **Question about a newer version** goes to the Play Store app on the phone. **Spoken steps of a call** use only voices that need no internet.
- No new Android permission.

Version 1.2.2 changes no answer either: it only changes how notices open the right chat.

Version 1.3.0 changes no answer:

- The invitation that a person shares now carries a greeting with their display name, if the switch on the Invite page is on. The person sends it, to whom they choose; we don't get it.
- The app asks for a newer version every four hours instead of once a day, still only the Play Store app on the phone.
- To tell a block from a fault of our servers it may ask Google or Cloudflare whether a connection that names our servers gets through. They see an internet address and that name, nothing about the person or the chats.
- No new Android permission.

**Blocking a stolen account** (from 1.4.0) changes no answer: the servers keep the public key, the time and a signature, which is the **User ID** above. The data deletion page says that this entry stays.

Version 1.4.0 **changes answers**: "Write to us" sends feedback, complaints and, if the person adds it, the app log from inside the app. We can read these letters, so they count as collected. Save the form with the three types above, and publish the privacy policy, before the version goes out.

The **Update** button of 1.4.0 changes no answer: Google Play asks, downloads and installs, started from the app. The question about a newer version goes to the Play Store app at most once an hour.

Device or other IDs: the identity is a local key pair. The public key is registered for presence. We do not use the Android advertising ID.

## Copies of the account in the form

The copies change no answer about collected or shared data. [Play's rules](https://support.google.com/googleplay/android-developer/answer/10787469) (read 2026-12-25) say that data sent off the device is not "collected" when it is encrypted end to end, so that nobody but the sender and the recipient can read it, the developer included. Here both are the person. The rules also don't count as "shared" what a person sends on purpose. So declare nothing because of the copies, and do not name Google as a receiver.

- **Encrypted in transit:** Yes. The copy is encrypted before it leaves the app, and by Android once more.
- **Can users request that their data is deleted:** Yes. What our servers hold is deleted by itself within 90 days, which the rules accept.
- The privacy policy that the form links to must already show "Copies of your account". Order: publish the website, save the form, then release the app version with the copies.
