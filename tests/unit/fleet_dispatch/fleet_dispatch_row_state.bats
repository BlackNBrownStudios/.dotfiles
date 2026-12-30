#!/usr/bin/env bats
# fleet-dispatch row-state: the Board contract (QUEUE.md "Board contract"; plan mighty-dawn P1, ar-7751). Each open agent
# row gets one state of the contract's table and the owner that moves it, and a row whose owner is not live is unowned
# and counted in board_unowned_rows. The judge's skip is read raw, by its rule (skip_move), never by an exit stamp. The
# report moves nothing; `route` takes the move it gives a row (route_rows: shape, sheet, gate, ungate, link, settle), and starved reads
# the pass's record of it (starved.rs stuck_rows).
# One of the tests/unit/fleet_dispatch/*.bats files; the fixtures and setup they share are in main.bash beside it.

load 'main'

# contract_board -- game agent rows, one per state of the table with a live owner (gm-*) and one per unowned shape (go-*),
# with what each needs: an item, an ask, rbw, verdicts, inbox-plan on; and one row of arc, a project that is off.
contract_board() {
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
  # gm-11 is tier 3 with no worker tag: the tier-3 gate takes it (day_rows, picks.rs), so dispatch owns it (mighty-dawn P5).
  row game agent gm-11 "- [ ] fix(game): a tier-3 row #tier/3 <!-- id:gm-11 -->"
  # gm-12 needs shaping but already waits on an ask, whose answer decides it.
  row game agent gm-12 "- [ ] feat(game): split me, asked already $T #plan #ask/a1 <!-- id:gm-12 -->"
  row arc agent ar-1 "- [ ] fix(arc): the cabinet light $T <!-- id:ar-1 -->"
  row game agent go-1 "- [/] fix(game): started with no item $T <!-- id:go-1 -->"
  row game agent go-3 "- [ ] design(game): a new menu look $T #low <!-- id:go-3 -->"
  row game agent go-4 "- [ ] fix(game): a row only the human merges #tier/3 #needs/human-merge <!-- id:go-4 -->"
  row game agent go-5 "- [ ] fix(game): after a row that is gone $T #after/gx-404 <!-- id:go-5 -->"
  row game agent go-6 "- [ ] fix(game): a key nobody asked for $T #rbw/infra/key2 <!-- id:go-6 -->"
  # go-7's waits skip names an open row, and the judge read the rest as one it would start: route gates it on that row.
  row game agent go-7 "- [ ] fix(game): waits on another row $T <!-- id:go-7 -->"
  row game agent go-8 "- [ ] fix(game): failed and held $T <!-- id:go-8 -->"
  row game agent go-9 "- [ ] fix(game): after an unowned row $T #after/go-4 <!-- id:go-9 -->"
  row game agent go-10 "- [ ] fix(game): one half of a cycle $T #after/go-11 <!-- id:go-10 -->"
  row game agent go-11 "- [ ] fix(game): the other half $T #after/go-10 <!-- id:go-11 -->"
  row game agent go-13 "- [ ] fix(game): a judge skip with no exit $T <!-- id:go-13 -->"
  # go-14 was skipped twice: its latest skip's rule says what it is.
  row game agent go-14 "- [ ] fix(game): skipped twice $T <!-- id:go-14 -->"
  board_item gm-2 "$(date -u +%Y-%m-%dT%H:%M:%SZ)"
  mkdir -p "$HOME/.agent/asks/game"
  printf 'id: q1\nstatus: pending\nquestion: Add infra/key1 and infra/key20 to rbw?\n' > "$HOME/.agent/asks/game/q1.md"   # key20 is not key2: an ask names a key as a whole word
  verdict game agent go-13 skip
  verdict game agent go-14 skip
  verdict game agent gm-4 dispatch
  verdict game agent gm-13 skip
  verdict game agent go-7 skip
  verdict game agent go-8 failed
  jq -c 'if .key == "go-7" then .rule = "waits" | .reason = "waits on gm-1 landing"
    elif .key == "go-8" then .hold = true
    elif .key == "go-13" then .rule = "prod-write" | .reason = "writes prod data" elif .key == "gm-13" then .line = "an older text" else . end' "$FLEET_DISPATCH_DIR/verdicts.jsonl" > "$SANDBOX/v" && mv "$SANDBOX/v" "$FLEET_DISPATCH_DIR/verdicts.jsonl"
  verdict game agent go-14 skip
  { head -n -1 "$FLEET_DISPATCH_DIR/verdicts.jsonl"; tail -n 1 "$FLEET_DISPATCH_DIR/verdicts.jsonl" | jq -c '.rule = "bundle" | .reason = "two tasks in one"'; } > "$SANDBOX/v" \
    && mv "$SANDBOX/v" "$FLEET_DISPATCH_DIR/verdicts.jsonl"
}

@test "row-state: each state of the table names its owner, and each row whose owner is not live is unowned, with why (ar-7751)" {
  contract_board
  run cmd_row_state --dry-run
  assert_failure 1
  assert_line '13 of 25 open agent row(s) have no live owner (QUEUE.md, Board contract); a report, nothing moved:'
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
  # An off project's row waits on its project line of the decision sheet, which route posts (plan show-me-all-347-keen-karp P6).
  assert_line '  ar-1 (arc): project off, owner its project line on the decision sheet, by route: no worker covers arc: it is on DISPATCH_OFF_PROJECTS, so its rows stay with the human [unowned]'
  # A started row no live item names: its item ended during the pass, so route runs reap's settle on it (ar-8999).
  assert_line '  go-1 (game): started, owner reap, by route: started with no live queue item [unowned]'
  # A kind the lane turns off, and a row no worker takes for its #needs/human-merge tag, go to the human sheet.
  assert_line '  go-3 (game): human, owner the decision sheet, by route: kind design is off, so no worker or judge reads it on the lane [unowned]'
  assert_line '  go-4 (game): human, owner the decision sheet, by route: its row is tagged needs/human-merge, on the human-merge list (DISPATCH_T3_SKIP) [unowned]'
  # A gate on a row never filed: route takes it off, and the judge reads the row again (plan mighty-dawn P13).
  assert_line '  go-5 (game): waits, owner the judge, by route: #after/gx-404 waits on a row dropped or never filed: route takes the gate off, and the judge reads the row again (or gates it on the open rows that took over that work) [unowned]'
  # An #rbw/ gate no ask names joins the decision sheet, whose line puts the secret to the human (mighty-dawn P12).
  assert_line '  go-6 (game): human, owner the decision sheet, by route: no ask puts its secret to the human: infra/key2 not in rbw yet [unowned]'
  assert_line '  go-7 (game): waits, owner the clearer of its gate, by route: judge: waits: waits on gm-1 landing, to be gated #after/gm-1 [unowned]'
  assert_line '  go-8 (game): human, owner the human, by one ask: held by its failed runs (DISPATCH_FIX_TRIES, or one marked hold), and no ask puts it to the human [unowned]'
  assert_line '  go-9 (game): waits, owner the clearer of its gate: #after/go-4, whose owner is not live [unowned]'
  assert_line '  go-10 (game): waits, owner the clearer of its gate: #after/go-11, whose owner is not live [unowned]'
  assert_line '  go-11 (game): waits, owner the clearer of its gate: #after/go-10, whose owner is not live [unowned]'
  # A skip holds the row from dispatch, never ready. A human rule that names no person is shaping, as a plan rule is.
  assert_line '  go-13 (game): shaping, owner a shaping item, by route: judge: prod-write: writes prod data, and it names no person [unowned]'
  assert_line '  go-14 (game): shaping, owner a shaping item, by route: judge: bundle: two tasks in one [unowned]'
  # The unowned rows come first, so the report leads with what is wrong.
  assert_line --index 1 --partial ' [unowned]'
  assert_line --index 13 --partial ' [unowned]'
  refute_line --index 14 --partial ' [unowned]'
  assert_line '  human, the human, by one ask: 4 (1 unowned)'
  assert_line '  human, the decision sheet, by route: 3 (3 unowned)'
  refute_line --partial '  none, none: '
  assert_line '  parent, its child rows: 1'
  assert_line '  project off, its project line on the decision sheet, by route: 1 (1 unowned)'
  assert_line '  ready, dispatch: 4'
  assert_line '  shaping, a shaping item, by route: 2 (2 unowned)'
  assert_line '  shaping, the planner: 1'
  assert_line '  started, its queue item: 1'
  assert_line '  started, reap, by route: 1 (1 unowned)'
  assert_line '  waits, the clearer of its gate: 5 (3 unowned)'
  assert_line '  waits, the judge, by route: 1 (1 unowned)'
  assert_line '  waits, the clearer of its gate, by route: 1 (1 unowned)'
  assert_line --index -1 'board_unowned_rows=13'
  run cmd_row_state --json --dry-run
  assert_failure 1
  assert_equal "$(jq -c '[.board_unowned_rows, (.rows | length), (.counts | map(.rows) | add), (.rows[0] | keys)]' <<<"$output")" \
    '[13,25,25,["cap","group","key","live","move","on","owner","profile","project","reason","rec","rule","state","text","why"]]'
  # Every row is in one group, and only a started or ready one has no reason: the board and the bar count from these.
  assert_equal "$(jq -c '[.rows[] | select((.group | IN("started", "ready", "blocked", "scheduled") | not)
    or ((.reason == "") != (.group | IN("started", "ready")))) | .key]' <<<"$output")" '[]'
  assert_equal "$(jq -c '[.rows[] | select(.state == "ready") | .group] | unique' <<<"$output")" '["ready"]'
}

# 2026-12-06 (ar-8230): with no item on their area, two rows of it both read ready while fill, which starts one row an
# area (picks), promoted only the first. row-state now reads picks' ranked rows and names the row ahead.
@test "row-state: of two ready rows in one free area the second waits and names the row ahead, as fill lists only the first; a row alone in its area is ready" {
  project game beta "$SANDBOX/repos/game"
  stub agentctl 'exit 0'
  row game agent ga-1 "- [ ] fix(game): the jump fix $T <!-- id:ga-1 -->"
  row game agent ga-2 "- [ ] fix(game): the jump polish $T <!-- id:ga-2 -->"
  row game agent ga-3 "- [ ] fix(game): the combat fix $T <!-- id:ga-3 -->"
  row game agent ga-4 "- [ ] fix(game): the jump sound $T <!-- id:ga-4 -->"
  # ga-5 is #requested, which RANK_JQ ranks first, so it heads the jump area and the three rows behind it wait.
  row game agent ga-5 "- [ ] fix(game): the jump height $T #requested <!-- id:ga-5 -->"
  # ga-6 and ga-7 are gated with no verdict to name an area: each is its own (area_key), never ahead of the other.
  row game agent ga-6 "- [ ] fix(game): a gated one $T #ask/a6 <!-- id:ga-6 -->"
  row game agent ga-7 "- [ ] fix(game): another gated one $T #ask/a7 <!-- id:ga-7 -->"
  gate_ask a6 answered judge
  gate_ask a7 answered judge
  verdict game agent ga-1 dispatch S 1 jump
  verdict game agent ga-2 dispatch S 1 jump
  verdict game agent ga-3 dispatch S 1 combat
  verdict game agent ga-4 dispatch S 1 jump
  verdict game agent ga-5 dispatch S 1 jump
  run cmd_row_state --dry-run
  assert_success
  assert_line '  ga-1 (game): waits, owner the row ahead in its area: ga-5 ranks ahead of it in area game/jump, and fill starts one row an area'
  assert_line '  ga-2 (game): waits, owner the row ahead in its area: ga-5 ranks ahead of it in area game/jump, and fill starts one row an area'
  assert_line '  ga-4 (game): waits, owner the row ahead in its area: ga-5 ranks ahead of it in area game/jump, and fill starts one row an area'
  # NEGATIVE CONTROL: the first row of the area (the #requested one), a row alone in another, and two rows with no area are ready.
  assert_line '  ga-3 (game): ready, owner dispatch'
  assert_line '  ga-5 (game): ready, owner dispatch'
  assert_line '  ga-6 (game): ready, owner dispatch'
  assert_line '  ga-7 (game): ready, owner dispatch'
  assert_line --index -1 'board_unowned_rows=0'
  run cmd_row_state --json --dry-run
  assert_equal "$(jq -c '[.rows[] | select(.ahead != null) | [.key, .ahead]]' <<<"$output")" '[["ga-1","ga-5"],["ga-2","ga-5"],["ga-4","ga-5"]]'
  run cmd_fill --dry-run
  assert_success
  assert_line --regexp '^ready +game \(beta\) agent, .*, jump, .*: ga-5 '
  assert_line --regexp '^ready +game \(beta\) agent, .*, combat, .*: ga-3 '
  refute_output --partial 'ga-1 '
  refute_output --partial 'ga-2 '
  refute_output --partial 'ga-4 '
}

# ar-11545: reads(), the listing walk and day_ranked's walk each ran notes board --json, about 1 s each on the live
# board; the walks now read the text reads() holds. Before the fix this count was 3.
@test "row-state: one report runs notes board --json once, the walks reading the text it holds (ar-11545)" {
  project game beta "$SANDBOX/repos/game"
  stub agentctl 'exit 0'
  row game agent gb-1 "- [ ] fix(game): the jump fix $T <!-- id:gb-1 -->"
  row game agent gb-2 "- [ ] fix(game): the jump polish $T <!-- id:gb-2 -->"
  verdict game agent gb-1 dispatch S 1 jump
  verdict game agent gb-2 dispatch S 1 jump
  # The gates frame is the pass's read, once a pass before any report (pass.sh): load it here, so the count is the report's.
  GATES_LOADED=''; load_gates
  export GATES_LOADED GATES_OUT GATES_FAILED
  : > "$NOTES_FIXTURE/calls.log"
  run cmd_row_state --dry-run
  assert_success
  # The walks read the board: gb-2 waits behind gb-1, which only the ranked walk over the rows can say.
  assert_line '  gb-2 (game): waits, owner the row ahead in its area: gb-1 ranks ahead of it in area game/jump, and fill starts one row an area'
  assert_equal "$(grep -c '^notes board --json' "$NOTES_FIXTURE/calls.log")" 1
}

# ar-10337: row-state's ahead must be built over the day_rows ranking (picks.rs), so tier-3 rows rank too;
# of two tier-3 rows in one free area only the one the fill starts reads ready, the other waits naming it ahead.
@test "row-state: two tier-3 rows in one free area: only the one the fill starts reads ready, the other waits naming it ahead (ar-10337)" {
  project game beta "$SANDBOX/repos/game"
  stub agentctl 'exit 0'
  row game agent t3-1 "- [ ] fix(game): tier three first #tier/3 $T <!-- id:t3-1 -->"
  row game agent t3-2 "- [ ] fix(game): tier three second #tier/3 $T <!-- id:t3-2 -->"
  verdict game agent t3-1 dispatch S 3 jump
  verdict game agent t3-2 dispatch S 3 jump
  run cmd_row_state --dry-run
  assert_success
  # The fill starts the top-ranked tier-3 row of the free area; the other waits naming it ahead.
  assert_line '  t3-2 (game): ready, owner dispatch'
  assert_line '  t3-1 (game): waits, owner the row ahead in its area: t3-2 ranks ahead of it in area game/jump, and fill starts one row an area'
  run cmd_row_state --json --dry-run
  assert_success
  assert_equal "$(jq -c '[.rows[] | select(.ahead != null) | [.key, .ahead]]' <<<"$output")" '[["t3-1","t3-2"]]'
  run cmd_fill --dry-run
  assert_success
  assert_line --regexp '^ready +game \(beta\) agent, .*, jump, .*: t3-2 '
  refute_output --partial 't3-1 '
}

@test "row-state: a row that needs shaping (size L, no brief, #plan with inbox-plan off) gets a shaping item by route; a briefed M row is ready" {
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
  assert_line '  gs-1 (game): shaping, owner a shaping item, by route: needs shaping (size L) [unowned]'
  assert_line '  gs-2 (game): shaping, owner a shaping item, by route: needs shaping (no brief) [unowned]'
  assert_line --regexp '^  gs-3 \(game\): shaping, owner a shaping item, by route: #plan, waits on inbox-plan, but inbox-plan is off .+ \[unowned\]$'
  # NEGATIVE CONTROL: the same feed, a briefed M row with no gate, is ready.
  assert_line '  gs-4 (game): ready, owner dispatch'
  # An epic sized L is not too big, as row-state reads it: this fixture's kind policy holds it, not its size.
  assert_line '  gs-5 (game): human, owner the human, by one ask: kind epic is off, so no worker or judge reads it on the lane, and no ask puts it to the human [unowned]'
  assert_line '  shaping, a shaping item, by route: 3 (3 unowned)'
  assert_line --index -1 'board_unowned_rows=4'
  # A shaping row behind a gate of its own reads that gate: promote would refuse it until the gate clears.
  sed -i 's|<!-- id:gs-1 -->|#at/2099-01-01/0000 <!-- id:gs-1 -->|' "$NOTES_FIXTURE/rows.game.agent"
  jq -c 'if .id == "gs-1" then .tags = ["at/2099-01-01/0000"] | .raw |= sub(" <!--"; " #at/2099-01-01/0000 <!--") | .text = .raw else . end' \
    "$NOTES_FIXTURE/board.rows" > "$SANDBOX/b" && mv "$SANDBOX/b" "$NOTES_FIXTURE/board.rows"
  run cmd_row_state --dry-run
  assert_line '  gs-1 (game): waits, owner the clearer of its gate: #at/2099-01-01/0000'
}

@test "row-state: negative control, a healthy gated row is not flagged and the same row with a dead clearer is; the KPI bar sets the rc" {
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
}

@test "row-state: it takes --dry-run alone (route moves rows), and a failed read is unreadable (rc 2), never a count" {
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
  # a walk that cannot run: its observer pattern is no regex
  DISPATCH_T3_OBSERVER='(' run cmd_row_state --dry-run
  assert_failure 2
  assert_line 'unreadable: fleet-dispatch candidates failed'
  stub agent-queue 'exit 1'
  run cmd_row_state --dry-run
  assert_failure 2
  assert_output --partial 'unreadable: '
}

@test "row-state: an #rbw/ gate reads the open asks, and asks that cannot be read are unreadable, not every key unasked" {
  project game beta "$SANDBOX/repos/game"
  gate_rbw
  row game agent gm-1 "- [ ] fix(game): a key $T #rbw/infra/key1 <!-- id:gm-1 -->"
  rm -rf "$HOME/.agent/asks"; mkdir -p "$HOME/.agent"; : > "$HOME/.agent/asks"
  run cmd_row_state --dry-run
  assert_failure 2
  assert_output "unreadable: the asks in $HOME/.agent/asks could not be read"
  # NEGATIVE CONTROL: with no #rbw/ gate waiting, no ask is read, so the same unreadable asks cost nothing.
  sed -i 's| #rbw/infra/key1||' "$NOTES_FIXTURE/rows.game.agent"
  run cmd_row_state --dry-run
  assert_success
  assert_line --index -1 'board_unowned_rows=0'
}

# route_board -- policy rules for each move, inbox-plan off, a ready row (gm-1) and one row per move route takes: gr-1's
# plan-rule skip is shaping, gr-2's needs-person skip names its capability (the decision sheet), gr-3's waits skip
# names gm-1. agent-ask is the sheet_asks fake.
# moves_of <key>... -> `<key> <state> <live> <move>` per named agent row, as row-state reads it
moves_of() {
  { cmd_row_state --dry-run --json 2>/dev/null || true; } |
    jq -r --args '.rows[] | select(.key | IN($ARGS.positional[])) | "\(.key) \(.state) \(.live) \(.move // "-")"' "$@" | sort
}
route_board() {
  printf '%s\n' '- (needs-person) a device run' '- (waits) waits on another' '- (bundle) several tasks' >> "$DISPATCH_POLICY"
  project game beta "$SANDBOX/repos/game"
  stub agentctl '[ "$1 $2" = "enabled inbox-plan" ] && { echo "inbox-plan is off (ENABLED=no)" >&2; exit 1; }; exit 0'
  sheet_asks
  row game agent gm-1 "- [ ] fix(game): plain and startable $T <!-- id:gm-1 -->"
  row game agent gr-1 "- [ ] fix(game): two tasks in one $T <!-- id:gr-1 -->"
  row game agent gr-2 "- [ ] fix(game): a device run $T <!-- id:gr-2 -->"
  row game agent gr-3 "- [ ] fix(game): after the plain one $T <!-- id:gr-3 -->"
  skipv gr-1 bundle; skipv gr-2 needs-person; skipv gr-3 waits 'waits on gm-1 landing'
}

@test "route: a duplicate skip is shaped, never started, and its shaping item drops the row onto the work the judge named (ar-8733)" {
  printf '%s\n' '- (duplicate) another item does it' '- (bundle) several tasks' >> "$DISPATCH_POLICY"
  project game beta "$SANDBOX/repos/game"
  stub agentctl '[ "$1 $2" = "enabled inbox-plan" ] && { echo "inbox-plan is off (ENABLED=no)" >&2; exit 1; }; exit 0'
  sheet_asks
  row game agent gd-1 "- [ ] fix(game): the menu crashes on resume $T <!-- id:gd-1 -->"
  row game agent gd-2 "- [ ] fix(game): two tasks in one $T <!-- id:gd-2 -->"
  skipv gd-1 duplicate 'twin-open does the same fix'; skipv gd-2 bundle
  run cmd_route --dry-run
  assert_success
  assert_output $'shape\tgame\tgd-1\tjudge: duplicate: twin-open does the same fix\nshape\tgame\tgd-2\tjudge: bundle: r'
  run cmd_route
  assert_success
  grep -qF 'Check the queue item or PR the reason names. When it covers the whole change: agent-queue drop gd-1 --dup-of <its slug>' "$(qitem queued gd-1)" || fail "$(cat "$(qitem queued gd-1)")"
  # NEGATIVE CONTROL: a shaping item for any other plan rule splits or rewrites the row and never drops it
  run grep -c 'agent-queue drop' "$(qitem queued gd-2)"
  assert_output 0
  # a row an open row gates #after/ on keeps its id even as a duplicate: a drop would remove the id the gate reads
  run shape_brief game gd-1 1 'judge: duplicate: twin-open does the same fix' 'fix(game): the menu crashes on resume'
  assert_output --partial 'keep its id'
  refute_output --partial 'agent-queue drop'
  # agent-queue's clear_shaping_row (fleet src/queue/setrows.rs SHAPE_LEAD, ar-8899) finds the paragraph by this lead: reword one and the other with it
  assert_output --regexp '^Shape agent row gd-1 of game, '
  # a split closes the shaping item with a close agent-queue takes: move to done refuses with no --status (ar-8832)
  assert_output --partial 'a split: agent-queue move gd-1 done --status ok'
  # the judge reads a brief cut to the loaded DISPATCH_DETAIL_CHARS, so the session is told that limit, read from it, not copied (ar-11438)
  assert_output --partial "The judge reads only the first $DISPATCH_DETAIL_CHARS characters of a brief, so put goal, do and check inside them"
  # NEGATIVE CONTROL: the value is the loaded one, so a changed limit shows in the text
  DISPATCH_DETAIL_CHARS=123 run shape_brief game gd-2 - 'judge: bundle: r' 'fix(game): two tasks in one'
  assert_output --partial 'the first 123 characters of a brief'
}

@test "route: each unowned row takes its move (shape starts a shaping item on the row, sheet joins the decision sheet, gate); a ready row stays (ar-7824, plan naur P4)" {
  route_board
  run cmd_route --dry-run
  assert_success
  assert_output $'sheet\tgame\tgr-2\tjudge: needs-person: r (physical)\nshape\tgame\tgr-1\tjudge: bundle: r\ngate\tgame\tgr-3\tjudge: waits: waits on gm-1 landing, to be gated #after/gm-1'
  run grep -E ' (lane|tag|start|unfile) ' "$NOTES_FIXTURE/calls.log"
  assert_failure
  [ -z "$(qitem queued gr-1)" ] || fail "the dry run queued gr-1"
  : > "$NOTES_FIXTURE/calls.log"
  run cmd_route
  assert_success
  assert_output --partial 'routed 3 unowned row(s) to their owner'
  # shape: one item under the row's own id, the row started on the board, its task to shape the row and change no code
  grep -q 'Shape agent row gr-1 of game, which no worker can take as it reads (judge: bundle: r)\. Split it' "$(qitem queued gr-1)" || fail "no shaping item for gr-1"
  grep -q 'Change no code' "$(qitem queued gr-1)"
  # filed as check, whose kinds.json exit is report, not pr, so a close that splits the row reads unrated, not no-pr (ar-8837)
  grep -qx 'type: check' "$(qitem queued gr-1)" || fail "gr-1 not a check item: $(cat "$(qitem queued gr-1)")"
  grep -q '^gr-1	- \[/\] ' "$NOTES_FIXTURE/rows.game.agent" || fail "gr-1 not started: $(cat "$NOTES_FIXTURE/rows.game.agent")"
  # sheet: the row joins its board's one decision sheet, an approval ask with no drop option, recommended to the
  # sheet with the person's capability; it stays on the agent board, gated on its line, until the human answers
  grep -q '#ask/sheet1/line <!-- id:gr-2 -->' "$NOTES_FIXTURE/rows.game.agent" || fail "$(cat "$NOTES_FIXTURE/rows.game.agent")"
  run grep '^agent-ask post ' "$NOTES_FIXTURE/calls.log"
  assert_equal "${#lines[@]}" 1
  assert_output --partial '--kind approval'
  assert_output --partial '--options recs=take\ each\ line'
  refute_output --partial 'drop='
  grep -q '^context: Decision sheet terms: .* - gr-2 (sheet, capability: physical): judge: needs-person: r (physical); fix(game): a device run' "$HOME/.agent/asks/game/sheet1.md" ||
    fail "$(cat "$HOME/.agent/asks/game/sheet1.md")"
  # gate: the row waits on the open row its skip named
  grep -qxF 'notes --profile bnb ptask game --owner agent tag --add after/gm-1 gr-3' "$NOTES_FIXTURE/calls.log"
  # NEGATIVE CONTROL: the ready row is untouched, no row goes to the human lane or an Inbox before the answer
  run grep -E 'ptask .* gm-1$|owner [^ ]+ human|unfile' "$NOTES_FIXTURE/calls.log"
  assert_failure
  # a second human row joins the open sheet as a line and posts no second ask
  row game agent gr-5 "- [ ] fix(game): a second device run $T <!-- id:gr-5 -->"; skipv gr-5 needs-person
  : > "$NOTES_FIXTURE/calls.log"
  run cmd_route
  assert_success
  grep -qxF 'agent-ask line sheet1 gr-5 (sheet, capability: physical): judge: needs-person: r (physical); fix(game): a second device run' "$NOTES_FIXTURE/calls.log" ||
    fail "$(cat "$NOTES_FIXTURE/calls.log")"
  grep -q '#ask/sheet1/line <!-- id:gr-5 -->' "$NOTES_FIXTURE/rows.game.agent"
  run grep '^agent-ask post ' "$NOTES_FIXTURE/calls.log"
  assert_failure
  # a second run finds each moved row owned, so it moves none again
  : > "$NOTES_FIXTURE/calls.log"
  run cmd_route --dry-run
  refute_output --partial 'gr-1'
  refute_output --partial 'gr-2'
}

@test "row-state: a row of each project dispatch leaves out says why by its own gate; a row of a project listed in full does not (plan mighty-dawn P14)" {
  mkdir -p "$SANDBOX/repos/game" "$SANDBOX/repos/sketch"
  project game beta "$SANDBOX/repos/game"
  project nostage '' "$SANDBOX/repos/game2"
  project norepo beta -
  project nockout beta "$SANDBOX/repos/nockout"
  project sketch draft "$SANDBOX/repos/sketch"
  local p n=0
  for p in game nostage norepo nockout sketch ghost; do
    n=$((n + 1)); row "$p" agent "un-$n" "- [ ] fix($p): a plain row $T <!-- id:un-$n -->"
  done
  run jq -r '.rows[] | "\(.project): \(.why)"' <<<"$({ cmd_row_state --dry-run --json 2>/dev/null || true; })"
  assert_success
  assert_line 'nostage: dispatch does not list project nostage: it has no lab stage (draft, dev, alpha, beta, prod)'
  assert_line 'norepo: dispatch does not list project norepo: its project map names no repo'
  assert_line --regexp '^nockout: dispatch does not list project nockout: no checkout of .*/repos/nockout on '
  assert_line 'sketch: dispatch does not list project sketch: it is a draft (stage draft): only its stage rollup rows and the rows under them dispatch'
  assert_line --regexp '^ghost: dispatch does not list project ghost: it is no lab project of profile '
  # NEGATIVE CONTROL: game is listed in full, so its row says nothing
  assert_line 'game: '
  assert_equal "${#lines[@]}" 6
}

# lab_board -- game (listed, a ready row) beside lab, a project with no lab stage, so dispatch lists none of its rows:
# lb-1 and lb-2 with no gate, lb-3 the human left on a sheet. agent-ask is the sheet_asks fake.
lab_board() {
  project game beta "$SANDBOX/repos/game"
  project lab '' "$SANDBOX/repos/lab"
  stub agentctl '[ "$1 $2" = "enabled inbox-plan" ] && { echo "inbox-plan is off (ENABLED=no)" >&2; exit 1; }; exit 0'
  sheet_asks
  row game agent gm-1 "- [ ] fix(game): plain and startable $T <!-- id:gm-1 -->"
  row lab agent lb-1 "- [ ] fix(lab): the first $T <!-- id:lb-1 -->"
  row lab agent lb-2 "- [ ] fix(lab): the second $T <!-- id:lb-2 -->"
  row lab agent lb-3 "- [ ] fix(lab): the human left it $T #ask/sheet5/left <!-- id:lb-3 -->"
}
# lab_states -> `<key> <state> <live> <move>` per row of lab_board, as row-state reads it
lab_states() {
  { cmd_row_state --dry-run --json 2>/dev/null || true; } |
    jq -r '.rows[] | select(.key | IN("gm-1", "lb-1", "lb-2", "lb-3")) | "\(.key) \(.state) \(.live) \(.move // "-")"' | sort
}

@test "route: the rows of a project dispatch does not list go on one line of its decision sheet, start or inbox, recommending leave since each row has a brief; a listed project's row is untouched (plan mighty-dawn P14)" {
  lab_board
  run lab_states
  assert_output $'gm-1 ready true -\nlb-1 human false project\nlb-2 human false project\nlb-3 human true -'
  run cmd_route --dry-run
  assert_success
  assert_line $'project\tlab\tlb-1\tdispatch does not list project lab: it has no lab stage (draft, dev, alpha, beta, prod)'
  assert_line $'project\tlab\tlb-2\tdispatch does not list project lab: it has no lab stage (draft, dev, alpha, beta, prod)'
  assert_equal "${#lines[@]}" 2
  run grep -E ' (lane|tag|unfile) ' "$NOTES_FIXTURE/calls.log"
  assert_failure
  : > "$NOTES_FIXTURE/calls.log"
  run cmd_route
  assert_success
  assert_output --partial 'routed 2 unowned row(s) to their owner'
  # one sheet, one line for the project naming both rows, recommending leave (never start, which recs cannot carry out); each row gated on that line
  assert_equal "$(grep -c '^agent-ask post ' "$NOTES_FIXTURE/calls.log")" 1
  grep -qE '^context: Decision sheet terms: .* - lab \(project, leave\): rows lb-[12] lb-[12]: dispatch does not list project lab: it has no lab stage' \
    "$HOME/.agent/asks/game/sheet1.md" || fail "$(cat "$HOME/.agent/asks/game/sheet1.md")"
  # the line's two answers are options of the sheet, so agent-ask answer takes either (ar-10079)
  grep -qx 'options: recs|start-all|sheet-all|leave-all|lab start|lab inbox' "$HOME/.agent/asks/game/sheet1.md" ||
    fail "$(cat "$HOME/.agent/asks/game/sheet1.md")"
  grep -q '#ask/sheet1/project <!-- id:lb-1 -->' "$NOTES_FIXTURE/rows.lab.agent" || fail "$(cat "$NOTES_FIXTURE/rows.lab.agent")"
  grep -q '#ask/sheet1/project <!-- id:lb-2 -->' "$NOTES_FIXTURE/rows.lab.agent"
  # nothing moves before the human answers: no row leaves the agent board, and the left row keeps its gate alone
  run grep -E '^notes .*(unfile|owner [^ ]+ human|drop|lb-3)' "$NOTES_FIXTURE/calls.log"
  assert_failure
  # NEGATIVE CONTROL: the listed project's row is untouched
  run grep -E 'ptask game (--owner agent )?(tag|lane|drop|unfile|done) |gm-1' "$NOTES_FIXTURE/calls.log"
  assert_failure
  # on the line, each row is the human's and live; a second route moves none again and posts nothing
  run lab_states
  assert_output $'gm-1 ready true -\nlb-1 human true -\nlb-2 human true -\nlb-3 human true -'
  : > "$NOTES_FIXTURE/calls.log"
  run cmd_route
  run grep -E '^agent-ask (post|line) ' "$NOTES_FIXTURE/calls.log"
  assert_failure
}

@test "row-state: an unlisted row's cleared #ask/<id> is the human's start only on a decision sheet the human answered (plan mighty-dawn P14)" {
  lab_board
  printf '%s\n' 'id: sheet9' 'status: answered' 'kind: approval' 'answered_by: human' 'answer: lab start' \
    'question: Decision sheet: start, move to your sheet, or leave each lab agent row below?' 'options: recs|start-all|sheet-all|leave-all' \
    > "$HOME/.agent/asks/game/sheet9.md"
  gate_ask rep9 answered judge
  gate_ask rep8 answered human
  row lab agent lb-4 "- [ ] fix(lab): started on the sheet $T #ask/sheet9 <!-- id:lb-4 -->"
  row lab agent lb-5 "- [ ] fix(lab): an old ask the judge answered $T #ask/rep9 <!-- id:lb-5 -->"
  row lab agent lb-6 "- [ ] fix(lab): an old ask the human answered $T #ask/rep8 <!-- id:lb-6 -->"
  run moves_of lb-4 lb-5 lb-6
  # the human's start on the sheet is live; NEGATIVE CONTROL: any other cleared ask, the human's included, is no start
  assert_output $'lb-4 human true -\nlb-5 human false project\nlb-6 human false project'
}

@test "route: a project line holds all of its rows or none: a row the board will not gate takes the gate off the rows before it, and the new sheet is cancelled (plan mighty-dawn P14)" {
  lab_board
  touch "$NOTES_FIXTURE/tag.fail.lb-2"
  run cmd_route
  assert_success
  assert_output --partial 'did not join one line'
  refute_output --partial 'routed'
  run grep -c '#ask/sheet1/project' "$NOTES_FIXTURE/rows.lab.agent"
  assert_output 0
  grep -q '^agent-ask drop sheet1 ' "$NOTES_FIXTURE/calls.log" || fail "$(cat "$NOTES_FIXTURE/calls.log")"
  # NEGATIVE CONTROL: with the board taking every gate, the same rows join one line
  rm "$NOTES_FIXTURE/tag.fail.lb-2"
  run cmd_route
  assert_output --partial 'routed 2 unowned row(s)'
}

@test "route: every row of a project goes on one line (plan mighty-dawn P14)" {
  lab_board
  row lab agent lb-7 "- [ ] fix(lab): a third $T <!-- id:lb-7 -->"
  run cmd_route
  assert_success
  assert_output --partial 'routed 3 unowned row(s)'
  for k in lb-1 lb-2 lb-7; do grep -q "#ask/sheet1/project <!-- id:$k -->" "$NOTES_FIXTURE/rows.lab.agent" || fail "$k not on the line"; done
  assert_equal "$(grep -c '^agent-ask post ' "$NOTES_FIXTURE/calls.log")" 1
  run grep -c '^agent-ask line ' "$NOTES_FIXTURE/calls.log"
  assert_output 0
}

@test "row-state: a project read that fails is unreadable, never a project line for each project (plan mighty-dawn P14)" {
  lab_board
  touch "$NOTES_FIXTURE/projects.fail"
  run cmd_row_state --dry-run --json
  assert_equal "$status" 2
  assert_output --partial 'unreadable: notes projects failed'
  run cmd_route
  run grep -E '^agent-ask (post|line) ' "$NOTES_FIXTURE/calls.log"
  assert_failure
  # a lab stage read that fails is unreadable too, never "no lab stage" for a project that has one
  rm "$NOTES_FIXTURE/projects.fail"
  touch "$NOTES_FIXTURE/front-page.fail"
  run cmd_row_state --dry-run --json
  assert_equal "$status" 2
  assert_output --partial 'the lab stage of game could not be read'
  # NEGATIVE CONTROL: with the stage readable, game is listed and lab is not
  rm "$NOTES_FIXTURE/front-page.fail"
  run lab_states
  assert_line 'gm-1 ready true -'
  assert_line 'lb-1 human false project'
}

@test "route: an unasked #rbw/ row and a DISPATCH_T3_SKIP row join the decision sheet; a gated T3 row reads its gate; a ready row is untouched (mighty-dawn P12, ar-7841)" {
  route_board
  gate_rbw
  gate_ask a1 pending
  # gk-1 is hc-1444's shape, gk-2 pmp-350's (tier 3 and an rbw gate no ask names), gk-3 hc-1046's (waits
  # on a pending ask; tier 3, so no worker takes it), gk-4 hc-508's (after the rbw row), gk-5 a #needs/human-merge row with no gate, gk-6 an rbw gate beside an ask
  # about something else, which does not ask the secret.
  row game agent gk-1 "- [ ] feat(game): deploy the bot $T #rbw/discord/bot_token <!-- id:gk-1 -->"
  row game agent gk-2 "- [ ] ci(game): re-encrypt the token #tier/3 #rbw//sandbox_key <!-- id:gk-2 -->"
  row game agent gk-3 "- [ ] feat(game): a read-only auth login #tier/3 #ask/a1 <!-- id:gk-3 -->"
  row game agent gk-4 "- [ ] feat(game): after the bot $T #after/gk-1 <!-- id:gk-4 -->"
  row game agent gk-5 "- [ ] fix(game): rotate the prod dns record #tier/3 #needs/human-merge <!-- id:gk-5 -->"
  row game agent gk-6 "- [ ] fix(game): wire the key in $T #ask/a1 #rbw/infra/key3 <!-- id:gk-6 -->"
  run moves_of gm-1 gk-1 gk-2 gk-3 gk-4 gk-5 gk-6
  assert_output $'gk-1 human false sheet\ngk-2 human false sheet\ngk-3 human true -\ngk-4 waits false -\ngk-5 human false sheet\ngk-6 human false sheet\ngm-1 ready true -'
  : > "$NOTES_FIXTURE/calls.log"
  run cmd_route
  assert_success
  # the line names the secret, with no # tag, so the human reads what to add
  grep -q 'gk-1 (sheet): no ask puts its secret to the human: discord/bot_token not in rbw yet; feat(game): deploy the bot' "$HOME/.agent/asks/game/sheet1.md" ||
    fail "$(cat "$HOME/.agent/asks/game/sheet1.md")"
  grep -q 'gk-2 (sheet): no ask puts its secret to the human: sandbox_key not in rbw yet' "$HOME/.agent/asks/game/sheet1.md"
  for k in gk-1 gk-2 gk-5 gk-6; do grep -q "#ask/sheet1/line <!-- id:$k -->" "$NOTES_FIXTURE/rows.game.agent" || fail "$k not on the sheet"; done
  # NEGATIVE CONTROL: the ready row and the row on a pending ask are not touched
  run grep -E 'ptask .* (gm-1|gk-3|gk-4)$' "$NOTES_FIXTURE/calls.log"
  assert_failure
  # moved, each rbw row waits on its pending sheet line, the human's and live (agent-queue reads a pending /line board
  # gate pending, plan mighty-dawn P14), and the row after one takes its root's state: none moves again
  run moves_of gk-1 gk-2 gk-4 gk-6
  assert_output $'gk-1 human true -\ngk-2 human true -\ngk-4 waits true -\ngk-6 human true -'
  # the human answered: start leaves gk-1 a cleared #ask/sheet1 and leave gk-2 #ask/sheet1/left; either is the human's
  # answer on the secret, so neither row goes on the next sheet while the secret is still missing
  sed -i -e 's|#ask/sheet1/line <!-- id:gk-1 -->|#ask/sheet1 <!-- id:gk-1 -->|' -e 's|#ask/sheet1/line <!-- id:gk-2 -->|#ask/sheet1/left <!-- id:gk-2 -->|' "$NOTES_FIXTURE/rows.game.agent"
  sed -i -e 's/^status: .*/status: answered/' -e '$a answer: recs' -e '$a answered_by: human' "$HOME/.agent/asks/game/sheet1.md"
  run moves_of gk-1 gk-2
  assert_output $'gk-1 human true -\ngk-2 human true -'
}

# ar-5891 (kind design off) and hc-1028 (an auth row on the human-merge list) reached the human sheet with no
# capabilities.md key; only an act the human must do belongs there, so their lines recommend leave (ar-7830).
@test "route: a kind-off and a human-merge row join the decision sheet recommended leave, so recs puts no row on the human sheet; a capability-keyed row still goes (ar-7830)" {
  route_board
  row game agent gd-1 "- [ ] design(game): a new menu look $T <!-- id:gd-1 -->"
  row game agent gd-2 "- [ ] fix(game): the playtest auth code #tier/3 #needs/human-merge <!-- id:gd-2 -->"
  # gd-3 has no tier: the tag holds a row at any (plan show-me-all-347-keen-karp P5, ar-10077)
  row game agent gd-3 "- [ ] fix(game): the login flow #needs/human-merge <!-- id:gd-3 -->"
  run cmd_route
  assert_success
  local s="$HOME/.agent/asks/game/sheet1.md"
  grep -q ' - gd-1 (leave, no start): kind design is off' "$s" || fail "$(cat "$s")"
  grep -q ' - gd-2 (leave, no start): its row is tagged needs/human-merge, on the human-merge list' "$s" || fail "$(cat "$s")"
  grep -q ' - gd-3 (leave, no start): its row is tagged needs/human-merge, on the human-merge list' "$s" || fail "$(cat "$s")"
  # NEGATIVE CONTROL: a skip naming a capabilities.md key keeps its sheet recommendation and the key
  grep -q ' - gr-2 (sheet, capability: physical): ' "$s" || fail "$(cat "$s")"
  sed -i -e 's/^status: .*/status: answered/' -e '$a answer: recs' -e '$a answered_by: human' "$s"
  : > "$NOTES_FIXTURE/calls.log"
  run settle_answered_gates
  assert_success
  grep -qxF 'notes --profile bnb ptask game owner gr-2 human --detail capability: physical' "$NOTES_FIXTURE/calls.log" || fail "$(cat "$NOTES_FIXTURE/calls.log")"
  run grep -E 'owner gd-[123] human' "$NOTES_FIXTURE/calls.log"
  assert_failure
  grep -q '#ask/sheet1/left <!-- id:gd-1 -->' "$NOTES_FIXTURE/rows.game.agent" || fail "$(cat "$NOTES_FIXTURE/rows.game.agent")"
  grep -q '#ask/sheet1/left <!-- id:gd-2 -->' "$NOTES_FIXTURE/rows.game.agent"
  grep -q '#ask/sheet1/left <!-- id:gd-3 -->' "$NOTES_FIXTURE/rows.game.agent"
}

# ar-12198: start on a row no worker takes gated it #ask/<sheet> for good, the human's and live. Its line says no start,
# so an answer of start settles as a leave.
@test "route: an answer of start on a human-merge row's no-start line leaves it, and start on a plain line still starts (ar-12198)" {
  route_board
  row game agent gd-2 "- [ ] fix(game): the playtest auth code #tier/3 #needs/human-merge <!-- id:gd-2 -->"
  run cmd_route
  assert_success
  local s="$HOME/.agent/asks/game/sheet1.md"
  grep -q ' - gd-2 (leave, no start): ' "$s" || fail "$(cat "$s")"
  sed -i -e 's/^status: .*/status: answered/' -e '$a answer: gd-2 start' -e '$a answered_by: human' "$s"
  run settle_answered_gates
  assert_success
  grep -q '#ask/sheet1/left <!-- id:gd-2 -->' "$NOTES_FIXTURE/rows.game.agent" || fail "$(cat "$NOTES_FIXTURE/rows.game.agent")"
  # NEGATIVE CONTROL: a startable line (no mark) answered start keeps its bare #ask/<sheet> gate
  printf '%s\n' '- [ ] fix(game): ordinary #ask/sheet2/line <!-- id:gd-9 -->' >> "$NOTES_FIXTURE/rows.game.agent"
  printf '%s\n' 'id: sheet2' 'status: answered' 'kind: approval' 'answered_by: human' 'answer: gd-9 start' \
    'question: Decision sheet: start, move to your sheet, or leave each game agent row below?' 'options: recs|start-all|sheet-all|leave-all' \
    'context: Decision sheet terms: - gd-9 (leave): held' > "$HOME/.agent/asks/game/sheet2.md"
  run settle_answered_gates
  assert_success
  grep -q '#ask/sheet2 <!-- id:gd-9' "$NOTES_FIXTURE/rows.game.agent" || fail "$(cat "$NOTES_FIXTURE/rows.game.agent")"
}

@test "row-state: a row the human left on a decision sheet is the human's and live; a line the answer did not settle is not (plan naur P4)" {
  route_board
  sheet_asks
  printf '%s\n' 'id: sheet5' 'status: answered' 'kind: approval' 'answered_by: human' 'answer: recs' \
    'question: Decision sheet: start, move to your sheet, or leave each game agent row below?' 'options: recs|start-all|sheet-all|leave-all' \
    > "$HOME/.agent/asks/game/sheet5.md"
  row game agent gm-8 "- [ ] fix(game): not settled yet $T #ask/sheet5/line <!-- id:gm-8 -->"
  row game agent gm-9 "- [ ] fix(game): the human left it $T #ask/sheet5/left <!-- id:gm-9 -->"
  run moves_of gm-8 gm-9
  assert_output $'gm-8 human false -\ngm-9 human true -'
}

@test "route: an L row gets one shaping item, and one an open row gates #after/ on is shaped in place, keeping its id (ar-1380)" {
  route_board
  row game agent gr-4 "- [ ] feat(game): the whole store #size/l $T <!-- id:gr-4 -->"
  row game agent gm-2 "- [ ] fix(game): after the store $T #after/gr-4 <!-- id:gm-2 -->"
  : > "$NOTES_FIXTURE/board.rows"
  board_row game agent gm-1 '[]' '[]'; board_row game agent gr-4 '[]' '[]'; board_row game agent gm-2 '["after/gr-4"]' '[]'
  jq -c 'if .id == "gr-4" then .size = "l" else . end' "$NOTES_FIXTURE/board.rows" > "$SANDBOX/b" && mv "$SANDBOX/b" "$NOTES_FIXTURE/board.rows"
  run cmd_route --dry-run
  assert_output $'shape\tgame\tgr-4\tneeds shaping (size L)'
  run cmd_route
  assert_success
  assert_output --partial 'routed 1 unowned row(s) to their owner'
  grep -q 'An open row gates #after/ on gr-4, so keep its id: rewrite the row in place' "$(qitem queued gr-4)" || fail "$(cat "$(qitem queued gr-4)")"
  run grep -c -- '--owner agent split' "$(qitem queued gr-4)"
  assert_output 0
  # NEGATIVE CONTROL: the row behind it waits on it and is not moved.
  run grep -E 'ptask .* gm-2$' "$NOTES_FIXTURE/calls.log"
  assert_failure
  # ar-8042: the item is tagged shaping and records how its row read, so the return its brief names passes
  # agent-queue's ar-7205 guard with no gate once the row was rewritten, and the row goes back open for the next pass.
  grep -qE '^tags: (.* )?shaping( |$)' "$(qitem queued gr-4)" || fail "$(cat "$(qitem queued gr-4)")"
  grep -qE '^shape_sig: [0-9a-f]{12}$' "$(qitem queued gr-4)" || fail "$(cat "$(qitem queued gr-4)")"
  grep -q 'agent-queue return gr-4 --why "shaped in place"' "$(qitem queued gr-4)"
  # NEGATIVE CONTROL: a row left as it read would be shaped again on the next pass, so its gateless return is refused.
  AGENT_QUEUE_ITEM=gr-4 run agent-queue return gr-4 --why "shaped in place"
  assert_failure
  assert_output --partial "reads as it did when shaping began"
  # ar-8899: the rewritten row still carries the item's "Shape agent row" paragraph and a shaping tag; the return clears both.
  jq -c 'if .id == "gr-4" then .text = "feat(game): the store front page #size/m" | .tags = ["shaping"]
    | .details = ["goal: the store front page lists the items", "check: it renders", "item: game-gr-4", "Shape agent row gr-4 of game, which no worker can take as it reads (needs shaping (size L)). Change no code."] else . end' \
    "$NOTES_FIXTURE/board.rows" > "$SANDBOX/b" && mv "$SANDBOX/b" "$NOTES_FIXTURE/board.rows"
  : > "$NOTES_FIXTURE/calls.log"
  AGENT_QUEUE_ITEM=gr-4 run agent-queue return gr-4 --why "shaped in place"
  assert_success
  # the rewritten brief keeps every other detail line, the item: link included, and drops the paragraph
  [[ "$(cat "$NOTES_FIXTURE/calls.log")" == *"ptask game --owner agent edit gr-4 --allow-unbriefed --brief=goal: the store front page lists the items"$'\n'"check: it renders"$'\n'"item: game-gr-4"$'\n'"notes "* ]] || fail "$(cat "$NOTES_FIXTURE/calls.log")"
  run grep -c 'Shape agent row' "$NOTES_FIXTURE/calls.log"
  assert_output 0
  grep -qF -- 'ptask game --owner agent tag --remove shaping gr-4' "$NOTES_FIXTURE/calls.log" || fail "$(cat "$NOTES_FIXTURE/calls.log")"
  # the row is un-started after it was cleaned, so no pass picks it with the paragraph on it
  [ "$(grep -nF -- 'edit gr-4 --allow-unbriefed --brief' "$NOTES_FIXTURE/calls.log" | awk 'NR<=1' | cut -d: -f1)" -lt "$(grep -nF -- 'unstart gr-4' "$NOTES_FIXTURE/calls.log" | awk 'NR<=1' | cut -d: -f1)" ] || fail "$(cat "$NOTES_FIXTURE/calls.log")"
  grep -q '^gr-4	- \[ \] ' "$NOTES_FIXTURE/rows.game.agent" || fail "gr-4 not un-started: $(cat "$NOTES_FIXTURE/rows.game.agent")"
  # NEGATIVE CONTROL: an item with no shaping tag still names a gate to return itself (ar-7205).
  agent-queue add --project game --slug gm-1 --from board:game:gm-1 "plain work" >/dev/null
  AGENT_QUEUE_ITEM=gm-1 run agent-queue return gm-1 --why "blocked"
  assert_failure
  assert_output --partial "from its own session with no --gate"
}

# hc-2277: its first session took the shaping tag off its item by hand while its task stayed the shaping brief, so
# two later sessions were handed that brief and the gateless return it names died with "no --gate".
@test "route: a shaping item keeps its shaping tag, so the return its brief names passes once the row is rewritten (ar-10651)" {
  route_board
  row game agent gr-4 "- [ ] feat(game): the whole store #size/l $T <!-- id:gr-4 -->"
  : > "$NOTES_FIXTURE/board.rows"
  board_row game agent gr-4 '[]' '[]'
  jq -c '.size = "l"' "$NOTES_FIXTURE/board.rows" > "$SANDBOX/b" && mv "$SANDBOX/b" "$NOTES_FIXTURE/board.rows"
  run cmd_route
  assert_success
  grep -q 'agent-queue return gr-4 --why "shaped in place"' "$(qitem queued gr-4)" || fail "$(cat "$(qitem queued gr-4)")"
  run agent-queue set gr-4 "tags=$(agent-queue show gr-4 --json | jq -r '(.tags // "") | split(" ") - ["shaping"] | join(" ")')"
  assert_failure
  assert_output --partial "keeps its shaping tag"
  grep -qE '^tags: (.* )?shaping( |$)' "$(qitem queued gr-4)" || fail "$(cat "$(qitem queued gr-4)")"
  grep -qE '^shape_sig: [0-9a-f]{12}$' "$(qitem queued gr-4)" || fail "$(cat "$(qitem queued gr-4)")"
  # NEGATIVE CONTROL: a set that keeps the tag passes.
  run agent-queue set gr-4 "tags=$(agent-queue show gr-4 --json | jq -r '.tags') sprint"
  assert_success
  jq -c '.text = "feat(game): the store front page #size/m" | .details = ["goal: the store front page lists the items", "check: it renders"]' \
    "$NOTES_FIXTURE/board.rows" > "$SANDBOX/b" && mv "$SANDBOX/b" "$NOTES_FIXTURE/board.rows"
  AGENT_QUEUE_ITEM=gr-4 run agent-queue return gr-4 --why "shaped in place"
  assert_success
  refute_output --partial "no --gate"
}

@test "route: an open item's story row is linked to it, and the same run takes every other move (ar-7563, ar-6518)" {
  route_board
  row game agent gx-8 "- [ ] row gx-8 $T <!-- id:gx-8 -->"
  : > "$NOTES_FIXTURE/board.rows"
  for k in gm-1 gr-1 gr-2 gx-8; do board_row game agent "$k" '[]' '[]'; done
  jq -c 'if .id == "gx-8" then .details = ["item: game-phase-2"] else . end' "$NOTES_FIXTURE/board.rows" > "$SANDBOX/b" && mv "$SANDBOX/b" "$NOTES_FIXTURE/board.rows"
  skipv gx-8 needs-person
  agent-queue add --project game --slug game-phase-2 "phase 2" >/dev/null
  [ -z "$(agent-queue show game-phase-2 --json | jq -r '.row // empty')" ] || agent-queue set game-phase-2 row= >/dev/null
  run cmd_route --dry-run
  assert_output $'sheet\tgame\tgr-2\tjudge: needs-person: r (physical)\nshape\tgame\tgr-1\tjudge: bundle: r\nlink\tgame\tgx-8\tthe story row of open item game-phase-2, which has no row'
  run cmd_route
  assert_line 'fleet-dispatch: routed 2 unowned row(s) to their owner'
  assert_line 'fleet-dispatch: linked 1 story row(s) to their queue item'
  assert_equal "$(agent-queue show game-phase-2 --json | jq -r .row)" game:gx-8
  [ -n "$(qitem queued gr-1)" ] || fail "gr-1 not shaped"
  # NEGATIVE CONTROL: the story row goes to no sheet, though its skip alone would send it there
  run grep -E 'owner gx-8 human' "$NOTES_FIXTURE/calls.log"
  assert_failure
}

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
  assert_output $'ge-6 human false link\ngm-1 ready true -\ngr-3 waits false gate\ngs-1 ready true link\ngs-2 started true -\ngs-3 waits true link\ngs-4 waits true -\ngs-5 started false settle'
  # gs-5 is started with no live item, so route's settle (reap's sweeps) takes it, never a link (ar-8999).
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
  grep -qxF 'notes --profile bnb ptask game --owner agent tag --remove after/gd-1 gu-1' "$NOTES_FIXTURE/calls.log" || fail "$(cat "$NOTES_FIXTURE/calls.log")"
  grep -qxF 'notes --profile bnb ptask game --owner agent tag --remove after/gx-404 gu-2' "$NOTES_FIXTURE/calls.log"
  grep -qxF 'notes --profile bnb ptask game --owner agent tag --remove after/gd-1 gu-6' "$NOTES_FIXTURE/calls.log"
  # A dropped row whose work moved to an open row: route follows it there, as reap's follow_moved_gates would.
  grep -qxF 'notes --profile bnb ptask game --owner agent tag --remove after/gd-2 --add after/gm-5 gu-4' "$NOTES_FIXTURE/calls.log"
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
  project game beta "$SANDBOX/repos/game"
  row game agent gm-1 "- [ ] fix(game): plain and open $T <!-- id:gm-1 -->"
  row game agent gf-1 "- [ ] fix(game): the follow-up triage filed $T #from/sess-a <!-- id:gf-1 -->"
  row game agent gb-1 "- [ ] fix(game): returned on a line triage filed $T #outbox/sess-a <!-- id:gb-1 -->"
  row game agent gb-2 "- [ ] fix(game): returned on a line since dropped $T #outbox/sess-b #after/gm-1 <!-- id:gb-2 -->"
  # gf-3 was filed from sess-c but already waits on gb-3, so gating gb-3 on it would be a cycle.
  row game agent gf-3 "- [ ] fix(game): filed, after the returned row $T #from/sess-c #after/gb-3 <!-- id:gf-3 -->"
  row game agent gb-3 "- [ ] fix(game): returned, its follow-up behind it $T #outbox/sess-c <!-- id:gb-3 -->"
  # ar-10402: two plan phases sess-d added --after outbox/sess-d carry notes' #from/sess-d too: each is a waiter, so
  # each waits on the real follow-up gf-4 and never on the other.
  row game agent gf-4 "- [ ] fix(game): the disk floor $T #from/sess-d <!-- id:gf-4 -->"
  row game agent gw-1 "- [ ] feat(game): P3 runs $T #from/sess-d #outbox/sess-d <!-- id:gw-1 -->"
  row game agent gw-2 "- [ ] feat(game): P6 runs $T #from/sess-d #outbox/sess-d <!-- id:gw-2 -->"
  run moves_of gb-1 gb-2 gb-3 gw-1 gw-2
  assert_output $'gb-1 waits false ungate\ngb-2 waits false ungate\ngb-3 waits false ungate\ngw-1 waits false ungate\ngw-2 waits false ungate'
  run cmd_row_state --dry-run --json
  assert_equal "$(jq -r '.rows[] | select(.key == "gb-1") | .why' <<<"$output")" \
    '#outbox/sess-a waits on an outbox line no longer there (triage filed it and the rewrite missed, or it was dropped): route takes the gate off, and the judge reads the row again (or gates it on the open rows that took over that work)'
  run cmd_route
  assert_success
  assert_output --partial 'routed 5 unowned row(s) to their owner'
  grep -qxF 'notes --profile bnb ptask game --owner agent tag --remove outbox/sess-a --add after/gf-1 gb-1' "$NOTES_FIXTURE/calls.log" || fail "$(cat "$NOTES_FIXTURE/calls.log")"
  grep -qxF 'notes --profile bnb ptask game --owner agent tag --remove outbox/sess-d --add after/gf-4 gw-1' "$NOTES_FIXTURE/calls.log"
  grep -qxF 'notes --profile bnb ptask game --owner agent tag --remove outbox/sess-d --add after/gf-4 gw-2' "$NOTES_FIXTURE/calls.log"
  grep -qxF 'notes --profile bnb ptask game --owner agent tag --remove outbox/sess-b gb-2' "$NOTES_FIXTURE/calls.log"
  grep -qxF 'notes --profile bnb ptask game --owner agent tag --remove outbox/sess-c gb-3' "$NOTES_FIXTURE/calls.log"
  run moves_of gb-1 gb-2
  assert_output $'gb-1 waits true -\ngb-2 waits true -'
  # NEGATIVE CONTROL: the open #after/ beside the dead gate stays, and the filed row is not gated on itself.
  grep -q '#after/gm-1 <!-- id:gb-2 -->' "$NOTES_FIXTURE/rows.game.agent"
  run grep -E 'ptask .* gf-1$' "$NOTES_FIXTURE/calls.log"
  assert_failure
}

@test "route: a #pr/ gate on a PR closed unmerged comes off and the row is judged again; an open PR keeps its gate (ar-8776)" {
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
  grep -qxF 'notes --profile bnb ptask game --owner agent tag --remove pr/o/game/7 gp-1' "$NOTES_FIXTURE/calls.log" || fail "$(cat "$NOTES_FIXTURE/calls.log")"
  grep -qxF 'notes --profile bnb ptask game --owner agent tag --remove pr/o/game/7 gp-3' "$NOTES_FIXTURE/calls.log"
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

# stuck_lines -> how many board rows the probe's stuck list names (`  <key> (<project>, <state>): <why>`).
stuck_lines() { grep -cE '^  [^ ]+ \([^,()]+, [^()]+\): ' <<<"$output"; }

@test "starved: a row whose gate never clears trips at once; a row route could move and did not, on the second record" {
  contract_board
  # a date written as an #after/ is dead with a fix its why names, so no route takes it off (go-5's gone row is route's)
  row game agent go-15 "- [ ] fix(game): a date for a row $T #after/2026-11-23 <!-- id:go-15 -->"
  run starved_run
  refute_output --partial 'go-15'
  run row_state_write; assert_success
  run starved_run
  assert_failure
  assert_line --index 1 --partial 'board rows gated on what can never clear, or that route did not move on two passes in a row:'
  assert_line --regexp '^ *go-15 \(game, waits\): #after/2026-11-23 never clears: .*a date is an at gate'
  assert_equal "$(stuck_lines)" 1
  # A second record with the same moves unowned: route had a pass to take each and did not.
  run row_state_write; assert_success
  run starved_run
  assert_equal "$(stuck_lines)" 9
  # ar-1's off project puts it on a project line by route (show-me-all-347-keen-karp P6), so unowned twice it trips too.
  assert_line --regexp '^ *ar-1 \(arc, project off\): no worker covers arc: '
  assert_line --regexp '^ *go-13 \(game, shaping\): judge: prod-write: writes prod data, and it names no person'
  assert_line --regexp '^ *go-5 \(game, waits\): #after/gx-404 waits on a row dropped or never filed: '
  assert_line --regexp '^ *go-7 \(game, waits\): judge: waits: waits on gm-1 landing, to be gated #after/gm-1'
  # go-6's unasked #rbw/ gate is a sheet move (mighty-dawn P12), so a second record still unowned trips.
  assert_line --regexp '^ *go-6 \(game, human\): no ask puts its secret to the human: infra/key2 not in rbw yet'
  # NEGATIVE CONTROL: an unowned row no route moves (a failed-run hold no ask puts to the human) is the row-state
  # report's, not a trip.
  refute_line --regexp '^ *go-8 '
  # NEGATIVE CONTROL: a settle row (go-1, started with no live item) is reap's orphan timer's, held on purpose (ar-8999).
  refute_line --regexp '^ *go-1 '
  # A promote hold kept route from every move: only the dead gate trips.
  local held_fn; held_fn=$(declare -f stage_held)
  stage_held() { [ "$1" = promote ] && echo "held: test"; }
  run starved_run
  assert_equal "$(stuck_lines)" 1
  eval "$held_fn"
}

@test "starved: a row-state record older than DISPATCH_STARVED_MIN names nothing, and one before it twice that old is no pass before (ar-5747)" {
  contract_board
  row game agent go-15 "- [ ] fix(game): a date for a row $T #after/2026-11-23 <!-- id:go-15 -->"
  run row_state_write; assert_success
  run row_state_write; assert_success
  run starved_run
  assert_equal "$(stuck_lines)" 9
  # A host that retakes the fleet lease keeps its last tenure's record until its first pass: that is no record.
  touch -d "-$(( DISPATCH_STARVED_MIN + 1 )) min" "$ROW_STATE"
  run starved_run
  assert_equal "$(stuck_lines)" 0
  # Its first pass moves that record to the one before: unowned on it is not two passes in a row, so only the dead gate trips.
  touch "$ROW_STATE"
  touch -d "-$(( DISPATCH_STARVED_MIN * 2 + 1 )) min" "$ROW_STATE_PREV"
  run starved_run
  assert_equal "$(stuck_lines)" 1
  assert_line --regexp '^ *go-15 \(game, waits\): #after/2026-11-23 never clears: '
}

@test "starved: rows no route moves, unowned on two pass records above 0, page; one record, a stale or held pair, or a pass that reads 0, do not (mighty-dawn P16)" {
  contract_board
  run starved_run
  refute_output --partial 'rows unowned with no move'
  run row_state_write; assert_success
  # Each pass appends one record to the dispatch store: the count, above 0 or not, route's turn, the unowned keys and
  # those of them no move takes.
  assert_equal "$(jq -c '[.board_unowned_rows, .over, .routed, (.unowned | length), (.nomove | index("go-8") != null), (.nomove | index("go-6")), (.ts | test("^[0-9-]{10}T[0-9:]{8}Z$"))]' "$FLEET_DISPATCH_DIR/unowned.jsonl")" \
    '[13,true,true,13,true,null,true]'
  # One pass above 0 is route's to move in that pass: no page yet.
  run starved_run
  refute_output --partial 'rows unowned with no move'
  run row_state_write; assert_success
  run starved_run
  assert_failure
  assert_line --regexp '^rows unowned with no move on two passes in a row: .*go-8'
  # NEGATIVE CONTROL: a row route moves (go-6's sheet move) is the stuck rows', never this line's.
  [[ $(grep '^rows unowned with no move' <<<"$output") != *go-6* ]] || fail "the unowned line names go-6: $output"
  assert_line --index -1 --partial 'board_unowned_rows read 13 then 13, above 0, with rows no route moves unowned on both passes (fleet-dispatch row-state --dry-run says why)'
  # The trip counts its rows for the record stats publishes, so the hub draws it on promote with that count
  # (queue_verdict.rs), never as an urgent item on dispatch; the page's reason line says the same.
  local n; n=$(jq .starve_rows "$STARVED_REC")
  [ "$n" -gt 0 ] || fail "no row counted: $(cat "$STARVED_REC")"
  assert_line --index 0 "reason: $n board row(s) stuck: unowned with no route move, or on a gate that never clears"
  # A pair whose latest record is older than DISPATCH_STARVED_MIN is no streak: dispatch stopped, which others page.
  cp "$FLEET_DISPATCH_DIR/unowned.jsonl" "$SANDBOX/u"
  jq -c '.ts = "2026-01-01T00:00:00Z"' "$SANDBOX/u" > "$FLEET_DISPATCH_DIR/unowned.jsonl"
  run starved_run
  refute_output --partial 'rows unowned with no move'
  cp "$SANDBOX/u" "$FLEET_DISPATCH_DIR/unowned.jsonl"
  # Under a promote hold route moves nothing: once both records were taken under it, no page.
  stub agent-hold '[ "$2" = promote ] && { echo "held: promote since 2026-12-01T09:00 by human: audit"; exit 1; }; exit 0'
  run row_state_write; assert_success
  run row_state_write; assert_success
  assert_equal "$(tail -n 1 "$FLEET_DISPATCH_DIR/unowned.jsonl" | jq .routed)" false
  run starved_run
  refute_output --partial 'rows unowned with no move'
  stub agent-hold 'exit 0'
  # NEGATIVE CONTROL: a pass that reads 0 ends the streak.
  run row_state_write; assert_success
  echo '{"board_unowned_rows":0,"rows":[]}' > "$ROW_STATE"
  run routed_record; assert_success
  assert_equal "$(tail -n 1 "$FLEET_DISPATCH_DIR/unowned.jsonl" | jq -c '[.board_unowned_rows, .over]')" '[0,false]'
  run starved_run
  refute_output --partial 'rows unowned with no move'
}

# 2026-12-11 (ar-8999): hc-2033's item was cancelled at 12:35Z, between the pass's reap and its row-state read, and the
# row read unowned with no move at the 12:45Z pass. A started row no live item names takes route's settle move: reap's
# own sweeps, once a run, under the .reap lock and never waiting on it.
@test "route: started rows no live item names take the settle move, which runs reap's sweeps once; a held .reap leaves them to that reap (ar-8999)" {
  route_board
  row game agent gs-1 "- [/] fix(game): its item was cancelled $T <!-- id:gs-1 -->"
  row game agent gs-2 "- [/] fix(game): its item landed $T <!-- id:gs-2 -->"
  local calls="$SANDBOX/settle.calls" held
  reap_done_rows() { echo reap_done_rows >> "$calls"; }
  unstart_orphans() { echo unstart_orphans >> "$calls"; echo "settled game: gs-2 (closed)"; }
  run moves_of gs-1 gs-2
  assert_output $'gs-1 started false settle\ngs-2 started false settle'
  run cmd_route --dry-run
  assert_line $'settle\tgame\tgs-1\tstarted with no live queue item'
  assert_line $'settle\tgame\tgs-2\tstarted with no live queue item'
  [ ! -s "$calls" ] || fail "the dry run settled: $(cat "$calls")"
  run cmd_route
  assert_success
  assert_line 'fleet-dispatch: routed 3 unowned row(s) to their owner'
  assert_line 'fleet-dispatch: route: settled 1 started row(s) no live item names'
  assert_equal "$(cat "$calls")" $'reap_done_rows\nunstart_orphans'
  # A sweep that settles nothing (a row inside its grace) says nothing.
  unstart_orphans() { echo unstart_orphans >> "$calls"; }
  : > "$calls"
  run cmd_route
  assert_equal "$(cat "$calls")" $'reap_done_rows\nunstart_orphans'
  refute_output --partial 'settled'
  # NEGATIVE CONTROL: a reap holding .reap settles them itself, so route runs neither sweep and says so.
  : > "$calls"
  mkdir -p "$FLEET_DISPATCH_DIR"
  exec {held}>"$FLEET_DISPATCH_DIR/.reap"; flock -n "$held"
  run cmd_route
  exec {held}>&-
  assert_success
  assert_line --partial 'a reap holds '
  assert_line --partial ' game:gs-1 game:gs-2'
  [ ! -s "$calls" ] || fail "route settled under a held .reap: $(cat "$calls")"
  # NEGATIVE CONTROL: an open row with no live item is no settle; a started row a live item names is owned.
  run moves_of gm-1
  assert_output 'gm-1 ready true -'
}

@test "row-state: a started plan row an item or a gated phase row owns (row_owned) reads that owner, not settle; with the gated row's owner gone it is unowned with no move, the streak's (ar-9104)" {
  project game beta "$SANDBOX/repos/game"
  gate_ask a1 pending
  gate_ask a2 pending
  printf '# pp\n\n## Phases\n\n- [ ] P1 one\n' > "$SANDBOX/pp.md"
  printf '# pq\n\n## Phases\n\n- [ ] P1 one\n' > "$SANDBOX/pq.md"
  row game agent gp-1 "- [/] plan pp: run its open phases $T <!-- id:gp-1 -->"
  row game agent gp-2 "- [/] plan pq: run its open phases $T <!-- id:gp-2 -->"
  row game agent gq-1 "- [ ] Phase 1 of pq $T #ask/a1 <!-- id:gq-1 -->"
  row game agent gq-2 "- [ ] Phase 1 of pq again $T #ask/a2 <!-- id:gq-2 -->"
  row game agent gp-3 "- [/] fix(game): started, and nothing owns it $T <!-- id:gp-3 -->"
  : > "$NOTES_FIXTURE/board.rows"
  board_row game agent gp-1 '[]' "$(jq -cn --arg d "$(plan_row_task "$SANDBOX/pp.md")" '[$d]')"
  board_row game agent gp-2 '[]' "$(jq -cn --arg d "$(plan_row_task "$SANDBOX/pq.md")" '[$d]')"
  board_row game agent gq-1 '["ask/a1"]' "$(jq -cn --arg d "Phase 1 of the plan $SANDBOX/pq.md: P1 one" '[$d]')"
  board_row game agent gq-2 '["ask/a2"]' "$(jq -cn --arg d "Phase 1 of the plan $SANDBOX/pq.md: P1 one" '[$d]')"
  board_row game agent gp-3 '[]' '[]'
  jq -c 'if .id | IN("gp-1", "gp-2", "gp-3") then .state = "doing" else . end' \
    "$NOTES_FIXTURE/board.rows" > "$SANDBOX/b" && mv "$SANDBOX/b" "$NOTES_FIXTURE/board.rows"
  # The plan row's item names its plan, not its row: row_owned counts it owned, so the orphan pass never settles it.
  started_item pp-p1 lab:game-agent-9 '' '' auto:plan-row queued
  sed -i "s|^mode: oneshot\$|mode: oneshot\nplan: $SANDBOX/pp.md|" "$AGENT_QUEUE_DIR"/queued/*-pp-p1.md
  run moves_of gp-1 gp-2 gp-3
  assert_output $'gp-1 started true -\ngp-2 started true -\ngp-3 started false settle'
  run cmd_row_state --dry-run
  assert_line '  gp-1 (game): started, owner the queue item that holds it or its plan'
  assert_line '  gp-2 (game): started, owner the gated phase row of its plan'
  # One gated phase row's ask is cancelled, so its gate never clears; the other still holds the plan row (any one
  # live holder owns it, as row_owned reads it).
  gate_ask a1 cancelled
  run moves_of gp-2
  assert_output 'gp-2 started true -'
  # With both cancelled the plan row loses its owner, and carries no move, so the streak reads it (nomove), never route.
  gate_ask a2 cancelled
  run moves_of gp-1 gp-2 gp-3
  assert_output $'gp-1 started true -\ngp-2 started false -\ngp-3 started false settle'
  run cmd_row_state --dry-run
  assert_line '  gp-2 (game): started, owner the gated phase row of its plan: #after/gq-1, #after/gq-2, whose owner is not live [unowned]'
  run row_state_write; assert_success
  assert_equal "$(jq -c '.nomove | (index("gp-2") != null, index("gp-3"))' "$FLEET_DISPATCH_DIR/unowned.jsonl" | jq -sc .)" '[true,null]'
  # NEGATIVE CONTROL: with the plan's item gone, the plan row is unowned by row_owned too, so it takes settle.
  rm "$AGENT_QUEUE_DIR"/queued/*-pp-p1.md
  run moves_of gp-1
  assert_output 'gp-1 started false settle'
}

@test "routed_record: the KPI line of a routed pass is read after route when route had a move, else the record it moved from (ar-8999)" {
  project game beta "$SANDBOX/repos/game"
  mkdir -p "${ROW_STATE%/*}"
  last() { tail -n 1 "$FLEET_DISPATCH_DIR/unowned.jsonl" | jq -c "$1"; }
  # route had a move: a fresh read, whose 0 is the pass's count
  echo '{"board_unowned_rows":2,"rows":[{"key":"x-1","live":false,"move":"settle"},{"key":"x-2","live":false,"move":null}]}' > "$ROW_STATE"
  run routed_record
  assert_success
  refute_output --partial 'after route'
  assert_equal "$(last '[.board_unowned_rows, .routed, .nomove]')" '[0,true,[]]'
  # a fresh read that fails records the record route moved from, above 0;
  # the pass read its gates before that
  load_gates
  stub agent-queue 'exit 1'
  run routed_record
  assert_success
  assert_output --partial 'row-state after route: unreadable: agent-queue list --json failed'
  assert_equal "$(last '[.board_unowned_rows, .over, .nomove]')" '[2,true,["x-2"]]'
  # NEGATIVE CONTROL: no row route moves, so nothing moved since the read: the record stands, and no read is spent
  # (one would fail and say so).
  echo '{"board_unowned_rows":1,"rows":[{"key":"x-2","live":false,"move":null}]}' > "$ROW_STATE"
  run routed_record
  assert_success
  refute_output --partial 'after route'
  assert_equal "$(last '[.board_unowned_rows, .over, .nomove]')" '[1,true,["x-2"]]'
}
