#!/usr/bin/env bats
# agentctl-inbox-triage priority_pass: a row aimed at a later release (the feed's `later`) or held in
# `## Waiting` (its `waiting`) is asked with the open version's rows, so it never surfaces untriaged the
# day its release opens (20 rows at the v0.5.8 roll, 2026-11-30, ar-6525) or its gate clears (ar-11096). Sourced with notes stubbed, so it runs without a built
# notes; the whole pass against a real notes is tests/integ/inbox_triage.bats.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  sandbox_init basic
  agent_conf_seed
  source_untraced "$REPO_ROOT/.local/bin/agentctl-inbox-triage"
  LOG="$BATS_TEST_TMPDIR"
  say() { :; }
  proof_why() { :; }
  notes() { printf '%s\n' "$*" >>"$LOG/notes"; [ "$1 $2" = "board --json" ] && cat "$LOG/board.json"; }
  lane_batches() { printf '%s\n' "$2" >"$LOG/asked"; }
  RETAG='' ONLY='' REASONS=0
}

row() { printf '{"id":"%s","project":"scratch","owner":"agent","type":"fix","state":"open","untriaged":%s,"automation":%s,"raw":"- [ ] fix(a): %s"}' "$1" "$2" "$3" "$1"; }

@test "the priority pass reads --later and asks an untriaged later-release row (ar-6525)" {
  printf '{"rows":[%s],"projects":[],"later":[%s,%s,%s]}' \
    "$(row sc-1 false true)" "$(row sc-5 true true)" "$(row sc-6 false true)" "$(row sc-7 true false)" >"$LOG/board.json"
  priority_pass
  assert_equal "$(cat "$LOG/notes")" 'board --json --later --waiting'
  # NEGATIVE CONTROL: sc-1 and sc-6 carry a priority, and sc-7's project has automation off.
  assert_equal "$(jq -r '.[].id' "$LOG/asked")" 'sc-5'
}

@test "the priority pass asks a waiting row with no priority, and under --reasons one with no reason (ar-11096)" {
  reasoned() { row "$1" false "$2" | jq -c --arg why "$3" '. + {priority: "high", prio_why: (if $why == "" then null else $why end)}'; }
  printf '{"rows":[%s],"projects":[],"waiting":[%s,%s,%s,%s]}' "$(reasoned sc-1 true fault)" \
    "$(row sc-2 true true)" "$(reasoned sc-3 true '')" "$(reasoned sc-4 true fault)" "$(reasoned sc-5 false '')" >"$LOG/board.json"
  priority_pass
  assert_equal "$(jq -r '.[].id' "$LOG/asked")" 'sc-2'
  # NEGATIVE CONTROL: sc-4 carries its reason, and sc-5's project has automation off.
  REASONS=1 priority_pass
  assert_equal "$(jq -r '.[].id' "$LOG/asked" | paste -sd' ')" 'sc-2 sc-3'
}
