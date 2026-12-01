#!/usr/bin/env bats
# fleet-bench chain: merged_open_rows and a #requested parent whose children took its close. The landing's close
# of a row with open children goes to them (agent-queue row_parent_unstart), and notes keeps a #requested parent
# open past them on its own work (has_own_work), so a child done on or after the item finished means no lost close
# (ar-6521: ucp-1446 landed #3189 under open children, ucp-2405 closed five days later). Its own file because
# fleet_bench.bats is past the shape-grow line cap; the fixture is chain_fixture in fleet_bench/common.bash.
# shard-seconds: 4

load 'fleet_bench/common'

# kid_closed <parent of the child> <day it closed> [requested] [dup]: g-2's item merged and finished on
# 2026-11-04, g-2 is open (#requested unless the third word is false), and one child row is done in the window
kid_closed() {
  jq -c --arg of "$1" --arg day "$2" --argjson req "${3:-true}" --argjson dup "${4:-null}" '
    .rows += [{project: "game", lane: "agent", state: "open", id: "g-2", type: "fix", tags: ["of/g-0"], requested: $req}]
    | .done = [{project: "game", lane: "agent", state: "done", id: "g-7", closed: $day, tags: ["of/\($of)"], dup: $dup}]' "$BJSON.ok" > "$BJSON"
  jq -c '.finished = "2026-11-04T12:00:00Z"' "$DONE.ok" > "$DONE"
}

counts_one() {
  run "$SUBJECT" chain --check
  assert_failure 1
  assert_output 'merged_open_rows 1 (max 0)'
}

@test "chain: merged_open_rows skips a #requested row whose child was done after its item finished, and only that row" {
  chain_fixture
  cp "$DONE" "$DONE.ok"; cp "$BJSON" "$BJSON.ok"
  # the parent tag matches without case, and a child done on the finish day counts as after it
  kid_closed G-2 2026-11-04
  run "$SUBJECT" chain --check
  assert_success
  # a child done before the item finished took nothing from this landing
  kid_closed g-2 2026-11-03
  counts_one
  # a child of another row frees nothing
  kid_closed g-3 2026-11-09
  counts_one
  # a parent with no work of its own closes with its last child, so one left open is still a lost close
  kid_closed g-2 2026-11-09 false
  counts_one
  # a child closed as a dup did no work that took the close
  kid_closed g-2 2026-11-09 true '"g-8"'
  counts_one
}
