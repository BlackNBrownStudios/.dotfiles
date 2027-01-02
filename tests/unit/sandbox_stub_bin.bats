#!/usr/bin/env bats
# The sandbox's stub writer (tests/helpers/sandbox.bash): stub_bin, and the one chmod of a stubs_open batch.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  sandbox_init basic
}

@test "every shared stub the sandbox copies is executable in the checkout, so the copy needs no chmod" {
  local f
  for f in "$REPO_ROOT"/tests/helpers/stubs/*; do [ -x "$f" ] || fail "$f is not executable: git update-index --chmod=+x"; done
}

@test "stub_bin replaces a link and never writes through it" {
  echo original > "$SANDBOX/real"
  ln -s "$SANDBOX/real" "$SANDBOX/bin/tool"
  stub_bin tool 'echo stubbed'
  run tool
  assert_output stubbed
  assert_equal "$(cat "$SANDBOX/real")" original
}

@test "a batch's stubs run after stubs_close, and a later stub_bin runs at once" {
  stubs_open
  stub_bin one 'echo 1'
  stub_bin two 'echo 2'
  [ ! -x "$SANDBOX/bin/one" ]
  stubs_close
  run one; assert_output 1
  run two; assert_output 2
  stub_bin three 'echo 3'
  run three; assert_output 3
}

@test "the settings front is a launcher in the sandbox, so restubbing it never writes through to the binary" {
  [ -x "$REPO_ROOT/.local/src/target/release/settings" ] || skip "settings is not built here"
  sandbox_stubs
  local front="$SANDBOX/src/target/release/settings" before
  before=$(cksum < "$front")
  stub_bin settings 'echo stubbed'
  run settings
  assert_output stubbed
  assert_equal "$(cksum < "$front")" "$before"
}
