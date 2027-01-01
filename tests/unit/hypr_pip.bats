#!/usr/bin/env bats
# The picture-in-picture chords (.config/hypr/conf/pip.lua): what they dispatch to pin a window and to
# put it back, and what pip-measure.sh then logs, from a fake event socket and stub tools. What Hyprland then does with it is checked live by .config/hypr/scripts/pip-headless-check.sh.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  load '../helpers/hypr'
  sandbox_init basic
}

# win <address> <workspace> <fields>: a window as Lua source
win() { echo "{ address = \"$1\", workspace = { addressable_name = \"$2\" }, at = { x = 5, y = -6 }, size = { x = 800, y = 450 }, $3 }"; }

pinned_in_corner() { # <left|right> <tag> [out of its stack]
  cat <<EOF
hl.dsp.window.tag tag=+$2 window=address:0xa
hl.dsp.window.fullscreen_state client=0 internal=0 window=address:0xa
${3:+hl.dsp.window.move out_of_group=true window=address:0xa
}hl.dsp.window.float action=enable window=address:0xa
hl.dsp.window.resize window=address:0xa x=640 y=360
hl.dsp.window.move direction=$1 window=address:0xa
hl.dsp.window.move direction=up window=address:0xa
hl.dsp.window.pin action=enable window=address:0xa
EOF
}

@test "the focused window is pinned, and what it was is kept in a tag" {
  run hypr_dump press '' "SUPER + SHIFT + P" "$(win 0xa 10 'floating = true, fullscreen = 1, fullscreen_client = 1')"
  assert_success
  assert_output "$(pinned_in_corner right pip:1:0::1:1:5:-6:800:450:10)"
  run hypr_dump press '' "SUPER + SHIFT + O" "$(win 0xa special:magic 'floating = false')"
  assert_output "$(pinned_in_corner left pip:0:0::0:0:5:-6:800:450:special:magic)"
}

@test "a tab leaves its stack before it floats, and the tag names the tabs it left" {
  # Two windows of one stack hold the same group, so one Lua expression makes both.
  run hypr_dump press '' "SUPER + SHIFT + P" "(function() G = {}; return $(win 0xa 10 'floating = false, group = G') end)()" \
    "{ $(win 0xc 10 'floating = false, group = {}'), $(win 0xb 10 'floating = false, group = G') }"
  assert_success
  assert_output "$(pinned_in_corner right pip:0:1:0xb:0:0:5:-6:800:450:10 out)"
}

@test "a tag left by an unpin from elsewhere neither takes over the chord nor stays" {
  local tag=pip:0:0::0:0:5:-6:800:450:3
  run hypr_dump press '' "SUPER + SHIFT + P" "$(win 0xa 10 'floating = false')" "{ $(win 0xb 3 "floating = true, pinned = false, tags = { \"$tag\" }") }"
  assert_success
  assert_output "$(pinned_in_corner right pip:0:0::0:0:5:-6:800:450:10)"
  run hypr_dump press '' "SUPER + SHIFT + P" "$(win 0xa 10 "floating = false, pinned = false, tags = { \"$tag\" }")"
  assert_output "hl.dsp.window.tag tag=-$tag window=address:0xa
$(pinned_in_corner right pip:0:0::0:0:5:-6:800:450:10)"
}

went_home() { # <tag> <workspace>
  cat <<EOF
hl.dsp.window.tag tag=-$1 window=address:0xa
hl.dsp.window.pin action=disable window=address:0xa
hl.dsp.window.move window=address:0xa workspace=$2
hl.dsp.focus window=address:0xa
EOF
}

@test "with another window focused, either chord puts the pinned one back in its stack" {
  local tag=pip:0:1:0xd,0xb:0:0:5:-6:800:450:10 key others
  # The stub does not move windows, so the pinned one is already listed on the workspace it goes home to.
  others="{ $(win 0xa 10 "floating = true, pinned = true, tags = { \"x\", \"$tag\" }"), $(win 0xc 10 'floating = false, group = {}'), $(win 0xb 10 'floating = false, group = { b = 1 }') }"
  for key in P O; do
    run hypr_dump press '' "SUPER + SHIFT + $key" "$(win 0xe 2 'floating = false')" "$others"
    assert_success
    assert_output "$(went_home "$tag" 10)
hl.dsp.window.float action=disable window=address:0xa
group:add 0xa to the stack of 0xb"
  done
}

@test "a stack that is gone is made again, and a floating maximized window gets its place, size and state" {
  local tag=pip:0:1::0:0:5:-6:800:450:10
  run hypr_dump press '' "SUPER + SHIFT + P" "$(win 0xa 10 "floating = true, pinned = true, tags = { \"$tag\" }")"
  assert_success
  assert_output "$(went_home "$tag" 10)
hl.dsp.window.float action=disable window=address:0xa
hl.dsp.group.toggle window=address:0xa"
  tag=pip:1:0::1:0:5:-6:800:450:3
  run hypr_dump press '' "SUPER + SHIFT + P" "$(win 0xa 2 "floating = true, pinned = true, tags = { \"$tag\" }")"
  assert_output "$(went_home "$tag" 3)
hl.dsp.window.resize window=address:0xa x=800 y=450
hl.dsp.window.move window=address:0xa x=5 y=-6
hl.dsp.window.fullscreen_state client=0 internal=1 window=address:0xa"
}

@test "with no focused window it does nothing" {
  run hypr_dump press '' "SUPER + SHIFT + P"
  assert_success
  assert_output ""
}

@test "putting an X11 window back starts the measurement last, and a Wayland window starts none" {
  local tag=pip:0:0::0:0:5:-6:800:450:10 home
  home="$(went_home "$tag" 10)
hl.dsp.window.float action=disable window=address:0xa"
  run hypr_dump press '' "SUPER + SHIFT + P" "$(win 0xa 10 "floating = true, pinned = true, xwayland = true, tags = { \"$tag\" }")"
  assert_success
  assert_output "$home
hl.dsp.exec_cmd ~/.config/hypr/scripts/pip-measure.sh 0xa"
  run hypr_dump press '' "SUPER + SHIFT + P" "$(win 0xa 10 "floating = true, pinned = true, xwayland = false, tags = { \"$tag\" }")"
  assert_output "$home"
}

# client <fullscreen> <pinned>: one reading of hyprctl clients, the game beside another window on 10
client() {
  jq -nc --argjson f "$1" --argjson p "$2" '[
    {address: "0xa", title: "Game (1)", pid: 7, size: [800, 450], pinned: $p, fullscreen: $f, workspace: {id: 10}},
    {address: "0xb", title: "x", pid: 8, size: [1, 1], pinned: false, fullscreen: 0, workspace: {id: 10}},
    {address: "0xc", title: "x", pid: 9, size: [1, 1], pinned: false, fullscreen: 0, workspace: {id: 2}}]'
}

# measure <hold|close> <events> <reading>...: run pip-measure.sh for 0xa. The stub hyprctl gives one reading a
# call, the last one from then on; the stub xdotool gives the wrong width SMALL times, then the right one.
# The socket sends the events, then closes or stays open.
measure() {
  local end=$1 events=$2 dir="$BATS_TEST_TMPDIR/m" n=0 reading
  shift 2
  rm -rf "$dir"
  mkdir -p "$dir/bin" "$dir/hypr/fake"
  for reading in "$@"; do echo "$reading" >"$dir/clients.$((++n))"; done
  cat >"$dir/bin/hyprctl" <<EOF
#!/usr/bin/env bash
n=\$((\$(cat "$dir/calls" 2>/dev/null || echo 0) + 1)); echo \$n >"$dir/calls"
cat "$dir/clients.\$((n < $n ? n : $n))"
EOF
  cat >"$dir/bin/xdotool" <<EOF
#!/usr/bin/env bash
echo "\$*" >>"$dir/xdotool.log"
case "\$1" in
  search) for id in ${X11_IDS-41}; do echo "\$id"; done ;;
  getwindowpid) if [ "\$2" = 42 ]; then echo 7; else echo 99; fi ;;
  getwindowgeometry) printf 'WINDOW=%s\nX=0\nY=0\nWIDTH=%s\nHEIGHT=450\nSCREEN=0\n' "\$3" \
    "\$([ "\$(grep -c getwindowgeometry "$dir/xdotool.log")" -le ${SMALL:-0} ] && echo 640 || echo 800)" ;;
esac
EOF
  chmod +x "$dir/bin/"*
  mkfifo "$dir/ready"
  # "ready" says it listens, so no wait is guessed; a held socket closes when the script hangs up.
  python3 -I -c '
import socket, sys
s = socket.socket(socket.AF_UNIX); s.bind(sys.argv[1]); s.listen(1)
print("ready", flush=True)
c, _ = s.accept(); c.sendall(sys.argv[2].encode())
if sys.argv[3] == "hold": c.recv(1)
c.close()' "$dir/hypr/fake/.socket2.sock" "$events" "$end" >"$dir/ready" 3>&- &
  read -r _ <"$dir/ready"
  LOG="$dir/state/hypr/pip-measure.jsonl"
  run env PATH="$dir/bin:$PATH" XDG_RUNTIME_DIR="$dir" XDG_STATE_HOME="$dir/state" HYPRLAND_INSTANCE_SIGNATURE=fake \
    PIP_MEASURE_S="${SECS:-60}" "$REPO_ROOT/.config/hypr/scripts/pip-measure.sh" 0xa
}

@test "the log line holds both sizes, the windows beside it, and a trip to fullscreen and back" {
  local now
  now=$(client 0 false)
  # Five readings while the sizes differ, then one for each fullscreen event.
  SMALL=99 measure hold $'workspace>>10\nfullscreen>>1\nfullscreen>>0\n' "$now" "$now" "$now" "$now" "$now" "$(client 2 false)" "$now"
  assert_success
  run jq -c 'del(.time)' "$LOG"
  assert_output '{"title":"Game (1)","x11":[640,450],"hyprland":[800,450],"agree":false,"workspace_windows":2,"fullscreen_toggled":true}'
  run jq -r .time "$LOG"
  assert_output --regexp '^[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9:]{8}Z$'
  run grep -cxF 'search --onlyvisible --name ^Game \(1\)$' "$BATS_TEST_TMPDIR/m/xdotool.log"
  assert_output 5
}

@test "an X11 size that arrives a moment late is read again, and logged as equal" {
  SMALL=2 measure close '' "$(client 0 false)"
  assert_success
  run jq -c '[.x11, .agree]' "$LOG"
  assert_output '[[800,450],true]'
}

@test "a full watch without the trip back logs false, and a watch cut short logs null" {
  SECS=1 measure hold $'fullscreen>>1\n' "$(client 0 false)" "$(client 2 false)"
  assert_success
  run jq .fullscreen_toggled "$LOG"
  assert_output false
  measure hold $'pin>>a,1\n' "$(client 0 false)" "$(client 0 true)"
  run jq .fullscreen_toggled "$LOG"
  assert_output null
  measure hold $'closewindow>>a\n' "$(client 0 false)" '[]'
  run jq .fullscreen_toggled "$LOG"
  assert_output null
  measure close '' "$(client 0 false)"
  run jq .fullscreen_toggled "$LOG"
  assert_output null
}

@test "two X11 windows with the title are told apart by pid, and no match leaves the X11 size null" {
  X11_IDS='41 42' measure close '' "$(client 0 false)"
  assert_success
  run jq -c '[.x11, .agree]' "$LOG"
  assert_output '[[800,450],true]'
  run grep getwindowgeometry "$BATS_TEST_TMPDIR/m/xdotool.log"
  assert_output 'getwindowgeometry --shell 42'
  X11_IDS='' measure close '' "$(client 0 false)"
  assert_success
  run jq -c '[.x11, .agree]' "$LOG"
  assert_output '[null,null]'
}

@test "a window pinned again before it was measured leaves no line" {
  measure close '' "$(client 0 true)"
  assert_success
  assert [ ! -e "$LOG" ]
}
