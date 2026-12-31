#!/usr/bin/env bats
# The picture-in-picture chords (.config/hypr/conf/pip.lua): what they dispatch to pin a window and to
# put it back. What Hyprland then does with it is checked live by .config/hypr/scripts/pip-headless-check.sh.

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
