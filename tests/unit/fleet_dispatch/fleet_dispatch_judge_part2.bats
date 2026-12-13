#!/usr/bin/env bats
# A part of fleet_dispatch_judge.bats (see its header), split so each part fits one pool shard, under tests/shard.sh's SHARD_POOL_SECONDS (ar-9351).
# shard-seconds: 73 (main run 49034096808's per-test JUnit times for these tests; tests/shard.sh reads it until main's table lists this file)
load 'main'


@test "fill: a store that cannot be brought up to origin promotes no row and says so; a dry run still reads the board (ar-5954)" {
  game_ready
  stub store-sync 'exit 1'
  DRY=0 JUDGE_RC='' fill_day 2
  assert_equal "$FILLED" 0
  assert_equal "$FILL_HELD" 'this store could not be brought up to origin, so no row is promoted from a board that may be behind'
  grep -q 'fill held: this store could not be brought up to origin' "$FLEET_DISPATCH_JOURNAL" || fail "the hold is not in the journal"
  assert_equal "$(cut -f2 "$NOTES_FIXTURE/rows.game.human")" "- [ ] fix crash on load #high $T"
  FRESH_BOARD='' DRY=1 JUDGE_RC='' run fill_day 2
  assert_success
  assert_output --partial 'would queue: game'
}

@test "run: each real pass records whether its fill held on a board behind origin, and a fresh one ends the count (fill_held_record)" {
  game_ready
  stub store-sync 'exit 1'
  local i; for i in 1 2; do
    run "$REPO_ROOT/.local/bin/fleet-dispatch" run
    assert_equal "$(cut -d' ' -f1 "$FILL_HELD_REC")" "$i"
  done
  # NEGATIVE CONTROL: the store up to origin, and the count is 0.
  stub store-sync 'exit 0'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_equal "$(cut -d' ' -f1 "$FILL_HELD_REC")" 0
}

@test "fill: the human's fresh asks (the ask floor) never wait on the store sync (ar-5954)" {
  game_ready
  stub store-sync 'exit 1'
  DRY=0 JUDGE_RC='' fill_day 1 ask
  assert_equal "$FILL_HELD" ''
  [ -z "${FRESH_BOARD:-}" ] || fail "the ask floor checked the store"
}

@test "fill: a store brought up to origin reads each store by an origin fetch, never a full sync or a sync.log age, then promotes (ar-5954, ar-8263)" {
  game_ready
  stub store-sync 'echo "sync $*" >> "$NOTES_FIXTURE/calls.log"'
  stub store-sync-age 'echo "age $*" >> "$NOTES_FIXTURE/calls.log"'
  DRY=0 JUDGE_RC='' fill_day 1
  assert_equal "$FILLED" 1
  grep -qx 'sync fresh' "$NOTES_FIXTURE/calls.log" || fail "the agent store was not read by a fetch"
  grep -qx 'sync --store notes fresh' "$NOTES_FIXTURE/calls.log" || fail "the notes store was not read by a fetch"
  # Backup is the bulk timer's: no full sync (it pushes backup under the lock) and no age check on a log line.
  ! grep -qxE 'sync ?|sync --store notes|age .*' "$NOTES_FIXTURE/calls.log" || fail "the read waited on a full sync or a sync.log age: $(cat "$NOTES_FIXTURE/calls.log")"
}

@test "fill: the notes store not at origin holds the fill though the agent store is current (ar-8263)" {
  game_ready
  stub store-sync '[ "$1" != --store ]'   # the agent store reads current, the notes one does not
  DRY=0 JUDGE_RC='' fill_day 1
  assert_equal "$FILLED" 0
  assert_equal "$FILL_HELD" 'this store could not be brought up to origin, so no row is promoted from a board that may be behind'
}

@test "promote: a row an open sprint holds gets the sprint tag from any path, a queued sprint's row and a plain row do not" {
  project game beta "$SANDBOX/repos/game"
  row game human sp-1 '- [ ] in the sprint #urgent <!-- id:sp-1 -->'
  row game human sp-2 '- [ ] in a queued sprint #urgent <!-- id:sp-2 -->'
  row game human sp-3 '- [ ] plain #urgent <!-- id:sp-3 -->'
  jq -nc '[{project: "game", queued: false, tasks: [{id: "sp-1", state: "open"}]},
           {project: "game", queued: true, tasks: [{id: "sp-2", state: "open"}]}]' > "$NOTES_FIXTURE/board.sprints"
  local k
  for k in sp-1 sp-2 sp-3; do
    run promote "$(jq -cn --arg k "$k" '{profile: "bnb", project: "game", lane: "human", key: $k}')" "" task
    assert_success
  done
  grep -q '^tags:.*sprint' "$(qitem queued sp-1)" || fail "the sprint row has no sprint tag: $(cat "$(qitem queued sp-1)")"
  ! grep -q '^tags:.*sprint' "$(qitem queued sp-2)" || fail "a queued sprint's row got the tag"
  ! grep -q '^tags:.*sprint' "$(qitem queued sp-3)" || fail "a plain row got the tag"
}

@test "promote: the slug is the row's id, the from joins on it, and the priority is the row's" {
  project game beta "$SANDBOX/repos/game"
  row game human 'urgent one' '- [ ] urgent one #urgent <!-- id:gm-7 -->'
  row game human 'low one' '- [ ] low one #low <!-- id:gm-8 -->'
  row game human 'bare one' '- [ ] bare one <!-- id:gm-9 -->'
  row game human 'normal one' '- [ ] normal one #normal <!-- id:gm-10 -->'
  row game human 'high one' '- [ ] high one #high <!-- id:gm-11 -->'
  # A bare row is the row grammar's default, normal (priority.md), as is a #normal one.
  for k in 7:urgent 8:low 9:normal 10:normal 11:high; do
    run promote "$(jq -cn --arg k "gm-${k%:*}" '{profile: "bnb", project: "game", lane: "human", key: $k}')" "" task
    assert_success
    assert_output --partial "queued game: gm-${k%:*}"
    f=$(qitem queued "gm-${k%:*}")
    [ -n "$f" ] || fail "no item for gm-${k%:*}"
    assert_equal "$(qfield "$f" priority) $(qfield "$f" from)" "${k#*:} board:game:gm-${k%:*}"
  done
  # each queued human row moved to the agent board, id kept (ar-7495)
  assert_equal "$(grep -c 'id:gm-' "$NOTES_FIXTURE/rows.game.agent")" 5
  assert_equal "$(grep -c 'id:gm-' "$NOTES_FIXTURE/rows.game.human")" 0
}
