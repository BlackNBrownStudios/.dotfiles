#!/usr/bin/env bats
# agentctl-inbox-triage pass_done: a --backlog pass whose lane (inbox-triage) is switched off made no
# call and reports no outcome. One reported BLOCKED under inbox-triage, whose last outcome intake-stuck
# reads, and tripped it while the sweep itself was fine (2026-12-07, ar-7203).

# stub NAME BODY: NAME on PATH runs BODY (agent-core here: the lane's runner-enabled answer)
stub() { rm -f "$SANDBOX/bin/$1"; printf '#!/usr/bin/env bash\n%s\n' "$2" > "$SANDBOX/bin/$1"; chmod +x "$SANDBOX/bin/$1"; }

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  sandbox_init basic
  agent_conf_seed
  source_untraced "$REPO_ROOT/.local/bin/agentctl-inbox-triage"
  LOG="$BATS_TEST_TMPDIR"
  say() { :; }
  proof_report() { printf '%s %s %s\n' "$1" "$2" "$3" >>"$LOG/proof"; }
  DRY=0
}

@test "a backlog pass refused because its lane is off reports no outcome (ar-7203)" {
  stub agent-core 'printf no'
  run pass_done "$EX_BUDGET" 0 'priority: tagged 0'
  assert_equal "$status" "$EX_BUDGET"
  [ ! -e "$LOG/proof" ] || fail "reported: $(cat "$LOG/proof")"
}

@test "a backlog pass stopped at its budget with its lane on still reports BLOCKED (negative control)" {
  stub agent-core 'printf yes'
  run pass_done "$EX_BUDGET" 0 'priority: tagged 0'
  assert_equal "$status" "$EX_BUDGET"
  assert_equal "$(cat "$LOG/proof")" "$NAME BLOCKED budget: priority: tagged 0"
}

@test "a pass that tagged rows reports WORKED" {
  pass_done 0 3 'priority: tagged 3'
  assert_equal "$(cat "$LOG/proof")" "$NAME WORKED priority: tagged 3"
}

@test "rows done before the lane was switched off mid-pass still report WORKED" {
  stub agent-core 'printf no'
  run pass_done "$EX_BUDGET" 40 'priority: tagged 40'
  assert_equal "$status" "$EX_BUDGET"
  assert_equal "$(cat "$LOG/proof")" "$NAME WORKED priority: tagged 40"
}
