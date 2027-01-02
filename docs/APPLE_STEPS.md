# Apple: the owner's steps, for iPhone and Mac

What only the owner can do, in order, each step once for both apps. Everything else runs by itself. Read in Apple's documentation on 2026-12-31; its pages can look a little different.

**Before:** Apple has accepted Gotigin, and the 99 US dollars are paid. Everything below works in a browser on any computer.

| | Step | Needed for |
| --- | --- | --- |
| 1 | Agreement | everything |
| 2 | Two keys | everything |
| 3 | One command | everything |
| 4 | One certificate by hand | the Mac's download from ghalbol.com |
| 5 | Key for signals | ringing and messages on a closed iPhone |
| 6 | Entry of the app | both stores |
| 7 | Company details for the EU | both stores, in the EU |
| 8 | A release, and the test on a real iPhone | the App Store |
| 9 | Store page and review | the App Store |

## 1. Agreement

[App Store Connect](https://appstoreconnect.apple.com) → **Business**: accept the agreement for free apps if one is waiting there. No bank account is needed for a free app.

## 2. Two keys

App Store Connect → **Users and Access** → **Integrations** → **App Store Connect API** → **Team Keys**. The first time there is a button to ask for access.

1. **+**, name `GhalBol setup`, access **Admin**, Generate, Download. This one stays on your computer.
2. **+**, name `GhalBol releases`, access **App Manager**, Generate, Download. This one goes to GitHub, for release runs only.

Apple lets each file be downloaded **once**. Leave their names as they are (`AuthKey_….p8`). On the same page, above the list, is the **Issuer ID**.

## 3. One command

In the folder of the repository, with the two files and the Issuer ID:

```bash
scripts/apple/setup.sh ~/Downloads/AuthKey_<setup>.p8 <Issuer ID> ~/Downloads/AuthKey_<releases>.p8
```

It registers `com.ghalbol`, makes the certificates and the profiles for both stores, and puts what a release needs into the GitHub environment `apple-release`, which only version tags can use. It prints a ✓ for each part, and Apple's own words when Apple refuses something. It can be started again at any time.

What it makes stays in `~/.config/ghalbol-apple`: keep a copy where your other keys are. The certificates are valid for a year; the same command renews them.

## 4. One certificate by hand

Apple [gives](https://developer.apple.com/help/account/certificates/create-developer-id-certificates/) the certificate for apps outside its store only on its page and only to you. The command of step 3 has written the request and says at its end what to click. Afterwards start it once more.

## 5. Key for signals

[Keys](https://developer.apple.com/account/resources/authkeys/list) → **+**, name `GhalBol signals`, tick **Apple Push Notifications service (APNs)** → **Configure**: environment **Production**, kind **Team Scoped** → Save, Continue, Register, Download (again only once).

It goes to the live message server and nowhere else. That change needs your go-ahead ([GHALBOL_DELIVERY.md](GHALBOL_DELIVERY.md)).

## 6. Entry of the app

App Store Connect → **Apps** → **+** → **New App**:

| Field | Value |
| --- | --- |
| Platforms | iOS and macOS |
| Name | GhalBol |
| Primary language | English (U.K.) |
| Bundle ID | com.ghalbol (there after step 3) |
| SKU | ghalbol |
| User access | Full access |

Do this soon after step 3: it also reserves the name.

## 7. Company details for the EU

App Store Connect → **Business** → **Agreements** → **Compliance** → **Digital Services Act**. Address, phone number and email address are then public on the store page in the EU, and Apple wants a document about the company. Which number to show is your choice.

## 8. A release, and the test on a real iPhone

The version tag starts `packages.yml`, which signs both apps, has Apple check them, and uploads them. The release run names whatever is still missing. In App Store Connect → GhalBol → **TestFlight** the iPhone version appears after some minutes. If it asks about encryption, answer as decided ([the question](APP_STORE_LISTING.md#still-to-be-decided-by-the-company)). Add yourself under **Internal Testing**, install Apple's app **TestFlight** on the iPhone, and go through [the last tests](IPHONE_PLAN.md#the-last-tests-on-a-real-iphone).

## 9. Store page and review

Texts, pictures, privacy answers, age rating and the notes for the reviewer are in [APP_STORE_LISTING.md](APP_STORE_LISTING.md), ready to paste. Before that the website is published once more, in one go: the privacy page with the iPhone's key (pull request 283) and the file that lets invitations open the app, which needs the Team ID ([WEB_SITE.md](WEB_SITE.md)). Countries: all but China mainland, and France as soon as [its paper](APP_STORE_LISTING.md#countries) is there. Then **Add for Review**, for the iPhone and the Mac together: the App Store is the main way to GhalBol on both. The Mac download outside the store is an addition and does not come out before the store version.

## For whoever works on the release

| Secret in `apple-release` | iPhone | Mac download | Mac store |
| --- | --- | --- | --- |
| `APPLE_API_KEY`, `APPLE_API_KEY_ID`, `APPLE_API_ISSUER` | yes | yes | yes |
| `APPLE_P12_PASSWORD` | yes | yes | yes |
| `APPLE_DISTRIBUTION_P12` | yes | | yes |
| `APPLE_IOS_PROFILE` | yes | | |
| `APPLE_DEVELOPER_ID_P12` | | yes | |
| `APPLE_MAC_INSTALLER_P12`, `APPLE_MAC_PROFILE` | | | yes |

- `scripts/apple/setup.sh` was tried against an imitation of Apple's interface on our own computer, never yet with Apple.
- `scripts/package_ios.sh` builds, checks (`scripts/ios/check-store.sh`), signs, packs and uploads the iPhone app. `scripts/ios/test-package.sh` tries all but the upload with a test certificate: pull request label "iphone package", or `ios.yml` by hand.
- The Mac's part: [MAC_PLAN.md](MAC_PLAN.md).
