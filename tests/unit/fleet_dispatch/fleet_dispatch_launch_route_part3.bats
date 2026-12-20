#!/usr/bin/env bats
# A part of fleet_dispatch_launch_route.bats (see its header), split so each part fits one pool shard, under tests/shard.sh's SHARD_POOL_SECONDS (ar-8486).
# shard-seconds: 134 (main run 48349454627's per-test JUnit times for these tests; tests/shard.sh reads it until main's table lists this file)

load 'main'


@test "focus: headroom names the focus and counts the runnable items it has; stats publishes the project count" {
  two_items
  run "$REPO_ROOT/.local/bin/fleet-dispatch" headroom --json
  assert_equal "$(jq -c '[.focus, .focus_runnable, .runnable]' <<<"$output")" '[[],0,2]'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" headroom
  refute_output --partial 'focus:'
  focus_on game
  run "$REPO_ROOT/.local/bin/fleet-dispatch" headroom --json
  assert_equal "$(jq -c '[.focus, .focus_runnable, .runnable]' <<<"$output")" '[["game"],1,2]'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" headroom
  assert_output --partial 'focus:     game, whose release windows run as sprints; 1 runnable item(s) of it'
  run dispatch_stats
  assert_equal "$(jq -c '[.focus_projects, has("held_focus")]' <<<"$output")" '[1,false]'
}

@test "pass order: every red, a tripped watch's first, then urgent items, then ready urgent or high chain items, then the short items, then the rest" {
  local items
  items=$(printf '%s\n' '{"slug":"r1","tags":"red"}' '{"slug":"w1","tags":"red watch"}' '{"slug":"r2","tags":"red"}' \
    '{"slug":"c1","tags":"cleanup tier3"}' '{"slug":"u1","tags":"","short":true}' \
    '{"slug":"p1","priority":"high","after":"x","plan":"/p.md"}' '{"slug":"h1","priority":"urgent"}' '{"slug":"u2","short":true}')
  assert_equal "$(pass_order "$items" | jq -r .slug | tr '\n' ' ')" 'w1 r1 r2 h1 p1 u1 u2 c1 '
  # Negative control: with no red, urgent, chain or short item the order is agent-queue's.
  assert_equal "$(pass_order "$(jq -c 'del(.short, .tags, .priority, .after)' <<<"$items")" | jq -r .slug | tr '\n' ' ')" 'r1 w1 r2 c1 u1 p1 h1 u2 '
  assert_equal "$(pass_order '')" ''
}

# 2026-12-17: ar-9903 handed ConvergenceDrift's cause to the home-config apply item after-merge-928dc4d-2441, which
# then sat queued behind ~140 high items for 2.5 days while three more merges drifted the hosts (ar-9961).
@test "pass order: an item holding a red's cause: tag goes behind the reds and the human's own work, ahead of chain, short and the rest (ar-9961)" {
  local items
  items=$(printf '%s\n' '{"slug":"z","priority":"high","tags":"needs:cluster"}' '{"slug":"s1","short":true}' \
    '{"slug":"p1","priority":"high","after":"x","plan":"/p.md"}' '{"slug":"b1","pos":1}' '{"slug":"h1","priority":"urgent"}' \
    '{"slug":"o1","priority":"high","tags":"needs:cluster cause:ff3d2046"}' '{"slug":"r1","tags":"red alert cause:a152de6a"}' \
    '{"slug":"w1","tags":"red watch"}')
  assert_equal "$(pass_order "$items" | jq -r .slug | tr '\n' ' ')" 'w1 r1 b1 h1 o1 p1 s1 z '
  # Negative controls: without its cause tag the owner is a plain item in the tail; a tag that only starts
  # with "cause" (no colon) is no cause.
  assert_equal "$(pass_order "$(jq -c 'if .slug == "o1" then .tags = "needs:cluster" else . end' <<<"$items")" | jq -r .slug | tr '\n' ' ')" 'w1 r1 b1 h1 p1 s1 z o1 '
  assert_equal "$(pass_order "$(jq -c 'if .slug == "o1" then .tags = "caused-by-x" else . end' <<<"$items")" | jq -r .slug | tr '\n' ' ')" 'w1 r1 b1 h1 p1 s1 z o1 '
}

@test "pass order: an alert row promoted without the red tag is a red item and starts ahead of an earlier plain item (ar-8873)" {
  export ACCT_FLEET_CAP=3
  project game beta "$SANDBOX/repos/game"
  agent-queue add --project game --slug p1 --priority high "fix the loader" >/dev/null
  row game agent gm-1 '- [ ] #from/fleet-bench check(alert): HomelabCronJobFailed k3s-server-backup firing #high <!-- id:gm-1 -->'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" promote --project game --profile bnb --agent --tags tier3 \
    --raw '- [ ] #from/fleet-bench check(alert): HomelabCronJobFailed k3s-server-backup firing #high <!-- id:gm-1 -->'
  assert_success
  assert_equal "$(agent-queue show gm-1 --json | jq -r .tags)" 'tier3 red alert'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run --dry-run
  assert_success
  assert_equal "$(grep -o 'would start queue item [a-z0-9-]*' <<<"$output" | tr '\n' ' ')" 'would start queue item gm-1 would start queue item p1 '
  # Negative control: a row that only names an alert is no red, so the earlier item keeps its place.
  assert_equal "$(row_item_tags tier3 '- [ ] fix(x): see check(alert): Y firing <!-- id:gm-2 -->')" tier3
}

# 2026-12-11: ar-9120's brief named .github/workflows/tests.yml; it started on hp-victus, whose gh token has no workflow scope, and could not push (ar-9127).
@test "promote: a row whose brief names .github/workflows is stamped needs:workflow-scope and is not started here without the scope (ar-9127)" {
  export ACCT_FLEET_CAP=3 WORKFLOW_SCOPE_FILE="$SANDBOX/gh-workflow-scope"
  echo "$EPOCHSECONDS no" > "$WORKFLOW_SCOPE_FILE"   # this machine's gh token, read: no workflow scope
  project game beta "$SANDBOX/repos/game"
  agent-queue add --project game --slug p1 --priority high "fix the loader" >/dev/null
  row game agent gm-1 '- [ ] docs(ci): name the merge queue rule #high <!-- id:gm-1 -->'
  board_row game agent gm-1 '[]' '["where: .local/src/docs/ci.md; .github/workflows/tests.yml (comment only)"]'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" promote --project game --profile bnb --agent \
    --raw '- [ ] docs(ci): name the merge queue rule #high <!-- id:gm-1 -->'
  assert_success
  assert_equal "$(agent-queue show gm-1 --json | jq -r .tags)" needs:workflow-scope
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run --dry-run
  assert_success
  assert_output --partial 'queue item gm-1 waits: its work may change .github/workflows (needs:workflow-scope)'
  refute_output --partial 'would start queue item gm-1'
  assert_output --partial 'would start queue item p1'
  # Negative controls: with the scope here the same item would start; a row that names no workflows path gets no tag.
  echo "$EPOCHSECONDS yes" > "$WORKFLOW_SCOPE_FILE"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run --dry-run
  assert_output --partial 'would start queue item gm-1'
  row game agent gm-2 '- [ ] docs(ci): name the hosted cap #high <!-- id:gm-2 -->'
  board_row game agent gm-2 '[]' '["where: .local/src/docs/ci.md"]'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" promote --project game --profile bnb --agent \
    --raw '- [ ] docs(ci): name the hosted cap #high <!-- id:gm-2 -->'
  assert_success
  assert_equal "$(agent-queue show gm-2 --json | jq -r '.tags // ""')" ''
}

@test "row_task: a row's leading #tags are cut from its item title, so a hand-started #from/ alert row passes the check(alert) title checks (ar-9021)" {
  local c='{"text":"- [ ] #agent #from/fleet-bench check(alert): HomelabCronJobFailed k3s-server-backup firing #high <!-- id:gm-1 -->"}'
  run row_task "$c"
  assert_output 'check(alert): HomelabCronJobFailed k3s-server-backup firing #high <!-- id:gm-1 -->'
  # start.sh cause_line and spent-asks red_family test the title for this prefix; triage_kind reads it as an alert.
  [[ "$output" == 'check(alert): '* ]]
  source_untraced "$REPO_ROOT/.local/bin/fleet-triage"
  run red_family "$(row_task "$c")" c1
  assert_output HomelabCronJobFailed
  run triage_kind "$(row_task "$c")"
  assert_output ' alert'
  # Negative control: only the leading tags go; a tag later in the words, and a row with none, stay as written.
  run row_task '{"text":"- [ ] fix(x): see #from/y check(alert): Y firing"}'
  assert_output 'fix(x): see #from/y check(alert): Y firing'
  run row_task '{"text":"- [ ] check(alert): Y firing"}'
  assert_output 'check(alert): Y firing'
  run row_task '{"text":"- [ ] #agent #x "}'
  assert_output --regexp '^#agent #x'
}

@test "pass order: the items the human placed go in pos order, ahead of urgent, chain and short items and behind every red (ar-8544)" {
  local items
  items=$(printf '%s\n' '{"slug":"r1","tags":"red"}' '{"slug":"h1","priority":"urgent"}' '{"slug":"s1","short":true}' \
    '{"slug":"p1","priority":"high","after":"x","plan":"/p.md"}' '{"slug":"b2","pos":2}' '{"slug":"b1","pos":1}' '{"slug":"z","tags":""}' \
    '{"slug":"r2","tags":"red","pos":3}')
  assert_equal "$(pass_order "$items" | jq -r .slug | tr '\n' ' ')" 'r1 r2 b1 b2 h1 p1 s1 z '
  # Negative control: with no pos the same rows keep the urgent, chain, short order.
  assert_equal "$(pass_order "$(jq -c 'del(.pos)' <<<"$items")" | jq -r .slug | tr '\n' ' ')" 'r1 r2 h1 p1 s1 b2 b1 z '
}

@test "pass order: a run pass starts two queued rows in the order the human placed them (ar-8544)" {
  export ACCT_FLEET_CAP=3
  project game beta "$SANDBOX/repos/game"
  project app beta "$SANDBOX/repos/app"
  agent-queue add --project game --slug g1 --priority urgent "game g1" >/dev/null
  agent-queue add --project app --slug a1 --priority low "app a1" >/dev/null
  # Negative control first: nothing placed, so the urgent row goes first.
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run --dry-run
  assert_success
  assert_equal "$(grep -o 'would start queue item [a-z0-9]*' <<<"$output" | tr '\n' ' ')" 'would start queue item g1 would start queue item a1 '
  # The human moves the low row up one: the pass follows that order.
  agent-queue place a1 --up >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run --dry-run
  assert_success
  assert_equal "$(grep -o 'would start queue item [a-z0-9]*' <<<"$output" | tr '\n' ' ')" 'would start queue item a1 would start queue item g1 '
}

@test "pass order: a plan phase with no after: is no chain item, so the short items go ahead of it" {
  local items
  items=$(printf '%s\n' '{"slug":"h1","priority":"urgent"}' '{"slug":"r1","tags":"red","priority":"urgent"}' \
    '{"slug":"p1","priority":"high","plan":"/p.md"}' '{"slug":"u1","short":true}' '{"slug":"c1","tags":"cleanup"}')
  assert_equal "$(pass_order "$items" | jq -r .slug | tr '\n' ' ')" 'r1 h1 u1 p1 c1 '
  # Negative control: behind an after: the same phase is a chain item and goes ahead of the short one.
  assert_equal "$(pass_order "$(jq -c 'if .slug == "p1" then .after = "x" else . end' <<<"$items")" | jq -r .slug | tr '\n' ' ')" 'r1 h1 p1 u1 c1 '
  # Input the store op cannot read is named and passed on in queue order, never dropped.
  run pass_order 'not json'
  assert_output --partial 'pass_order: the queue items could not be read'
  assert_output --partial 'not json'
}



@test "pass order: a run pass starts the reds first, then fills a short class's gap ahead of a cleanup row" {
  export ACCT_FLEET_CAP=3
  project game beta "$SANDBOX/repos/game"
  project app beta "$SANDBOX/repos/app"
  agent-queue add --project app --slug r1 --tags 'red cause:a' "fix r1" >/dev/null
  agent-queue add --project app --slug r2 --tags 'red cause:b' "fix r2" >/dev/null
  agent-queue add --project app --slug c1 --priority high --tags 'cleanup tier3' "chore: c1" >/dev/null
  agent-queue add --project game --slug g1 --priority low "game g1" >/dev/null
  # Negative control first: no minimum, so the pass's starts go in agent-queue's order, reds first.
  short_game_classes 0
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run --dry-run
  assert_success
  assert_equal "$(grep -o 'would start queue item [a-z0-9]*' <<<"$output" | tr '\n' ' ')" 'would start queue item r1 would start queue item r2 would start queue item c1 '
  short_game_classes 1
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_equal "$(grep -o 'started queue item [a-z0-9]*' <<<"$output" | tr '\n' ' ')" 'started queue item r1 started queue item r2 started queue item g1 '
  refute_output --partial 'started queue item c1'
}



@test "pass order: a short class's item starts past the weekly pace alone; a plain item waits" {
  project game beta "$SANDBOX/repos/game"
  project app beta "$SANDBOX/repos/app"
  acct alt:pace:/home/u/.claude-personal
  stub wt 'echo "wt $* :: $WT_NEW_CMD" >> "$NOTES_FIXTURE/calls.log"; echo "game-agent-1"'
  agent-queue add --project app --slug p --priority high "plain p" >/dev/null
  agent-queue add --project game --slug g1 --priority low "game g1" >/dev/null
  # Negative control first: the class at its minimum, so the weekly pace holds every item.
  short_game_classes 0
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'over its weekly pace'
  assert_not_called 'wt new'
  short_game_classes 1
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'the items of a class under its classes.json min_live start past the weekly pace'
  assert_output --partial 'started queue item g1 on the class floor, past the weekly pace'
  refute_output --partial 'started queue item p'
  assert_called 'CLAUDE_CONFIG_DIR=/home/u/.claude-personal claude --model'
}


@test "pass order: the class floor lifts the pace reason alone: the reserve, the 5h window, committed burn and load still hold" {
  project game beta "$SANDBOX/repos/game"
  short_game_classes 1
  agent-queue add --project game --slug g1 --priority low "game g1" >/dev/null
  for r in pace,five_hour pace,committed reserve,pace; do
    acct "alt:$r:/home/u/.claude-personal"
    run "$REPO_ROOT/.local/bin/fleet-dispatch" run
    assert_output --partial 'no account has room; alt is the closest'
    assert_not_called 'wt new'
  done
  acct alt:pace:/home/u/.claude-personal
  echo "$(( $(nproc) * 2 )).00 1 1 1/1 1" > "$DISPATCH_LOADAVG"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'is over the'
  assert_not_called 'wt new'
}


@test "candidates: a hold's --scope skips a row of any project whose work lands there, and a grant passes it; suggest says why (ar-4187)" {
  export AGENT_HOLD_DIR="$HOME/.agent/holds"
  project game beta "$SANDBOX/repos/game"
  project app alpha "$SANDBOX/repos/app"
  row game agent gm-1 "- [ ] fix(game): the score is wrong $T <!-- id:gm-1 -->"
  row app agent ap-1 "- [ ] fix(app): tune game/tools/build in the game repo $T <!-- id:ap-1 -->"
  row app agent ap-2 "- [ ] fix(app): a new page $T <!-- id:ap-2 -->"
  row app agent ap-3 "- [ ] fix(app): the ci-runner-governor in infra lends $T <!-- id:ap-3 -->"
  row app agent ap-4 "- [ ] fix(app): apps/ci-runner-governor again #of/ap-9 $T <!-- id:ap-4 -->"
  row app agent ap-5 "- [ ] fix(app): our own ci-runner-governor page $T <!-- id:ap-5 -->"
  row app agent ap-6 "- [ ] fix(app): edit apps/ci-runner-governor/main.go $T <!-- id:ap-6 -->"
  "$REPO_ROOT/.local/bin/agent-hold" set lock --kind resource --by coordinator --scope 'game' "the human locked game"
  "$REPO_ROOT/.local/bin/agent-hold" set gov --kind resource --by coordinator --scope 'infra:apps/ci-runner-governor' "governor"
  "$REPO_ROOT/.local/bin/agent-hold" grant gov ap-9
  run cmd_candidates
  assert_success
  assert_equal "$(jq -r .key <<<"$output" | paste -sd,)" 'ap-2,ap-4,ap-5'
  run cmd_suggest --json
  assert_success
  b() { jq -r --arg k "$1" 'select(.key == $k) | .blocked | join("; ")' <<<"$output"; }
  assert_equal "$(b gm-1)" 'held by the lock hold, whose scope game its work lands in (agent-hold show lock)'
  assert_equal "$(b ap-1)" 'held by the lock hold, whose scope game its work lands in (agent-hold show lock)'
  assert_equal "$(b ap-3)" 'held by the gov hold, whose scope infra:apps/ci-runner-governor its work lands in (agent-hold show gov)'
  assert_equal "$(b ap-6)" 'held by the gov hold, whose scope infra:apps/ci-runner-governor its work lands in (agent-hold show gov)'
}
