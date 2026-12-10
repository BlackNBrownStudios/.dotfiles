#!/usr/bin/env bats
# The second part of pick.bats (see its header): the picks a change to a lib or a tool folder's part makes,
# split off so neither file nears a pool shard's 10 min guard, where a pick.bats shard ran out (PR #4972).
# shard-seconds: 218 (main run 47986447569's per-test JUnit times; tests/shard.sh reads it until main's table lists this file)

bats_require_minimum_version 1.5.0

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  SUBJECT="$BATS_TEST_DIRNAME/../pick.sh"
}

# A test names release-state, not the store-auth.sh it sources (ar-2508).
@test "a changed .local/lib script picks the tests of the scripts that source it, to any depth" {
  local f
  # One pick of store-auth.sh answers all four sourcers and the two refutes below: a pick scans
  # every test file, about 20 s each, and this test ran it six times for one input.
  PICK_CHANGED=.local/lib/store-auth.sh run --separate-stderr "$SUBJECT" unit HEAD
  assert_success
  for f in store_sales release_state store_reviews sentry_issues; do
    assert_line "unit/$f.bats"
  done
  # A test that names neither the lib nor a script that sources it stays out.
  refute_line unit/fleet_dispatch/fleet_dispatch_candidates.bats
  # The scripts count as changed files, not as changed .local/bin/ directories: fleet_lease.bats
  # names that directory and no store script.
  refute_line unit/fleet_lease.bats
  # A lib a lib sources: agent-queue sources session-outcomes.sh, which sources origin-repo.sh,
  # and agent_queue/agent_queue_admission.bats names agent-queue only.
  run grep -c origin-repo "$BATS_TEST_DIRNAME/agent_queue/agent_queue_admission.bats"
  assert_output 0
  PICK_CHANGED=.local/lib/origin-repo.sh run --separate-stderr "$SUBJECT" unit HEAD
  assert_success
  assert_line unit/agent_queue/agent_queue_admission.bats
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
