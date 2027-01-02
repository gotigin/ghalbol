# Production release

Checklist for shipping GhalBol. The UI is `ghalbol_app` (Makepad 2). It links `ghalbol_core` in-process. Hub peers: **Chats · Contacts · Invite · Settings** (+ Lock) — see [MAKEPAD_UI.md](MAKEPAD_UI.md).

**Live coord:** `https://coord.ghalbol.com`  
**Live delivery:** `wss://delivery.ghalbol.com:55003`

The production app talks to those GhalBol servers. It does **not** need a self-hosted coord. Paid services and storage on our servers were dropped ([PREMIUM_SERVICES.md](PREMIUM_SERVICES.md)).

Reachability: always direct first; another way to the same servers only after a classified block — [REACHABILITY_PLAN.md](REACHABILITY_PLAN.md). Tor is part of the app on every platform, so packages need nothing beside it.

---

## P0 — Desktop release

### P0.1 Build and pack

On x86_64 Linux, with the Makepad system libraries installed (X11, Wayland, EGL/GL, ALSA):

```bash
./scripts/package_linux_release.sh
```

That builds with the production env and `MAKEPAD_PACKAGE_DIR=.`, and writes `sites/ghalbol/static/downloads/ghalbol-linux-x64.tar.gz` (gitignored): the binary, `ghalbol_app/resources/`, `makepad_widgets/resources/` (icon, CJK and emoji fonts), `install.sh`, `uninstall.sh` and `run.sh`. Extract it, then `./install.sh` (per-user, into `~/.local/lib/ghalbol/` with a menu entry) or `./run.sh` to try it in place.

The Linux and Windows packages need the Makepad patches for text (right-to-left languages, line breaks, letters cut off, long hints). `scripts/makepad-text-patches.sh` lists them, applies them before the build and stops the packaging when one does not fit. A plain `cargo run` does not: run `./apps/ghalbol/scripts/dev.sh` once first. `scripts/check_makepad_checkout.sh` puts everything into a fresh Makepad checkout the way the Android, desktop and web builds do; run it after a change to a patch (GitHub does too).

The version of every package is `version` in `apps/ghalbol/Cargo.toml`; Android's `version_name` must be the same (a test checks it). After a change to `Cargo.lock`, run `cargo run -p third-party-licences`; the packaging scripts stop when the licence file misses a package.

### P0.1a Arch Linux package

This package is for Arch Linux (`makepkg` / `pacman`). It is not the generic tarball.

On an Arch x86_64 machine, with `makepkg`, Rust, clang, and the Makepad libraries installed:

```bash
./scripts/package_arch.sh
```

That runs `makepkg` on `scripts/linux/arch/PKGBUILD`. The PKGBUILD builds the same production `ghalbol_app` as `./scripts/package_linux_release.sh` (`MAKEPAD_PACKAGE_DIR=.`, production env, `-D warnings`) and packs the same app payload: the binary, `ghalbol_app/resources/` and `makepad_widgets/resources/`. The package writes `dist/ghalbol-<ver>-1-x86_64.pkg.tar.zst` (gitignored). `package_arch.sh` does not install the package.

Install layout:

| Path | What |
|------|------|
| `/usr/lib/ghalbol/` | Same binary and resources the tarball's `install.sh` copies to `~/.local/lib/ghalbol/` |
| `/usr/bin/ghalbol-app` | Symlink to that binary |
| `/usr/share/applications/com.ghalbol.desktop` | Menu entry and `ghalbol://` handler |
| `/usr/share/icons/hicolor/*/apps/com.ghalbol.png` | App icon |

User data stays in `~/.local/share/com.ghalbol/`, the same folder as the tarball install. The Arch package does not add a second data directory. Runtime libraries are the Arch packages named in the PKGBUILD (`libx11`, Wayland, EGL/GL, ALSA, PulseAudio, and the rest). `tor` is optional: the app finds a system `tor` on `PATH`.

Inspect a built package without installing it:

```bash
tar -tf dist/ghalbol-*-x86_64.pkg.tar.zst
```

To install on an Arch machine: `sudo pacman -U dist/ghalbol-<ver>-1-x86_64.pkg.tar.zst`.

#### .deb and .rpm

```bash
./scripts/package_linux_deb_rpm.sh   # after package_linux_release.sh → dist/ghalbol-linux-x64.deb and .rpm
```

Same files and layout as the Arch package above. What people get is built by the workflow **Packages**, on an old Ubuntu so that it runs on older systems too. How to release: [PUBLISH_LINUX.md](PUBLISH_LINUX.md).

Debug data directory: `~/.local/share/com.ghalbol.debug/`. Release: `~/.local/share/com.ghalbol/`.

On first launch a **release** build writes a login autostart entry, a desktop menu file and the `ghalbol://` handler for the binary you started (development builds never do). If a keystore already exists and the session is locked, it posts an unlock notification. The app of a .deb, .rpm or Arch package writes only the autostart entry, because the package brings the rest.

### P0.1b Windows package

```bash
./scripts/package-windows.sh        # production folder → dist/windows/
./apps/ghalbol/scripts/msi.sh       # production MSI → dist/GhalBol-<ver>.msi
./apps/ghalbol/scripts/msix.sh      # Store MSIX → dist/GhalBol-<ver>.msix
cargo ghalbol-windows-dev           # development (com.ghalbol.debug, local dev stack only) → dist/windows-dev/
```

The development package reaches the dev servers of the machine that built it only when built with `GHALBOL_DEV_HOST=<that machine's LAN IP>` and the servers run with `GHALBOL_DEV_LAN=1` and the same `GHALBOL_DEV_HOST` (see [env/README.md](../env/README.md)); with the default `127.0.0.1` it looks for them on the Windows PC itself.

Cross-builds `x86_64-pc-windows-gnu` with mingw. The production exe has no console window and carries the Store/WACK manifest, version info and icon. Sideload with the MSI (per-user, no admin, `%LOCALAPPDATA%\Programs\GhalBol\`, Start Menu + Desktop, `ghalbol://`, sign-in autostart). The folder + **Setup.bat** path is still there for USB. **Uninstall** deletes identity/contacts/chats only if you confirm. Microsoft Store upload is the MSIX, which starts at sign-in as well — [PUBLISH_WINDOWS_STORE.md](PUBLISH_WINDOWS_STORE.md).

### P0.2 Two-device test

Use two machines that are not on the same LAN (or one on mobile data via the Android build below).

| # | Step |
|---|------|
| 1 | A: create identity and save an account file |
| 2 | A: Invite, share the link or the QR picture (Android: Share invitation; computer: copy or save) |
| 3 | B: Scan QR, QR picture, or Join → paste |
| 4 | A sees B after connect |
| 5 | A sends text → B receives |
| 6 | B: single tick on A (`ack_received`) |
| 7 | B opens the room → A gets the read tick (`ack_read`) |
| 8 | Voice call connects; video call shows local and remote pictures |
| 9 | Quit and reopen — transcript is still there |

Coord smoke from a laptop:

```bash
curl -fsS https://coord.ghalbol.com/health
```

---

## P0 — Android package

The phone UI is the same `ghalbol_app` binary, built by cargo-makepad. Package id `com.ghalbol`. The manifest template is `apps/ghalbol/resources/android/AndroidManifest.xml.template` (camera, microphone, network, notifications, `ghalbol://` and `https://ghalbol.com/connect/`).

```bash
./scripts/build_android_app.sh            # debug: install + launch
./scripts/build_android_app.sh --release  # release APK
./scripts/build_android_app.sh --aab      # Play App Bundle
```

Android builds need Rust 1.100.1 or newer (`rustup update stable`): with 1.97.0 calls to Android could fail at random on arm64, and the app then had no data folder. `scripts/require-android-rust.sh` stops an older compiler, here and in `check_android.sh` (CI).

`build_android_app.sh` builds its own cargo-makepad from the patched Makepad source into `target/cargo-makepad`: the tool lists the Java files it compiles by name, and one installed from the unpatched source leaves out ours (ringing, restart notice, fingerprint).

It also deletes `target/android` whenever the patched Makepad source differs from the one of the last build: cargo does not see changes in a git dependency and would mix parts compiled before and after a patch. That build takes longer.

Signing for Play uses cargo-makepad’s `--keystore` on `build-aab` (see `cargo makepad android --help`).

**Version code:** Play has 17 (1.3.0; the Flutter app went up to 9). `[package.metadata.makepad.android]` in `apps/ghalbol/Cargo.toml` is at **18 / 1.4.0** (13 and 14 were 1.2.0, uploaded and never given to everyone); bump it for every upload. The upload must be signed with the same Play upload key as the Flutter releases. On the first start after that update, `ghalbol_core/src/flutter_upgrade.rs` copies the account, settings, contacts and chats of the Flutter app from its `app_flutter/` folder into `files/` and compares the copies, so people keep them and sign in with the password they had. The old folder is deleted only after that sign-in, once every contact and message is in the encrypted stores. The test uses files that the real 1.0.1 wrote (`ghalbol_core/tests/data/flutter_1.0.1`).

After `--release`, install with:

```bash
adb install -r target/makepad-android-apk/ghalbol_app/apk/app-release.apk
```

(Plain `./scripts/build_android_app.sh` already installs and launches.)

The exact APK path is printed by the build. Repeat the two-device table with one phone on mobile data.

**A change of the font size, the display size, the language or the keyboard** while the app is open does not restart it: `android:configChanges` in `AndroidManifest.xml.template` names them all. A new display size is taken over (`android_display_size`) at once, on Android 16 when the app comes back to the front, as it does after a visit to Android's settings. As long as nobody has chosen a language in the app, it follows the languages of the device, in their order, at the start and when it comes back to the front; a page that is open then keeps its old words until it is opened again. The app does not follow Android's separate font size. For a change that is not named (bold text, some changes of the system look), Android makes a new activity in the running process at once: the patch `android_window_made_anew` lets it wait until the drawing thread of the old one has ended, and the app starts anew, as open or as locked as it was. The answer of a file dialog waits for it (`android_file_answer_kept`), and a file that was being saved is saved then (`save_for_window_before`), unless the app asks for the password by then; in that case, or if the whole process is gone, the empty document is removed. A running call goes on through this, and the microphone, loudspeaker and camera stay as they were chosen (`host::window_ends_call`): only a window that the person closes ends it.

**`GhalbolOnlineService`** keeps the process from unlock to log out, with a quiet notice (channel `ghalbol_online`, id 71003), so messages and calls arrive while the app is not on the screen or was swiped away. Its types are `remoteMessaging`, and `microphone` during a call; Play wants a declaration for each ([PLAY_STORE_LISTING.md](PLAY_STORE_LISTING.md)). When Android ends the process anyway and starts the service again, `GhalbolStart` opens the account (below). If the mailbox can't be reached for three minutes, the notice says so instead of "on". Opening the app again after a swipe makes a new activity in the same process: our own Java calls take it from `ghalbol_core::android_app`, not from `ndk_context`. The app asks for the password then only if it was locked, or after 5 minutes away for who chose that ([IDENTITY.md](IDENTITY.md)). **`GhalbolBootReceiver`** (injected via `scripts/apply-android-ux-bridge.sh` into cargo-makepad’s Java sources) receives `BOOT_COMPLETED` and `MY_PACKAGE_REPLACED`. **The account opens by itself:** `GhalbolStart` loads the library in the new process and opens the account without a window, with the key that Android Keystore keeps ([IDENTITY.md](IDENTITY.md)). So messages and calls arrive after a restart, an update, a wake-up signal, or when Android or the person ended the app, as in other chat apps; the window still asks for the password. Only where no key is kept (the password was not yet typed since the update to 1.4.0, or Android lost the key) it posts a notification (channel `ghalbol`, id 71002 = native `UNLOCK_ID`) whose tap opens the app. `dismiss_unlock_prompt()` clears it when the app is opened; who leaves without typing the password gets it back, without a sound. After **Log out** the account stays closed, without a notice.

**The phone stops the app.** Phones save battery in two ways, and the service prevents neither. The processor sleeps; an arriving packet wakes it for a moment. Or the phone pauses the app alone, which vivo does even with its own background setting allowed. Then nothing runs until the phone lets it. What the app does about it (`ghalbol_core/src/background.rs`, `GhalbolBattery.java`, `GhalbolWake.java`):

- **An empty signal through Google's push service** ends the pause when a message or a call waits ([GHALBOL_DELIVERY.md](GHALBOL_DELIVERY.md#waking-a-paused-phone)). Measured on a vivo with Android 15 and its normal battery setting on 2026-12-27, with a small test app: paused each time, awake within half a second for 8 of 8 signals, and then for about 5 seconds, whether or not it holds a wake lock.
- **A call to a closed account rings** (`GhalbolClosedCall.java`). When Android has ended the process and only the password opens the account, nobody knows who is calling. The notice (channel `ghalbol_calls_closed`) rings with the person's ringtone and opens the call page on a dark or locked phone, with **Open GhalBol** and **Decline**. Android itself plays the ringtone, by the phone's silent mode and do not disturb, so it goes on when the process ends. From Android 12 on the notice has the look of a call, whose green button says "Answer" and also opens the app; without that look Android 16 rings at the volume of ordinary notices. While it dials, the caller's app asks for a signal every 5 seconds, the last one 30 seconds after the beginning (`ghalbol_core/src/wake.rs`). After each, the phone rings 15 seconds more: so for the 45 seconds that a call dials, also when a signal gets lost, and at most 15 seconds longer than a caller who gives up sooner. An alarm ends the ringing. Some phones (vivo, Android 15) freeze the closed app between two signals and delete that alarm, so the notice also ends by itself 46 seconds after the first signal; Android then tells the app, which posts "Missed call", or rings on if a second call came meanwhile. A vivo holds that message back too, so when the app sees that it was frozen since the signal before, it posts "Missed call" at once, while the phone still rings; **Decline** or opening the app replaces it. On such a phone a caller who gives up sooner is heard for the whole 46 seconds. The end of a call itself can't reach a closed account. Only the first signal posts the notice: posted again, it would lose its ringtone. A signal doesn't say whose call it is, so one that comes while the phone rings only makes it ring on. One after the ringing, or more than 75 seconds after the first, counts as a new call and gets a new notice (`GhalbolClosedCallTimes.java`, tried by `scripts/check_closed_call_times.sh`). After **Decline** the phone stays silent until 50 seconds after the first signal. Callers with version 1.1.1 or older leave up to 24 seconds between two signals, so there the ringing has a pause, and it may start once more just before they give up. Once the account is open, the call arrives and rings with its name. If nobody opens the app, the notice "Missed call" stays. It makes no sound of its own: since Android 15, a notice within 10 seconds after a sound of the same app is muted, and that could be the next call. The caller's note about the call then comes as a mailbox signal, which would post "GhalBol is off" in its place: within a minute after "Missed call" such a signal changes nothing, a later one posts "Missed call" once more, with sound (`GhalbolBootReceiver.postWaitingNotice`). **Decline** only silences: a closed account can't tell the caller. While it rings, the notice "GhalBol is off" makes room for the call; after **Decline** it is back. A volume key ends the sound and keeps the page.
- **Little work in the background.** The mailbox upkeep reads the chats only after one of them or a contact has changed, and the loop for calls turns more slowly while the app is out of sight and in no call. The screens rest too: without a window in sight Makepad's drawing loop ticks 4 times a second and not at the pace of the display (`android_rest_out_of_sight`), and the poll that refreshes the screens comes every 4 seconds and not every 400 ms (`POLL_AT_REST` in `env_load.rs`, `host::at_rest`). A call or the app in front brings both back at once; messages, calls and their notices need neither.
- **It notices a stop** by comparing its clocks every 2 seconds. Then it asks the mailbox, the open sessions and the coord again at once. After a stop of a minute or more, a wake-up signal means that something waits and that the old connections are probably dead, so the app makes new ones at once, to the mailbox and to the call server, and closes the sessions with contacts from before the stop (an open one holds the offer of a call back): a phone may pause it again after five seconds, and while somebody calls there is no time to find out. Without a signal, a mailbox connection on which nothing arrives for 8 seconds after a ping is replaced without a wait; a large message on a slow line counts as arriving. The same happens on a new network and when the app comes to the front, and a connection silent for 4 minutes gets a ping anyway.
- **An alarm after 7 minutes of sleep** (`setAndAllowWhileIdle`, no permission needed) wakes the phone for 5 seconds, and the app notices the stop as above. While the app runs, the alarm is put off. It rings in a process of its own: when the phone pauses the app at that moment, Android counts the receiver as not responding and may close its process, which must not be the one with the connections. Google counts ten alarms an hour as reasonable.
- **It stays awake to finish**: 11 seconds after a stop, so that a mailbox that does not answer is given up before the phone sleeps again; 10 for a message or a new connection; 20 for the offer of a call from somebody who is not blocked. There is no lasting wake lock. Google Play warns people away from apps that hold one for hours.
- **It starts again** (`GhalbolOff.java`). Android starts the service anew after it ended the app, but not on every phone and not every time. The alarm above lives in another process, so it also looks whether the app is gone and has a new process open the account. Android 12 and newer refuse the service to an app that an alarm opened, and pause it after some seconds: messages that wait have arrived by then, the next alarm asks for new ones, and the first wake-up signal from Google starts the service. "Force stop" in the phone's settings, and phones that close an app in the same way, take every alarm and signal along, for every app; then nothing runs until the person opens the app. If messages and calls could not arrive for more than 10 minutes, a line above the chats says from when to when, once, with the reason on a tap (`was_off`). There are no repeated reminders.
- **It asks about the battery only where nothing else helps**: when the background is forbidden, on a phone without Google Play services, where no signal can end a pause (`GhalbolWake.canWake`), or where the signal twice did not end it: a message waited in the mailbox for five minutes or more while the app stood still (`Looks` in `background.rs`). The person is told at most twice: once with Android's battery page, and if the app is still paused with that allowed, once with the page of the phone's maker. Everywhere else the signal ends the pause, and the page is only in Settings. Measured before that signal existed: a vivo with Android 15 paused the app one second after the screen went dark and held back its alarm; with battery use "Unrestricted" it was not paused. No maker documents its page, so each is tried and Android's app page is the last.

The app does not ask for `REQUEST_IGNORE_BATTERY_OPTIMIZATIONS`. Play allows that only for some kinds of apps, and not for a messenger that can use Google's push service; opening the list of battery settings is allowed for all.

`scripts/build_android_app.sh` runs the bridge on every build. It makes the Android files anew from the pinned Makepad revision, so an older version of a part is replaced (a file it did not write itself is kept under `.ghalbol-bridge/` in the Makepad checkout). When a part no longer fits, it stops the build with `error: Android bridge: …` before changing anything.

---

## iPhone

Not published. State, gaps and last tests: [IPHONE_PLAN.md](IPHONE_PLAN.md). `.github/workflows/ios.yml` builds it and uses two copies of it in a simulated iPhone.

---

## P1 — Repo and servers

### P1.1 CI

`.github/workflows/ci.yml`, on every pull request and after every merge into `pre-production` or `main` (warnings are errors):

| Job | What |
|-----|------|
| Rust tests (Linux) | `cargo test` for core, coord, delivery and the app; `cargo check --workspace --all-targets` |
| Windows cross-check | `cargo check -p ghalbol_app --target x86_64-pc-windows-gnu` |
| Android check | `./scripts/check_android.sh` — app + core the way cargo-makepad compiles them (needs only the NDK) |
| Packaging scripts | `bash -n` on every script; `scripts/check_*.sh`; PowerShell parse of `scripts/windows/*.ps1` |

Local checks for the UI contract:

```bash
cargo test -p ghalbol_core --lib -- --test-threads=1 identity_invite_password_and_locale outbound_send_marks_an_unknown_contact_known availability_presets_persist_and_cap_at_64 transcript_page_keeps_delivery_and_has_more hidden_room_does_not_send_a_new_read_ack qr_png_roundtrip set_contact_trust_updates_flags
cargo test -p ghalbol_app
```

Those cover create/unlock, backup reveal, invite join, block, password change, locale, QR decode, contact trust, availability, transcript pages, the hidden-room read gate, delivery ticks, and every language catalog.

### P1.2 Servers survive reboot

Both programs run as system units on one server: [ghalbol_coord/deploy/README.md](../ghalbol_coord/deploy/README.md). After a reboot `GHALBOL_SERVER=<ssh name> scripts/deploy_servers.sh --check` must pass: both names answer, and the monthly traffic limit is set.

---

## P2 — Site and store

### P2.1 Privacy and store URLs

Served from `sites/ghalbol/static/index.html`. Canonical Markdown: [PRIVACY_POLICY.md](PRIVACY_POLICY.md) and [legal/README.md](legal/README.md).

| URL | Use |
| --- | --- |
| https://ghalbol.com/privacy | Play and Microsoft Store privacy policy |
| https://ghalbol.com/terms | Terms |
| https://ghalbol.com/support | Support URL |
| https://ghalbol.com/data-deletion | Data deletion |
| https://ghalbol.com/about | Names |

Play packaging: [PUBLISH_PLAY_STORE.md](PUBLISH_PLAY_STORE.md). Windows: [PUBLISH_WINDOWS_STORE.md](PUBLISH_WINDOWS_STORE.md). Preview: `./sites/ghalbol/scripts/preview-web.sh`.

### P2.2 Linux download and deploy

The package runs on Linux systems at least as new as the one it was built on: a build on Ubuntu 24.04 needs glibc 2.38 (Ubuntu 24.04, Debian 13, Fedora 39). `install.sh` says so on an older system and names missing libraries. Build on the oldest system you want to support, and keep the names in `scripts/linux/install.sh` in step.

```bash
./scripts/package_linux_release.sh
./sites/ghalbol/scripts/preview-web.sh    # local check
./sites/ghalbol/scripts/deploy-firebase.sh
```

Confirm `/`, `/download/linux`, `/download/android`, `/privacy`, `/terms`, `/support`, `/data-deletion`, `/about`, `/downloads/ghalbol-linux-x64.tar.gz`, and `/.well-known/assetlinks.json`.

### P2.3 Play listing

Use [PLAY_STORE_LISTING.md](PLAY_STORE_LISTING.md). Icon source: `docs/assets/app_icon.png`. Upload the AAB from P0 Android, set the privacy URL, and roll out internal testing.

Store screenshots are taken from the running app (phone or desktop) and uploaded in Play Console. They are not generated in this repo.
