#!/usr/bin/env bats
# agentctl-inbox-triage priority_pass: a row aimed at a later release (the feed's `later`) is asked
# with the open version's rows, so it never surfaces untriaged the day its release opens (20 rows
# at the v0.5.8 roll, 2026-11-30, ar-6525). Sourced with notes stubbed, so it runs without a built
# notes; the whole pass against a real notes is tests/integ/inbox_triage.bats.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  sandbox_init basic
  agent_conf_seed
  # shellcheck source=/dev/null
  . "$REPO_ROOT/.local/bin/agentctl-inbox-triage"
  LOG="$BATS_TEST_TMPDIR"
  say() { :; }
  proof_why() { :; }
  notes() { printf '%s\n' "$*" >>"$LOG/notes"; [ "$1 $2" = "board --json" ] && cat "$LOG/board.json"; }
  lane_batches() { printf '%s\n' "$2" >"$LOG/asked"; }
  RETAG='' ONLY='' REASONS=0
}

row() { printf '{"id":"%s","project":"scratch","lane":"agent","type":"fix","state":"open","untriaged":%s,"automation":%s,"raw":"- [ ] fix(a): %s"}' "$1" "$2" "$3" "$1"; }

@test "the priority pass reads --later and asks an untriaged later-release row (ar-6525)" {
  printf '{"rows":[%s],"projects":[],"later":[%s,%s,%s]}' \
    "$(row sc-1 false true)" "$(row sc-5 true true)" "$(row sc-6 false true)" "$(row sc-7 true false)" >"$LOG/board.json"
  priority_pass
  assert_equal "$(cat "$LOG/notes")" 'board --json --later'
  # NEGATIVE CONTROL: sc-1 and sc-6 carry a priority, and sc-7's project has automation off.
  assert_equal "$(jq -r '.[].id' "$LOG/asked")" 'sc-5'
}
