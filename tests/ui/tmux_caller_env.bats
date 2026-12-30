#!/usr/bin/env bats
# Tier 3: a tmux server an agent's command starts keeps none of the agent's markers (agent-core's
# settings::AGENT_ENV) in its global env, so a pane the human opens there is not taken for that agent
# (ar-11225, ar-12438). The names come out of the Rust list and the lines out of the real .tmux.conf.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  load '../helpers/tmux_harness'
  sandbox_init basic
  require_tmux || return 1
  tmux_passthrough_shim
  SRV="batscaller$$"
  NAMES=$(sed -n '/pub const AGENT_ENV/,/^];/p' "$REPO_ROOT/.local/src/agent-core/src/settings/ops.rs" | grep -o '"[A-Z_]*"' | tr -d '"')
  [ "$(wc -w <<<"$NAMES")" -ge 6 ] || fail "settings::AGENT_ENV not found in ops.rs: [$NAMES]"
  local v
  : > "$HOME/caller.conf"
  for v in $NAMES; do
    grep -x "set-environment -gu $v" "$REPO_ROOT/.tmux.conf" >> "$HOME/caller.conf" || fail ".tmux.conf has no 'set-environment -gu $v'"
  done
  MARKED=()
  for v in $NAMES; do MARKED+=("$v=x"); done
}

teardown() {
  tmux_kill_named "${SRV:-}"
  return 0
}

# marked <out> -- the lines of <out> that set an AGENT_ENV name, one name each.
marked() {
  local v
  for v in $NAMES; do grep -q "^$v=" "$1" && echo "$v"; done
  return 0
}

# first_pane <conf> -- the markers the first pane of a server an agent starts sees.
first_pane() {
  local out="$HOME/pane.env"
  rm -f "$out"
  env "${MARKED[@]}" "$REAL_TMUX" -L "$SRV" -f "$1" new-session -d -s s "env > '$out.tmp'; mv '$out.tmp' '$out'; exec sleep 60"
  wait_until "[ -f '$out' ]"
  marked "$out"
  tmux_kill_named "$SRV"
}

@test "the first pane of a server an agent starts carries none of its markers" {
  # NEGATIVE CONTROL: with no config the pane gets every one.
  run first_pane /dev/null
  assert_output "$NAMES"
  run first_pane "$HOME/caller.conf"
  assert_output ''
}

@test "loading the config clears every marker from a running server's global env" {
  env "${MARKED[@]}" "$REAL_TMUX" -L "$SRV" -f /dev/null new-session -d -s s "exec sleep 60"
  "$REAL_TMUX" -L "$SRV" show-environment -g > "$HOME/before"
  # NEGATIVE CONTROL: the server started with every marker in its global env.
  run marked "$HOME/before"
  assert_output "$NAMES"
  "$REAL_TMUX" -L "$SRV" source-file "$HOME/caller.conf"
  "$REAL_TMUX" -L "$SRV" show-environment -g > "$HOME/after"
  run marked "$HOME/after"
  assert_output ''
}
