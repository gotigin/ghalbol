# Copies of the account

Whoever loses a phone or removes the app gets the account and contacts back, and the messages if they want, without having to know what a private key is. The person chooses; both ways can be on.

| Way | Where the copy is | How it comes back |
| --- | --- | --- |
| **Copy in your Google backup** (Android 9 and later) | Android's backup in the person's own Google account | By itself, when the app is installed again |
| **A file that you keep** (every platform) | Where the person saves it | **Use my account file** on the first screen, on any device |

We never get a copy. Our servers have no part in it.

## What is in it

- The identity, locked with the app password (the keystore), without its public key: whoever finds a copy can't see whose it is. They can see when it was made.
- Contacts, and the settings that belong to a person rather than a device.
- Messages, when **Include your messages** is on (it is unless switched off). Texts, edits, reactions, and the entries of voice notes and files, but not the sound or the file itself. A large file that was still on its way does not go on after the copy is put back: its sender sees that it is no longer available and can send it again.

Contacts, settings and messages are sealed with the key that also seals the files on the device ([DESIGN.md](DESIGN.md)). It comes from the private key and its algorithm, so those two alone open a copy, without its password: **Forgot password?** on the same screen → **Import an existing key** asks for them and for a new password.

A file can also be chosen on **Forgot password?** while the account is still on the device, when the older password of the file is known. The person can pass the choice of copies with one tap; that switches nothing off.

A copy keeps the password of the day it was made. The copy in the Google backup is made again when the password changes; a file is not.

Deleting a message for everyone removes it from the next Google copy. A file that was saved before still has it.

## The file

`GBCOPY1\0`, then parts: `kind` (1 byte), length (4 bytes, big endian), content. Unknown kinds are skipped.

| Kind | Content |
| --- | --- |
| 1 | JSON `{ saved_at_ms, keystore }` |
| 2 | Contacts and settings: JSON, deflated, sealed with the label `copy-account` |
| 3 | Messages by contact: JSON, deflated, sealed with the label `copy-messages` |

The account always goes in. Messages fill what is left, the newest first, up to 4.5 MB for Google and 80 MB for a file; an edit, a reaction or a deletion counts as old as the message it belongs to.

A keystore backup of earlier versions (`ghalbol-keystore.json`) still opens. It holds only the identity.

Putting a copy back adds to what is there and overwrites nothing. Whoever is blocked on the device or in the copy stays blocked. A file knows only the people who were blocked when it was saved.

Code: `account_copy.rs` (format), `host/account_copy.rs` (what the app calls), `app_copies.rs` (screens).

## Android's backup

`GhalbolBackupAgent.java` hands over what the app wrote to `copy/` in its data folder, and puts what Google gives back into `copy/found-*`. It opens nothing.

- **Key/value backup, not Auto Backup.** Auto Backup closes the app to read its files, and GhalBol would then miss messages and calls until it is opened and unlocked again. The price is a limit of 5 MB instead of 25.
- The app writes a new copy within a minute after every sign-in and after somebody was added, renamed, removed, blocked or unblocked, or a setting changed, and for new messages at most once an hour. Then it tells Android, which decides when to send it: about every four hours, over any network, and as a rule while the phone is charging. No app can make it earlier. Someone who removes the app before that has only the account file, or gets an older account back from Google. So a new account whose only copy is the Google one goes on to **Getting your account back**, which says that nothing is saved yet and offers a file. "Last saved" there is when Android took the copy; whether it has arrived at Google, Android does not say.
- Nothing is handed over unless Android encrypts the backup with the screen lock (`FLAG_CLIENT_SIDE_ENCRYPTION_ENABLED`, Android 9) or copies straight to a new phone. Without a screen lock, the choice and Settings say so, and once there is one the app tells Android again.
- `onFullBackup` is empty, so `adb backup` and phone movers get no files.
- An account that is opened from the Google copy goes on being copied, with messages if they were in it. So people added later and a changed password reach Google too.
- Switching the copy off, or deleting the identity, removes it from Google with the next backup (`copy/unwanted` tells the agent). Without that sign a missing copy removes nothing: Android also makes backups while a copy that came back still waits for its password.

To try it on a device:

```bash
adb shell bmgr backupnow com.ghalbol
adb shell bmgr list sets
adb uninstall com.ghalbol && adb install app.apk
```
