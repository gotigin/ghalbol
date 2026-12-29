# GhalBol for iPhone: the plan

**Status, 2026-12-29:** decided, not started. GhalBol has never been built or tried for iPhone.

This page keeps three things apart: what is **decided**, what is a **fact** (with where it comes from), and what is **not tried**. Facts from the web were looked up on 2026-12-29. Apple and GitHub change their rules, so look again before relying on one.

## Decided

1. **When:** work starts as soon as the version after 1.1.1 is out.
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

## What GhalBol is missing

Read in our code on 2026-12-29. Most of the shared logic (accounts, encryption, messages, contacts, connections) names no system and should carry over. The code decides by system in many places, and iPhone is in none of them.

**It does not compile for iPhone as it is.** `ghalbol_core/Cargo.toml` brings in `image`, `rqrr`, `openh264` and `cpal` only for Linux, Mac, Windows and Android, but `photo.rs` uses `image` and `call_video/codec_h264.rs` uses `openh264` on every system. `voice_note` is left out on iPhone (`lib.rs`), but `host/messaging.rs` calls it. These are the first things to fix; more will show up after them.

| Part | Now | Needed |
| --- | --- | --- |
| Call sound | Silence on systems we don't know (`call_media/audio_device.rs`) | Sound through Apple's voice unit; ear, loudspeaker and headset; working together with CallKit. Phase P3 of [GHALBOL_CALL_NATIVE_V2.md](GHALBOL_CALL_NATIVE_V2.md) |
| Camera | "not available on this platform" (`call_video/capture.rs`) | Front and back camera for calls, photos and scanning a code |
| Video | OpenH264, which uses the processor | Apple's hardware (VideoToolbox), as Android has its own. Phase V4 of [GHALBOL_VIDEO_NATIVE_V1.md](GHALBOL_VIDEO_NATIVE_V1.md) |
| Ringing | Android and computers only (`incoming_call_notify.rs`) | CallKit and PushKit, also while the app is closed or the phone locked |
| Wake-up signal | The app asks Google for an address (`wake.rs`), and the server sends to Google ([GHALBOL_DELIVERY.md](GHALBOL_DELIVERY.md)) | A second way through Apple's servers, in the app and in `ghalbol_delivery` |
| Messages in the background | Android keeps the app running with a service of its own | iPhone allows no such service: the connection ends when the app is suspended, and the wake-up has to do the work |
| Notices | Nothing happens (`message_notify.rs`) | Notices for messages and missed calls, cleared after reading |
| Keeping the key | "No safe place" (`device_key.rs`), so the app would always ask for the password | Keychain |
| Face ID and Touch ID | Android only (`android_biometric.rs`) | Apple's LocalAuthentication |
| Sharing, files, pictures on the clipboard | Android's way, or computer libraries (`rfd`, `arboard`) that the app adds for every system except Android | Makepad's file dialogs, the share sheet, and receiving from other apps |
| Links | Would call `xdg-open`, a Linux program (`links.rs`) | Opening web pages, and invitations that open the app (`ghalbol://` and `https://ghalbol.com/connect`) |
| Wi-Fi or mobile data | Unknown (`p2p/network_transport.rs`) | Apple's network monitor, needed for the direct way ([TRANSPORT.md](TRANSPORT.md) § Network truth) |
| Devices in the same Wi-Fi | Our own search (`mdns-sd`, `connect/lan_discovery.rs`) | The person's permission, and either the entitlement or Apple's own search (Bonjour) |
| Copy of the account | Google's backup on Android, and the account file ([ACCOUNT_COPY.md](ACCOUNT_COPY.md)) | The account file, and a decision about a locked copy in Apple's backup |
| Website | "GhalBol does not run on this device yet" ([WEB_SITE.md](WEB_SITE.md)) | App Store link and the file that lets invitations open the app |

One thing needs a design first. Our wake-up signal is **empty** on purpose, and Android tells a call from a message by how long the signal is good for. On iPhone a call signal must lead to Apple's call screen, so calls and messages need two separate signals. What Apple can learn from that has to be written down, as it is for Google.

## Not tried

- What else stands in the way of compiling, after the known errors. The Tor and encryption libraries contain C code that has to build for iPhone too.
- Whether Makepad's simulator build runs on GitHub's Macs, and whether 7 GB of memory and 14 GB of disk are enough for ours.
- Whether our Makepad changes (`patches/makepad/`) fit and work on iPhone. Many are for Android only; the ones for text matter here too.
- What sound, camera and the call screen do in the simulator on such a Mac. Developers [report](https://developer.apple.com/forums/thread/796868) that the simulator gets no push address on virtual Macs like GitHub's, so the real wake-up probably needs the iPhone.
- Whether direct connections work on iPhone as they do on Android.
- Apple's review: its questions about encryption, the privacy details for the store page, and its rules for chat apps. Not looked up yet.

## Order of work

1. **Compile.** Add iPhone to our code with empty parts where something is missing, and a check on GitHub's Macs that keeps it compiling.
2. **Start in the simulator.** Every screen, account, messages, files, links. Includes the scene life cycle in Makepad.
3. **Phone parts.** Keychain, Face ID, notices, sharing, network changes.
4. **Calls.** Sound, camera, video, then CallKit. As far as the simulator goes.
5. **Wake-up through Apple,** in the app and on the message server. A change on the live server needs its own go-ahead.
6. **Nearly ready:** get an iPhone, join Apple's program as Gotigin, set up signing and the upload from GitHub. Signing keys are kept as GitHub secrets, never in the repository.
7. **Last tests on the real iPhone,** with TestFlight: ear, camera, ringing while locked, mobile data, and calls with Android, Linux and Windows.
8. **App Store:** store page, privacy details, review, website.
