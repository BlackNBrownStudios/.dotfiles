#!/usr/bin/env bats
# .github/workflows/tests.yml's rust job runner: its 4-core set (LINUX_RUNNER_RUST), else GitHub-hosted (ar-9048).

bats_require_minimum_version 1.5.0

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/ci_runs_on'
  WF="$BATS_TEST_DIRNAME/../../.github/workflows/tests.yml"
}

@test "the rust job runs on the 4-core set, else hosted and never on the 1-core pool (ar-9048, ar-11381)" {
  # A hosted rust job (the pool or the set off) gets no job container: it cannot reach the registry.
  grep -qxF "      full-image: \${{ vars.LINUX_RUNNER_LIGHT != '' && vars.LINUX_RUNNER_RUST != '' && steps.full.outputs.ref || '' }}" "$WF" || fail "full-image is not empty for a hosted rust job"
  # rust-pod is set exactly when full-image is, so a --failed rerun cannot split the runner from the image.
  grep -qxF "      rust-pod: \${{ vars.LINUX_RUNNER_LIGHT != '' && steps.full.outputs.ref != '' && vars.LINUX_RUNNER_RUST || '' }}" "$WF" || fail "rust-pod does not follow full-image"
  run runs_on "$WF"
  assert_line "rust $RUST_RUNNER"
  run off_pool "$WF"
  assert_output ''
  # The lint part is hosted, so it has no job container and loads the image itself.
  run grep -cxF "      image: \${{ matrix.part != 'lint' && needs.image.outputs.full-image || '' }}" "$WF"
  assert_output 1
  run grep -cxF "      - if: matrix.part == 'lint' || needs.image.outputs.full-image == ''" "$WF"
  assert_output 1
  # Negative control: the lint part back on the set is not the runner this file pins.
  sed "s/fromJSON(matrix.part != 'lint' && needs.image/fromJSON(needs.image/" "$WF" >"$BATS_TEST_TMPDIR/lintpod.yml"
  run off_pool "$BATS_TEST_TMPDIR/lintpod.yml"
  assert_line 'rust'
  # Negative controls: the rust job back on the 1-core pool is not on the set, and one that falls back
  # to the pool with no image in the registry is named.
  sed '/^  rust:$/,/^  [a-z]/ s/^    runs-on: .*rust-pod.*$/    runs-on: *pool/' "$WF" >"$BATS_TEST_TMPDIR/back.yml"
  run runs_on "$BATS_TEST_TMPDIR/back.yml"
  assert_line 'rust *pool'
  refute_line "rust $RUST_RUNNER"
  sed '/^  rust:$/,/^  [a-z]/ s/outputs.rust-pod || /&vars.LINUX_RUNNER_LIGHT || /' "$WF" >"$BATS_TEST_TMPDIR/pool.yml"
  run off_pool "$BATS_TEST_TMPDIR/pool.yml"
  assert_line 'rust'
}
