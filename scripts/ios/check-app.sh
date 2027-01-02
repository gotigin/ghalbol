#!/usr/bin/env bash
# Starts a DEVELOPMENT build of GhalBol in the simulated iPhone of a test Mac and uses it as a person
# would. It taps on what it reads in pictures of the simulator's window, and leaves pictures and logs
# in <out>.
#
#   scripts/ios/check-app.sh "dist/ios/GhalBol Dev.app" <out>
#
# Everything stays on this Mac: the app talks to the servers that this script starts, and the
# simulated iPhone is made for it and deleted at the end. Written for the bash 3.2 that macOS has.
set -uo pipefail
source "$(dirname "$0")/simulator.sh"

MODEL="$(xcrun simctl list devicetypes | grep -oE 'com\.apple\.CoreSimulator\.SimDeviceType\.iPhone-1[67]\b' | tail -1)"
say "$MODEL with $RUNTIME"
device "$MODEL"

start A
account A
must "A: Invite" phone A click 60 "Invite"
sleep 2
picture A 5-invite
must "A: Copy link" phone A click 60 "Copy link"
# The simulator sometimes doesn't answer for the clipboard in time.
LINK=""
for _ in 1 2 3 4 5; do
  sleep 2
  LINK="$(xcrun simctl pbpaste "$PHONE" 2>/dev/null)" || true
  [[ "$LINK" == https://ghalbol.com/connect/* ]] && break
done
[[ "$LINK" == https://ghalbol.com/connect/* ]] && good "A: the link is on the clipboard" || stop "A: clipboard has \"$LINK\""

start B
account B
for _ in 1 2 3; do
  xcrun simctl openurl "$PHONE" "${LINK/https:\/\/ghalbol.com/ghalbol:/}" && break
done
sleep 2
picture B 5-link
phone B click 30 "Open" >/dev/null 2>&1
may "B: the link asks before it joins" phone B wait 60 "Join someone"
picture B 6-link-opened
phone B click 20 "Join" >/dev/null 2>&1
phone B wait 60 "Message" >/dev/null 2>&1 || phone B click 10 "Tap to open chat" >/dev/null 2>&1
if may "B: chat with A" phone B click 60 "Message"; then
  phone B type "Hello from one iPhone"
  picture B 7-writing
  phone B return
  sleep 5
  front A
  phone A click 20 "Back" >/dev/null 2>&1
  phone A click 20 "Chats" >/dev/null 2>&1
  may "A: the message is there" phone A click 180 "Hello from one"
  may "A: chat with B" phone A click 60 "Message"
  phone A type "And hello back"
  phone A return
  sleep 5
  picture A 6-chat
  front B
  may "B: the answer is there" phone B wait 180 "And hello back"
  picture B 8-chat
fi
# Apple's push service, played by the simulator: iOS shows the fixed words, and the app runs.
echo '{"aps":{"alert":{"loc-key":"new_message"},"sound":"message.wav","content-available":1}}' >"$OUT/push.json"
if may "A: a signal for a message" xcrun simctl push "$PHONE" "$(id_of A)" "$OUT/push.json"; then
  may "A: iOS shows it in words" phone B wait 15 "New message"
  picture B 8-signal
  # heard <how often>: iOS takes its time on a busy Mac
  heard() {
    local _
    for _ in $(seq 1 30); do
      (("$(cat "$OUT"/app-A*.log | grep -c "wake-up signal for a message")" >= $1)) && return 0
      sleep 2
    done
    echo "not in the log" >&2
    return 1
  }
  may "A: the paused app hears the signal" heard 1 || {
    xcrun simctl spawn "$PHONE" log show --last 3m --style compact 2>/dev/null \
      --predicate 'eventMessage CONTAINS "ghalbol.debug" AND (eventMessage CONTAINS[c] "push" OR eventMessage CONTAINS[c] "remote" OR eventMessage CONTAINS[c] "fetch" OR eventMessage CONTAINS[c] "wake" OR eventMessage CONTAINS[c] "background")' |
      cut -c1-330 | tail -n 50
    front A
    xcrun simctl push "$PHONE" "$(id_of A)" "$OUT/push.json"
    may "A: the app in front hears it" heard 1
  }
  grep -h "wake-up signal" "$OUT"/app-*.log
fi
# In B's chat: files, the camera, the menu, and a call to A, which comes to the front meanwhile.
front B
across B "Message" 17
sleep 4
picture B 10-files
close_files B
across B "Message" 83
sleep 4
picture B 10-camera-asked
may "B: iOS asks for the camera" phone B click 20 "Allow"
sleep 5
picture B 10-camera
# The cross, in the line of the name.
across B "$KEY" 8
sleep 2
front B
across B "$KEY" 90
sleep 2
picture B 10-menu
if may "B: Voice call" phone B click 20 "Voice call"; then
  sleep 4
  picture B 11-calls
  front A
  if may "A: the call rings" phone A wait 40 "Accept"; then
    picture A 11-rings
    phone A click 20 "Accept" >/dev/null
    may "A: answered" phone A wait 40 "Speaker"
    sleep 8
    picture A 11-talks
    hang_up A
    sleep 3
    picture A 11-over
    may "A: the call is over" phone A wait 20 "Message"
  else
    picture A 11-no-call
  fi
  front B
  picture B 11-after
  phone B wait 3 "Speaker" >/dev/null 2>&1 && hang_up B
fi
grep -hE "\[call\]|call page|audio" "$OUT"/app-*.log | cut -c1-200 | tail -n 60
# The other pages, one look each.
for name in A B; do
  front "$name"
  across "$name" "$KEY" 10
  for page in Contacts Settings; do
    may "$name: $page" phone "$name" click 30 "$page"
    sleep 3
    picture "$name" "9-$page"
  done
done
# Pages behind these, in one of the two.
# reach <words>: clicks on a button of a long page, which may lie further down
reach() {
  local _
  for _ in 1 2 3 4 5 6 7; do
    phone B click 6 "$1" && return 0
    phone B drag 75 35
  done
  return 1
}
leave() { phone B click 20 "Back" >/dev/null 2>&1; sleep 1; }
page() { # <words of the button> <picture>
  may "B: button $1" reach "$1" || return 1
  may "B: page $1" phone B wait 30 "Back"
  sleep 2
  picture B "9-$2"
}
tab() { phone B click 30 "$1" >/dev/null 2>&1; }
# lowest <words>: clicks on the lowest place with them, for a button that is named like its page
lowest() {
  local x y
  read -r x y _ < <(phone B read | grep -F "$1" | sort -n -k2 | tail -1)
  [[ -n "$y" ]] && phone B at "$x" "$y"
}
tab Contacts
page "Blocked contacts" blocked && leave
if page "Categories" categories; then
  phone B click 20 "New category" >/dev/null 2>&1
  sleep 3
  phone B type "Family"
  sleep 5
  phone B return
  may "B: the new category opens" phone B wait 30 "Rename"
  across B "$KEY" 40
  sleep 2
  picture B 9-category
  leave
  leave
  may "B: its button is above the contacts" phone B wait 20 "Family"
  picture B 9-Contacts-category
fi
# "Add contact" and "New chat" lead to other tabs.
may "B: Add contact" phone B click 20 "Add contact"
may "B: it leads to Invite" phone B wait 20 "Join someone"
picture B 9-invite
page "Show QR invitation" qr && leave
page "Paste invitation link" paste && leave
tab Chats
may "B: New chat" phone B click 20 "New chat"
may "B: it leads to Contacts" phone B wait 20 "Add contact"
tab Chats
tab Settings
# From top to bottom, as they stand there.
page "Ringtone" ringtone && leave
if page "Message sound" message-sound; then
  may "B: no sound" phone B click 20 "No sound"
  may "B: GhalBol's sound" phone B click 20 "GhalBol"
  may "B: iOS lets choose a file" phone B click 20 "Choose file"
  sleep 4
  picture B 9-message-sound-file
  close_files B
  leave
fi
page "Getting your account back" account-back && leave
page "Show private key" key && leave
page "Change password" password && leave
page "Language" language && leave
if page "Write to us" write; then
  phone B click 20 "Message" >/dev/null 2>&1
  sleep 3
  phone B type "A letter of the test"
  may "B: the letter is written" phone B wait 60 "A letter of the"
  phone B click 20 "See what is sent" >/dev/null 2>&1
  sleep 2
  picture B 9-write-shown
  # A text that is only read offers no Cut and Paste, a field does.
  MENU="$(menu_of B "A letter of the" last)"
  picture B 9-write-menu-shown
  [[ "$MENU" == *Copy*Select* && "$MENU" != *Cut* && "$MENU" != *Paste* ]] &&
    good "B: the shown letter offers $MENU" || bad "B: the shown letter offers \"$MENU\""
  # Paste is only there when something was copied.
  phone B click 10 "Copy" >/dev/null 2>&1
  sleep 2
  MENU="$(menu_of B "A letter of the" first)"
  picture B 9-write-menu-field
  [[ "$MENU" == *Copy*Cut*Paste* ]] &&
    good "B: the field offers $MENU" || bad "B: the field offers \"$MENU\""
  # The menu goes with a tap beside it.
  phone B click 10 "Write to us" >/dev/null 2>&1
  sleep 1
  may "B: Send" phone B click 20 "Send"
  may "B: the letter has arrived" phone B wait 60 "It has reached us"
  picture B 9-write-sent
  leave
fi
page "App log" log && leave
# On its side: the same pages with little height.
tab Chats
phone B turn left
sleep 5
picture B 12-sideways-chats
across B "$KEY" here
sleep 4
picture B 12-sideways-chat
phone B turn right
sleep 5
may "B: upright again, with the chat" phone B wait 30 "Message"
# The system ended A. A message arrives although nobody has typed the password yet.
xcrun simctl terminate "$PHONE" "$(id_of A)"
phone B click 20 "Message" >/dev/null 2>&1
sleep 2
phone B type "Are you still there"
phone B return
sleep 5
look A
launch A 2
may "A: started again, it asks for the password" phone A wait 120 "Unlock"
picture A 13-asks
arrived() {
  local _
  for _ in $(seq 1 30); do
    grep -qE "shown: Message|append line" "$OUT/app-A2.err.log" && return 0
    sleep 2
  done
  echo "not in the log" >&2
  return 1
}
may "A: a message arrives before the password" arrived
unlock A 2
may "A: the message is there" phone A wait 60 "Are you still there"
picture A 13-open
# B's account is blocked for good, and A is told.
front B
across B "$KEY" 10
sleep 2
tab Settings
# The page is still where it was, at its end.
for _ in 1 2 3 4 5 6; do phone B drag 35 75; done
if page "Block a stolen account" block; then
  phone B click 20 "Password" >/dev/null 2>&1
  sleep 3
  phone B type "river lamp"
  sleep 8
  lowest "Block a stolen account"
  may "B: the account is blocked" phone B wait 60 "blocked for good"
  sleep 10
  picture B 14-blocked
  leave
  front A
  phone A click 10 "Are you still there" >/dev/null 2>&1
  may "A: is told in the chat" phone A wait 90 "This account is"
  picture A 14-told
  front B
  tab Settings
fi
grep -hE "account block|kept|Keychain|device key" "$OUT"/app-*.log | sort | uniq -c | tail -n 20
# Last, because the account is locked then.
may "B: button Delete account" reach "Delete account"
may "B: it asks first, and offers the key" phone B wait 30 "Show private key"
picture B 9-delete-asks
for name in A B; do
  running "$name" && good "$name: still runs" || bad "$name: has ended"
done
"$HAND" screen shot "$OUT/screen.png"
xcrun simctl spawn "$PHONE" log show --last 20m --predicate 'process CONTAINS "ghalbol"' --style compact >"$OUT/system-A.log" 2>/dev/null
grep -hE "a link was opened|notice|device key|Storage|audio|panicked" "$OUT"/app-*.log | sort | uniq -c | sort -rn | head -40

# Apple's rule 2.4.1: an app for the iPhone has to run on an iPad too. With an account of its own.
xcrun simctl shutdown "$PHONE"
kill "$SIMULATOR"
sleep 5
device "$(xcrun simctl list devicetypes | grep -oE 'com\.apple\.CoreSimulator\.SimDeviceType\.iPad-Pro-11-inch[A-Za-z0-9-]*' | tail -1)"
start Pad
account Pad
may "Pad: Settings" phone Pad click 30 "Settings"
sleep 3
picture Pad 5-settings
exit $FAILED
