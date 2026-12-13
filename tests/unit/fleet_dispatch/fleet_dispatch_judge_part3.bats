#!/usr/bin/env bats
# A part of fleet_dispatch_judge.bats (see its header), split so each part fits one pool shard, under tests/shard.sh's SHARD_POOL_SECONDS (ar-9351).
# shard-seconds: 62 (main run 49034096808's per-test JUnit times for these tests; tests/shard.sh reads it until main's table lists this file)
load 'main'


@test "promote: a row whose item already finished ok is never queued again; a human row goes back recorded failed" {
  project game beta "$SANDBOX/repos/game"
  for k in gm-7 gm-8; do
    agent-queue add --project game --from "board:game:$k" --slug "$k" "x" >/dev/null
    agent-queue move "$k" done --status ok >/dev/null
  done
  # Rows written after the close: an ok close now closes its row, and these model rows left open before it did.
  row game human 'landed one' '- [ ] landed one <!-- id:gm-7 -->'
  row game agent 'landed two' '- [ ] landed two <!-- id:gm-8 -->'
  run promote "$(jq -cn '{profile: "bnb", project: "game", lane: "human", key: "gm-7"}')" "" task
  assert_failure
  assert_output --partial 'row un-started, recorded failed: gm-7 already finished ok'
  grep -qF -- '- [ ] landed one' "$NOTES_FIXTURE/rows.game.human" || fail "human row left started"
  assert_equal "$(tail -1 "$FLEET_DISPATCH_DIR/verdicts.jsonl" | jq -r '.key + " " + .verdict')" "gm-7 failed"
  # a retry cannot change it, so this one failure holds the row (hold, in_force)
  assert_equal "$(judged_keys | awk -F'\t' '$4 == "*" { print $3 }')" gm-7
  # An agent row stays started for the orphan pass, which closes it on its item's merge proof.
  run promote "$(jq -cn '{profile: "bnb", project: "game", lane: "agent", key: "gm-8"}')" "" task
  assert_failure
  assert_output --partial 'row left started for the orphan pass: gm-8 already finished ok'
  grep -qF -- '- [/] landed two' "$NOTES_FIXTURE/rows.game.agent" || fail "agent row un-started"
  [ -z "$(ls "$AGENT_QUEUE_DIR/queued" 2>/dev/null)" ] || fail "a finished row was queued again"
}

@test "promote: a row whose item finished ok under another slug is not queued again" {
  project game beta "$SANDBOX/repos/game"
  agent-queue add --project game --from "board:game:gm-9" --slug game-gm-9 "x" >/dev/null
  agent-queue move game-gm-9 done --status ok >/dev/null
  # Written after the close, which now closes its row: a row left open before it did.
  row game agent 'landed three' '- [ ] landed three <!-- id:gm-9 -->'
  run promote "$(jq -cn '{profile: "bnb", project: "game", lane: "agent", key: "gm-9"}')" "" task
  assert_failure
  assert_output --partial 'gm-9 already finished ok on its own item game-gm-9'
  [ -z "$(ls "$AGENT_QUEUE_DIR/queued" 2>/dev/null)" ] || fail "a finished row was queued again"
}

@test "promote: a failed item, or an ok one on a row with a longer key, leaves the row to be queued" {
  project game beta "$SANDBOX/repos/game"
  row game agent 'retry' '- [ ] retry <!-- id:gm-9 -->'
  agent-queue add --project game --from "board:game:gm-9" --slug game-gm-9 "x" >/dev/null
  agent-queue move game-gm-9 done --status failed >/dev/null
  agent-queue add --project game --from "board:game:gm-9x" --slug game-gm-9x "x" >/dev/null
  agent-queue move game-gm-9x done --status ok >/dev/null
  run promote "$(jq -cn '{profile: "bnb", project: "game", lane: "agent", key: "gm-9"}')" "" task
  assert_success
  assert_output --partial 'queued game: gm-9'
}

@test "fleet-dispatch promote: the human's Start queues a row whose item finished ok, as a repeat" {
  project game beta "$SANDBOX/repos/game"
  row game human 'landed one' '- [ ] landed one <!-- id:gm-7 -->'
  agent-queue add --project game --from "board:game:gm-7" --slug gm-7 "x" >/dev/null
  agent-queue move gm-7 done --status ok >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" promote --project game --profile bnb --raw '- [ ] landed one <!-- id:gm-7 -->'
  assert_success
  assert_output --partial "queued game: gm-7"
  [ -n "$(qitem queued gm-7)" ] || fail "the human's Start did not queue the row"
}

@test "promote: a row start could not give an id is un-started and refused, with no item" {
  project game beta "$SANDBOX/repos/game"
  row game human 'the row' '- [ ] the row'
  touch "$NOTES_FIXTURE/nocode.game"
  run promote "$(jq -cn '{profile: "bnb", project: "game", lane: "human", key: "the row"}')" "" "the row"
  assert_failure
  assert_output --partial 'row has no id and start gave it none'
  grep -qF -- '- [ ] the row' "$NOTES_FIXTURE/rows.game.human" || fail "row left started"
  [ -z "$(ls "$AGENT_QUEUE_DIR/queued" 2>/dev/null)" ] || fail "an id-less row got an item"
}

@test "fleet-dispatch promote --raw queues the row the Board showed; a row that changed or started is refused" {
  project game beta "$SANDBOX/repos/game"
  row game human 'the row' '- [ ] the row #low <!-- id:gm-3 -->'
  row game human 'taken' '- [/] taken <!-- id:gm-4 -->'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" promote --project game --profile bnb --raw '- [ ] the row as it read before <!-- id:gm-3 -->'
  assert_failure
  assert_output --partial 'so it changed'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" promote --project game --profile bnb --raw '- [/] taken <!-- id:gm-4 -->'
  assert_failure
  assert_output --partial 'row no longer open'
  [ -z "$(ls "$AGENT_QUEUE_DIR/queued" 2>/dev/null)" ] || fail "a refused row got an item"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" promote --project game --profile bnb --raw '- [ ] the row #low <!-- id:gm-3 -->'
  assert_success
  assert_output --partial 'queued game: gm-3'
  f=$(qitem queued gm-3)
  # the human's Start makes the row agent work: it and its item move to the agent board (ar-7495)
  assert_equal "$(qfield "$f" priority) $(qfield "$f" from) $(qfield "$f" lane)" 'low board:game:gm-3 agent'
  grep -qF -- '- [/] the row #low' "$NOTES_FIXTURE/rows.game.agent" || fail "row not started"
}

@test "fleet-dispatch promote --tags puts the tags on the item; without it the item has none" {
  project game beta "$SANDBOX/repos/game"
  row game human 'fix one' '- [ ] fix one #low <!-- id:gm-5 -->'
  row game human 'fix two' '- [ ] fix two #low <!-- id:gm-6 -->'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" promote --project game --profile bnb --tags ui --raw '- [ ] fix one #low <!-- id:gm-5 -->'
  assert_success
  assert_equal "$(qfield "$(qitem queued gm-5)" tags)" ui
  run "$REPO_ROOT/.local/bin/fleet-dispatch" promote --project game --profile bnb --raw '- [ ] fix two #low <!-- id:gm-6 -->'
  assert_success
  assert_equal "$(qfield "$(qitem queued gm-6)" tags)" ""
  run "$REPO_ROOT/.local/bin/fleet-dispatch" promote --project game --tags
  assert_failure 2
}

# A dispatched session's add --plan files one row naming the plan (plan_row_task). NEGATIVE CONTROL:
# before ar-3262 promote queued that row as one oneshot item, gm-7, whose session ran every phase.
@test "promote: a plan row is queued as the plan's chain, the row on its rows: line and left started" {
  project game beta "$SANDBOX/repos/game"
  printf '# pp\n\nepic: gm-1\n\n## Phases\n\n- [x] P1 done (#1)\n- [ ] P2 two\n' > "$SANDBOX/pp.md"
  row game agent 'plan pp' '- [ ] plan pp: run its open phases #low <!-- id:gm-7 -->'
  board_row game agent gm-7 '[]' "$(jq -cn --arg d "$(plan_row_task "$SANDBOX/pp.md")" '[$d]')"
  # Called, not run: PROMOTED is what a caller (cmd_start, pull-after) reads after it.
  promote "$(jq -cn '{profile: "bnb", project: "game", lane: "agent", key: "gm-7"}')" "" "plan pp: run its open phases" > "$SANDBOX/out" ||
    fail "promote failed: $(cat "$SANDBOX/out")"
  grep -qF 'queued game: gm-7' "$SANDBOX/out" || fail "no queued line: $(cat "$SANDBOX/out")"
  [ -z "$(qitem queued gm-7)" ] || fail "the plan row was queued as one item"
  f=$(qitem queued pp-p2)
  [ -n "$f" ] || fail "no chain item for P2"
  assert_equal "$(qfield "$f" plan) $(qfield "$f" phases) $(qfield "$f" from) $(qfield "$f" priority)" "$(realpath "$SANDBOX/pp.md") 2 auto:plan-row low"
  assert_equal "$PROMOTED" pp-p2
  assert_equal "$(plan_rows "$SANDBOX/pp.md")" gm-7
  grep -qF -- '- [/] plan pp' "$NOTES_FIXTURE/rows.game.agent" || fail "the plan row is not left started"
  # A row whose plan is gone is handed back with a failed verdict, never queued as one item for every phase.
  row game agent 'plan gone' '- [ ] plan gone: run its open phases <!-- id:gm-8 -->'
  board_row game agent gm-8 '[]' "$(jq -cn --arg d "$(plan_row_task "$SANDBOX/gone.md")" '[$d]')"
  run promote "$(jq -cn '{profile: "bnb", project: "game", lane: "agent", key: "gm-8"}')" "" "plan gone: run its open phases"
  assert_failure
  assert_output --partial 'row un-started, recorded failed: its plan'
  [ -z "$(qitem queued gm-8)" ] || fail "a row whose plan is gone was queued as one item"
  grep -qF -- '- [ ] plan gone' "$NOTES_FIXTURE/rows.game.agent" || fail "a row whose plan is gone was left started"
  assert_equal "$(tail -1 "$FLEET_DISPATCH_DIR/verdicts.jsonl" | jq -r '.key + " " + .verdict')" "gm-8 failed"
  # A plan row whose phases all landed has no item for the orphan pass to close it on: it goes back the same way.
  printf '# one\n\n## Phases\n\n- [ ] P1 one\n' > "$SANDBOX/one.md"
  agent-queue add --project game --from human --slug one-p1 "x" >/dev/null
  agent-queue move one-p1 done --status ok >/dev/null
  row game agent 'plan one' '- [ ] plan one: run its open phases <!-- id:gm-10 -->'
  board_row game agent gm-10 '[]' "$(jq -cn --arg d "$(plan_row_task "$SANDBOX/one.md")" '[$d]')"
  run promote "$(jq -cn '{profile: "bnb", project: "game", lane: "agent", key: "gm-10"}')" "" "plan one: run its open phases"
  assert_failure
  assert_output --partial 'row un-started, recorded failed: every phase of'
  grep -qF -- '- [ ] plan one' "$NOTES_FIXTURE/rows.game.agent" || fail "an all-landed plan row was left started"
  [ -z "$(plan_rows "$SANDBOX/one.md")" ] || fail "an all-landed plan got a rows: line"
}

# lifecycle.md "Taking an epic on" (take_epic). NEGATIVE CONTROL: before ar-2977 the human's Start
# queued the epic row as one item, gm-20, whose one session held the whole epic.
@test "promote: an epic on the board path is never one item; the human's Start tags its s and m stories #requested" {
  epic_fixture gm-21:feat:s gm-22:fix:m gm-23:feat:l gm-25:design:s
  epic_take repeat > "$SANDBOX/out" || fail "promote failed: $(cat "$SANDBOX/out")"
  grep -qF 'took game epic gm-20: its stories dispatch leaf by leaf from the board, 2 tagged #requested; gm-23 need a plan' "$SANDBOX/out" ||
    fail "no took line: $(cat "$SANDBOX/out")"
  [ -z "$(qitem queued gm-20)" ] || fail "the epic was queued as one item"
  assert_equal "$PROMOTED" ""
  grep -qF -- '- [ ] epic(ui)' "$NOTES_FIXTURE/rows.game.human" || fail "the epic row was started"
  assert_equal "$(grep -c '#requested' "$NOTES_FIXTURE/rows.game.agent")" 2
  grep -F 'gm-23' "$NOTES_FIXTURE/rows.game.agent" | grep -qvF '#requested' || fail "the l story was tagged #requested"
  grep -F 'gm-25' "$NOTES_FIXTURE/rows.game.agent" | grep -qvF '#requested' || fail "a story whose kind does not dispatch was tagged #requested"
  # a take that is not the human's Start (a pull after its gate cleared) tags nothing
  epic_fixture gm-31:feat:s
  epic_take > "$SANDBOX/out" || fail "promote failed: $(cat "$SANDBOX/out")"
  ! grep -F 'gm-31' "$NOTES_FIXTURE/rows.game.agent" | grep -qF '#requested' || fail "a take that was not the human's Start tagged a story"
}

@test "promote: an epic with an open decide leaf, or no story and no plan, waits and takes nothing" {
  epic_fixture gm-21:feat:s gm-24:decide:s
  run epic_take repeat
  assert_failure
  assert_output --partial 'epic gm-20 waits on the human: open decide row gm-24'
  ! grep -qF '#requested' "$NOTES_FIXTURE/rows.game.agent" || fail "a story of a held epic was tagged"
  rm -f "$NOTES_FIXTURE/rows.game.agent"
  epic_fixture
  run epic_take repeat
  assert_failure
  assert_output --partial 'epic gm-20 has nothing to take'
  [ -z "$(ls "$AGENT_QUEUE_DIR"/queued/ 2>/dev/null)" ] || fail "something was queued: $(ls "$AGENT_QUEUE_DIR"/queued/)"
}

@test "promote: an epic whose only plan is superseded has nothing to take, not a plan to wait on (ar-3466)" {
  stub agent-ask 'echo other-session'
  epic_fixture
  printf '# ep\n\nSuperseded by #9\n\nepic: gm-20\n\n## Phases\n\n- [ ] P1 one\n' > "$PLAN_DIRS/old.md"
  run epic_take repeat
  assert_failure
  refute_output --partial 'waits on the human: its plan old.md'
}

@test "promote: an epic with an approved plan is queued as its chain once; an unapproved plan holds it" {
  stub agent-ask 'echo other-session'
  epic_fixture gm-21:feat:s
  printf '# ep\n\nepic: gm-20\n\n## Phases\n\n- [ ] P1 one\n' > "$PLAN_DIRS/wait.md"
  run epic_take repeat
  assert_failure
  assert_output --partial 'waits on the human: its plan wait.md has no approval in the last 30 days'
  rm "$PLAN_DIRS/wait.md"
  approved_plan ep gone-session "- [x] one\n- [ ] two"
  sed -i 's/^# Plan$/# Plan\n\nepic: gm-20/' "$SANDBOX/ep.md"
  mv "$SANDBOX/ep.md" "$PLAN_DIRS/ep.md"
  jq -c --arg p "$PLAN_DIRS/ep.md" '.plan = $p' "$PLAN_LEDGER" > "$SANDBOX/l" && mv "$SANDBOX/l" "$PLAN_LEDGER"
  epic_take repeat > "$SANDBOX/out" || fail "promote failed: $(cat "$SANDBOX/out")"
  grep -qF 'took game epic gm-20: the chain of ep.md' "$SANDBOX/out" || fail "no took line: $(cat "$SANDBOX/out")"
  f=$(qitem queued ep-p2)
  [ -n "$f" ] || fail "no chain item for P2: $(ls "$AGENT_QUEUE_DIR"/queued/)"
  assert_equal "$(qfield "$f" from) $(qfield "$f" priority)" "auto:epics low"
  [ -z "$(qitem queued gm-20)" ] || fail "the epic was queued as one item"
  grep -qF -- '- [ ] epic(ui)' "$NOTES_FIXTURE/rows.game.human" || fail "the epic row was started"
  ! grep -qF '#requested' "$NOTES_FIXTURE/rows.game.agent" || fail "the chain path tagged a board story"
  # taken again: its chain is in flight, so nothing is queued twice
  n=$(ls "$AGENT_QUEUE_DIR"/queued/ | wc -l)
  epic_take repeat > "$SANDBOX/out" || fail "a second take failed: $(cat "$SANDBOX/out")"
  assert_equal "$(ls "$AGENT_QUEUE_DIR"/queued/ | wc -l)" "$n"
  # a chain whose phases were filed on their gated board rows (agent-queue exit 5) is taken, never a failure
  stub agent-queue 'case "$1" in list | gate) exit 0 ;; add) exit 5 ;; *) exit 1 ;; esac'
  epic_take repeat > "$SANDBOX/out" || fail "a held chain read as a failure: $(cat "$SANDBOX/out")"
  grep -qF 'took game epic gm-20: the chain of ep.md' "$SANDBOX/out" || fail "no took line for a held chain: $(cat "$SANDBOX/out")"
}
