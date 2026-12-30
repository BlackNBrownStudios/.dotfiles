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

@test "a pinned WoW keeps its size: its X11 resize requests are suppressed, Battle.net's popups are not" {
  # Hyprland grants a floating X11 window's configure request, so without this the game refills
  # the screen each time the pointer gives it focus (ar-12071). Checked live by pip-headless-check.sh.
  run hypr_dump rules
  assert_success
  assert_line $'wow-keeps-size\tclass=^(steam_app_.+)$ initial_title=^(World of Warcraft)$\t\tsuppress_event=x11configurerequest'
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
