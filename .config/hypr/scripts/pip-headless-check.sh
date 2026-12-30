#!/usr/bin/env bash
# pip-headless-check.sh [config-dir]: press the picture-in-picture chord (Super+Shift+P) on a
# floating, maximized stand-in window in a throwaway Hyprland that shows on no screen, then switch
# workspace with Super+2, and print `hyprctl clients` for the window before and after. After the
# chord and again after the switch, the stand-in asks X11 for the full screen, as World of Warcraft
# does each time it gains focus. Exit 0 when it stays pinned 640x360 in the top-right corner
# throughout. The stand-in is an X11 window with the game's class and title, so the config's
# window rules apply to it as to the game; a Wayland one cannot send that request (ar-12071).
#
# Hyprland 0.57 needs a DRM node (aquamarine builds its allocator on one), and nesting fails on
# weston 16 and cage 0.3 (both offer xdg_wm_base 5, its Wayland backend asks for 6). So it runs on
# a GPU with no display connected (PIP_DRM_CARD, else the first such card), through libseat's noop
# backend, inside bwrap with /dev/input an empty tmpfs: it reads no key or mouse of the desktop,
# draws on a headless output only, and has its own XDG_RUNTIME_DIR, so hyprctl here never reaches
# the desktop's session. It loads only look-and-feel, rules and keybindings from config-dir
# (default: the checkout this script is in), never autostart. Each bind's action is recorded as it is made, so
# `hyprctl eval` runs the exact closure the chord runs; a real key press is not driven.
# Needs Hyprland with XWayland, bwrap, kitty (the stand-in), xdotool and jq.
set -euo pipefail

# Default: the config this script sits in, so a worktree's copy tests the worktree's binds.
conf=$(cd "${1:-$(dirname "$0")/..}" && pwd)
[[ -f $conf/conf/keybindings.lua ]] || { echo "pip-headless-check: no conf/keybindings.lua under $conf" >&2; exit 2; }
for bin in Hyprland hyprctl bwrap kitty xdotool jq; do
  command -v "$bin" >/dev/null || { echo "pip-headless-check: $bin not on PATH" >&2; exit 2; }
done

# A card with any connector "connected" drives a screen of the desktop: never use it.
dark_card() {
  local c
  for c in /sys/class/drm/card[0-9]*; do
    [[ $c == *-* ]] && continue
    grep -qx connected "$c"-*/status 2>/dev/null || { echo "/dev/dri/${c##*/}"; return 0; }
  done
  return 1
}
card=${PIP_DRM_CARD:-$(dark_card)} || { echo "pip-headless-check: every GPU drives a display; set PIP_DRM_CARD to one that does not" >&2; exit 2; }
c=/sys/class/drm/${card##*/}
[[ -e $c ]] || { echo "pip-headless-check: no such card: $card" >&2; exit 2; }
if grep -qx connected "$c"-*/status 2>/dev/null; then
  echo "pip-headless-check: $card drives a display; refusing" >&2; exit 2
fi

run=$(mktemp -d "${TMPDIR:-/tmp}/pip-check.XXXXXX")
mkdir -m 700 "$run/rt" "$run/cfg"
hypr_pid='' inner_pid='' kitty_pid=''
# shellcheck disable=SC2329 # run by the EXIT trap
cleanup() {
  local pid
  # Killing bwrap leaves the Hyprland inside running, so it is killed by its own pid first.
  [[ -n $inner_pid ]] && kill "$inner_pid" 2>/dev/null || true
  for pid in "$kitty_pid" "$hypr_pid"; do
    [[ -n $pid ]] && { kill "$pid" 2>/dev/null; wait "$pid" 2>/dev/null; } || true
  done
  rm -rf "$run"
}
trap cleanup EXIT

ln -s "$conf/conf" "$run/cfg/conf"
cat >"$run/cfg/hyprland.lua" <<'EOF'
BOUND = {}
local bind = hl.bind
hl.bind = function(keys, action, opts)
    BOUND[keys] = action
    return bind(keys, action, opts)
end
-- PRESS(keys): run the action bound to keys as a key press would.
function PRESS(keys)
    local a = assert(BOUND[keys], "nothing bound to " .. keys)
    if type(a) == "function" then a() else hl.dispatch(a) end
    return "pressed " .. keys
end
require("conf.look-and-feel")
require("conf.rules")
require("conf.keybindings")
-- XWayland's socket dir is a private tmpfs (the shared one is root's, which reads as foreign
-- inside the sandbox), so clients outside reach the display through its abstract socket.
hl.config({ animations = { enabled = false }, xwayland = { create_abstract_socket = true } })
EOF

export XDG_RUNTIME_DIR=$run/rt
unset WAYLAND_DISPLAY DISPLAY HYPRLAND_INSTANCE_SIGNATURE
LIBSEAT_BACKEND=noop AQ_DRM_DEVICES=$card \
  HYPRLAND_NO_SD_NOTIFY=1 HYPRLAND_NO_SD_VARS=1 HYPRLAND_NO_CRASHREPORTER=1 \
  bwrap --die-with-parent --dev-bind / / --tmpfs /dev/input --tmpfs /tmp/.X11-unix Hyprland -c "$run/cfg/hyprland.lua" >"$run/hyprland.log" 2>&1 &
hypr_pid=$!

# A started Hyprland or a mapped window sends no event this script can wait on before its
# socket exists, so poll: one cadence, bounded at POLL_TRIES.
POLL_S=0.2 POLL_TRIES=50
until_ok() {
  local i
  for ((i = 0; i < POLL_TRIES; i++)); do
    "$@" >/dev/null 2>&1 && return 0
    kill -0 "$hypr_pid" 2>/dev/null || { echo "pip-headless-check: Hyprland exited" >&2; tail -n 20 "$run/hyprland.log" >&2; exit 1; }
    sleep "$POLL_S"
  done
  echo "pip-headless-check: timed out on: $*" >&2; tail -n 20 "$run/hyprland.log" >&2; exit 1
}
hc() { hyprctl --instance 0 "$@"; }

until_ok hc version
inner_pid=$(hc -j instances | jq -r '.[0].pid')
errors=$(hc configerrors)
inputs=$(hc -j devices | jq '(.keyboards | length) + (.mice | length)')
((inputs == 0)) || { echo "pip-headless-check: the instance sees $inputs input devices; stopping" >&2; exit 1; }
hc output create headless PIP-1 >/dev/null
until_ok sh -c 'hyprctl --instance 0 -j monitors | jq -e "length > 0"'

# Hyprland sets DISPLAY in its own environment once its XWayland is up; eval writes it out.
until_ok sh -c "hyprctl --instance 0 eval 'local f = assert(io.open(\"$run/display\", \"w\")); f:write(assert(os.getenv(\"DISPLAY\"))); f:close()' | grep -qx ok"
export DISPLAY
DISPLAY=$(<"$run/display")

# The stand-in has the game's class and title under XWayland, as WoW has under Proton.
CLASS=steam_app_0 TITLE='World of Warcraft'
kitty --class "$CLASS" --title "$TITLE" -o linux_display_server=x11 sh -c 'sleep 600' >"$run/kitty.log" 2>&1 &
kitty_pid=$!
until_ok sh -c "hyprctl --instance 0 -j clients | jq -e 'any(.[]; .class == \"$CLASS\" and .xwayland)'"
until_ok xdotool search --classname "^$CLASS\$"
xid=$(xdotool search --classname "^$CLASS\$")
xid=${xid%%$'\n'*}

client() { hc -j clients | jq -c --arg c "$CLASS" '.[] | select(.class == $c) | {floating, fullscreen, pinned, at, size, workspace: .workspace.id}'; }
ev() { hc eval "$1" >/dev/null; }
# ask_full N: the stand-in asks for the whole screen at 0,0 with an X11 configure request, as the
# game does on focus. xdotool cannot wait for a request Hyprland refuses, so a title change sent
# after it marks the end: Hyprland reads X events in order, so once it shows the new title it has
# answered the request.
ask_full() {
  xdotool windowmove "$xid" 0 0 windowsize "$xid" 1920 1080 set_window --name "$TITLE $1" "$xid"
  until_ok sh -c "hyprctl --instance 0 -j clients | jq -e 'any(.[]; .title == \"$TITLE $1\")'"
}

# Put the stand-in in World of Warcraft's state: floating and maximized (fullscreen 1).
ev 'hl.dispatch(hl.dsp.window.float({ action = "enable" }))'
ev 'hl.dispatch(hl.dsp.window.fullscreen_state({ internal = 1, client = 0 }))'
echo "config errors: ${errors:-none}"
echo "stand-in:      $(client)"
# Control: Hyprland refuses a bare pin on a maximized window, as it did on the game.
ev 'hl.dispatch(hl.dsp.window.pin({ action = "enable" }))'
control=$(client)
echo "bare pin:      $control"
ev 'PRESS("SUPER + SHIFT + P")'
before=$(client)
echo "after chord:   $before"
ask_full 1
before_ask=$(client)
echo "after request: $before_ask"
ws_before=$(hc -j activeworkspace | jq '.id')
ev 'PRESS("SUPER + 2")'
after=$(client)
ws_after=$(hc -j activeworkspace | jq '.id')
echo "workspace:     $ws_before -> $ws_after"
echo "after switch:  $after"
ask_full 2
after_ask=$(client)
echo "after request: $after_ask"

# hyprctl reports at and size in layout units, the monitor in pixels: divide by its scale.
mon=$(hc -j monitors | jq -c '.[0] | {x, y, scale, width: (.width / .scale), height: (.height / .scale)}')
echo "monitor:       $mon"
# Each check prints its name when it fails. A corner gap is 0 to 50 layout units from the
# right and top edges, so a window pushed off screen fails too.
fails=$(printf '{"control":%s,"before":%s,"before_ask":%s,"after":%s,"after_ask":%s,"mon":%s,"ws":[%s,%s]}' \
  "$control" "$before" "$before_ask" "$after" "$after_ask" "$mon" "$ws_before" "$ws_after" | jq -r '
  def corner(c): (.mon.x + .mon.width - c.at[0] - c.size[0]) as $r | (c.at[1] - .mon.y) as $t
    | c.pinned and c.floating and c.fullscreen == 0 and c.size == [640, 360]
      and $r >= 0 and $r <= 50 and $t >= 0 and $t <= 50;
  [ (if .control.pinned == false and .control.fullscreen == 1 then empty else "control: the stand-in is not in the game state" end),
    (if .ws[0] != .ws[1] and .ws[1] == 2 then empty else "the workspace did not switch to 2" end),
    (if .after.workspace == .ws[1] then empty else "the window did not follow the switch" end),
    (if corner(.before) then empty else "not pinned in the corner after the chord" end),
    (if corner(.before_ask) then empty else "resized by its own request after the chord" end),
    (if corner(.after) then empty else "not pinned in the corner after the switch" end),
    (if corner(.after_ask) then empty else "resized by its own request after the switch" end) ] | .[]')
if [[ -z $fails ]]; then echo "PASS: pinned 640x360 in the top-right corner before and after the switch, through its own resize requests"; exit 0; fi
echo "FAIL: $fails"
exit 1
