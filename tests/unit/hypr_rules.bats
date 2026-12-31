#!/usr/bin/env bats
# Window rules in .config/hypr/conf/rules.lua send each app to its workspace. Read from the Lua
# config under plain Lua (helpers/hypr-lua-dump.lua), so no Hyprland is involved.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  load '../helpers/hypr'
  sandbox_init basic
}

@test "the dump sees the home workspace rules" {
  # Guards the guard: a dump that matched nothing would fail the Steam test for the wrong reason.
  run hypr_dump rules
  assert_success
  assert_line $'kitty-ws1\tclass=^(kitty)$\t1\t'
  assert_line $'firefox-ws2\tclass=^(firefox)$\t2\t'
}

@test "Steam's tiled main window opens on 9, its floating dialogs stay put" {
  run hypr_dump rules
  assert_success
  assert_line $'steam-ws9\tclass=^(steam)$ float=false\t9\t'
}

@test "Steam games and standalone games that declare it open on 10 (Super+0)" {
  run hypr_dump rules
  assert_success
  assert_line $'steam-game-ws10\tclass=^(steam_app_.+)$\t10\t'
  assert_line $'game-ws10\tcontent=game\t10\t'
}

@test "games open as tabs: tiled in a stack, their own maximize and fullscreen requests ignored" {
  # WoW opened maximized over the other window; and Hyprland grants a floating X11 window's configure
  # request, so a pinned one refilled the screen on focus (ar-12071). Checked live by pip-headless-check.sh.
  run hypr_dump rules
  assert_success
  assert_line $'steam-game-stack\tclass=^(steam_app_.+)$ float=false\t\tgroup=set suppress_event=maximize fullscreen'
  assert_line $'wow-stack\tclass=^(steam_app_.+)$ initial_title=^(World of Warcraft)$\t\tfloat=false group=set no_max_size=true suppress_event=maximize fullscreen x11configurerequest'
}

@test "a game joins the stack on its workspace; a popup, another app or an empty workspace adds nothing" {
  local ws='workspace = { addressable_name = "10" }' stack
  stack="{ { address = \"0xb\", floating = false, group = {}, $ws } }"
  run hypr_dump open '' '' "{ address = \"0xa\", class = \"steam_app_0\", floating = false, $ws }" "$stack"
  assert_success
  assert_output "group:add 0xa to the stack of 0xb"
  run hypr_dump open '' '' "{ address = \"0xa\", class = \"steam_app_0\", floating = true, $ws }" "$stack"
  assert_output ""
  run hypr_dump open '' '' "{ address = \"0xa\", class = \"kitty\", floating = false, $ws }" "$stack"
  assert_output ""
  run hypr_dump open '' '' "{ address = \"0xa\", class = \"steam_app_0\", floating = false, $ws }"
  assert_output ""
}

@test "remote screens (RustDesk, RDP, VNC, scrcpy, Moonlight) are opaque, so the blur never shows through" {
  run hypr_dump rules
  assert_success
  assert_line $'remote-screen-opaque\tclass=^([Rr]ustdesk|com\\.freerdp\\.client\\.sdl3|Vncviewer|scrcpy|com\\.moonlight_stream\\.Moonlight)$\t\topaque=true'
}

@test "the Mac remote screen (RustDesk on Wayland or XWayland, or VNC) opens on 5" {
  run hypr_dump rules
  assert_success
  assert_line $'mac-remote-ws5\tclass=^([Rr]ustdesk|Vncviewer)$\t5\t'
}
