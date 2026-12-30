#!/usr/bin/env bats
# Tier 3: the work machine's tmux config, on a REAL server (docs/operations/work-machine.md). It sources the
# shared .tmux.conf and takes back every key and hook that calls a tool the work-machine manifest does not
# list, so a new fleet key in .tmux.conf fails here until work-machine/tmux.conf unbinds it.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  load '../helpers/tmux_harness'
  sandbox_init basic
  require_tmux || return 1
  tmux_passthrough_shim

  SRV="batswork$$"
  # A space-free HOME, as the config's unquoted run-shell lines need, with the checkout as ~/.dotfiles.
  SHOME="$(mktemp -d /tmp/worktmux.XXXXXX)"
  ln -s "$REPO_ROOT" "$SHOME/.dotfiles"
  ln -s "$REPO_ROOT/work-machine/tmux.conf" "$SHOME/.tmux.conf"
}

teardown() {
  tmux_kill_named "${SRV:-}"
  [ -z "${SHOME:-}" ] || rm -rf "$SHOME"
  return 0
}

t() { HOME="$SHOME" "$REAL_TMUX" -L "$SRV" "$@"; }

@test "the server starts on the work config with no error, and no key, hook or status line names a fleet tool" {
  run env HOME="$SHOME" "$REAL_TMUX" -L "$SRV" -f "$SHOME/.tmux.conf" start-server \; new-session -d -s w
  assert_success
  assert_output ''
  # Every tracked .local/bin tool the manifest leaves off, the built ones the fleet keys call, and the
  # panel scripts whose keys the work config unbinds.
  local kept off
  kept="$(grep -vE '^\s*(#|$)' "$REPO_ROOT/work-machine/manifest" | sed 's/ ->.*//' | grep '^\.local/bin/' | xargs -n1 basename)"
  off="$(git -C "$REPO_ROOT" ls-files .local/bin | xargs -n1 basename | grep -vxF -f <(echo "$kept") | paste -sd'|')"
  off="$off|agent-panel|hub|scratch\.sh|fleet\.sh|projects\.sh|questions\.sh|tags\.sh|wind-down\.sh"
  run bash -c "{ \"$REAL_TMUX\" -L '$SRV' list-keys; \"$REAL_TMUX\" -L '$SRV' show-hooks -g; \"$REAL_TMUX\" -L '$SRV' show-options -g status-right; } |
    grep -E \"(^|[^A-Za-z0-9_./-]|\\.local/bin/|\\.local/src/tmux/)($off)([^A-Za-z0-9_-]|\\\$)\" | grep -v 'keys wrap-tmux' | cut -c1-200"
  [ -z "$output" ] || fail "the work config still names a fleet tool:"$'\n'"$output"
}
