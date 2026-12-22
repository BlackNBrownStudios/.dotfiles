#!/usr/bin/env bats
# .github/workflows/tests.yml's rust job runner: the &pool choice with LINUX_RUNNER_RUST, its 4-core set (ar-9048).

bats_require_minimum_version 1.5.0

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/ci_runs_on'
  WF="$BATS_TEST_DIRNAME/../../.github/workflows/tests.yml"
}

@test "the rust job runs on the 4-core set: the &pool choice, fork rule included, with LINUX_RUNNER_RUST (ar-9048)" {
  local rust
  rust=$(rust_runner "$WF")
  [[ "$rust" == *"vars.LINUX_RUNNER_LIGHT && vars.LINUX_RUNNER_RUST && "* ]] || fail "no rust choice derived from the &pool anchor: $rust"
  # A hosted rust job (the pool or the set off) gets no job container: it cannot reach the registry.
  grep -qxF "      full-image: \${{ vars.LINUX_RUNNER_LIGHT != '' && vars.LINUX_RUNNER_RUST != '' && steps.full.outputs.ref || '' }}" "$WF" || fail "full-image is not empty for a hosted rust job"
  # rust-pod is set exactly when full-image is, so a --failed rerun cannot split the runner from the image.
  grep -qxF "      rust-pod: \${{ vars.LINUX_RUNNER_LIGHT != '' && steps.full.outputs.ref != '' && vars.LINUX_RUNNER_RUST || '' }}" "$WF" || fail "rust-pod does not follow full-image"
  run runs_on "$WF"
  assert_line "rust $rust"
  # Negative controls: the rust job back on the 1-core pool is not on the set, and a copy whose fork
  # test drifted is named off the pool.
  sed '/^  rust:$/,/^  [a-z]/ s/^    runs-on: .*LINUX_RUNNER_RUST.*$/    runs-on: *pool/' "$WF" >"$BATS_TEST_TMPDIR/back.yml"
  run runs_on "$BATS_TEST_TMPDIR/back.yml"
  assert_line 'rust *pool'
  refute_line "rust $rust"
  sed '/^  rust:$/,/^  [a-z]/ s/head.repo.full_name == github.repository/head.repo.fork == false/' "$WF" >"$BATS_TEST_TMPDIR/drift.yml"
  run off_pool "$BATS_TEST_TMPDIR/drift.yml"
  assert_output 'rust'
}
