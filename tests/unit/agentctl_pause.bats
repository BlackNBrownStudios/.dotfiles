#!/usr/bin/env bats
# agentctl pause: the fleet-wide switch. A flag is never taken as a pause reason.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  sandbox_init basic
  export AGENTCTL_STATE_DIR="$SANDBOX/state" AGENTCTL_CONF_DIR="$SANDBOX/agents"
  mkdir -p "$AGENTCTL_STATE_DIR" "$AGENTCTL_CONF_DIR"
  AGENTCTL="$REPO_ROOT/.local/bin/agentctl"
}

@test "pause --help and -h print the usage and never pause the fleet" {
  for f in --help -h; do
    run "$AGENTCTL" pause "$f"
    assert_success
    assert_output --partial 'usage: agentctl pause [reason]'
    [ ! -e "$AGENTCTL_STATE_DIR/PAUSED" ]
  done
}

@test "pause with any other flag is refused and never pauses the fleet" {
  run "$AGENTCTL" pause --force
  assert_failure
  assert_output --partial 'unknown flag --force'
  [ ! -e "$AGENTCTL_STATE_DIR/PAUSED" ]
}

@test "pause with a reason pauses the fleet and records the reason; resume lifts it" {
  run "$AGENTCTL" pause drain the PR queue
  assert_success
  run cat "$AGENTCTL_STATE_DIR/PAUSED"
  assert_output --regexp '^[0-9T:+-]+ drain the PR queue$'
  run "$AGENTCTL" resume
  assert_success
  [ ! -e "$AGENTCTL_STATE_DIR/PAUSED" ]
}
