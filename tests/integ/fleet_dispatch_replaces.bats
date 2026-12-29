#!/usr/bin/env bats
# fleet-dispatch's metadata.replaces rows, read from the real SKILL.md through hand_methods.py: an
# agent's raw claude --resume or claude-acct run -r is denied, bare or inside a quoted tmux
# send-keys, new-window or split-window payload, or behind a wrapper (ar-11974); fleet-dispatch
# start --resume, a headless claude -p, quoted text and a non-claude tmux payload are not.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/hand_methods'
  replaces_fixture monitoring/fleet-dispatch
}

@test "the rows parse with no lint problem and --list shows them" {
  run python3 "$GUARD" --check "$CLAUDE_SKILLS/fleet-dispatch/SKILL.md"
  assert_success
  assert_output ""
  run python3 "$GUARD" --list
  assert_output --partial 'fleet-dispatch#1'
  assert_output --partial '-> fleet-dispatch start --resume'
}

@test "a raw resume is denied bare, in a tmux send-keys payload and in a new-window or split-window command" {
  for c in "claude --resume 4d42bcf6" "claude -r abc" "cd /w && CLAUDE_CONFIG_DIR=/x claude --model opus --resume abc" \
    "tmux send-keys -t x 'claude --resume 4d42bcf6' Enter" "tmux send -t x \"claude -r abc\" C-m" \
    "tmux new-window -t s -c /w 'claude --model opus --resume abc'" "tmux -L w split-window -h 'exec claude -r abc'" \
    "tmux respawn-pane -k -t x 'claude --resume abc'" "claude-acct run -r abc" "tmux split-window \"claude-acct run --resume abc\"" \
    "claude --resume abc && mkdir -p /x" "claude -r abc; ls -p" "setsid claude --resume x" "timeout 5 claude -r x" \
    "sudo -u k claude --resume x" "nice -n 5 claude -r x" "ssh razer claude --resume x" "ssh razer 'claude --resume x'" "if x; then claude -r a; fi"; do
    run decision "$c"
    assert_output deny
  done
  run reason "tmux send-keys -t x 'claude --resume 4d42bcf6' Enter"
  assert_output --partial 'fleet-dispatch start --resume'
}

@test "the supported path, a headless print, quoted text and a non-claude tmux payload are allowed" {
  for c in "tmux send-keys -t x 'ls' Enter" "fleet-dispatch start --resume abc --item x --session s --cwd /w" \
    "claude -p --resume abc 'q'" "claude --print -r abc" "sessions resume abc" "grep claude -r ." "git commit -m 'claude --resume x'" \
    "tmux send-keys -t x 'git commit -m \"claude --resume\"' Enter" "tmux display-message -p '#S'" "rg -n 'claude -r' ."; do
    run decision "$c"
    assert_output allow
  done
}
