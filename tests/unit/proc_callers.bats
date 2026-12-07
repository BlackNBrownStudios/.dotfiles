#!/usr/bin/env bats
# proc-callers: each run of a matching command is one row, attributed to its caller, however many
# subshells the run forks (the ar-7869 live check counts `agent-queue list` this way).

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  PC="$BATS_TEST_DIRNAME/../../.local/bin/proc-callers"
  D="$BATS_TEST_TMPDIR"
  mkfifo "$D/up" "$D/hold"
  # run.sh forks a subshell that keeps run.sh's command line, says so on the fifo once it exists, and
  # blocks on a builtin read, so every process the test starts names a script under $D and teardown ends it.
  printf '%s\n' '#!/usr/bin/env bash' '( echo up > "$UP"; read -r -t 30 <> "${UP%/*}/hold"; : ) &' 'wait' > "$D/run.sh"
  printf '%s\n' '#!/usr/bin/env bash' 'bash "${0%/*}/run.sh" list &' 'bash "${0%/*}/run.sh" list &' 'wait' > "$D/caller.sh"
}

teardown() {
  pkill -f "$D/(run|caller)\.sh" 2>/dev/null || true
}

# start_runs: start caller.sh (two runs of run.sh) and return once both subshells are up.
start_runs() {
  local up # not fd 3, which is bats' own TAP channel
  exec {up}<>"$D/up"
  UP="$D/up" bash "$D/caller.sh" &
  read -r -t 10 -u "$up"
  read -r -t 10 -u "$up"
}

@test "a run and its subshells are one row each, attributed to the caller" {
  start_runs
  run "$PC" --secs 0 'run\.sh list'
  assert_success
  assert_line --partial "total 2 in 0s"
  assert_line --regexp $'^2\tbash caller\\.sh$'
  [ "$(grep -c $'\tbash run\\.sh list\t<- [0-9]*:bash caller\\.sh' <<<"$output")" -eq 2 ]
}

@test "a pattern only the sampler's own command line matches: no rows, total 0" {
  run "$PC" --secs 0 "pc-self-$$-$RANDOM"
  assert_success
  assert_line "total 0 in 0s"
  refute_output --partial $'\t'
}

@test "a wrapper shell whose command line holds the pattern is the sampler's own, not a run" {
  local pat="pc-wrap-$$-$RANDOM"
  # the trailing `:` keeps bash from exec'ing the sampler, so the wrapper stays its parent
  run bash -c "$(printf '%q --secs 0 %q; :' "$PC" "$pat")"
  assert_success
  assert_line "total 0 in 0s"
}

@test "a caller whose command line mentions the pattern is not one run with everything under it" {
  local up
  exec {up}<>"$D/up"
  # the -c text holds "run.sh list", so the caller matches too and is a row of its own; each run.sh under it is still a row
  UP="$D/up" bash -c 'bash "$1/run.sh" list & bash "$1/run.sh" list & wait # run.sh list' _ "$D" &
  read -r -t 10 -u "$up"
  read -r -t 10 -u "$up"
  run "$PC" --secs 0 'run\.sh list'
  assert_success
  [ "$(grep -c $'\tbash run\\.sh list\t<- [0-9]*:bash -c bash' <<<"$output")" -eq 2 ]
}
