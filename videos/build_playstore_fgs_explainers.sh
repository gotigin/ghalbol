#!/usr/bin/env bash
# Build Play Console foreground-service explainer videos (1080x1920, 5 s a slide).
# Bash + ImageMagick (slides) + ffmpeg (video).
set -euo pipefail
cd "$(dirname "$0")"

W=1080 H=1920
BG='#1F2C34' ACCENT='#0183FB' WHITE='#FFFFFF' MUTED='#8696A0'
SLIDE_SEC=5 FPS=30
FONT_BOLD=/usr/share/fonts/TTF/DejaVuSans-Bold.ttf
FONT_REG=/usr/share/fonts/TTF/DejaVuSans.ttf
WORK="$PWD/_work"
mkdir -p "$WORK"

# render_slide OUT.png TITLE BODY STEP — one slide: accent bar, title, centred body, footer.
render_slide() {
  local out="$1" title="$2" body="$3" step="$4"
  magick -size "${W}x${H}" "xc:$BG" \
    -fill "$ACCENT" -draw "rectangle 0,0 $W,10" \
    -gravity North -font "$FONT_BOLD" -pointsize 54 -annotate +0+$((H * 22 / 100)) "$title" \
    \( -size 900x -background none -fill "$WHITE" -font "$FONT_REG" -pointsize 38 -gravity center -interline-spacing 8 "caption:$body" \) \
    -gravity North -geometry +0+$((H * 32 / 100)) -composite \
    -fill "$MUTED" -font "$FONT_REG" -pointsize 28 -gravity North -annotate +0+$((H * 88 / 100)) "Ghal Bol · P2P · $step" \
    "$out"
}

# slides_to_mp4 PREFIX OUT.mp4 — reads "title|body" lines (body: \n = line break) from stdin.
slides_to_mp4() {
  local prefix="$1" out="$2" title body i=0 total png seg
  local -a titles=() bodies=()
  while IFS='|' read -r title body; do
    [[ -n "$title" ]] || continue
    titles+=("$title")
    bodies+=("${body//\\n/$'\n'}")
  done
  total="${#titles[@]}"
  : > "$WORK/$prefix.txt"
  for ((i = 0; i < total; i++)); do
    printf -v png '%s/%s_%02d.png' "$WORK" "$prefix" "$((i + 1))"
    printf -v seg '%s/%s_%02d.mp4' "$WORK" "$prefix" "$i"
    render_slide "$png" "${titles[$i]}" "${bodies[$i]}" "$((i + 1))/$total"
    ffmpeg -y -hide_banner -loglevel error -loop 1 -i "$png" -t "$SLIDE_SEC" -r "$FPS" \
      -c:v libx264 -pix_fmt yuv420p "$seg"
    printf "file '%s'\n" "$seg" >> "$WORK/$prefix.txt"
  done
  ffmpeg -y -hide_banner -loglevel error -f concat -safe 0 -i "$WORK/$prefix.txt" -c copy "$out"
  printf '%s: %ss (%s KiB)\n' "$out" \
    "$(ffprobe -v error -show_entries format=duration -of default=noprint_wrappers=1:nokey=1 "$out")" \
    "$(( $(stat -c %s "$out") / 1024 ))"
}

slides_to_mp4 camera FOREGROUND_SERVICE_CAMERA_PLAYSTORE_EXPLANATION.mp4 <<'SLIDES'
Ghal Bol|Peer-to-peer encrypted messenger.\nVideo calls are a core feature of the app.
Why the camera?|A video call only works if your contact can see you live.\nGhal Bol streams camera video directly to them—nothing is stored on our servers.
You stay in control|Camera turns on only when you tap Video during an active call.\nAndroid shows the camera privacy indicator while capture runs.
Encrypted peer-to-peer|Frames are encoded and sent over your open P2P connection to the person you called.\nNo cloud upload. No third-party video hosting.
Why a foreground service?|Calls run in Ghal Bol’s networking process so chat and media stay connected.\nFOREGROUND_SERVICE_CAMERA lets that process keep sending your video for the call.
When it stops|Camera capture ends when you turn video off, hang up, or sign out.\nIt is never used outside a call you started or accepted.
SLIDES

slides_to_mp4 microphone FOREGROUND_SERVICE_MICROPHONE_PLAYSTORE_EXPLANATION.mp4 <<'SLIDES'
Ghal Bol|Peer-to-peer encrypted messenger.\nVoice calls are a core feature of the app.
Why the microphone?|Voice calls need live audio from your mic, sent in real time to your contact.\nThis is direct P2P communication—not a server-side voice mailbox.
You stay in control|The mic is used only after you start or accept a voice call.\nAndroid shows the microphone indicator while the call is active.
Encrypted peer-to-peer|Audio is encoded and streamed over your open P2P connection.\nWe do not record calls or store them on a central server.
Why a foreground service?|Calls run in Ghal Bol’s networking process alongside encrypted chat.\nFOREGROUND_SERVICE_MICROPHONE keeps capture reliable for the whole call.
When it stops|Microphone capture ends when you hang up or sign out.\nThere is no always-on listening outside active calls.
SLIDES

slides_to_mp4 remote_messaging FOREGROUND_SERVICE_REMOTE_MESSAGING_PLAYSTORE_EXPLANATION.mp4 <<'SLIDES'
Ghal Bol|Peer-to-peer encrypted messenger.\nText chat works directly between your devices.
Always-on when signed in|After you unlock, Ghal Bol keeps your P2P connection ready so peers can reach you.
Visible notification|A low-priority notification says “Listening for messages” so you know networking is active.
Receive texts in the background|Inbound messages and delivery signals arrive even when the chat screen is not open.
SLIDES

rm -rf "$WORK"
ls -lh ./*.mp4
