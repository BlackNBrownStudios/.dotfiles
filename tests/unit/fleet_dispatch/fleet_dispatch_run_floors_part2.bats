#!/usr/bin/env bats
# A part of fleet_dispatch_run_floors.bats (see its header), split so CI shards can spread them (ar-5740).
# The setup and fixtures all use are in fleet_dispatch_run_floors.bash beside it.
# shard-seconds: 122 (main run 48349454627's per-test JUnit times for these tests, after the ar-8486 split; tests/shard.sh reads it until main's table lists this file)

load 'fleet_dispatch_run_floors'


@test "sprint floor: DISPATCH_SPRINT_FLOOR live urgent sprint items fill it, and 0 turns it off" {
  full_fleet
  export DISPATCH_SPRINT_FLOOR=1
  started_item l1 "lab:game-agent-l1" run area-l1
  sed -i "/^mode:/a tags: sprint" "$AGENT_QUEUE_DIR"/running/*-l1.md
  sed -i 's/^priority: .*/priority: urgent/; s/^agent: claude/agent: claude\nby: dispatch/' "$AGENT_QUEUE_DIR"/running/*-l1.md
  printf 'game-agent-l1\n' > "$NOTES_FIXTURE/tmux.sessions.lab"
  jq -nc '[{project: "game", queued: false, tasks: [{id: "sp-urg", state: "open"}]}]' > "$NOTES_FIXTURE/board.sprints"
  agent-queue add --project game --slug sp-urg --priority urgent --tags sprint --from board:game:sp-urg "sprint, urgent" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  refute_output --partial 'on the sprint floor'
  DISPATCH_SPRINT_FLOOR=0 run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  refute_output --partial 'on the sprint floor'
  # Negative control: the live one gone, the floor has a slot and the item starts.
  : > "$NOTES_FIXTURE/tmux.sessions.lab"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'started queue item sp-urg on the sprint floor'
}


@test "sprint tag sync: a queued item loses sprint when its row leaves the sprint or it closes, gains sprint when it joins, and keeps tags if the board read fails" {
  full_fleet
  agent-queue add --project game --slug sp-left --priority urgent --tags "sprint foo" --from board:game:sp-left "left sprint" >/dev/null
  agent-queue add --project game --slug sp-closed --priority high --tags sprint --from board:game:sp-closed "sprint closed" >/dev/null
  agent-queue add --project game --slug sp-joined --priority urgent --from board:game:sp-joined "joined sprint" >/dev/null
  # sp-joined is in the open sprint; sp-left and sp-closed are not.
  jq -nc '[{project: "game", queued: false, tasks: [{id: "sp-joined", state: "open"}]}]' > "$NOTES_FIXTURE/board.sprints"
  assert_equal "$(qfield "$(qitem queued sp-closed)" tags)" "sprint"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'queue item sp-closed: removed sprint tag (game:sp-closed left the open sprint)'
  assert_output --partial 'queue item sp-left: removed sprint tag'
  assert_output --partial 'started queue item sp-joined on the sprint floor'
  refute_output --partial 'started queue item sp-left'
  assert_equal "$(qfield "$(qitem queued sp-left)" tags)" "foo"
  assert_equal "$(qfield "$(qitem queued sp-closed)" tags)" ""
  # When the board read fails, sync_sprint_tags leaves existing sprint tags untouched.
  agent-queue set sp-closed tags=sprint >/dev/null
  stub notes 'exit 1'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_equal "$(qfield "$(qitem queued sp-closed)" tags)" "sprint"
  # An empty read that exits 0 is a failed one too.
  stub notes 'exit 0'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  refute_output --partial 'removed sprint tag'
  assert_equal "$(qfield "$(qitem queued sp-closed)" tags)" "sprint"
}


@test "starved: an approved plan's ready phase behind a full fleet is held like a plain high one, not starved" {
  full_fleet
  local old; old=$(date -u -d '-3 hours' +%Y-%m-%dT%H:%M:%SZ)
  queued_item p high "$old"
  run cmd_starved
  assert_success
  assert_output --partial 'held by a full fleet'
  plan_queued pa '- [ ] one'
  sed -i "s/^queued: .*/queued: $old/" "$AGENT_QUEUE_DIR"/queued/*-pa-p1.md
  run cmd_starved
  assert_success
  assert_output --partial 'held by a full fleet'
  # Negative control: under the target, the same old phase starves at once.
  fleet_state 0
  run cmd_starved
  assert_failure
  assert_output --partial 'pa-p1 (high'
}


@test "a floor start takes an account with room before a better-ranked one past its pace" {
  project game beta "$SANDBOX/repos/game"
  agent-queue add --project game --slug hu --priority urgent "human urgent" >/dev/null
  acct alt:pace:/home/u/.claude-personal bnb:ok:/home/u/.claude-bnb
  stub wt 'echo "wt $* :: $WT_NEW_CMD" >> "$NOTES_FIXTURE/calls.log"; echo "game-agent-1"'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'started queue item hu'
  assert_called 'CLAUDE_CONFIG_DIR=/home/u/.claude-bnb claude --model'
  assert_not_called 'CLAUDE_CONFIG_DIR=/home/u/.claude-personal claude'
}


@test "red floor: a red starts past fleet-assess HOLD, load and the weekly pace; a plain item does not" {
  red_held_machine
  agent-queue add --project game --slug p --priority urgent "plain p" >/dev/null
  agent-queue add --project game --slug r --tags 'red cause:ab12' "fix r" >/dev/null
  # Negative control first: no red floor, the same machine starts nothing.
  export DISPATCH_RED_FLOOR=0
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'fleet-assess says HOLD'
  assert_not_called 'wt new'
  export DISPATCH_RED_FLOOR=2
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'started queue item r on the red floor (DISPATCH_RED_FLOOR=2)'
  refute_output --partial 'started queue item p'
  assert_called 'account=alt'
  assert_equal "$(outcome)" WORKED
}


# 2026-11-25: tuf-b550 powered off at 110 C; a critical CPU temperature is the one HOLD no floor goes past (ar-6357).
@test "red floor: a critical CPU temperature still holds a red, and the skip names its temperature" {
  red_held_machine
  stub fleet-assess '[ "$1" = --watch-probe ] && { echo "HOLD tctl 105.0 C >= 100 C critical (load 0.5/24, tctl 105.0 C, mem 60% free, stall 0%)"; exit 1; }; [ "$1" = --github ] && echo "github: 4000/5000 REST calls left, resets 13:00"; exit 0'
  agent-queue add --project game --slug r --tags 'red cause:ab12' "fix r" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'fleet-assess says HOLD tctl 105.0 C >= 100 C critical'
  refute_output --partial 'on the red floor (DISPATCH_RED_FLOOR=2)'
  assert_not_called 'wt new'
}
