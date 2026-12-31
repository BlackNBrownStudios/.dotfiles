#!/usr/bin/env bats
# build-run: one command through build_run (.local/lib/build-scope.sh), whose own cases are in
# install_rust_tools.bats. The build dir and the slice are fixtures; no user bus, so no real scope.
bats_require_minimum_version 1.5.0

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/slice'
  RUN="$BATS_TEST_DIRNAME/../../.local/bin/build-run"
  T="$BATS_TEST_TMPDIR"
  export HOME="$T" XDG_RUNTIME_DIR="$T" DOTFILES_AUTOPULL_BUILD_DIR="$T/build"
  slice_fixture "$T/cg" max 0
  unset CARGO_BUILD_JOBS # a Claude session sets it (ar-11107); here only build_run may
}

@test "it runs the command with a job cap and exits with its code" {
  run "$RUN" bash -c 'echo "jobs=$CARGO_BUILD_JOBS $1"; exit 7' _ 'a b'
  assert_failure 7
  assert_output --regexp '^jobs=[1-9][0-9]* a b$'
}

@test "a build waits while running builds hold every build job, then runs (ar-12259)" {
  command -v flock >/dev/null || skip 'no flock'
  hold_build "$T/build"
  sleep() { command sleep 0.1; } # the wait's poll, sped up: the held ticket goes at once
  export -f sleep
  mkfifo "$T/err"
  "$RUN" touch "$T/ran" 2>"$T/err" {HELD}>&- &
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
  printf '#!/bin/sh
echo "$0 $* nice=$(nice)"
' >"$T/bin/cargo"
  cp "$T/bin/cargo" "$T/bin/rustfmt"
  chmod +x "$T/bin/cargo" "$T/bin/rustfmt"
  PATH="$T/bin:$PATH" run --separate-stderr "$RUN" cargo fmt -- --check
  assert_success
  assert_output "$T/bin/cargo fmt -- --check nice=19"
  PATH="$T/bin:$PATH" run --separate-stderr "$RUN" cargo +nightly fmt
  assert_success
  assert_output "$T/bin/cargo +nightly fmt nice=19"
  PATH="$T/bin:$PATH" run --separate-stderr "$RUN" rustfmt --check a.rs
  assert_success
  assert_output "$T/bin/rustfmt --check a.rs nice=19"
  # Negative control: a cargo command that compiles takes its turn, so it waits for a job, and runs once one is free.
  sleep() { command sleep 0.1; }
  export -f sleep
  mkfifo "$T/err"
  PATH="$T/bin:$PATH" "$RUN" cargo check >"$T/out" 2>"$T/err" {HELD}>&- &
  read -r line <"$T/err"
  [[ "$line" == "waiting for a build job"* ]] || fail "$line"
  exec {HELD}>&-
  wait $!
  grep -q "cargo check nice=19" "$T/out" || fail "$(cat "$T/out")"
}

@test "a slice with no room for a test build past the limit runs nothing and says why (hc-2417)" {
  slice_fixture "$T/cg" 9216 8156
  sleep() { SECONDS=999999; } # the wait's clock moves, not the test's
  export -f sleep
  run "$RUN" touch "$T/ran"
  assert_failure 76
  assert_output --partial 'waiting for memory: a build needs 5002 MiB'
  assert_output --partial "build-run: the user slice had no room for a build, not run: touch $T/ran"
  [ ! -e "$T/ran" ]
}

@test "with no command it prints its usage" {
  run "$RUN"
  assert_failure 2
  assert_output 'usage: build-run <command> [args...]'
}
