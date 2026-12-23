#!/usr/bin/env bats
# tests/pick.sh: the files one CI run of the fast tier tests. A pull request gets the picked set
# plus tests/broad.txt; anything the picker cannot judge gets the whole tier, and says why.
# The lib and tool-folder picks are in pick_part2.bats to pick_part8.bats, split off to keep each file under a pool shard's guard and 175 s.

bats_require_minimum_version 1.5.0
load 'pick'


@test "no base (main, the schedule, a manual run) runs the whole tier" {
  run --separate-stderr "$SUBJECT" unit
  assert_success
  [ "$output" = "$ALL_UNIT" ]
  [[ "$stderr" == *"full: not a pull request"* ]]
}


@test "a pull request runs the files its change can affect plus the broad set" {
  PICK_CHANGED=.local/bin/fleet-dispatch run --separate-stderr "$SUBJECT" unit HEAD
  assert_success
  assert_line unit/fleet_dispatch/fleet_dispatch_candidates.bats
  assert_line unit/smoke.bats
  refute_line unit/shard.bats
  [ "${#lines[@]}" -lt "$(wc -l <<<"$ALL_UNIT")" ]
  [[ "$stderr" == *"unit: picked ${#lines[@]} of "* ]]
}


@test "a change the picker cannot judge runs the whole tier, and says why" {
  local c
  for c in tests/helpers/sandbox.bash tests/helpers/suite_home.bash tests/helpers/fn-trace/hook.bash tests/run-bats.sh tests/bootstrap.sh tests/cpus.sh tests/pick.sh .local/lib/test-pick.sh .local/lib/uncomment.sh .local/src/agent-core/src/pick.rs .local/src/fleet/src/core_cli/pick.rs .local/src/fleet/src/test_pick/mod.rs .local/src/fleet/src/test_pick/text.rs .local/src/fleet-base/src/ere.rs; do
    PICK_CHANGED=$c run --separate-stderr "$SUBJECT" unit HEAD
    assert_success
    [ "$output" = "$ALL_UNIT" ]
    [[ "$stderr" == *"full: the change touches the test harness"* ]]
  done
  PICK_CHANGED='' run --separate-stderr "$SUBJECT" unit HEAD
  [ "$output" = "$ALL_UNIT" ]
  [[ "$stderr" == *"full: no change against HEAD"* ]]
  run --separate-stderr "$SUBJECT" unit no-such-rev
  assert_success
  [ "$output" = "$ALL_UNIT" ]
  [[ "$stderr" == *"full: git diff no-such-rev failed"* ]]
}


# Plan ar-7175 P4: 39 of 398 main commits in 48 h touched the harness and ran all 31 shards.
@test "a tests.yml change runs the whole tier only when it reaches the jobs that run the fast tier" {
  local job n diff=
  for job in weights image queue-bin fast; do
    n=$(workflow_line $job)
    PICK_CHANGED=.github/workflows/tests.yml PICK_WORKFLOW_DIFF=$(workflow_hunk $((n + 3))) run --separate-stderr "$SUBJECT" unit HEAD
    assert_success
    [ "$output" = "$ALL_UNIT" ]
    [[ "$stderr" == *"full: the change touches the jobs that run the fast tier"* ]]
  done
  # Outside every job, a job added or removed, a key edited: the whole tier.
  PICK_CHANGED=.github/workflows/tests.yml PICK_WORKFLOW_DIFF=$(workflow_hunk 5) run --separate-stderr "$SUBJECT" integ HEAD
  [ "$output" = "$(cd "$BATS_TEST_DIRNAME/.." && shopt -s nullglob && printf '%s\n' integ/*.bats integ/*/*.bats)" ]
  n=$(workflow_line rust)
  PICK_CHANGED=.github/workflows/tests.yml PICK_WORKFLOW_DIFF=$(printf '@@ -%s,0 +%s,1 @@\n+  newjob:\n' "$n" "$((n + 1))") run --separate-stderr "$SUBJECT" unit HEAD
  [ "$output" = "$ALL_UNIT" ]
  # A diff that cannot be read counts as reaching.
  PICK_CHANGED=.github/workflows/tests.yml PICK_WORKFLOW_DIFF='' run --separate-stderr "$SUBJECT" unit HEAD
  [ "$output" = "$ALL_UNIT" ]
  # The jobs that run the other tiers and the lint cannot change what a unit file does. One diff
  # with a hunk in each: any one hunk that reached would run the whole tier. One pick, not five:
  # a pick scans every test file, and five took 226 s of a pool shard's 10 min guard (PR #4972).
  for job in rust notes lint ui gate; do
    n=$(workflow_line $job)
    diff+=$(workflow_hunk $((n + 3)))$'\n'
  done
  PICK_CHANGED=.github/workflows/tests.yml PICK_WORKFLOW_DIFF=$diff run --separate-stderr "$SUBJECT" unit HEAD
  assert_success
  [ "${#lines[@]}" -lt "$(wc -l <<<"$ALL_UNIT")" ]
  [[ "$stderr" == *"unit: picked ${#lines[@]} of "* ]]
  # The ui and notes tiers still take every change to the file.
  n=$(workflow_line rust)
  PICK_CHANGED=.github/workflows/tests.yml PICK_WORKFLOW_DIFF=$(workflow_hunk $((n + 3))) run --separate-stderr "$SUBJECT" ui HEAD
  [[ "$stderr" == *"full: the change touches the test harness"* ]]
}


# ar-10627: a 227 s pick on a loaded pod was cut by the weights job's 5-minute guard and turned the
# gate red. git here blocks on a fifo no one writes, so the pick never ends and only the deadline stops it.
@test "a pick that runs past PICK_DEADLINE_S runs the whole tier, and says why" {
  mkdir -p "$BATS_TEST_TMPDIR/bin"
  mkfifo "$BATS_TEST_TMPDIR/never"
  printf '#!/bin/sh\nread -r _ <"%s"\n' "$BATS_TEST_TMPDIR/never" >"$BATS_TEST_TMPDIR/bin/git"
  chmod +x "$BATS_TEST_TMPDIR/bin/git"
  PATH=$BATS_TEST_TMPDIR/bin:$PATH PICK_DEADLINE_S=1 run --separate-stderr "$SUBJECT" unit HEAD
  assert_success
  [ "$output" = "$ALL_UNIT" ]
  [[ "$stderr" == *"full: the pick ran past its 1 s deadline"* ]]
  # No time left: the whole tier at once. A bad budget is a usage error.
  PICK_DEADLINE_S=-4 run --separate-stderr "$SUBJECT" unit HEAD
  assert_success
  [ "$output" = "$ALL_UNIT" ]
  [[ "$stderr" == *"full: no time was left for the pick (-4 s)"* ]]
  PICK_DEADLINE_S=soon run --separate-stderr "$SUBJECT" unit HEAD
  assert_failure 2
  # A pick inside its budget passes through as it is, an empty one with no blank line.
  PICK_DEADLINE_S=60 run --separate-stderr "$SUBJECT" unit
  assert_success
  [ "$output" = "$ALL_UNIT" ]
  [[ "$stderr" == *"full: not a pull request"* ]]
  PICK_CHANGED=docs/architecture.md PICK_DEADLINE_S=60 run --separate-stderr "$SUBJECT" rust HEAD
  assert_success
  [ -z "$output" ]
  [[ "$stderr" == *"rust: picked 0 of "* ]]
}
