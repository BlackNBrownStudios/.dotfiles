#!/usr/bin/env bats
# .github/workflows/tests.yml's shared cargo cache: every job that restores it uses the one key the
# rust job saves, and no --release build restores it, since it holds debug-profile artifacts (ar-9862).
# The cargo-cache action's registry inputs: unit/ci_gate.bats.

bats_require_minimum_version 1.5.0

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  WF="$BATS_TEST_DIRNAME/../../.github/workflows/tests.yml"
}

# cargo_keys <wf>: the cargo cache key every job restores, one a line
cargo_keys() { grep -E '^ +key: cargo-target-' "$1"; }

@test "the rust and notes jobs restore the same cargo cache key" {
  run cargo_keys "$WF"
  assert_success
  [ "$(wc -l <<<"$output")" -eq 2 ] || fail "want the rust and notes restores: $output"
  [ "$(sort -u <<<"$output" | wc -l)" -eq 1 ] || fail "the cargo cache keys differ: $output"
  # Negative control: a notes key that drifted is named.
  sed '/^  notes:$/,$ s/cargo-target-\${{ runner.os }}/cargo-target-x-${{ runner.os }}/' "$WF" >"$BATS_TEST_TMPDIR/drift.yml"
  run cargo_keys "$BATS_TEST_TMPDIR/drift.yml"
  [ "$(sort -u <<<"$output" | wc -l)" -gt 1 ]
}

# release_cached <wf>: each job that restores the cargo cache and also builds --release, one a line
release_cached() {
  awk '/^  [a-z][a-z-]*:$/ { if (c && r) print job; job = $1; c = r = 0 }
    /^ +key: cargo-target-/ { c = 1 } /cargo build --release/ { r = 1 }
    END { if (c && r) print job }' "$1"
}

@test "no job restores the debug cargo cache for a --release build" {
  # The rust job saves debug-profile artifacts, so a --release build behind its restore compiled
  # every crate anyway: queue-bin paid 34 s a run for it on the critical chain (ar-9862).
  run release_cached "$WF"
  assert_success
  assert_output ''
  # Negative control: a release build added to the notes job is named.
  sed 's/run: tests\/docker.sh --run cargo build --locked --manifest-path .local\/src\/notes-cli/run: tests\/docker.sh --run cargo build --release --locked --manifest-path .local\/src\/notes-cli/' "$WF" >"$BATS_TEST_TMPDIR/rel.yml"
  run release_cached "$BATS_TEST_TMPDIR/rel.yml"
  assert_output 'notes:'
}
