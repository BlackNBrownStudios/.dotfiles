#!/usr/bin/env bats
# fleet-dispatch row-state and route for a row of a listed project that no worker takes (ar-7864): it gets an owner, never
# state none. It joins the decision sheet by rule nobody (recommended leave), reads its gate when it has one, and once the
# human answers its line it is the human's and live. A tier-3 row is the tier-3 gate's, so it stays dispatch's.
# One of the tests/unit/fleet_dispatch/*.bats files; the fixtures and setup they share are in main.bash beside it.
# shard-seconds: 17 (measured, PR run 47917843970; tests/shard.sh reads it until main's table lists this file)

load 'main'

# states <key>... -> "<key> <state> <live> <move>" for each, sorted, from row-state --json
states() {
  { cmd_row_state --dry-run --json 2>/dev/null || true; } |
    jq -r --args '.rows[] | select(.key | IN($ARGS.positional[])) | "\(.key) \(.state) \(.live) \(.move // "-")"' "$@" | sort
}
# why_of <key> -> its why; called by run, since the RETURN trap of cmd_row_state fires early under the functrace of a test body
why_of() { { cmd_row_state --dry-run --json 2>/dev/null || true; } | jq -r --arg k "$1" '.rows[] | select(.key == $k) | .why'; }

nobody_board() {
  kpi_bar 0
  echo '{"fleet": {"max_tier": 1}}' > "$DISPATCH_WORKERS"
  stub agentctl 'exit 0'
  sheet_asks
  project game beta "$SANDBOX/repos/game"
  row game agent gn-1 "- [ ] chore(box): tidy the docs #tier/1 <!-- id:gn-1 -->"
  row game agent gn-2 "- [ ] chore(box): tidy the docs later #tier/1 #at/2099-01-01/0000 <!-- id:gn-2 -->"
  row game agent gn-3 "- [ ] chore(box): an untiered one <!-- id:gn-3 -->"
}

@test "row-state: a row no worker takes joins the decision sheet by rule nobody, or reads its gate; a tier-3 row stays dispatch's; none reads state none (ar-7864)" {
  nobody_board
  run states gn-1 gn-2 gn-3
  assert_output $'gn-1 human false sheet\ngn-2 waits true -\ngn-3 ready true -'
  run why_of gn-1
  assert_output 'no worker takes it: no untagged worker reads the agent lane'
  run cmd_row_state --dry-run
  refute_line --regexp '^  none, '
}

@test "route: a row no worker takes joins the decision sheet recommended leave; its sheet line owns it, then the human's answer does; the gated row is not moved (ar-7864)" {
  nobody_board
  : > "$NOTES_FIXTURE/calls.log"
  run cmd_route
  assert_success
  local s="$HOME/.agent/asks/game/sheet1.md"
  grep -q ' - gn-1 (leave): no worker takes it: no untagged worker reads the agent lane' "$s" || fail "$(cat "$s")"
  grep -q '#ask/sheet1/line <!-- id:gn-1 -->' "$NOTES_FIXTURE/rows.game.agent" || fail "$(cat "$NOTES_FIXTURE/rows.game.agent")"
  # NEGATIVE CONTROL: the gated row and the tier-3 row are not moved
  run grep -E 'ptask .* (gn-2|gn-3)$' "$NOTES_FIXTURE/calls.log"
  assert_failure
  # on the pending sheet its line is the open ask's, live; once the human leaves it, it is theirs, and route moves it no more
  run states gn-1
  assert_output 'gn-1 human true -'
  run why_of gn-1
  assert_output '#ask/sheet1/line'
  sed -i 's|#ask/sheet1/line <!-- id:gn-1 -->|#ask/sheet1/left <!-- id:gn-1 -->|' "$NOTES_FIXTURE/rows.game.agent"
  run states gn-1
  assert_output 'gn-1 human true -'
  run cmd_route --dry-run
  refute_output --partial 'gn-1'
}
