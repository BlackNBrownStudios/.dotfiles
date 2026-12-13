#!/usr/bin/env bats
# fleet-dispatch row-state: the Board contract (QUEUE.md "Board contract"; plan mighty-dawn P1, ar-7751). Each open agent
# row gets one state of the contract's table and the owner that moves it, and a row whose owner is not live is unowned
# and counted in board_unowned_rows. The judge's skip is read raw, by its rule (skip_move), never by an exit stamp. The
# report moves nothing; `route` takes the move it gives a row (route_rows: shape, sheet, gate, ungate, link), and starved reads
# the pass's record of it (stuck_rows).
# One of the tests/unit/fleet_dispatch/*.bats files; the fixtures and setup they share are in main.bash beside it.

load 'main'
load 'fleet_dispatch_row_state'

@test "row-state: each state of the table names its owner, and each row whose owner is not live is unowned, with why (ar-7751)" {
  contract_board
  run cmd_row_state --dry-run
  assert_failure 1
  assert_line '12 of 25 open agent row(s) have no live owner (QUEUE.md, Board contract); a report, nothing moved:'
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
  # A kind the lane turns off, and a row no worker takes for a DISPATCH_T3_SKIP word, go to the human sheet.
  assert_line '  go-3 (game): human, owner the decision sheet, by route: kind design is off, so no worker or judge reads it on the lane [unowned]'
  assert_line '  go-4 (game): human, owner the decision sheet, by route: its text names playtest, on the human-merge list (DISPATCH_T3_SKIP) [unowned]'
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
  assert_line --index 12 --partial ' [unowned]'
  refute_line --index 13 --partial ' [unowned]'
  assert_line '  human, the human, by one ask: 4 (1 unowned)'
  assert_line '  human, the decision sheet, by route: 3 (3 unowned)'
  refute_line --partial '  none, none: '
  assert_line '  parent, its child rows: 1'
  assert_line '  project off, none while the project is off: 1'
  assert_line '  ready, dispatch: 4'
  assert_line '  shaping, a shaping item, by route: 2 (2 unowned)'
  assert_line '  shaping, the planner: 1'
  assert_line '  started, its queue item: 2 (1 unowned)'
  assert_line '  waits, the clearer of its gate: 5 (3 unowned)'
  assert_line '  waits, the judge, by route: 1 (1 unowned)'
  assert_line '  waits, the clearer of its gate, by route: 1 (1 unowned)'
  assert_line --index -1 'board_unowned_rows=12'
  run cmd_row_state --json --dry-run
  assert_failure 1
  assert_equal "$(jq -c '[.board_unowned_rows, (.rows | length), (.counts | map(.rows) | add), (.rows[0] | keys)]' <<<"$output")" \
    '[12,25,25,["cap","key","live","move","owner","profile","project","rec","rule","state","text","why"]]'
}

# 2026-12-06 (plan why-is-rest-of-floating-cascade P7, ar-7854): row-state read 13 rows ready while fill promoted none, since
# an active item held each one's area; picks, suggest and row-state now read one area_held.
@test "row-state: a row whose area an active item holds waits on that item, and fill does not list it; a row in a free area is ready and fill lists it" {
  kpi_bar 0
  project game beta "$SANDBOX/repos/game"
  stub agentctl 'exit 0'
  row game agent gh-1 "- [ ] fix(game): the combat fix $T <!-- id:gh-1 -->"
  row game agent gh-2 "- [ ] fix(game): the jump fix $T <!-- id:gh-2 -->"
  # gh-3 is the human's start from a sheet (its ask cleared) on a row the judge once skipped as tier 3: picks takes a
  # gated row by its own tier, so its area holds it as well.
  row game agent gh-3 "- [ ] fix(game): the jump start $T #ask/a2 <!-- id:gh-3 -->"
  gate_ask a2 answered judge
  verdict game agent gh-1 dispatch S 1 combat
  verdict game agent gh-2 dispatch S 1 jump
  verdict game agent gh-3 skip M 3 jump
  started_item other lab:other-1 run jump
  run cmd_row_state --dry-run
  assert_success
  assert_line '  gh-2 (game): waits, owner the queue item on its area: a queue item at work holds area game/jump, and fill starts one row an area'
  assert_line '  gh-3 (game): waits, owner the queue item on its area: a queue item at work holds area game/jump, and fill starts one row an area'
  # NEGATIVE CONTROL: the same fixture, a row in an area no item holds, is ready.
  assert_line '  gh-1 (game): ready, owner dispatch'
  assert_line --index -1 'board_unowned_rows=0'
  run cmd_fill --dry-run
  assert_success
  assert_line --regexp '^ready +game \(beta\) agent, .*, combat, .*: gh-1 '
  refute_output --partial 'gh-2'
  refute_output --partial 'gh-3'
  # suggest reads the same rule: both held rows say so, the free one does not.
  run cmd_suggest --json
  assert_equal "$(jq -r 'select(.held) | .key' <<<"$output" | sort | paste -sd' ')" 'gh-2 gh-3'
}

# 2026-12-06 (ar-8230): with no item on their area, two rows of it both read ready while fill, which starts one row an
# area (picks), promoted only the first. row-state now reads picks' ranked rows and names the row ahead.
@test "row-state: of two ready rows in one free area the second waits and names the row ahead, as fill lists only the first; a row alone in its area is ready" {
  kpi_bar 0
  project game beta "$SANDBOX/repos/game"
  stub agentctl 'exit 0'
  row game agent ga-1 "- [ ] fix(game): the jump fix $T <!-- id:ga-1 -->"
  row game agent ga-2 "- [ ] fix(game): the jump polish $T <!-- id:ga-2 -->"
  row game agent ga-3 "- [ ] fix(game): the combat fix $T <!-- id:ga-3 -->"
  row game agent ga-4 "- [ ] fix(game): the jump sound $T <!-- id:ga-4 -->"
  # ga-5 is #requested, which the requested floor's fill reads alone, so it can start before ga-1 and stays ready.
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
  assert_line '  ga-2 (game): waits, owner the row ahead in its area: ga-1 ranks ahead of it in area game/jump, and fill starts one row an area'
  assert_line '  ga-4 (game): waits, owner the row ahead in its area: ga-1 ranks ahead of it in area game/jump, and fill starts one row an area'
  # NEGATIVE CONTROL: the first row of the area, a row alone in another, a floor row behind a head no floor takes,
  # and two rows with no area are ready.
  assert_line '  ga-1 (game): ready, owner dispatch'
  assert_line '  ga-3 (game): ready, owner dispatch'
  assert_line '  ga-5 (game): ready, owner dispatch'
  assert_line '  ga-6 (game): ready, owner dispatch'
  assert_line '  ga-7 (game): ready, owner dispatch'
  assert_line --index -1 'board_unowned_rows=0'
  run cmd_row_state --json --dry-run
  assert_equal "$(jq -c '[.rows[] | select(.ahead != null) | [.key, .ahead]]' <<<"$output")" '[["ga-2","ga-1"],["ga-4","ga-1"]]'
  run cmd_fill --dry-run
  assert_success
  assert_line --regexp '^ready +game \(beta\) agent, .*, jump, .*: ga-1 '
  assert_line --regexp '^ready +game \(beta\) agent, .*, combat, .*: ga-3 '
  refute_output --partial 'ga-2 '
  refute_output --partial 'ga-4 '
}

@test "row-state: a row that needs shaping (size L, no brief, #plan with inbox-plan off) gets a shaping item by route; a briefed M row is ready" {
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

@test "route: a duplicate skip is shaped, never started, and its shaping item drops the row onto the work the judge named (ar-8733)" {
  kpi_bar 0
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
  # agent-queue's clear_shaping_row (ar-8899) finds the paragraph by this lead: reword one and the other with it
  assert_output --regexp '^Shape agent row gd-1 of game, '
  # a split closes the shaping item with a close agent-queue takes: move to done refuses with no --status (ar-8832)
  assert_output --partial 'a split: agent-queue move gd-1 done --status ok'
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
  grep -qxF 'notes --profile bnb ptask game --agent tag --add after/gm-1 gr-3' "$NOTES_FIXTURE/calls.log"
  # NEGATIVE CONTROL: the ready row is untouched, no row goes to the human lane or an Inbox before the answer
  run grep -E 'ptask .* gm-1$|lane human|unfile' "$NOTES_FIXTURE/calls.log"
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

@test "unlisted_projects: each named project dispatch leaves out says why by its own gate; a project listed in full prints nothing (plan mighty-dawn P14)" {
  mkdir -p "$SANDBOX/repos/game" "$SANDBOX/repos/sketch"
  project game beta "$SANDBOX/repos/game"
  project nostage '' "$SANDBOX/repos/game2"
  project norepo beta -
  project nockout beta "$SANDBOX/repos/nockout"
  project sketch draft "$SANDBOX/repos/sketch"
  run unlisted_projects game nostage norepo nockout sketch ghost
  assert_success
  assert_line $'nostage\tit has no lab stage (draft, dev, alpha, beta, prod)'
  assert_line $'norepo\tits project map names no repo'
  assert_line --regexp $'^nockout\tno checkout of .*/repos/nockout on '
  assert_line $'sketch\tit is a draft (stage draft): only its stage rollup rows and the rows under them dispatch'
  assert_line --regexp $'^ghost\tit is no lab project of profile '
  # NEGATIVE CONTROL: game is listed in full, so it prints nothing
  refute_line --partial 'game'
  assert_equal "${#lines[@]}" 5
}
