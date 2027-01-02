# Identity model

GhalBol uses a **local-first cryptographic identity**.

The coordination server does **not** own identities. Identity exists independently from phone numbers, email, and centralized accounts.

---

## What an identity is

Each user has a **cryptographic public/private keypair**. **Multi-algorithm identity** (optional `algorithm:` prefix, public-key-only wire format) is specified in [MULTI_ALGO.md](MULTI_ALGO.md). **Shipping P2P chat** supports **secp256k1**, **ed25519**, and **ecdsa-p256** on this build.

| Key | Role |
|-----|------|
| **Private key** | Communication ownership, peer identity ownership, synchronization authority (signing, registration challenges) |
| **Public key** | Contact identity wire (bare secp256k1 hex or `algo:hex`); invite links; coord lookup |

The system does not require phone numbers, email addresses, or centralized account registration.

**Wire formats (implemented today):**

- Public identity: bare secp256k1 hex (66 chars) or prefixed form per [MULTI_ALGO.md](MULTI_ALGO.md)
- Private export: 64 hex chars for secp256k1 devices (other algorithms: raw secret hex via native reveal)
- On disk: `keystore_v1.json` — Argon2id + ChaCha20-Poly1305 (`ghalbol_core/src/keystore_v1.rs`)
  - Optional `identity_algorithm` field (`secp256k1`, `ed25519`, `ecdsa-p256`, …). **Omitted or empty → implicit `secp256k1`** (definition — same rule as wire identity).
  - New non-secp256k1 keystores set `identity_algorithm` explicitly.

Storage root — one namespace directory per build; keystore, prefs, and `ghalbol/` (contacts, transcript) all live under it:

| Build | `app_namespace` | Linux | Android (under package `app_makepad`) |
|-------|-----------------|-------|----------------------------------------|
| `makepad run` (debug) | `com.ghalbol.debug` | `~/.local/share/com.ghalbol.debug/` | `com.ghalbol.debug/` |
| `makepad run --release` / shipped | `com.ghalbol` | `~/.local/share/com.ghalbol/` | `/` (package root) |

Under that root: `keystore_v1.json`, `preferences_v1.json`, and the encrypted contacts, chats and media in `ghalbol/` ([DESIGN.md](DESIGN.md) § Encrypted storage). Debug vs release on Android are separate package ids (`com.ghalbol.debug` vs `com.ghalbol`), so separate `app_makepad` trees.

### Global alias vs local alias

| Field | Where | Purpose |
|-------|--------|---------|
| **`global_alias`** | Connect invite wire v3 (`format_version: 3`) | Peer-chosen name shared on the wire when pairing; not unique; may seed a new contact |
| **`display_alias`** | Encrypted contacts, per device | Local roster label only; never sent as authoritative identity |

Coord and delivery servers identify peers by **identity wire** (public key), not alias. See [GHALBOL_URI_SCHEME.md](GHALBOL_URI_SCHEME.md).

**Linux — do not confuse app data with the local coord server:**

| Path | Owner | Contents |
|------|-------|----------|
| `~/.local/share/com.ghalbol.debug/` | Debug **app** (`makepad run`) | Keystore, contacts, transcript for debug builds |
| `~/.local/share/com.ghalbol.coord/ghalbol_coord/` | **Coord server** (default path; production uses `/var/lib/ghalbol-coord`) | `coord.db` |

The debug app does **not** write identity or chat stores to `com.ghalbol/` unless you run a release build. There is no automatic migration between debug and release namespaces — re-pair or import identity when switching builds.

**Android path fix (2026-06):** `ui_data_dir()` uses `namespace_data_dir()` so keystore and `ghalbol/` contacts/transcript share the same namespace root (debug: `app_makepad/com.ghalbol.debug/ghalbol/`).

---

## Shipping algorithms (chat vs calls)

**Create UI** offers **secp256k1**, **ed25519**, and **ecdsa-p256**. The delivery mailbox offline seal (`offline_seal_v1` / `delivery_msg_v1`) supports all three (`0x10` / `0x11` / `0x12`). Default create remains secp256k1 (implicit bare-hex wire).

## Identity creation (Makepad)

Two modes on first launch when **no keystore** exists on the device.

### Option 1 — Automatic generation (recommended)

1. User sets an **app password** (required). The algorithm is secp256k1 unless they pick another under **Advanced**.
2. App generates a keypair locally in Rust (`create_keystore_v1_with_algorithm`; secp256k1 omits `identity_algorithm` on disk).
3. Private key is encrypted and written to `keystore_v1.json`.
4. Public key becomes the peer identity (invites, server registration).

**Import** offers the same three algorithms (`secp256k1`, `ed25519`, `ecdsa-p256`). Calls and mailbox text work for all three. See [MULTI_ALGO.md](MULTI_ALGO.md).

**App password is always required** for create, unlock, import, view private key, and delete identity. If it is forgotten, see [Forgotten password](#forgotten-password). It encrypts the keystore at rest, and through it every chat, contact and file on the device. It is never sent to servers.

**Fingerprint or face unlock (Android 9 and newer):** After the app was opened with the password (the first unlock after a new account or an update, or a forgotten password replaced with the private key), a phone with a fingerprint set up gets one page that offers it: **Unlock with fingerprint** or **Use password**. The page comes when nothing else is on the screen, never in the same unlock as another offer, and only once per account on a device (`biometric_offered.v1` in the app files dir). Later it is switched on and off in **Settings**.

When it is on, the password screen asks for it by itself: at the start, after **Lock**, and when the app comes back to the front. Whoever closes the phone's question types the password or taps **Unlock with fingerprint** to be asked again. A call that needs the screen closes the question. It is not offered while “Show only this chat” is on: there only the password opens the app.

The app wraps the app password with an AES-GCM key in **Android Keystore** (`setUserAuthenticationRequired`, only sensors of class `BIOMETRIC_STRONG`) and stores the ciphertext in the app files dir (`biometric_unlock.v1`). `BiometricPrompt` releases it, and the normal Argon2 unlock path runs. The password always keeps working. A changed password (also with the private key), or fingerprints added to or removed from the phone, end the wrapping; then the app offers the fingerprint again: after a change in Settings at once, otherwise after the next unlock with the password. Deleting the identity clears it too. Code: `apps/ghalbol/src/app_fingerprint.rs`, `ghalbol_core/src/android_biometric.rs`, `patches/makepad/GhalbolBiometricHelper.java`.

**How often the password is asked** is the choice of the person, for each device: **Settings → When to ask for the password** (and a button on the page that offers the fingerprint).

| Choice | GhalBol asks |
|--------|--------------|
| After 5 minutes away (phones) | when its window starts, and when it comes back after that time. Not if a call went on all the time |
| When GhalBol starts (default) | after a restart of the device, an update, or when the system ended the app. Not because a window was closed. On a phone messages and calls arrive before that |
| Don't ask on this device | not at all. The page says what that means: whoever can use the unlocked device can open the chats |

**Lock**, **Log out** and **Show only this chat** ask with every choice, also when the app ended in between. After **Lock** the account opens at the next start and messages arrive, but the window asks; after **Log out** nothing opens without the password. Showing the private key, changing the password and deleting the identity need the password as before.

**On a phone the account opens by itself**, with every choice: after a restart, an update, or when the system ended the app, messages and calls arrive (on an iPhone when Apple's signal starts the app, after the first unlock since a restart) and a call shows the caller's name, while the window asks for the password. Other chat apps do the same; until 1.3.0 GhalBol kept the key only for **Don't ask**, and people missed calls without knowing it. Who wants it closed chooses **Log out**. On a computer the key is kept only for **Don't ask**.

For this, `device_lock_v1.json` beside the keystore holds the private key and its algorithm, never the password, encrypted with a key that the system keeps: Android Keystore, on Linux the desktop's key store (Secret Service: GNOME Keyring, KWallet), Apple's Keychain, on Windows its data protection (DPAPI) for this person's sign-in. It is one more way in, and takes none away: the password and the private key always open the account, and a changed password changes nothing here. The file goes into no copy of the account and to no server. It opens only the account whose keystore is on the device, and is removed when the account is deleted or put aside, and on a computer also when another choice is made. If the system has lost its key, GhalBol asks for the password once and keeps the key anew; a computer without a key store can't choose this, and the page says why.

Code: `apps/ghalbol/src/app_ask_password.rs`, `ghalbol_core/src/host/ask_password.rs`, `kept_open.rs` (the file), `device_key.rs` (the key stores), `patches/makepad/GhalbolDeviceKey.java`.

**Product goal:** instant onboarding with no platform signup — one local password the user chooses once (or on each new device after import).

### Option 2 — Import existing identity (advanced)

1. User chooses **Import key** and pastes a **64-hex private key**, or **Import encrypted keystore backup** (JSON).
2. User sets or enters the **app password** (always required — new encryption for raw-key import, or the backup’s password for keystore import).
3. Imported identity is **fully equivalent** to auto-generated for the same algorithm (same APIs, invites, keystore shape).

Use cases: device migration, multi-device setup, recovery from a **GhalBol** backup.

If a keystore already exists, importing another key fails, unless the person starts anew ([Forgotten password](#forgotten-password)).

**Failed first-time setup:** If create or import fails after the user chose an app password, the app removes any partial `keystore_v1.json` so they can pick a **new password** and try again.

### Cryptocurrency wallet keys (not recommended)

Users may import **any valid 64-hex secp256k1 private key**; the app does not forbid wallet keys. **Strongly discouraged:** pasting a private key from Ethereum, Bitcoin, or another cryptocurrency wallet — it controls on-chain funds, is a different purpose than chat, and exposure can drain that wallet. **You are responsible** for what you import.

**Recommended sources:**

- the **private key as GhalBol shows, copies or saves it** (Settings → Show private key, after app password), or  
- an **encrypted GhalBol keystore backup** from this app.

The first-time UI shows an advisory notice when **Import key** is selected.

---

## Private key visibility

The private key belongs to the person, so they can see it, copy it and save it. It is never shown by default: **Show private key** in Settings asks for the **app password** (or the fingerprint, where it is on), even when the app is already open.

1. Settings → **Show private key**, or the button of that name on **Getting your account back**
2. App password, or fingerprint
3. The key with its algorithm, and **Copy** and **Save to a file**

The key leaves the screen, and the app's memory of what is shown, with its page. Deleting the account from the device shows the key first and offers the same file.

### A file without a password

`GhalBol private key <date>.txt` holds what the page shows: that anyone with the key can control the account, the algorithm, and the key in 64 hex signs. It is plain text and can be printed or written down. Anyone who has the file can open the account, and the app says so in one sentence where it is chosen; there is no second question. The app never writes this file by itself, and the key goes into no Google copy in this form.

The file opens the account like the typed key does: with **Use my account file** on the first screen, under **Forgot password?** and on **Welcome back**. It works for every kind of copy, also from earlier versions. The person then chooses a new password. If a chosen account file belongs to another key, the app says so and changes nothing. If the account on the device does, the app says so and that this account stays on the device; the key then opens its own account, and **Back** returns to the one that was there.

Reading does not depend on the language it was written in: the text must hold exactly one run of 64 hex signs and name exactly one algorithm (UTF-8 or UTF-16, up to 16 KB).

Code: `ghalbol_core/src/key_text.rs` (the text), `host/account_copy.rs` (`open_key_text`, `key_fits`), `apps/ghalbol/src/app_key_file.rs`, `host::reveal_secret`.

---

## Offers after Create new

The app explains and the person decides. After a new identity is made, one page comes once: how to get the account back after losing the device. It offers a file with a password, a file without a password, and on Android a copy in their Google backup; any of them, or none. The file with a password is switched on from the start, the others are not. One tap on **Continue without a copy** (or Back) passes it, without a second question. Whoever closes the app on it gets it again at the next unlock, until they have gone on from it (`host::copies_offer_due`). Passing it changes nothing that Google may still hold. Later it is in Settings under **Getting your account back**. See [ACCOUNT_COPY.md](ACCOUNT_COPY.md).

An account that is opened from a file or a key gets the page once as well, because nothing on this device keeps a copy of it yet. If it came from an account file, no switch is on: the person has that file. When the app was opened without the password, the file without a password asks for it before it is saved. If Android closes the window while the place for a file is chosen, the next window goes on where it was: what is still to be saved stays chosen and follows by itself (`android_pick::OfferLeft`).

## Forgotten password

**Forgot password?** on the unlock screen says that nobody can reset it, and offers what opens the account:

- **Use my account file**: a file with a password asks for the one it was saved with; a file without one asks for a new password. If it is of another account, the page says that the one here stays, and **Back** returns to it.
- **Import an existing key** with its algorithm, and a new password. The whole text that **Copy** puts on the clipboard can be pasted; it brings its algorithm along. On Android the copied key is marked as sensitive (`host::copy_secret`), so the system shows dots instead of it.
- **Start with a new account.** The account here is put aside, not deleted: `keystore_v1.aside-<time>.json` and its preferences, locked as they were; chats and contacts keep their own sealed files. This happens only when the new account is made, so Back or closing the app changes nothing (`host::start_over`). When somebody later types the old password on the unlock screen, or uses the old account's key, the two change places. The account used last is always tried first and opens without a question, also if others have the same password. **Other account on this device**, there only if one is (`host::other_account_here`), looks among all of them. If the typed password then opens more than one, the unlock screen asks which, with the names (or, without one, the number of contacts) and when each was used last (`host::accounts_with_password`, `host::unlock_chosen`). When the account in use is deleted, the one put aside last takes its place, and the unlock screen says that it is there; the same happens at a start that finds accounts put aside and none in use (`host::use_put_aside_at_start`). What was put aside of an account goes when that account is open again or deleted. A file with the old account's contacts can be imported into the new one ([ACCOUNT_COPY.md](ACCOUNT_COPY.md#contacts-for-a-new-account)).

The app can be stopped between saving a changed password and saying so. The salt of the new lock is noted first (`untold_lock` in the preferences); if the next start finds that lock and nobody was told, the unlock screen says that the password is changed.

The chosen language belongs to the device: it stays after the account is deleted or put aside. How often the device asks for the password starts anew with another account, and stays when the same account is opened from its file.

Whoever forgot the password but opens the app with the fingerprint finds **Forgot password?** on **Change password** and **Private key** in Settings: the phone asks for the fingerprint, and the password comes back into its field.

## Export and import

Nothing leaves the device unless the person chose it, and we never receive it.

| Export type | Password to view/use | Contents |
|-------------|----------------------|----------|
| **Copy of the account** (Google backup or file with a password) | The app password it was made with, or the private key and its algorithm | Identity, contacts, settings, and messages if included |
| **Contacts** (file) | Nothing, or a password chosen for the file (the private key of the account that made it opens that one too) | Names, public keys, blocked people; no key of the account |
| **Private key** (text file or clipboard) | Required to reveal or save; none to use | The private key and its algorithm as plain text. No contacts, no messages |

**Warning (show in UI and docs):**

```text
Anyone with this identity backup or private key can fully control your communication identity.
```

**Import (implemented):**

- 64-hex secret + new app password (first-time setup only)
- A copy of the account + its password, or the private key, its algorithm and a new password (first-time setup only)
- A keystore backup of earlier versions + its password (first-time setup only)
- A contacts file, into the open account (Settings)

Restores the same public key, peer identity, and sync authority on the new device.

---

## Ownership philosophy

GhalBol identities are:

- local-first
- user-owned
- cryptographic
- infrastructure-independent for direct P2P coordination (see [TRANSPORT.md](TRANSPORT.md))

Servers assist presence and endpoint discovery; they do not issue or own messaging identities. Whoever holds the private key can also end the identity for good, if somebody else may have the key: [ACCOUNT_BLOCK.md](ACCOUNT_BLOCK.md).

---

## Implementation reference

| Action | UI | `host` |
|--------|-----|--------|
| Create / unlock | Unlock screen | `unlock` / `unlock_with_options` |
| Open a copy | First screen → **Welcome back** or **Use my account file** | `open_copy`, `open_copy_with_private_key` |
| Choose how often the password is asked | Settings → **When to ask for the password** | `set_ask_password`, `open_without_password` |
| Reveal private key | Private key sheet | `reveal_secret` |
| Choose copies, save a file | Settings → **Getting your account back** | `set_copies`, `account_file` |
| Delete identity | Unlock | `delete_identity` |

See `ghalbol_core/src/host.rs` and `apps/ghalbol/src/main.rs`.

---

## Security principles

**Local ownership** — Users own identities, private keys, transcripts, and sync state on device.

**Explicit export** — No silent cloud upload of keys. A copy goes out only after the person chose it, and locked.

**Secure local storage (today)** — Password-derived key encrypts the identity blob on disk. On Android, optional fingerprint or face unlock wraps the app password with an AES-GCM key in Android Keystore (`setUserAuthenticationRequired`); password unlock remains available. Desktop keeps the password-encrypted keystore. There is no iPhone version yet ([IPHONE_PLAN.md](IPHONE_PLAN.md)).

**Minimal trust** — `ghalbol_coord` sees registration metadata (public key, endpoints, heartbeats), not private keys or transcript bodies.

**Logging** — `AppLog` redacts `private_key_hex` and similar fields in RPC traces.

---

## Related docs

- [MULTI_ALGO.md](MULTI_ALGO.md) — multi-algorithm identity spec, identity vs transport/E2E
- [GHALBOL_URI_SCHEME.md](GHALBOL_URI_SCHEME.md) — invites and coordination lookup
- [TRANSPORT.md](TRANSPORT.md) — WAN/LAN dial policy
