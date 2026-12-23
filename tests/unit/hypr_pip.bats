#!/usr/bin/env bats
# The picture-in-picture chords (pip() in .config/hypr/conf/keybindings.lua). Hyprland refuses to
# pin a tiled, fullscreen or maximized window, so the chord sets every state before it pins.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  load '../helpers/hypr'
  sandbox_init basic
}

pinned_in_corner() { # <left|right>
  cat <<EOF
hl.dsp.window.fullscreen_state client=0 internal=0
hl.dsp.window.float action=enable
hl.dsp.window.resize x=640 y=360
hl.dsp.window.move direction=$1
hl.dsp.window.move direction=up
hl.dsp.window.pin action=enable
EOF
}

@test "a floating, maximized game (World of Warcraft) and a tiled window both end up pinned" {
  local w
  for w in "floating = true, fullscreen = 1" "floating = false, fullscreen = 0"; do
    run hypr_dump press '' "SUPER + SHIFT + P" "{ pinned = false, $w }"
    assert_success
    assert_output "$(pinned_in_corner right)"
  done
  run hypr_dump press '' "SUPER + SHIFT + O" "{ pinned = false }"
  assert_output "$(pinned_in_corner left)"
}

@test "pressed on a pinned window, it unpins and tiles it" {
  run hypr_dump press '' "SUPER + SHIFT + P" "{ pinned = true, floating = true }"
  assert_success
  assert_output $'hl.dsp.window.pin action=disable\nhl.dsp.window.float action=disable'
}

@test "with no focused window it does nothing" {
  run hypr_dump press '' "SUPER + SHIFT + P"
  assert_success
  assert_output ""
}
