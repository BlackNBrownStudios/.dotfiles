#!/usr/bin/env bats
# scratch.sh: a fleet tool's one scratch dir per process, removed however it ends (tests/lint.sh rule 10).

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  REPO_ROOT="$(cd "${BATS_TEST_DIRNAME}/../.." && pwd)"
  LIB="$REPO_ROOT/.local/lib/scratch.sh"
  export TMPDIR="$BATS_TEST_TMPDIR"
}

@test "a TERM removes the scratch dir and its temps, and the EXIT trap set before it still runs" {
  run bash -c '. "$1"; trap "echo first" EXIT; scratch_open t || exit 9; f=$(scratch_mktemp); d=$(scratch_mktemp -d)
    case "$f $d" in "$SCRATCH"/*" $SCRATCH"/*) ;; *) exit 8 ;; esac
    echo "$SCRATCH"; kill -TERM $$' _ "$LIB"
  assert_equal "$status" 143
  assert_line first
  assert_equal "${#lines[@]}" 2
  [ ! -e "${lines[0]}" ]
}

@test "exit_trap_add in a subshell keeps no parent trap, so the parent's scratch dir outlives the subshell" {
  run bash -c '. "$1"; scratch_open t || exit 9; x=$(exit_trap_add "echo sub"; echo in); echo "$x"
    [ -d "$SCRATCH" ] && echo kept; echo "$SCRATCH"' _ "$LIB"
  assert_success
  assert_line kept
  [ ! -e "${lines[-1]}" ]
}

@test "with no SCRATCH scratch_mktemp fails and leaves no bare temp in TMPDIR (ar-10220)" {
  . "$LIB"
  unset SCRATCH
  export TMPDIR="$BATS_TEST_TMPDIR/tmp"
  mkdir -p "$TMPDIR"
  run scratch_mktemp
  assert_failure
  assert_output --partial "no SCRATCH"
  run scratch_mktemp -d
  assert_failure
  run find "$TMPDIR" -mindepth 1
  assert_output ''
}
