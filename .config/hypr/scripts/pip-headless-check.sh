#!/usr/bin/env bash
# pip-headless-check.sh [config-dir]: how games open and what the picture-in-picture chord
# (Super+Shift+P) does to one, in a throwaway Hyprland that shows on no screen. X11 stand-ins take
# the class and title of the Battle.net launcher and of World of Warcraft, so the config's window
# rules apply to them; WoW's asks to float and to be maximized as it opens, and for the whole
# screen by X11 request whenever told to, as the game does on focus (ar-12071). Exit 0 when:
#   - the game opens as a tab in the launcher's stack, tiled, not maximized
#   - the chord pins the game alone, 640x360 top right, and the launcher keeps its place and size
#   - it stays pinned through its own requests, a config reload and a switch to workspace 2
#   - the chord pressed there with another window focused puts the game back as it was, and goes there
#   - with nothing else open, the chord twice gives the game its full size back, in Hyprland and in X11
#   - each time the game is put back, pip-measure.sh logs one line: both sizes equal, and the trip to
#     fullscreen and back that this check then makes
#
# Hyprland 0.57 needs a DRM node (aquamarine builds its allocator on one), and nesting fails on
# weston 16 and cage 0.3 (both offer xdg_wm_base 5, its Wayland backend asks for 6). So it runs on
# a GPU with no display connected (PIP_DRM_CARD, else the first such card), through libseat's noop
# backend, inside bwrap with /dev/input an empty tmpfs: it reads no key or mouse of the desktop,
# draws on a headless output only, and has its own XDG_RUNTIME_DIR, so hyprctl here never reaches
# the desktop's session. It loads only look-and-feel, rules and keybindings from config-dir
# (default: the checkout this script is in), never autostart. Each bind's action is recorded as it is made, so
# `hyprctl eval` runs the exact closure the chord runs; a real key press is not driven.
# Needs Hyprland with XWayland, bwrap, python-xlib (the stand-ins), xdotool and jq.
set -euo pipefail

# Default: the config this script sits in, so a worktree's copy tests the worktree's binds.
conf=$(cd "${1:-$(dirname "$0")/..}" && pwd)
[[ -f $conf/conf/keybindings.lua ]] || { echo "pip-headless-check: no conf/keybindings.lua under $conf" >&2; exit 2; }
for bin in Hyprland hyprctl bwrap python3 xdotool jq; do
  command -v "$bin" >/dev/null || { echo "pip-headless-check: $bin not on PATH" >&2; exit 2; }
done
python3 -c 'import Xlib' 2>/dev/null || { echo "pip-headless-check: python-xlib is missing" >&2; exit 2; }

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
hypr_pid='' inner_pid='' x11_pids=()
# shellcheck disable=SC2329 # run by the EXIT trap
cleanup() {
  local pid
  # Killing bwrap leaves the Hyprland inside running, so it is killed by its own pid first.
  [[ -n $inner_pid ]] && kill "$inner_pid" 2>/dev/null || true
  for pid in "${x11_pids[@]}" "$hypr_pid"; do
    [[ -n $pid ]] && { kill "$pid" 2>/dev/null; wait "$pid" 2>/dev/null; } || true
  done
  rm -rf "$run"
}
trap cleanup EXIT

ln -s "$conf/conf" "$run/cfg/conf"
# The chord runs its script from ~/.config/hypr, so a home of its own gives it this checkout's copy and a log here.
mkdir -p "$run/home/.config"
ln -s "$conf" "$run/home/.config/hypr"
measured=$run/home/.local/state/hypr/pip-measure.jsonl
# The xdotool that script runs notes each call once it is done, which is how this check knows the sizes are read.
mkdir "$run/bin"
printf '#!/bin/sh\n%q "$@"; rc=$?; echo "$1" >>%q; exit $rc\n' "$(command -v xdotool)" "$run/xdotool.log" >"$run/bin/xdotool"
chmod +x "$run/bin/xdotool"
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
PATH=$run/bin:$PATH HOME=$run/home XDG_STATE_HOME=$run/home/.local/state LIBSEAT_BACKEND=noop AQ_DRM_DEVICES=$card \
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

# x11_window CLASS TITLE [game]: an X11 stand-in; "game" adds what WoW does as it opens, a fixed
# size (Hyprland floats those) and a maximize request.
cat >"$run/x11.py" <<'EOF'
import sys
from Xlib import X, Xatom, Xutil, display
cls, title, game = sys.argv[1], sys.argv[2], "game" in sys.argv[3:]
d = display.Display()
w = d.screen().root.create_window(0, 0, 800, 450, 0, X.CopyFromParent, background_pixel=0x336699, event_mask=X.StructureNotifyMask)
w.set_wm_class(cls, cls)
w.set_wm_name(title)
w.set_wm_hints(flags=Xutil.InputHint | Xutil.StateHint, input=1, initial_state=Xutil.NormalState)
if game:
    w.set_wm_normal_hints(flags=Xutil.PMinSize | Xutil.PMaxSize, min_width=800, min_height=450, max_width=800, max_height=450)
    state = [d.intern_atom("_NET_WM_STATE_MAXIMIZED_" + a) for a in ("VERT", "HORZ")]
    w.change_property(d.intern_atom("_NET_WM_STATE"), Xatom.ATOM, 32, state)
w.map()
while d.next_event().type != X.MapNotify:
    pass
if game:
    from Xlib.protocol import event
    msg = event.ClientMessage(window=w, client_type=d.intern_atom("_NET_WM_STATE"), data=(32, [1, *state, 1, 0]))
    d.screen().root.send_event(msg, event_mask=X.SubstructureRedirectMask | X.SubstructureNotifyMask)
d.flush()
while True:
    d.next_event()
EOF
GAME='World of Warcraft'
x11_window() {
  python3 -I "$run/x11.py" "$@" >>"$run/x11.log" 2>&1 &
  x11_pids+=($!)
  until_ok sh -c "hyprctl --instance 0 -j clients | jq -e 'any(.[]; .initialTitle == \"$2\")'"
}

game_row() { # <initial title>
  hc -j clients | jq -c --arg t "$1" '.[] | select(.initialTitle == $t)
    | {floating, fullscreen, pinned, at, size, workspace: .workspace.id, stack: (.grouped | length), focused: (.focusHistoryID == 0)}'
}
# A failed eval prints its Lua error and still exits 0.
ev() { local out; out=$(hc eval "$1"); [[ $out == ok ]] || { echo "pip-headless-check: eval: $out" >&2; exit 1; }; }
press() { ev "PRESS(\"$1\")"; }
# answered N: Hyprland reads one client's X events in order, so once it shows the title set last it
# has answered everything the stand-in asked before.
answered() {
  xdotool set_window --name "$GAME $1" "$xid"
  until_ok sh -c "hyprctl --instance 0 -j clients | jq -e 'any(.[]; .title == \"$GAME $1\")'"
}
ask_full() { xdotool windowmove "$xid" 0 0 windowsize "$xid" 1920 1080; answered "$1"; }
# The size X11 holds for the game, which is the size the game draws at.
x11_size() { xdotool getwindowgeometry --shell "$xid" | jq -Rnc '[inputs | capture("^(?<k>WIDTH|HEIGHT)=(?<v>.*)") | .v | tonumber]'; }
# shellcheck disable=SC2329 # run by logged
fullscreen() { ev "hl.dispatch(hl.dsp.window.fullscreen_state({ internal = $1, client = $1, window = \"title:^$GAME.*\$\" }))"; }
# read_by_script: pip-measure.sh has read both sizes; until then it finds the X11 window by its title, so
# the title must not change, and a fullscreen window would be measured as one.
read_by_script() { until_ok grep -qx getwindowgeometry "$run/xdotool.log"; rm "$run/xdotool.log"; }
# logged N: the chord's Nth line is in the log; if not, flip fullscreen. One flip a poll, so the script sees each.
# shellcheck disable=SC2329 # run by until_ok
logged() {
  [[ -e $measured && $(wc -l <"$measured") == "$1" ]] && return 0
  fullscreen "$flip"
  flip=$((2 - flip))
  return 1
}
# A line that lands a poll late leaves the game fullscreen, so the end state is set.
wait_logged() { flip=2; until_ok logged "$1"; fullscreen 0; }

snap='{}'
keep_state() { # <name> <json>: print it and keep it for the checks
  printf '%-22s %s\n' "$1:" "$2"
  snap=$(jq -c --arg k "$1" --argjson v "$2" '.[$k] = $v' <<<"$snap")  # bounded: one window's row from game_row()
}

echo "config errors: ${errors:-none}"
press "SUPER + 2"
x11_window other Other
x11_window steam_app_0 Battle.net
keep_state launcher_alone "$(game_row Battle.net)"
press "SUPER + 2"
x11_window steam_app_0 "$GAME" game
xid=$(xdotool search --name "^$GAME\$")
xid=${xid%%$'\n'*}
answered open
keep_state opened "$(game_row "$GAME")"

press "SUPER + SHIFT + P"
keep_state pinned "$(game_row "$GAME")"
keep_state launcher_pinned "$(game_row Battle.net)"
ask_full 1
keep_state pinned_asked "$(game_row "$GAME")"
hc reload >/dev/null
press "SUPER + 2"
ask_full 2
keep_state pinned_on_2 "$(game_row "$GAME")"
# Hyprland refocuses what is under the pointer when it refuses a request, so the focus is set last.
ev 'hl.dispatch(hl.dsp.focus({ window = "title:^Other$" }))'
keep_state other "$(game_row Other)"
press "SUPER + SHIFT + P"
read_by_script
answered back
keep_state back "$(game_row "$GAME")"
keep_state back_x11 "$(x11_size)"
keep_state workspace "$(hc -j activeworkspace | jq .id)"
keep_state other_after "$(game_row Other)"
wait_logged 1

# Nothing else on the workspace.
kill "${x11_pids[1]}"
until_ok sh -c "hyprctl --instance 0 -j clients | jq -e 'all(.[]; .initialTitle != \"Battle.net\")'"
keep_state alone "$(game_row "$GAME")"
press "SUPER + SHIFT + P"
press "SUPER + SHIFT + P"
read_by_script
answered alone
keep_state alone_back "$(game_row "$GAME")"
keep_state alone_x11 "$(x11_size)"
wait_logged 2
keep_state measured "$(jq -sc . "$measured")"

# hyprctl reports at and size in layout units, the monitor in pixels: divide by its scale.
keep_state monitor "$(hc -j monitors | jq -c '.[0] | {x, y, scale, width: (.width / .scale), height: (.height / .scale)}')"
# Each check prints its name when it fails. A corner gap is 0 to 50 layout units from the right and
# top edges, so a window pushed off screen fails too.
fails=$(jq -r '
  .monitor as $m
  | def corner: ($m.x + $m.width - .at[0] - .size[0]) as $r | (.at[1] - $m.y) as $t
      | .pinned and .floating and .fullscreen == 0 and .stack == 0 and .size == [640, 360]
        and $r >= 0 and $r <= 50 and $t >= 0 and $t <= 50;
  def check(ok; name): if ok then empty else name end;
  [ check(.opened | .workspace == 10 and .stack == 2 and (.floating or .fullscreen != 0 | not); "the game did not open as a tab of the stack"),
    check(.opened.at == .launcher_alone.at and .opened.size == .launcher_alone.size; "the stack changed size when the game opened"),
    check(.pinned | corner; "not pinned in the corner after the chord"),
    check(.launcher_pinned | .floating == false and .workspace == 10; "the chord moved the launcher too"),
    check(.launcher_pinned.size == .launcher_alone.size; "the chord resized the launcher"),
    check(.pinned_asked | corner; "resized by its own request after the chord"),
    check(.pinned_on_2 | corner and .workspace == 2; "not pinned in the corner on workspace 2"),
    check(.other.focused; "the other window did not have the focus on 2"),
    check(.back == .opened; "not put back as it was"),
    check(.back_x11 == .back.size; "X11 does not hold the size Hyprland gave the game"),
    check(.workspace == 10; "the chord did not go back to workspace 10"),
    check(.other_after.pinned == false and .other_after.size == .other.size; "the chord changed the focused window"),
    check(.alone_back == .alone and .alone.pinned == false; "alone, not put back at full size"),
    check(.alone_x11 == .alone.size; "alone, X11 does not hold the full size"),
    check([.measured[] | [.hyprland, .x11, .agree, .workspace_windows, .fullscreen_toggled]]
      == [[.back.size, .back.size, true, 2, true], [.alone.size, .alone.size, true, 1, true]]; "pip-measure.sh did not log two equal sizes each time the game was put back") ] | .[]' <<<"$snap")
if [[ -z $fails ]]; then echo "PASS: the game opens in the stack, and the chord pins it alone and puts it back"; exit 0; fi
printf 'FAIL: %s\n' "$fails"
exit 1
# Rust or bash: Bash: not agent system (desktop, installer, product or personal tool) | carried by: stays | system: none
