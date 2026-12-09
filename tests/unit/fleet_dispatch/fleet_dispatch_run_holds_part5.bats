#!/usr/bin/env bats
# A part of fleet_dispatch_run_holds.bats (see its header), split so CI shards can spread them (ar-5740, ar-8405).
# The setup and fixtures all of them use are in fleet_dispatch_run_holds.bash beside it.
# shard-seconds: 341 (the sum of its tests' times in main run 48312435948, split off a file the table weighed higher; tests/shard.sh reads it until main's table lists this file)

load 'fleet_dispatch_run_holds'

# ar-4912: every `--want` stamps #requested, a session's wind-down leftovers included, so an item an
# agent filed (asker=agent) counts under the cap; the human's own (asker=human) still passes it.
@test "project share: a #requested item an agent filed (asker=agent) waits at the cap; the human's starts" {
  project game beta "$SANDBOX/repos/game"
  project app beta "$SANDBOX/repos/app"
  share_history 1 1
  agent-queue add --project game --slug follow-up --priority high --tags requested "an agent's follow-up" >/dev/null
  agent-queue set follow-up asker=agent >/dev/null
  agent-queue add --project app --slug fix-app --priority low "fix the app" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'started game-agent-1: app: fix-app'
  assert_output --partial 'held by project share'
  [ -n "$(qitem queued follow-up)" ] || fail "the agent's #requested item started past the cap"
  # The control: the same item in the human's words passes the cap, with other work still queued.
  agent-queue move fix-app done --status cancelled >/dev/null
  agent-queue add --project app --slug fix-app-2 --priority low "fix the app" >/dev/null
  agent-queue set follow-up asker=human >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'started game-agent-1: game: follow-up'
  refute_output --partial 'held by project share'
}

# 2026-12-01: the fill no longer passes a full share's rows over (the human: block none); promote still stamps each row's asker.
@test "project share: a full share's fill promotes the agent's #requested capped row too, and promote stamps the asker by notes' chain event log" {
  project game beta "$SANDBOX/repos/game"
  project app beta "$SANDBOX/repos/app"
  export DISPATCH_NOTES_INGEST="$SANDBOX/ingest.jsonl" DISPATCH_LOW_WATER=4
  # A session's `--want human` (wind-down) is the agent's; a voice note is the human's. Each row carries
  # its id, which the pick's key and promote's stamp both are, as on the agent board.
  jq -cn '{id: "ga-1", action: "added", want: "human", by: "agent", session_id: "s-1"}' > "$DISPATCH_NOTES_INGEST"
  jq -cn '{id: "ga-2", action: "added", want: "voice"}' >> "$DISPATCH_NOTES_INGEST"
  # A script logs no session either, so a sessionless `--want human` is the human's only with no named tool.
  jq -cn '{id: "ga-3", action: "added", want: "human", by: "fleet-dispatch"}' >> "$DISPATCH_NOTES_INGEST"
  row game human ga-3 "- [ ] retry the probe #high #requested $T <!-- id:ga-3 -->"
  verdict game human ga-3 dispatch
  row game human ga-1 "- [ ] tidy the hook #high #requested $T <!-- id:ga-1 -->"
  verdict game human ga-1 dispatch
  row game human ga-2 "- [ ] fix crash on load #high #requested $T <!-- id:ga-2 -->"
  verdict game human ga-2 dispatch
  row app human 'fix app crash' "- [ ] fix app crash #low $T"
  verdict app human 'fix app crash' dispatch
  share_history 1 0
  DISPATCH_PER_PASS=0 run "$REPO_ROOT/.local/bin/fleet-dispatch" fill
  assert_success
  refute_output --partial "so the board fills from other projects"
  local f
  f=$(grep -rl 'tidy the hook' "$AGENT_QUEUE_DIR" 2>/dev/null | head -n1)
  [ -n "$f" ] || fail "the agent's #requested capped row was left out of the fill: $output"
  grep -q '^asker: agent$' "$f" || fail "promote did not stamp the agent's row as the agent's: $(cat "$f")"
  f=$(grep -rl 'retry the probe' "$AGENT_QUEUE_DIR" 2>/dev/null | head -n1)
  [ -n "$f" ] || fail "the script's #requested capped row was left out of the fill: $output"
  ! grep -q '^asker: human$' "$f" || fail "a script's sessionless #requested row was read as the human's: $(cat "$f")"
  f=$(grep -rl 'fix crash on load' "$AGENT_QUEUE_DIR" 2>/dev/null | head -n1)
  [ -n "$f" ] || fail "the human's #requested capped row was left out of the fill: $output"
  grep -q '^asker: human$' "$f" || fail "promote did not stamp the row's asker: $(cat "$f")"
}

# 2026-12-01: held_return sent share-held board items back to their rows (the human: block none): the cap holds starts, never the queue.
@test "project share: held_return returns no board item the cap has held DISPATCH_STARVED_MIN" {
  project game beta "$SANDBOX/repos/game"
  row game human 'fix crash on load' "- [ ] fix crash on load #high $T"
  verdict game human 'fix crash on load' dispatch
  row game human 'fix crash on save' "- [ ] fix crash on save #high $T"
  verdict game human 'fix crash on save' dispatch
  DISPATCH_PER_PASS=0 run "$REPO_ROOT/.local/bin/fleet-dispatch" fill
  assert_success
  local old fresh
  old=$(agent-queue list --json --state queued 2>/dev/null | jq -r 'select(.title | test("load")) | .slug')
  fresh=$(agent-queue list --json --state queued 2>/dev/null | jq -r 'select(.title | test("save")) | .slug')
  [ -n "$old" ] && [ -n "$fresh" ] || fail "the fill queued no item for each row"
  sed -i 's/^queued: .*/queued: 2026-01-01T00:00:00Z/' "$(qitem queued "$old")"
  export DISPATCH_STARVED_MIN=60 ACCT_FLEET_CAP=0
  share_history 1 0
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  refute_output --partial 'to its board row'
  [ -n "$(agent-queue list --json --state active 2>/dev/null | jq -r --arg s "$old" 'select(.slug == $s) | .slug')" ] || fail "the share-held item left the queue"
  [ -n "$(agent-queue list --json --state active 2>/dev/null | jq -r --arg s "$fresh" 'select(.slug == $s) | .slug')" ] || fail "the fresh item left the queue"
}

@test "project share: the canary top-up names the full projects, so a Claude lane skips those alone" {
  project game beta "$SANDBOX/repos/game"
  export DISPATCH_CANARY_KEEP=2
  stub fleet-triage "[ \"\$1\" = canary ] || exit 0; echo \"\$*\" >> '$SANDBOX/bench.calls'; echo 'canary: 1 queued'"
  # A Claude canary the cap holds keeps no lane busy, so it is not counted.
  agent-queue add --project game --slug ca-held --from canary --tags canary "a claude canary" >/dev/null
  share_history 1 0
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'canary top-up (keep 2, 0 queued, 2 wanted, Claude lanes skip the full share of game): canary: 1 queued'
  assert_equal "$(cat "$SANDBOX/bench.calls")" 'canary queue --max 2 --off-claude game'
  # The negative control: the cap off, the same pass asks for every lane.
  rm "$SANDBOX/bench.calls"
  DISPATCH_PROJECT_SHARE='' run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_equal "$(cat "$SANDBOX/bench.calls")" 'canary queue --max 2'
}

# Ask GDUmQQ (ar-4554): a canary on a harness with its own source spends no Claude session, as a trainee start does not.
@test "project share: a canary pinned to a harness with its own source passes the cap; a Claude one waits" {
  local full sourced claude plain
  share_state() { :; }
  SHARE_STATE='{"full":true,"total":2,"projects":{"game":{"cap":30,"n":2,"full":true}},"sourced":["codex"]}'
  sourced='{"slug":"ca-cx","project":"game","agent":"codex","from":"canary","tags":"canary"}'
  claude='{"slug":"ca-cl","project":"game","agent":"claude","from":"canary","tags":"canary"}'
  plain='{"slug":"fix-cx","project":"game","agent":"codex","tags":""}'
  [ -z "$(share_why "$sourced")" ] || fail "the sourced canary was held: $(share_why "$sourced")"
  [[ "$(share_why "$claude")" == "project share: "* ]] || fail "the Claude canary passed the cap"
  [[ "$(share_why "$plain")" == "project share: "* ]] || fail "a plain item on a sourced harness passed the cap"
  # pr_queue_depth applies the same test.
  runnable() { printf '%s\n' "$sourced" "$claude" "$plain"; }
  assert_equal "$(queue_depth)" 1
}

@test "min_live: a short class's heavy item that waits on run units keeps them from a light item of the other class" {
  five_of_six_units
  min_live_classes 1
  agent-queue add --project game --slug big-game --priority high --tags gamework --weight heavy "big game"
  agent-queue add --project game --slug small-rest --priority high --weight light "small rest"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'wait for big-game, its class under min_live'
  assert_not_called 'wt new'
  [ -n "$(qitem queued small-rest)" ] || fail "the light item took the units the short class's item waits for"
  [ -n "$(qitem queued big-game)" ] || fail "the heavy item left the queue"
}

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
