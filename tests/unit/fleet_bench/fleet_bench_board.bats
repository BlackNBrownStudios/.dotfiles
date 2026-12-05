#!/usr/bin/env bats
# fleet-bench board (lib/board.sh cmd_board): the board-cleanup report, open agent rows by category per board, and --vs.

load common

# board_fixture <details of g-2>: one board feed whose rows each sit in a known category; the argument is
# g-2's details as a JSON array, so a test can move one row out of "no detail" and see the count follow
board_fixture() {
  local d3 d20 d40 today
  today=$(date -d "@$T0" +%F)
  d3=$(date -d "$today - 3 days" +%F); d20=$(date -d "$today - 20 days" +%F); d40=$(date -d "$today - 40 days" +%F)
  jq -c --argjson g2 "$1" '.rows = [
    {profile: "personal", project: "game", lane: "agent", state: "open", id: "g-1", priority: "urgent", untriaged: false, points: 3, parent: "g-100",
     details: ["goal: x", "check: y"], since: "'"$d3"'", text: "fix(a): newest #pts/3"},
    {profile: "personal", project: "game", lane: "agent", state: "open", id: "g-2", priority: "low", untriaged: true, points: null, parent: null,
     details: $g2, since: "'"$d40"'", text: "feat(b): oldest #low"},
    {profile: "personal", project: "game", lane: "agent", state: "doing", id: "g-3", priority: "high", untriaged: false, points: 5, parent: "g-100",
     details: ["goal: x"], since: "'"$d20"'", text: "fix(c): live item"},
    {profile: "personal", project: "game", lane: "agent", state: "doing", id: "g-4", priority: "high", untriaged: false, points: 5, parent: "g-100",
     details: ["check: y"], since: "'"$d3"'", text: "fix(d): no live item"},
    {profile: "bnb", project: "other", lane: "agent", state: "open", id: "o-1", priority: "normal", untriaged: false, points: 1, parent: "o-9",
     details: ["goal: x", "check: y"], since: "'"$d3"'", text: "chore(e): other board"},
    {profile: "personal", project: "game", lane: "human", state: "open", id: "g-5", priority: "high", since: "'"$d40"'", text: "a human row"},
    {profile: "personal", project: "game", lane: "agent", state: "done", id: "g-6", priority: "high", since: "'"$d40"'", text: "a closed row"}]' <<<'{}' > "$SANDBOX/board.json"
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
