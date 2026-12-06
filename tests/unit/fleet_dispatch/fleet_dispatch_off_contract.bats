#!/usr/bin/env bats
# fleet-dispatch off-contract: the Board contract check (QUEUE.md "Board contract"; plan mighty-dawn P1, ar-7751). Each open
# agent row is in one of four states, (a) startable, (b) started, (c) a parent, (d) one live gate, or it is off contract
# and named with why. Report only: nothing moves until P3.
# One of the tests/unit/fleet_dispatch/*.bats files; the fixtures and setup they share are in main.bash beside it.
# shard-seconds: 12 (estimated: four tests, each a candidates walk of a small board; tests/shard.sh reads it until main's table lists this file)

load 'main'

# contract_board -- one game agent row per contract state and per off shape, with what each needs: an item, an ask,
# rbw, verdicts. Rows gm-* are in contract, go-* are off.
contract_board() {
  project game beta "$SANDBOX/repos/game"
  gate_rbw
  gate_ask a1 pending
  row game agent gm-1 "- [ ] fix(game): plain and startable $T <!-- id:gm-1 -->"
  row game agent gm-2 "- [ ] fix(game): queued already $T <!-- id:gm-2 -->"
  row game agent gm-3 "- [ ] feat(game): the parent $T <!-- id:gm-3 -->"
  row game agent gm-4 "- [ ] fix(game): a child of gm-3 $T #of/gm-3 <!-- id:gm-4 -->"
  row game agent gm-5 "- [ ] fix(game): years out $T #at/2099-01-01/0000 <!-- id:gm-5 -->"
  row game agent gm-6 "- [ ] fix(game): waits on the ask $T #ask/a1 <!-- id:gm-6 -->"
  row game agent gm-7 "- [ ] fix(game): after a startable row $T #after/gm-1 <!-- id:gm-7 -->"
  row game agent gm-8 "- [ ] fix(game): a key the human was asked for $T #rbw/infra/key1 <!-- id:gm-8 -->"
  row game agent gm-9 "- [ ] fix(game): a plain skip, judged again $T <!-- id:gm-9 -->"
  row game agent go-1 "- [/] fix(game): started with no item $T <!-- id:go-1 -->"
  row game agent go-2 "- [ ] feat(game): split me first $T #plan <!-- id:go-2 -->"
  row game agent go-3 "- [ ] design(game): a new menu look $T #low <!-- id:go-3 -->"
  row game agent go-4 "- [ ] fix(game): a tier no worker takes #tier/3 <!-- id:go-4 -->"
  row game agent go-5 "- [ ] fix(game): after a row that is gone $T #after/gx-404 <!-- id:go-5 -->"
  row game agent go-6 "- [ ] fix(game): a key nobody asked for $T #rbw/infra/key2 <!-- id:go-6 -->"
  row game agent go-7 "- [ ] fix(game): parked by an exit $T <!-- id:go-7 -->"
  row game agent go-8 "- [ ] fix(game): failed and held $T <!-- id:go-8 -->"
  row game agent go-9 "- [ ] fix(game): after an off row $T #after/go-4 <!-- id:go-9 -->"
  row game agent go-10 "- [ ] fix(game): one half of a cycle $T #after/go-11 <!-- id:go-10 -->"
  row game agent go-11 "- [ ] fix(game): the other half $T #after/go-10 <!-- id:go-11 -->"
  board_item gm-2 "$(date -u +%Y-%m-%dT%H:%M:%SZ)"
  stub agent-ask 'printf "q1\tgame\t\tpending\tquestion\tAdd infra/key1 to rbw?\n"'
  verdict game agent gm-9 skip
  verdict game agent go-7 skip
  verdict game agent go-8 failed
  jq -c 'if .key == "go-7" then .exit = "hold" | .reason = "waits on the vendor" elif .key == "go-8" then .hold = true else . end' \
    "$FLEET_DISPATCH_DIR/verdicts.jsonl" > "$SANDBOX/v" && mv "$SANDBOX/v" "$FLEET_DISPATCH_DIR/verdicts.jsonl"
}

@test "off-contract: a row in each of the four states is in contract, and each off shape is named with why (ar-7751)" {
  contract_board
  run cmd_off_contract --dry-run
  assert_failure 1
  assert_line '11 open agent row(s) off the Board contract (QUEUE.md); a report, nothing moved:'
  assert_line '  go-1 (game): started with no live queue item'
  assert_line --partial '  go-2 (game): #plan, waits on inbox-plan'
  assert_line --regexp '^  go-3 \(game\): .+'
  assert_line --partial '  go-4 (game): no worker takes it: '
  assert_line --partial '  go-5 (game): #after/gx-404 never clears: '
  assert_line '  go-6 (game): #rbw/infra/key2 has no open ask for the human to add it'
  assert_line '  go-7 (game): parked by its hold exit: waits on the vendor'
  assert_line '  go-8 (game): held by its failed runs (DISPATCH_FIX_TRIES, or one marked hold)'
  assert_line '  go-9 (game): #after/go-4, which is off contract'
  assert_line '  go-10 (game): #after/go-11, which is off contract'
  assert_line '  go-11 (game): #after/go-10, which is off contract'
  for k in gm-1 gm-2 gm-3 gm-4 gm-5 gm-6 gm-7 gm-8 gm-9; do refute_output --partial "  $k ("; done
  assert_line 'states: a 3, b 1, c 1, d 4, off 11'
  assert_line --index -1 'board_unowned_rows=11'
  run cmd_off_contract --json --dry-run
  assert_failure 1
  assert_equal "$(jq -c '[.board_unowned_rows, .counts.off, (.rows | length), (.rows[0] | keys)]' <<<"$output")" '[11,11,11,["key","project","why"]]'
}

@test "off-contract: negative control, a healthy gated row is not flagged and the same row with a dead clearer is; the KPI bar sets the rc" {
  project game beta "$SANDBOX/repos/game"
  gate_ask a1 pending
  row game agent gm-1 "- [ ] fix(game): waits on the ask $T #ask/a1 <!-- id:gm-1 -->"
  row game agent gm-2 "- [ ] fix(game): waits on gm-1 $T #after/gm-1 <!-- id:gm-2 -->"
  run cmd_off_contract --dry-run
  assert_success
  assert_line 'states: d 2'
  assert_line --index -1 'board_unowned_rows=0'
  # The clearer dies: the ask is cancelled, so the gate never clears, and the row after it falls off with it.
  gate_ask a1 cancelled
  run cmd_off_contract --dry-run
  assert_failure 1
  assert_line --partial '  gm-1 (game): #ask/a1 never clears: '
  assert_line '  gm-2 (game): #after/gm-1, which is off contract'
  assert_line --index -1 'board_unowned_rows=2'
  # At the bar it is a report, not a trip.
  printf 'board_unowned_rows_max=2\n' > "$SANDBOX/kpi-thresholds"
  KPI_THRESHOLDS="$SANDBOX/kpi-thresholds" run cmd_off_contract --dry-run
  assert_success
  assert_line --index -1 'board_unowned_rows=2'
}

@test "off-contract: it takes --dry-run alone until P3, and a failed read is unreadable (rc 2), never a count" {
  project game beta "$SANDBOX/repos/game"
  row game agent gm-1 "- [ ] fix(game): plain $T <!-- id:gm-1 -->"
  run cmd_off_contract
  assert_failure 2
  assert_output --partial 'usage: fleet-dispatch off-contract --dry-run [--json]'
  run cmd_off_contract --dry-run --apply
  assert_failure 2
  assert_output --partial 'usage: '
  touch "$NOTES_FIXTURE/board.no_open_of"
  run cmd_off_contract --dry-run
  assert_failure 2
  assert_output 'unreadable: notes board --json has no open_of, so no parent row is known'
  rm "$NOTES_FIXTURE/board.no_open_of"
  cmd_candidates() { return 1; }
  run cmd_off_contract --dry-run
  assert_failure 2
  assert_output 'unreadable: fleet-dispatch candidates failed'
  unset -f cmd_candidates; source "$REPO_ROOT/.local/src/fleet-dispatch/lib/row-facts.sh"
  printf 'board_unowned_rows_max=lots\n' > "$SANDBOX/kpi-thresholds"
  KPI_THRESHOLDS="$SANDBOX/kpi-thresholds" run cmd_off_contract --dry-run
  assert_failure 2
  assert_output --partial 'unreadable: board_unowned_rows_max'
  stub agent-queue 'exit 1'
  run cmd_off_contract --dry-run
  assert_failure 2
  assert_output --partial 'unreadable: '
}

@test "off-contract: an #rbw/ gate reads the open asks, and an ask list that fails is unreadable, not every key unasked" {
  project game beta "$SANDBOX/repos/game"
  gate_rbw
  row game agent gm-1 "- [ ] fix(game): a key $T #rbw/infra/key1 <!-- id:gm-1 -->"
  stub agent-ask 'exit 1'
  run cmd_off_contract --dry-run
  assert_failure 2
  assert_output 'unreadable: agent-ask list --all --open failed'
  # NEGATIVE CONTROL: with no #rbw/ gate waiting, no ask is read, so the same failing agent-ask costs nothing.
  sed -i 's| #rbw/infra/key1||' "$NOTES_FIXTURE/rows.game.agent"
  run cmd_off_contract --dry-run
  assert_success
  assert_line --index -1 'board_unowned_rows=0'
}
