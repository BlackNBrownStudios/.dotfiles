#!/usr/bin/env bats
# `agent-core build run`: one command from the shell through its turn, whose queue cases are in
# .local/src/fleet/src/build/tests.rs. The build dir and the slice are fixtures; no user bus, so no real scope.
bats_require_minimum_version 1.5.0

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/slice'
  CORE="$BATS_TEST_DIRNAME/../../.local/bin/agent-core"
  T="$BATS_TEST_TMPDIR"
  export HOME="$T" XDG_RUNTIME_DIR="$T" DOTFILES_AUTOPULL_BUILD_DIR="$T/build"
  slice_fixture "$T/cg" max 0
  unset CARGO_BUILD_JOBS # a Claude session sets it (ar-11107); here only the build's turn may
}

@test "it runs the command with a job cap and exits with its code" {
  run "$CORE" build run -- bash -c 'echo "jobs=$CARGO_BUILD_JOBS $1"; exit 7' _ 'a b'
  assert_failure 7
  assert_output --regexp '^jobs=[1-9][0-9]* a b$'
}

@test "a build waits while running builds hold every build job, then runs at its next poll (ar-12259)" {
  command -v flock >/dev/null || skip 'no flock'
  hold_build "$T/build"
  mkfifo "$T/err"
  "$CORE" build run -- touch "$T/ran" 2>"$T/err" {HELD}>&- &
  read -r line <"$T/err"
  [[ "$line" == "waiting for a build job: 1 running builds hold the host's "*" build jobs" ]] || fail "$line"
  [ ! -e "$T/ran" ] || fail 'it ran beside builds that hold every job'
  exec {HELD}>&-
  wait $!
  [ -e "$T/ran" ]
}

@test "cargo fmt and rustfmt compile nothing, so they run at once beside builds that hold every job (ar-12259)" {
  command -v flock >/dev/null || skip 'no flock'
  hold_build "$T/build"
  mkdir "$T/bin"
  printf '#!/bin/sh\necho "$0 $* nice=$(nice)"\n' >"$T/bin/cargo"
  cp "$T/bin/cargo" "$T/bin/rustfmt"
  chmod +x "$T/bin/cargo" "$T/bin/rustfmt"
  PATH="$T/bin:$PATH" run --separate-stderr "$CORE" build run -- cargo fmt -- --check
  assert_success
  assert_output "$T/bin/cargo fmt -- --check nice=19"
  PATH="$T/bin:$PATH" run --separate-stderr "$CORE" build run -- cargo +nightly fmt
  assert_success
  assert_output "$T/bin/cargo +nightly fmt nice=19"
  PATH="$T/bin:$PATH" run --separate-stderr "$CORE" build run -- rustfmt --check a.rs
  assert_success
  assert_output "$T/bin/rustfmt --check a.rs nice=19"
  # Negative control: a cargo command that compiles takes its turn, so with no wait it is refused beside them.
  PATH="$T/bin:$PATH" run --separate-stderr "$CORE" build run --wait 0 -- cargo check
  assert_failure 75
  assert_output ''
  exec {HELD}>&-
}

@test "a slice with no room for a test build past the wait runs nothing and says why (hc-2417)" {
  slice_fixture "$T/cg" 9216 8156
  run "$CORE" build run --wait 0 -- touch "$T/ran"
  assert_failure 76
  assert_output --partial 'waiting for memory: a build needs 5002 MiB'
  assert_output --partial "agent-core build: the user slice had no room for a build, not run: touch $T/ran"
  [ ! -e "$T/ran" ]
  # Negative control: a light step fits the same room.
  run "$CORE" build run --wait 0 --need light -- touch "$T/ran"
  assert_success
  [ -e "$T/ran" ]
}

@test "a call with no command is a usage error" {
  run "$CORE" build run
  assert_failure 64
  assert_output --partial 'agent-core: build: run [OPTS] -- CMD...'
}
