#!/usr/bin/env bats
# A part of fleet_dispatch_run_floors.bats (see its header), split so each part fits one pool shard, under tests/shard.sh's SHARD_POOL_SECONDS (ar-8486).
# shard-seconds: 168 (main run 48349454627's per-test JUnit times for these tests; tests/shard.sh reads it until main's table lists this file)

load 'fleet_dispatch_run_floors'


@test "starved: held by load counts the approved plan phases that wait on it beside the plan load floor" {
  plan_load_held_machine
  acct alt:ok:/home/u/.claude-personal   # room: a load hold, not an account one
  local old; old=$(date -u -d '-3 hours' +%Y-%m-%dT%H:%M:%SZ)
  queued_item mine urgent "$old"
  run cmd_starved
  assert_failure
  assert_output --partial "the human's urgent items wait on it (0 approved plan phase(s) wait on load; the plan load floor has 0 of DISPATCH_PLAN_LOAD_FLOOR=2 live)"
  plan_queued pa '- [ ] one'
  sed -i "s/^queued: .*/queued: $old/" "$AGENT_QUEUE_DIR"/queued/*-pa-p1.md
  run cmd_starved
  assert_failure
  assert_output --partial '(1 approved plan phase(s) wait on load; the plan load floor has 0 of'
  assert_output --partial 'pa-p1 (a ready phase of a plan the human approved'
  # The plan load floor full: the plan phase waits on the human's bound, only the plain urgent item is starved.
  live_plans() { printf 'a\nb\n'; }
  run cmd_starved
  assert_failure
  assert_output --partial '(1 approved plan phase(s) wait on load; the plan load floor has 2 of DISPATCH_PLAN_LOAD_FLOOR=2 live):'
  refute_output --partial 'pa-p1 (a ready phase'
  assert_output --partial 'mine (urgent from the human'
  # With only the plan phase left, nothing is starved.
  agent-queue move mine done --status cancelled --why test >/dev/null
  run cmd_starved
  assert_output --partial 'so nothing is starved (1 approved plan phase(s) wait on load; the plan load floor has 2 of'
}


@test "sprint floor: an urgent sprint item starts past a full pace target, a plain one of the sprint and an urgent one off it wait" {
  full_fleet
  jq -nc '[{project: "game", queued: false, tasks: [{id: "sp-high", state: "open"}, {id: "sp-urg", state: "open"}]}]' > "$NOTES_FIXTURE/board.sprints"
  agent-queue add --project game --slug off --priority urgent --from board:game:off "urgent, not in a sprint" >/dev/null
  agent-queue add --project game --slug sp-high --priority high --tags sprint --from board:game:sp-high "sprint, high" >/dev/null
  agent-queue add --project game --slug sp-urg --priority urgent --tags sprint --from board:game:sp-urg "sprint, urgent" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'started queue item sp-urg on the sprint floor, past the pace target: an urgent row of the open sprint'
  refute_output --partial 'started queue item sp-high'
  assert_output --partial 'at 8 live sessions, the pace target is 6, starting nothing'
}


@test "sprint floor: an urgent sprint row still on the board is queued and starts past a full pace target the same pass" {
  full_fleet
  row game human sp-1 "- [ ] fix(game): boss soft-locks #urgent $T <!-- id:sp-1 -->"
  verdict game human sp-1 dispatch S 1 boss
  # Negative control: no open sprint, so the row stays on the board behind the full target. The low-water
  # top-up promotes rows whatever holds starts, so it runs at 0 here; the sprint floor sizes from it, so only here.
  DISPATCH_LOW_WATER=0 run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  refute_output --partial 'on the sprint floor'
  [ -z "$(qitem queued sp-1)" ] || fail "the row was queued with no sprint open"
  jq -nc '[{project: "game", queued: false, tasks: [{id: "sp-1", state: "open"}]}]' > "$NOTES_FIXTURE/board.sprints"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'queued 1 dispatchable row(s) of the open sprint ahead of the queue pass'
  assert_output --partial 'started queue item sp-1 on the sprint floor'
}


# 2026-12-08: razer-laptop held 7 to 10 run units against its holder cap of 6 for 245 of 1283 min, the floors' starts passing the cap.
@test "memory room: with none here a sprint floor start places on a worker or waits, and a red no worker may run waits too (ar-7433 P6)" {
  full_fleet
  # Preempt would take the urgent item first and place it on the worker with no floor named; this test is the sprint floor's.
  export DISPATCH_PREEMPT=0
  # Half a session above the 20% floor.
  printf 'MemTotal: 10485760 kB\nMemAvailable: 2621440 kB\n' > "$DISPATCH_MEMINFO"
  jq -nc '[{project: "game", queued: false, tasks: [{id: "sp-urg", state: "open"}]}]' > "$NOTES_FIXTURE/board.sprints"
  agent-queue add --project game --slug sp-urg --priority urgent --tags sprint --from board:game:sp-urg "sprint, urgent" >/dev/null
  # No worker takes it, so the floor's start waits rather than start here past the memory room.
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  refute_output --partial 'started queue item sp-urg'
  assert_not_called 'wt new'
  # A worker with room takes it.
  worker '2.0 16 1 50' true
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'started queue item sp-urg on razer-laptop on the sprint floor'
  assert_called "wt new --host razer-laptop --server lab --detach -c $SANDBOX/repos/game :: AGENT_QUEUE_ITEM=sp-urg"
  # A red stays on this machine (host_agent), and the red floor waits for its memory as any start here does.
  export DISPATCH_RED_FLOOR=1
  agent-queue add --project game --slug r1 --tags 'red cause:a' "fix r1" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  refute_output --partial 'started queue item r1'
  # NEGATIVE CONTROL: with room for a session here, the red floor starts it here, never on the worker.
  printf 'MemTotal: 10485760 kB\nMemAvailable: 3670016 kB\n' > "$DISPATCH_MEMINFO"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'started queue item r1 on the red floor'
  run grep -c 'host razer-laptop.*AGENT_QUEUE_ITEM=r1' "$NOTES_FIXTURE/calls.log"
  assert_output 0
}
