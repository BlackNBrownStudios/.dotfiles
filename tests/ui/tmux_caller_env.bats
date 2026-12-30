#!/usr/bin/env bats
# Tier 3: a tmux server an agent's command starts hands its panes neither of the agent's ids, so what the
# human types there is not taken for that agent (ar-11225). The lines come out of the real .tmux.conf.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  load '../helpers/tmux_harness'
  sandbox_init basic
  require_tmux || return 1
  tmux_passthrough_shim
  SRV="batscaller$$"
  grep -xE 'set-environment -gu (CLAUDE_CODE_SESSION_ID|AGENT_QUEUE_ITEM)' "$REPO_ROOT/.tmux.conf" > "$HOME/caller.conf" || fail "no such lines in .tmux.conf"
}

teardown() {
  tmux_kill_named "${SRV:-}"
  return 0
}

# first_pane <conf> -- both ids as the first pane of a server started with them sees them.
first_pane() {
  local out="$HOME/pane.env"
  rm -f "$out"
  CLAUDE_CODE_SESSION_ID=sid-1 AGENT_QUEUE_ITEM=item-1 "$REAL_TMUX" -L "$SRV" -f "$1" new-session -d -s s \
    "echo \"[\$CLAUDE_CODE_SESSION_ID][\$AGENT_QUEUE_ITEM]\" > '$out.tmp'; mv '$out.tmp' '$out'; exec sleep 60"
  wait_until "[ -f '$out' ]"
  cat "$out"
  tmux_kill_named "$SRV"
}

@test "the first pane of a server an agent starts carries neither its session nor its item" {
  # NEGATIVE CONTROL: with no config the pane gets both.
  run first_pane /dev/null
  assert_output '[sid-1][item-1]'
  run first_pane "$HOME/caller.conf"
  assert_output '[][]'
}
