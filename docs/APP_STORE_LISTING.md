# App Store listing for the iPhone — draft

For [App Store Connect](https://appstoreconnect.apple.com), once Gotigin is in Apple's program. Limits and sizes are Apple's, looked up on 2026-12-31 ([texts](https://developer.apple.com/help/app-store-connect/reference/platform-version-information/), [pictures](https://developer.apple.com/help/app-store-connect/reference/screenshot-specifications/)); the limit for name and subtitle is from memory, the form shows it.

**No other phone system or store by name**, in the texts and in the pictures ([why](IPHONE_PLAN.md#words-that-apple-doesnt-want)).

| Field | Text |
| --- | --- |
| Name (30 characters) | GhalBol |
| Subtitle (30) | Private messages and calls |
| Promotional text (170) | Messages, voice and video calls, encrypted from your device to the other one. No phone number, no email address, no ads. |
| Keywords (100 bytes) | messenger,encrypted,private,chat,voice,video,call,p2p,secure,invite,family,friends,direct,files |
| Category | Social Networking |
| Privacy policy | https://ghalbol.com/privacy |
| Support | https://ghalbol.com/support |
| Marketing | https://ghalbol.com |

## Description (4,000 characters, no formatting)

GhalBol is a private messenger for two people: messages, voice notes, files, and voice and video calls. No phone number, no email address, no ads.

PRIVATE FROM THE START
- Everything you send is encrypted on your device and can be read only by the person you send it to. Our servers can't read it
- Calls go straight from device to device whenever possible. Otherwise they pass through our server, still encrypted. The call shows which way it goes
- Chats are kept encrypted on your iPhone and open with your password, or with Face ID if you like
- "Hide my address": with this switch on, your contacts never see your internet address
- Made to stay connected: if the usual way to our servers fails, the app looks for another one by itself. Our privacy page explains how

EVERYTHING A CHAT NEEDS
- Replies, reactions with any emoji, pinned messages, and delivered and read marks
- Change a message after sending it. Both of you can see the earlier versions
- Delete a message for both of you
- Search in all your messages, on your device only
- Dark look that follows your iPhone
- Calls ring also when GhalBol is closed
- Voice notes on the loudspeaker or at your ear, at 1.5 or double speed
- Photos, taken in the chat or picked, with a caption, and forwarding to several people
- Files. Large files go straight to the other device and continue after a break
- "Show only this chat": hand somebody your phone without showing them your other chats

EASY TO BEGIN
- Choose a password and send an invitation link, or let the other person scan your code
- Works with friends on other phones and computers
- Get your account back after losing your phone, from an encrypted file that you keep
- Save your private key, and take your contacts with you to a new account
- In more than 100 languages

GOOD TO KNOW
- One-to-one chats only, no groups
- We can't reset your password, because we don't have it. Keep it safe

GhalBol is a brand of GOTIGIN SOFTWARE & HARDWARE PRIVATE LIMITED. Questions: support@gotigin.com or ghalbol.com.

**Before it goes out,** each line has to be true on a real iPhone. "Calls ring also when GhalBol is closed" needs the change on the live message server.

## Pictures

At least one, at most ten, of the largest iPhone: 1320 × 2868 pixels, PNG or JPEG without transparency. Apple makes the smaller sizes from them.

`scripts/ios/store-pictures.sh` takes them in the simulator: the list of chats, a chat, a call that rings, a voice call, Settings, and a chat in the dark look. The people and chats are invented (`ghalbol_core/tests/demo_account.rs`); their keys are public, so there is no picture of an invitation. The label "iphone pictures" on the pull request, or starting the workflow by hand, adds it to the test (`.github/workflows/ios.yml`); the pictures are in the artifact, and in the log as lines `store <name> <base64 of a JPEG>`.

## For the reviewer

Sign-in: not required. Apple also asks for a name, a phone number and an email address for questions. Notes:

> GhalBol is a private messenger for two people. There is no account with us and no login on a server: the account is a key that the app makes on the iPhone.
>
> 1. Choose any password in the app, for example GhalBol-review-1, type it twice, and tap "Start with a new account". Go on without a copy.
> 2. For messages and calls you need two devices with GhalBol. On the first open Invite; on the second scan the code or open the link. The attached video shows both.
> 3. People can only write to each other after one has opened the other's invitation. There is no directory, no search for people and no public content. In the menu of each chat a person can be blocked and reported; reports reach us in the app, and we answer at support@gotigin.com.
> 4. The account can be deleted in the app: Settings, at the end: "Delete account on this device". It asks first, and wants the password.
> 5. Background modes: "voip" and "audio" for calls, which are shown with CallKit at once, "remote-notification" for messages. PushKit signals are sent for incoming calls only.
> 6. Calls, messages and files are end-to-end encrypted. The local network is used only to reach a contact in the same Wi-Fi directly.

**Attach a video** of two iPhones (or an iPhone and a computer): invitation, message, call, block, report, delete the account. A reviewer with one device can't see the main thing otherwise.

## Privacy answers ("App Privacy")

The same facts as in [DATA_SAFETY.md](DATA_SAFETY.md) and in `scripts/ios/PrivacyInfo.xcprivacy`; change all three together. Everything: purpose "App Functionality", not used for tracking.

| Apple's type | Linked to the person | What it is |
| --- | --- | --- |
| Contacts: Contacts | yes | Not the address book, which the app never reads. The delivery server knows for up to 30 days which public key wrote to which |
| Identifiers: User ID | yes | The public key |
| Identifiers: Device ID | yes | The addresses that Apple gives the app for its signals |
| User Content: Customer Support | no | The words of a letter with "Write to us", sent with a key made for that letter |
| Diagnostics: Crash Data, Other Diagnostic Data | no | Only in such a letter |

Messages, photos, voice notes, files and calls are not on the list: they are end-to-end encrypted and we can't read them. Apple counts as "collected" what we can access.

## Age rating

The form asks questions and works out the rating. Yes: "Messaging and Chat". No: ads, unrestricted web access, gambling, contests, medical content, and all kinds of content (none comes from us). "User-Generated Content" is meant for broad distribution ([Apple's words](https://developer.apple.com/help/app-store-connect/reference/app-information/age-ratings-values-and-definitions/)); GhalBol has only private chats, so: no. "Parental Controls" and "Age Assurance": no.

## Usual reasons for a refusal

Checked against [Apple's rules](https://developer.apple.com/app-store/review/guidelines/) on 2026-12-31.

| Rule | GhalBol |
| --- | --- |
| 1.2 Block, report, a way to reach us | There, in each chat. Agreement to the terms on the first page |
| 1.2 "Random or anonymous chat" is not wanted | Only with people who were invited; the notes say so |
| 2.1 The reviewer has to see everything | No login; a video for what needs two devices. The message server must have Apple's key before the review, otherwise calls don't ring |
| 2.3.10 No other phone systems or stores | [Checked](IPHONE_PLAN.md#words-that-apple-doesnt-want) |
| 2.4.1 An iPhone app has to run on an iPad too | The test on GitHub's Mac makes an account on a simulated iPad (`scripts/ios/check-app.sh`) |
| 2.5.4 Background only for its purpose | Calls and messages only |
| 4.5.4 The app works without push notices | It does while it is open. No advertising in them |
| 5.1.1 Policy in the app, deleting the account in the app | Both there. Apple wants the deletion [easy to find](https://developer.apple.com/support/offering-account-deletion-in-your-app), usually in the settings: Settings → **Delete account on this device**. The public policy has to name Apple's push service first (written in this version) |
| Icon without transparency, reasons for system functions, right SDK | `scripts/ios/check-store.sh` looks at the finished app |
| China mainland has rules of its own | [Below](#countries) |

## Countries

The aim is everywhere. A country that can only follow later doesn't hold up the others: App Store Connect takes each one by itself, and one can be added without a new version.

**France: reachable.** The [declaration](https://cyber.gouv.fr/reglementation/reglementation-identite-confiance-numerique/controles-reglementaires-cryptographie/controle-moyen-de-cryptologie/) of a "moyen de cryptologie" goes to the French agency ANSSI.

- **Who:** the supplier or the first importer, so Gotigin. A company outside France gives its own register extract, not older than three months, in place of the French one.
- **How:** [online](https://demarche.numerique.gouv.fr/commencer/declaration-relative-a-un-moyen-de-cryptologie), with an account there, a presentation of the company, a commercial and a technical description, and manuals if there are any. The page can be switched to English. It names no fee.
- **How long:** to be filed [at least a month](https://www.arcep.fr/fileadmin/reprise/textes/decrets/d2007-663.pdf) before the app is offered. Without an answer after that month it may be offered; if papers are missing, the month begins again when they arrive. One developer [reported](https://cryptomator.org/blog/2016/06/16/indepth-french-app-store/) two months in 2016.
- **Then** the paper is uploaded in App Store Connect, where Apple checks it; one developer [reported](https://developer.apple.com/forums/thread/863901) more than two weeks in 2026. The Mac App Store asks the same question.

**China mainland: not reachable at present,** for reasons that no change of the app removes:

- Apple [asks](https://developer.apple.com/cn/help/app-store-connect/reference/app-information/app-and-compliance-information) there for proof of a completed security assessment and its report for an app with end-to-end encrypted messages, and for the number of a filing with the Chinese ministry (ICP) for certain apps.
- For the filing, [according to a consultancy](https://appinchina.co/blog/the-complete-guide-to-chinas-mobile-app-filing/), a company needs a Chinese business licence or a Chinese partner, and the servers have to stand in China.
- Apple's call page (CallKit) is refused there, as developers [report](https://developer.apple.com/forums/thread/103083). It could be switched off, but iOS wakes a closed app for a call only if it shows that page. GhalBol would then only show a notice, and ring in full only while it is open.

People there can install the iPhone version with an Apple account of another country.

## Still to be decided by the company

1. **Encryption.** GhalBol brings its own copies of known, public algorithms (not only those of iOS). For that Apple [wants](https://developer.apple.com/help/app-store-connect/reference/app-information/export-compliance-documentation-for-encryption/) one paper: the French declaration, and only if the app is offered in France. What to file is [below](#countries). The answer is a legal statement of the company, so `ITSAppUsesNonExemptEncryption` is not in `Info.plist` yet; until then App Store Connect asks at each upload. Apple also [points](https://developer.apple.com/documentation/security/complying-with-encryption-export-regulations) to a yearly report to the US government that may be due; that needs somebody who knows the law.
2. **Trader in the EU.** A company normally is one. Apple then [shows](https://developer.apple.com/help/app-store-connect/manage-compliance-information/manage-european-union-digital-services-act-trader-requirements/) its address, a phone number and an email address on the store page in the EU, and wants a document about the company. Without an answer the app is not offered there.
3. **Age laws** in Texas, California, Brazil and other places. Apple [says](https://developer.apple.com/support/age-assurance/) that apps have to ask for the age range where the law requires it. GhalBol does not do that yet. To be looked into before the app is offered there.
