#!/usr/bin/env bats
# fleet-dispatch, reap: parked sessions, the plans a gone session leaves, the verify items of landed epics, and the end-to-end board join.
# One of the tests/unit/fleet_dispatch/*.bats files, split so CI shards can spread them (ar-6688);
# the fixtures and setup they share are in common.bash beside it.

load 'common'
load 'fleet_dispatch_reap'

@test "reap: a gone session with no PR but its report recorded closes its item ok, not failed" {
  project game beta "$SANDBOX/repos/game"
  agent-queue add --project game --slug d "research(game): which engine"
  stub wt 'echo "game-d"'
  cmd_start --item d >/dev/null
  agent-queue set d report="$SANDBOX/doc.md" ask=abc123
  run cmd_reap
  assert_success
  refute_output --partial 'failed queue item d'
  assert_equal "$(qfield "$(ls "$AGENT_QUEUE_DIR"/done/*/*-d.md)" status)" ok
}

@test "reap: a gone session with a report and an open PR waiting on its validate item parks it in review, not done (ar-8576)" {
  project game beta "$SANDBOX/repos/game"
  agent-queue add --project game --slug d "research(game): which engine"
  agent-queue add --project game --slug validate-d-abc12345 "review d" >/dev/null
  stub wt 'echo "game-d"'
  cmd_start --item d >/dev/null
  agent-queue set d report="$SANDBOX/doc.md" open_pr=o/game#12 validate=validate-d-abc12345 >/dev/null
  run cmd_reap
  assert_success
  assert_equal "$(agent-queue show d --json | jq -r .state)" review
  assert_equal "$(agent-queue show d --json | jq -r .note)" "session game-d ended; report $SANDBOX/doc.md and its open PR waits on its validate item's verdict, whose agent-land closes it"
}

@test "reap: a preempt marker past the rest window is pruned, a fresh one is kept (ar-3470)" {
  mkdir -p "$FLEET_DISPATCH_DIR/preempted"
  touch -d '-90 min' "$FLEET_DISPATCH_DIR/preempted/old"
  touch -d '-10 min' "$FLEET_DISPATCH_DIR/preempted/fresh"
  DISPATCH_PREEMPT_REST=60 run cmd_reap
  assert_success
  assert [ ! -e "$FLEET_DISPATCH_DIR/preempted/old" ]
  assert [ -e "$FLEET_DISPATCH_DIR/preempted/fresh" ]
}

@test "unpark: a preempt ledger is resumed when its units are free and no urgent item waits; a budget park is not" {
  five_of_six_units
  park_stub
  ledger game-agent-l1 preempt
  ledger game-agent-h1 park
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_called 'claude-acct unpark game-agent-l1'
  assert_not_called 'claude-acct unpark game-agent-h1'
}

@test "unpark: a preempt ledger waits while an urgent item is runnable, or while its units are not free" {
  six_of_six_units
  ledger game-agent-l2 preempt
  agent-queue add --project game --slug now-one --priority urgent "now one" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_not_called 'claude-acct unpark'
  # l2's parked unit was free, so the urgent item started in it and waits no more
  [ -n "$(qitem running now-one)" ] || fail "the urgent item did not start"
  # l2 parked frees its unit, which a new runner session then took: 6 of 6 again
  started_item l3 lab:game-agent-l3 run area-l3
  echo game-agent-l3 >> "$NOTES_FIXTURE/tmux.sessions.lab"
  : > "$NOTES_FIXTURE/calls.log"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_not_called 'claude-acct unpark'
}
