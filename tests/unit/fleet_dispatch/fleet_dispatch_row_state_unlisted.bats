#!/usr/bin/env bats
# fleet-dispatch row-state and route for a row dispatch does not list, or that no worker takes (ar-7864): each gets an
# owner, never state none. A draft's row outside its stage scope waits on the draft's open stage rollup; with no rollup,
# or for a project with no stage or no checkout here, it joins the decision sheet (rule unlisted, recommended leave), and
# a row no worker takes joins it with rule nobody. An answered line is the human's and live, and a gated row reads its gate.
# One of the tests/unit/fleet_dispatch/*.bats files; the fixtures and setup they share are in main.bash beside it.
# shard-seconds: 15 (estimated: four tests, each a row-state walk of a small board and one route)

load 'main'

# states <key>... -> "<key> <state> <live> <move>" for each, sorted, from row-state --json
states() {
  { cmd_row_state --dry-run --json 2>/dev/null || true; } |
    jq -r --args '.rows[] | select(.key | IN($ARGS.positional[])) | "\(.key) \(.state) \(.live) \(.move // "-")"' "$@" | sort
}
# why_of <key> -> its why; called by run, since the RETURN trap of cmd_row_state fires early under the functrace of a test body
why_of() { { cmd_row_state --dry-run --json 2>/dev/null || true; } | jq -r --arg k "$1" '.rows[] | select(.key == $k) | .why'; }

unlisted_board() {
  kpi_bar 0
  board_workers
  stub agentctl 'exit 0'
  sheet_asks
  mkdir -p "$SANDBOX/repos/sketch" "$SANDBOX/repos/bare" "$SANDBOX/repos/nostage"
  project game beta "$SANDBOX/repos/game"
  project sketch draft "$SANDBOX/repos/sketch"
  project bare draft "$SANDBOX/repos/bare"
  project nostage - "$SANDBOX/repos/nostage"
  project gone beta "$SANDBOX/repos/gone"
  project norepo beta -
  row game agent gm-1 "- [ ] fix(game): plain and startable $T <!-- id:gm-1 -->"
  row sketch agent sk-1 "- [ ] chore(stage): meet the dev stage standard #size/m <!-- id:sk-1 -->"
  row sketch agent sk-2 "- [ ] fix(ui): the button is off $T <!-- id:sk-2 -->"
  row bare agent ba-1 "- [ ] fix(ui): the label clips $T <!-- id:ba-1 -->"
  row bare agent ba-2 "- [ ] fix(ui): the label clips later $T #at/2099-01-01/0000 <!-- id:ba-2 -->"
  row nostage agent ns-1 "- [ ] fix(ui): the menu is slow $T <!-- id:ns-1 -->"
  row gone agent go-1 "- [ ] fix(ui): no checkout here $T <!-- id:go-1 -->"
  row norepo agent nr-1 "- [ ] fix(ui): no repo in the map $T <!-- id:nr-1 -->"
}

@test "row-state: a row dispatch does not list waits on its draft's open rollup or joins the decision sheet, never state none; a ready row stays (ar-7864)" {
  unlisted_board
  run states gm-1 sk-1 sk-2 ba-1 ba-2 ns-1 go-1 nr-1
  assert_output $'ba-1 human false sheet\nba-2 waits true -\ngm-1 ready true -\ngo-1 human false sheet\nnr-1 human false sheet\nns-1 human false sheet\nsk-1 ready true -\nsk-2 waits true -'
  run why_of sk-2; assert_output 'its project sketch is at stage draft, so dispatch takes only its stage rollup row and the rows under it until the human moves it to dev (notes projects --stage sketch --set dev); it waits on the open rollup sk-1'
  run why_of ns-1; assert_output 'its project nostage has no stage on the ladder (stages.md), so dispatch takes none of its rows until the human sets one (notes projects --stage nostage --set <stage>)'
  run why_of go-1; assert_output "no checkout of its project gone's repo $SANDBOX/repos/gone is here, so no worker takes its rows"
  run why_of nr-1; assert_output "its project norepo names no repo in the project map, so no worker takes its rows"
  run cmd_row_state --dry-run
  refute_line --regexp '^  none, '
  refute_output --partial ': none, owner none'
}

@test "route: each unlisted row joins the decision sheet recommended leave, its line naming the stage move; the human's answer leaves it the human's and live (ar-7864)" {
  unlisted_board
  : > "$NOTES_FIXTURE/calls.log"
  run cmd_route
  assert_success
  local s="$HOME/.agent/asks/game/sheet1.md"
  grep -q ' - ba-1 (leave): its project bare is at stage draft, .*(notes projects --stage bare --set dev)' "$s" || fail "$(cat "$s")"
  grep -q "#ask/sheet1/line <!-- id:ba-1 -->" "$NOTES_FIXTURE/rows.bare.agent" || fail "$(cat "$NOTES_FIXTURE/rows.bare.agent")"
  for f in nostage:ns-1 gone:go-1 norepo:nr-1; do
    grep -q "#ask/sheet[0-9]*/line <!-- id:${f#*:} -->" "$NOTES_FIXTURE/rows.${f%%:*}.agent" || fail "${f#*:} not on a sheet: $(cat "$NOTES_FIXTURE/rows.${f%%:*}.agent")"
  done
  # NEGATIVE CONTROL: the ready row, the row on the rollup and the gated row are not moved
  run grep -E 'ptask .* (gm-1|sk-2|ba-2)$' "$NOTES_FIXTURE/calls.log"
  assert_failure
  run states ba-1
  assert_output 'ba-1 human false -'
  # the human leaves it: the row is theirs and live, and the next route does not sheet it again
  sed -i 's|#ask/sheet1/line <!-- id:ba-1 -->|#ask/sheet1/left <!-- id:ba-1 -->|' "$NOTES_FIXTURE/rows.bare.agent"
  run states ba-1
  assert_output 'ba-1 human true -'
}

@test "row-state: a row no worker takes (not the tier-3 gate's) joins the decision sheet by rule nobody, or reads its gate (ar-7864)" {
  kpi_bar 0
  echo '{"fleet": {"max_tier": 1}}' > "$DISPATCH_WORKERS"
  stub agentctl 'exit 0'
  sheet_asks
  project game beta "$SANDBOX/repos/game"
  row game agent gn-1 "- [ ] chore(box): tidy the docs #tier/1 <!-- id:gn-1 -->"
  row game agent gn-2 "- [ ] chore(box): tidy the docs later #tier/1 #at/2099-01-01/0000 <!-- id:gn-2 -->"
  run states gn-1 gn-2
  assert_output $'gn-1 human false sheet\ngn-2 waits true -'
  run why_of gn-1; assert_output 'no worker takes it: no untagged worker reads the agent lane'
  run cmd_route
  assert_success
  grep -q ' - gn-1 (leave): no worker takes it: no untagged worker reads the agent lane' "$HOME/.agent/asks/game/sheet1.md" || fail "$(cat "$HOME/.agent/asks/game/sheet1.md")"
}

@test "candidates: UNLISTED_TO records why it lists no row of a project, and nothing when unset (ar-7864)" {
  unlisted_board
  UNLISTED_TO="$SANDBOX/unl.tsv" run cmd_candidates
  assert_success
  assert_equal "$(cut -f1,3 "$SANDBOX/unl.tsv" | sort | paste -sd,)" $'bare\t,gone\t,norepo\t,nostage\t,sketch\tsk-1'
  # NEGATIVE CONTROL: unset, the walk records nothing (the file keeps its five lines)
  run cmd_candidates
  assert_success
  assert_equal "$(wc -l < "$SANDBOX/unl.tsv")" 5
}
