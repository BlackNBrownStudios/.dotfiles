#!/usr/bin/env bats
# fleet-bench board (native verb, src/fleet/src/bench/native/board_run.rs): the board-cleanup report, open agent rows by category per board, and --vs.

load common

# board_fixture <details of g-2>: one board feed whose rows each sit in a known category; the argument is
# g-2's details as a JSON array, so a test can move one row out of "no detail" and see the count follow
board_fixture() {
  local d3 d20 d40 today
  today=$(date -d "@$T0" +%F)
  d3=$(date -d "$today - 3 days" +%F); d20=$(date -d "$today - 20 days" +%F); d40=$(date -d "$today - 40 days" +%F)
  jq -c --argjson g2 "$1" '.rows = [
    {profile: "personal", project: "game", owner: "agent", state: "open", id: "g-1", priority: "urgent", untriaged: false, points: 3, parent: "g-100",
     details: ["goal: x", "check: y"], since: "'"$d3"'", text: "fix(a): newest #pts/3"},
    {profile: "personal", project: "game", owner: "agent", state: "open", id: "g-2", priority: "low", untriaged: true, points: null, parent: null,
     details: $g2, since: "'"$d40"'", text: "feat(b): oldest #low"},
    {profile: "personal", project: "game", owner: "agent", state: "doing", id: "g-3", priority: "high", untriaged: false, points: 5, parent: "g-100",
     details: ["goal: x"], since: "'"$d20"'", text: "fix(c): live item"},
    {profile: "personal", project: "game", owner: "agent", state: "doing", id: "g-4", priority: "high", untriaged: false, points: 5, parent: "g-100",
     details: ["check: y"], since: "'"$d3"'", text: "fix(d): no live item"},
    {profile: "bnb", project: "other", owner: "agent", state: "open", id: "o-1", priority: "normal", untriaged: false, points: 1, parent: "o-9",
     details: ["goal: x", "check: y"], since: "'"$d3"'", text: "chore(e): other board"},
    {profile: "personal", project: "game", owner: "human", state: "open", id: "g-5", priority: "high", since: "'"$d40"'", text: "a human row"},
    {profile: "personal", project: "game", owner: "agent", state: "done", id: "g-6", priority: "high", since: "'"$d40"'", text: "a closed row"}]' <<<'{}' > "$SANDBOX/board.json"
}

setup_board() {
  board_fixture '[]'
  printf '#!/usr/bin/env bash\ncat %q\n' "$SANDBOX/board.json" > "$SANDBOX/bin/board-stub"
  printf '#!/usr/bin/env bash\necho %q\n' '{"row":"game:g-3","state":"running"}' > "$SANDBOX/bin/items-stub"
  printf '#!/usr/bin/env bash\nprintf "personal/game: a\\npersonal/game: b\\nbnb/other: c\\npersonal/empty: d\\n"\n' > "$SANDBOX/bin/doctor-stub"
  chmod +x "$SANDBOX/bin/board-stub" "$SANDBOX/bin/items-stub" "$SANDBOX/bin/doctor-stub"
  export BENCH_BOARD_CMD=board-stub BENCH_ITEMS_CMD=items-stub BENCH_DOCTOR_PROJECTS_CMD=doctor-stub
}

@test "board: each open agent row counts in its categories, per board and in total" {
  setup_board
  BENCH_NOW=$T0 run "$SUBJECT" board --json
  assert_success
  # the human row and the closed row are not on it
  run jq -c '[.boards[] | {(.board): .rows}] | add' <<<"$output"
  assert_output '{"personal/game":4,"bnb/other":1}'
  BENCH_NOW=$T0 run "$SUBJECT" board --json
  run jq -c '.boards[] | select(.board == "personal/game") | del(.board, .oldest)' <<<"$output"
  assert_output '{"rows":4,"doing":2,"doing_stale":1,"urgent":1,"high":2,"normal":0,"low":1,"untriaged":1,"no_detail":1,"no_brief":3,"no_points":1,"no_epic":1,"over_14d":2,"over_30d":1,"doctor":2}'
  BENCH_NOW=$T0 run "$SUBJECT" board --json
  run jq -c '[.total.rows, .doctor, .queue_active]' <<<"$output"
  assert_output '[5,4,1]'
}

@test "board: a row given a detail line leaves the no-detail count (negative control)" {
  setup_board
  BENCH_NOW=$T0 run "$SUBJECT" board --json
  run jq -c '.total.no_detail' <<<"$output"
  assert_output '1'
  board_fixture '["goal: now briefed"]'
  BENCH_NOW=$T0 run "$SUBJECT" board --json
  run jq -c '.total.no_detail' <<<"$output"
  assert_output '0'
}

@test "board: the oldest rows are listed per board, oldest first, without their tags" {
  setup_board
  BENCH_NOW=$T0 run "$SUBJECT" board --oldest 2
  assert_success
  assert_line --partial '| total | 5 | 2 | 1 | 1 | 2 | 1 | 1 | 1 | 1 | 3 | 1 | 1 | 2 | 1 | 4 |'
  assert_line 'Left, the 2 oldest rows per board:'
  assert_line '  g-2  40d  feat(b): oldest'
  assert_line '  g-3  20d  fix(c): live item'
  refute_line --partial 'g-1 '
}

@test "board: a queue it cannot read leaves stale doing unknown, never every doing row stale" {
  setup_board
  export BENCH_ITEMS_CMD=false
  BENCH_NOW=$T0 run "$SUBJECT" board --json
  assert_success
  run jq -c '[.total.doing, .total.doing_stale, .queue_active]' <<<"$output"
  assert_output '[2,null,null]'
}

@test "board --vs: before against after, a board gone since reads 0" {
  setup_board
  BENCH_NOW=$T0 "$SUBJECT" board --json > "$SANDBOX/before.json"
  jq -c '.rows |= map(select(.project != "other"))' "$SANDBOX/board.json" > "$SANDBOX/b2" && mv "$SANDBOX/b2" "$SANDBOX/board.json"
  BENCH_NOW=$T0 run "$SUBJECT" board --vs "$SANDBOX/before.json"
  assert_success
  assert_line '| rows | 5 | 4 |'
  assert_line '| no_brief | 3 | 3 |'
  assert_line '| bnb/other | 1 | 0 |'
  assert_line '| personal/game | 4 | 4 |'
}

@test "board: refuses a --vs file that is no board read, --json with --vs, and an unreadable feed" {
  setup_board
  echo '{}' > "$SANDBOX/not-board.json"
  run "$SUBJECT" board --vs "$SANDBOX/not-board.json"
  assert_failure 2
  run "$SUBJECT" board --json --vs "$SANDBOX/not-board.json"
  assert_failure 2
  export BENCH_BOARD_CMD=false
  run "$SUBJECT" board
  assert_failure 1
  assert_output --partial 'the board feed cannot be read'
}

@test "board: a doing row an item owns by its takes is not stale (row_owned, the orphan pass's rule)" {
  setup_board
  printf '#!/usr/bin/env bash\necho %q\necho %q\n' '{"row":"game:g-3"}' '{"row":"game:g-9","takes":"game:g-4"}' > "$SANDBOX/bin/items-stub"
  BENCH_NOW=$T0 run "$SUBJECT" board --json
  assert_success
  run jq -c '[.total.doing, .total.doing_stale, .queue_active]' <<<"$output"
  assert_output '[2,0,2]'
}

@test "board: a clean doctor reads 0 findings, a failed one reads unknown" {
  setup_board
  printf '#!/usr/bin/env bash\nexit 0\n' > "$SANDBOX/bin/doctor-stub"
  BENCH_NOW=$T0 run "$SUBJECT" board --json
  assert_success
  run jq -c '[.doctor, (.boards[] | select(.board == "personal/game") | .doctor)]' <<<"$output"
  assert_output '[0,0]'
  export BENCH_DOCTOR_PROJECTS_CMD=false
  BENCH_NOW=$T0 "$SUBJECT" board --json > "$SANDBOX/out.json" 2> "$SANDBOX/err"
  run jq -c '[.doctor, (.boards[] | select(.board == "personal/game") | .doctor)]' "$SANDBOX/out.json"
  assert_output '[null,null]'
  run cat "$SANDBOX/err"
  assert_output --partial 'notes doctor --projects failed'
}

# tree_fixture: one epic holding an agent row (one a queue item works), a human row with a capability key, a
# sub-row and a row of another board; a row whose epic is closed; an epic with no open row; two rows whose
# parents loop; a closed row and a focus-lane line
tree_fixture() {
  jq -c '.rows = [
    {profile: "personal", project: "game", owner: "human", state: "open", id: "g-100", type: "epic", priority: "high", text: "epic(a): the epic"},
    {profile: "personal", project: "game", owner: "agent", state: "doing", id: "g-3", type: "fix", priority: "high", prio_why: "fault", parent: "g-100", text: "fix(c): live item #high"},
    {profile: "personal", project: "game", owner: "agent", state: "open", id: "g-7", type: "feat", priority: "low", prio_why: "upkeep", parent: "g-3", text: "feat(g): sub | row <!-- id:g-7 -->"},
    {profile: "personal", project: "game", owner: "human", state: "open", id: "g-5", type: "run", priority: "normal", requested: true, prio_why: "feature", parent: "g-100",
     details: ["capability: physical ; step: press it"], text: "run(r): a human row"},
    {profile: "bnb", project: "other", owner: "agent", state: "open", id: "o-2", type: "fix", priority: "normal", parent: "g-100", text: "fix(o): other board row"},
    {profile: "personal", project: "game", owner: "agent", state: "open", id: "g-10", type: "fix", priority: "high", parent: "g-11", text: "fix(l): loop a"},
    {profile: "personal", project: "game", owner: "agent", state: "open", id: "g-11", type: "fix", priority: "high", parent: "g-10", text: "fix(l): loop b"},
    {profile: "personal", project: "game", owner: "agent", state: "open", id: "g-1", type: "fix", priority: "urgent", parent: "g-999", text: "fix(a): epic closed"},
    {profile: "personal", project: "game", owner: "human", state: "open", id: "g-200", type: "epic", priority: "normal", text: "epic(b): empty epic"},
    {profile: "personal", project: "game", owner: "agent", state: "done", id: "g-6", type: "fix", priority: "high", parent: "g-100", text: "a closed row"},
    {profile: "personal", project: "journal", owner: null, state: "open", id: "", text: "a focus line"}]' <<<'{}' > "$SANDBOX/board.json"
}

@test "board --tree: every open row of both lanes under its epic, with who acts and why" {
  setup_board
  tree_fixture
  printf '#!/usr/bin/env bash\necho %q\n' '{"row":"game:g-3","slug":"g-3-item"}' > "$SANDBOX/bin/items-stub"
  BENCH_NOW=$T0 run "$SUBJECT" board --tree
  assert_success
  assert_line --partial 'board tree '
  assert_line --partial ': 9 open rows, 6 agent and 3 yours, 2 of them epics'
  assert_line '### personal/game'
  assert_line '| g-100 | epic(a): the epic | open | high | agent, you | - |'
  assert_line '| g-3 | + fix(c): live item | doing | high | agent: g-3-item | fault |'
  assert_line '| g-7 | + + feat(g): sub / row | open | low | agent | upkeep |'
  assert_line '| g-5 | + run(r): a human row | open | normal | you: physical | feature, requested |'
  assert_line '| g-200 | epic(b): empty epic | open | normal | - | - |'
  assert_line '| - | (no open epic) | | | | |'
  assert_line '| g-1 | + fix(a): epic closed | open | urgent | agent | - |'
  assert_line '| o-2 | + fix(o): other board row [bnb/other] | open | normal | agent | - |'
  # rows whose parents loop are listed apart, never lost
  assert_line '### not under an open root (a parent loop, or deeper than 8)'
  assert_line '| g-10 | fix(l): loop a [personal/game] | open | high | agent | - |'
  assert_line '| g-11 | fix(l): loop b [personal/game] | open | high | agent | - |'
  # the closed row and the focus line are not on it
  refute_line --partial 'g-6'
  refute_line --partial 'focus line'
}

@test "board --tree: an epic is listed before its rows and the queue it cannot read names no item (negative control)" {
  setup_board
  tree_fixture
  export BENCH_ITEMS_CMD=false
  BENCH_NOW=$T0 run "$SUBJECT" board --tree
  assert_success
  assert_line '| g-3 | + fix(c): live item | doing | high | agent | fault |'
  run grep -n -e '^| g-100 ' -e '^| g-3 ' <<<"$output"
  assert_line --index 0 --partial 'g-100'
}

@test "board --tree: refuses --json, --vs and --oldest" {
  setup_board
  run "$SUBJECT" board --tree --json
  assert_failure 2
  run "$SUBJECT" board --tree --oldest 3
  assert_failure 2
  run "$SUBJECT" board --tree --vs /dev/null
  assert_failure 2
}
