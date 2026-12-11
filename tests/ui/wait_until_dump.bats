#!/usr/bin/env bats
# Tier 3: a wait_until timeout dumps box load and each pane's process tree (ar-8535), so a log
# tells a stalled box from a program that is stuck or never started. Needs a real tmux server
# and a real pane process, so it runs in the container tier.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  load '../helpers/tmux_harness'
  sandbox_init basic
  require_tmux || return 1
}
teardown() { ui_teardown; }

@test "wait_until timeout prints the load line and the pane's process" {
  tmux_start "sleep 30"
  run wait_until false 1
  assert_failure
  assert_output --partial "timed out after 1s waiting for: false"
  assert_output --regexp 'load: [0-9.]+ [0-9.]+ [0-9.]+'
  assert_output --partial "panes (session:window.pane pid alive|dead:status command):"
  # The pane's own process sits under its pane line, with state and elapsed time.
  assert_output --regexp '[0-9]+ +[0-9]+ +[A-Za-z0-9+<]+ +[0-9:.-]+ +[0-9:.-]+ +(sleep 30|sh -c sleep 30)'
}

@test "dump_state on a gone server prints one line and does not fail" {
  tmux_start "sleep 30"
  tmux_stop
  TM_SOCKET="$SANDBOX/tmux.sock"
  run dump_state
  assert_success
  assert_output --partial "load:"
  assert_output --partial "panes: (no tmux server)"
}

@test "dump_state without a sandbox shim says so and never reaches another tmux" {
  unset SANDBOX
  run dump_state
  assert_success
  assert_output --partial "panes: (no sandbox shim"
}
