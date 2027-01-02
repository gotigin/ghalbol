# GhalBol for iPhone: the plan

**Status, 2026-12-31:** in progress. GhalBol runs in Apple's simulator: accounts, messages, files, every page of Settings and a call from ringing to its end. The wake-up through Apple is written. Nothing has run on a real iPhone. Not published, and not in Apple's program yet. To go on with the work, begin at [Where the work stands](#where-the-work-stands).

This page keeps three things apart: what is **decided**, what is a **fact** (with where it comes from), and what is **not tried**. Facts from the web were looked up on 2026-12-29. Apple and GitHub change their rules, so look again before relying on one.

## Where the work stands

Written on 2026-12-30 so that anybody can go on from here. Everything is in pull request 228 (branch `claude/project-thread-myn48m`). The Mac version is pull request 227 ([MAC_PLAN.md](MAC_PLAN.md)); both change some of the same files, and `scripts/macos/hand.swift` is the same in both.

**Done**

- The app builds for the simulator, and the type check for a real iPhone passed on GitHub's Mac (last at commit `b302563`; it runs only after the simulator test has passed).
- It starts, draws its first page correctly, and its buttons answer a tap (commit `a628d20`, run 52806612878, third attempt).
- One iPhone opens the other's invitation link, and messages go both ways, with their ticks, light and dark (run 52916578513).
- The paused app hears the signal for a message. The question about the camera, its page ("no camera" in a simulator), Contacts, blocked contacts, the QR code, pasting a link, Ringtone and Message sound work (run 52992898453). An account and Settings work on a simulated iPad (run 52974573211).
- Two copies of the app on a simulated iPhone rang and talked: GhalBol's own page, way "Direct", sound in both directions for half an hour with 26 and 29 short gaps (run 53014904376).
- That call was also ended, and the message about it stands in the chat. Every page of Settings, "Write to us" up to its arrival, the private key, the password, the language, the App log and the question before Delete account work (run 53037793045).
- A long press in a field offers Copy, Cut and Paste also when another field had the focus (`patches/makepad/menu_of_the_field_in_focus.rs.patch`), and the whole test passed for the first time, with all five pictures for the App Store (run 53072739053).
- The account opens by itself when Apple's signal starts the app, while the window still asks for the password, as on Android (`kept_open.rs`). In run 53311237072 a message arrived after such a start before the password was typed. For that a simulated iPhone needs `application-identifier` in the program, or the Keychain refuses every key (`scripts/build_ios_app.sh`).
- Categories, and the pages on an iPhone held sideways, work (the same run).
- Blocking a stolen account works, and the contact is told. The whole test passed with everything up to PR 279 (run 53322074078).
- The package for the store is built, checked and signed with a test certificate (run 53003647861). Only Apple's own check is left.
- Some parts are written but have not run; see [What is written](#what-is-written).

**Not done**

- Untried in the simulator: sending a file (its page opens), a video call (there is no camera).
- Apple's page for calls can only be tried on a real iPhone. In run 52992898453 the call was declined the moment it was reported to that page, with nobody touching it. So in a simulator GhalBol's own page rings (`ios_calls.rs`).
- What is under [What is still missing](#what-is-still-missing), the wake-up above all.

**The black page (solved)**

The app stayed open but drew nothing. In Makepad the first draw starts the app, and after any event with nothing to do Makepad rests the view it draws on. The likely order: the simulator reported its keyboard before the first draw, the view was put to rest, and the first draw never came. `patches/makepad/ios_scene_and_links.rs.patch` now never rests the view before the first draw, and keeps an early keyboard report for the start. After that change the page appeared. The order itself was read from the source, not watched.

**Typing (solved)**

On a slow page a short tap counted as a long one, so a field got no keyboard: a touch now has its real time (Makepad patch). And with another keyboard connected, iOS hides the one on the screen; GhalBol took that for "the person closed it" and left the field. On iPhone the field now stays (`main.rs`, `VirtualKeyboardEvent::DidHide`). Letters were also lost in some runs because the first tap on a field makes iOS load its keyboard: the app stood still for about 20 seconds on GitHub's small Mac (run 52883772886), and the test typed meanwhile. The test now waits for the keyboard's report. How long this takes on a real iPhone is one of the last tests. In the simulator the app's log has lines `typing: …` with what happens to touch, focus and keyboard, never the letters.

**The text of another field (solved)**

All fields share one view of iOS, which reports its whole text after each letter. In run 52954722526 the second password field got the ten letters of the first one as well, so "New password and confirmation do not match". Read in Makepad's source: when a letter came before the view had been given the text of the new field, Makepad kept the old text. `patches/makepad/ios_text_of_each_field.rs.patch` gives the view the new text at once, whatever it holds.

**Starting a test on GitHub's Macs**

- A push to the pull request starts `.github/workflows/ios.yml`. A run that is still going is finished first. To repeat a run without a change: "Re-run failed jobs" on its page.
- It takes about 35 minutes when everything is built anew, and about 10 when the earlier build was kept. When GitHub has no free Mac, the job is cancelled after 15 minutes with "not acquired by Runner": nothing was tested, start it again.
- `scripts/ios/check-app.sh` uses the app as a person would and prints `ok` or `FAILED` for each step. After a failure it prints the words on the page, what the app is doing, its views and the messages of iOS.
- Pictures are in the artifact, and in the log as lines `picture <name> <base64 of a JPEG>`.
- What the test and the pictures for the store share is in `scripts/ios/simulator.sh`; the latter: [APP_STORE_LISTING.md](APP_STORE_LISTING.md#pictures).
- On a Mac: `./scripts/build_ios_app.sh --dev --simulator`, `cargo build -p ghalbol_coord -p ghalbol_delivery`, then `./scripts/ios/check-app.sh "dist/ios/GhalBol Dev.app" out`.

**Red runs**

The iPhone test is red as soon as one step fails. Before run 53072739053 every run was red, mostly through the test's or the slow Mac's fault. Collect changes and push once for each test. "Run workflow" by hand is only there once the file is on the main branch.

**The signal in the simulator**

In run 52936649607 iOS showed "New message", but told the app nothing: "No valid 'aps-environment' entitlement string found". `scripts/ios/entitlements.plist` now asks for it. A simulated iPhone reads it from the program itself (`apps/ghalbol/build.rs`), a real one from the signature, which does not exist yet. With it that line was gone (run 52944730718). The app itself hears the signal since the test copy has the background mode "fetch" (run 52974573211).

**A page meant for Android (solved)**

After a pause GhalBol told the person to find a setting for running in the background. An iPhone pauses every app and has no such setting, so the page no longer comes there (run 52927881137, `background.rs`).

**The package for the store**

`scripts/package_ios.sh`, see [APPLE_STEPS.md](APPLE_STEPS.md). The icon for iPhone is its own file (`apps/ghalbol/resources/ios/icon_1024.png`): the other one has black corners and a transparency layer, and iOS rounds the corners itself.

**The next steps**

1. **The wake-up through Apple:** written for the app and the message server ([below](#the-wake-up-through-apple)). The test sends a signal for a message with `simctl push`; the simulator hands it to the app only as a "fetch", so the test copy has that background mode and the patch for Makepad takes it in simulators. Signals for calls can't be played in the simulator.
2. **After joining Apple's program:** [APPLE_STEPS.md](APPLE_STEPS.md), the live message server, then [the last tests](#the-last-tests-on-a-real-iphone).

**Rules that apply:** nothing is merged before 1.3.0 is out. The live message server, Apple's program, payments and certificates each need the owner's own yes. Tests are never skipped to get a pass.

## Decided

1. **When:** started on 2026-12-30, together with the Mac version ([MAC_PLAN.md](MAC_PLAN.md)). Parts that both need exist once.
2. **Without our own Mac:** building, trying it in Apple's simulator (a simulated iPhone) and the upload to Apple all run on the Macs that GitHub lends to public repositories.
3. **A real iPhone only for the last tests:** sound at the ear, camera, ringing while the phone is locked, and calls over mobile data. **Calls are not published before these tests have passed.**
4. **Joining Apple's developer program comes last,** when the app is nearly ready. GhalBol joins as the company, Gotigin. Until then nothing is paid.

The rules of the other versions hold here too: direct connections first and the server only as a backup, everything encrypted, and the owner's key always opens what is theirs ([DESIGN.md](DESIGN.md), [TRANSPORT.md](TRANSPORT.md)).

## Facts from outside

| Fact | Source |
| --- | --- |
| GitHub's standard Macs are free for public repositories. Labels for Apple's own processors: `macos-15`, `macos-26`, `xcode-27` (3 processor cores, 7 GB memory, 14 GB disk) | [GitHub](https://docs.github.com/en/actions/reference/runners/github-hosted-runners) |
| Since 2026-04-28 Apple takes only apps built with Xcode 26 or newer and the iOS 26 SDK or newer | [Apple](https://developer.apple.com/support/upcoming-requirements/) |
| An app built with the SDK of the release after iOS 26 does not start unless it uses Apple's "scene" life cycle | [Apple's forum, quoting technote TN3187](https://developer.apple.com/forums/thread/813300) |
| Builds can be uploaded with the command line tool `altool`, with Transporter or through the App Store Connect API, not only by hand in Xcode | [Apple](https://developer.apple.com/help/app-store-connect/manage-builds/upload-builds/) |
| TestFlight, Apple's app for test versions: up to 100 testers of our own team and 10,000 others, each build for 90 days. The first build for others is reviewed by Apple | [Apple](https://developer.apple.com/help/app-store-connect/test-a-beta-version/testflight-overview/) |
| A company needs to be a legal entity with a D-U-N-S number, a public website and a work email address at the website's domain. 99 US dollars a year. The store shows the company as the seller | [Apple](https://developer.apple.com/help/account/membership/program-enrollment/) |
| Joining through Apple's Developer app needs an iPhone, an iPad or a newer Mac, the same one from beginning to end | [Apple](https://developer.apple.com/support/app-account) |
| When a person leaves an app, iOS suspends it after a short moment. Extra time is given only for certain purposes, such as internet calls and push notifications | [Apple](https://developer.apple.com/documentation/uikit/preparing-your-ui-to-run-in-the-background.md) |
| An app that is woken for a call (PushKit) must show Apple's own call screen (CallKit). An app without CallKit may not use this wake-up | [Apple](https://developer.apple.com/documentation/pushkit/responding-to-voip-notifications-from-pushkit.md) |
| Finding devices in the same Wi-Fi needs the person's permission. An app that sends the search itself (multicast) also needs a special entitlement. The simulator does not show this permission | [Apple, TN3179](https://developer.apple.com/documentation/technotes/tn3179-understanding-local-network-privacy.md) |
| The cameras of BrowserStack's rented phones are taped over, so renting does not replace the last tests | [BrowserStack](https://www.browserstack.com/docs/app-live/native-device-features) |

## What Makepad already has

Read in the source of the version we pin, `1f60033e` (`platform/src/os/apple/`, `tools/cargo_makepad/src/apple/`). None of it has been run with GhalBol.

| Part | State |
| --- | --- |
| Screen, touch, keyboard, text selection, copying text | There, drawn with Metal |
| Microphone and loudspeaker | There, with Apple's own echo cancelling (`VoiceProcessingIO`). It **always sends sound to the loudspeaker** unless a headset is connected; our calls need the ear as well |
| Camera | Pictures and preview are there (`av_capture.rs`) |
| Choosing and saving files | There |
| Permission questions for microphone and camera | There |
| Building | `cargo makepad apple ios` builds for the simulator, starts it there, and installs on a connected iPhone. **No package for the App Store.** Our own `Info.plist` entries can be added |
| Scene life cycle | **Missing** in the source, and needed (see the facts above) |
| Opening a web address, or being opened by a link | **Missing**: `open_url` only reports an error, and there is no handler for incoming links |
| Video compression for calls | **Missing** on iPhone: the encoder and decoder for files are for the Mac only |
| Call screen, wake-up, notices, Face ID, Apple's key store (Keychain), the share sheet | **Missing** |

## What is written

**Written** means: it passes the type check for iPhone. It says nothing about whether it works; the last column does.

| Part | Where | Tried |
| --- | --- | --- |
| Building the app without Xcode's project files | `scripts/build_ios_app.sh`, `scripts/ios/Info.plist` | Yes, for the simulator |
| Test that uses two copies of the app in a simulated iPhone as a person would | `scripts/ios/check-app.sh`, `.github/workflows/ios.yml` | Yes |
| Each text field keeps its own text | `patches/makepad/ios_text_of_each_field.rs.patch` | Yes |
| Scene life cycle, and links that open the app | `patches/makepad/ios_scene_and_links.rs.patch`, `ios_app.rs` | Yes |
| Web pages, files in other apps, share sheet, settings page | `ios_app.rs` | No |
| Key of the device in the Keychain, notices, system voice | Shared with the Mac: `device_key.rs`, `apple_notice.rs`, `apple_speech.rs` | On the Mac: see its plan |
| Wi-Fi or mobile data | `apple_network.rs`, for both | No |
| Face ID and Touch ID | `ios_biometric.rs` | No |
| Sound of a call: ear, loudspeaker, headset, dark screen at the ear, coming back after another call | `call_media/ios_audio.rs`, on Apple's voice unit in `apple_audio.rs` | Sound both ways in the simulator, the rest no |
| Camera for calls, photos and scanning | `ios_camera.rs` | Only its question and its page |
| Video compression by Apple's hardware, OpenH264 behind it | `call_video/codec_videotoolbox.rs`, for both | Its tests run on GitHub's Mac |
| Ringing on the call page of iOS while GhalBol is not in front | `ios_calls.rs` | No |

## What is different on iPhone, and why

| On iPhone | Why |
| --- | --- |
| Behind another app, a call rings on Apple's call page. In front, GhalBol's own page rings | Only Apple's page may ring there, and an app that is woken for a call must use it |
| Calls are not in the phone's own list of calls | Apple copies that list to its cloud. GhalBol has its own |
| No service that keeps the app running | iOS has none. Until the wake-up through Apple exists, messages and calls arrive only while GhalBol is open and a short moment after |
| Saving a file opens the share sheet | There the person chooses the place |
| GhalBol's own echo cancelling is off in calls | Apple's voice unit has done it already |
| Runs on an iPad only in the size of a phone | The store asks for tests and pictures of every kind of device |

## What is still missing

| Part | Needed |
| --- | --- |
| Wake-up signal | Written ([below](#the-wake-up-through-apple)); the live server and Apple's key are missing |
| Devices in the same Wi-Fi | The person's permission, and either Apple's entitlement for our own search (`mdns-sd`) or Apple's search (Bonjour) |
| Receiving pictures and files from other apps | An extension of its own in the app |
| Copy of the account | The account file works. The app's folder is kept out of iCloud's and the computer's backup (`ios_app.rs`, `keep_out_of_backups`), so a new iPhone starts without the account and needs the file or the private key. A switch as on Android can come later |
| A photo that is upright although the screen's turning is locked | Apple's motion sensors |
| Words | Some texts say "fingerprint" where the phone has Face ID |
| Website | App Store link and the file that lets invitations open the app ([WEB_SITE.md](WEB_SITE.md)) |

## The wake-up through Apple

Written, and off on the live server: that change needs its own go-ahead. Our signal for Android is **empty**. Apple's cannot be, because iOS wakes a closed app only for something it can show at once, so calls and messages have separate signals.

- **Call:** a PushKit signal (`ios_wake.rs`). The app must show Apple's call page at once, before it knows who calls (`ios_calls.rs`). It rings with "GhalBol", asks our server, and puts in the name. If the account is closed it says "Open GhalBol"; whoever answers then is connected as soon as the account is open. Without a call the ringing ends 12 seconds after the last signal; the caller's app asks for one every 5 seconds. A signal that arrives just after a call shows the page only for a moment.
- **Message:** a notice with the fixed words "New message" in the language of the iPhone, from `Localizable.strings` in the app. iOS shows it also when the app was closed by hand. Where iOS lets the app run for a moment, the app gets the message and puts its own notice, with the name, in that place.
- **No notice for what is no new message:** status, edits, reactions, deletions. The app marks these with `quiet` when it hands them to the mailbox. This is one thing more that our server learns.
- **What Apple learns:** that this device got a signal from GhalBol, when, and whether it was for a call or a message. No name, no text, no key of a person. This has to be in the privacy policy before the app is published.
- **On the server:** `GHALBOL_DELIVERY_APPLE_KEY_FILE`, `_KEY_ID`, `_TEAM` ([GHALBOL_DELIVERY.md](GHALBOL_DELIVERY.md)). Without them nothing changes there. The key comes from Apple's program and stays on the server.
- **Blocked people** give no signal: the app tells the server who they are (`wake.refuse`). Only an iPhone does, because Android's signal is silent and the app sorts it out itself.
- **Known limit:** the server doesn't know which chats are muted. If iOS doesn't let the app run, "New message" also appears for those.
- **Opening the account:** the key that opens it without a password is readable while the iPhone is locked, but not before it was unlocked once after a start, and not on another device.
- **Its sound:** the signal always names the file `message.wav`; see [Ringtone and message sound](#ringtone-and-message-sound).
- **Not tried:** all of it with Apple's real service. It needs the membership and a real iPhone.

## Ringtone and message sound

Written, in `ios_sounds.rs`; the choice itself is kept as on a computer (`desktop_sounds.rs`). iOS plays both sounds, not GhalBol, and Apple allows different things for the two:

| | GhalBol's | The iPhone's own | None | A file of one's own |
| --- | --- | --- | --- | --- |
| Message ([Apple](https://developer.apple.com/documentation/usernotifications/unnotificationsound)) | yes | yes | yes | yes, its first 15 seconds |
| Ringtone ([Apple](https://developer.apple.com/documentation/callkit/cxproviderconfiguration/ringtonesound)) | yes | yes | yes | **no**: only files inside the app |

- **Message:** the app writes the chosen sound to `Library/Sounds/message.wav`. The signal names this file for everybody, so neither our server nor Apple learns what was chosen. Without the file iOS plays its own sound.
- **Ringtone:** `apps/ghalbol/resources/ios/ghalbol_ring.caf` is GhalBol's ring from Android in a format that Apple takes, and `ghalbol_silence.caf` is a second of nothing.
- **The default ringtone is the phone's own** (decided 2026-12-31); for messages it is GhalBol's sound. Only iOS can play the phone's own ringtone. So with it, Apple's strip for a call comes also while GhalBol is in front; with GhalBol's ring only GhalBol's page rings there.
- iOS gives no list of its sounds, and an app can't play them, so the row for the iPhone's own has no button to listen.
- **Not tried:** hearing any of it. The simulator only shows that the pages work.

## Words that Apple doesn't want

Apple's rule [2.3.10](https://developer.apple.com/app-store/review/guidelines/) forbids the names, icons and pictures of other mobile platforms and other app stores, in the app and on its store page.

- **In the app:** the texts with "Google" are about the copy in the Google backup, which iPhone doesn't show. No other text in the app names Android or Google Play.
- **On the store page:** its texts and pictures must not say "Android" or "Google Play". Instead of "works with Android" write "with friends on other phones and computers". Pictures come from the iPhone.

## Not tried

- Whether our Makepad changes (`patches/makepad/`) fit and work on iPhone. Many are for Android only; the ones for text matter here too.
- What sound, camera and the call screen do in the simulator on such a Mac. Developers [report](https://developer.apple.com/forums/thread/796868) that the simulator gets no push address on virtual Macs like GitHub's, so the real wake-up probably needs the iPhone.
- Whether direct connections work on iPhone as they do on Android.
- Apple's review. What its rules mean for GhalBol: [APP_STORE_LISTING.md](APP_STORE_LISTING.md#usual-reasons-for-a-refusal).

## Order of work

1. **Compile.** Done; `.github/workflows/ios.yml` keeps it so.
2. **Start in the simulator.** Every screen, account, messages, files, links. Includes the scene life cycle in Makepad.
3. **Phone parts.** Keychain, Face ID, notices, sharing, network changes.
4. **Calls.** Sound, camera, video, then CallKit. As far as the simulator goes.
5. **Wake-up through Apple,** in the app and on the message server. A change on the live server needs its own go-ahead.
6. **Nearly ready:** the owner's steps after the enrolment ([APPLE_STEPS.md](APPLE_STEPS.md)). Signing keys are kept as GitHub secrets, never in the repository.
7. **Last tests on the real iPhone,** with TestFlight: ear, camera, ringing while locked, mobile data, and calls with Android, Linux and Windows.
8. **App Store:** store page, privacy details, review, website.

## The last tests, on a real iPhone

What GitHub's Macs cannot show. Needed: the iPhone with the test version (TestFlight, [APPLE_STEPS.md](APPLE_STEPS.md)), and a second device with GhalBol. About an hour.

**Without our change on the live message server**

1. **First start:** tap the first field: the keyboard opens without a noticeable wait. Make a new account. Look at it in the light and the dark look, with larger text, and with the phone on its side.
2. **Link and camera:** open an invitation from Mail or Messages; GhalBol opens. Scan an invitation. Take a photo, send it, save one that arrived.
3. **Voice call:** at the ear (the screen goes dark), loudspeaker, wired and Bluetooth headset, changing during the call. The other side hears no echo.
4. **Video call:** both cameras, phone turned, camera off and on. Ten minutes: the picture stays smooth and sharp, and the phone doesn't get hot.
5. **Leave the app during a call:** another app, then the screen off. The call goes on. It also goes on, or comes back, after a normal phone call.
6. **Networks:** change between Wi-Fi and mobile data in a call. It says "Direct" where it does on Android. In a Wi-Fi without internet, iOS asks for the local network, and messages arrive.
7. **Face ID:** switch it on, close the app, open it. Then somebody else tries.
8. **Sounds:** choose a ringtone and a message sound, and hear both.

**After the change on the live message server**

9. **App closed, phone locked:** a message shows "New message" or the name, and a call rings on Apple's page with the caller's name. Again after half an hour in which nobody touched the phone.
10. **After a restart of the iPhone:** unlock it once, don't open GhalBol, and have somebody call. It rings with the name, and GhalBol still asks for its password when opened.
11. **Muted:** with "Do Not Disturb" on, nothing rings, and the missed call stands in the chat.
12. **A blocked person** calls: nothing rings.

**After the first version is in the App Store**

13. **Update:** with an older version installed, a line above the chats tells of the new one, and its button opens GhalBol's page in the App Store.
