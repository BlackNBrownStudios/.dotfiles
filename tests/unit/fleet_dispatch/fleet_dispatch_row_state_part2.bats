#!/usr/bin/env bats
# A part of fleet_dispatch_row_state.bats (see its header), split so each part fits one pool shard, under tests/shard.sh's SHARD_POOL_SECONDS (ar-9351).
# shard-seconds: 71 (main run 49034096808's per-test JUnit times for these tests; tests/shard.sh reads it until main's table lists this file)
load 'main'
load 'fleet_dispatch_row_state'


@test "route: the rows of a project dispatch does not list go on one line of its decision sheet, start or inbox, recommending neither; a listed project's row is untouched (plan mighty-dawn P14)" {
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
  # one sheet, one line for the project naming both rows, no recommendation; each row gated on that line
  assert_equal "$(grep -c '^agent-ask post ' "$NOTES_FIXTURE/calls.log")" 1
  grep -qE '^context: Decision sheet terms: .* - lab \(project, start or inbox, no recommendation\): rows lb-[12] lb-[12]: dispatch does not list project lab: it has no lab stage' \
    "$HOME/.agent/asks/game/sheet1.md" || fail "$(cat "$HOME/.agent/asks/game/sheet1.md")"
  grep -q '#ask/sheet1/project <!-- id:lb-1 -->' "$NOTES_FIXTURE/rows.lab.agent" || fail "$(cat "$NOTES_FIXTURE/rows.lab.agent")"
  grep -q '#ask/sheet1/project <!-- id:lb-2 -->' "$NOTES_FIXTURE/rows.lab.agent"
  # nothing moves before the human answers: no row leaves the agent board, and the left row keeps its gate alone
  run grep -E '^notes .*(unfile|lane human|drop|lb-3)' "$NOTES_FIXTURE/calls.log"
  assert_failure
  # NEGATIVE CONTROL: the listed project's row is untouched
  run grep -E 'ptask game (--agent )?(tag|lane|drop|unfile|done) |gm-1' "$NOTES_FIXTURE/calls.log"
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
  grep -q '^agent-ask cancel sheet1 ' "$NOTES_FIXTURE/calls.log" || fail "$(cat "$NOTES_FIXTURE/calls.log")"
  # NEGATIVE CONTROL: with the board taking every gate, the same rows join one line
  rm "$NOTES_FIXTURE/tag.fail.lb-2"
  run cmd_route
  assert_output --partial 'routed 2 unowned row(s)'
}

@test "route: DISPATCH_EXIT_MAX never splits a project over two lines: the rows of a project already on this run's line pass the cap (plan mighty-dawn P14)" {
  lab_board
  row lab agent lb-7 "- [ ] fix(lab): a third $T <!-- id:lb-7 -->"
  DISPATCH_EXIT_MAX=1 run cmd_route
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
  run unlisted_projects game
  assert_failure
  assert_output --partial 'the lab stage of game could not be read'
  run cmd_row_state --dry-run --json
  assert_equal "$status" 2
  # NEGATIVE CONTROL: with the stage readable, game is listed and lab is not
  rm "$NOTES_FIXTURE/front-page.fail"
  run unlisted_projects game lab
  assert_success
  assert_output --regexp $'^lab\tit has no lab stage'
}

@test "route: an unasked #rbw/ row and a DISPATCH_T3_SKIP row join the decision sheet; a gated T3 row reads its gate; a ready row is untouched (mighty-dawn P12, ar-7841)" {
  route_board
  gate_rbw
  gate_ask a1 pending
  # gk-1 is hc-1444's shape, gk-2 pmp-350's (a T3 word and an rbw gate no ask names), gk-3 hc-1046's (a T3 word, waits
  # on a pending ask; tier 3, so no worker takes it), gk-4 hc-508's (after the rbw row), gk-5 a T3 word with no gate, gk-6 an rbw gate beside an ask
  # about something else, which does not ask the secret.
  row game agent gk-1 "- [ ] feat(game): deploy the bot $T #rbw/discord/bot_token <!-- id:gk-1 -->"
  row game agent gk-2 "- [ ] ci(game): re-encrypt the token #tier/3 #rbw//sandbox_key <!-- id:gk-2 -->"
  row game agent gk-3 "- [ ] feat(game): a read-only auth login #tier/3 #ask/a1 <!-- id:gk-3 -->"
  row game agent gk-4 "- [ ] feat(game): after the bot $T #after/gk-1 <!-- id:gk-4 -->"
  row game agent gk-5 "- [ ] fix(game): rotate the prod dns record #tier/3 <!-- id:gk-5 -->"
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
  row game agent gd-2 "- [ ] fix(game): the playtest auth code #tier/3 <!-- id:gd-2 -->"
  run cmd_route
  assert_success
  local s="$HOME/.agent/asks/game/sheet1.md"
  grep -q ' - gd-1 (leave): kind design is off' "$s" || fail "$(cat "$s")"
  grep -q ' - gd-2 (leave): its text names playtest, on the human-merge list' "$s" || fail "$(cat "$s")"
  # NEGATIVE CONTROL: a skip naming a capabilities.md key keeps its sheet recommendation and the key
  grep -q ' - gr-2 (sheet, capability: physical): ' "$s" || fail "$(cat "$s")"
  sed -i -e 's/^status: .*/status: answered/' -e '$a answer: recs' -e '$a answered_by: human' "$s"
  : > "$NOTES_FIXTURE/calls.log"
  run settle_answered_gates
  assert_success
  grep -qxF 'notes --profile bnb ptask game lane human --detail capability: physical gr-2' "$NOTES_FIXTURE/calls.log" || fail "$(cat "$NOTES_FIXTURE/calls.log")"
  run grep -E 'lane human .*gd-[12]$' "$NOTES_FIXTURE/calls.log"
  assert_failure
  grep -q '#ask/sheet1/left <!-- id:gd-1 -->' "$NOTES_FIXTURE/rows.game.agent" || fail "$(cat "$NOTES_FIXTURE/rows.game.agent")"
  grep -q '#ask/sheet1/left <!-- id:gd-2 -->' "$NOTES_FIXTURE/rows.game.agent"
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
  run grep -c -- '--agent split' "$(qitem queued gr-4)"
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
  [[ "$(cat "$NOTES_FIXTURE/calls.log")" == *"ptask game --agent edit gr-4 --brief=goal: the store front page lists the items"$'\n'"check: it renders"$'\n'"item: game-gr-4"$'\n'"notes "* ]] || fail "$(cat "$NOTES_FIXTURE/calls.log")"
  run grep -c 'Shape agent row' "$NOTES_FIXTURE/calls.log"
  assert_output 0
  grep -qF -- 'ptask game --agent tag --remove shaping gr-4' "$NOTES_FIXTURE/calls.log" || fail "$(cat "$NOTES_FIXTURE/calls.log")"
  # the row is un-started after it was cleaned, so no pass picks it with the paragraph on it
  [ "$(grep -nF -- 'edit gr-4 --brief' "$NOTES_FIXTURE/calls.log" | head -1 | cut -d: -f1)" -lt "$(grep -nF -- 'unstart gr-4' "$NOTES_FIXTURE/calls.log" | head -1 | cut -d: -f1)" ] || fail "$(cat "$NOTES_FIXTURE/calls.log")"
  grep -q '^gr-4	- \[ \] ' "$NOTES_FIXTURE/rows.game.agent" || fail "gr-4 not un-started: $(cat "$NOTES_FIXTURE/rows.game.agent")"
  # NEGATIVE CONTROL: an item with no shaping tag still names a gate to return itself (ar-7205).
  agent-queue add --project game --slug gm-1 --from board:game:gm-1 "plain work" >/dev/null
  AGENT_QUEUE_ITEM=gm-1 run agent-queue return gm-1 --why "blocked"
  assert_failure
  assert_output --partial "from its own session with no --gate"
}

@test "route: an open item's story row is linked to it; DISPATCH_EXIT_MAX caps a run's other moves, never a link, and the next takes the rest (ar-7563, ar-6518)" {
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
  DISPATCH_EXIT_MAX=1 run cmd_route
  assert_line 'fleet-dispatch: routed 1 unowned row(s) to their owner'
  assert_line 'fleet-dispatch: linked 1 story row(s) to their queue item'
  assert_equal "$(agent-queue show game-phase-2 --json | jq -r .row)" game:gx-8
  [ -z "$(qitem queued gr-1)" ] || fail "the capped run took gr-1 too"
  run cmd_route
  assert_output 'fleet-dispatch: routed 1 unowned row(s) to their owner'
  [ -n "$(qitem queued gr-1)" ] || fail "gr-1 not shaped"
  # NEGATIVE CONTROL: the story row goes to no sheet, though its skip alone would send it there
  run grep -E 'lane human .*gx-8' "$NOTES_FIXTURE/calls.log"
  assert_failure
}
