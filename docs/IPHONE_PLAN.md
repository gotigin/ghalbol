# GhalBol for iPhone: the plan

**Status, 2026-12-30:** started. The code for iPhone is written up to the call page of iOS and passes the type check. The first complete build and start on GitHub's Macs is the next step; until it is done, nothing below has run on an iPhone or in Apple's simulator. Not published, and not in Apple's program yet.

This page keeps three things apart: what is **decided**, what is a **fact** (with where it comes from), and what is **not tried**. Facts from the web were looked up on 2026-12-29. Apple and GitHub change their rules, so look again before relying on one.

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
| Building the app without Xcode's project files | `scripts/build_ios_app.sh`, `scripts/ios/Info.plist` | No |
| Test that uses the app in two simulated iPhones as a person would | `scripts/ios/check-app.sh`, `.github/workflows/ios.yml` | No |
| Scene life cycle, and links that open the app | `patches/makepad/ios_scene_and_links.rs.patch`, `ios_app.rs` | No |
| Web pages, files in other apps, share sheet, settings page | `ios_app.rs` | No |
| Key of the device in the Keychain, notices, system voice | Shared with the Mac: `device_key.rs`, `apple_notice.rs`, `apple_speech.rs` | On the Mac: see its plan |
| Wi-Fi or mobile data | `apple_network.rs`, for both | No |
| Face ID and Touch ID | `ios_biometric.rs` | No |
| Sound of a call: ear, loudspeaker, headset, dark screen at the ear, coming back after another call | `call_media/ios_audio.rs`, on Apple's voice unit in `apple_audio.rs` | No |
| Camera for calls, photos and scanning | `ios_camera.rs` | No |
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
| Wake-up signal | A way through Apple's servers, in the app and in `ghalbol_delivery` (below) |
| Devices in the same Wi-Fi | The person's permission, and either Apple's entitlement for our own search (`mdns-sd`) or Apple's search (Bonjour) |
| Receiving pictures and files from other apps | An extension of its own in the app |
| Copy of the account | The account file works. iOS also copies an app's files into the person's device backup: they are encrypted, but what belongs there has to be decided |
| A photo that is upright although the screen's turning is locked | Apple's motion sensors |
| Words | Some texts say "fingerprint" where the phone has Face ID |
| Website | App Store link and the file that lets invitations open the app ([WEB_SITE.md](WEB_SITE.md)) |

## The wake-up through Apple: a plan

Nothing of this is built, and a change on the live server needs its own go-ahead. Our wake-up signal is **empty** on purpose, and Android tells a call from a message by how long the signal is good for. On iPhone a call signal must lead to Apple's call screen, so calls and messages need two separate signals. What Apple can learn from that has to be written down, as it is for Google.

- **Call:** a PushKit signal. The app must show Apple's call page at once, before it knows who calls: it rings with "GhalBol", asks our server, and puts in the name, or ends the ringing when nobody calls any more.
- **Message:** a notice with fixed words ("New message") that carries nothing else. iOS shows it also when the app was closed by hand. An empty silent signal is not enough: iOS delivers those when it likes.
- **What Apple learns:** that this device got a signal from GhalBol, when, and whether it was for a call or a message. No name, no text, no key of a person.
- **On the server:** a second kind of address next to Google's, and a signing key from Apple's program. The key stays on the server like the one for Google.
- **Still open:** what a locked account shows, since then the app cannot know the name.

## Not tried

- The C code in the Tor, video and encryption libraries: it has to build for iPhone with Apple's tools.
- Whether Makepad's simulator build runs on GitHub's Macs, and whether 7 GB of memory and 14 GB of disk are enough for ours.
- Whether our Makepad changes (`patches/makepad/`) fit and work on iPhone. Many are for Android only; the ones for text matter here too.
- What sound, camera and the call screen do in the simulator on such a Mac. Developers [report](https://developer.apple.com/forums/thread/796868) that the simulator gets no push address on virtual Macs like GitHub's, so the real wake-up probably needs the iPhone.
- Whether direct connections work on iPhone as they do on Android.
- Apple's review: its questions about encryption, the privacy details for the store page, and its rules for chat apps. Not looked up yet.

## Order of work

1. **Compile.** Done; `.github/workflows/ios.yml` keeps it so.
2. **Start in the simulator.** Every screen, account, messages, files, links. Includes the scene life cycle in Makepad.
3. **Phone parts.** Keychain, Face ID, notices, sharing, network changes.
4. **Calls.** Sound, camera, video, then CallKit. As far as the simulator goes.
5. **Wake-up through Apple,** in the app and on the message server. A change on the live server needs its own go-ahead.
6. **Nearly ready:** get an iPhone, join Apple's program as Gotigin, set up signing and the upload from GitHub. Signing keys are kept as GitHub secrets, never in the repository.
7. **Last tests on the real iPhone,** with TestFlight: ear, camera, ringing while locked, mobile data, and calls with Android, Linux and Windows.
8. **App Store:** store page, privacy details, review, website.

## The last tests, on a real iPhone

What GitHub's Macs cannot show. Each with another device that has GhalBol (Android or a computer).

1. **First start:** new account, and an account file from another device. Keyboard, turning the phone, larger text, dark look.
2. **Face ID:** switch it on, close the app, open it. Then let somebody else try.
3. **Voice call:** at the ear (the screen goes dark), loudspeaker, wired and Bluetooth headset, changing during the call. No echo on the other side.
4. **Video call:** both cameras, phone turned, camera off and on, at least ten minutes for heat and battery.
5. **Two calls:** a normal phone call arrives during a GhalBol call. Afterwards both sides hear each other again.
6. **Leaving the app during a call:** another app, and the screen off. The call goes on.
7. **Networks:** Wi-Fi, mobile data, and changing between them in a call. The call says "Direct" where it does on Android.
8. **Same Wi-Fi without internet:** iOS asks for the local network; messages arrive.
9. **Camera:** scan an invitation, take a photo, send it, save one that arrived.
10. **Links:** an invitation opened from Mail or Messages opens GhalBol.
11. **After the wake-up exists:** ringing and messages with the app closed, the phone locked and "Do Not Disturb" on.
