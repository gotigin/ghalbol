# Play Data safety — Ghal Bol

Paste guidance for Play Console. The public policy is https://ghalbol.com/privacy ([`PRIVACY_POLICY.md`](PRIVACY_POLICY.md)).

| Question | Answer |
| --- | --- |
| Collects data? | Yes — limited technical data for presence and temporary delivery |
| Account / phone / email | Not required. No cloud account |
| Messages | Not collected as plaintext. Text, voice notes, and files are end-to-end sealed. The delivery server stores opaque ciphertext until ack or expiry |
| Contacts | Stored on device only, encrypted |
| Audio / video | Call media and voice notes are end-to-end encrypted. The coordination bridge does not decrypt call media. Voice notes ride the mailbox as ciphertext. Not stored as plaintext on our servers |
| Location | No location permission. Optional IP hints are connection endpoints, not a location product |
| Encrypted in transit | Yes |
| Data sold | No |
| Ads / analytics in the app | No advertising SDK and no third-party analytics in the app. ghalbol.com may use Firebase Analytics for page views only |
| Crash logs / diagnostics | Not collected. After a failure the app keeps a short note on the device (version, system, place in the program); the person can send it by email |
| Deletion | Uninstall or clear app storage. Presence expires. See https://ghalbol.com/data-deletion |
| Backups | Off until the person chooses it. The app then hands Android's backup one copy of the account, contacts and (can be switched off) messages, encrypted so that Google can't read it, stored in the person's own Google account. Nothing else of the app is backed up. An account file is the person's own file. We receive neither |
| Children | Not directed at children under 13 |

Device or other IDs: the identity is a local key pair. The public key is registered for presence. We do not use the Android advertising ID.
