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
  legacy_hold pa-p3 "after: pa-p2"   # waiting on pa-p2 (phases-resolve keeps an unmarked line's after: as filed, ar-10422; an (independent) line would clear it, ar-7789)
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
@test "floors obey load: over DISPATCH_MAX_LOAD a red, an open sprint's urgent row and an approved plan phase all wait; under it the red starts before a plain item" {
  project game beta "$SANDBOX/repos/game"
  acct alt:ok:/home/u/.claude-personal
  export DISPATCH_MAX_LOAD=1
  stub wt 'echo "wt $* :: $WT_NEW_CMD" >> "$NOTES_FIXTURE/calls.log"; echo "game-agent-1"'
  jq -nc '[{project: "game", queued: false, tasks: [{id: "sp-urg", state: "open"}]}]' > "$NOTES_FIXTURE/board.sprints"
  agent-queue add --project game --slug p --priority high "plain p" >/dev/null
  agent-queue add --project game --slug sp-urg --priority urgent --tags sprint --from board:game:sp-urg "sprint, urgent" >/dev/null
  plan_queued pa '- [ ] one'
  agent-queue add --project game --slug r --tags 'red cause:ab12' "fix r" >/dev/null
  echo "$(( $(nproc) * 2 )).00 1 1 1/1 1" > "$DISPATCH_LOADAVG"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'over the'
  refute_output --partial 'started queue item'
  assert_not_called 'wt new'
  # Negative control: the load under the line, the red goes first and the plain item waits for the next start.
  echo '0.10 0.10 0.10 1/1 1' > "$DISPATCH_LOADAVG"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_equal "$(grep -o 'started queue item [a-z0-9-]*' <<<"$output" | head -n 1)" 'started queue item r'
  refute_output --partial 'started queue item p '
}



@test "floors obey load: a critical CPU temperature holds a red like any start, and the skip names its temperature" {
  red_held_machine
  stub fleet-assess '[ "$1" = --watch-probe ] && { echo "HOLD tctl 105.0 C >= 100 C critical (load 0.5/24, tctl 105.0 C, mem 60% free, stall 0%)"; exit 1; }; [ "$1" = --github ] && echo "github: 4000/5000 REST calls left, resets 13:00"; exit 0'
  agent-queue add --project game --slug r --tags 'red cause:ab12' "fix r" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'fleet-assess says HOLD tctl 105.0 C >= 100 C critical'
  assert_not_called 'wt new'
}



@test "floors obey load: agent-hold and an account in its reserve hold a red" {
  red_held_machine
  echo '0.10 0.10 0.10 1/1 1' > "$DISPATCH_LOADAVG"
  stub fleet-assess '[ "$1" = --github ] && echo "github: 4000/5000 REST calls left, resets 13:00"; exit 0'
  agent-queue add --project game --slug r --tags 'red cause:ab12' "fix r" >/dev/null
  stub agent-hold '[ "$2" = dispatch ] && exit 1; exit 0'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_not_called 'wt new'
  stub agent-hold 'exit 0'
  acct main:reserve
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'inside the last 15% kept for the human'
  assert_not_called 'wt new'
}



@test "starved: held by load names the human's urgent items and approved plan phases that wait on it" {
  project game beta "$SANDBOX/repos/game"
  acct alt:ok:/home/u/.claude-personal   # room: a load hold, not an account one
  echo "$(( $(nproc) * 2 )).00 1 1 1/1 1" > "$DISPATCH_LOADAVG"
  local old; old=$(date -u -d '-3 hours' +%Y-%m-%dT%H:%M:%SZ)
  queued_item mine urgent "$old"
  plan_queued pa '- [ ] one'
  sed -i "s/^queued: .*/queued: $old/" "$AGENT_QUEUE_DIR"/queued/*-pa-p1.md
  run cmd_starved
  assert_failure
  assert_output --partial "and the human's urgent items wait on it:"
  assert_output --partial 'mine (urgent from the human'
  assert_output --partial 'pa-p1 (a ready phase of a plan the human approved'
  # With none of the human's left, load holding the rest is no starvation.
  agent-queue move mine done --status cancelled --why test >/dev/null
  agent-queue move pa-p1 done --status cancelled --why test >/dev/null
  queued_item plain high "$old"
  run cmd_starved
  assert_output --partial 'so nothing is starved'
}



@test "sprint top-up: an urgent sprint row still on the board is queued ahead of the queue pass, and a full pace target holds its start" {
  full_fleet
  row game human sp-1 "- [ ] fix(game): boss soft-locks #urgent $T <!-- id:sp-1 -->"
  verdict game human sp-1 dispatch S 1 boss
  # Negative control: a row off the sprint, which the sprint top-up leaves to the pass's own promote.
  row game human sp-2 "- [ ] fix(game): menu flicker #urgent $T <!-- id:sp-2 -->"
  verdict game human sp-2 dispatch S 1 menu
  jq -nc '[{project: "game", queued: false, tasks: [{id: "sp-1", state: "open"}]}]' > "$NOTES_FIXTURE/board.sprints"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'queued 1 dispatchable row(s) of the open sprint ahead of the queue pass'
  [ -n "$(qitem queued sp-1)" ] || fail "the open sprint's row was not queued"
  grep -q '^tags:.*sprint' "$(qitem queued sp-1)" || fail "the sprint row's item has no sprint tag"
  [ -n "$(qitem queued sp-2)" ] || fail "the pass's promote did not queue the off-sprint row"
  ! grep -q '^tags:.*sprint' "$(qitem queued sp-2)" || fail "the off-sprint row was queued as a sprint row"
  refute_output --partial 'started queue item sp-1'
}
