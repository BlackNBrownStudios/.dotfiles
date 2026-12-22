#!/usr/bin/env bats
# Tier 3: a tmux server started from an agent's `kblab` hands its panes no KBLAB_AGENT_SESSION, so what
# the human types there is not taken for that agent (ar-11178). The line comes out of the real .tmux.conf.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  load '../helpers/tmux_harness'
  sandbox_init basic
  require_tmux || return 1
  tmux_passthrough_shim
  SRV="batskblab$$"
  grep -x 'set-environment -gu KBLAB_AGENT_SESSION' "$REPO_ROOT/.tmux.conf" > "$HOME/kblab.conf" || fail "no such line in .tmux.conf"
}

teardown() {
  tmux_kill_named "${SRV:-}"
  return 0
}

# first_pane <conf> -- KBLAB_AGENT_SESSION as the first pane of a server an agent's kblab starts sees it.
first_pane() {
  local out="$HOME/pane.env"
  rm -f "$out"
  KBLAB_AGENT_SESSION=CLAUDE_CODE_SESSION_ID=sid-1 "$REAL_TMUX" -L "$SRV" -f "$1" new-session -d -s s \
    "echo \"[\$KBLAB_AGENT_SESSION]\" > '$out.tmp'; mv '$out.tmp' '$out'; exec sleep 60"
  wait_until "[ -f '$out' ]"
  cat "$out"
  tmux_kill_named "$SRV"
}

@test "the first pane of a server an agent's kblab starts does not carry its session" {
  # Negative control: with no config the pane does get it.
  run first_pane /dev/null
  assert_output '[CLAUDE_CODE_SESSION_ID=sid-1]'
  run first_pane "$HOME/kblab.conf"
  assert_output '[]'
}
