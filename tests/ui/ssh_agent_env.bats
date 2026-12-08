#!/usr/bin/env bats
# Tier 3: a pane started after a client with no ssh agent made or attached its session still finds
# the host's one agent, against a REAL tmux server. The block comes out of the real .tmux.conf, so
# this pins the config, not a copy of it (ar-7992: dispatched agents could not ssh to the mac-mini).

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  load '../helpers/tmux_harness'
  sandbox_init basic
  require_tmux || return 1
  tmux_passthrough_shim

  SRV="batsagent$$"
  SOCK="$XDG_RUNTIME_DIR/ssh-agent.socket"
  sed -n '/^if-shell .*ssh-agent\.socket/,/^}/p' "$REPO_ROOT/.tmux.conf" > "$HOME/agent.conf"
  [ -s "$HOME/agent.conf" ] || fail "no ssh-agent block in .tmux.conf"
}

teardown() {
  tmux_kill_named "${SRV:-}"
  return 0
}

# Every client here runs with no agent, the way an ssh login without forwarding does.
t() { env -u SSH_AUTH_SOCK -u SSH_AGENT_PID "$REAL_TMUX" -L "$SRV" -f /dev/null "$@"; }

make_agent_socket() {
  python3 -c 'import socket, sys; socket.socket(socket.AF_UNIX).bind(sys.argv[1])' "$SOCK"
  [ -S "$SOCK" ]
}

# pane_agent <session> -- what a new window's shell in that session sees as SSH_AUTH_SOCK.
pane_agent() {
  local out="$HOME/pane-$1.env"
  rm -f "$out"
  t new-window -d -t "$1" "printenv SSH_AUTH_SOCK > '$out.tmp'; mv '$out.tmp' '$out'"
  wait_until "[ -f '$out' ]"
  cat "$out"
}

@test "with the host agent socket, panes of a session an agentless client made get the agent" {
  make_agent_socket
  t new-session -d -s old
  run t show-environment -t old SSH_AUTH_SOCK
  assert_output -- '-SSH_AUTH_SOCK'

  t source-file "$HOME/agent.conf"
  wait_until "! t show-environment -t old SSH_AUTH_SOCK >/dev/null 2>&1"
  run t show-environment -g SSH_AUTH_SOCK
  assert_output "SSH_AUTH_SOCK=$SOCK"
  run t show-options -gv update-environment
  refute_output --partial SSH_AUTH_SOCK
  refute_output --partial SSH_AGENT_PID
  assert_output --partial SSH_CONNECTION

  run pane_agent old
  assert_output "$SOCK"
  # A session made, or attached, by an agentless client after the reload keeps it too.
  t new-session -d -s new
  run pane_agent new
  assert_output "$SOCK"
}

@test "with no host agent socket, tmux keeps its default agent variables" {
  t new-session -d -s old
  t source-file "$HOME/agent.conf"
  run t show-options -gv update-environment
  assert_output --partial SSH_AUTH_SOCK
  run t show-environment -t old SSH_AUTH_SOCK
  assert_output -- '-SSH_AUTH_SOCK'
}
