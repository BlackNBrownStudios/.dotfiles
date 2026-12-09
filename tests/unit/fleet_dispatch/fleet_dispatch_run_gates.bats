#!/usr/bin/env bats
# fleet-dispatch, a `run` pass against its gates and pacing: presence, committed rows, the gate read before each start, canaries in queue order and the canary top-up.
# One of the tests/unit/fleet_dispatch/*.bats files, split so CI shards can spread them;
# the fixtures and setup they share are in common.bash beside it.

load 'common'
load 'fleet_dispatch_run_gates'


@test "room gone by the start: BLOCKED names the closest account and how far past its pace, from room's own line" {
  game_ready
  # the pace target's and the gate's asks find room; the start's ask, a moment later, finds none
  acct alt:ok:/home/u/.claude-personal
  mv "$NOTES_FIXTURE/acct.json" "$NOTES_FIXTURE/acct.0.json"
  cp "$NOTES_FIXTURE/acct.0.json" "$NOTES_FIXTURE/acct.1.json"
  acct "alt:pace:/home/u/.claude-personal:1 point over its weekly pace (15% used, 9% of its week gone, 5 points of slack)"
  stub wt 'echo "wt $* :: $WT_NEW_CMD" >> "$NOTES_FIXTURE/calls.log"; echo "game-agent-1"'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'no account has room; alt is the closest, 1 point over its weekly pace (15% used, 9% of its week gone, 5 points of slack), and no queue item has a source with room'
  assert_equal "$(outcome)" BLOCKED
  assert_not_called 'wt new'
}


# 2026-11-18: a present trickle of 4 board starts an hour beside the spend-elastic pace target held a
# day of board work from draining while the human was here. A board item now starts under the same
# gates as any queue item, here or away.
@test "run while the human is here starts board items while the pace target has room, and holds them when it has none" {
  game_ready
  row game human 'second row' "- [ ] second row #high $T"
  verdict game human 'second row' dispatch S 1 other
  stub fleet-presence 'echo "here 3 desktop"'
  export DISPATCH_PER_PASS=3 ACCT_FLEET_CAP=6
  fleet_state 8
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'at 8 live sessions, the pace target is 6, starting nothing'
  assert_not_called 'wt new'
  fleet_state 0
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_equal "$(grep -c 'wt new' "$NOTES_FIXTURE/calls.log")" 2
  assert_equal "$(outcome)" WORKED
  refute grep -q 'present start' "$FLEET_DISPATCH_JOURNAL"
}


@test "run at or over DISPATCH_LOW_WATER, with the cleanup floor off, promotes no plain row, and 0 promotes one only for an empty queue" {
  game_ready
  export DISPATCH_PER_PASS=1 DISPATCH_LOW_WATER=2
  agent-queue add --project game --slug one "one"
  agent-queue add --project game --slug two "two"
  agent-queue add --project game --slug three "three"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  refute_output --partial 'low water'
  assert_not_called 'judge called'
  [ -z "$(qitem queued gm-1)" ] || fail "the board was read over the low water"
  export DISPATCH_LOW_WATER=0
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  [ -z "$(qitem queued gm-1)" ] || fail "low water 0 read the board with items runnable"
}
