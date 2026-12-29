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

@test "pass order: an alert row promoted without the red tag is a red item and starts ahead of an earlier plain item (ar-8873)" {
  run_room 3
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
}

# 2026-12-11: ar-9120's brief named .github/workflows/tests.yml; it started on hp-victus, whose gh token has no workflow scope, and could not push (ar-9127).
@test "promote: a row whose brief names .github/workflows is stamped needs:workflow-scope and is not started here without the scope (ar-9127)" {
  run_room 3
  export WORKFLOW_SCOPE_FILE="$SANDBOX/gh-workflow-scope"
  echo "$EPOCHSECONDS no" > "$WORKFLOW_SCOPE_FILE"   # this machine's gh token, read: no workflow scope
  project game beta "$SANDBOX/repos/game"
  agent-queue add --project game --slug p1 --priority high "fix the loader" >/dev/null
  row game agent gm-1 '- [ ] docs(ci): name the merge queue rule #high <!-- id:gm-1 -->'
  board_row game agent gm-1 '[]' '["where: .local/src/docs/ci.md; .github/workflows/tests.yml (comment only)"]'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" promote --project game --profile bnb --agent \
    --raw '- [ ] docs(ci): name the merge queue rule #high <!-- id:gm-1 -->'
  assert_success
  assert_equal "$(agent-queue show gm-1 --json | jq -r .tags)" 'needs:workflow-scope past-files'   # past-files: a hand promote of a row that names files (ar-12064)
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
  assert_equal "$(agent-queue show gm-2 --json | jq -r '.tags // ""')" past-files
}

@test "promote: a row's leading #tags are cut from its item title, so a hand-started #from/ alert row passes the check(alert) title checks (ar-9021)" {
  local line='- [ ] #agent #from/fleet-bench check(alert): HomelabCronJobFailed k3s-server-backup firing #high <!-- id:gm-1 -->' title
  project game beta "$SANDBOX/repos/game"
  row game agent gm-1 "$line"
  run cmd_promote --project game --profile bnb --agent --raw "$line"
  assert_success
  title=$(agent-queue show gm-1 --json | jq -r .title)
  assert_equal "$title" 'check(alert): HomelabCronJobFailed k3s-server-backup firing'
  # brief.rs cause_line and spent-asks red_family test the title for this prefix; triage_kind reads it as an alert.
  source_untraced "$REPO_ROOT/.local/bin/fleet-triage"
  run red_family "$title" c1
  assert_output HomelabCronJobFailed
  run triage_kind "$title"
  assert_output ' alert'
}

@test "pass order: a run pass starts two queued rows in the order the human placed them (ar-8544)" {
  run_room 3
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
  run_room 3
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


@test "pass order: the class floor lifts the pace reason alone: the reserve, the 5h window and load still hold" {
  project game beta "$SANDBOX/repos/game"
  short_game_classes 1
  agent-queue add --project game --slug g1 --priority low "game g1" >/dev/null
  for r in pace,five_hour reserve,pace; do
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
