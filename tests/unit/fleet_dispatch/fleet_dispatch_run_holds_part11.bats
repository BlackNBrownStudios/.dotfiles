#!/usr/bin/env bats
# A part of fleet_dispatch_run_holds.bats (see its header), split so each part fits one pool shard, under tests/shard.sh's SHARD_POOL_SECONDS (ar-8486).
# shard-seconds: 160 (main run 48349454627's per-test JUnit times for these tests; tests/shard.sh reads it until main's table lists this file)

load 'fleet_dispatch_run_holds'


@test "min_live: with no minimum the light item starts past the heavy one that does not fit (negative control)" {
  five_of_six_units
  min_live_classes 0
  agent-queue add --project game --slug big-game --priority high --tags gamework --weight heavy "big game"
  agent-queue add --project game --slug small-rest --priority high --weight light "small rest"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  [ -n "$(qitem running small-rest)" ] || fail "the light item did not start"
  [ -n "$(qitem queued big-game)" ] || fail "the heavy item started past the unit budget"
}


@test "min_live: a class at its minimum of live sessions keeps no units" {
  five_of_six_units
  min_live_classes 1
  sed -i '/^mode:/a tags: gamework' "$AGENT_QUEUE_DIR"/running/*-l1.md
  agent-queue add --project game --slug big-game --priority high --tags gamework --weight heavy "big game"
  agent-queue add --project game --slug small-rest --priority high --weight light "small rest"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  [ -n "$(qitem running small-rest)" ] || fail "the light item waited for a class already at its minimum"
}


# 2026-11-23: the judge ran only inside the board fill, so a pass a gate held judged nothing and
# 1,855 rows waited unjudged behind a flapping k3s red and the load gate.
@test "a pass a gate holds still judges the new rows, and starts nothing" {
  game_ready
  row game human 'add a new map' "- [ ] add a new map $T"
  stub fleet-assess '[ "$1" = --github ] && echo "github: 10/5000 REST calls left, resets 13:00, LOW"; exit 0'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'LOW'
  assert_called 'judge called'
  assert_not_called 'wt new'
}

# 2026-12-18 (ar-4935, the human): a sprint orders the queue and holds no slots. Its rows go first, ahead
# of a higher non-sprint item, and with every other row of it running none waits for one to end.
@test "a sprint item starts before a non-sprint one with no slot held idle" {
  project game beta "$SANDBOX/repos/game"
  project app beta "$SANDBOX/repos/app"
  local i first
  for i in 1 2 3; do
    started_item "sp-$i" "lab:game-agent-l$i" '' '' "board:game:sp-$i"
    sed -i "/^mode:/a tags: sprint" "$AGENT_QUEUE_DIR"/running/*-sp-$i.md
    sed -i 's/^agent: claude/agent: claude\nby: dispatch/' "$AGENT_QUEUE_DIR"/running/*-sp-$i.md
  done
  printf 'game-agent-l1\ngame-agent-l2\ngame-agent-l3\n' > "$NOTES_FIXTURE/tmux.sessions.lab"
  # The feed of a sprint locked before slots went still says 3; it holds nothing.
  jq -nc '[{project: "game", queued: false, slots: 3,
    tasks: ([range(1; 4) | {id: "sp-\(.)", state: "doing"}] + [{id: "sp-4", state: "open"}])}]' > "$NOTES_FIXTURE/board.sprints"
  agent-queue add --project app --slug fix-app --priority high "fix the app" >/dev/null
  agent-queue add --project game --slug sp-4 --priority low --tags sprint --from board:game:sp-4 "sprint row 4" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  refute_output --partial 'sprint slots'
  [ -n "$(qitem running sp-4)" ] || fail "the sprint row waited while its sprint ran 3 rows: $output"
  first=$(grep -m1 -oE 'started [^ ]+: [a-z]+: [a-z0-9-]+' <<<"$output")
  [[ "$first" == *": game: sp-4" ]] || fail "a non-sprint item started ahead of the sprint row: $first"
}
