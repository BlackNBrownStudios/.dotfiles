#!/usr/bin/env bats
# A part of fleet_dispatch_run_floors.bats (see its header), split so CI shards can spread them (ar-8405).
# The setup and fixtures all of them use are in fleet_dispatch_run_floors.bash beside it.
# shard-seconds: 168 (main run 48349454627's per-test JUnit times for these tests, after the ar-8486 split; tests/shard.sh reads it until main's table lists this file)

load 'fleet_dispatch_run_floors'


@test "human floor: a phase of a plan that was superseded after it queued does not start (ar-3466)" {
  pace_shut
  plan_queued pa '- [ ] one'
  plan_queued pb '- [ ] one'
  sed -i '1a\\nSuperseded by #42' "$SANDBOX/pa.md"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'started queue item pb-p1 on the human floor'
  refute_output --partial 'started queue item pa-p1'
}


@test "human floor: a phase an after: or a tag holds does not start on it, nor one a machine filer queued" {
  pace_shut
  plan_queued pa '- [x] one\n- [ ] two\n- [ ] three'
  legacy_hold pa-p3 "after: pa-p2"   # waiting on pa-p2, as its line says (an (independent) line would clear this: phases-resolve, ar-7789)
  legacy_hold pa-p2 "tags: at:$(date -d tomorrow +%F)T09:00"
  plan_queued pm '- [ ] one' --from auto:plans --tags ui
  agent-queue set pm-p1 tags= >/dev/null
  plan_queued pb '- [ ] one'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'started queue item pb-p1 on the human floor'
  refute_output --partial 'started queue item pa-p'
  refute_output --partial 'started queue item pm-p1'
}


# 2026-11-20: at load 29.6 to 77 on 28 cores the load gate held every approved plan phase for a day,
# so the human chose a floor of 2 plan starts past load, as reds have (ask GwQIYE a).
@test "plan load floor: past load and a fleet-assess HOLD on load an approved plan phase starts; a plain urgent or low item does not" {
  plan_load_held_machine
  agent-queue add --project game --slug lo --priority low "plain low" >/dev/null
  agent-queue add --project game --slug hu --priority urgent "human urgent" >/dev/null
  plan_queued pa '- [ ] one'
  # Negative control first: the floor off, the same machine starts nothing.
  DISPATCH_PLAN_LOAD_FLOOR=0 run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'fleet-assess says HOLD'
  assert_not_called 'wt new'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'only approved plan phases start, on the plan load floor (DISPATCH_PLAN_LOAD_FLOOR=2)'
  assert_output --partial 'started queue item pa-p1 on the human floor, past the weekly pace: a ready phase of a plan the human approved, past '
  assert_output --partial 'on the plan load floor (DISPATCH_PLAN_LOAD_FLOOR=2)'
  refute_output --partial 'started queue item lo'
  refute_output --partial 'started queue item hu'
}


@test "plan load floor: memory over its mark beside load, which fleet-assess's verdict names first, still holds an approved plan phase" {
  plan_load_held_machine
  export PROBE_MEM="HOLD memory 5% free < 10%"
  plan_queued pa '- [ ] one'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'fleet-assess says HOLD'
  assert_not_called 'wt new'
}


@test "plan load floor: it counts live plan phases and this pass's plan starts; past it the machine gates hold again" {
  plan_load_held_machine
  export DISPATCH_PLAN_LOAD_FLOOR=1
  plan_queued pa '- [ ] one'
  plan_queued pb '- [ ] one'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'started queue item pa-p1 on the human floor'
  assert_output --partial 'the pass stops after 1 started'
  refute_output --partial 'started queue item pb-p1'
  # A live approved plan phase the runner started fills the floor: nothing starts past load.
  agent-queue move pa-p1 done --status cancelled --why test >/dev/null
  started_item l1 "lab:game-agent-l1" run area-l1
  sed -i "/^mode:/a plan: $SANDBOX/pl.md\nby: dispatch" "$AGENT_QUEUE_DIR"/running/*-l1.md
  printf 'game-agent-l1\n' > "$NOTES_FIXTURE/tmux.sessions.lab"
  rm -f "$NOTES_FIXTURE/calls.log"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_not_called 'wt new'
}


@test "plan load floor: open only on a PLAN_PASS start, under DISPATCH_PLAN_LOAD_FLOOR counting live plan phases and this pass's" {
  live_plans() { printf '%s\n' "${LIVE[@]}"; }
  export DISPATCH_PLAN_LOAD_FLOOR=2
  LIVE=(a); PLAN_PASS=1 run plan_load_floor_open; assert_success
  LIVE=(a b); PLAN_PASS=1 run plan_load_floor_open; assert_failure
  LIVE=(a); PLAN_STARTED=1 PLAN_PASS=1 run plan_load_floor_open; assert_failure
  LIVE=(); PLAN_PASS=0 run plan_load_floor_open; assert_failure
  LIVE=(); DISPATCH_PLAN_LOAD_FLOOR=0 PLAN_PASS=1 run plan_load_floor_open; assert_failure
}
