#!/usr/bin/env bash
# pip-measure.sh <window address>: does X11 hold the size Hyprland shows for a window the pin chord just
# put back? conf/pip.lua starts it for an X11 window, and it appends one JSON line to
# ~/.local/state/hypr/pip-measure.jsonl:
#   time                when it was measured, UTC
#   title               the window's title
#   x11, hyprland       [width, height] on each side; x11 is null when no single X11 window matches
#   agree               whether the two are equal; null without x11
#   workspace_windows   how many windows the workspace holds, this one included
#   fullscreen_toggled  whether the window changed its fullscreen state and changed it back within
#                       PIP_MEASURE_S seconds (60), which is how the human repairs a small picture;
#                       null when the watch was cut short (window closed or pinned again, Hyprland gone)
# The line is written when the watch ends. A window pinned again before it was measured leaves none.
set -euo pipefail

addr=${1:?usage: pip-measure.sh <window address>}
log=${XDG_STATE_HOME:-$HOME/.local/state}/hypr/pip-measure.jsonl
sock=${XDG_RUNTIME_DIR:?}/hypr/${HYPRLAND_INSTANCE_SIGNATURE:?not in a Hyprland session}/.socket2.sock

# Prints "connected" first, so no event after the measurement is missed, then each event as it comes,
# and "over>>" when the watch has run its full length.
exec {events}< <(exec python3 -I -c '
import os, signal, socket, sys
s = socket.socket(socket.AF_UNIX)
s.connect(sys.argv[1])
def over(*_):
    os.write(1, b"over>>\n")
    os._exit(0)
signal.signal(signal.SIGALRM, over)
signal.alarm(int(sys.argv[2]))
print("connected", flush=True)
for line in s.makefile("rb"):
    os.write(1, line)
' "$sock" "${PIP_MEASURE_S:-60}")
reader=$!
trap 'kill "$reader" 2>/dev/null || true' EXIT
read -r _ <&"$events" || { echo "pip-measure: no event socket at $sock" >&2; exit 1; }

# The window as Hyprland has it now; nothing once it is closed.
hypr_client() {
  hyprctl -j clients | jq -c --arg a "$addr" '(map(select(.address == $a)) | first // empty) as $w
    | {title: $w.title, pid: $w.pid, size: $w.size, pinned: $w.pinned, fullscreen: $w.fullscreen,
       n: (map(select(.workspace.id == $w.workspace.id)) | length)}'
}

# Hyprland does not give the X11 id, so match the whole title, then the pid when several share it.
x11_id() { # <title> <pid>
  local re ids id same=()
  # shellcheck disable=SC2001 # & in a ${//} replacement needs bash 5.2
  re=$(sed 's/[][\.*^$+?(){}|]/\\&/g' <<<"$1")
  mapfile -t ids < <(xdotool search --onlyvisible --name "^$re\$" 2>/dev/null)
  if ((${#ids[@]} > 1)); then
    for id in "${ids[@]}"; do
      [[ $(xdotool getwindowpid "$id" 2>/dev/null) == "$2" ]] && same+=("$id")
    done
    ids=("${same[@]}")
  fi
  ((${#ids[@]} == 1)) && echo "${ids[0]}"
}

# The size X11 holds for the window in $now, or null.
find_x11_size() {
  local id geo
  if id=$(x11_id "$(jq -r .title <<<"$now")" "$(jq .pid <<<"$now")") && geo=$(xdotool getwindowgeometry --shell "$id" 2>/dev/null); then
    jq -Rnc '[inputs | capture("^(WIDTH|HEIGHT)=(?<v>.*)") | .v | tonumber]' <<<"$geo"
  else
    echo null
  fi
}

# X11 gets its new size a moment after Hyprland shows it, and Hyprland sends no event for that, so read
# again while the two differ: one cadence, bounded at SETTLE_TRIES. The fault lasts until someone
# repairs it, so a real difference is still there on the last read.
SETTLE_S=0.2 SETTLE_TRIES=5
now='' x11=null
for ((i = 0; i < SETTLE_TRIES; i++)); do
  ((i == 0)) || sleep "$SETTLE_S"
  w=$(hypr_client)
  [[ -n $w && $(jq .pinned <<<"$w") == false ]] || break
  # A repair made this soon is for the watch below to see, not a reading.
  [[ -z $now || $(jq .fullscreen <<<"$w") == "$(jq .fullscreen <<<"$now")" ]] || break
  now=$w
  x11=$(find_x11_size)
  [[ $x11 != "$(jq -c .size <<<"$now")" ]] || break
done
[[ -n $now ]] || exit 0
time=$(date -u +%FT%TZ)

before=$(jq .fullscreen <<<"$now") changed='' toggled=null
while read -r event <&"$events"; do
  [[ $event == 'over>>' ]] && { toggled=false; break; }
  # The fullscreen event names no window, so each of these asks Hyprland about this one.
  [[ $event == @(fullscreen|pin|closewindow)'>>'* ]] || continue
  w=$(hypr_client)
  [[ -n $w && $(jq .pinned <<<"$w") == false ]] || break
  if [[ $(jq .fullscreen <<<"$w") != "$before" ]]; then
    changed=1
  elif [[ -n $changed ]]; then
    toggled=true
    break
  fi
done

mkdir -p "${log%/*}"
# bounded: one window's fields
jq -nc --arg time "$time" --argjson w "$now" --argjson x11 "$x11" --argjson toggled "$toggled" \
  '{time: $time, title: $w.title, x11: $x11, hyprland: $w.size, agree: (if $x11 then $x11 == $w.size else null end),
    workspace_windows: $w.n, fullscreen_toggled: $toggled}' >>"$log"
# Rust or bash: Bash: not agent system (desktop, installer, product or personal tool) | carried by: stays | system: none
