#!/usr/bin/env bats
# A dotfiles-autopull pass over a user timer the pull deleted or moved: stopped before systemd reloads
# without its file, started again once the file is back (`dotfiles-deploy stop-gone`, ar-11101).

load dotfiles_autopull

# pruned_timer <name> <checkout> -> the checkout tracks ci-node.timer, linked into $HOME and running, and
# origin's main then deletes it, adding its content as ci-pool.timer (a rename, which git's rename
# detection would not list as a deletion), and drops f, which the other checkout tracks too.
pruned_timer() {
  local u=.config/systemd/user up="$SANDBOX/$1-up"
  export DOTFILES_DEPLOY="$REPO_ROOT/.local/bin/dotfiles-deploy"
  add_upstream "$1" "$u/ci-node.timer" '[Timer]'
  git -C "$2" pull -q --ff-only
  mkdir -p "$HOME/$u"
  ln -s "../../../${2##*/}/$u/ci-node.timer" "$HOME/$u/ci-node.timer"
  echo active >"$NOTES_FIXTURE/systemctl.show.ci-node.timer.ActiveState"
  echo "$HOME/$u/ci-node.timer" >"$NOTES_FIXTURE/systemctl.show.ci-node.timer.FragmentPath"
  git -C "$up" mv "$u/ci-node.timer" "$u/ci-pool.timer"
  git -C "$up" rm -q f
  git -C "$up" commit -qm 'rename the timer' && git -C "$up" push -q origin HEAD:main
}

# stopped_before_reload -> ci-node.timer was stopped, a reload came only after it, its link is gone and it did not fail
stopped_before_reload() {
  run grep -nE 'systemctl --user (stop ci-node.timer|daemon-reload)$' "$NOTES_FIXTURE/calls.log"
  assert_line --index 0 --partial 'systemctl --user stop ci-node.timer'
  assert_line --index 1 --partial 'systemctl --user daemon-reload'
  assert [ ! -L "$HOME/.config/systemd/user/ci-node.timer" ]
  assert_equal "$(cat "$NOTES_FIXTURE/systemctl.show.ci-node.timer.ActiveState")" inactive
}

@test "a pull that deletes a running user timer stops it before the merge hook's reload, so it is not left failed (ar-11101)" {
  pruned_timer pub "$PUB"
  git -C "$PUB" config core.hooksPath "$REPO_ROOT/.githooks"
  run "$PULL" --now "$PUB"
  assert_success
  assert_line --partial 'pruned 1 dangling link(s)'
  stopped_before_reload
}

@test "a running timer that moves to the private checkout is stopped, then started once its new link is in place (ar-11101)" {
  pruned_timer pub "$PUB"
  git -C "$PUB" config core.hooksPath "$REPO_ROOT/.githooks"
  add_upstream priv .config/systemd/user/ci-node.timer '[Timer]'
  echo active >"$NOTES_FIXTURE/systemctl.start.ci-node.timer.ActiveState"
  run "$PULL" --now "$PUB"
  assert_success
  assert_line '~: started ci-node.timer, its unit file is back'
  assert_called 'systemctl --user stop ci-node.timer'
  assert_equal "$(cat "$NOTES_FIXTURE/systemctl.show.ci-node.timer.ActiveState")" active
  # The note is spent: stopped by hand later, it stays stopped.
  : >"$NOTES_FIXTURE/calls.log"
  run "$PULL" --now "$PUB"
  assert_success
  assert_not_called 'systemctl --user start'
}

@test "a private pull, which runs no hook, stops a deleted user timer before the prune and the pass's reload (ar-11101)" {
  pruned_timer priv "$PRIV"
  run "$PULL" --now "$PRIV"
  assert_success
  assert_line --partial 'pruned 1 dangling link(s)'
  stopped_before_reload
}
