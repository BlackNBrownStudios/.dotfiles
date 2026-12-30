#!/usr/bin/env bats
# build-run: one command through build_run (.local/lib/build-scope.sh), whose own cases are in
# install_rust_tools.bats. The slot and the slice are fixtures; no user bus, so no real scope.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/slice'
  RUN="$BATS_TEST_DIRNAME/../../.local/bin/build-run"
  T="$BATS_TEST_TMPDIR"
  export HOME="$T" XDG_RUNTIME_DIR="$T" DOTFILES_AUTOPULL_BUILD_DIR="$T/build"
  slice_fixture "$T/cg" max 0
  SLOT="$T/build/build.lock"
  unset CARGO_BUILD_JOBS # a Claude session sets it (ar-11107); here only build_run may
}

@test "it runs the command with a job cap and exits with its code" {
  run "$RUN" bash -c 'echo "jobs=$CARGO_BUILD_JOBS $1"; exit 7' _ 'a b'
  assert_failure 7
  assert_output --regexp '^jobs=[1-9][0-9]* a b$'
}

@test "a second build waits for the first one's slot, then runs" {
  mkdir -p "${SLOT%/*}"
  exec 8>"$SLOT"
  flock 8
  mkfifo "$T/err"
  "$RUN" touch "$T/ran" 2>"$T/err" 8>&- &
  read -r line <"$T/err"
  [[ "$line" == "waiting for the host's build slot"* ]] || fail "$line"
  [ ! -e "$T/ran" ] || fail 'it ran beside the build that holds the slot'
  exec 8>&-
  wait $!
  [ -e "$T/ran" ]
}

# hold_slot0 <res line|''>: this test holds slot 0, its build on record as <res line> (none: a build that says nothing).
hold_slot0() {
  mkdir -p "${SLOT%/*}" "$T/bin" "$T/dropins"
  printf '#!/bin/sh\necho 64\n' >"$T/bin/nproc" && chmod +x "$T/bin/nproc"
  export PATH="$T/bin:$PATH" FLEET_CAP_DROPIN_DIR="$T/dropins"
  [ -z "$1" ] || echo "$1" >"$SLOT.res"
  exec 8>"$SLOT"
  flock 8
}

@test "a build takes an extra slot beside one whose reservation leaves room and idle CPUs, and puts its own on record (ar-12288)" {
  slice_fixture "$T/cg" 65536 2000
  hold_slot0 "1000 1 $$"
  # mechanism: a guard, so a build_slot with no extra slot fails here instead of waiting on the held one for ever
  run timeout 60 "$RUN" bash -c 'cat "$1"' _ "$SLOT.1.res" 8>&-
  exec 8>&-
  assert_success
  assert_output --regexp '^[0-9]+ [1-9][0-9]* [0-9]+$'
}

@test "no extra slot while the build in slot 0 holds the room, or says nothing of what it holds (ar-12288)" {
  slice_fixture "$T/cg" 65536 2000
  hold_slot0 "55000 1 $$"
  run "$BATS_TEST_DIRNAME/../../.local/bin/build-scope" 1 '' touch "$T/ran" 8>&-
  assert_failure 75
  assert_output --partial 'another build held the build slot'
  rm "$SLOT.res"
  run "$BATS_TEST_DIRNAME/../../.local/bin/build-scope" 1 '' touch "$T/ran" 8>&-
  exec 8>&-
  assert_failure 75
  [ ! -e "$T/ran" ]
}

@test "cargo fmt runs at once, outside the slots (ar-12288)" {
  hold_slot0 ''
  printf '#!/bin/sh\necho "cargo $*"\n' >"$T/bin/cargo" && chmod +x "$T/bin/cargo"
  run timeout 60 "$RUN" cargo fmt --check 8>&- # mechanism: a guard, as above
  exec 8>&-
  assert_success
  assert_output 'cargo fmt --check'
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
