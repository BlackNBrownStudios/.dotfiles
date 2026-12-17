#!/usr/bin/env bats
# The second part of pick.bats (see its header): the picks a change to a lib makes,
# split off so neither file nears a pool shard's 10 min guard, where a pick.bats shard ran out (PR #4972).
# The tool-folder picks are in pick_part4.bats and pick_part5.bats, split off to keep each file under 175 s (ar-9431).
# shard-seconds: 50 (main run 50171901202: pick_part2.bats took 151 s for six picks; tests/shard.sh reads it until main's table lists this file)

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
  # A lib a lib sources: agent-queue sources forge-pr.sh, which sources origin-repo.sh,
  # and agent_queue/agent_queue_admission.bats names agent-queue only.
  run grep -c origin-repo "$BATS_TEST_DIRNAME/agent_queue/agent_queue_admission.bats"
  assert_output 0
  PICK_CHANGED=.local/lib/origin-repo.sh run --separate-stderr "$SUBJECT" unit HEAD
  assert_success
  assert_line unit/agent_queue/agent_queue_admission.bats
}
