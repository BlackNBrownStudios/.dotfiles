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


# ar-6531: agent-runtime read 77% of starts against its cap (2026-11-25) with no way to see which door
# each start came through. SHARE_JQ is the one home of what counts; share_door_of names the door.
@test "project share: share_door_of names each start's door; red, continuation, a sourced canary and the human's own pass a full share, a plain item, an agent's #requested and a Claude canary are held and start only as let-go" {
  local it want got
  share_state() { :; }
  SHARE_STATE='{"full":true,"total":2,"projects":{"game":{"cap":30,"n":2,"full":true}},"sourced":["agy"]}'
  while IFS='|' read -r want it; do
    got=$(share_door_of "$it")
    [ "$got" = "$want" ] || fail "door of $it: wanted $want, got $got"
    if [ "$want" = let-go ]; then
      [[ "$(share_why "$it")" == "project share: "* ]] || fail "a gated item passed the full share: $it"
    else
      [ -z "$(share_why "$it")" ] || fail "a $want item was held: $(share_why "$it")"
    fi
  done <<'ITEMS'
red|{"slug":"a","project":"game","tags":"red watch"}
continuation|{"slug":"b","project":"game","pr":"o/game#1"}
continuation|{"slug":"b2","project":"game","requeued":"2026-11-29T10:00:00Z"}
canary|{"slug":"c","project":"game","from":"canary","tags":"canary","agent":"agy"}
let-go|{"slug":"d","project":"game","from":"canary","tags":"canary"}
let-go|{"slug":"e","project":"game","tags":"requested","asker":"agent"}
human|{"slug":"f","project":"game","tags":"requested"}
human|{"slug":"g","project":"game","priority":"urgent","from":"human"}
let-go|{"slug":"g2","project":"game","priority":"urgent","from":"session"}
let-go|{"slug":"h","project":"game","priority":"high","from":"board:ar-1"}
ITEMS
  [ "$(SPRINT_PASS=1 HUMAN_PASS=1 share_door_of '{"slug":"h","project":"game"}')" = sprint ] || fail "a sprint floor start is not sprint"
  [ "$(HUMAN_PASS=1 share_door_of '{"slug":"h","project":"game"}')" = "human floor" ] || fail "a human floor start is not human floor"
  [ "$(TRAINEE_PASS=1 share_door_of '{"slug":"h","project":"game"}')" = trainee ] || fail "a trainee floor start is not trainee"
  SHARE_STATE='{"full":false,"total":2,"projects":{"game":{"cap":90,"n":1,"full":false}}}'
  [ "$(share_door_of '{"slug":"h","project":"game"}')" = gated ] || fail "an item under its cap is not gated"
}


@test "project share: a pass's start records its door; headroom splits a project's starts by door, hand starts and --running adds on their own line; a requeue drops the door" {
  two_items
  share_history 1 1
  agent-queue add --project game --slug by-hand "a hand start" >/dev/null
  agent-queue move by-hand running >/dev/null; agent-queue set by-hand origin=hand >/dev/null
  export DISPATCH_PROJECT_SHARE=game:90
  run "$REPO_ROOT/.local/bin/fleet-dispatch" headroom
  assert_output --partial 'project share: game 2 of 3 items started in 24h'
  assert_output --partial '    through the cap: none; passed it: none'
  assert_output --partial '    outside a pass: hand 1, running add 1'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'started game-agent-1: game: fix-game'
  assert_equal "$(qfield "$(qitem running fix-game)" share_door)" gated
  run "$REPO_ROOT/.local/bin/fleet-dispatch" headroom
  assert_output --partial '    through the cap: gated 1; passed it: none'
  assert_output --partial '    outside a pass: hand 1, running add 1'
  # Back in the queue, the next start records its own door.
  agent-queue move fix-game queued >/dev/null
  assert_equal "$(qfield "$(qitem queued fix-game)" share_door)" ""
}


# A sprint locked `--slots N` (the feed's `slots`) runs at most N of its `sprint` items at once: the next waits
# for one to end, while another project's item takes the start; under the slots, or locked without them, it starts.
@test "sprint slots: a sprint running its 3 slots holds its 4th row; without slots, or under them, the row starts" {
  project game beta "$SANDBOX/repos/game"
  project app beta "$SANDBOX/repos/app"
  local i
  for i in 1 2 3; do
    started_item "sp-$i" "lab:game-agent-l$i" '' '' "board:game:sp-$i"
    sed -i "/^mode:/a tags: sprint" "$AGENT_QUEUE_DIR"/running/*-sp-$i.md
    sed -i 's/^agent: claude/agent: claude\nby: dispatch/' "$AGENT_QUEUE_DIR"/running/*-sp-$i.md
  done
  printf 'game-agent-l1\ngame-agent-l2\ngame-agent-l3\n' > "$NOTES_FIXTURE/tmux.sessions.lab"
  sprints() { jq -nc --argjson s "$1" '[{project: "game", queued: false, slots: $s,
    tasks: ([range(1; 4) | {id: "sp-\(.)", state: "doing"}] + [range(4; 6) | {id: "sp-\(.)", state: "open"}])}]' > "$NOTES_FIXTURE/board.sprints"; }
  sprints 3
  agent-queue add --project game --slug sp-4 --priority high --tags sprint --from board:game:sp-4 "sprint row 4" >/dev/null
  agent-queue add --project app --slug fix-app --priority low "fix the app" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run --dry-run
  assert_output --partial 'queue item sp-4 waits: sprint slots: the open sprint of game runs 3 of its 3 (notes projects --commit --slots)'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --regexp 'started [^ ]+: app: fix-app'
  refute_output --partial ': game: sp-4'
  [ -n "$(qitem queued sp-4)" ] || fail "the 4th sprint row started past the sprint's 3 slots"
  # Negative control: the same sprint locked without slots starts the row as before.
  sprints null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --regexp 'started [^ ]+: game: sp-4'
  refute_output --partial 'sprint slots'
  # Under its slots (2 of the 3 live), the next row starts.
  sprints 3
  printf 'game-agent-l1\ngame-agent-l2\n' > "$NOTES_FIXTURE/tmux.sessions.lab"
  agent-queue add --project game --slug sp-5 --priority high --tags sprint --from board:game:sp-5 "sprint row 5" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --regexp 'started [^ ]+: game: sp-5'
  # A red sprint row passes full slots, as it passes the project share.
  printf 'game-agent-l1\ngame-agent-l2\ngame-agent-l3\n' > "$NOTES_FIXTURE/tmux.sessions.lab"
  agent-queue add --project game --slug sp-red --priority high --tags "sprint red" --from board:game:sp-4 "sprint red row" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run --dry-run
  refute_output --partial 'sp-red waits: sprint slots'
  assert_output --partial 'sp-red'
}
