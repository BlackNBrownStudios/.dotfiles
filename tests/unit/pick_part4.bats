#!/usr/bin/env bats
# A part of pick.bats (see its header): the tool-folder lib and the Python package picks,
# split off so no part of pick.bats nears 175 s, which a pick of every test file (about 20-50 s each) adds up to (ar-9431)
# shard-seconds: 75 (three picks of about 25 s each, from main run 50171901202 where pick_part2.bats took 151 s for six; tests/shard.sh reads it until main's table lists this file)

bats_require_minimum_version 1.5.0

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  SUBJECT="$BATS_TEST_DIRNAME/../pick.sh"
}

# A tool-folder lib (ar-6689): agentctl-run sources lib/role.sh, and agent_run_stdin.bats names
# neither; before, a change to it picked no agent_run test.
@test "a changed tool-folder lib picks its tool's tests, and a .local/bin link counts as its entry point" {
  run grep -c 'role\.sh' "$BATS_TEST_DIRNAME/../integ/agent_run_stdin.bats"
  assert_output 0
  PICK_CHANGED=.local/src/agent-run/lib/role.sh run --separate-stderr "$SUBJECT" integ HEAD
  assert_success
  assert_line integ/agent_run_stdin.bats
  # tmx links to .local/src/tmux/servers.sh, which sources tmux-pane.sh; tmx_hop.bats runs it. The
  # picker reading a bare `tmx` as that entry point is in test_pick.bats; sessionizer.bats only
  # asserts calls the recording tmx stub logged, so it is not picked (ci-pr-shard-demand).
  PICK_CHANGED=.local/lib/tmux-pane.sh run --separate-stderr "$SUBJECT" integ HEAD
  assert_success
  assert_line integ/tmx_hop.bats
  refute_line integ/sessionizer.bats
}

# A Python tool's package (ar-6827): tests/unit/schedules_sync/*.bats name `.local/bin/schedules-sync`, never a part.
@test "a changed part of a tool folder's Python package picks the tests that name its command" {
  PICK_CHANGED=.local/src/schedules-sync/schedules_sync/ledger.py run --separate-stderr "$SUBJECT" unit HEAD
  assert_success
  assert_line unit/schedules_sync/schedules_sync_ledger.bats
  assert_line unit/schedules_sync/schedules_sync_feed.bats
  assert_line unit/schedules_sync/schedules_sync_prs.bats
}
