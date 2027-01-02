#!/usr/bin/env bats
# tests/mutants.sh report: the nightly break-the-code run goes red only when a function had every
# viable break missed, lists a single miss without going red, and judges a function across the
# shards its breaks were spread over (round-robin puts one function's breaks on several jobs).

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  MUT="$BATS_TEST_DIRNAME/../mutants.sh"
}

# outcomes <dir> <fn:line:summary>...: a cargo-mutants outcomes.json under <dir>/fleet/mutants.out,
# with its baseline, one mutant per argument in fleet/src/a.rs.
outcomes() {
  local dir=$1
  shift
  mkdir -p "$dir/fleet/mutants.out"
  printf '%s\n' "$@" | jq -Rn '{outcomes: ([{scenario: "Baseline", summary: "Success"}] + [inputs | split(":") | {
      scenario: {Mutant: {name: "m", package: "fleet", file: "fleet/src/a.rs",
        function: {function_name: .[0], return_type: "-> bool", span: {start: {line: (.[1] | tonumber), column: 1}}},
        span: {start: {line: (.[1] | tonumber), column: 5}}, replacement: "true", genre: "FnValue"}},
      summary: .[2]}])}' >"$dir/fleet/mutants.out/outcomes.json"
}

@test "a function with every viable break missed is red and named first; one with some caught is listed" {
  outcomes "$BATS_TEST_TMPDIR/r" blind:10:MissedMutant blind:10:MissedMutant blind:10:Unviable \
    some:20:CaughtMutant some:20:MissedMutant tight:30:CaughtMutant tight:30:Timeout
  run "$MUT" report "$BATS_TEST_TMPDIR/r"
  assert_failure 1
  assert_line '1 function(s) with no break noticed (red), 1 with some:'
  assert_line --partial '| **fleet/src/a.rs:10 blind** | 2 of 2 |'
  assert_line --partial '| fleet/src/a.rs:20 some | 1 of 2 |'
  refute_output --partial 'tight'
  [[ "$output" == *"**fleet/src/a.rs:10 blind**"*"fleet/src/a.rs:20 some"* ]] || fail "want the red function first: $output"
}

@test "negative control: the same run without the blind function lists its single miss and passes" {
  outcomes "$BATS_TEST_TMPDIR/r" some:20:CaughtMutant some:20:MissedMutant tight:30:CaughtMutant
  run "$MUT" report "$BATS_TEST_TMPDIR/r"
  assert_success
  assert_line '0 function(s) with no break noticed (red), 1 with some:'
  assert_line --partial '| fleet/src/a.rs:20 some | 1 of 2 |'
}

@test "a function is judged across shards: its miss on one job and catch on another is not red" {
  outcomes "$BATS_TEST_TMPDIR/s0" spread:40:MissedMutant
  outcomes "$BATS_TEST_TMPDIR/s1" spread:40:CaughtMutant
  run "$MUT" report "$BATS_TEST_TMPDIR/s0" "$BATS_TEST_TMPDIR/s1"
  assert_success
  assert_line --partial '2 breaks over 2 run(s): 1 caught, 1 missed'
  assert_line --partial '| fleet/src/a.rs:40 spread | 1 of 2 |'
}

@test "every break caught, a function with only unviable breaks, and no run at all all pass" {
  outcomes "$BATS_TEST_TMPDIR/r" ok:10:CaughtMutant odd:20:Unviable
  run "$MUT" report "$BATS_TEST_TMPDIR/r"
  assert_success
  assert_line 'No break went unnoticed.'
  mkdir -p "$BATS_TEST_TMPDIR/empty"
  run "$MUT" report "$BATS_TEST_TMPDIR/empty"
  assert_success
  assert_output --partial 'No mutants ran'
}

@test "report reads a directory relative to the caller and refuses one that is not there" {
  outcomes "$BATS_TEST_TMPDIR/r" blind:10:MissedMutant
  cd "$BATS_TEST_TMPDIR"
  run "$MUT" report r
  assert_failure 1
  assert_line --partial '**fleet/src/a.rs:10 blind**'
  run "$MUT" report gone
  assert_failure 2
  assert_output --partial "no such directory 'gone'"
}

@test "a sampled run lists a function whose tried breaks were all missed and passes: an untried one may be caught" {
  outcomes "$BATS_TEST_TMPDIR/r" blind:10:MissedMutant some:20:CaughtMutant some:20:MissedMutant
  run "$MUT" report --sampled "$BATS_TEST_TMPDIR/r"
  assert_success
  assert_line '1 function(s) with no break noticed of those tried (a sample, so not red), 1 with some:'
  assert_line --partial '| **fleet/src/a.rs:10 blind** | 1 of 1 |'
}

@test "the catch rate is listed per area, most missed first, and the areas add up to the run" {
  outcomes "$BATS_TEST_TMPDIR/r" a:10:CaughtMutant a:10:MissedMutant a:10:Timeout a:10:Unviable
  local f="$BATS_TEST_TMPDIR/r/fleet/mutants.out/outcomes.json"
  # The same four breaks again in a fleet module directory, all missed, and in another crate.
  jq '.outcomes += [.outcomes[1:][] | .scenario.Mutant.file = "fleet/src/dispatch/b.rs" | .summary = "MissedMutant"]
      + [.outcomes[1] | .scenario.Mutant += {package: "hub-core", file: "hub-core/src/c.rs"}]' "$f" >"$f.new"
  mv "$f.new" "$f"
  run "$MUT" report --sampled "$BATS_TEST_TMPDIR/r"
  assert_success
  assert_line '| fleet/dispatch | 0 of 4 | 0% |'
  assert_line '| fleet/a | 2 of 3 | 66% |'
  assert_line '| hub-core | 1 of 1 | 100% |'
  [[ "$output" == *"fleet/dispatch |"*"fleet/a |"*"hub-core |"* ]] || fail "want the most missed first: $output"
  assert_line --partial '9 breaks over 1 run(s): 2 caught, 5 missed, 1 timed out (counted caught), 1 did not build.'
}
