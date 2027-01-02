# Copies of the account

Whoever loses a phone or removes the app gets the account and contacts back, and the messages if they want, without having to know what a private key is. The person chooses; every way can be taken together with the others.

| Way | Where the copy is | How it comes back |
| --- | --- | --- |
| **Copy in your Google backup** (Android 9 and later, with Google Play services) | Android's backup in the person's own Google account | By itself, when the app is installed again |
| **A file with a password** (every platform) | Where the person saves it | **Use my account file** on the first screen, on any device, with the password |
| **A file without a password** (every platform) | Where the person saves it | The same button, with a new password. It holds only the private key and its algorithm, readable by anyone who has it ([IDENTITY.md](IDENTITY.md#a-file-without-a-password)) |

We never get a copy. Our servers have no part in it.

The page after a new account has **A file with a password** switched on, because a file of their own is what most people need. It is a suggestion: nothing is saved until the person taps **Keep my copy** and says where in the system's dialog. The switch can be turned off, and **Continue without a copy** below passes the page with one tap. The other two are off until they are chosen, the file without a password because anyone can read it. Once a file was saved, or the account was opened from one, the switch is off (`suggests_file`).

The rest of this page is about the first two.

## What is in it

- The identity, locked with the app password (the keystore), without its public key: whoever finds a copy can't see whose it is. They can see when it was made.
- Contacts with the categories they are in, and the settings that belong to a person rather than a device.
- Messages, when **Include your messages** is on (it is unless switched off). Texts, edits, reactions, and the entries of voice notes and files, but not the sound or the file itself. A large file that was still on its way does not go on after the copy is put back: its sender sees that it is no longer available and can send it again.

Contacts, settings and messages are sealed with the key that also seals the files on the device ([DESIGN.md](DESIGN.md)). It comes from the private key and its algorithm, so those two alone open a copy, without its password: **Forgot password?** on the same screen asks for them, typed, pasted or as the file without a password, and for a new password. The key alone brings back no contacts and no messages, so on a new device the file with a password or the Google copy is opened first; the page says so.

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

## Welcome back, or a new account

When Google gave a copy back, **Welcome back** offers both ways, and a third one below them:

- **Open my account**, with its password, or its private key under **Forgot password?**.
- **Start with a new account.** The copy stays on the device (`copy/found-*`) and at Google. Its password or key opens the old account later, and the new one is put aside ([IDENTITY.md](IDENTITY.md#forgotten-password)). Choosing no Google copy for the new account deletes nothing of the old one; choosing one replaces the old copy at Google.
- **Delete the old account**, after one question and without the password, for whoever forgot it: whoever holds the unlocked phone could clear the app's storage as well. Clearing the storage alone deletes nothing at Google, so the copy would come back.

The app says that the copy is on its way out until Google really has none any more, on the first screen and under **Getting your account back** (`host::google_deletion`). Android tells an app only one thing about this: what the agent noted during a backup is handed to it again only if that backup arrived. So the agent notes the deletion, asks for one more backup, and writes `deleted` into `copy/status` when it sees its note. Copies that another phone made are not touched.

## Putting back

Putting a copy back adds to what is there and overwrites nothing. Whoever is blocked on the device or in the copy stays blocked. A file knows only the people who were blocked when it was saved.

Code: `account_copy.rs` (format), `host/account_copy.rs` (what the app calls), `app_copies.rs` (screens).

## Contacts for a new account

Whoever starts with a new account can take the contacts of the old one with them: **Export contacts** and **Import contacts** in Settings, on every platform. **Export contacts** also stands on the page that deletes the account from the device, and it asks for the app password there first. When the old account is not open, **Start with a new account** says how to get at them; Back leads there, and going on takes one tap.

The file holds the people who were added or blocked: public key, name, known, blocked, and "Hide my address". People who only wrote are not in it, nor messages, settings, the categories of the contacts, or any key of the account. The app itself is open then, so the export asks for no app password.

The person chooses between two files, and neither is suggested as the right one:

- **A file without a password.** Readable by anyone who has it, and the page says so in one sentence. Importing it asks for nothing.
- **A file with a password.** Any password will do. It also opens with the private key of the account that made it, and without anything in that account itself. So a forgotten password locks nobody out who still has the old account or its private key.

**Import contacts** sees by itself which kind was chosen. An account file is refused there, and a contacts file where an account is asked for.

Importing adds and never takes away. A name that somebody has here stays. Whoever is blocked here or in the file is blocked afterwards. The own key is skipped. Importing the same file again changes nothing. In the chat list the new people stand below all others until the first message or call.

This is also the way on after [blocking a stolen account](ACCOUNT_BLOCK.md): the blocked one can still save its contacts.

The new account is a new person for everybody else, because nothing proves that it belongs to the old one. The app says so after the import (a plain file doesn't tell where it comes from, so there it says so when somebody was added): old contacts see the first message as one from an unknown person, whom they can add. Whoever blocked the old account has not blocked the new one.

The plain file is JSON:

```json
{
  "ghalbol_contacts": 1,
  "contacts": [
    { "name": "Amina", "public_key": "0305…", "hide_address": true },
    { "public_key": "ed25519:9f1c…", "added": false, "blocked": true }
  ]
}
```

`ghalbol_contacts` is the version. `name` may be missing; `added` is true and `blocked` and `hide_address` are false when they are. It comes from outside, so it is read strictly: another version, a key that is none, a value of the wrong kind or anything after the end refuses the whole file, and nothing is imported. Names are cut like typed ones. Unknown fields are ignored.

The locked file is `GBCONT1\0`, then parts as in the account file:

| Kind | Content |
| --- | --- |
| 1 | A keystore ([IDENTITY.md](IDENTITY.md)) with a key pair made for this file only, locked with its password, without the public key |
| 2 | The secret of that key pair, sealed with the storage key of the account that made the file, label `contacts-file-key` |
| 3 | JSON `{ contacts }`, sealed with the storage key of that key pair, label `contacts-file` |

Both hold at most 1 MB, thousands of people. Neither says whose it is.

Code: `contacts_file.rs` (format), `host/contacts_file.rs` (what the app calls), `app_contacts_file.rs` (screens).

## Android's backup

`GhalbolBackupAgent.java` hands over what the app wrote to `copy/` in its data folder, and puts what Google gives back into `copy/found-*`. It opens nothing.

- **Key/value backup, not Auto Backup.** Auto Backup closes the app to read its files, and GhalBol would then miss messages and calls until it is opened and unlocked again. The price is a limit of 5 MB instead of 25.
- The app writes a new copy within a minute after every sign-in and after somebody was added, renamed, removed, blocked or unblocked, or a setting changed, and for new messages at most once an hour. Then it tells Android, which decides when to send it: about every four hours, over any network, and as a rule while the phone is charging. No app can make it earlier. Someone who removes the app before that has only the account file, or gets an older account back from Google. So a new account whose only copy is the Google one goes on to **Getting your account back**, which says that nothing is saved yet and offers a file. "Last saved" there is when Android took the copy; whether it has arrived at Google, Android does not say.
- Nothing is handed over unless Android encrypts the backup with the screen lock (`FLAG_CLIENT_SIDE_ENCRYPTION_ENABLED`, Android 9) or copies straight to a new phone. Without a screen lock, the choice and Settings say so, and once there is one the app tells Android again.
- `onFullBackup` is empty, so `adb backup` and phone movers get no files.
- An account that is opened from the Google copy goes on being copied, with messages if they were in it. So people added later and a changed password reach Google too.
- Switching the copy off, or deleting the account, removes it from Google with the next backup (`copy/unwanted` tells the agent). Without that sign a missing copy removes nothing: Android also makes backups while a copy that came back still waits for its password.

To try it on a device:

```bash
adb shell bmgr backupnow com.ghalbol
adb shell bmgr list sets
adb uninstall com.ghalbol && adb install app.apk
```
