#!/usr/bin/env bats
# prof (fleet-sessions lib/core.sh): each collect step runs through it. Off (no FLEET_SESSIONS_PROFILE) it
# runs the step's command alone, its output and exit kept; on, it also appends "<step> TAB <wall ms> TAB
# <cpu ms>" to that file and leaves no scratch behind (ar-7540).

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  REPO_ROOT="$(cd "${BATS_TEST_DIRNAME}/../.." && pwd)"
  # shellcheck source=../../.local/src/fleet-sessions/lib/core.sh
  . "$REPO_ROOT/.local/src/fleet-sessions/lib/core.sh"
  export CACHE="$BATS_TEST_TMPDIR/cache"
  mkdir -p "$CACHE"
  unset FLEET_SESSIONS_PROFILE
}

@test "prof off: runs the command without the step name, keeping its output and exit" {
  run prof sources echo hi
  assert_success
  assert_output hi
  run prof fields sh -c 'exit 3'
  assert_failure 3
  [ -z "$(ls -A "$CACHE")" ]
}

@test "prof on: one line per step with whole ms, the exit kept, no scratch left in CACHE" {
  export FLEET_SESSIONS_PROFILE="$BATS_TEST_TMPDIR/prof.tsv"
  run prof git sh -c 'echo out; exit 4'
  assert_failure 4
  assert_output out
  prof plan true
  run cat "$FLEET_SESSIONS_PROFILE"
  assert_line --regexp $'^git\t[0-9]+\t[0-9]+$'
  assert_line --regexp $'^plan\t[0-9]+\t[0-9]+$'
  [ "${#lines[@]}" -eq 2 ]
  [ -z "$(ls -A "$CACHE")" ]
}
