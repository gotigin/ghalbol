# Mac App Store listing — draft

The Mac version has its own page in the same entry at App Store Connect. Name, subtitle, keywords, promotional text, category, addresses, privacy answers, age rating, countries and the question about encryption are the same as for the iPhone (`docs/APP_STORE_LISTING.md`, with the iPhone version). Only what is here differs. No other system or store by name.

## Description

GhalBol is a private messenger for two people: messages, voice notes, files, and voice and video calls. No phone number, no email address, no ads.

PRIVATE FROM THE START
- Everything you send is encrypted on your Mac and can be read only by the person you send it to. Our servers can't read it
- Calls go straight from device to device whenever possible. Otherwise they pass through our server, still encrypted. The call shows which way it goes
- Chats are kept encrypted on your Mac and open with your password
- "Hide my address": with this switch on, your contacts never see your internet address
- Made to stay connected: if the usual way to our servers fails, the app looks for another one by itself. Our privacy page explains how

EVERYTHING A CHAT NEEDS
- Replies, reactions with any emoji, pinned messages, and delivered and read marks
- Change a message after sending it. Both of you can see the earlier versions
- Delete a message for both of you
- Search in all your messages, on your Mac only
- Dark look that follows your Mac
- Your choice of sounds for calls and messages
- Voice notes, at 1.5 or double speed
- Photos with a caption, and forwarding to several people
- Files. Large files go straight to the other device and continue after a break

EASY TO BEGIN
- Choose a password and send an invitation link
- Works with friends on phones and other computers
- Get your account back on a new Mac, from an encrypted file that you keep
- Save your private key, and take your contacts with you to a new account
- In more than 100 languages

GOOD TO KNOW
- One-to-one chats only, no groups
- Messages and calls arrive while GhalBol is open
- We can't reset your password, because we don't have it. Keep it safe

GhalBol is a brand of GOTIGIN SOFTWARE & HARDWARE PRIVATE LIMITED. Questions: support@gotigin.com or ghalbol.com.

## Pictures

One to ten, all of 1280 × 800, 1440 × 900, 2560 × 1600 or 2880 × 1800 pixels, without transparency. `scripts/macos/store-pictures.sh` takes them: a chat, the search, a call, the dark look, Settings. They are not in the repository.

## For the reviewer

> GhalBol is a private messenger for two people. There is no account with us and no login on a server: the account is a key that the app makes on the Mac.
>
> 1. Choose any password, for example GhalBol-review-1, type it twice, and click "Start with a new account". Go on without a copy.
> 2. For messages and calls you need a second device with GhalBol, a Mac or an iPhone. On the first open Invite and copy the link; on the second choose Join and paste it. The attached video shows both.
> 3. People can only write to each other after one has opened the other's invitation. There is no directory, no search for people and no public content. In the menu of each chat a person can be blocked and reported.
> 4. The account can be deleted in the app, after the password.
> 5. The sandbox rights: network client and server for direct calls and messages between two devices; camera and microphone for calls, photos and voice notes; files that the person chooses.
