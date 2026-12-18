#!/usr/bin/env bats
# A part of pick.bats (see its header): the tool-folder test file picks,
# split off so no part of pick.bats nears 175 s, which a pick of every test file (about 20-50 s each) adds up to (ar-9431)
# shard-seconds: 40 (main run 50171901202's pick_part2.bats, 151 s for six picks; tests/shard.sh reads it until main's table lists this file)

bats_require_minimum_version 1.5.0

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  SUBJECT="$BATS_TEST_DIRNAME/../pick.sh"
}

# A tool folder (ar-6698): tests/unit/<tool>/x.bats is a file of the tier, so main runs it and a
# change that names it picks it.
@test "a test file in a tool folder is in the tier and is picked by what it names" {
  run --separate-stderr "$SUBJECT" unit
  assert_success
  assert_line unit/agent_land/agent_land_plan_rows.bats
  PICK_CHANGED=.local/lib/chain-event.sh run --separate-stderr "$SUBJECT" unit HEAD
  assert_success
  assert_line unit/agent_land/agent_land_plan_rows.bats
  # The folder's own helper is not a test file.
  refute_line unit/agent_land/common.bash
}
