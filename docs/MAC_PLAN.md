# GhalBol for the Mac: state and plan

**Status, 2026-12-30:** it builds, starts and makes accounts on GitHub's Macs. Not published anywhere. Public texts say "Mac coming soon" until it is really out.

Nobody here owns a Mac. Everything below marked as tried was tried on the Macs that GitHub lends to public repositories. Facts from the web were looked up on 2026-12-30; look again before relying on one.

## To go on from here

Work happens on the branch `claude/project-thread-ps842k`, pull request 227 (draft). It is not merged before version 1.3.0 is out. The iPhone version (pull request 228) builds on this branch and shares the files named `apple_*.rs` and `codec_videotoolbox.rs`: change them in one place and tell the other.

**Seen to work on GitHub's Macs:** all tests of `ghalbol_core`, also those for Apple's voice unit, network monitor and video hardware; the type check for Intel; the app starts in the light and the dark look; two new accounts; a second start ends and leaves the first copy; the invitation page, and its link on the clipboard; the package for both processors (97 MB as `.dmg`), copied out of the `.dmg` and started; joining with a link, messages both ways with their ticks, a voice call and a video call with the test picture (direct, encoded by Apple's hardware or OpenH264), a file chosen in the file window of macOS and received, a `ghalbol://` link from outside, the question about the local network, and a new start without the password ("Don't ask on this device", kept in the Keychain).

**Written, not yet seen to work:** opening files and pages, and notices. macOS answers "Notifications are not allowed for this application" on the test Mac, also when macOS itself starts the app from the Applications folder. The likely reason is that the app has no signature from Apple yet; try again with the first signed app.

**Shapes missing at the first start (2026-12-31, cause not known):** now and then the first page showed its words, but not the shapes behind them (password fields, blue button), until the mouse moved. 1 in 12 to 1 in 36 starts from a new folder did so, never a start with an empty Metal cache. Metal reported no error. Two corrections in Makepad did not help and are gone: a timer that draws when the display link is silent, and painting the page again when a shape got ready after the last frame. Now the app draws everything anew 1.5, 4, 10 and 25 seconds after its start (`DRAWN_AGAIN` in `main.rs`), as the moved mouse did. `scripts/macos/check-first-start.sh` starts the app 36 times; `late` marks a start that only this made whole. With it 36 of 36 were whole, none late. That can still be chance, so look at this again when a real Mac shows it.

**Start a test:** put one or more of these into the message of the last commit and push to the branch. `[mac]`: use the app, also in the store's sandbox, core tests, Intel. `[mac package]`: signed `.dmg` and store package, with test certificates. `[mac pictures]`: the pictures for the store (`scripts/macos/store-pictures.sh`, with the invented people of `ghalbol_core/tests/demo_account.rs`). `[mac starts]`: many first starts. Then:

```bash
gh run list --workflow macOS --branch claude/project-thread-ps842k
gh run view <run> --log-failed                   # each step says "ok" or "FAILED", with the words it saw
gh run download <run> --name mac-pictures        # pictures of every step, and the logs of the app
```

A new push cancels the run before it. A run takes 10 to 35 minutes, and sometimes GitHub has no free Mac: then `gh run rerun <run> --failed`. Before the merge, the trigger has to change from this branch to pull requests with the same paths.

**Next steps:**

1. Done on 2026-12-31: the version for the store works in its sandbox (one account; two would share a folder there), and its package is built and signed with a test certificate.
2. The release run (`packages.yml`, a tag `v…`) signs the `.dmg`, has Apple check it, starts it and adds it to the draft release. It also sends the store's version to App Store Connect, where a person publishes it. It needs the environment `apple-release` in the repository's settings, open to tags `v*` only, with these secrets: `APPLE_DEVELOPER_ID_P12`, `APPLE_P12_PASSWORD`, `APPLE_API_KEY`, `APPLE_API_KEY_ID`, `APPLE_API_ISSUER`, and for the store also `APPLE_DISTRIBUTION_P12`, `APPLE_MAC_INSTALLER_P12`, `APPLE_MAC_PROFILE` (what each holds: `scripts/macos/use-certificate.sh`; the profile is the `MAC_APP_STORE` one as base64). Whatever is missing is named in a warning, and the rest of the release goes on. The files stay with the owner, never in the repository. The test runs sign with certificates that only the test Mac trusts (`test-certificate.sh`), so everything but Apple's check and the upload is tried without a membership.
3. The store's page: texts are in [MAC_STORE_LISTING.md](MAC_STORE_LISTING.md).
4. Website, with the first Mac version: `/downloads/mac-version.txt`, the file that `package_macos.sh` writes beside the `.dmg`. Only after the release with the `.dmg` and the signed `ghalbol-update.txt` is public, because installed apps go and get it then. The page `/download/mac` is there; the app already asks for the version.
5. With a signed app: hear the chosen message sound with a notice (`mac_message_sound`), also while Focus is on. Choosing sounds is part of `check-app.sh`.

## What is there

| Part | How | Where |
| --- | --- | --- |
| The app | One app for Apple's and for Intel's processors, from macOS 12 on | `scripts/package_macos.sh`, `scripts/macos/` |
| Notices | Apple's notices, with an answer field for messages. macOS asks the person once | `apple_notice.rs` (shared with the iPhone) |
| Keeping the key | A random key in the Keychain locks the file with the account's key | `device_key.rs` |
| Links | `ghalbol://` opens the app, also when it is closed | `mac_app.rs` |
| Links to `https://ghalbol.com/connect` | Open the website, which offers the app. Opening the app straight away needs a signed app and a file on the website | not done |
| One running copy | A second start hands its link over and ends | `one_copy.rs` |
| Ringing | A sound of the system, and a notice | `call_tones.rs`, `incoming_call_notify.rs` |
| Dark look and language | As set in macOS | `device_look.rs` |
| Call sound | As on Linux and Windows: `cpal`, with our own echo cancelling. Apple's voice unit is ready for the iPhone (`call_media/apple_audio.rs`); on a Mac it would also turn down the sound of other programs | `call_media/` |
| Spoken words in calls | Apple's voices | `apple_speech.rs` |
| Video in calls | Apple's hardware (VideoToolbox), with OpenH264 behind it | `call_video/codec_videotoolbox.rs` (shared with the iPhone) |
| Which network carries the traffic | Apple's network monitor | `apple_network.rs` (shared with the iPhone) |
| Camera, file windows | The same libraries as on Linux and Windows (`nokhwa`, `rfd`) | |
| Awake | macOS slows down apps whose window nobody sees ("App Nap"); GhalBol asks it not to, so that messages and calls come in time. During a video call the screen stays on | `mac_app.rs` |
| "A new version is ready" | From the website: `mac-version.txt`, then the app gets the `.dmg` itself, see below. From the App Store: Apple's public look-up, and **Update** opens the store's page | `update_check.rs`, `mac_update.rs` |

**Updates of the copy from the website** (`mac_update.rs`). The app gets `ghalbol-macos.dmg` from the release on GitHub, in the background unless **Download new versions automatically** is off. It uses it only if the signed list of the release names it ([PUBLISH_LINUX.md](PUBLISH_LINUX.md#release)), if the app inside carries the same signature as this one, because permissions and the Keychain depend on it, and if it runs on this Mac. **Restart**, or the next start, checks that signature once more and lets the two apps change places. An app that lies where this person may not change it, that was started right from the `.dmg`, or that macOS runs from a place of its own, opens the download page instead. So a new certificate of another team would stop updates: people would have to download once by hand. The copy from the App Store contains none of this in use: its receipt and its sandbox switch it off, as Apple's rule 2.4.5 (vii) asks.

## Build and test

```bash
scripts/package_macos.sh --dev --target aarch64-apple-darwin   # "GhalBol Dev", local servers only
scripts/package_macos.sh                                       # both processors, and the .dmg
scripts/macos/check-app.sh "dist/macos/GhalBol Dev.app" out    # uses it and leaves pictures in out/
```

`.github/workflows/macos.yml` runs the core tests, builds the app, starts it with two accounts and local servers, and keeps the pictures as `mac-pictures`. It clicks on what it reads in the window (`scripts/macos/hand.swift`).

## What GitHub's Macs can't prove

The steps for a person with a Mac are in [MAC_TRY.md](MAC_TRY.md).

- A real microphone, loudspeaker or headset, and whether an echo comes back.
- A real camera.
- Calls and direct connections over real networks, with Android, Linux, Windows and another Mac.
- The first start on somebody else's Mac after a download, which needs the signed app that Apple has checked.
- Sleep and waking up, more than one screen, and an older macOS than the runner has.
- An Intel Mac: that version is built, not started.

## How people get it

| | From GitHub and ghalbol.com (`.dmg`) | Mac App Store |
| --- | --- | --- |
| Needs | Apple's developer program, a "Developer ID" certificate, and Apple's automatic check (notarization). Apple [requires](https://developer.apple.com/documentation/security/notarizing-macos-software-before-distribution) that check for software signed this way | The same program, a store page, privacy details, and a review by people for each version |
| Limits | The app has to tell about new versions itself | The app runs in a sandbox: it reaches only files that the person picks. A few countries have rules of their own, such as [France's declaration about encryption](https://developer.apple.com/help/app-store-connect/reference/app-information/export-compliance-documentation-for-encryption/) |
| Ready | `scripts/package_macos.sh` signs and has it checked when the certificate is there (`GHALBOL_MAC_SIGN`, `GHALBOL_MAC_NOTARY`) | `--store` signs with the sandbox and makes the `.pkg` for the upload |

**Decided by the owner on 2027-01-02: the App Store is the main way, for the Mac as for the iPhone.** The `.dmg` is an addition for those who want it, and does not come out alone before the store. Both need the same membership (99 US dollars a year), which the owner takes as soon as they have a Mac or an iPhone at hand. A person at Apple reviews each version, so the store's copy is sent in as early as possible, and the `.dmg` and the website's page go public on the same day as the store.

An app without Apple's check is not offered to users: macOS stops it with a warning, and going around that is a bad habit to teach.

macOS 26 is [the last one for Intel Macs](https://appleinsider.com/articles/26/06/12/how-and-when-macos-will-finally-stop-support-for-intel-apps), so the Intel half can go when it is no longer used.

## Left to do

1. Everything in the list of what GitHub's Macs can't prove, on a borrowed Mac.
2. Only the owner of the project: Apple's membership, the certificates, the answers about encryption.
3. Notice of a new version, and the download page.
4. The sandbox: start and use the `--store` version, then the package for the upload.
5. `https://ghalbol.com/connect` links straight into the app.
