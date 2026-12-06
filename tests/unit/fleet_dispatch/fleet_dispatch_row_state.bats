#!/usr/bin/env bats
# fleet-dispatch row-state: the Board contract (QUEUE.md "Board contract"; plan mighty-dawn P1, ar-7751). Each open agent
# row gets one state of the contract's table and the owner that moves it, and a row whose owner is not live is unowned
# and counted in board_unowned_rows. The report moves nothing; `route` moves the rows it reads (cmd_route), and starved reads
# the pass's record of it (stuck_rows).
# One of the tests/unit/fleet_dispatch/*.bats files; the fixtures and setup they share are in main.bash beside it.
# shard-seconds: 20 (estimated: eight tests, each a candidates walk of a small board; tests/shard.sh reads it until main's table lists this file)

load 'main'

# contract_board -- game agent rows, one per state of the table with a live owner (gm-*) and one per unowned shape (go-*),
# with what each needs: an item, an ask, rbw, verdicts, inbox-plan on; and one row of arc, a project that is off.
contract_board() {
  kpi_bar 0
  export DISPATCH_OFF_PROJECTS=arc
  mkdir -p "$SANDBOX/repos/arc"
  project game beta "$SANDBOX/repos/game"
  project arc beta "$SANDBOX/repos/arc"
  gate_rbw
  gate_ask a1 pending
  stub agentctl 'exit 0'
  row game agent gm-1 "- [ ] fix(game): plain and startable $T <!-- id:gm-1 -->"
  row game agent gm-2 "- [ ] fix(game): queued already $T <!-- id:gm-2 -->"
  row game agent gm-3 "- [ ] feat(game): the parent $T <!-- id:gm-3 -->"
  row game agent gm-4 "- [ ] fix(game): a child of gm-3 $T #of/gm-3 <!-- id:gm-4 -->"
  row game agent gm-5 "- [ ] fix(game): years out $T #at/2099-01-01/0000 <!-- id:gm-5 -->"
  row game agent gm-6 "- [ ] fix(game): waits on the ask $T #ask/a1 <!-- id:gm-6 -->"
  row game agent gm-7 "- [ ] fix(game): after a startable row $T #after/gm-1 <!-- id:gm-7 -->"
  row game agent gm-8 "- [ ] fix(game): a key the human was asked for $T #rbw/infra/key1 <!-- id:gm-8 -->"
  # gm-13 was skipped on its old text: the edit is judged afresh, so that skip no longer holds it.
  row game agent gm-13 "- [ ] fix(game): skipped before its edit $T <!-- id:gm-13 -->"
  row game agent gm-10 "- [ ] feat(game): split me first $T #plan <!-- id:gm-10 -->"
  # gm-11 is tier 3 with no worker tag: the tier-3 gate takes it (t3_picks), so dispatch owns it (mighty-dawn P5).
  row game agent gm-11 "- [ ] fix(game): a tier-3 row #tier/3 <!-- id:gm-11 -->"
  # gm-12 needs shaping but already waits on an ask, whose answer decides it.
  row game agent gm-12 "- [ ] feat(game): split me, asked already $T #plan #ask/a1 <!-- id:gm-12 -->"
  row arc agent ar-1 "- [ ] fix(arc): the cabinet light $T <!-- id:ar-1 -->"
  row game agent go-1 "- [/] fix(game): started with no item $T <!-- id:go-1 -->"
  row game agent go-3 "- [ ] design(game): a new menu look $T #low <!-- id:go-3 -->"
  row game agent go-4 "- [ ] fix(game): a playtest tier no worker takes #tier/3 <!-- id:go-4 -->"
  row game agent go-5 "- [ ] fix(game): after a row that is gone $T #after/gx-404 <!-- id:go-5 -->"
  row game agent go-6 "- [ ] fix(game): a key nobody asked for $T #rbw/infra/key2 <!-- id:go-6 -->"
  row game agent go-7 "- [ ] fix(game): parked by an exit $T <!-- id:go-7 -->"
  row game agent go-8 "- [ ] fix(game): failed and held $T <!-- id:go-8 -->"
  row game agent go-9 "- [ ] fix(game): after an unowned row $T #after/go-4 <!-- id:go-9 -->"
  row game agent go-10 "- [ ] fix(game): one half of a cycle $T #after/go-11 <!-- id:go-10 -->"
  row game agent go-11 "- [ ] fix(game): the other half $T #after/go-10 <!-- id:go-11 -->"
  row game agent go-12 "- [ ] fix(game): sent to its Inbox, back on the board $T <!-- id:go-12 -->"
  row game agent go-13 "- [ ] fix(game): a judge skip with no exit $T <!-- id:go-13 -->"
  # go-14 was skipped, then its exit was written: the exit record parks it, not the exit-less skip before it.
  row game agent go-14 "- [ ] fix(game): skipped, then given its exit $T <!-- id:go-14 -->"
  board_item gm-2 "$(date -u +%Y-%m-%dT%H:%M:%SZ)"
  stub agent-ask 'printf "q1\tgame\t\tpending\tquestion\tAdd infra/key1 and infra/key20 to rbw?\n"'   # key20 is not key2: an ask names a key as a whole word
  verdict game agent go-13 skip
  verdict game agent go-14 skip
  verdict game agent gm-4 dispatch
  verdict game agent gm-13 skip
  verdict game agent go-7 skip
  verdict game agent go-8 failed
  verdict game agent go-12 skip
  jq -c 'if .key == "go-7" then .exit = "ask" | .reason = "waits on the vendor" elif .key == "go-12" then .exit = "inbox" | .reason = "too vague"
    elif .key == "go-8" then .hold = true
    elif .key == "go-13" then .rule = "prod-write" | .reason = "writes prod data" elif .key == "gm-13" then .line = "an older text" else . end' "$FLEET_DISPATCH_DIR/verdicts.jsonl" > "$SANDBOX/v" && mv "$SANDBOX/v" "$FLEET_DISPATCH_DIR/verdicts.jsonl"
  verdict game agent go-14 skip
  { head -n -1 "$FLEET_DISPATCH_DIR/verdicts.jsonl"; tail -n 1 "$FLEET_DISPATCH_DIR/verdicts.jsonl" | jq -c '.exit = "ask" | .reason = "waits on the vendor"'; } > "$SANDBOX/v" \
    && mv "$SANDBOX/v" "$FLEET_DISPATCH_DIR/verdicts.jsonl"
}

@test "row-state: each state of the table names its owner, and each row whose owner is not live is unowned, with why (ar-7751)" {
  contract_board
  run cmd_row_state --dry-run
  assert_failure 1
  assert_line '12 of 26 open agent row(s) have no live owner (QUEUE.md, Board contract); a report, nothing moved:'
  assert_line '  gm-1 (game): ready, owner dispatch'
  assert_line '  gm-2 (game): started, owner its queue item'
  assert_line '  gm-3 (game): parent, owner its child rows: 1 open child row(s)'
  # NEGATIVE CONTROL: a row the judge passed is ready.
  assert_line '  gm-4 (game): ready, owner dispatch'
  assert_line '  gm-5 (game): waits, owner the clearer of its gate: #at/2099-01-01/0000'
  assert_line '  gm-6 (game): human, owner the human, by one ask: #ask/a1'
  assert_line '  gm-7 (game): waits, owner the clearer of its gate: #after/gm-1'
  assert_line '  gm-8 (game): human, owner the human, by one ask: #rbw/infra/key1'
  assert_line '  gm-13 (game): ready, owner dispatch'
  assert_line --regexp '^  gm-10 \(game\): shaping, owner the planner: #plan, waits on inbox-plan[^[]*$'
  assert_line '  gm-11 (game): ready, owner dispatch'
  assert_line '  gm-12 (game): human, owner the human, by one ask: needs shaping (#plan), which its open ask decides: #ask/a1'
  assert_line '  ar-1 (arc): project off, owner none while the project is off: no worker covers arc: it is on DISPATCH_OFF_PROJECTS, so its rows stay with the human'
  assert_line '  go-1 (game): started, owner its queue item: started with no live queue item [unowned]'
  assert_line --regexp '^  go-3 \(game\): human, owner the human, by one ask: kind design is off, and no ask puts it to the human \[unowned\]$'
  assert_line '  go-4 (game): none, owner none: no worker takes it: tier3 skip: playtest [unowned]'
  assert_line --regexp '^  go-5 \(game\): waits, owner the clearer of its gate: #after/gx-404 never clears: .+ \[unowned\]$'
  assert_line '  go-6 (game): human, owner the human, by one ask: #rbw/infra/key2 has no open ask for the human to add it [unowned]'
  assert_line '  go-7 (game): human, owner the human, by one ask: parked by its ask exit: waits on the vendor, and no ask puts it to the human [unowned]'
  assert_line '  go-8 (game): human, owner the human, by one ask: held by its failed runs (DISPATCH_FIX_TRIES, or one marked hold), and no ask puts it to the human [unowned]'
  assert_line '  go-9 (game): waits, owner the clearer of its gate: #after/go-4, whose owner is not live [unowned]'
  assert_line '  go-10 (game): waits, owner the clearer of its gate: #after/go-11, whose owner is not live [unowned]'
  assert_line '  go-11 (game): waits, owner the clearer of its gate: #after/go-10, whose owner is not live [unowned]'
  # A row its inbox exit moved off the board and the human put back is judged afresh: that exit is no longer in force.
  assert_line '  go-12 (game): ready, owner dispatch'
  # A skip with no exit holds the row from dispatch, never ready. The pass records this after skip_exits, so a skip
  # still without an exit is one skip_exits did not take (promote held, a cap, a row it leaves): unowned.
  assert_line '  go-13 (game): skipped, owner skip_exits: judge: prod-write: writes prod data, and skip_exits gave it no exit [unowned]'
  assert_line '  go-14 (game): human, owner the human, by one ask: parked by its ask exit: waits on the vendor, and no ask puts it to the human [unowned]'
  # The unowned rows come first, so the report leads with what is wrong.
  assert_line --index 1 --partial ' [unowned]'
  assert_line --index 12 --partial ' [unowned]'
  refute_line --index 13 --partial ' [unowned]'
  assert_line '  human, the human, by one ask: 8 (5 unowned)'
  assert_line '  none, none: 1 (1 unowned)'
  assert_line '  parent, its child rows: 1'
  assert_line '  project off, none while the project is off: 1'
  assert_line '  ready, dispatch: 5'
  assert_line '  skipped, skip_exits: 1 (1 unowned)'
  assert_line '  shaping, the planner: 1'
  assert_line '  started, its queue item: 2 (1 unowned)'
  assert_line '  waits, the clearer of its gate: 6 (4 unowned)'
  assert_line --index -1 'board_unowned_rows=12'
  run cmd_row_state --json --dry-run
  assert_failure 1
  assert_equal "$(jq -c '[.board_unowned_rows, (.rows | length), (.counts | map(.rows) | add), (.rows[0] | keys)]' <<<"$output")" \
    '[12,26,26,["key","live","owner","project","state","why"]]'
}

@test "row-state: a row that needs shaping (size L, no brief, #plan with inbox-plan off) is the planner's and unowned on the board; a briefed M row is ready" {
  kpi_bar 0
  project game beta "$SANDBOX/repos/game"
  stub agentctl '[ "$1 $2" = "enabled inbox-plan" ] && { echo "inbox-plan is off (ENABLED=no); agentctl enable inbox-plan turns it on" >&2; exit 1; }; exit 0'
  row game agent gs-1 "- [ ] feat(game): the whole store #size/l $T <!-- id:gs-1 -->"
  row game agent gs-2 "- [ ] fix(game): no words on it #size/s $T <!-- id:gs-2 -->"
  row game agent gs-3 "- [ ] feat(game): split me first #size/m $T #plan <!-- id:gs-3 -->"
  row game agent gs-4 "- [ ] fix(game): a small briefed one #size/m $T <!-- id:gs-4 -->"
  row game agent gs-5 "- [ ] epic(game): the big one #size/l $T <!-- id:gs-5 -->"
  : > "$NOTES_FIXTURE/board.rows"
  for k in gs-1 gs-2 gs-4 gs-5; do board_row game agent "$k" '[]' '["done looks like: it works"]'; done
  board_row game agent gs-3 '["plan"]' '["done looks like: it works"]'
  jq -c '.size = (.raw | capture("#size/(?<s>[a-z]+)").s) | if .id == "gs-2" then .unbriefed = true | .details = [] elif .id == "gs-5" then .type = "epic" else . end' \
    "$NOTES_FIXTURE/board.rows" > "$SANDBOX/b" && mv "$SANDBOX/b" "$NOTES_FIXTURE/board.rows"
  run cmd_row_state --dry-run
  assert_failure 1
  assert_line '  gs-1 (game): shaping, owner the planner: needs shaping (size L), which the planner does from the Inbox, not the board [unowned]'
  assert_line '  gs-2 (game): shaping, owner the planner: needs shaping (no brief), which the planner does from the Inbox, not the board [unowned]'
  assert_line --regexp '^  gs-3 \(game\): shaping, owner the planner: #plan, waits on inbox-plan, but inbox-plan is off .+ \[unowned\]$'
  # NEGATIVE CONTROL: the same feed, a briefed M row with no gate, is ready.
  assert_line '  gs-4 (game): ready, owner dispatch'
  # An epic sized L is not too big, as dispatch's TOO_BIG_JQ reads it: this fixture's kind policy holds it, not its size.
  assert_line '  gs-5 (game): human, owner the human, by one ask: kind epic is off, and no ask puts it to the human [unowned]'
  assert_line '  shaping, the planner: 3 (3 unowned)'
  assert_line --index -1 'board_unowned_rows=4'
}

@test "row-state: negative control, a healthy gated row is not flagged and the same row with a dead clearer is; the KPI bar sets the rc" {
  kpi_bar 0
  project game beta "$SANDBOX/repos/game"
  gate_ask a1 pending
  row game agent gm-1 "- [ ] fix(game): waits on the ask $T #ask/a1 <!-- id:gm-1 -->"
  row game agent gm-2 "- [ ] fix(game): waits on gm-1 $T #after/gm-1 <!-- id:gm-2 -->"
  run cmd_row_state --dry-run
  assert_success
  assert_line '  human, the human, by one ask: 1'
  assert_line '  waits, the clearer of its gate: 1'
  assert_line --index -1 'board_unowned_rows=0'
  # The clearer dies: the ask is cancelled, so the gate never clears, and the row after it loses its owner with it.
  gate_ask a1 cancelled
  run cmd_row_state --dry-run
  assert_failure 1
  assert_line --regexp '^  gm-1 \(game\): human, owner the human, by one ask: #ask/a1 never clears: .+ \[unowned\]$'
  assert_line '  gm-2 (game): waits, owner the clearer of its gate: #after/gm-1, whose owner is not live [unowned]'
  assert_line --index -1 'board_unowned_rows=2'
  # At the bar it is a report, not a trip.
  kpi_bar 2
  run cmd_row_state --dry-run
  assert_success
  assert_line --index -1 'board_unowned_rows=2'
}

@test "row-state: it takes --dry-run alone (route moves rows), and a failed read is unreadable (rc 2), never a count" {
  kpi_bar 0
  project game beta "$SANDBOX/repos/game"
  row game agent gm-1 "- [ ] fix(game): plain $T <!-- id:gm-1 -->"
  run cmd_row_state
  assert_failure 2
  assert_output --partial 'usage: fleet-dispatch row-state --dry-run [--json]'
  run cmd_row_state --dry-run --apply
  assert_failure 2
  assert_output --partial 'usage: '
  touch "$NOTES_FIXTURE/board.no_open_of"
  run cmd_row_state --dry-run
  assert_failure 2
  assert_output 'unreadable: notes board --json has no open_of, so no parent row is known'
  rm "$NOTES_FIXTURE/board.no_open_of"
  cmd_candidates() { return 1; }
  run cmd_row_state --dry-run
  assert_failure 2
  assert_output 'unreadable: fleet-dispatch candidates failed'
  unset -f cmd_candidates; source "$REPO_ROOT/.local/src/fleet-dispatch/lib/row-facts.sh"
  kpi_bar lots
  run cmd_row_state --dry-run
  assert_failure 2
  assert_output --partial 'unreadable: board_unowned_rows_max'
  # A bar that is missing is unreadable too, never a bar of 0.
  : > "$KPI_THRESHOLDS"
  run cmd_row_state --dry-run
  assert_failure 2
  assert_output --partial 'unreadable: no board_unowned_rows_max in '
  stub agent-queue 'exit 1'
  run cmd_row_state --dry-run
  assert_failure 2
  assert_output --partial 'unreadable: '
}

@test "row-state: an #rbw/ gate reads the open asks, and an ask list that fails is unreadable, not every key unasked" {
  kpi_bar 0
  project game beta "$SANDBOX/repos/game"
  gate_rbw
  row game agent gm-1 "- [ ] fix(game): a key $T #rbw/infra/key1 <!-- id:gm-1 -->"
  stub agent-ask 'exit 1'
  run cmd_row_state --dry-run
  assert_failure 2
  assert_output 'unreadable: agent-ask list --all --open failed'
  # NEGATIVE CONTROL: with no #rbw/ gate waiting, no ask is read, so the same failing agent-ask costs nothing.
  sed -i 's| #rbw/infra/key1||' "$NOTES_FIXTURE/rows.game.agent"
  run cmd_row_state --dry-run
  assert_success
  assert_line --index -1 'board_unowned_rows=0'
}

@test "route: an unowned shaping row is unfiled to its Inbox; a human row with no gate of its own, or a shaping row an open row gates on, gets one start/drop ask, once; the rest stay" {
  kpi_bar 0
  project game beta "$SANDBOX/repos/game"
  gate_rbw
  stub agentctl '[ "$1 $2" = "enabled inbox-plan" ] && { echo "inbox-plan is off (ENABLED=no)" >&2; exit 1; }; exit 0'
  stub agent-ask 'printf "%s\n" "agent-ask $*" >> "$NOTES_FIXTURE/calls.log"; case "$1" in post) echo ask-1 ;; list) printf "q1\tgame\t\tpending\tquestion\tAdd infra/key1 to rbw?\n" ;; esac; exit 0'
  row game agent gm-1 "- [ ] fix(game): plain and startable $T <!-- id:gm-1 -->"
  row game agent gs-3 "- [ ] feat(game): split me first $T #plan <!-- id:gs-3 -->"
  row game agent go-3 "- [ ] design(game): a new menu look $T #low <!-- id:go-3 -->"
  row game agent go-6 "- [ ] fix(game): a key nobody asked for $T #rbw/infra/key2 <!-- id:go-6 -->"
  # gs-4 is shaping too, but gm-2 waits #after/ on it: an unfile would leave that gate dead (ar-1380), so it is asked.
  row game agent gs-4 "- [ ] feat(game): split me too $T #plan <!-- id:gs-4 -->"
  row game agent gm-2 "- [ ] fix(game): after the split $T #after/gs-4 <!-- id:gm-2 -->"
  # gs-5 is shaping and already on an ask: the ask owns it.
  row game agent gs-5 "- [ ] feat(game): asked already $T #plan #ask/q1/start <!-- id:gs-5 -->"
  run cmd_route --dry-run
  assert_success
  assert_line --regexp $'^inbox\tgame\tgs-3\t#plan, waits on inbox-plan'
  assert_line $'ask\tgame\tgo-3\tkind design is off, and no ask puts it to the human'
  assert_line --regexp $'^ask\tgame\tgs-4\t'
  # An #rbw/ gate no ask names is asked, the ask naming the entry (mighty-dawn P5).
  assert_line $'ask\tgame\tgo-6\t#rbw/infra/key2 has no open ask for the human to add it'
  # NEGATIVE CONTROL: a ready row, a row on an open ask and the row that waits behind gs-4 stay.
  refute_output --partial 'gm-1'
  refute_output --partial 'gs-5'
  refute_output --partial 'gm-2'
  ! grep -qsE ' unfile |agent-ask post' "$NOTES_FIXTURE/calls.log" || fail "the dry run moved a row"
  : > "$NOTES_FIXTURE/calls.log"
  run cmd_route
  assert_success
  assert_output --partial 'routed 4 unowned row(s) to their owner'
  # the why loses its # on the way into the drop stamp, where it would read as a tag
  grep -q 'ptask game --agent unfile --why dispatch routes it to the planner: plan, waits.* gs-3$' "$NOTES_FIXTURE/calls.log" || fail "gs-3 not unfiled: $(cat "$NOTES_FIXTURE/calls.log")"
  ! grep -q 'unfile .* gs-4$' "$NOTES_FIXTURE/calls.log" || fail "gs-4 was unfiled under gm-2's gate"
  grep -q '^agent-ask post .*Start board row gs-4 as agent work' "$NOTES_FIXTURE/calls.log" || fail "no ask for gs-4"
  grep -q '(was gs-3)$' "$NOTES_FIXTURE/inbox.game" || fail "no Inbox line for gs-3"
  grep -q '^agent-ask post .*--recommend drop .*Start board row go-3 as agent work, or drop it?' "$NOTES_FIXTURE/calls.log" || fail "no ask for go-3"
  grep -q '#ask/ask-1/start.*id:go-3' "$NOTES_FIXTURE/rows.game.agent" || fail "go-3 not gated on its ask"
  grep -q '^agent-ask post .*Add the rbw entry infra/key2 and start board row go-6 as agent work, or drop it?' "$NOTES_FIXTURE/calls.log" || fail "no rbw ask for go-6"
  run grep -E 'gm-1|gs-5' "$NOTES_FIXTURE/calls.log"
  assert_failure
  # Asked once: a start answer clears go-3's gate, the kind is still off, and the next route leaves it for starved.
  sed -i 's| #ask/ask-1/start||' "$NOTES_FIXTURE/rows.game.agent"
  : > "$NOTES_FIXTURE/calls.log"
  run cmd_route
  assert_success
  run grep -E '^agent-ask post ' "$NOTES_FIXTURE/calls.log"
  assert_failure
}

@test "route: a #requested row that needs shaping is asked inbox or drop, never unfiled unasked; the same row not requested goes to its Inbox (mighty-dawn P5)" {
  kpi_bar 0
  project game beta "$SANDBOX/repos/game"
  stub agentctl '[ "$1 $2" = "enabled inbox-plan" ] && { echo "inbox-plan is off (ENABLED=no)" >&2; exit 1; }; exit 0'
  stub agent-ask 'printf "%s\n" "agent-ask $*" >> "$NOTES_FIXTURE/calls.log"; case "$1" in post) echo ask-1 ;; esac; exit 0'
  row game agent gs-3 "- [ ] feat(game): split me first $T #plan <!-- id:gs-3 -->"
  row game agent gs-6 "- [ ] feat(game): the human asked for this $T #plan #requested <!-- id:gs-6 -->"
  : > "$NOTES_FIXTURE/board.rows"
  board_row game agent gs-3 '["plan"]' '[]'
  board_row game agent gs-6 '["plan"]' '[]'
  # As notes gives it: #requested is the row's requested field, not one of its tags.
  jq -c 'if .id == "gs-6" then .requested = true else . end' "$NOTES_FIXTURE/board.rows" > "$SANDBOX/b" && mv "$SANDBOX/b" "$NOTES_FIXTURE/board.rows"
  run cmd_route --dry-run
  assert_success
  assert_line --regexp $'^shape\tgame\tgs-6\t#plan, waits on inbox-plan'
  # NEGATIVE CONTROL: the same shape without #requested is unfiled.
  assert_line --regexp $'^inbox\tgame\tgs-3\t#plan, waits on inbox-plan'
  run cmd_route
  assert_success
  ! grep -q 'unfile .* gs-6$' "$NOTES_FIXTURE/calls.log" || fail "a #requested row was unfiled"
  # A start would leave it unshaped, so the ask offers the Inbox or a drop and recommends the Inbox.
  grep -q '^agent-ask post .*--options inbox=.*|drop=.* --recommend inbox .*Send board row gs-6 to the game Inbox to be shaped, or drop it?' "$NOTES_FIXTURE/calls.log" ||
    fail "no inbox/drop ask for gs-6: $(cat "$NOTES_FIXTURE/calls.log")"
}

@test "starved: with route off it names the rows whose gate never clears; with route on, a row unowned on two passes in a row" {
  contract_board
  run stuck_rows
  assert_output ''
  run row_state_write; assert_success
  DISPATCH_ROUTE=''
  run stuck_rows
  assert_output --regexp '^go-5 \(game, waits\): #after/gx-404 never clears: '
  assert_equal "${#lines[@]}" 1
  run starved_side "$output"
  assert_failure
  assert_line --index 0 --partial 'board rows gated on what can never clear:'
  # Route on: one record is not two passes, so nothing yet; a second pass that moved nothing names every unowned row.
  DISPATCH_ROUTE=1
  run stuck_rows
  assert_output ''
  run row_state_write; assert_success
  run stuck_rows
  assert_equal "${#lines[@]}" 12
  assert_line 'go-6 (game, human): #rbw/infra/key2 has no open ask for the human to add it'
  # A skip skip_exits left on two passes (promote held, a cap) is named, not counted as ready.
  assert_line 'go-13 (game, skipped): judge: prod-write: writes prod data, and skip_exits gave it no exit'
  run starved_side "$output"
  assert_failure
  assert_line --index 0 --partial 'board rows no owner moved on two passes in a row:'
  # NEGATIVE CONTROL: no stuck rows, no header and rc 0.
  run starved_side ''
  assert_success
  assert_output ''
}
