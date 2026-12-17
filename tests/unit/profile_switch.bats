#!/usr/bin/env bats
# profile-switch (.local/src): list, show and switch the startup profiles under
# $XDG_CONFIG_HOME/profile; sudo and systemctl are stubs that log their calls, so nothing here
# touches the host's getty, display manager or sshd (ar-8996).

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  PS="$(cd "$BATS_TEST_DIRNAME/../.." && pwd -P)/.local/src/profile-switch"
  export HOME="$BATS_TEST_TMPDIR/home"
  export XDG_CONFIG_HOME="$HOME/.config"
  PD="$XDG_CONFIG_HOME/profile/profiles"
  CALLS="$BATS_TEST_TMPDIR/calls"
  mkdir -p "$PD" "$BATS_TEST_TMPDIR/bin"
  : >"$CALLS"
  # sudo logs its argv and, for tee, the heredoc it would have written; it runs nothing.
  printf '#!/bin/sh\nprintf "sudo %%s\\n" "$*" >> "%s"\n[ "$1" = tee ] && cat >> "%s"\nexit 0\n' "$CALLS" "$CALLS" >"$BATS_TEST_TMPDIR/bin/sudo"
  # systemctl: is-enabled answers 0 only for the unit in STUB_ENABLED; everything else is logged and succeeds.
  printf '#!/bin/sh\nprintf "systemctl %%s\\n" "$*" >> "%s"\n[ "$1" = is-enabled ] && [ "$2" = "${STUB_ENABLED:-}" ] && exit 0\n[ "$1" = is-enabled ] && exit 1\nexit 0\n' "$CALLS" >"$BATS_TEST_TMPDIR/bin/systemctl"
  chmod +x "$BATS_TEST_TMPDIR/bin/"*
  export PATH="$BATS_TEST_TMPDIR/bin:$PATH"
  printf 'PROFILE_DESCRIPTION="Quiet box"\nPROFILE_AUTOLOGIN=false\nPROFILE_START_HYPRLAND=false\nPROFILE_START_SUNSHINE=false\nPROFILE_ENABLE_SSH=false\n' >"$PD/quiet"
  printf 'PROFILE_DESCRIPTION="Full desktop"\nPROFILE_AUTOLOGIN=true\nPROFILE_START_HYPRLAND=true\nPROFILE_START_SUNSHINE=true\n' >"$PD/desk"
}

@test "--help and no argument print the usage, exit 0" {
  for a in --help -h; do
    run "$PS" "$a"
    assert_success
    assert_output --partial 'profile-switch <profile-name>'
  done
  run "$PS"
  assert_success
  assert_output --partial 'USAGE:'
}

@test "a missing profiles directory is the one error, with the stow hint" {
  rm -rf "$XDG_CONFIG_HOME/profile"
  run "$PS" --list
  assert_failure 1
  assert_output --partial 'Profiles directory not found'
  assert_output --partial "Run 'stow .'"
}

@test "--list shows each profile's description and flags" {
  run "$PS" --list
  assert_success
  assert_output --partial 'desk'
  assert_output --partial 'Full desktop'
  assert_output --partial 'Auto-login: '
  assert_output --partial 'Quiet box'
  refute_output --partial '(current)'
}

@test "--current says so when none is set, and names the linked profile once one is" {
  run "$PS" --current
  assert_success
  assert_output --partial 'No profile currently set'
  ln -s "$PD/desk" "$XDG_CONFIG_HOME/profile/current"
  run "$PS" -c
  assert_success
  assert_output --partial 'desk'
  assert_output --partial 'Full desktop'
  run "$PS" --list
  assert_output --partial '(current)'
}

@test "an unknown option and an unknown profile both exit 1, the second listing the real ones" {
  run "$PS" --bogus
  assert_failure 1
  assert_output --partial 'Unknown option: --bogus'
  run "$PS" nonesuch <<<n
  assert_failure 1
  assert_output --partial "Profile 'nonesuch' not found"
  assert_output --partial 'quiet'
  assert [ ! -e "$XDG_CONFIG_HOME/profile/current" ]
}

@test "switching to a no-autologin profile links it, stops sunshine and leaves the reboot off on n" {
  run "$PS" quiet <<<n
  assert_success
  assert_output --partial "Profile 'quiet' configured!"
  assert_output --partial 'Changes will take effect on next login/reboot'
  assert [ "$(readlink "$XDG_CONFIG_HOME/profile/current")" = "$PD/quiet" ]
  run cat "$CALLS"
  assert_output --partial 'sudo systemctl daemon-reload'
  assert_output --partial 'systemctl --user disable sunshine.service'
  refute_output --partial 'sudo reboot'
  refute_output --partial 'enable sshd'
}

@test "switching to an autologin profile writes the getty override for this user and turns the display manager off" {
  STUB_ENABLED=sddm run "$PS" desk <<<n
  assert_success
  run cat "$CALLS"
  assert_output --partial 'sudo systemctl disable --now sddm'
  assert_output --partial 'sudo mkdir -p /etc/systemd/system/getty@tty1.service.d'
  assert_output --partial "--autologin $(whoami) %I"
  assert_output --partial 'systemctl --user enable sunshine.service'
  assert_output --partial 'sudo systemctl enable sshd'
}

@test "answering y at the reboot prompt reboots through sudo" {
  run "$PS" quiet <<<y
  assert_success
  assert_output --partial 'Rebooting...'
  run cat "$CALLS"
  assert_output --partial 'sudo reboot'
}
