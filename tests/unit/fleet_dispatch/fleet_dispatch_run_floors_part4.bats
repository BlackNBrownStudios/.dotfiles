#!/usr/bin/env bats
# A part of fleet_dispatch_run_floors.bats (see its header), split so each part fits one pool shard, under tests/shard.sh's SHARD_POOL_SECONDS (ar-8486).
# shard-seconds: 123 (main run 48349454627's per-test JUnit times for these tests; tests/shard.sh reads it until main's table lists this file)

load 'fleet_dispatch_run_floors'


@test "red floor: a fleet past its pace target still starts a red, a tripped watch's first, up to the floor; a plain item waits" {
  # 2026-11-12: 58 live sessions against a target of 30 returned NOOP before the red floor, and no red started for 21h.
  project game beta "$SANDBOX/repos/game"
  export ACCT_FLEET_CAP=6 DISPATCH_RED_FLOOR=1 DISPATCH_PER_PASS=3
  fleet_state 8
  agent-queue add --project game --slug p --priority high "plain p" >/dev/null
  agent-queue add --project game --slug r1 --tags 'red cause:a' "fix r1" >/dev/null
  agent-queue add --project game --slug r2 --tags 'red cause:b' "fix r2" >/dev/null
  agent-queue add --project game --slug w1 --tags 'red watch cause:c' "check(watch): w1 tripped" >/dev/null
  # Negative control first: no red floor, the full fleet starts nothing.
  DISPATCH_RED_FLOOR=0 run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'at 8 live sessions, the pace target is 6, starting nothing'
  assert_not_called 'wt new'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'pace target: 8 live sessions, the pace target is 6; red items start on the red floor (DISPATCH_RED_FLOOR=1, plus 1 for tripped watches)'
  assert_equal "$(grep -o 'started queue item [a-z0-9]*' <<<"$output" | head -n 1)" 'started queue item w1'
  assert_output --partial 'started queue item r1 on the red floor'
  refute_output --partial 'started queue item r2'
  refute_output --partial 'started queue item p'
  assert_equal "$(outcome)" WORKED
}


@test "red floor: an urgent item no runner session can be parked for does not hold a red at a full fleet" {
  # 2026-11-13: three heavy urgent items waited on run units every pass, and the pass returned there,
  # before the red floor, so 13 watch reds stayed queued all day.
  project game beta "$SANDBOX/repos/game"
  export ACCT_FLEET_CAP=6 DISPATCH_RED_FLOOR=1 DISPATCH_PER_PASS=3
  fleet_state 8
  agent-queue add --project game --slug big --priority urgent --weight heavy "big urgent" >/dev/null
  agent-queue add --project game --slug r1 --tags 'red cause:a' "fix r1" >/dev/null
  # Negative control first: no red floor, the urgent item waits and nothing starts.
  DISPATCH_RED_FLOOR=0 run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'run units: big (heavy needs 2 run units, 0 free)'
  assert_not_called 'wt new'
  assert_equal "$(outcome)" NOOP
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'started queue item r1 on the red floor'
  refute_output --partial 'started queue item big'
  assert_equal "$(outcome)" WORKED
}


@test "red floor: a fleet past its pace target with its live reds at the floor starts nothing" {
  project game beta "$SANDBOX/repos/game"
  export ACCT_FLEET_CAP=6 DISPATCH_RED_FLOOR=2 DISPATCH_PER_PASS=3
  fleet_state 8
  local s
  for s in l1 l2; do
    started_item "$s" "lab:game-agent-$s" run "area-$s"
    sed -i "/^mode:/a tags: red cause:$s" "$AGENT_QUEUE_DIR"/running/*-"$s".md
  done
  printf 'game-agent-l1\ngame-agent-l2\n' > "$NOTES_FIXTURE/tmux.sessions.lab"
  agent-queue add --project game --slug r1 --tags 'red cause:a' "fix r1" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'at 8 live sessions, the pace target is 6, starting nothing'
  assert_not_called 'wt new'
  # Negative control: one live red fewer opens a slot, and r1 starts on it.
  printf 'game-agent-l1\n' > "$NOTES_FIXTURE/tmux.sessions.lab"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'started queue item r1 on the red floor'
}


@test "red floor: a gated floor whose red does not fit the run units left settles NOOP, not BLOCKED (ar-4951)" {
  # ar-4890: a red floor that started nothing went on to the gate's BLOCKED, so a pass with every run
  # unit but one taken read as a stall on fleet-liveness. Too heavy for the units left is a full fleet.
  red_held_machine
  five_of_six_units
  agent-queue add --project game --slug r --weight heavy --tags 'red cause:ab12' "fix r" >/dev/null
  # Negative control first: no red floor, the gate holds a red that could start, and that is BLOCKED.
  DISPATCH_RED_FLOOR=0 run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_not_called 'wt new'
  assert_equal "$(outcome)" BLOCKED
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'red items start on the red floor'
  assert_output --partial 'heavy needs 2 run units, 1 free'
  assert_not_called 'wt new'
  assert_equal "$(outcome)" NOOP
}


@test "red floor: it counts this pass's red starts, and past it the machine gates hold again" {
  red_held_machine
  export DISPATCH_RED_FLOOR=1
  agent-queue add --project game --slug r1 --tags 'red cause:a' "fix r1" >/dev/null
  agent-queue add --project game --slug r2 --tags 'red cause:b' "fix r2" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'started queue item r1 on the red floor'
  assert_output --partial 'the pass stops after 1 started'
  refute_output --partial 'started queue item r2'
}


@test "red floor: open only for a red start, under DISPATCH_RED_FLOOR counting live reds and this pass's" {
  live_reds() { printf '%s\n' "${LIVE[@]}"; }
  export DISPATCH_RED_FLOOR=2
  LIVE=(a); RED_PASS=1 run red_floor_open; assert_success
  LIVE=(a b); RED_PASS=1 run red_floor_open; assert_failure
  LIVE=(a); RED_STARTED=1 RED_PASS=1 run red_floor_open; assert_failure
  LIVE=(); RED_PASS=0 run red_floor_open; assert_failure
  LIVE=(); DISPATCH_RED_FLOOR=0 RED_PASS=1 run red_floor_open; assert_failure
}


@test "red floor: each tripped watch's red item adds a slot, and starts ahead of the other reds" {
  red_held_machine
  export DISPATCH_RED_FLOOR=1
  agent-queue add --project game --slug r1 --tags 'red cause:a' "fix r1" >/dev/null
  agent-queue add --project game --slug r2 --tags 'red cause:b' "fix r2" >/dev/null
  agent-queue add --project game --slug w1 --tags 'red watch cause:c' "check(watch): w1 tripped" >/dev/null
  agent-queue add --project game --slug w2 --tags 'red watch cause:d' "check(watch): w2 tripped" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'plus 2 for tripped watches'
  assert_output --partial 'started queue item w1 on the red floor'
  assert_output --partial 'started queue item w2 on the red floor'
  assert_output --partial 'started queue item r1 on the red floor'
  refute_output --partial 'started queue item r2'
  assert_equal "$(grep -o 'started queue item [a-z0-9]*' <<<"$output" | head -n 1)" 'started queue item w1'
}


@test "red floor: the watch slots count running and unheld queued watch reds only, and a floor of 0 is off for them too" {
  live_reds() { printf '%s\n' "${LIVE[@]}"; }
  export DISPATCH_RED_FLOOR=2
  LIVE=(a b c); RED_WATCH=2 RED_PASS=1 run red_floor_open; assert_success
  LIVE=(a b c d); RED_WATCH=2 RED_PASS=1 run red_floor_open; assert_failure
  LIVE=(); RED_WATCH=3 DISPATCH_RED_FLOOR=0 RED_PASS=1 run red_floor_open; assert_failure
  agent-queue add --project game --slug w1 --tags 'red watch cause:c' "check(watch): w1 tripped" >/dev/null
  agent-queue add --project game --slug r1 --tags 'red cause:a' "fix r1" >/dev/null
  agent-queue add --project game --slug p1 --tags 'watch' "plain p1" >/dev/null
  legacy w2 "after: r1" --project game --tags 'red watch cause:d' "check(watch): w2 tripped"
  run watch_reds
  assert_output 1
  agent-queue() { echo 'agent-queue: the queue is locked by another writer' >&2; return 1; }
  run watch_reds
  assert_output 0
}
