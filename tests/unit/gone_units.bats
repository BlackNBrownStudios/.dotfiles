#!/usr/bin/env bats
# `dotfiles-deploy stop-gone` (fleet deploy/repair.rs) stops a user timer or path unit whose file a pull deleted, and nothing else.
# The pull itself, hook and prune, and the start once a file is back (agent-core autopull), are in
# tests/integ/dotfiles_autopull_units.bats.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  sandbox_init basic
  DEPLOY="$REPO_ROOT/.local/bin/dotfiles-deploy"
  GONE_UNITS_DIR="${XDG_RUNTIME_DIR:-/run/user/$(id -u)}/gone-units"
  U=.config/systemd/user
}

# loaded <unit> [<path>] -> the user manager runs <unit>, read from <path> (its place in $HOME by default)
loaded() {
  echo "${2:-$HOME/$U/$1}" >"$NOTES_FIXTURE/systemctl.show.$1.FragmentPath"
  echo active >"$NOTES_FIXTURE/systemctl.show.$1.ActiveState"
}

@test "a timer and a path unit whose file is gone are stopped, and the line names each" {
  loaded a.timer && loaded b.path
  run "$DEPLOY" stop-gone "$U/a.timer"
  assert_success
  assert_output 'stopped a.timer, its unit file is gone'
  assert_called 'systemctl --user stop a.timer'
  run "$DEPLOY" stop-gone "$U/b.path"
  assert_called 'systemctl --user stop b.path'
}

@test "a service, a wants link and a file outside the user units are left alone" {
  loaded a.service && loaded a.timer
  for p in "$U/a.service" "$U/timers.target.wants/a.timer" .local/bin/a.timer; do
    run "$DEPLOY" stop-gone "$p"
    assert_success
    assert_output ''
  done
  assert_not_called 'systemctl --user stop'
}

@test "a unit whose file still resolves, or that is not active, is left alone and gets no note" {
  loaded a.timer && loaded b.timer
  mkdir -p "$HOME/$U"
  : >"$HOME/$U/a.timer"
  echo inactive >"$NOTES_FIXTURE/systemctl.show.b.timer.ActiveState"
  run "$DEPLOY" stop-gone "$U/a.timer"
  assert_success
  run "$DEPLOY" stop-gone "$U/b.timer"
  assert_success
  assert_not_called 'systemctl --user stop'
  assert [ ! -e "$GONE_UNITS_DIR" ]
}

@test "a unit the manager never loaded, or loaded from another home, is left alone" {
  loaded b.timer /home/other/.config/systemd/user/b.timer
  run "$DEPLOY" stop-gone "$U/a.timer"
  assert_success
  run "$DEPLOY" stop-gone "$U/b.timer"
  assert_success
  assert_not_called 'systemctl --user stop'
}

@test "a failed stop is said with the command to run, and does not fail the caller" {
  loaded a.timer
  : >"$NOTES_FIXTURE/systemctl.fail.stop"
  run "$DEPLOY" stop-gone "$U/a.timer"
  assert_success
  assert_output 'a.timer lost its unit file and could not be stopped: systemctl --user stop a.timer'
}
