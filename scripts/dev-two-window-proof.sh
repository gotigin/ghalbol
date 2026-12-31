#!/usr/bin/env bash
# Two-window proof for DEVELOPMENT builds: two GhalBol desktop apps (apps/ghalbol built with
# GHALBOL_ENV=development, which bakes coord http://127.0.0.1:18865 and delivery
# ws://127.0.0.1:18870) exchange a text message through the LOCAL dev delivery server only —
# and with --call, then hold a voice or video call with each other through the local servers, or
# (switch) a voice call in which each side turns its camera on, off and on with the call screen's
# camera button, or (unanswered) three calls that nobody takes: declined, not answered, and to an
# app that is not running, which is then started and must show the missed call, or (nosound) a voice call that A makes without any sound device: one is
# connected during the call, taken away and connected again. With PROOF_APP_B_BIN=<path>, B runs
# that (older) build, and with PROOF_APP_A_BIN=<path> A does.
#
#   scripts/dev-two-window-proof.sh [--no-netns] [--call voice|video|switch|unanswered|nosound] [OUT_DIR]
#
# OUT_DIR must be new or empty (default: .dev/proof-<timestamp>/) and is never the owner's HOME,
# anything under ~/.local/share or ~/.config, or production data. What it does, the way a person
# would — xdotool clicks and typing on controls it finds by reading screenshots with tesseract:
#   1. builds the dev app, and makes sure the dev servers run: scripts/dev-servers.sh, started
#      only if they are stopped when checked again right before `up`, and stopped again at the
#      end only if that `up` really started both; never otherwise touched;
#   2. starts two private Xvfb displays (first free numbers from :141) and app instances A and
#      B, each with its own throwaway HOME / XDG_* directories under OUT_DIR, and reads their
#      startup env lines: both must run profile=development with only the local coord and
#      delivery URLs, or they are stopped before any identity exists;
#   3. creates both identities: a password, Start with a new account, past the copies;
#   4. B: Invite → Copy invitation link (read back from B's clipboard with xclip);
#      A: Join → paste the link → Join — A now has B as a contact;
#   5. A sends a text to B and waits until B's chat pane shows it; B replies and A's chat pane
#      must show the reply (B learns A from the inbound message, as on a phone). Only the open
#      chat's message area is read for this — a bubble, never the chat list's preview line;
#   6. writes screenshots of both windows from start to finish, both app logs and their
#      startup env lines, every socket and remote address of both app processes (ss -tanp and
#      ss -uanp, polled 4x a second from before the apps start until they stop), the dev
#      delivery log lines and mailbox rows of both messages, and the production units' state
#      and journal before / after;
#   7. --call voice|video (namespace mode only): A clicks the voice or video button at the top
#      of the chat, B clicks Accept, both call screens must name
#      the connected call, it runs CALL_SECS seconds (a video call: B also turns its camera on
#      with the call screen's camera button, as the callee of a video call starts with it off),
#      then A clicks End call. Media comes from VIRTUAL devices only — each app has its own
#      private PipeWire inside the namespace (dummy clock, no session manager, no hardware): its
#      microphone is a filter-chain builtin sine (A 600 Hz, B 1000 Hz — not the app's own
#      440 / 880 Hz ring tones; endless, paced by the PipeWire clock, not a finite file in a FIFO)
#      and its speaker a FIFO recorded, unbuffered, to audio/<side>/speaker.raw;
#      ALSA "default" in each throwaway HOME points at it (cpal opens ALSA "default"). A video
#      call needs no camera: a development build without one sends a moving test pattern
#      (ghalbol_core/src/call_video/test_pattern.rs). Evidence in call/: each speaker recording
#      while the call was connected, analysed per 20 ms block (energy share of each tone: the
#      OTHER side's tone must dominate), which path the call took (bridge through the dev coord
#      or LAN direct) from both app logs and the coord log, the byte counts of the apps' bridge
#      sockets, both call screens, and for video the remote picture of each window (not blank,
#      changing between two screenshots).
#
# Network isolation (default): dev servers, both Xvfb servers and both apps run inside ONE new
# network namespace whose only interface is loopback (bwrap --unshare-net, with its own PID
# namespace so nothing it started can outlive it): there is no IP route out of the namespace —
# no host off this machine and no TCP / UDP port of this machine outside it (production ports
# included) can be reached from there. Unix sockets are not IP: the namespace shares the host's
# file system (bwrap --dev-bind / /), so sockets such as the X servers :0 / :1 in
# /tmp/.X11-unix, the system D-Bus and systemd-resolved stay reachable by path; the per-user
# ones in /run/user/<uid> (session bus, Wayland, PulseAudio, PipeWire …) are hidden by an empty
# tmpfs. /dev is a minimal one (bwrap --dev: null, zero, random, urandom, tty, pts, shm …): no
# camera (/dev/video*, /dev/media*), no sound card (/dev/snd), no GPU node — Makepad probes
# /dev/video0..63 when an app starts and finds none, and nothing in the namespace can open the
# real devices. devices/ records /dev and /run/user/<uid> as seen inside and every /dev path any
# process in the namespace held open (sampled twice a second).
# The apps get only their own Xvfb display, a throwaway XDG_RUNTIME_DIR and TMPDIR and IP-literal
# endpoints. The namespace needs the dev servers stopped at the start and nothing listening on
# the host's 18865 / 18870 when it is entered (the servers are then started inside it).
# If they already run, or with --no-netns, everything runs in the normal network namespace —
# host mode, WEAKER evidence, and SUMMARY.txt says so: nothing stops a connection elsewhere and
# the ss log is the only evidence. It keeps sockets carrying an app PID, polled 4x a second
# from the moment each app is started, so a connection shorter than that can slip through
# unseen, and the apps' mDNS reaches the real LAN. Host mode also leaves the host's /dev to the
# apps (any app start probes the cameras' V4L2 nodes, as on a desktop), so --call refuses it.
# (Do not run dev-servers.sh up / down while a proof runs.)
#
# Exit status — 0 only when both apps started with the local-only development env, A's text
# reached B (B's app saved it and B's chat pane shows it) AND B's reply reached A (the same
# pane), every remote address both apps used was local, and the production units were
# untouched — and with --call, the call connected on both sides and media arrived both ways.
# 1 setup error, 2 A → B did not arrive, 3 safety check failed (an app's env not local-only, a
# non-local address, production units changed or their journal names this run, a camera or
# sound device open in the namespace), 4 the reply B → A did not arrive, 5 no socket of either
# app was ever seen: they never connected (crashed, or the run stopped before an identity
# existed), so nothing shows where they would connect, 6 the call did not connect on both
# sides or media did not arrive both ways (voice: each speaker recording dominated by the
# other side's tone; video: that, and each window showing a picture that is not blank and
# changes).
#
# Safety — this machine may hold GhalBol's retired home mailbox:
# - its units ghalbol-delivery / ghalbol-delivery-tunnel (127.0.0.1:8770), production data (~/.local/share/com.ghalbol.{coord,delivery}, com.ghal_bol.*) and nginx are never
#   touched; the script only reads `systemctl --user show` and `journalctl --user` for them;
# - dev servers only through scripts/dev-servers.sh (coord :18865, delivery :18870, .dev/);
# - the apps never see the owner's HOME, ~/.local/share/com.ghalbol.debug, autostart or
#   desktop session: env -i, throwaway HOME and XDG_* (XDG_RUNTIME_DIR too, so no session
#   D-Bus, Wayland or PulseAudio), GHALBOL_SKIP_DESKTOP_INSTALL=1, working directory inside
#   OUT_DIR (so no env/.env.development override is read);
# - UI only on Xvfb displays this script starts (the display's lock file must name that Xvfb);
#   never DISPLAY=:0 or the owner's session;
# - it stops only what it started: the PIDs it recorded, each checked right before any signal
#   to be still that process (its start time in /proc/<pid>/stat), plus processes the apps
#   spawned (the file dialog, xclip): descendants of the app PIDs or members of an app's own
#   session (each app starts as a session leader) that also carry this run's marker in their
#   environment. No pkill / killall.
#
# Needs: cargo, Xvfb, xdotool, ImageMagick (import + magick or convert), tesseract with English
# data, xclip, jq, ss, setsid; bwrap for
# the network namespace; sqlite3 to show the dev mailbox rows (optional). --call also needs
# pipewire, pw-link, the PipeWire ALSA plugin (libasound_module_pcm_pipewire.so), sox and stdbuf.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
SELF="$ROOT/scripts/dev-two-window-proof.sh"
# shellcheck source=dev-guards.sh
source "$ROOT/scripts/dev-guards.sh"
# shellcheck source=cargo-target-dir.sh
source "$ROOT/scripts/cargo-target-dir.sh"

PROD_UNITS=(ghalbol-delivery ghalbol-delivery-tunnel)
DEV_COORD_URL='["http://127.0.0.1:18865"]'
DEV_DELIVERY_URL='ws://127.0.0.1:18870'
APP_CLASS=ghalbol-app
DEV_LOG_DIR="$ROOT/.dev/logs"
DEV_RUN_DIR="$ROOT/.dev/run"
MAILBOX_DB="$ROOT/.dev/delivery/mailbox.db"
# The app window's design size (apps/ghalbol/src/splash_ui.rs, window.inner_size) and, at that
# size, the open chat's message area as WxH+X+Y in the window: right of the rail (220 px), its
# divider (1) and the chat list (its width: apps/ghalbol/src/app_shell.rs, apply_shell_layout),
# below the chat header and above the composer. A phrase read there is a chat bubble, never the
# chat list's preview line.
APP_WIN_SIZE=1180x760
CHAT_AREA=612x566+568+146
# The call buttons at the top of the open chat, which are signs that cannot be read.
declare -A CALL_BUTTON=([voice]="1034 26" [video]="1088 26")
# --call: seconds the connected call runs before A hangs up, and each side's microphone tone
# (Hz). The app rings at 880 Hz (call_tones.rs) and a caller hears notes from 380 to 620 Hz
# (call_dial.rs), before and after the call only.
CALL_SECS=12
declare -A TONE_HZ=([A]=600 [B]=1000)

usage() { sed -n '2,10p' "$SELF" | sed 's/^# \{0,1\}//'; echo '(details, safety rules and exit codes: the header of this script)'; }

OUT=""
NETNS=auto
INNER=0
CALL=""
while (($#)); do
  case "$1" in
    --no-netns) NETNS=off ;;
    --call | --call=*)
      if [[ "$1" == --call ]]; then
        shift
        CALL="${1:-}"
      else
        CALL="${1#--call=}"
      fi
      [[ "$CALL" == voice || "$CALL" == video || "$CALL" == switch || "$CALL" == unanswered || "$CALL" == nosound ]] || {
        echo "dev-two-window-proof: --call needs voice, video, switch, unanswered or nosound" >&2
        exit 1
      }
      ;;
    --inner) INNER=1 ;;
    -h | --help) usage; exit 0 ;;
    -*) echo "dev-two-window-proof: unknown option $1" >&2; usage >&2; exit 1 ;;
    *)
      [[ -z "$OUT" ]] || { echo "dev-two-window-proof: one OUT_DIR only" >&2; exit 1; }
      OUT="$1"
      ;;
  esac
  shift
done

log() {
  local line
  line="$(date +%H:%M:%S) $*"
  echo "$line" >&2
  if [[ -n "${OUT:-}" && -d "$OUT" ]]; then echo "$line" >>"$OUT/driver.log"; fi
}
die() { log "ERROR: $*"; exit 1; }

if command -v magick >/dev/null 2>&1; then IM=magick; else IM=convert; fi
im_compare() { if [[ "$IM" == magick ]]; then magick compare "$@"; else compare "$@"; fi; }

# --- OCR: find a control by its label in a screenshot ------------------------------------------

# _tsv_words <png> <src> <psm> → src<TAB>line<TAB>x0<TAB>y0<TAB>x1<TAB>y1<TAB>word per word.
_tsv_words() {
  tesseract "$1" - --psm "$3" tsv 2>/dev/null | awk -F'\t' -v src="$2" '
    NR > 1 && $1 == 5 && $12 != "" {
      print src "\t" src "/" $3 "/" $4 "/" $5 "\t" $7 "\t" $8 "\t" $7 + $9 "\t" $8 + $10 "\t" $12
    }'
}

# ocr_words <png>: the words of a screenshot, read five ways — as is (automatic and sparse
# layout), and with saturated pixels (blue buttons) white and the rest black, whole and per
# button-sized blob; and per button-sized BRIGHT blob (the call screen's pills on its dark
# background, which itself counts as saturated). Words read inside a blob carry the blob's box,
# so a match clicks the middle of the button.
ocr_words() {
  local png="$1" tmp sat bright geo w h x y m mean i=0
  tmp="$(mktemp -d "${OUT:-/tmp}/run/ocr.XXXXXX")"
  _tsv_words "$png" o3 3
  _tsv_words "$png" o11 11
  sat="$tmp/sat.png"
  "$IM" "$png" -colorspace HSB -channel G -separate +channel -threshold 50% "$sat"
  _tsv_words "$sat" s3 3
  while read -r geo; do
    [[ "$geo" =~ ^([0-9]+)x([0-9]+)\+([0-9]+)\+([0-9]+)$ ]] || continue
    w="${BASH_REMATCH[1]}" h="${BASH_REMATCH[2]}" x="${BASH_REMATCH[3]}" y="${BASH_REMATCH[4]}"
    ((h >= 16 && h <= 160 && w > h + 8)) || continue
    i=$((i + 1))
    "$IM" "$sat" -crop "$((w - h))x$((h - 6))+$((x + h / 2))+$((y + 3))" +repage -trim +repage \
      -bordercolor white -border 12 "$tmp/b$i.png" 2>/dev/null || continue
    tesseract "$tmp/b$i.png" - --psm 7 2>/dev/null | tr -s ' \n\t' '   ' |
      awk -v k="b$i" -v x0="$x" -v y0="$y" -v x1="$((x + w))" -v y1="$((y + h))" \
        '{ for (j = 1; j <= NF; j++) print "blob\t" k "\t" x0 "\t" y0 "\t" x1 "\t" y1 "\t" $j }'
  done < <("$IM" "$sat" -define connected-components:verbose=true \
    -define connected-components:area-threshold=600 -connected-components 8 null: 2>/dev/null |
    awk '/gray\(255\)/ { print $2 }')
  # Bright blobs: each pill cropped from the original (a quarter of its height off each end),
  # grey and stretched, inverted when its text is lighter than its fill (white on blue).
  bright="$tmp/bright.png"
  "$IM" "$png" -colorspace HSB -channel B -separate +channel -threshold 60% "$bright"
  while read -r geo; do
    [[ "$geo" =~ ^([0-9]+)x([0-9]+)\+([0-9]+)\+([0-9]+)$ ]] || continue
    w="${BASH_REMATCH[1]}" h="${BASH_REMATCH[2]}" x="${BASH_REMATCH[3]}" y="${BASH_REMATCH[4]}"
    ((h >= 16 && h <= 160 && w > h + 8)) || continue
    i=$((i + 1)) m=$((h / 4))
    "$IM" "$png" -crop "$((w - 2 * m))x$((h - 8))+$((x + m))+$((y + 4))" +repage -colorspace Gray \
      -normalize "$tmp/w$i.png" 2>/dev/null || continue
    mean="$("$IM" "$tmp/w$i.png" -format '%[fx:mean < 0.5 ? 1 : 0]' info: 2>/dev/null)" || mean=0
    if [[ "$mean" == 1 ]]; then "$IM" "$tmp/w$i.png" -negate "$tmp/w$i.png"; fi
    "$IM" "$tmp/w$i.png" -bordercolor white -border 12 "$tmp/w$i.png" 2>/dev/null || continue
    tesseract "$tmp/w$i.png" - --psm 7 2>/dev/null | tr -s ' \n\t' '   ' |
      awk -v k="w$i" -v x0="$x" -v y0="$y" -v x1="$((x + w))" -v y1="$((y + h))" \
        '{ for (j = 1; j <= NF; j++) print "bright\t" k "\t" x0 "\t" y0 "\t" x1 "\t" y1 "\t" $j }'
  done < <("$IM" "$bright" -define connected-components:verbose=true \
    -define connected-components:area-threshold=600 -connected-components 8 null: 2>/dev/null |
    awk '/gray\(255\)/ { print $2 }')
  rm -rf "$tmp"
}

# ocr_find <png> line|any|chat <phrase…> → "x y", the middle of the phrase. `line`: only an OCR
# line that is exactly the phrase (a button, a placeholder); `any`: such a line first, else the
# phrase inside a longer line; `chat`: like `any`, but only words read wholly inside CHAT_AREA
# count (the open chat's messages: a bubble, never the chat list's preview line). The whole
# screenshot is read either way — tesseract reads a cropped chat pane much worse. Case and
# punctuation are ignored.
ocr_find() {
  local png="$1" mode="$2" area="" out
  shift 2
  if [[ "$mode" == chat ]]; then
    [[ "$CHAT_AREA" =~ ^([0-9]+)x([0-9]+)\+([0-9]+)\+([0-9]+)$ ]] || return 1
    area="${BASH_REMATCH[3]} ${BASH_REMATCH[4]} $((BASH_REMATCH[3] + BASH_REMATCH[1])) $((BASH_REMATCH[4] + BASH_REMATCH[2]))"
    mode=any
  fi
  out="$(ocr_words "$png" | awk -F'\t' -v phrase="$*" -v mode="$mode" -v area="$area" '
    function norm(s) { s = tolower(s); gsub(/[^a-z0-9]/, "", s); return s }
    BEGIN {
      n = split(phrase, w, " "); for (i = 1; i <= n; i++) want[i] = norm(w[i])
      if (area != "") split(area, A, " ")
    }
    area != "" && ($3 + 0 < A[1] + 0 || $4 + 0 < A[2] + 0 || $5 + 0 > A[3] + 0 || $6 + 0 > A[4] + 0) { next }
    norm($7) != "" {
      key = $2
      if (!(key in len)) { order[++nlines] = key; len[key] = 0 }
      k = ++len[key]
      t[key, k] = norm($7); L[key, k] = $3; T[key, k] = $4; R[key, k] = $5; B[key, k] = $6
    }
    END {
      for (pass = 1; pass <= (mode == "line" ? 1 : 2); pass++) {
        for (li = 1; li <= nlines; li++) {
          key = order[li]; m = len[key]
          if (pass == 1 && m != n) continue
          for (s = 1; s + n - 1 <= m; s++) {
            ok = 1
            for (i = 1; i <= n; i++) if (t[key, s + i - 1] != want[i]) { ok = 0; break }
            if (!ok) continue
            x0 = L[key, s]; x1 = R[key, s + n - 1]; y0 = T[key, s]; y1 = B[key, s]
            for (i = s; i < s + n; i++) { if (T[key, i] < y0) y0 = T[key, i]; if (B[key, i] > y1) y1 = B[key, i] }
            print int((x0 + x1) / 2), int((y0 + y1) / 2)
            exit
          }
        }
      }
    }')"
  [[ -n "$out" ]] || return 1
  echo "$out"
}

# --- shared: paths, dev server state --------------------------------------------------------

# refuse_dir <path> <what>: never production data (dev-guards.sh), never the owner's HOME itself
# or anything under ~/.local/share (app data — the owner's dev identity in com.ghalbol.debug
# included) or ~/.config (autostart). The path is checked as written and with symlinks resolved,
# against HOME as set and resolved. Nothing is created.
refuse_dir() {
  local p="$1" what="$2" h c
  ghalbol_dev_refuse_prod_path "$p" "$what" || return 1
  for h in "$HOME" "$(realpath -m -- "$HOME")"; do
    for c in "$p" "$(realpath -m -- "$p")"; do
      case "$c/" in
        "$h/" | "$h/.local/share/"* | "$h/.config/"*)
          echo "dev-two-window-proof: refusing $what $p (the owner's HOME, ~/.local/share or ~/.config)" >&2
          return 1
          ;;
      esac
    done
  done
}

# dev_status <file>: `dev-servers.sh status` as seen from here, saved to <file>; prints
# "<coord> <delivery>", 1 = running (a process dev-servers.sh started and still recognises).
dev_status() {
  local st c=0 d=0
  st="$("$ROOT/scripts/dev-servers.sh" status 2>&1)" || true
  printf '%s\n' "$st" >"$1"
  grep -qE '^coord +running' <<<"$st" && c=1
  grep -qE '^delivery +running' <<<"$st" && d=1
  echo "$c $d"
}

# dev_port_listeners: addresses listening on 18865 / 18870 in this network namespace (ss only —
# no connection is made).
dev_port_listeners() {
  ss -ltnH '( sport = :18865 or sport = :18870 )' 2>/dev/null | awk '{ print $4 }' | sort -u | paste -sd' ' - || true
}

# dev_pidfiles: what .dev/run/{coord,delivery}.pid say — "<coord> <delivery>", "-" when absent.
dev_pidfiles() {
  local n v out=()
  for n in coord delivery; do
    v=""
    [[ -s "$DEV_RUN_DIR/$n.pid" ]] && v="$(tr -dc '0-9' <"$DEV_RUN_DIR/$n.pid")"
    out+=("${v:--}")
  done
  echo "${out[*]}"
}

# --- outer: preflight, build, run the inner part (in the namespace), production checks ---------

need_tools() {
  local t missing=()
  for t in cargo Xvfb xdotool import "$IM" tesseract xclip jq ss awk setsid od; do
    command -v "$t" >/dev/null 2>&1 || missing+=("$t")
  done
  if [[ -n "$CALL" ]]; then
    for t in pipewire pw-link sox stdbuf; do
      command -v "$t" >/dev/null 2>&1 || missing+=("$t")
    done
    compgen -G '/usr/lib*/alsa-lib/libasound_module_pcm_pipewire.so' >/dev/null ||
      compgen -G '/usr/lib*/*/alsa-lib/libasound_module_pcm_pipewire.so' >/dev/null ||
      missing+=("the PipeWire ALSA plugin (libasound_module_pcm_pipewire.so)")
  fi
  ((${#missing[@]} == 0)) || die "missing tools: ${missing[*]}"
  tesseract --list-langs 2>/dev/null | grep -qx eng || die "tesseract has no English data (eng)"
  command -v sqlite3 >/dev/null 2>&1 || log "note: sqlite3 not found — the dev mailbox rows will not be shown"
}

# prod_snapshot <before|after>: what systemd says about the production units — read only.
prod_snapshot() {
  local f="$OUT/prod/units-$1.txt"
  {
    echo "# systemctl --user show ${PROD_UNITS[*]} -p Id -p MainPID -p ActiveEnterTimestamp -p ActiveState ($(date -Is))"
    systemctl --user show "${PROD_UNITS[@]}" -p Id -p MainPID -p ActiveEnterTimestamp -p ActiveState 2>&1 ||
      echo "(systemctl --user show failed)"
  } >"$f"
}

prod_compare() {
  local a b
  a="$(grep -v '^#' "$OUT/prod/units-before.txt")"
  b="$(grep -v '^#' "$OUT/prod/units-after.txt")"
  # systemctl could not answer (no user bus, e.g. under env -i): the check saw nothing, so it
  # must not pass as "identical". Units that simply do not exist (another developer's machine)
  # still answer Id=… with MainPID=0 and count as identical below.
  if grep -q 'systemctl --user show failed' <<<"$a$b" || ! grep -q '^Id=' <<<"$a" || ! grep -q '^Id=' <<<"$b"; then
    echo "NOT READABLE"
    return 0
  fi
  if [[ "$a" == "$b" ]] && grep -q '^MainPID=[1-9]' <<<"$a"; then
    echo "identical"
  elif [[ "$a" == "$b" ]]; then
    echo "identical (units not present or not running here)"
  else
    echo "CHANGED"
  fi
}

# journal_check: the production units' journal since the run started, and whether any line
# names this run's identities or messages (it must not).
journal_check() {
  local j="$OUT/prod/journal-since-start.txt" c="$OUT/prod/journal-check.txt" needle hits=0 unit_args=()
  local u
  for u in "${PROD_UNITS[@]}"; do unit_args+=(-u "$u"); done
  {
    echo "# journalctl --user ${unit_args[*]} --since \"$RUN_START\" --no-pager -o short-iso"
    journalctl --user "${unit_args[@]}" --since "$RUN_START" --no-pager -o short-iso 2>&1 || true
  } >"$j"
  {
    echo "journal lines since $RUN_START: $(grep -vc '^#\|^-- ' "$j" || true)"
    echo "lines:"
    grep -v '^#\|^-- ' "$j" || echo "  (none)"
    for needle in $(result_get A_WIRE) $(result_get B_WIRE) $(result_get AB_ID) $(result_get BA_ID); do
      [[ -n "$needle" && "$needle" != - ]] || continue
      if grep -qF "$needle" "$j"; then
        echo "FOUND $needle in the production journal"
        hits=$((hits + 1))
      else
        echo "absent: $needle"
      fi
    done
    echo "test identities / message ids found in the production journal: $hits"
  } >"$c"
  echo "$hits"
}

result_get() {
  local f="$OUT/run/result.env"
  [[ -s "$f" ]] || { echo "-"; return; }
  awk -F= -v k="$1" '$1 == k { sub(/^[^=]*=/, ""); v = $0 } END { print (v == "" ? "-" : v) }' "$f"
}

outer_main() {
  unset GHALBOL_DEV_HOST GHALBOL_DEV_LAN
  RUN_ID="$(date +%Y%m%d-%H%M%S)"
  # Checked before anything is created, as written and resolved: never production data, the
  # owner's HOME, app data (~/.local/share) or config (~/.config) — the same rule as each app's
  # throwaway HOME — and never a directory that already holds files.
  OUT="${OUT:-$ROOT/.dev/proof-$RUN_ID}"
  refuse_dir "$OUT" "output directory" || exit 1
  OUT="$(realpath -m -- "$OUT")"
  if [[ -e "$OUT" ]] && ! [[ -d "$OUT" && -z "$(ls -A "$OUT")" ]]; then
    echo "dev-two-window-proof: $OUT exists and is not an empty directory — give a new one" >&2
    exit 1
  fi
  mkdir -p "$OUT"
  chmod 700 "$OUT"
  mkdir -p "$OUT"/{shots,net,server,prod,data,run,devices}
  [[ -z "$CALL" ]] || mkdir -p "$OUT"/{call,audio}
  : >"$OUT/driver.log"
  need_tools
  RUN_START="$(date '+%Y-%m-%d %H:%M:%S')"
  log "GhalBol two-window proof $RUN_ID${CALL:+ with a $CALL call} — evidence in $OUT"
  prod_snapshot before
  log "production units before: $(grep -v '^#' "$OUT/prod/units-before.txt" | paste -sd' ' -)"

  # A first look, for the mode and the builds only: the inner part decides again right before
  # `up`, and the host is checked again right before the namespace.
  local coord_up delivery_up
  read -r coord_up delivery_up < <(dev_status "$OUT/server/dev-servers-status-before.txt")
  if ((coord_up != delivery_up)); then
    die "only one dev server is running (coord=$coord_up delivery=$delivery_up) — run scripts/dev-servers.sh up or down first"
  fi
  local start_servers=$((1 - coord_up))
  if ((start_servers)); then
    log "dev servers are stopped — this run starts them (checked again right before) and stops what it started at the end"
  else
    log "dev servers already running — this run uses them and leaves them running"
  fi
  if [[ -n "$CALL" ]] && { [[ "$NETNS" == off ]] || ((!start_servers)); }; then
    die "--call runs only in the namespace (no camera or sound device there): $([[ "$NETNS" == off ]] && echo "--no-netns given" || echo "the dev servers already run outside it — stop them first (scripts/dev-servers.sh down) if you started them")"
  fi

  log "building the dev app (GHALBOL_ENV=development) — log: $OUT/build.log"
  (
    cd "$ROOT"
    export GHALBOL_ROOT="$ROOT" GHALBOL_APP_DIR="$ROOT/apps/ghalbol" GHALBOL_ENV_DIR="$ROOT/apps/ghalbol/env"
    # shellcheck source=load-ghalbol-env.sh
    source "$ROOT/scripts/load-ghalbol-env.sh"
    load_ghalbol_env development
    cargo build -p ghalbol_app --bin ghalbol-app
  ) >>"$OUT/build.log" 2>&1 || die "app build failed — see $OUT/build.log"
  local app_bin
  app_bin="$(GHALBOL_ROOT="$ROOT" cargo_target_dir)/debug/ghalbol-app"
  [[ -x "$app_bin" ]] || die "no app binary at $app_bin"
  if ((start_servers)); then
    # Same command and flags as dev-servers.sh, so its own build inside the namespace (no
    # network there) has nothing left to do.
    log "building the dev servers"
    (cd "$ROOT" && RUSTFLAGS="${RUSTFLAGS:--D warnings}" cargo build -q \
      -p ghalbol_coord -p ghalbol_delivery --bin ghalbol-coord --bin ghalbol-delivery) \
      >>"$OUT/build.log" 2>&1 || die "server build failed — see $OUT/build.log"
  fi

  # A minimal /dev (bwrap --dev: no camera, sound card or GPU node) over the shared file system.
  local mode=host why bw=(bwrap --dev-bind / / --dev /dev --unshare-net --unshare-pid --proc /proc)
  # Unix sockets are not IP routes; hide the per-user ones (session bus, Wayland, PulseAudio,
  # PipeWire …) from the namespace — the apps get a throwaway XDG_RUNTIME_DIR anyway.
  if [[ -d "/run/user/$UID" ]]; then bw+=(--tmpfs "/run/user/$UID"); fi
  bw+=(--die-with-parent)
  if [[ "$NETNS" == off ]]; then
    why="--no-netns given"
  elif ((!start_servers)); then
    why="the dev servers already run in this network namespace"
  elif ! command -v bwrap >/dev/null 2>&1; then
    why="bwrap not installed"
  elif ! "${bw[@]}" -- true 2>/dev/null; then
    why="bwrap cannot create a network namespace here"
  else
    mode=netns
    why="no IP route out of the namespace: loopback only"
  fi
  log "mode: $mode ($why); host network namespace $(readlink /proc/self/ns/net)"
  if [[ -n "$CALL" && "$mode" != netns ]]; then
    # A call opens a camera and audio devices: only where the real ones cannot be reached.
    die "--call needs the namespace (its minimal /dev has no camera or sound device), not $mode mode ($why) — with dev servers this run did not start, stop them first (scripts/dev-servers.sh down) or run without --call"
  fi

  local host_pidfiles="" listeners
  if [[ "$mode" == netns ]]; then
    # Right before the namespace: inside it the host's dev servers are invisible, and an `up`
    # in there would record its PIDs over theirs. Anything on the host's 18865 / 18870 now (a
    # `dev-servers.sh up` during the builds, say) means no namespace run.
    read -r coord_up delivery_up < <(dev_status "$OUT/server/dev-servers-status-host-recheck.txt")
    listeners="$(dev_port_listeners)"
    if ((coord_up || delivery_up)) || [[ -n "$listeners" ]]; then
      die "this host now has dev servers or other listeners on 18865 / 18870 (${listeners:-see server/dev-servers-status-host-recheck.txt}) — refusing to start a second pair in a namespace; run the proof again"
    fi
    host_pidfiles="$(dev_pidfiles)"
    log "host checked again right before the namespace: no dev server running, nothing listening on 18865 / 18870 (pid files: $host_pidfiles)"
  fi

  export PROOF_OUT="$OUT" PROOF_APP_BIN="$app_bin" PROOF_MODE="$mode" PROOF_RUN_ID="$RUN_ID" \
    PROOF_RUN_START="$RUN_START" PROOF_HOST_PIDFILES="$host_pidfiles" PROOF_CALL="$CALL"
  local inner_rc=0
  if [[ "$mode" == netns ]]; then
    "${bw[@]}" -- bash "$SELF" --inner || inner_rc=$?
  else
    bash "$SELF" --inner || inner_rc=$?
  fi
  log "inner part finished (status $inner_rc)"

  prod_snapshot after
  local prod hits
  prod="$(prod_compare)"
  log "production units after: $(grep -v '^#' "$OUT/prod/units-after.txt" | paste -sd' ' -) — $prod"
  hits="$(journal_check)"
  log "production journal since $RUN_START: $(grep -vc '^#\|^-- ' "$OUT/prod/journal-since-start.txt" || true) lines, test identities / message ids in it: $hits"
  read -r coord_up delivery_up < <(dev_status "$OUT/server/dev-servers-status-after.txt")
  if [[ "$mode" == netns ]]; then
    listeners="$(dev_port_listeners)"
    [[ -z "$listeners" ]] || log "note: this host has listeners on 18865 / 18870 now ($listeners) — started outside this run while it ran"
  fi

  local arrived shown reply reply_shown net env rc net_line env_line servers_line devices call_ok
  arrived="$(result_get MESSAGE_ARRIVED)" shown="$(result_get MESSAGE_SHOWN)"
  reply="$(result_get REPLY_ARRIVED)" reply_shown="$(result_get REPLY_SHOWN)"
  net="$(result_get NET_OK)" env="$(result_get ENV_LOCAL)"
  devices="$(result_get DEVICES_OK)" call_ok="$(result_get CALL_OK)"
  if [[ "$net" == no || "$env" == no || "$devices" == no || "$prod" == CHANGED || "$hits" != 0 ]]; then
    rc=3
  elif ((inner_rc == 1)) && [[ "$arrived" == - ]]; then
    rc=1
  elif [[ "$prod" == "NOT READABLE" ]]; then
    rc=1 # the production units could not be checked: the evidence is incomplete
  elif [[ "$net" == none ]]; then
    rc=5
  elif [[ "$arrived" != yes || "$shown" != yes ]]; then
    rc=2
  elif [[ "$reply" != yes || "$reply_shown" != yes ]]; then
    rc=4
  elif [[ -n "$CALL" && "$call_ok" != yes ]]; then
    rc=6
  elif [[ "$net" != yes || "$env" != yes || ("$mode" == netns && "$devices" != yes) ]]; then
    rc=1 # the run stopped before its evidence was complete
  else
    rc=0
  fi
  case "$(result_get DEV_SERVERS)" in
    started) servers_line="started by this run (its own dev-servers.sh up started both), stopped again (dev-servers.sh down: $(result_get DEV_SERVERS_DOWN))" ;;
    already-running) servers_line="already running — used and left running (neither started nor stopped by this run)" ;;
    partly-started) servers_line="dev-servers.sh up started only one (the other was started by someone else meanwhile) — both left running" ;;
    *) servers_line="- (the run stopped before the dev servers were checked)" ;;
  esac
  case "$env" in
    yes) env_line="yes — both apps: profile=development, coord $DEV_COORD_URL, delivery $DEV_DELIVERY_URL (env-lines.txt)" ;;
    no) env_line="NO — an app did not start with profile=development and only the local coord / delivery URLs; both were stopped before any identity existed (env-lines.txt)" ;;
    *) env_line="- (the apps did not get that far)" ;;
  esac
  case "$net:$mode" in
    yes:netns) net_line="yes (net/remote-addresses.txt) — and there was no IP route out of the namespace" ;;
    yes:*) net_line="yes in every ss poll of the two app PIDs — WEAKER EVIDENCE (host mode): no namespace, so nothing stopped a connection elsewhere, and one shorter than a poll (4x a second) is never seen (net/remote-addresses.txt)" ;;
    no:*) net_line="NO — a remote address is not allowed (net/remote-addresses.txt)" ;;
    none:*) net_line="none — no socket of either app was ever seen: they never connected (crashed, or the run stopped before an identity existed), so nothing shows where they would connect" ;;
    *) net_line="- (not analysed: the run stopped early)" ;;
  esac
  {
    echo "GhalBol two-window proof $RUN_ID ($(date -Is))"
    echo "mode:                       $mode ($why)"
    echo "dev servers:                $servers_line"
    echo "apps' env local only:       $env_line"
    echo "A -> B text arrived in B:   $arrived (shown in B's chat pane: $shown)  \"$(result_get MSG_AB)\" id $(result_get AB_ID)"
    echo "B -> A reply arrived in A:  $reply (shown in A's chat pane: $reply_shown)  \"$(result_get MSG_BA)\" id $(result_get BA_ID)"
    echo "A identity:                 $(result_get A_WIRE)"
    echo "B identity:                 $(result_get B_WIRE)"
    echo "remote addresses all local: $net_line"
    case "$devices:$mode" in
      yes:*) echo "camera / sound devices:     none in the namespace's /dev, none held open by any process in it (devices/)" ;;
      no:*) echo "camera / sound devices:     REACHABLE OR OPENED — see devices/open-dev-paths.txt and devices/namespace-dev.txt" ;;
      *:netns) echo "camera / sound devices:     - (not checked: the run stopped early)" ;;
      *) echo "camera / sound devices:     not isolated (host mode: the apps see the host's /dev)" ;;
    esac
    if [[ -n "$CALL" ]]; then
      echo "call ($CALL):               connected on A: $(result_get CALL_CONNECTED_A), on B: $(result_get CALL_CONNECTED_B) (shots/*-1[1-6]-*.png)"
      echo "call path:                  $(result_get CALL_PATH) (call/path.txt)"
      echo "A heard B (${TONE_HZ[B]} Hz):        $(result_get AUDIO_A) (call/audio-analysis.txt)"
      echo "B heard A (${TONE_HZ[A]} Hz):         $(result_get AUDIO_B) (call/audio-analysis.txt)"
      if [[ "$CALL" == video ]]; then
        echo "A shows B's video:          $(result_get VIDEO_A) (call/video-check.txt)"
        echo "B shows A's video:          $(result_get VIDEO_B) (call/video-check.txt)"
      fi
      if [[ "$CALL" == switch ]]; then
        echo "cameras on and off:         $(result_get CAMERA_SWITCHES) (shots/*-2*-*.png)"
      fi
      echo "bridge sockets (bytes):     $(result_get BRIDGE_BYTES) (call/bridge-sockets.txt)"
    fi
    echo "production units:           $prod (prod/units-before.txt, prod/units-after.txt)"
    echo "production journal:         $hits lines name this run's identities / messages (prod/journal-check.txt)"
    echo "exit status:                $rc"
    [[ -s "$OUT/run/fail-reason" ]] && echo "failure:                    $(cat "$OUT/run/fail-reason")"
    true
  } >"$OUT/SUMMARY.txt"
  log "summary:"
  sed 's/^/  /' "$OUT/SUMMARY.txt" >&2
  cat "$OUT/SUMMARY.txt" >>"$OUT/driver.log"
  exit "$rc"
}

# --- inner: servers, displays, apps, the drive, evidence (inside the namespace) -----------------

declare -A DISP=() WIN=() HOMEDIR=() PASS=() APP_REC=() PWRT=()
# Namespace mode: the minimal /dev has no GPU node, and a GPU vendor's EGL library loaded through
# libglvnd can crash without one (NVIDIA's aborts Xvfb) — Xvfb and the apps use Mesa's software
# renderer only (set in inner_main).
GL_ENV=()
POLL_PID=""
POLL_START=""
SERVERS_STARTED=0
SERVERS_UP_PENDING=0
SERVERS_PIDS_BEFORE=""
UP_RC="" # exit status of this run's own `dev-servers.sh up` ("" while it runs or if cut short)
RUN_MARK=""
ST_STATE="" ST_PPID="" ST_SID="" ST_START=""

pidfile() { echo "$OUT/run/$1.pid"; }

# read_stat <pid>: ST_STATE, ST_PPID, ST_SID and ST_START from /proc/<pid>/stat. The start time
# (clock ticks after boot) stays the same across exec and differs for any later process that
# gets the same PID. Fails when there is no such process.
read_stat() {
  local s f
  [[ "${1:-}" =~ ^[0-9]+$ ]] || return 1
  { IFS= read -r s <"/proc/$1/stat"; } 2>/dev/null || return 1
  s="${s##*) }"
  read -r -a f <<<"$s"
  ST_STATE="${f[0]:-}" ST_PPID="${f[1]:-}" ST_SID="${f[3]:-}" ST_START="${f[19]:-}"
  [[ -n "$ST_START" ]]
}

# is_ours <pid> <start>: that process runs (not a zombie) and is still the one this run started.
is_ours() {
  [[ -n "${2:-}" && "$2" != - ]] || return 1
  read_stat "$1" || return 1
  [[ "$ST_START" == "$2" && "$ST_STATE" != Z ]]
}

# record_pid <name> <pid>: run/<name>.pid = "<pid> <start time>" ("-" when it has gone already).
record_pid() {
  local start=-
  if read_stat "$2"; then start="$ST_START"; fi
  echo "$2 $start" >"$(pidfile "$1")"
}

# pid_of <name>: the PID recorded under <name> (nothing when none is).
pid_of() {
  local f pid _start
  f="$(pidfile "$1")"
  [[ -s "$f" ]] || return 0
  read -r pid _start <"$f"
  echo "$pid"
}

# rec_alive <name>: the process recorded under <name> still runs and is still that process.
rec_alive() {
  local f pid start
  f="$(pidfile "$1")"
  [[ -s "$f" ]] || return 1
  read -r pid start <"$f"
  is_ours "$pid" "$start"
}

# stop_pid <name>: TERM, up to 10 s, KILL — only the process recorded under <name>, and only
# while it is still that process (never a PID the system has since given to another program).
stop_pid() {
  local f pid start i
  f="$(pidfile "$1")"
  [[ -s "$f" ]] || return 0
  read -r pid start <"$f"
  if is_ours "$pid" "$start"; then
    kill -TERM "$pid" 2>/dev/null || true
    for i in $(seq 1 50); do
      is_ours "$pid" "$start" || break
      sleep 0.2
    done
    if is_ours "$pid" "$start"; then
      log "$1 (pid $pid) ignored SIGTERM — SIGKILL"
      kill -KILL "$pid" 2>/dev/null || true
    fi
    log "stopped $1 (pid $pid)"
  elif read_stat "$pid" && [[ "$ST_STATE" != Z ]]; then
    log "$1: pid $pid is now another process (start time $ST_START, recorded $start) — not signalled"
  fi
  rm -f "$f"
}

# app_family: "<pid> <start>" of each process the apps started that still runs — a descendant
# of an app (parent links) or a member of an app's own session (start_app makes every app a
# session leader, so a child that went to the background and lost its parent, as xclip does,
# still counts) — and only if it carries this run's marker in its environment. Reads
# /proc/<pid>/stat of every process (no environment); the environment only of those candidates.
app_family() {
  local rec pid start p q hops envs
  local -A sess=() live=() ppid_of=() sid_of=() start_of=()
  for rec in "${APP_REC[@]}"; do
    read -r pid start <<<"$rec"
    sess[$pid]=1
    if is_ours "$pid" "$start"; then live[$pid]=1; fi
  done
  ((${#sess[@]})) || return 0
  for p in /proc/[0-9]*; do
    p="${p#/proc/}"
    read_stat "$p" || continue
    ppid_of[$p]="$ST_PPID" sid_of[$p]="$ST_SID" start_of[$p]="$ST_START"
  done
  for p in "${!ppid_of[@]}"; do
    [[ -n "${sess[$p]:-}" || "$p" == "$$" || "$p" == "$BASHPID" ]] && continue
    if [[ -z "${sess[${sid_of[$p]}]:-}" ]]; then
      q="${ppid_of[$p]}" hops=0
      while [[ -n "$q" && "$q" != 0 && -z "${live[$q]:-}" ]] && ((hops < 64)); do
        q="${ppid_of[$q]:-}"
        hops=$((hops + 1))
      done
      [[ -n "$q" && -n "${live[$q]:-}" ]] || continue
    fi
    # Other users' (and non-dumpable) processes cannot be read: skipped without a message.
    envs="$({ tr '\0' '\n' <"/proc/$p/environ"; } 2>/dev/null)" || continue
    if grep -qE "^GHALBOL_PROOF_RUN=$RUN_MARK-[AB]\$" <<<"$envs"; then
      echo "$p ${start_of[$p]}"
    fi
  done
}

# stop_family <"pid start" lines>: TERM, half a second, KILL — each only while it is still that
# process.
stop_family() {
  local pid start any=0 cmd
  while read -r pid start; do
    is_ours "$pid" "$start" || continue
    cmd="$({ tr '\0' ' ' <"/proc/$pid/cmdline"; } 2>/dev/null | cut -c1-80)"
    log "stopping leftover process $pid ($cmd) — started by an app of this run (its descendant or in its session, with this run's marker)"
    kill -TERM "$pid" 2>/dev/null || true
    any=1
  done <<<"$1"
  ((any)) || return 0
  sleep 0.5
  while read -r pid start; do
    if is_ours "$pid" "$start"; then kill -KILL "$pid" 2>/dev/null || true; fi
  done <<<"$1"
}

stop_poller() {
  [[ -n "$POLL_PID" ]] || return 0
  touch "$OUT/run/stop-poll"
  local i
  for i in $(seq 1 50); do
    is_ours "$POLL_PID" "$POLL_START" || break
    sleep 0.1
  done
  if is_ours "$POLL_PID" "$POLL_START"; then kill -TERM "$POLL_PID" 2>/dev/null || true; fi
  wait "$POLL_PID" 2>/dev/null || true
  POLL_PID=""
}

stop_displays() {
  stop_pid xvfb-A
  stop_pid xvfb-B
}

# servers_mark_started: after `dev-servers.sh up` — this run owns the dev servers only if that
# `up` started both: each was stopped right before it (ensure_dev_servers), runs now, and `up`
# did not report it as already running (someone else's). Pid files before / after are logged.
servers_mark_started() {
  local c d name up started=() others=() before_c before_d after_c after_d before after
  SERVERS_UP_PENDING=0
  read -r c d < <(dev_status "$OUT/server/dev-servers-status-after-up.txt")
  read -r before_c before_d <<<"$SERVERS_PIDS_BEFORE"
  read -r after_c after_d <<<"$(dev_pidfiles)"
  for name in coord delivery; do
    if [[ "$name" == coord ]]; then up="$c" before="$before_c" after="$after_c"; else up="$d" before="$before_d" after="$after_d"; fi
    if grep -q "^dev-servers: $name already running" "$OUT/server/dev-servers-up.log" 2>/dev/null; then
      others+=("$name")
    elif [[ -n "$UP_RC" && "$UP_RC" != 0 ]]; then
      # This run's `up` failed: whatever runs now was not started by it (someone else's `up`).
      ((up)) && others+=("$name")
    elif ((up)) && [[ "$after" != - && "$after" != "$before" ]]; then
      started+=("$name")
    elif ((up)); then
      others+=("$name") # running, but its pid file did not change: not this run's
    fi
  done
  log "dev servers after up: started by this run: ${started[*]:-none}; already running (not this run's): ${others[*]:-none}; pid files before $SERVERS_PIDS_BEFORE, after $(dev_pidfiles)"
  if ((${#started[@]} == 2)); then
    SERVERS_STARTED=1
    result DEV_SERVERS started
  elif ((${#started[@]} == 1)); then
    log "warning: up started only ${started[*]} — ${others[*]:-the other} was started by someone else meanwhile; this run leaves both running (scripts/dev-servers.sh down stops them)"
    result DEV_SERVERS partly-started
  elif ((${#others[@]})); then
    log "the dev servers were started by someone else after this run checked — used and left running"
    result DEV_SERVERS already-running
  fi
}

# ensure_dev_servers <mode>: decided here, right before `up`, not from the outer part's first
# look (that came before the builds). Running servers are used and left alone; stopped ones are
# started, and stopped at the end only if this run's own `up` started both.
ensure_dev_servers() {
  local mode="$1" c d now up_rc=0
  read -r c d < <(dev_status "$OUT/server/dev-servers-status-before-up.txt")
  if ((c && d)); then
    log "dev servers already running — this run uses them and leaves them running"
    result DEV_SERVERS already-running
    return 0
  fi
  ((c == d)) || die "only one dev server is running (coord=$c delivery=$d) — run scripts/dev-servers.sh up or down first"
  now="$(dev_pidfiles)"
  if [[ "$mode" == netns && "$now" != "${PROOF_HOST_PIDFILES:-}" ]]; then
    die "the dev servers' pid files changed after the host was checked (${PROOF_HOST_PIDFILES:-} → $now): dev-servers.sh ran on the host meanwhile — not starting a second pair in the namespace"
  fi
  SERVERS_PIDS_BEFORE="$now"
  log "starting the dev servers (scripts/dev-servers.sh up; pid files before: $now)"
  SERVERS_UP_PENDING=1
  UP_RC=""
  "$ROOT/scripts/dev-servers.sh" up >"$OUT/server/dev-servers-up.log" 2>&1 || up_rc=$?
  UP_RC="$up_rc"
  cat "$OUT/server/dev-servers-up.log" >>"$OUT/server/dev-servers.log"
  servers_mark_started
  ((up_rc == 0)) || die "dev-servers.sh up failed (status $up_rc) — see $OUT/server/dev-servers-up.log"
}

stop_servers() {
  if ((SERVERS_UP_PENDING)); then servers_mark_started; fi # `up` was cut short by a signal
  ((SERVERS_STARTED)) || return 0
  log "stopping the dev servers this run started"
  if "$ROOT/scripts/dev-servers.sh" down >>"$OUT/server/dev-servers.log" 2>&1; then
    result DEV_SERVERS_DOWN ok
  else
    result DEV_SERVERS_DOWN failed
    log "dev-servers.sh down failed — see server/dev-servers.log"
  fi
  SERVERS_STARTED=0
}

# stop_audio: --call's linkers, private PipeWire servers and speaker recorders.
stop_audio() {
  local side name
  touch "$OUT/run/stop-audio"
  for side in A B; do
    for name in linker pipewire tone speaker; do stop_pid "$name-$side"; done
  done
}

# stop_everything: the apps and what they started, the virtual audio, the device watch and ss
# poller, the displays — in that order.
stop_everything() {
  local fam
  fam="$(app_family)" # while the apps still run: their children still hang off them
  stop_pid app-A
  stop_pid app-B
  fam="$(printf '%s\n%s\n' "$fam" "$(app_family)" | awk 'NF == 2' | sort -u)"
  stop_family "$fam"
  stop_audio
  touch "$OUT/run/stop-devwatch" # its loop ends within half a second, then its awk sees EOF
  for _ in $(seq 1 20); do
    rec_alive devwatch || break
    sleep 0.1
  done
  stop_pid devwatch
  stop_poller
  stop_displays
  fam="$(app_family)"
  [[ -z "$fam" ]] || log "warning: still running after the stop, started by an app of this run: $(awk '{ print $1 }' <<<"$fam" | paste -sd' ' -)"
}

inner_cleanup() {
  local rc=$?
  set +e
  stop_everything
  stop_servers
  exit "$rc"
}

free_display() { # first display number >= $1 with no socket and no lock
  local n
  for n in $(seq "$1" 299); do
    [[ -e "/tmp/.X11-unix/X$n" || -e "/tmp/.X$n-lock" ]] && continue
    echo "$n"
    return 0
  done
  return 1
}

# start_display <side> <n>: Xvfb :n — used only once its lock file names this very Xvfb (so a
# server someone else started on :n in the meantime is never driven).
start_display() {
  local side="$1" n="$2" pid start i lock_pid
  env "${GL_ENV[@]}" Xvfb ":$n" -screen 0 1600x1000x24 -nolisten tcp >"$OUT/run/xvfb-$side.log" 2>&1 </dev/null &
  pid=$!
  record_pid "xvfb-$side" "$pid"
  read -r _ start <"$(pidfile "xvfb-$side")"
  for i in $(seq 1 50); do
    is_ours "$pid" "$start" || break
    lock_pid=""
    { read -r lock_pid <"/tmp/.X$n-lock"; } 2>/dev/null || true
    if [[ "$lock_pid" == "$pid" && -S "/tmp/.X11-unix/X$n" ]] && DISPLAY=":$n" xdotool getdisplaygeometry >/dev/null 2>&1; then
      DISP[$side]="$n"
      log "Xvfb :$n for $side (pid $pid)"
      return 0
    fi
    sleep 0.2
  done
  die "Xvfb :$n did not start (or :$n's lock names pid ${lock_pid:-none}, not $pid) — see $OUT/run/xvfb-$side.log"
}

# start_poller all|apps: TCP / UDP sockets, first sighting only (state, local, peer, process),
# 4x a second until run/stop-poll appears. `all` (namespace): every socket there is this run's.
# `apps` (host): only sockets of the PIDs in run/poll-pids — the poller runs from before the
# apps start, and start_app adds each app's PID the moment it is started.
start_poller() {
  local scope="$1"
  rm -f "$OUT/run/stop-poll"
  : >"$OUT/run/poll-pids"
  (
    while [[ ! -e "$OUT/run/stop-poll" ]]; do
      ts="$(date +%T.%3N)"
      echo "$ts poll"
      if [[ "$scope" == all ]]; then
        ss -tanpH 2>/dev/null | sed "s/^/$ts tcp /" || true
        ss -uanpH 2>/dev/null | sed "s/^/$ts udp /" || true
      else
        pids="$(paste -sd'|' "$OUT/run/poll-pids" 2>/dev/null)" || pids=""
        if [[ -n "$pids" ]]; then
          ss -tanpH 2>/dev/null | grep -E "pid=($pids)," | sed "s/^/$ts tcp /" || true
          ss -uanpH 2>/dev/null | grep -E "pid=($pids)," | sed "s/^/$ts udp /" || true
        fi
      fi
      sleep 0.25
    done
  ) | awk -v count="$OUT/net/poll-count.txt" '
    $2 == "poll" { polls++; if (polls == 1) first = $1; last = $1; next }
    { key = $2 " " $3 " " $6 " " $7 " " $8; if (!(key in seen)) { seen[key] = 1; print; fflush() } }
    END { print polls " polls from " first " to " last > count }
  ' >"$OUT/net/ss-first-seen.log" &
  POLL_PID=$!
  POLL_START=-
  if read_stat "$POLL_PID"; then POLL_START="$ST_START"; fi
}

start_app() {
  local side="$1" home="$OUT/home-$1" pid conf audio=()
  refuse_dir "$home" "app HOME" || die "refusing app HOME $home"
  mkdir -p "$home/.local/share" "$home/.config" "$home/.cache" "$home/run" "$home/tmp"
  chmod 700 "$home" "$home/run"
  HOMEDIR[$side]="$home"
  if [[ -n "$CALL" ]]; then
    # cpal opens ALSA "default": route it to this side's private PipeWire (audio_up). Without a
    # session manager, client streams must configure their own ports to be linkable.
    printf 'pcm.!default { type pipewire }\nctl.!default { type pipewire }\n' >"$home/.asoundrc"
    # PipeWire before 1.2 reads client-rt.conf for ALSA programs, newer ones client.conf.
    for conf in client client-rt; do
      mkdir -p "$home/.config/pipewire/$conf.conf.d"
      printf 'stream.properties = {\n    adapter.auto-port-config = { mode = dsp monitor = false control = false position = preserve }\n}\n' \
        >"$home/.config/pipewire/$conf.conf.d/ghalbol-proof.conf"
    done
    audio=(PIPEWIRE_RUNTIME_DIR="${PWRT[$side]}")
  fi
  local bin="$APP_BIN"
  [[ "$side" != A || -z "${PROOF_APP_A_BIN:-}" ]] || bin="$PROOF_APP_A_BIN"
  [[ "$side" != B || -z "${PROOF_APP_B_BIN:-}" ]] || bin="$PROOF_APP_B_BIN"
  (
    cd "$home"
    # setsid (no fork here: this subshell is no process group leader, so the PID stays): the
    # app leads its own session, and what it starts stays findable (app_family).
    exec setsid env -i HOME="$home" XDG_DATA_HOME="$home/.local/share" XDG_CONFIG_HOME="$home/.config" \
      XDG_CACHE_HOME="$home/.cache" XDG_RUNTIME_DIR="$home/run" TMPDIR="$home/tmp" DISPLAY=":${DISP[$side]}" \
      XMODIFIERS=@im=none PATH=/usr/bin:/bin LANG=en_US.UTF-8 NO_AT_BRIDGE=1 "${GL_ENV[@]}" "${audio[@]}" \
      GHALBOL_SKIP_DESKTOP_INSTALL=1 GHALBOL_PROOF_RUN="$RUN_MARK-$side" "$bin"
  ) >"$OUT/app-$side.log" 2>&1 </dev/null &
  pid=$!
  echo "$pid" >>"$OUT/run/poll-pids"
  record_pid "app-$side" "$pid"
  APP_REC[$side]="$(<"$(pidfile "app-$side")")"
  log "app $side started (pid $pid, display :${DISP[$side]}, HOME $home)"
}

app_alive() { rec_alive "app-$1"; }

find_window() {
  local side="$1" i j w geo pid
  for i in $(seq 1 120); do
    app_alive "$side" || die "app $side exited during start — see $OUT/app-$side.log"
    w="$(DISPLAY=":${DISP[$side]}" xdotool search --onlyvisible --class "$APP_CLASS" 2>/dev/null | tail -1 || true)"
    if [[ -n "$w" ]]; then
      WIN[$side]="$w"
      DISPLAY=":${DISP[$side]}" xdotool windowfocus --sync "$w" 2>/dev/null || true
      for j in $(seq 1 10); do
        geo="$(DISPLAY=":${DISP[$side]}" xdotool getwindowgeometry "$w" 2>/dev/null | sed -n 's/.*Geometry: //p')"
        [[ "$geo" == "$APP_WIN_SIZE" ]] && break
        sleep 0.5
      done
      pid="$(pid_of "app-$side")"
      read_stat "$pid" || true
      log "app $side window $w ($geo), pid $pid in session $ST_SID"
      [[ "$ST_SID" == "$pid" ]] || log "note: app $side does not lead its own session — only its direct descendants count as its children"
      [[ "$geo" == "$APP_WIN_SIZE" ]] ||
        die "app $side window is ${geo:-?}, not $APP_WIN_SIZE (the app's design size, where CHAT_AREA was measured) — update APP_WIN_SIZE / CHAT_AREA"
      return 0
    fi
    sleep 0.5
  done
  die "app $side has no window after 60 s"
}

x() { local side="$1"; shift; DISPLAY=":${DISP[$side]}" "$@"; }
snap() { x "$1" import -window "${WIN[$1]}" "$2"; }
shot() { snap "$1" "$OUT/shots/$1-$2.png" && log "screenshot shots/$1-$2.png"; }
root_shot() { x "$1" import -window root "$2"; }
click() { x "$1" xdotool mousemove --window "${WIN[$1]}" "$2" "$3" click 1; }
focus() { x "$1" xdotool windowfocus --sync "${WIN[$1]}" 2>/dev/null || true; }
# The buttons of a video call hide after a few seconds; moving the mouse brings them back.
wake_call() {
  x "$1" xdotool mousemove --window "${WIN[$1]}" 500 300 mousemove --window "${WIN[$1]}" 520 320
  sleep 1
}
type_text() { focus "$1"; x "$1" xdotool type --delay 25 --clearmodifiers -- "$2"; }
key() { focus "$1"; x "$1" xdotool key --clearmodifiers "$2"; }

# wait_text <side> <seconds> line|any|chat <phrase…> → "x y" once the phrase is on screen.
wait_text() {
  local side="$1" t="$2" mode="$3" end png xy
  shift 3
  end=$((SECONDS + t))
  png="$OUT/run/ocr-$side.png"
  while ((SECONDS < end)); do
    app_alive "$side" || { log "app $side is not running"; return 1; }
    if snap "$side" "$png" 2>/dev/null && xy="$(ocr_find "$png" "$mode" "$@")"; then
      echo "$xy"
      return 0
    fi
    sleep 1
  done
  return 1
}

# click_text <side> <seconds> line|any <phrase…>
click_text() {
  local side="$1" t="$2" mode="$3" xy
  shift 3
  xy="$(wait_text "$side" "$t" "$mode" "$@")" || fail "$side: \"$*\" not on screen after ${t}s"
  # shellcheck disable=SC2086 # "x y"
  click "$side" $xy
  log "$side: clicked \"$*\" at $xy"
  sleep 0.7
}

# fill_field <side> <placeholder> <text>: click the empty field showing <placeholder>, type,
# and check the placeholder has gone (retyped up to three times; the field is still empty then).
fill_field() {
  local side="$1" ph="$2" text="$3" what="${4:-$3}" try xy png="$OUT/run/ocr-$1.png"
  for try in 1 2 3; do
    xy="$(wait_text "$side" 30 line "$ph")" || fail "$side: field \"$ph\" not on screen"
    focus "$side"
    # shellcheck disable=SC2086 # "x y"
    click "$side" $xy
    sleep 0.5
    type_text "$side" "$text"
    sleep 0.6
    snap "$side" "$png"
    if ! ocr_find "$png" line "$ph" >/dev/null; then
      log "$side: typed $what into \"$ph\""
      return 0
    fi
    log "$side: \"$ph\" still empty after typing (try $try) — again"
  done
  fail "$side: could not type into \"$ph\""
}

fail() {
  log "FAIL: $*"
  echo "$*" >"$OUT/run/fail-reason"
  exit 2
}

result() { echo "$1=$2" >>"$OUT/run/result.env"; }

# The chat files are encrypted, so whether a message arrived is read from what the apps log, never
# from the files. The receiver logs "transcript append inbound id=<id> conv=… from=<key> len=<bytes>"
# once it has saved a text; the sender must have logged the same id as sent. The log never holds
# the text: that is read in the receiver's chat pane.

# received_line <receiver> <sender> <text> → "message_id from"
received_line() {
  local len id from
  len="$(printf %s "$3" | wc -c)"
  while read -r id from; do
    if grep -aqE "(upload ok message_id=|patched outgoing delivery=(sent|delivered|read) mid=)$id( |\$)" "$OUT/app-$2.log"; then
      echo "$id $from"
      return 0
    fi
  done < <(sed -nE "s/.*transcript append inbound id=([^ ]+) conv=[^ ]+ from=([^ ]+) len=$len\$/\1 \2/p" "$OUT/app-$1.log")
  return 1
}

wait_received() { # <receiver> <sender> <seconds> <text>
  local end=$((SECONDS + $3)) line
  while ((SECONDS < end)); do
    if line="$(received_line "$1" "$2" "$4")"; then
      echo "$line"
      return 0
    fi
    sleep 0.5
  done
  return 1
}

# create_identity <side>: first screen → password, twice → Start with a new account →
# no copy of the account → hub.
create_identity() {
  local side="$1" xy
  wait_text "$side" 90 line "Start with a new account" >/dev/null || fail "$side: first screen not shown"
  shot "$side" 01-identity-screen
  fill_field "$side" "New password" "${PASS[$side]}" "the app password"
  fill_field "$side" "Confirm new password" "${PASS[$side]}" "the app password again"
  click_text "$side" 20 line "Start with a new account"
  wait_text "$side" 60 line "Continue without a copy" >/dev/null \
    || fail "$side: copies of the account not offered after the password"
  shot "$side" 02-copies
  click_text "$side" 20 line "Continue without a copy"
  if [[ "$side" == B && -n "${PROOF_APP_B_BIN:-}" ]] && xy="$(wait_text B 5 any "Go back and choose a copy")"; then
    # 1.1.1 asks again, with the way on below the way back.
    click B "${xy% *}" "$((${xy#* } + 62))"
  fi
  wait_text "$side" 60 any "No chats yet" >/dev/null || fail "$side: hub not shown after the choice"
  shot "$side" 03-hub
}

drive() {
  set -euo pipefail
  local link b_wire a_wire xy line ab_id ba_id
  create_identity A
  create_identity B

  # B shares its invitation; A pastes it (A becomes B's guest, as when scanning B's QR).
  # "Invite" is both a rail tab (Copy invitation link) and a top chip (QR page, Copy link).
  click_text B 20 line Invite
  if xy="$(wait_text B 10 any "Copy invitation link")"; then
    # shellcheck disable=SC2086 # "x y"
    click B $xy
    log "B: clicked \"Copy invitation link\" at $xy"
  else
    click_text B 10 line "Copy link"
  fi
  sleep 1
  link=""
  for _ in $(seq 1 10); do
    link="$(x B timeout 5 xclip -o -selection clipboard 2>/dev/null || true)"
    [[ "$link" =~ ^https://ghalbol\.com/connect/[^[:space:]]+$ ]] && break
    link=""
    sleep 0.5
  done
  [[ -n "$link" ]] || fail "B: no invitation link on B's clipboard"
  echo "$link" >"$OUT/data/B-invitation-link.txt"
  b_wire="${link#https://ghalbol.com/connect/}"
  b_wire="${b_wire%%\?*}"
  result B_WIRE "$b_wire"
  log "B: invitation link copied from B's clipboard: $link"
  shot B 05-invitation-copied

  # The "Join" chip at the top of the hub opens "Paste invitation link".
  click_text A 20 any Join
  fill_field A "Invitation link" "$link" "B's invitation link"
  shot A 05-invitation-pasted
  click_text A 20 line Join
  if ! wait_text A 20 line Message >/dev/null; then
    click_text A 20 any "Tap to open chat"
    wait_text A 20 line Message >/dev/null || fail "A: B's chat did not open after Join"
  fi
  log "A: B is a contact, chat open"
  # B back to its chat list (the QR page has a Back button instead of the rail).
  if ! xy="$(wait_text B 5 line Chats)"; then
    # Back leads to the list; the tab that is chosen is white on blue, which is not read.
    click_text B 10 line Back
    xy=""
  fi
  # shellcheck disable=SC2086 # "x y"
  [[ -z "$xy" ]] || click B $xy
  wait_text B 20 any "No chats yet" >/dev/null || fail "B: chat list not reachable"
  shot A 06-before-send
  shot B 06-before-send

  # A → B
  fill_field A Message "$MSG_AB"
  key A Return
  log "A: sent \"$MSG_AB\""
  line="$(wait_received B A 90 "$MSG_AB")" || fail "B: \"$MSG_AB\" from A not saved after 90 s (by the apps' logs)"
  read -r ab_id a_wire <<<"$line"
  result MESSAGE_ARRIVED yes
  result AB_ID "$ab_id"
  result A_WIRE "$a_wire"
  log "B: saved A's text as inbound ($ab_id from ${a_wire:0:16}…)"
  shot A 07-sent
  # B's roster shows the new chat; open it the way a person would and read the bubble — in the
  # chat pane only (the roster's preview line holds the same text).
  click_text B 30 any "$MSG_AB"
  wait_text B 30 line Message >/dev/null || fail "B: chat with A did not open"
  if xy="$(wait_text B 30 chat "$MSG_AB")"; then
    result MESSAGE_SHOWN yes
    log "B: chat pane shows \"$MSG_AB\" (bubble at $xy)"
  else
    result MESSAGE_SHOWN no
    shot B 08-received
    fail "B: chat pane does not show \"$MSG_AB\""
  fi
  shot B 08-received

  # B → A
  fill_field B Message "$MSG_BA"
  key B Return
  log "B: sent \"$MSG_BA\""
  line="$(wait_received A B 90 "$MSG_BA")" || {
    result REPLY_ARRIVED no
    fail "A: \"$MSG_BA\" from B not saved after 90 s (by the apps' logs)"
  }
  read -r ba_id _ <<<"$line"
  result REPLY_ARRIVED yes
  result BA_ID "$ba_id"
  log "A: saved B's reply as inbound ($ba_id)"
  if xy="$(wait_text A 30 chat "$MSG_BA")"; then
    result REPLY_SHOWN yes
    log "A: chat pane shows \"$MSG_BA\" (bubble at $xy)"
  else
    result REPLY_SHOWN no
    fail "A: chat pane does not show \"$MSG_BA\""
  fi
  shot B 09-reply-sent
  shot A 09-reply-received
  # Let read receipts settle, then the final pictures.
  sleep 4
  shot A 10-final
  shot B 10-final
  [[ -z "$CALL" ]] || call_drive
}

# peer_table <ss-first-seen lines> <pid A> <pid B>: one row per (peer, protocol, owner), each
# peer classified, then a VERDICT line. Allowed: the dev servers, other loopback ports (the two
# apps), RFC 1918 / link-local LAN peers, mDNS, and no peer at all. Flagged anywhere, loopback
# and LAN included: production ports, and DNS / NAT-PMP / SSDP (a name lookup or a router
# service is a way out).
peer_table() {
  awk -v pa="$2" -v pb="$3" '
    function host_of(a) { sub(/:[^:]*$/, "", a); gsub(/^\[|\]$/, "", a); sub(/%.*/, "", a); return tolower(a) }
    function port_of(a, p, n) { n = split(a, p, ":"); return p[n] }
    function cls(a, h, pt) {
      if (a ~ /:\*$/ || a == "*") return "none (no peer)"
      h = host_of(a); pt = port_of(a)
      if (pt == "8765" || pt == "8770" || pt == "8443" || pt == "55003") return "FORBIDDEN (production port)"
      if (pt == "53" || pt == "853" || pt == "5351" || pt == "1900") return "FLAGGED (DNS / router service)"
      if ((h == "224.0.0.251" || h == "ff02::fb") && pt == "5353") return "mdns"
      if (h ~ /^127\./ || h == "::1" || h ~ /^::ffff:127\./) {
        if (pt == "18865") return "dev coord"
        if (pt == "18870") return "dev delivery"
        return "loopback"
      }
      if (h ~ /^(::ffff:)?(10\.|192\.168\.|172\.(1[6-9]|2[0-9]|3[01])\.)/) return "lan"
      if (h ~ /^fe80:/) return "lan (link-local)"
      return "NOT LOCAL"
    }
    {
      if ($0 ~ ("pid=" pa ",")) who = "app A"
      else if ($0 ~ ("pid=" pb ",")) who = "app B"
      else if (match($0, /"[^"]+",pid=[0-9]+/)) { who = substr($0, RSTART, RLENGTH); gsub(/"/, "", who); sub(/,pid=/, "/", who) }
      else who = "no process (" $3 ")"
      k = $7 SUBSEP $2 SUBSEP who
      if (!(k in n)) { order[++m] = k; first[k] = $1; state[k] = $3 }
      n[k]++
    }
    END {
      bad = 0
      for (i = 1; i <= m; i++) {
        split(order[i], f, SUBSEP)
        c = cls(f[1])
        if (c ~ /^(FORBIDDEN|FLAGGED|NOT LOCAL)/) bad++
        printf "%-40s %-4s %-26s %-30s x%-4d first %s (%s)\n", f[1], f[2], f[3], c, n[order[i]], first[order[i]], state[order[i]]
      }
      print (bad ? "VERDICT: NOT LOCAL — " bad " row(s) above are not allowed" : "VERDICT: every remote address is local")
    }' "$1"
}

# Where both apps connected, from the ss poll. In the namespace every socket is this run's
# (dev coord and delivery, Xvfb, the two apps and what they spawned), so the second table also
# covers connections too short to be caught with a PID: the apps' HTTP requests to the dev
# coord show up only as TIME-WAIT sockets, which carry no process. NET_OK: yes, no (a row is not
# allowed), none (no socket of either app was ever seen — nothing shows where they connected).
analyze_connections() {
  local pa="$1" pb="$2" mode="$3"
  local seen="$OUT/net/ss-first-seen.log" apps="$OUT/net/connections-apps.log" addrs="$OUT/net/remote-addresses.txt"
  local ok=yes
  grep -E "pid=($pa|$pb)," "$seen" >"$apps" || true
  {
    echo "# $(cat "$OUT/net/poll-count.txt" 2>/dev/null) — ss -tanp / ss -uanp, mode $mode"
    if [[ "$mode" == netns ]]; then
      echo "# every socket in the namespace, from before the apps started until they stopped"
    else
      echo "# host mode, weaker evidence: only sockets of the two app PIDs, each from the moment its app was started; a connection shorter than a poll is not seen"
    fi
    echo "# columns: peer, protocol, owner, class, sockets, first seen (state)"
    echo
    echo "## sockets of app A (pid $pa) and app B (pid $pb)"
    peer_table "$apps" "$pa" "$pb"
    if [[ "$mode" == netns ]]; then
      echo
      echo "## every socket in the network namespace ($(readlink /proc/self/ns/net), loopback only)"
      peer_table "$seen" "$pa" "$pb"
    fi
  } >"$addrs"
  if grep -q '^VERDICT: NOT LOCAL' "$addrs"; then
    ok=no
  elif [[ ! -s "$apps" ]]; then
    ok=none
  fi
  result NET_OK "$ok"
  log "connections: $(grep -c '^VERDICT: every remote address is local' "$addrs") table(s) local only, $(grep -c '^VERDICT: NOT LOCAL' "$addrs") not, app sockets seen: $(wc -l <"$apps") — net/remote-addresses.txt"
}

env_lines() {
  local side line ok=yes
  : >"$OUT/env-lines.txt"
  for side in A B; do
    line="$(grep -m1 '^ghalbol env profile=' "$OUT/app-$side.log" || true)"
    echo "$side: ${line:-(no env line)}" >>"$OUT/env-lines.txt"
    grep 'ghalbol env:' "$OUT/app-$side.log" | sed "s/^/$side: /" >>"$OUT/env-lines.txt" || true
    # Whole fields only (padded with spaces): a URL with extra digits never passes.
    if [[ " $line " != *" profile=development "* || " $line " != *" GHALBOL_COORD_URLS=$DEV_COORD_URL "* ||
      " $line " != *" GHALBOL_DELIVERY_URL=$DEV_DELIVERY_URL "* ]]; then
      ok=no
    fi
  done
  result ENV_LOCAL "$ok"
  log "app env lines: $(cut -c1-60 "$OUT/env-lines.txt" | paste -sd'|' -) — local only: $ok"
}

server_evidence() {
  local off_d="$1" off_c="$2" ids=() id
  [[ "$(result_get AB_ID)" != - ]] && ids+=("$(result_get AB_ID)")
  [[ "$(result_get BA_ID)" != - ]] && ids+=("$(result_get BA_ID)")
  tail -c +"$((off_d + 1))" "$DEV_LOG_DIR/delivery.log" >"$OUT/server/delivery-log-this-run.txt" 2>/dev/null || true
  tail -c +"$((off_c + 1))" "$DEV_LOG_DIR/coord.log" >"$OUT/server/coord-log-this-run.txt" 2>/dev/null || true
  : >"$OUT/server/delivery-log-messages.txt"
  for id in "${ids[@]}"; do
    grep -F "$id" "$OUT/server/delivery-log-this-run.txt" >>"$OUT/server/delivery-log-messages.txt" || true
  done
  result SERVER_LOG_LINES "$(wc -l <"$OUT/server/delivery-log-messages.txt")"
  # What the apps asked the dev coord (identity wires shortened to <wire>).
  grep 'on_request' "$OUT/server/coord-log-this-run.txt" 2>/dev/null |
    grep -oE 'method=[A-Z]+ uri=[^ ?}]+' | sed -E 's/[0-9a-fA-F]{20,}/<wire>/g' |
    sort | uniq -c | sort -rn >"$OUT/server/coord-requests.txt" || true
  result COORD_REQUESTS "$(awk '{ s += $1 } END { print s + 0 }' "$OUT/server/coord-requests.txt")"
  if command -v sqlite3 >/dev/null 2>&1 && [[ -s "$MAILBOX_DB" ]] && ((${#ids[@]})); then
    local list
    list="$(printf "'%s'," "${ids[@]}")"
    sqlite3 -readonly -header -column "$MAILBOX_DB" \
      "SELECT message_id, state, size_bytes, envelope_blob IS NULL AS payload_deleted,
              datetime(uploaded_at_ms / 1000, 'unixepoch') AS uploaded_utc,
              datetime(delivered_at_ms / 1000, 'unixepoch') AS delivered_utc,
              datetime(read_at_ms / 1000, 'unixepoch') AS read_utc,
              substr(sender_wire, 1, 16) || '…' AS sender, substr(recipient_wire, 1, 16) || '…' AS recipient
       FROM pending_messages WHERE message_id IN (${list%,}) ORDER BY uploaded_at_ms" \
      >"$OUT/server/mailbox-rows.txt" 2>&1 || true
  fi
  log "dev delivery log: $(wc -l <"$OUT/server/delivery-log-messages.txt") lines for this run's messages"
}

# --- devices: what the namespace offers, and what any process in it held open -------------------

# devices_listing <label>: /dev and /run/user/<uid> as seen here, appended to
# devices/namespace-dev.txt.
devices_listing() {
  {
    echo "# $1 — $(date -Is) — mode $PROOF_MODE, mount namespace $(readlink /proc/self/ns/mnt)"
    echo "## ls -la /dev"
    ls -la /dev 2>&1
    echo "## camera, sound and GPU nodes (none may exist)"
    ls -ld /dev/video* /dev/media* /dev/snd /dev/dri 2>&1 || true
    echo "## ls -la /run/user/$UID"
    ls -la "/run/user/$UID" 2>&1 || true
    echo
  } >>"$OUT/devices/namespace-dev.txt"
}

# start_devwatch all|apps: every /dev path a process holds open (its /proc/<pid>/fd links),
# first sighting per (command, path), twice a second until run/stop-devwatch appears. `all`
# (namespace): every process there is this run's; `apps` (host): the app PIDs only.
start_devwatch() {
  local scope="$1"
  rm -f "$OUT/run/stop-devwatch"
  (
    while [[ ! -e "$OUT/run/stop-devwatch" ]]; do
      ts="$(date +%T.%3N)"
      if [[ "$scope" == all ]]; then
        find /proc/[0-9]*/fd -maxdepth 1 -lname '/dev/*' -printf "$ts %h %l\n" 2>/dev/null || true
      else
        while read -r p; do
          [[ "$p" =~ ^[0-9]+$ ]] || continue
          find "/proc/$p/fd" -maxdepth 1 -lname '/dev/*' -printf "$ts %h %l\n" 2>/dev/null || true
        done <"$OUT/run/poll-pids"
      fi
      sleep 0.5
    done
  ) | awk '{
      split($2, d, "/"); pid = d[3]; comm = "?"
      f = "/proc/" pid "/comm"; if ((getline c < f) > 0) comm = c; close(f)
      k = comm " " $3
      if (!(k in seen)) { seen[k] = 1; print $1, pid, comm, $3; fflush() }
    }' >"$OUT/devices/open-dev-paths.log" &
  record_pid devwatch $!
}

# devices_verdict: DEVICES_OK=yes when no camera / sound node exists here and none was ever
# held open (namespace mode only — host mode is not isolated, so it is not judged).
devices_verdict() {
  local nodes opened
  nodes="$(ls -d /dev/video* /dev/media* /dev/snd 2>/dev/null | paste -sd' ' -)" || true
  opened="$(awk '$NF ~ /^\/dev\/(video|media|snd)/' "$OUT/devices/open-dev-paths.log" 2>/dev/null)" || true
  {
    echo "# devices verdict ($(date -Is), mode $PROOF_MODE)"
    echo "camera / sound nodes present here: ${nodes:-none}"
    echo "every /dev path held open by a process in this run (first sighting per command and path):"
    sed 's/^/  /' "$OUT/devices/open-dev-paths.log" 2>/dev/null
    echo "camera / sound paths among them: ${opened:-none}"
  } >"$OUT/devices/verdict.txt"
  [[ "$PROOF_MODE" == netns ]] || return 0
  if [[ -z "$nodes" && -z "$opened" ]]; then result DEVICES_OK yes; else result DEVICES_OK no; fi
  log "devices: camera / sound nodes here: ${nodes:-none}; opened: ${opened:-none} — devices/verdict.txt"
}

# --- calls: private PipeWire per app, the call drive, call evidence ---------------------------

# pw_conf <dir> <hz>: a private PipeWire with a dummy clock, no session manager, no D-Bus and no
# hardware. The virtual microphone is a filter-chain builtin sine at <hz> Hz (endless, real-time;
# a FIFO fed by sox/cat underruns because the tunnel resyncs and consumes the file faster than
# the clock). The virtual speaker writes S16LE mono 48 kHz to <dir>/speaker.fifo.
pw_conf() {
  local hz="$2"
  cat <<CONF
context.properties = {
    core.daemon = true
    core.name = pipewire-0
    support.dbus = false
    default.clock.rate = 48000
    default.clock.allowed-rates = [ 48000 ]
    mem.allow-mlock = false
    log.level = 2
}
context.spa-libs = {
    audio.convert.* = audioconvert/libspa-audioconvert
    audio.adapt = audioconvert/libspa-audioconvert
    support.* = support/libspa-support
}
context.modules = [
    { name = libpipewire-module-protocol-native }
    { name = libpipewire-module-access args = { } }
    { name = libpipewire-module-metadata }
    { name = libpipewire-module-spa-node-factory }
    { name = libpipewire-module-client-node }
    { name = libpipewire-module-adapter }
    { name = libpipewire-module-link-factory }
    { name = libpipewire-module-filter-chain
      args = {
        node.description = "virtual microphone (sine tone)"
        media.name = "proof-mic"
        filter.graph = {
          nodes = [ { type = builtin name = tone label = sine control = { "Freq" = ${hz}.0 "Ampl" = 0.25 } } ]
          outputs = [ "tone:Out" ]
        }
        playback.props = { node.name = "proof-mic" media.class = "Audio/Source" audio.channels = 1 audio.position = [ MONO ] }
      }
    }
    { name = libpipewire-module-pipe-tunnel
      args = {
        tunnel.mode = sink
        pipe.filename = "$1/speaker.fifo"
        audio.format = S16LE
        audio.rate = 48000
        audio.channels = 1
        audio.position = [ MONO ]
        stream.props = { node.name = "proof-speaker" node.description = "virtual speaker (recorded)" }
      }
    }
]
context.objects = [
    { factory = metadata args = { metadata.name = default } }
    { factory = spa-node-factory
      args = {
        factory.name = support.node.driver
        node.name = Dummy-Driver
        node.group = pipewire.dummy
        priority.driver = 20000
      }
    }
]
stream.properties = {
    adapter.auto-port-config = { mode = dsp monitor = false control = false position = preserve }
}
CONF
}

# pw_linker <side>: without a session manager nothing links the app's ALSA streams — link every
# alsa_capture.* input port to proof-mic and every alsa_playback.* output port to proof-speaker
# whenever one is not linked yet, until run/stop-audio appears. One line per link made.
pw_linker() {
  local outs ins linked mic spk id name
  export PIPEWIRE_RUNTIME_DIR="${PWRT[$1]}"
  while [[ ! -e "$OUT/run/stop-audio" ]]; do
    # "<id> <port>" per output / input port; `pw-link -I -l` lists only ports that have a link
    # ("  <id> <port>", then "  <link>   |-> <id> <port>" lines).
    outs="$(timeout 3 pw-link -I -o 2>/dev/null | awk '{ print $1, $2 }')" || outs=""
    ins="$(timeout 3 pw-link -I -i 2>/dev/null | awk '{ print $1, $2 }')" || ins=""
    linked=" $(timeout 3 pw-link -I -l 2>/dev/null | awk '$2 !~ /^\|/ { print $1 }' | paste -sd' ' -) " || linked=" "
    mic="$(awk '$2 == "proof-mic:capture_MONO" { print $1 }' <<<"$outs")"
    spk="$(awk '$2 == "proof-speaker:playback_MONO" { print $1 }' <<<"$ins")"
    if [[ -n "$mic" && -n "$spk" ]]; then
      while read -r id name; do
        [[ "$name" == alsa_capture.* && "$linked" != *" $id "* ]] || continue
        if timeout 3 pw-link "$mic" "$id" 2>/dev/null; then
          echo "$(date +%T.%3N) linked proof-mic:capture_MONO -> $name ($id)"
        fi
      done <<<"$ins"
      while read -r id name; do
        [[ "$name" == alsa_playback.* && "$linked" != *" $id "* ]] || continue
        if timeout 3 pw-link "$id" "$spk" 2>/dev/null; then
          echo "$(date +%T.%3N) linked $name ($id) -> proof-speaker:playback_MONO"
        fi
      done <<<"$outs"
    fi
    sleep 0.2
  done
}

# audio_up <side>: the side's virtual devices — speaker recorder, private PipeWire (runtime dir
# in this namespace's own /run/user tmpfs) and its linker, each recorded and stopped by
# stop_audio. The microphone is the filter-chain sine in pipewire.conf (the clock paces it).
# The speaker file is written unbuffered so its size at "connected" and at hangup is the
# measurement window for that span.
audio_up() {
  local side="$1" d="$OUT/audio/$1" rt="/run/user/$UID/ghalbol-proof-$1" i
  mkdir -p "$d" "$rt"
  chmod 700 "$rt"
  PWRT[$side]="$rt"
  rm -f "$OUT/run/stop-audio"
  [[ -p "$d/speaker.fifo" ]] || mkfifo "$d/speaker.fifo"
  pw_conf "$d" "${TONE_HZ[$side]}" >"$d/pipewire.conf"
  # stdbuf -o0: cat's block buffer would leave the file size behind the samples already played,
  # so the connected-call window would include audio from before the mark.
  (exec stdbuf -o0 cat "$d/speaker.fifo") >>"$d/speaker.raw" 2>"$d/speaker.err" </dev/null &
  record_pid "speaker-$side" $!
  (exec env -i HOME="$d" PATH=/usr/bin:/bin PIPEWIRE_RUNTIME_DIR="$rt" XDG_RUNTIME_DIR="$rt" \
    pipewire -c "$d/pipewire.conf") >"$d/pipewire.log" 2>&1 </dev/null &
  record_pid "pipewire-$side" $!
  for i in $(seq 1 50); do
    [[ -S "$rt/pipewire-0" ]] && break
    sleep 0.1
  done
  [[ -S "$rt/pipewire-0" ]] || die "the private PipeWire for $side did not start — see $d/pipewire.log"
  (pw_linker "$side") >"$d/linker.log" 2>&1 </dev/null &
  record_pid "linker-$side" $!
  log "audio $side: private PipeWire $rt (dummy clock), microphone = ${TONE_HZ[$side]} Hz sine, speaker -> audio/$side/speaker.raw"
}

# audio_down <side>: its sound device goes away. ALSA's "default" then opens nothing.
audio_down() {
  local name
  for name in linker pipewire speaker; do stop_pid "$name-$1"; done
  rm -f "${PWRT[$1]}"/pipewire-0*
  log "audio $1: no sound device"
}

speaker_bytes() { stat -c %s "$OUT/audio/$1/speaker.raw" 2>/dev/null || echo 0; }

# wait_gone <side> <seconds> <phrase…>: until the phrase is no longer on screen.
wait_gone() {
  local side="$1" t="$2" end png="$OUT/run/ocr-$1.png"
  shift 2
  end=$((SECONDS + t))
  while ((SECONDS < end)); do
    snap "$side" "$png" 2>/dev/null && ! ocr_find "$png" any "$@" >/dev/null && return 0
    sleep 1
  done
  return 1
}

# bridge_snapshot <label>: TCP sockets to / from the dev coord with their byte counters
# (ss -tinp; a bridge is one long-lived WebSocket per app) → call/bridge-sockets-<label>.txt.
bridge_snapshot() {
  {
    echo "# ss -tinp '( dport = :18865 or sport = :18865 )' — $1, $(date +%T.%3N)"
    ss -tinpH '( dport = :18865 or sport = :18865 )' 2>&1 || true
  } >"$OUT/call/bridge-sockets-$1.txt"
}

# video_rect <png> → WxH+X+Y: the remote picture on the call screen — the largest region that
# differs from the call screen's background (#0B1220) and is at least 200x150.
video_rect() {
  "$IM" "$1" \( +clone -fill '#0B1220' -colorize 100 \) -compose difference -composite \
    -colorspace Gray -threshold 3% -define connected-components:verbose=true \
    -define connected-components:area-threshold=2000 -connected-components 8 null: 2>/dev/null |
    awk '/gray\(255\)/ {
      split($2, g, /[x+]/); if (g[1] < 200 || g[2] < 150) next
      if (g[1] * g[2] > best) { best = g[1] * g[2]; r = $2 }
    } END { if (r != "") print r }'
}

# video_check <side> <other>: two window shots 1.5 s apart; the remote picture must be there, not
# blank (contrast) and changing (the other side's test pattern moves every frame).
video_check() {
  local side="$1" other="$2" s1="$OUT/call/video-$1-window-1.png" s2="$OUT/call/video-$1-window-2.png"
  local rect inner c1 c2 stat1 stat2 diff area ok=no w h x y
  snap "$side" "$s1"
  sleep 1.5
  snap "$side" "$s2"
  rect="$(video_rect "$s1")" || rect=""
  if [[ "$rect" =~ ^([0-9]+)x([0-9]+)\+([0-9]+)\+([0-9]+)$ ]]; then
    w="${BASH_REMATCH[1]}" h="${BASH_REMATCH[2]}" x="${BASH_REMATCH[3]}" y="${BASH_REMATCH[4]}"
    inner="$((w - 8))x$((h - 8))+$((x + 4))+$((y + 4))"
    c1="$OUT/call/video-$side-remote-1.png" c2="$OUT/call/video-$side-remote-2.png"
    "$IM" "$s1" -crop "$inner" +repage "$c1"
    "$IM" "$s2" -crop "$inner" +repage "$c2"
    stat1="$("$IM" "$c1" -format '%[fx:mean] %[fx:standard_deviation]' info:)" || stat1=""
    stat2="$("$IM" "$c2" -format '%[fx:mean] %[fx:standard_deviation]' info:)" || stat2=""
    # compare exits 1 when the pictures differ: that is the point here, not an error.
    diff="$(im_compare -metric AE -fuzz 10% "$c1" "$c2" null: 2>&1 | awk 'NR == 1 { print int($1) }')" || true
    area=$(((w - 8) * (h - 8)))
    if awk -v a="$stat1" -v b="$stat2" -v d="${diff:-0}" -v n="$area" 'BEGIN {
          split(a, p, " "); split(b, q, " ")
          exit !(p[2] >= 0.08 && q[2] >= 0.08 && d >= n * 0.005) }'; then
      ok=yes
    fi
  fi
  {
    echo "## $side shows $other's video"
    echo "remote picture on $side's call screen: ${rect:-NOT FOUND} (largest non-background region >= 200x150)"
    echo "shot 1: mean / standard deviation ${stat1:--} ($c1)"
    echo "shot 2 (1.5 s later): mean / standard deviation ${stat2:--} ($c2)"
    echo "pixels differing by more than 10% between them: ${diff:--} of ${area:--}"
    echo "first decoded remote frame ($side's log): $(grep -m1 'first_remote_frame' "$OUT/app-$side.log" || echo none)"
    echo "first frame $other sent ($other's log): $(grep -m1 'first_local_frame' "$OUT/app-$other.log" || echo none)"
    echo "$other's capture: $(grep -m1 'desktop capture backend=\|test pattern started' "$OUT/app-$other.log" || echo none)"
    echo "verdict: $ok (picture not blank in both shots: standard deviation >= 0.08; changing: >= 0.5% of its pixels differ)"
    echo
  } >>"$OUT/call/video-check.txt"
  grep -q 'first_remote_frame' "$OUT/app-$side.log" || ok=no
  result "VIDEO_${side}_OK" "$ok"
  result "VIDEO_$side" "$ok — picture ${rect:-not found}, std ${stat1#* } / ${stat2#* }, ${diff:--} px changed in 1.5 s"
  log "$side: remote video ${rect:-not found}, mean/std $stat1 then $stat2, $diff px changed — $ok"
}

# camera_on <side>: until <side>'s log shows its first sent video frame, press the call screen's
# camera button (it toggles; its label is the app's idea of the camera state).
camera_on() {
  local side="$1" try xy label
  for try in 1 2 3; do
    grep -q 'first_local_frame' "$OUT/app-$side.log" && return 0
    wake_call "$side"
    label="Camera on"
    xy="$(wait_text "$side" 5 any Camera on)" || {
      label="Camera off"
      xy="$(wait_text "$side" 5 any Camera off)"
    } || fail "$side: no camera button on the call screen"
    # shellcheck disable=SC2086 # "x y"
    click "$side" $xy
    log "$side: clicked the camera button at $xy (it read \"$label\")"
    sleep 3
  done
  grep -q 'first_local_frame' "$OUT/app-$side.log" || fail "$side: its camera sent no frame after pressing the camera button"
}

# camera_word <side> <x> <y>: the word under the camera button, as read at three contrasts. Only
# that patch is read, enlarged, and only what is white in every color stays: a picture of the call
# may lie behind it.
camera_word() {
  local png="$OUT/run/word-$1.png" at
  snap "$1" "$png" || return 1
  for at in 55 65 75; do
    "$IM" "$png" -crop "116x18+$(($2 - 58))+$(($3 - 9))" +repage -separate -evaluate-sequence min \
      -resize 400% -threshold "$at%" -negate -bordercolor white -border 20 "$png.$at.png"
    tesseract "$png.$at.png" - --psm 7 2>/dev/null | tr -s ' \n' ' ' | sed 's/ $//'
    echo
  done
}

# camera_press <side> <word on the button> <on|off>: press the camera button and wait until that
# side's camera is open or closed (the test pattern logs when it starts and ends).
camera_press() {
  local side="$1" word="$2" want="$3" read="" up down log_file="$OUT/app-$1.log" _
  for _ in 1 2 3 4 5; do
    wake_call "$side" # the buttons of a video call slide away
    # shellcheck disable=SC2086 # "x y"
    read="$(camera_word "$side" $CAMERA_AT)" || true
    ! grep -qxF "$word" <<<"$read" || break
  done
  grep -qxF "$word" <<<"$read" || { shot "$side" 29-other-word; fail "$side: the camera button says \"${read//$'\n'/ / }\", not \"$word\""; }
  wake_call "$side" # reading the word can take longer than the buttons stay
  # shellcheck disable=SC2086 # "x y"
  click "$side" $CAMERA_AT
  for _ in $(seq 1 40); do
    up="$(grep -c 'test pattern started' "$log_file")" || true
    down="$(grep -c 'test pattern ended' "$log_file")" || true
    if [[ "$want" == on ]] && ((up == down + 1)); then break; fi
    if [[ "$want" == off ]] && ((up == down && up > 0)); then break; fi
    sleep 0.25
  done
  log "$side: pressed \"$word\" at $CAMERA_AT; its camera opened $up and closed $down times (wanted: $want)"
  if [[ "$want" == on ]]; then ((up == down + 1)); else ((up == down)); fi ||
    fail "$side: its camera did not turn $want"
}

# other_moves <side> <yes|no>: whether <side> shows a moving picture of the other person. Looks at
# the big picture between the bars and above the small one, where nothing else moves.
other_moves() {
  local side="$1" want="$2" a="$OUT/run/moves-$1-a.png" b="$OUT/run/moves-$1-b.png" moves=no px=0 _
  snap "$side" "$a"
  for _ in 1 2 3 4 5; do
    sleep 1
    snap "$side" "$b"
    px="$(im_compare -extract 1180x420+0+150 -metric AE -fuzz 10% "$a" "$b" null: 2>&1 | awk 'NR == 1 { print int($1) }')" || true
    if ((${px:-0} >= 2000)); then moves=yes; break; fi
  done
  log "$side: the other person's picture moves: $moves (${px:-0} px changed)"
  [[ "$moves" == "$want" ]] || fail "$side: the other person's picture moves: $moves, wanted $want"
}

# camera_switches: a voice call becomes a video call from each side, and in the video call each
# side's camera goes off and on again. The button's word is checked in every state.
camera_switches() {
  local side CAMERA_AT
  # Both windows have the same size, so the button is at the same place in both.
  CAMERA_AT="$(wait_text B 10 any Video call)" || fail "B: no button \"Video call\" on the call screen"
  camera_press B "Video call" on
  other_moves A yes
  shot A 21-B-turned-video-on
  shot B 21-B-turned-video-on
  camera_press A "Camera off" on
  other_moves B yes
  camera_press A "Camera on" off
  sleep 2
  other_moves B no
  shot A 22-A-camera-off
  shot B 22-A-camera-off
  camera_press A "Camera off" on
  other_moves B yes
  camera_press B "Camera on" off
  sleep 2
  other_moves A no
  shot A 23-B-camera-off
  shot B 23-B-camera-off
  camera_press B "Camera off" on
  other_moves A yes
  camera_press B "Camera on" off
  camera_press A "Camera on" off
  sleep 2
  for side in A B; do
    wait_text "$side" 10 any Voice call >/dev/null || fail "$side: with both cameras off it is not a voice call again"
    shot "$side" 24-both-off
  done
  camera_press A "Video call" on
  other_moves B yes
  shot A 25-A-turned-video-on
  shot B 25-A-turned-video-on
  result CAMERA_SWITCHES yes
}

# call_drive: A calls B from the chat menu, B accepts, both call screens name the call, it runs
# CALL_SECS seconds (speaker byte offsets mark the connected span), A hangs up.
# dial_a <name>: A calls B with a voice call. Notes the speaker's position.
dial_a() {
  speaker_bytes A >"$OUT/call/$1.start"
  date +%s.%N >"$OUT/call/$1.at"
  # shellcheck disable=SC2086 # "x y"
  click A ${CALL_BUTTON[voice]}
  log "A: dialed ($1)"
}

# ends_with <name> <seconds> <phrase…>: a picture of A twice a second until its call screen has
# closed; the phrase must be on one of the last ones, which show why nobody answered.
ends_with() {
  local name="$1" end=$((SECONDS + $2)) dir="$OUT/call/$1" i=0 f
  shift 2
  mkdir -p "$dir"
  while ((SECONDS < end)); do
    snap A "$dir/$(printf %04d "$i").png" 2>/dev/null || true
    i=$((i + 1))
    if ((i % 6 == 0)) && wait_gone A 1 "End call"; then break; fi
    sleep 0.4
  done
  for _ in 1 2; do
    snap A "$dir/$(printf %04d "$i").png" 2>/dev/null || true
    i=$((i + 1))
    sleep 0.5
  done
  speaker_bytes A >"$OUT/call/$name.end"
  # The reason leaves by itself, and the chat is back.
  if wait_gone A 8 Back && wait_gone A 2 "End call"; then result "CLOSED_$name" yes; else result "CLOSED_$name" no; fi
  for f in $(printf '%s\n' "$dir"/*.png | tail -n 24); do
    if ocr_find "$f" any "$@" >/dev/null; then
      cp "$f" "$OUT/shots/A-21-$name.png"
      result "ENDED_$name" yes
      log "A: the call screen said \"$*\" ($name)"
      return 0
    fi
  done
  result "ENDED_$name" no
  log "A: \"$*\" not read ($name) — see call/$name/"
}

unanswered_drive() {
  local xy
  dial_a declined
  xy="$(wait_text B 40 any Decline)" || fail "B: no incoming call"
  if wait_text A 10 any Ringing >/dev/null; then result SAID_RINGING yes; else result SAID_RINGING no; fi
  shot A 20-rings
  sleep 6
  # shellcheck disable=SC2086 # "x y"
  click B $xy
  log "B: clicked Decline"
  ends_with declined 12 declined
  sleep 2
  dial_a no_answer
  ends_with no_answer 75 "no answer"
  sleep 2
  stop_pid app-B
  sleep 3
  dial_a unreachable
  if wait_text A 10 any Connecting >/dev/null; then result SAID_CONNECTING yes; else result SAID_CONNECTING no; fi
  shot A 20-connecting
  ends_with unreachable 75 "reached right now"
  told_later
}

# The caller closes the app too, then the person called opens theirs: the call is there as missed.
told_later() {
  local i
  for i in $(seq 1 20); do
    grep -aq "missed call told" "$OUT/app-A.log" && break
    sleep 0.5
  done
  stop_pid app-A
  cp "$OUT/app-B.log" "$OUT/app-B-before.log"
  start_app B
  find_window B
  fill_field B Password "${PASS[B]}" "the app password"
  key B Return
  if wait_text B 40 any "Missed voice call" >/dev/null; then result TOLD_shown yes; else result TOLD_shown no; fi
  sleep 5
  shot B 25-missed-while-away
  # An older app at B takes the note without a word.
  if [[ "$(grep -ac "missed while away: new=true" "$OUT/app-B.log")" == 1 ]]; then result TOLD_once yes; else result TOLD_once no; fi
}

# hears <side> <name>: the side's speaker plays the other side's tone in the next 4 seconds.
hears() {
  local side="$1" other=B from to seg="$OUT/call/$2.raw" stats
  [[ "$side" == A ]] || other=A
  from="$(speaker_bytes "$side")"
  sleep 4
  to="$(speaker_bytes "$side")"
  tail -c +"$((from + 1))" "$OUT/audio/$side/speaker.raw" 2>/dev/null | head -c "$(((to - from) / 2 * 2))" >"$seg" || true
  stats="$(tone_share "$seg" "${TONE_HZ[$other]}")"
  log "audio: $side hears $other ($2) — $stats"
  awk -v l="$stats" 'BEGIN { split(l, a, /[ =]/); exit !(a[4] >= 2 && a[6] >= 0.02 && a[10] >= 0.5) }' &&
    result "HEARD_$2" yes || result "HEARD_$2" no
}

# A calls without a sound device. The call must hold, A's screen must say what is missing, and the
# sound must start with the device, each time.
nosound_drive() {
  local xy side
  audio_down A
  sleep 2
  dial_a nosound
  xy="$(wait_text B 40 any Accept)" || fail "B: no incoming call"
  # Longer than a call waits for its first device.
  sleep 6
  shot A 20-rings-without-sound
  if wait_text A 6 any Ringing >/dev/null; then result HELD_ringing yes; else result HELD_ringing no; fi
  # shellcheck disable=SC2086 # "x y"
  click B $xy
  for side in A B; do
    if wait_text "$side" 15 any "Voice call" >/dev/null; then result "CALL_CONNECTED_$side" yes; else
      result "CALL_CONNECTED_$side" no
      shot "$side" 21-not-connected
      fail "$side: not connected without a sound device at A"
    fi
  done
  if wait_text A 8 any "No working speaker found" >/dev/null; then result SAID_missing yes; else result SAID_missing no; fi
  shot A 21-without-sound
  shot B 21-without-sound
  audio_up A
  if wait_gone A 12 "No working"; then result GONE_connected yes; else result GONE_connected no; fi
  hears A A_connected
  hears B B_connected
  shot A 22-device-connected
  audio_down A
  if wait_text A 12 any "No working speaker found" >/dev/null; then result SAID_taken_away yes; else result SAID_taken_away no; fi
  shot A 23-device-taken-away
  audio_up A
  if wait_gone A 12 "No working"; then result GONE_again yes; else result GONE_again no; fi
  hears A A_again
  hears B B_again
  wake_call A
  xy="$(wait_text A 5 any End call)" || fail "A: no End call button"
  # shellcheck disable=SC2086 # "x y"
  click A $xy
  if wait_gone A 10 End call && wait_gone B 30 End call; then result HUNG_UP yes; else result HUNG_UP no; fi
  sleep 1
  shot A 24-after-hangup
  shot B 24-after-hangup
}

call_drive() {
  local item xy png side other t0 left shown
  if [[ "$CALL" == unanswered ]]; then
    unanswered_drive
    return
  fi
  if [[ "$CALL" == nosound ]]; then
    nosound_drive
    return
  fi
  if [[ "$CALL" == video ]]; then item="Video call"; else item="Voice call"; fi
  shot A 11-before-call
  # shellcheck disable=SC2086 # "x y"
  if [[ "$CALL" == video ]]; then click A ${CALL_BUTTON[video]}; else click A ${CALL_BUTTON[voice]}; fi
  log "A: clicked the button for a \"$item\""
  result CALL_DIALED "$(date +%T)"
  wait_text A 15 any Ringing >/dev/null || log "A: no \"Ringing\" read on A's call screen"
  shot A 12-calling
  # B rings once the call's path is up (a bridge: B polls the coord's pending list every 3 s).
  # Its screen is kept every 5 s until Accept is read.
  xy=""
  for i in $(seq 1 12); do
    xy="$(wait_text B 5 any Accept)" && break
    xy=""
    cp "$OUT/run/ocr-B.png" "$OUT/shots/B-12-waiting-$((i * 5))s.png" 2>/dev/null || true
  done
  [[ -n "$xy" ]] || { shot B 12-no-incoming-call; fail "B: no incoming call (Accept) within 60 s"; }
  shot B 12-incoming
  # shellcheck disable=SC2086 # "x y"
  click B $xy
  log "B: clicked Accept at $xy"
  for side in B A; do
    shown=no
    for _ in 1 2 3 4 5; do
      wake_call "$side"
      wait_text "$side" 8 any "$item" >/dev/null && { shown=yes; break; }
    done
    if [[ "$shown" == yes ]]; then
      result "CALL_CONNECTED_$side" yes
      log "$side: the call screen shows \"$item\" — connected"
    else
      result "CALL_CONNECTED_$side" no
      shot "$side" 13-not-connected
      fail "$side: the call screen does not show \"$item\" within 45 s"
    fi
  done
  for side in A B; do speaker_bytes "$side" >"$OUT/call/speaker-$side.start"; done
  t0=$SECONDS
  result CALL_CONNECTED_AT "$(date +%T)"
  shot A 13-connected
  shot B 13-connected
  devices_listing "during the $CALL call (private PipeWire runtime dirs only in /run/user)"
  if [[ "$CALL" == video ]]; then
    # The callee of a video call starts with its camera off: B turns it on, as a person would.
    camera_on B
    for side in A B; do
      for _ in $(seq 1 30); do
        grep -q 'first_remote_frame' "$OUT/app-$side.log" && break
        sleep 0.5
      done
    done
    sleep 2
    video_check A B
    video_check B A
  fi
  [[ "$CALL" != switch ]] || camera_switches
  sleep 2
  bridge_snapshot during-call
  shot A 14-in-call
  shot B 14-in-call
  left=$((CALL_SECS - (SECONDS - t0)))
  ((left <= 0)) || sleep "$left"
  for side in A B; do speaker_bytes "$side" >"$OUT/call/speaker-$side.end"; done
  bridge_snapshot before-hangup
  shot A 15-before-hangup
  shot B 15-before-hangup
  wake_call A
  xy="$(wait_text A 5 any End call)" || fail "A: no End call button"
  # shellcheck disable=SC2086 # "x y"
  click A $xy
  log "A: clicked End call at $xy after $((SECONDS - t0)) s connected"
  for side in A B; do
    if wait_gone "$side" 30 End call; then
      log "$side: the call screen has closed"
    else
      log "$side: still shows End call 30 s after the hangup"
      result "CALL_HANGUP_$side" "screen still open"
    fi
  done
  shot A 16-after-hangup
  shot B 16-after-hangup
}

# tone_share <raw> <Hz…>: S16LE mono 48 kHz → "samples=… seconds=… rms=… zero_crossing_hz=…
# share_<Hz>=…": per 20 ms block (a whole number of cycles of each tone used here), a Goertzel
# filter gives each tone's energy; share = that energy / all energy of the recording.
tone_share() {
  local raw="$1"
  shift
  od -An -v -td2 -w2 "$raw" | awk -v F="$*" '
    BEGIN { fs = 48000; N = 960; nf = split(F, f, " "); pi = atan2(0, -1)
            for (i = 1; i <= nf; i++) c[i] = 2 * cos(2 * pi * f[i] / fs) }
    {
      x = $1 / 32768; tot += x * x; n++
      if (n > 1 && p < 0 && x >= 0) zc++
      p = x
      for (i = 1; i <= nf; i++) { s = x + c[i] * s1[i] - s2[i]; s2[i] = s1[i]; s1[i] = s }
      if (++k == N) {
        for (i = 1; i <= nf; i++) {
          e[i] += 2 * (s1[i] * s1[i] + s2[i] * s2[i] - c[i] * s1[i] * s2[i]) / N
          s1[i] = 0; s2[i] = 0
        }
        k = 0
      }
    }
    END {
      printf "samples=%d seconds=%.2f rms=%.4f zero_crossing_hz=%.1f", n, n / fs, (n ? sqrt(tot / n) : 0), (n ? zc / (n / fs) : 0)
      for (i = 1; i <= nf; i++) printf " share_%d=%.3f", f[i], (tot > 0 ? e[i] / tot : 0)
      printf "\n"
    }'
}

# audio_evidence: what each virtual speaker played while the call was connected. speaker-<side>.start
# and .end are the unbuffered file sizes taken when both call screens showed the connected call
# and again just before hangup. The first second of that span is skipped (jitter-buffer fill).
# Each side must hear the OTHER side's tone: at least 5 s, rms >= 0.02, that tone >= 50% of the
# energy, zero crossings within 10% of its frequency.
audio_evidence() {
  local side other from to seg stats verdict share zc rms secs
  : >"$OUT/call/audio-analysis.txt"
  for side in A B; do
    if [[ "$side" == A ]]; then other=B; else other=A; fi
    from="$(cat "$OUT/call/speaker-$side.start" 2>/dev/null)" || from=""
    to="$(cat "$OUT/call/speaker-$side.end" 2>/dev/null)" || to=""
    if [[ -z "$from" || -z "$to" ]]; then
      result "AUDIO_${side}_OK" no
      result "AUDIO_$side" "no — the call never ran connected"
      continue
    fi
    from=$((from + 96000)) # skip the first second (jitter buffer fill)
    seg="$OUT/call/$side-heard.raw"
    : >"$seg"
    # head stops tail early (SIGPIPE): not an error.
    if ((to > from)); then tail -c +"$((from + 1))" "$OUT/audio/$side/speaker.raw" | head -c "$((to - from))" >"$seg" || true; fi
    sox -q -t raw -r 48000 -e signed -b 16 -c 1 "$seg" "$OUT/call/$side-heard.wav" 2>/dev/null || true
    stats="$(tone_share "$seg" "${TONE_HZ[$other]}" "${TONE_HZ[$side]}")"
    secs="$(sed -n 's/.*seconds=\([0-9.]*\).*/\1/p' <<<"$stats")"
    rms="$(sed -n 's/.*rms=\([0-9.]*\).*/\1/p' <<<"$stats")"
    zc="$(sed -n 's/.*zero_crossing_hz=\([0-9.]*\).*/\1/p' <<<"$stats")"
    share="$(sed -n "s/.*share_${TONE_HZ[$other]}=\([0-9.]*\).*/\1/p" <<<"$stats")"
    if awk -v s="${secs:-0}" -v r="${rms:-0}" -v z="${zc:-0}" -v h="${share:-0}" -v f="${TONE_HZ[$other]}" \
      'BEGIN { exit !(s >= 5 && r >= 0.02 && h >= 0.5 && z >= f * 0.9 && z <= f * 1.1) }'; then
      verdict=yes
    else
      verdict=no
    fi
    {
      echo "## $side's speaker while the call was connected — must carry $other's ${TONE_HZ[$other]} Hz tone ($side's own microphone: ${TONE_HZ[$side]} Hz)"
      echo "bytes $from..$to of audio/$side/speaker.raw (S16LE mono 48 kHz) → call/$side-heard.raw / .wav"
      echo "$stats"
      echo "sox stat (whole span):"
      sox -t raw -r 48000 -e signed -b 16 -c 1 "$seg" -n stat 2>&1 | sed 's/^/  /'
      echo "verdict: $verdict (>= 5 s, rms >= 0.02, ${TONE_HZ[$other]} Hz share >= 0.5, zero crossings within 10% of ${TONE_HZ[$other]} Hz)"
      echo
    } >>"$OUT/call/audio-analysis.txt"
    result "AUDIO_${side}_OK" "$verdict"
    result "AUDIO_$side" "$verdict — ${share:-?} of the energy is ${TONE_HZ[$other]} Hz, rms ${rms:-?}, zero crossings ${zc:-?} Hz, ${secs:-0} s"
    log "audio: $side heard $other — $stats — $verdict"
  done
}

# path_evidence: which path the call took, from both app logs and the dev coord's log.
path_evidence() {
  local a="$OUT/app-A.log" b="$OUT/app-B.log" c="$OUT/server/coord-log-this-run.txt" path detail
  {
    for side in A B; do
      echo "## app $side — call path lines (bridge, WAN lookup, LAN dial, mDNS, call media)"
      grep -E '\[bridge\]|wan call|wan public TCP|mdns discovered|\[connect\] dial |inbound TCP|\[call_audio\]|\[call_video\]|\[call_media\]|\[call\]' \
        "$OUT/app-$side.log" | cut -c1-260 | sed 's/^/  /' || echo "  (none)"
    done
    echo "## dev coord — bridge lines of this run"
    grep -E 'bridge (requested|paired|closed|connect rejected|relay)' "$c" 2>/dev/null | cut -c1-300 | sed 's/^/  /' || echo "  (none)"
  } >"$OUT/call/path.txt"
  if grep -q 'wss connected dial=127.0.0.1:18865' "$a" && grep -q 'wss connected dial=127.0.0.1:18865' "$b" &&
    grep -q 'bridge paired' "$c" 2>/dev/null; then
    path="coord bridge"
    detail="both apps opened ws://127.0.0.1:18865/v1/bridge/connect and the dev coord paired them ($(grep -c 'bridge paired' "$c") pairing(s))"
  elif grep -qE 'mdns discovered|\[connect\] dial |inbound TCP' "$a" "$b"; then
    path="LAN direct"
    detail="mDNS / direct TCP between the apps"
  else
    path="unknown"
    detail="no bridge pairing and no LAN dial in the logs"
  fi
  result CALL_PATH "$path — $detail"
  log "call path: $path — $detail"
}

# bridge_bytes <pid A> <pid B>: the app ends of the bridge WebSockets just before the hangup.
bridge_bytes() {
  local f="$OUT/call/bridge-sockets-before-hangup.txt" pa="$1" pb="$2" line
  line="$(awk -v pa="$pa" -v pb="$pb" '
    /^#/ { next }
    /^[^ \t]/ { who = ""; if ($0 ~ ("pid=" pa ",") && $5 ~ /:18865$/) who = "A"; else if ($0 ~ ("pid=" pb ",") && $5 ~ /:18865$/) who = "B"; next }
    who != "" {
      s = 0; r = 0
      if (match($0, /bytes_sent:[0-9]+/)) s = substr($0, RSTART + 11, RLENGTH - 11)
      if (match($0, /bytes_received:[0-9]+/)) r = substr($0, RSTART + 15, RLENGTH - 15)
      sent[who] += s; recv[who] += r; who = ""
    }
    END { printf "A sent %d / received %d; B sent %d / received %d (app ends of their sockets to the dev coord :18865)", sent["A"], recv["A"], sent["B"], recv["B"] }
  ' "$f" 2>/dev/null)"
  result BRIDGE_BYTES "${line:-not measured}"
}

# call_evidence <pid A> <pid B> (the apps have stopped: their pid files are gone).
call_evidence() {
  [[ -n "$CALL" ]] || return 0
  if [[ "$CALL" == unanswered ]]; then
    local one ok=yes
    for one in ENDED_declined ENDED_no_answer ENDED_unreachable CLOSED_declined CLOSED_no_answer CLOSED_unreachable SAID_RINGING SAID_CONNECTING TOLD_shown TOLD_once; do
      log "$one: $(result_get "$one")"
      # An older app at B never says that it rings.
      [[ "$one" == SAID_RINGING && -n "${PROOF_APP_B_BIN:-}" ]] && continue
      # Nor does one know the note about a call that it missed.
      [[ "$one" == TOLD_* && -n "${PROOF_APP_B_BIN:-}" ]] && continue
      [[ "$(result_get "$one")" == yes ]] || ok=no
    done
    result CALL_OK "$ok"
    return 0
  fi
  if [[ "$CALL" == nosound ]]; then
    local one ok=yes
    for one in HELD_ringing CALL_CONNECTED_A CALL_CONNECTED_B SAID_missing GONE_connected HEARD_A_connected HEARD_B_connected \
      SAID_taken_away GONE_again HEARD_A_again HEARD_B_again HUNG_UP; do
      log "$one: $(result_get "$one")"
      [[ "$(result_get "$one")" == yes ]] || ok=no
    done
    result CALL_OK "$ok"
    return 0
  fi
  path_evidence
  audio_evidence
  bridge_bytes "$1" "$2"
  local ok=yes side
  for side in A B; do
    [[ "$(result_get "CALL_CONNECTED_$side")" == yes ]] || ok=no
    [[ "$(result_get "AUDIO_${side}_OK")" == yes ]] || ok=no
    if [[ "$CALL" == video ]]; then [[ "$(result_get "VIDEO_${side}_OK")" == yes ]] || ok=no; fi
    if [[ "$CALL" == switch ]]; then [[ "$(result_get CAMERA_SWITCHES)" == yes ]] || ok=no; fi
  done
  result CALL_OK "$ok"
  log "call ($CALL): connected A $(result_get CALL_CONNECTED_A) B $(result_get CALL_CONNECTED_B); audio A $(result_get AUDIO_A_OK) B $(result_get AUDIO_B_OK)$([[ "$CALL" == video ]] && echo "; video A $(result_get VIDEO_A_OK) B $(result_get VIDEO_B_OK)") — $ok"
}

inner_main() {
  OUT="$PROOF_OUT"
  APP_BIN="$PROOF_APP_BIN"
  RUN_ID="$PROOF_RUN_ID"
  RUN_START="$PROOF_RUN_START"
  CALL="${PROOF_CALL:-}"
  # The marker in the apps' environments: unique to this run, not just to its start second.
  RUN_MARK="$RUN_ID-$(od -An -N6 -tx1 /dev/urandom | tr -d ' \n')"
  local mode="$PROOF_MODE" n off_d=0 off_c=0 rc=0 pa pb
  if [[ -n "$CALL" && "$mode" != netns ]]; then
    echo "dev-two-window-proof: --call runs only in the namespace" >&2
    exit 1
  fi
  export CARGO_NET_OFFLINE=true
  trap inner_cleanup EXIT
  trap 'exit 130' INT
  trap 'exit 143' TERM
  : >"$OUT/run/result.env"
  {
    echo "# network namespace of the driver's inner part (mode $mode)"
    echo "netns: $(readlink /proc/self/ns/net)"
    echo "pidns: $(readlink /proc/self/ns/pid)"
    echo "## ip -o addr"
    ip -o addr 2>&1 || true
    echo "## ip route show table all"
    ip route show table all 2>&1 || true
    echo "## ip -6 route show table all"
    ip -6 route show table all 2>&1 || true
    if [[ "$mode" == netns ]]; then
      echo "## ls -A /run/user/$UID in the namespace (a fresh tmpfs: the session bus, Wayland, PulseAudio … are hidden)"
      ls -A "/run/user/$UID" 2>&1 || true
      echo "## (end of listing)"
    fi
  } >"$OUT/net/netns.txt"
  log "inner part: $(readlink /proc/self/ns/net), interfaces: $(ip -o link 2>/dev/null | awk -F': ' '{print $2}' | paste -sd' ' -)"
  devices_listing "at the start of the inner part"
  log "/dev here: $(ls /dev | paste -sd' ' -); /run/user/$UID: $(ls -A "/run/user/$UID" 2>/dev/null | paste -sd' ' -)"
  if [[ "$mode" == netns ]]; then
    local mesa_egl
    for mesa_egl in /usr/share/glvnd/egl_vendor.d/50_mesa.json /etc/glvnd/egl_vendor.d/50_mesa.json ""; do
      [[ -z "$mesa_egl" || -s "$mesa_egl" ]] && break
    done
    if [[ -n "$mesa_egl" ]]; then
      GL_ENV=(__EGL_VENDOR_LIBRARY_FILENAMES="$mesa_egl" __GLX_VENDOR_LIBRARY_NAME=mesa)
      log "no GPU node here: Xvfb and the apps render with Mesa only (${GL_ENV[*]})"
    else
      log "note: no Mesa EGL vendor file found — Xvfb / the apps use libglvnd's default vendors"
    fi
  fi

  [[ -s "$DEV_LOG_DIR/delivery.log" ]] && off_d="$(stat -c %s "$DEV_LOG_DIR/delivery.log")"
  [[ -s "$DEV_LOG_DIR/coord.log" ]] && off_c="$(stat -c %s "$DEV_LOG_DIR/coord.log")"
  ensure_dev_servers "$mode"
  "$ROOT/scripts/dev-servers.sh" status >"$OUT/server/dev-servers-status-run.txt" 2>&1 ||
    die "dev servers are not running — see $OUT/server/dev-servers-status-run.txt"
  log "dev servers: $(grep -E '^(coord|delivery) ' "$OUT/server/dev-servers-status-run.txt" | tr -s ' ' | paste -sd'; ' -)"

  n="$(free_display 141)" || die "no free X display number"
  start_display A "$n"
  n="$(free_display "$((n + 1))")" || die "no free X display number"
  start_display B "$n"

  # The ss poll and the device watch run from before the apps start, in both modes.
  if [[ "$mode" == netns ]]; then
    start_poller all
    start_devwatch all
  else
    start_poller apps
    start_devwatch apps
  fi
  if [[ -n "$CALL" ]]; then
    audio_up A
    audio_up B
  fi
  PASS[A]="proof-$RUN_ID-A"
  PASS[B]="proof-$RUN_ID-B"
  start_app A
  start_app B
  pa="$(pid_of app-A)"
  pb="$(pid_of app-B)"
  find_window A
  find_window B
  sleep 2
  env_lines

  local token
  token="$(printf '%d%d%d%d' $((RANDOM % 8 + 2)) $((RANDOM % 8 + 2)) $((RANDOM % 8 + 2)) $((RANDOM % 8 + 2)))"
  MSG_AB="Hello B, this is A. Proof $token"
  MSG_BA="Reply from B with number $token"
  result MSG_AB "$MSG_AB"
  result MSG_BA "$MSG_BA"
  export MSG_AB MSG_BA

  if [[ "$(result_get ENV_LOCAL)" == yes ]]; then
    log "driving both windows"
    # Not `(drive) || rc=$?`: bash ignores set -e inside anything on the left of || .
    set +e
    (drive)
    rc=$?
    set -e
    if ((rc == 0)); then
      log "drive finished"
    else
      log "drive stopped (status $rc)"
      for n in A B; do app_alive "$n" && shot "$n" 99-at-failure; done
    fi
  else
    rc=3
    log "FAIL: an app did not start with profile=development and only $DEV_COORD_URL / $DEV_DELIVERY_URL — both are stopped before any identity exists (env-lines.txt)"
    echo "an app's env is not development with only the local coord / delivery URLs (env-lines.txt) — not driven" >"$OUT/run/fail-reason"
  fi

  # Evidence, then stop in order: apps (and what they spawned), poller, displays, servers.
  for n in A B; do
    grep -aE "transcript append inbound|patched outgoing" "$OUT/app-$n.log" >"$OUT/data/$n-message-log.txt" 2>/dev/null || true
  done
  {
    echo "# processes in this run (mode $mode) just before the stop"
    if [[ "$mode" == netns ]]; then ps -eo pid,ppid,sid,args 2>/dev/null | cut -c1-200; else
      echo "    PID    PPID     SID COMMAND"
      for n in $(printf '%s\n' "$pa" "$pb" $(app_family | awk '{ print $1 }') "$(pid_of xvfb-A)" "$(pid_of xvfb-B)" | sort -nu); do
        ps -o pid=,ppid=,sid=,args= -p "$n" 2>/dev/null | cut -c1-200
      done
    fi
  } >"$OUT/run/processes.txt"
  stop_everything
  analyze_connections "$pa" "$pb" "$mode"
  devices_verdict
  server_evidence "$off_d" "$off_c"
  call_evidence "$pa" "$pb"
  stop_servers
  [[ "$(result_get MESSAGE_ARRIVED)" == yes ]] || result MESSAGE_ARRIVED no
  [[ "$(result_get MESSAGE_SHOWN)" != - ]] || result MESSAGE_SHOWN no
  [[ "$(result_get REPLY_ARRIVED)" != - ]] || result REPLY_ARRIVED no
  [[ "$(result_get REPLY_SHOWN)" != - ]] || result REPLY_SHOWN no
  exit "$rc"
}

if ((INNER)); then
  inner_main
else
  outer_main
fi
