# Play Store listing — draft

Use in [Google Play Console](https://play.google.com/console) for `com.ghalbol`.

## App name

**GhalBol**

## Short description (≤80 chars)

Private messages, voice and video calls, encrypted. No phone number needed.

## Full description

At most 4,000 characters. Play shows no bold; leave the stars out.

GhalBol is a private messenger for two people: messages, voice notes, files, and voice and video calls. No phone number, no email address, no ads, nothing to buy.

**Private from the start**
- Everything you send is encrypted on your device and can be read only by the person you send it to. Our servers can't read it
- Calls go straight from device to device whenever possible. Otherwise they pass through our server, still encrypted
- Chats are kept encrypted on your device and open with your password, or your fingerprint if you like
- "Hide my address": with this switch on, your contacts never see your internet address
- If a network blocks GhalBol, the app looks for another way by itself, through Tor if need be. That makes it very, very hard to block

**Everything a chat needs**
- Replies, reactions with any emoji, pinned messages, and delivered and read marks
- Change a message after sending it. Both of you can see the earlier versions
- Delete a message for both of you
- Search in all your messages, on your device only
- Dark look that follows your device
- Calls ring also when GhalBol is closed. Mute a chat, and answer from the notification
- Links open with a tap, after showing you the full address
- Voice notes at 1.5 or double speed, and a bar to go back to any place
- Photos, taken in the chat or picked, with a caption. Share from other apps, and forward to several people
- Files. Large files go straight to the other device and continue after a break
- "Show only this chat": hand somebody your phone without showing them your other chats

**Easy to begin**
- Choose a password and send an invitation link, or let the other person scan your code
- Get your account back after losing your phone: keep an encrypted copy in your own Google backup, or in a file. Photos and voice messages are not in it
- Save your private key, and take your contacts with you to a new account
- In more than 100 languages

**Good to know**
- One-to-one chats only, no groups
- After restarting your phone, open GhalBol once and unlock it, so that messages and calls reach you. Or choose in Settings that this phone doesn't ask for the password
- We can't reset your password, because we don't have it. Keep it safe

GhalBol is a brand of GOTIGIN SOFTWARE & HARDWARE PRIVATE LIMITED. Questions: support@gotigin.com or ghalbol.com.

## Category

**Communication**

## Tags / keywords (internal notes)

P2P, encrypted chat, private messenger, QR invite, voice/video call, decentralized

## Content rating

Expect **Everyone** or **Teen** depending on questionnaire answers. No user-generated public content feeds; 1:1 chat only. For the user-content questions: terms are accepted on the first screen, and every chat has Block and Report in its menu.

## Data safety

Answers for the form: [DATA_SAFETY.md](DATA_SAFETY.md).

Link privacy policy URL: `https://ghalbol.com/privacy`. Also set support `https://ghalbol.com/support`, terms `https://ghalbol.com/terms`, and data deletion `https://ghalbol.com/data-deletion`. Upload steps: [PUBLISH_PLAY_STORE.md](PUBLISH_PLAY_STORE.md).

## Contact details

- Developer / publisher: GOTIGIN SOFTWARE & HARDWARE PRIVATE LIMITED
- Website: `https://ghalbol.com`
- Email: support@gotigin.com

## Release notes (v1.2.2 build 16)

At most 500 characters. They repeat the main points of 1.2.1, because many people update straight from 1.1.1.

GhalBol 1.2.2:
- Fixed: tapping a message notification always opens the right chat

Also new since version 1.2:
- If a network blocks GhalBol, it finds another way by itself: very, very hard to block
- Calls ring also when GhalBol is closed. Swipe or tap to answer, then add video
- Voice calls start at your ear, and you hear the other phone ringing
- Louder voice messages
- Choose when to ask for your password
- Starts in your phone's language

## Release notes (v1.2.1 build 15)

At most 500 characters. They cover everything since 1.1.1, because 1.2.0 was never on Google Play.

GhalBol 1.2.1:
- If a network blocks GhalBol, it finds another way by itself: very, very hard to block
- Calls ring also when GhalBol is closed. Swipe or tap to answer, then add video
- Voice calls start at your ear, and you hear the other phone ringing
- Video calls start and recover more reliably
- Louder voice messages
- Choose when to ask for your password
- Save your private key, take your contacts to a new account
- Starts in your phone's language
- Fixed: the app could freeze or close

## Release notes (v1.1.1 build 12)

GhalBol 1.1.1:
- Fixed: a correct password could be refused
- Choose any password you like
- The app offers to unlock with your fingerprint
- After you get your account back, its copy in your Google backup stays up to date
- Share your invitation as a picture with its QR code
- Install GhalBol from a friend's invitation, and the app shows it to you by itself

## Release notes (v1.1.0 build 11)

GhalBol is new from the ground up:
- Clearer voice and video calls
- Messages arrive while you use other apps
- Replies, reactions, forwarding, search, and changing a sent message
- Photos with captions, and large files straight to the other device
- Dark look, and muting a chat
- Get your account back from your own Google backup or a file
- Hide your internet address
- Show only one chat when you hand over your phone

After the update, open the app once and unlock it.

Previous: v1.0.1 — native calls and connectivity fixes. v1.0.0 — initial release (P2P encrypted chat, QR invites, coordination at coord.ghalbol.com).

## Android process

Native connect runs in the app process, which `GhalbolOnlineService` keeps from unlock to log out. An incoming call posts a notification. After a reboot or an app update, a notification asks the person to open and unlock the app; until then no messages or calls arrive.

Play Console asks for a declaration, with a short video, for each foreground service type (App content, Foreground service permissions):

| Type | Text |
| --- | --- |
| Remote messaging | Messages and calls of GhalBol come over an encrypted connection that the app itself holds, because no server can read them. The service keeps it open from unlocking the app to logging out, and a notice shows that it is on. Google's push service only sends an empty signal when the phone has paused the app. It holds no message and no call, so the app must be running to get them. Without the service, messages and calls would come late or not at all while another app is in front. |
| Microphone | During a voice or video call that the person started or answered, the microphone stays on when they switch to another app. It ends with the call. |

Video for the first: unlock the app, show the notice, switch to another app, and let a message and a call arrive. For the second: answer a call, switch to another app and keep talking.

Both declarations also ask what happens when Android delays or stops the service. Messaging: "Messages and calls don't reach the person until they open the app again." Microphone: "The other person no longer hears them."

Play's own example for "Remote messaging" is passing texts between a person's devices, so a reviewer may ask why GhalBol uses it. If it is refused, the way out is the type `specialUse` with the same text, which needs a new upload.

**Battery** (no declaration): the app does not have `REQUEST_IGNORE_BATTERY_OPTIMIZATIONS`. It only opens the phone's own battery page, which Play allows for every app. Do not add the permission without reading Play's rules for it.

**Full-screen notices** (App content, Full-screen intent): the app's core is receiving voice and video calls. Choose "Receiving phone or video calls". `USE_FULL_SCREEN_INTENT` opens the page of an incoming call on a locked phone, and nothing else.

## App access

Choose "restricted", user name "none", password "GhalBol-review-1". Text: "There is no account with us and no login on a server. On the first start, choose a password in the app yourself, for example GhalBol-review-1, type it twice and continue with 'Start with a new account'. Everything is then open. To try messages and calls, install the app on two devices: open Invite on one and scan its code with the other."

## Banner

`docs/assets/feature_graphic.png`, 1024 x 500. Store screenshots come from the running app.
