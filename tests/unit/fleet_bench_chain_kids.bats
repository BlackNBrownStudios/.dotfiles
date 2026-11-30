#!/usr/bin/env bats
# fleet-bench chain: merged_open_rows and a parent whose children took its close. The landing's close of a
# row with open children goes to them (agent-queue row_parent_unstart), and a #requested parent stays open past
# them on its own work, so a child that closed on or after the item finished means no lost close (ar-6521:
# ucp-1446 landed #3189 under open children, ucp-2405 closed five days later). Its own file because
# fleet_bench.bats is past the shape-grow line cap; the fixture is chain_fixture in fleet_bench/common.bash.
# shard-seconds: 3

load 'fleet_bench/common'

# kid_closed <parent of the child> <day it closed>: g-2's item merged and finished on 2026-11-04, g-2 is open,
# and one child row closed in the feed's done window
kid_closed() {
  jq -c --arg of "$1" --arg day "$2" '.rows += [{project: "game", lane: "agent", state: "open", id: "g-2", type: "fix", tags: ["of/g-0"]}]
    | .done = [{project: "game", lane: "agent", state: "done", id: "g-7", closed: $day, tags: ["of/\($of)"]}]' "$BJSON.ok" > "$BJSON"
  jq -c '.finished = "2026-11-04T12:00:00Z"' "$DONE.ok" > "$DONE"
}

@test "chain: merged_open_rows skips a row whose child closed after its item finished, and only that row" {
  chain_fixture
  cp "$DONE" "$DONE.ok"; cp "$BJSON" "$BJSON.ok"
  # the parent tag matches without case, and a child closed on the finish day counts as after it
  kid_closed G-2 2026-11-04
  run "$SUBJECT" chain --check
  assert_success
  # a child closed before the item finished took nothing from this landing
  kid_closed g-2 2026-11-03
  run "$SUBJECT" chain --check
  assert_failure 1
  assert_output 'merged_open_rows 1 (max 0)'
  # a child of another row frees nothing
  kid_closed g-3 2026-11-09
  run "$SUBJECT" chain --check
  assert_failure 1
  assert_output 'merged_open_rows 1 (max 0)'
}
