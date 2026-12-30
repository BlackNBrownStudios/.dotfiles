#!/usr/bin/env bats
# fleet-dispatch row-state and route for a row of a listed project that no worker takes (ar-7864): it gets an owner, never
# state none. The worker list holds it, which no sheet answer changes, so it joins no decision sheet (ar-12140), and it reads
# its gate when it has one. A tier-3 row is the tier-3 gate's, so it stays dispatch's.
# One of the tests/unit/fleet_dispatch/*.bats files; the fixtures and setup they share are in main.bash beside it.

load 'main'

# states <key>... -> "<key> <state> <live> <move>" for each, sorted, from row-state --json
states() {
  { cmd_row_state --dry-run --json 2>/dev/null || true; } |
    jq -r --args '.rows[] | select(.key | IN($ARGS.positional[])) | "\(.key) \(.state) \(.live) \(.move // "-")"' "$@" | sort
}
# why_of <key> -> its why
why_of() { { cmd_row_state --dry-run --json 2>/dev/null || true; } | jq -r --arg k "$1" '.rows[] | select(.key == $k) | .why'; }

nobody_board() {
  echo '{"board": {"max_tier": 1, "lane": "human"}}' > "$DISPATCH_WORKERS"
  stub agentctl 'exit 0'
  sheet_asks
  project game beta "$SANDBOX/repos/game"
  row game agent gn-1 "- [ ] chore(box): tidy the docs #tier/1 <!-- id:gn-1 -->"
  row game agent gn-2 "- [ ] chore(box): tidy the docs later #tier/1 #at/2099-01-01/0000 <!-- id:gn-2 -->"
  row game agent gn-3 "- [ ] chore(box): an untiered one <!-- id:gn-3 -->"
}

@test "row-state: a row no worker takes is held by the worker list, or reads its gate; a tier-3 row stays dispatch's; none reads state none (ar-7864)" {
  nobody_board
  run states gn-1 gn-2 gn-3
  assert_output $'gn-1 human true -\ngn-2 waits true -\ngn-3 ready true -'
  run why_of gn-1
  assert_output 'no worker takes it: no worker reads the agent lane'
  run cmd_row_state --dry-run
  refute_line --regexp '^  none, '
}

@test "route: a row no worker takes joins no decision sheet, and no row of the board is moved (ar-7864, ar-12140)" {
  nobody_board
  : > "$NOTES_FIXTURE/calls.log"
  run cmd_route
  assert_success
  [ ! -e "$HOME/.agent/asks/game/sheet1.md" ]
  run grep -E 'ptask .* gn-[123]' "$NOTES_FIXTURE/calls.log"
  assert_failure
}
