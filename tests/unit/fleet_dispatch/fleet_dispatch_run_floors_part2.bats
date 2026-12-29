#!/usr/bin/env bats
# A part of fleet_dispatch_run_floors.bats (see its header), split so CI shards can spread them (ar-5740).
# The setup and fixtures all use are in fleet_dispatch_run_floors.bash beside it.
# shard-seconds: 122 (main run 48349454627's per-test JUnit times for these tests, after the ar-8486 split; tests/shard.sh reads it until main's table lists this file)

load 'fleet_dispatch_run_floors'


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
  assert_equal "$(qfield "$(qitem queued sp-joined)" tags)" "sprint"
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
  units_left 0; dispatch_sessions 3
  local old; old=$(date -u -d '-3 hours' +%Y-%m-%dT%H:%M:%SZ)
  queued_item p high "$old"
  run starved_run
  assert_success
  assert_output --partial 'held by a full fleet'
  plan_queued pa '- [ ] one'
  sed -i "s/^queued: .*/queued: $old/" "$AGENT_QUEUE_DIR"/queued/*-pa-p1.md
  run starved_run
  assert_success
  assert_output --partial 'held by a full fleet'
  # Negative control: with a unit free, the same old phase starves at once.
  units_left 1
  run starved_run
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

