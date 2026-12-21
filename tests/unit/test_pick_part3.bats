#!/usr/bin/env bats
# A part of test_pick.bats (see its header), split off so no part of it nears the 175 s per-file ceiling (ar-9431).
# shard-seconds: 30 (main run 50171901202's per-test JUnit time of the moved test; tests/shard.sh reads it until main's table lists this file)

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  REPO_ROOT="$(cd "$BATS_TEST_DIRNAME/../.." && pwd)"
}

@test "picker: a fixture change picks the tests that name its entry, not the whole tier; basic is the harness (ar-3036)" {
  . "$REPO_ROOT/.local/lib/test-pick.sh"
  local ch=tests/fixtures/comms/lab-status/fail/new.txt t
  for t in 'for f in "$REPO_ROOT"/tests/fixtures/comms/*/*/*; do' 'ls "$REPO_ROOT/tests/fixtures/comms"' \
    'cp "$BATS_TEST_DIRNAME/../fixtures/comms/x" .' '  sandbox_init comms'; do
    run _test_pick_files "$ch" tests/x.bats <<<"$t"
    assert_success
  done
  # Negative controls: a longer entry name and a test that names no fixture.
  for t in 'ls "$REPO_ROOT/tests/fixtures/comms-old"' '  sandbox_init basic; run comms-lint'; do
    run _test_pick_files "$ch" tests/x.bats <<<"$t"
    assert_failure 1
  done
  # sandbox_init seeds every sandbox from basic by default, so it still picks every file.
  run _test_pick_files tests/fixtures/basic/notes.md tests/x.bats <<<'run true'
  assert_success
  # The real files, through tests/pick.sh: comms_lint.bats in, fleet_dispatch_candidates.bats out, and no full run.
  run env PICK_CHANGED="$ch" "$REPO_ROOT/tests/pick.sh" unit HEAD
  assert_success
  assert_line unit/comms_lint.bats
  refute_line unit/fleet_dispatch/fleet_dispatch_candidates.bats
  refute_output --partial 'full:'
}
