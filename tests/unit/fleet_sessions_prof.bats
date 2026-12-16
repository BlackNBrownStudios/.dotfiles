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

@test "prof counts a reaped child's CPU, read from /proc with no fork of its own" {
  export FLEET_SESSIONS_PROFILE="$BATS_TEST_TMPDIR/prof.tsv"
  prof busy bash -c 'i=0; while [ $i -lt 300000 ]; do i=$((i + 1)); done'
  run cut -f3 "$FLEET_SESSIONS_PROFILE"
  [ "$output" -ge 10 ]
}

@test "prof_summary: the tick's totals, then each step past the offset in the order it first ended, xN for a repeated step (ar-8456)" {
  local f="$BATS_TEST_TMPDIR/prof.tsv"
  printf 'old\t9000\t9000\n' > "$f"
  local off; off=$(stat -c %s "$f")
  printf 'sources\t7100\t7000\ngit\t400\t300\nremote@razer-laptop\t5200\t100\ngit\t600\t500\nrows\t30100\t70200\n' >> "$f"
  run prof_summary "$f" "$off" 38200 79100 took
  assert_success
  assert_output 'fleet-sessions: tick took 38.2s wall 79.1s cpu; per step, wall/cpu s: sources 7.1/7.0 gitx2 1.0/0.8 remote@razer-laptop 5.2/0.1 rows 30.1/70.2'
}
