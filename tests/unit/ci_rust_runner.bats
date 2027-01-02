#!/usr/bin/env bats
# .github/workflows/tests.yml's rust job runner: GitHub-hosted in every part (ar-10888).

bats_require_minimum_version 1.5.0

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/ci_runs_on'
  WF="$BATS_TEST_DIRNAME/../../.github/workflows/tests.yml"
}

# On the home set the tests part ran up to 19 min on a host with a stalled disk, and the PR gate passed its budget.
@test "every part of the rust job runs GitHub-hosted, never on a home runner (ar-10888)" {
  run runs_on "$WF"
  assert_success
  assert_line 'rust ubuntu-24.04'
  run off_pool "$WF"
  assert_output ''
  # Negative control: one part back on a home set by an image job output is named.
  sed "/^  rust:\$/,/^  [a-z]/ s/^    runs-on: .*/    runs-on: \${{ fromJSON(matrix.part == 'tests' \&\& needs.image.outputs.rust-pod || '\"ubuntu-24.04\"') }}/" "$WF" >"$BATS_TEST_TMPDIR/set.yml"
  run off_pool "$BATS_TEST_TMPDIR/set.yml"
  assert_output 'rust'
}
