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

At least one, at most ten, of an iPhone with Dynamic Island: 1179 × 2556 pixels, PNG or JPEG without transparency. That is the size of the simulated iPhone 16 of the test. Wanted: a chat, the list of chats, a voice call, a video call, the invitation, Settings. With invented names, not with keys as in the test.

## For the reviewer

Sign-in: not required. Notes: "There is no account with us and no login on a server. On the first start, choose a password in the app yourself, for example GhalBol-review-1, type it twice and continue with 'Start with a new account'. Everything is then open. To try messages and calls, install the app on two devices: open Invite on one and scan its code with the other. People can be blocked and reported in the menu of each chat. VoIP pushes are used only for incoming calls, which are shown with CallKit at once."

Apple also asks for a name, a phone number and an email address for questions about the review.

## Still to be decided

- **Encryption.** Apple asks whether the app contains encryption that needs papers. GhalBol encrypts messages and calls itself, so the answer is a legal declaration of the company, also about France. It is not in `Info.plist` until the company has decided ([Apple](https://developer.apple.com/help/app-store-connect/manage-app-information/overview-of-export-compliance/)).
- **Privacy answers** ("App Privacy"). They have to match [DATA_SAFETY.md](DATA_SAFETY.md), `scripts/ios/PrivacyInfo.xcprivacy` and the privacy policy, which has to mention Apple's push service first.
- **Age rating** by Apple's questions.
