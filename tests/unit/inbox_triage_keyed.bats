#!/usr/bin/env bats
# agentctl-inbox-triage pass: a fleet-bench keyed red line (#from/fleet-bench, its title a BOARD_KEY_ERE
# key) takes the typed path and is filed as written, never retitled by the router, so triage_retire
# can close its row by that key once the red clears (ar-8344: `check(alert): CertExpiringSoon ...`
# became `check(security): ...` and stayed open after its alert cleared). A session's own line still
# goes to the router. Sourced with notes, the board and the router stubbed, as inbox_triage_rowref.bats.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  sandbox_init basic
  agent_conf_seed
  # shellcheck source=/dev/null
  . "$REPO_ROOT/.local/bin/agentctl-inbox-triage"
  LOG="$BATS_TEST_TMPDIR"
  : >"$LOG/typed"; : >"$LOG/routed"
  say() { :; }
  note() { :; }
  split_waiting() { :; }
  budget_batch() { echo 40; }
  read_board() { BOARD='{"projects":[{"project":"scratch","inbox":4}],"rows":[]}'; }
  notes() { [ "$1 $2" = "outbox list" ] && echo '[]'; return 0; }
  file_typed() { printf '%s\n' "$3" >>"$LOG/typed"; }
  route() { jq -r '.[] | .text' <<<"$1" >>"$LOG/routed"; }
  project_inbox() {
    jq -cn '[
      {from: "scratch", raw: "- [ ] #agent #from/fleet-bench check(alert): CertExpiringSoon https_//1.1.1.1 firing #size/s #high", text: "#agent #from/fleet-bench check(alert): CertExpiringSoon https_//1.1.1.1 firing #size/s #high", details: [], typed: true},
      {from: "scratch", raw: "- [ ] #agent #from/fleet-bench check(watch): triage-coverage tripped since 2026-12-07 #normal", text: "#agent #from/fleet-bench check(watch): triage-coverage tripped since 2026-12-07 #normal", details: [], typed: true},
      {from: "scratch", raw: "- [ ] #agent #from/ar-1 fix(ci): the check(alert): a b firing words #high", text: "#agent #from/ar-1 fix(ci): the check(alert): a b firing words #high", details: [], typed: true},
      {from: "scratch", raw: "- [ ] #agent #from/ar-2 check(security): CertExpiringSoon https_//1.1.1.1 firing #high", text: "#agent #from/ar-2 check(security): CertExpiringSoon https_//1.1.1.1 firing #high", details: [], typed: true}
    ]'
  }
}

@test "a keyed red line is filed as written by the typed path, and never reaches the router" {
  run pass
  assert_success
  run cat "$LOG/typed"
  assert_output $'#agent #from/fleet-bench check(alert): CertExpiringSoon https_//1.1.1.1 firing #size/s #high\n#agent #from/fleet-bench check(watch): triage-coverage tripped since 2026-12-07 #normal'
  run cat "$LOG/routed"
  refute_output --partial 'check(alert): CertExpiringSoon'
  refute_output --partial 'check(watch): triage-coverage'
}

@test "a session line whose title is no key still goes to the router, a key word inside it included" {
  run pass
  assert_success
  run cat "$LOG/routed"
  assert_output $'#agent #from/ar-1 fix(ci): the check(alert): a b firing words #high\n#agent #from/ar-2 check(security): CertExpiringSoon https_//1.1.1.1 firing #high'
}

@test "the typed path files a writer's keyed line on the agent lane with no want, and a person's typed line as their want" {
  unset -f file_typed
  . "$REPO_ROOT/.local/src/inbox-triage/lib/intake.sh"
  DRY=0
  file_line() { shift 3; printf '%s\n' "$*" >>"$LOG/filed"; }
  file_typed scratch '- [ ] #agent #from/fleet-bench check(alert): X y firing' '#agent #from/fleet-bench check(alert): X y firing'
  file_typed scratch '- [ ] chore(build): drop the old cache #low' 'chore(build): drop the old cache #low'
  run cat "$LOG/filed"
  assert_output $'--lane agent --why typed\n--want human --why typed'
}
