#!/usr/bin/env bats
# A part of fleet_dispatch_row_state.bats (see its header), split so each part fits one pool shard, under tests/shard.sh's SHARD_POOL_SECONDS (ar-9351).
# shard-seconds: 77 (main run 49034096808's per-test JUnit times for these tests; tests/shard.sh reads it until main's table lists this file)
load 'main'
load 'fleet_dispatch_row_state'


@test "route: a story row of an open row-less item is linked in any state; each keeps its state, a gate move runs first, a doing row stays (ar-6518)" {
  route_board
  row game agent gs-1 "- [ ] fix(game): a ready story row $T <!-- id:gs-1 -->"
  row game agent gs-2 "- [ ] fix(game): a row a live item already holds $T <!-- id:gs-2 -->"
  row game agent gs-3 "- [ ] fix(game): a gated story row $T #after/gm-1 <!-- id:gs-3 -->"
  row game agent gs-4 "- [ ] fix(game): after the ready story row $T #after/gs-1 <!-- id:gs-4 -->"
  row game agent gs-5 "- [/] fix(game): a doing story row $T <!-- id:gs-5 -->"
  row game agent ge-6 "- [ ] epic(game): an epic story row $T <!-- id:ge-6 -->"
  : > "$NOTES_FIXTURE/board.rows"
  for k in gm-1 gs-1 gs-2 gr-3 gs-5 ge-6; do board_row game agent "$k" '[]' '[]'; done
  board_row game agent gs-3 '["after/gm-1"]' '[]'; board_row game agent gs-4 '["after/gs-1"]' '[]'
  jq -c 'if .id == "gs-1" then .details = ["item: game-soak-2"] elif .id == "gs-2" then .details = ["item: game-drill-3"]
    elif .id == "gs-3" then .details = ["item: game-gated-4"] elif .id == "gr-3" then .details = ["item: game-waits-5"]
    elif .id == "gs-5" then .details = ["item: game-doing-6"] | .state = "doing"
    elif .id == "ge-6" then .details = ["item: game-epic-7"] | .type = "epic" else . end' \
    "$NOTES_FIXTURE/board.rows" > "$SANDBOX/b" && mv "$SANDBOX/b" "$NOTES_FIXTURE/board.rows"
  for s in game-soak-2 game-drill-3 game-gated-4 game-waits-5 game-doing-6 game-epic-7 game-holder; do
    agent-queue add --project game --slug "$s" "$s" >/dev/null
    [ -z "$(agent-queue show "$s" --json | jq -r '.row // empty')" ] || agent-queue set "$s" row= >/dev/null
  done
  agent-queue set game-holder row=game:gs-2 >/dev/null
  run moves_of gm-1 gs-1 gs-2 gs-3 gs-4 gr-3 gs-5 ge-6
  assert_output $'ge-6 human false link\ngm-1 ready true -\ngr-3 waits false gate\ngs-1 ready true link\ngs-2 started true -\ngs-3 waits true link\ngs-4 waits true -\ngs-5 started false -'
  # A live row has no why of its own; its link line says what it links.
  run cmd_route --dry-run
  assert_line $'link\tgame\tgs-1\tthe story row of open item game-soak-2, which has no row'
  run cmd_route
  assert_line 'fleet-dispatch: routed 1 unowned row(s) to their owner'
  assert_line 'fleet-dispatch: linked 3 story row(s) to their queue item'
  assert_equal "$(agent-queue show game-soak-2 --json | jq -r .row)" game:gs-1
  assert_equal "$(agent-queue show game-gated-4 --json | jq -r .row)" game:gs-3
  # A row no route moves (the epic, held for the human) keeps its state and why and only carries the link.
  assert_equal "$(agent-queue show game-epic-7 --json | jq -r .row)" game:ge-6
  # NEGATIVE CONTROL: a row a live item names stays that item's, though its item: line names another; the row with a
  # gate move and the doing row are not linked this pass.
  for s in game-drill-3 game-waits-5 game-doing-6; do assert_equal "$(agent-queue show "$s" --json | jq -r '.row // ""')" ''; done
}

@test "route: a dead #after/ gate (its row dropped or never filed) comes off and the row is judged again; an open target keeps its gate (plan mighty-dawn P13, ar-7842)" {
  kpi_bar 0
  project game beta "$SANDBOX/repos/game"
  row game agent gm-1 "- [ ] fix(game): plain and open $T <!-- id:gm-1 -->"
  row game agent gm-5 "- [ ] fix(game): where gd-2's work went $T <!-- id:gm-5 -->"
  row game agent gd-1 "- [x] fix(game): not needed $T <!-- id:gd-1 dropped: not needed -->"
  row game agent gd-2 "- [x] fix(game): split $T <!-- id:gd-2 dropped: moved: agent rows gm-5 -->"
  row game agent gu-1 "- [ ] fix(game): after a dropped row $T #after/gd-1 <!-- id:gu-1 -->"
  row game agent gu-2 "- [ ] fix(game): after a row never filed $T #after/gx-404 <!-- id:gu-2 -->"
  row game agent gu-3 "- [ ] fix(game): after an open row $T #after/gm-1 <!-- id:gu-3 -->"
  row game agent gu-4 "- [ ] fix(game): after a row whose work moved $T #after/gd-2 <!-- id:gu-4 -->"
  row game agent gu-5 "- [ ] fix(game): a date for a row $T #after/2026-11-23 <!-- id:gu-5 -->"
  row game agent gu-6 "- [ ] fix(game): after a dropped and an open row $T #after/gd-1 #after/gm-1 <!-- id:gu-6 -->"
  run moves_of gu-1 gu-2 gu-3 gu-4 gu-5 gu-6
  assert_output $'gu-1 waits false ungate\ngu-2 waits false ungate\ngu-3 waits true -\ngu-4 waits false ungate\ngu-5 waits false -\ngu-6 waits false ungate'
  run cmd_route
  assert_success
  assert_output --partial 'routed 4 unowned row(s) to their owner'
  grep -qxF 'notes --profile bnb ptask game --agent tag --remove after/gd-1 gu-1' "$NOTES_FIXTURE/calls.log" || fail "$(cat "$NOTES_FIXTURE/calls.log")"
  grep -qxF 'notes --profile bnb ptask game --agent tag --remove after/gx-404 gu-2' "$NOTES_FIXTURE/calls.log"
  grep -qxF 'notes --profile bnb ptask game --agent tag --remove after/gd-1 gu-6' "$NOTES_FIXTURE/calls.log"
  # A dropped row whose work moved to an open row: route follows it there, as reap's follow_moved_gates would.
  grep -qxF 'notes --profile bnb ptask game --agent tag --remove after/gd-2 --add after/gm-5 gu-4' "$NOTES_FIXTURE/calls.log"
  grep -q 'route: ungate game agent row gu-1 (#after/gd-1 waits on a row dropped or never filed' "$FLEET_DISPATCH_JOURNAL"
  # The judge reads each ungated row again: its line changed, so no verdict holds it, and it is ready.
  run moves_of gu-1 gu-2 gu-4 gu-6
  assert_output $'gu-1 ready true -\ngu-2 ready true -\ngu-4 waits true -\ngu-6 waits true -'
  local agent; agent=$(cut -f2 "$NOTES_FIXTURE/rows.game.agent")
  grep -q '^- \[ \] fix(game): after a dropped and an open row .*#after/gm-1 <!-- id:gu-6 -->' <<<"$agent"
  grep -q '#after/gm-5 <!-- id:gu-4 -->' <<<"$agent"
  # NEGATIVE CONTROL: an open target keeps its gate, and a date's dead gate (its why names the fix) gets no move.
  grep -q '#after/gm-1 <!-- id:gu-3 -->' <<<"$agent"
  grep -q '#after/2026-11-23 <!-- id:gu-5 -->' <<<"$agent"
  run grep -E 'ptask .* (gu-3|gu-5)$' "$NOTES_FIXTURE/calls.log"
  assert_failure
}

@test "route: a dead #outbox/ gate (no line from that item waits) comes off, and the row waits on any row filed #from/ it instead (ar-8441)" {
  kpi_bar 0
  project game beta "$SANDBOX/repos/game"
  row game agent gm-1 "- [ ] fix(game): plain and open $T <!-- id:gm-1 -->"
  row game agent gf-1 "- [ ] fix(game): the follow-up triage filed $T #from/sess-a <!-- id:gf-1 -->"
  row game agent gb-1 "- [ ] fix(game): returned on a line triage filed $T #outbox/sess-a <!-- id:gb-1 -->"
  row game agent gb-2 "- [ ] fix(game): returned on a line since dropped $T #outbox/sess-b #after/gm-1 <!-- id:gb-2 -->"
  # gf-3 was filed from sess-c but already waits on gb-3, so gating gb-3 on it would be a cycle.
  row game agent gf-3 "- [ ] fix(game): filed, after the returned row $T #from/sess-c #after/gb-3 <!-- id:gf-3 -->"
  row game agent gb-3 "- [ ] fix(game): returned, its follow-up behind it $T #outbox/sess-c <!-- id:gb-3 -->"
  run moves_of gb-1 gb-2 gb-3
  assert_output $'gb-1 waits false ungate\ngb-2 waits false ungate\ngb-3 waits false ungate'
  run cmd_row_state --dry-run --json
  assert_equal "$(jq -r '.rows[] | select(.key == "gb-1") | .why' <<<"$output")" \
    '#outbox/sess-a waits on an outbox line no longer there (triage filed it and the rewrite missed, or it was dropped): route takes the gate off, and the judge reads the row again (or gates it on the open rows that took over that work)'
  run cmd_route
  assert_success
  assert_output --partial 'routed 3 unowned row(s) to their owner'
  grep -qxF 'notes --profile bnb ptask game --agent tag --remove outbox/sess-a --add after/gf-1 gb-1' "$NOTES_FIXTURE/calls.log" || fail "$(cat "$NOTES_FIXTURE/calls.log")"
  grep -qxF 'notes --profile bnb ptask game --agent tag --remove outbox/sess-b gb-2' "$NOTES_FIXTURE/calls.log"
  grep -qxF 'notes --profile bnb ptask game --agent tag --remove outbox/sess-c gb-3' "$NOTES_FIXTURE/calls.log"
  run moves_of gb-1 gb-2
  assert_output $'gb-1 waits true -\ngb-2 waits true -'
  # NEGATIVE CONTROL: the open #after/ beside the dead gate stays, and the filed row is not gated on itself.
  grep -q '#after/gm-1 <!-- id:gb-2 -->' "$NOTES_FIXTURE/rows.game.agent"
  run grep -E 'ptask .* gf-1$' "$NOTES_FIXTURE/calls.log"
  assert_failure
}

@test "route: a #pr/ gate on a PR closed unmerged comes off and the row is judged again; an open PR keeps its gate (ar-8776)" {
  kpi_bar 0
  project game beta "$SANDBOX/repos/game"
  export AGENT_QUEUE_PR_CACHE="$SANDBOX/pr-cache"
  # PR 7 closed unmerged, PR 8 is open, PR 9 cannot be read; no repo list answers, so each is read by its own view.
  gh_script '[ "$2" != list ] || exit 1; case "$3" in 7) echo CLOSED ;; 9) exit 1 ;; *) echo OPEN ;; esac'
  row game agent gm-1 "- [ ] fix(game): plain and open $T <!-- id:gm-1 -->"
  row game agent gp-1 "- [ ] fix(game): after a PR closed unmerged $T #pr/o/game/7 <!-- id:gp-1 -->"
  row game agent gp-2 "- [ ] fix(game): after an open PR $T #pr/o/game/8 <!-- id:gp-2 -->"
  row game agent gp-3 "- [ ] fix(game): after a closed PR and an open row $T #pr/o/game/7 #after/gm-1 <!-- id:gp-3 -->"
  row game agent gp-4 "- [ ] fix(game): after a PR the forge cannot read $T #pr/o/game/9 <!-- id:gp-4 -->"
  row game agent gp-5 "- [ ] fix(game): after a malformed PR tag $T #pr/o/game/7x <!-- id:gp-5 -->"
  run moves_of gp-1 gp-2 gp-3 gp-4 gp-5
  assert_output $'gp-1 waits false ungate\ngp-2 waits true -\ngp-3 waits false ungate\ngp-4 waits true -\ngp-5 waits false -'
  run cmd_row_state --dry-run --json
  assert_equal "$(jq -r '.rows[] | select(.key == "gp-1") | .why' <<<"$output")" \
    '#pr/o/game/7 waits on a PR closed unmerged: route takes the gate off, and the judge reads the row again (or gates it on the open rows that took over that work)'
  # A malformed tag is dead for its own reason, which only a person fixes: it stays "never clears", with no move.
  run cmd_row_state --dry-run
  assert_equal "$(grep -c 'never clears' <<<"$output")" 1
  assert_line --regexp '^  gp-5 \(game\): waits, owner the clearer of its gate: #pr/o/game/7x never clears: '
  run cmd_route
  assert_success
  assert_output --partial 'routed 2 unowned row(s) to their owner'
  grep -qxF 'notes --profile bnb ptask game --agent tag --remove pr/o/game/7 gp-1' "$NOTES_FIXTURE/calls.log" || fail "$(cat "$NOTES_FIXTURE/calls.log")"
  grep -qxF 'notes --profile bnb ptask game --agent tag --remove pr/o/game/7 gp-3' "$NOTES_FIXTURE/calls.log"
  run moves_of gp-1 gp-3
  assert_output $'gp-1 ready true -\ngp-3 waits true -'
  # NEGATIVE CONTROL: the open, unreadable and malformed PR gates and the open #after/ beside the dead gate stay.
  grep -q '#pr/o/game/8 <!-- id:gp-2 -->' "$NOTES_FIXTURE/rows.game.agent"
  grep -q '#after/gm-1 <!-- id:gp-3 -->' "$NOTES_FIXTURE/rows.game.agent"
  grep -q '#pr/o/game/9 <!-- id:gp-4 -->' "$NOTES_FIXTURE/rows.game.agent"
  grep -q '#pr/o/game/7x <!-- id:gp-5 -->' "$NOTES_FIXTURE/rows.game.agent"
  run grep -E 'ptask .* (gp-2|gp-4|gp-5)$' "$NOTES_FIXTURE/calls.log"
  assert_failure
}

@test "route: a skip whose rule no route maps, and a row fleet-triage filed by key, carry no move" {
  route_board
  row game agent gk-1 "- [ ] check(watch): board-chain tripped since 2026-11-05, expected: x #high $T <!-- id:gk-1 -->"
  row game agent gz-1 "- [ ] fix(game): judged by an old rule $T <!-- id:gz-1 -->"
  skipv gk-1 needs-person; skipv gz-1 fits
  run cmd_row_state --dry-run --json
  assert_equal "$(jq -r '.rows[] | select(.key | IN("gk-1", "gz-1")) | "\(.key) \(.state) \(.owner) \(.move // "-")"' <<<"$output" | sort)" \
    "gk-1 skipped fleet-triage triage, its route -
gz-1 skipped none -"
  run cmd_route --dry-run
  refute_output --partial 'gk-1'
  refute_output --partial 'gz-1'
}

@test "starved: a row whose gate never clears trips at once; a row route could move and did not, on the second record" {
  contract_board
  # a date written as an #after/ is dead with a fix its why names, so no route takes it off (go-5's gone row is route's)
  row game agent go-15 "- [ ] fix(game): a date for a row $T #after/2026-11-23 <!-- id:go-15 -->"
  run stuck_rows
  assert_output ''
  run row_state_write; assert_success
  run stuck_rows
  assert_output --regexp '^go-15 \(game, waits\): #after/2026-11-23 never clears: .*a date is an at gate'
  assert_equal "${#lines[@]}" 1
  run starved_side "$output"
  assert_failure
  assert_line --index 0 --partial 'board rows gated on what can never clear, or that route did not move on two passes in a row:'
  # A second record with the same moves unowned: route had a pass to take each and did not.
  run row_state_write; assert_success
  run stuck_rows
  assert_equal "${#lines[@]}" 8
  assert_line 'go-13 (game, shaping): judge: prod-write: writes prod data, and it names no person'
  assert_line --regexp '^go-5 \(game, waits\): #after/gx-404 waits on a row dropped or never filed: '
  assert_line 'go-7 (game, waits): judge: waits: waits on gm-1 landing, to be gated #after/gm-1'
  # go-6's unasked #rbw/ gate is a sheet move (mighty-dawn P12), so a second record still unowned trips.
  assert_line 'go-6 (game, human): no ask puts its secret to the human: infra/key2 not in rbw yet'
  # NEGATIVE CONTROL: an unowned row no route moves (a failed-run hold no ask puts to the human) is the row-state
  # report's, not a trip.
  refute_line --partial 'go-8 '
  # A backlog over DISPATCH_EXIT_MAX, or a promote hold, left route no room to take every move: only the dead gate trips.
  DISPATCH_EXIT_MAX=1 run stuck_rows
  assert_equal "${#lines[@]}" 1
  assert_line --regexp '^go-15 '
  local held_fn; held_fn=$(declare -f stage_held)
  stage_held() { echo "held: test"; }
  run stuck_rows
  assert_equal "${#lines[@]}" 1
  eval "$held_fn"
  # No stuck rows, no header and rc 0.
  run starved_side ''
  assert_success
  assert_output ''
}

@test "starved: a row-state record older than DISPATCH_STARVED_MIN names nothing, and one before it twice that old is no pass before (ar-5747)" {
  contract_board
  row game agent go-15 "- [ ] fix(game): a date for a row $T #after/2026-11-23 <!-- id:go-15 -->"
  run row_state_write; assert_success
  run row_state_write; assert_success
  run stuck_rows
  assert_equal "${#lines[@]}" 8
  # A host that retakes the fleet lease keeps its last tenure's record until its first pass: that is no record.
  touch -d "-$(( DISPATCH_STARVED_MIN + 1 )) min" "$ROW_STATE"
  run stuck_rows
  assert_success
  assert_output ''
  # Its first pass moves that record to the one before: unowned on it is not two passes in a row, so only the dead gate trips.
  touch "$ROW_STATE"
  touch -d "-$(( DISPATCH_STARVED_MIN * 2 + 1 )) min" "$ROW_STATE_PREV"
  run stuck_rows
  assert_equal "${#lines[@]}" 1
  assert_line --regexp '^go-15 \(game, waits\): #after/2026-11-23 never clears: '
}

@test "starved: rows no route moves, unowned on two pass records over the bar, page; one record, a stale or held pair, or a pass at the bar, do not (mighty-dawn P16)" {
  contract_board
  run unowned_streak
  assert_output ''
  run row_state_write; assert_success
  # Each pass appends one record to the dispatch store: the count, over the bar, route's turn, the unowned keys and
  # those of them no move takes.
  assert_equal "$(jq -c '[.board_unowned_rows, .over, .routed, (.unowned | length), (.nomove | index("go-8") != null), (.nomove | index("go-6")), (.ts | test("^[0-9-]{10}T[0-9:]{8}Z$"))]' "$FLEET_DISPATCH_DIR/unowned.jsonl")" \
    '[12,true,true,12,true,null,true]'
  # One pass above the bar is route's to move in that pass: no page yet.
  run unowned_streak
  assert_output ''
  run row_state_write; assert_success
  run unowned_streak
  assert_equal "${#lines[@]}" 2
  assert_line --index 0 --regexp '^rows unowned with no move on two passes in a row: .*go-8'
  # NEGATIVE CONTROL: a row route moves (go-6's sheet move) is stuck_rows', never this line's.
  refute_line --index 0 --partial 'go-6'
  assert_line --index 1 'board_unowned_rows read 12 then 12, above its kpi-thresholds bar board_unowned_rows_max, with rows no route moves unowned on both passes (fleet-dispatch row-state --dry-run says why)'
  local kpi=$output
  run starved_side '' "$kpi"
  assert_failure
  # The KPI line is last, so the red triage files from it signs the same whichever rows are unowned.
  assert_line --index -1 --partial 'board_unowned_rows read 12 then 12, above its kpi-thresholds bar'
  refute_line --partial 'board rows gated on what can never clear'
  # The trip counts its rows for the record stats publishes, so the hub draws it on promote with that count
  # (queue_verdict.rs), never as an urgent item on dispatch; the page's reason line says the same.
  unowned_both | grep -qx go-8
  local starve_marks="$SANDBOX/marks" n
  : >"$starve_marks"; starved_side '' "$kpi" >/dev/null || :
  n=$(unowned_both | grep -c .)
  assert_equal "$(grep -c '^row:' "$starve_marks")" "$n"
  run starve_reason "$starve_marks"
  assert_output "reason: $n board row(s) stuck: unowned with no route move, or on a gate that never clears"
  # A pair whose latest record is older than DISPATCH_STARVED_MIN is no streak: dispatch stopped, which others page.
  cp "$FLEET_DISPATCH_DIR/unowned.jsonl" "$SANDBOX/u"
  jq -c '.ts = "2026-01-01T00:00:00Z"' "$SANDBOX/u" > "$FLEET_DISPATCH_DIR/unowned.jsonl"
  run unowned_streak
  assert_output ''
  cp "$SANDBOX/u" "$FLEET_DISPATCH_DIR/unowned.jsonl"
  # Under a promote hold route moves nothing: once both records were taken under it, no page.
  local held_fn; held_fn=$(declare -f stage_held)
  stage_held() { [ "$1" = promote ] && echo "held: test"; }
  run row_state_write; assert_success
  run row_state_write; assert_success
  assert_equal "$(tail -n 1 "$FLEET_DISPATCH_DIR/unowned.jsonl" | jq .routed)" false
  run unowned_streak
  assert_output ''
  eval "$held_fn"
  # NEGATIVE CONTROL: a pass at or under the bar ends the streak.
  run row_state_write; assert_success
  kpi_bar 99
  run row_state_write; assert_success
  assert_equal "$(tail -n 1 "$FLEET_DISPATCH_DIR/unowned.jsonl" | jq -c '[.board_unowned_rows, .over]')" '[12,false]'
  run unowned_streak
  assert_output ''
  run starved_side '' ''
  assert_success
  assert_output ''
}

@test "unowned_record keeps the newest DISPATCH_UNOWNED_KEEP records once the log passes twice that" {
  local i
  for i in 1 2 3 4; do DISPATCH_UNOWNED_KEEP=2 unowned_record "{\"board_unowned_rows\":$i,\"rows\":[]}" 0; done
  assert_equal "$(wc -l < "$FLEET_DISPATCH_DIR/unowned.jsonl")" 4
  DISPATCH_UNOWNED_KEEP=2 unowned_record '{"board_unowned_rows":5,"rows":[{"key":"x-1","live":false,"move":null},{"key":"x-3","live":false,"move":"sheet"},{"key":"x-2","live":true,"move":null}]}' 1
  assert_equal "$(jq -c '[.board_unowned_rows, .over, .unowned, .nomove]' "$FLEET_DISPATCH_DIR/unowned.jsonl" | paste -sd' ')" '[4,false,[],[]] [5,true,["x-1","x-3"],["x-1"]]'
}
