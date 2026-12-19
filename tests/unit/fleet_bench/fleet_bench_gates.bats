#!/usr/bin/env bats
# fleet-bench gates: the verb hands its arguments to `gate-guard report`, which reads the merged PRs
# (tests/integ/gate_guard.bats holds the report's own cases), and rules --new still answers from the
# sourced gates.sh it moved to.

setup() {
  load '../../vendor/bats-support/load'
  load '../../vendor/bats-assert/load'
  load '../../helpers/sandbox'
  sandbox_init basic
  SUBJECT="$REPO_ROOT/.local/bin/fleet-bench"
  printf '#!/usr/bin/env bash\necho "$*" > "%s/gates-args"\necho the-report\n' "$SANDBOX" > "$SANDBOX/bin/gate-stub"
  chmod +x "$SANDBOX/bin/gate-stub"
}

@test "gates passes its arguments to gate-guard report and prints what it prints" {
  BENCH_GATES_CMD=gate-stub run "$SUBJECT" gates --days 3 --line
  assert_success
  assert_output 'the-report'
  assert_equal "$(cat "$SANDBOX/gates-args")" "report --days 3 --line"
}

@test "gates with no override runs gate-guard: no other seam takes its default (ar-10528)" {
  cp "$SANDBOX/bin/gate-stub" "$SANDBOX/bin/gate-guard"
  run env -u BENCH_GATES_CMD "$SUBJECT" gates --days 3
  assert_success
  assert_output 'the-report'
  assert_equal "$(cat "$SANDBOX/gates-args")" "report --days 3"
}

@test "gates fails like gate-guard when its reader fails" {
  BENCH_GATES_CMD=false run "$SUBJECT" gates
  assert_failure
}

@test "rules --new still reads the register, from gates.sh" {
  printf '%s\n' '{"id":"g1","added":"2026-11-30","asked_by":"agent:#12 x","rule":"a gate"}' > "$SANDBOX/register.jsonl"
  RULES_REGISTER="$SANDBOX/register.jsonl" run "$SUBJECT" rules --new --since 2026-11-30 --until 2026-11-30
  assert_success
  assert_output --partial 'g1'
}
