#!/usr/bin/env bats
# agentctl-inbox-plan --backfill reads the feed's `later` rows too: doctor's `no brief` counts a row
# aimed at a later release, and the backfill never reached one (18 of 146 rows, 2026-12-02). Each
# board's open-version rows come first, so --max spends its calls on rows dispatch can take now.
# Sourced with notes stubbed, so it runs without a built notes; the brief written on a later row,
# against a real notes, is tests/integ/inbox_plan.bats.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  sandbox_init basic
  agent_conf_seed
  source_untraced "$REPO_ROOT/.local/bin/agentctl-inbox-plan"
  LOG="$BATS_TEST_TMPDIR"
  say() { :; }
  notes() {
    printf '%s\n' "$*" >>"$LOG/notes"
    case "$1 ${2:-}" in "board --json") cat "$LOG/board.json" ;; "row types") echo "fix feat" ;; "config ") printf 'state  %s\n' "$LOG" ;; "inbox-triage --blocked-by") return 1 ;; esac
  }
  plan_row() { jq -r .id <<<"$1" >>"$LOG/picked"; PLANNED=$((PLANNED + 1)); }
}

row() { printf '{"id":"%s","project":"scratch","owner":"agent","state":"open","unbriefed":true,"since":"%s","text":"fix(a): %s","details":[]}' "$1" "$2" "$1"; }

@test "--backfill reads --later and briefs a later-release row after the open version's rows" {
  printf '{"rows":[%s],"later":[%s]}' "$(row sc-3 2026-12-01)" "$(row sc-2 2026-11-01)" >"$LOG/board.json"
  main --backfill --dry-run --max 2 || fail "main exited $?"
  grep -qx 'board --json --later' "$LOG/notes" || fail "the backfill read the feed without --later: $(cat "$LOG/notes")"
  # sc-2 is older, but aimed at a later release: the open version's sc-3 goes first.
  assert_equal "$(paste -sd' ' "$LOG/picked")" 'sc-3 sc-2'
  # NEGATIVE CONTROL: --max 1 spends its one call on the open version's row.
  : >"$LOG/picked"
  main --backfill --dry-run --max 1 || fail "main exited $?"
  assert_equal "$(cat "$LOG/picked")" 'sc-3'
}

@test "a refusal record past the 128 KiB one-argument limit still picks rows and skips the refused one (ar-7449)" {
  for i in $(seq 4000); do
    printf '{"action":"refused","from":"scratch","why":"backfill: needs info: pad %s (details 0/0)","text":"fix(a): pad-%s"}\n' "$i" "$i"
  done >"$LOG/ingest.jsonl"
  printf '{"action":"refused","from":"scratch","why":"backfill: needs info (details 0/0)","text":"fix(a): sc-1"}\n' >>"$LOG/ingest.jsonl"
  [ "$(BACKFILL=1 RECORD="$LOG/ingest.jsonl" seen | wc -c)" -gt 131072 ]
  printf '{"rows":[%s,%s]}' "$(row sc-1 2026-11-01)" "$(row sc-2 2026-11-02)" >"$LOG/board.json"
  run main --backfill --dry-run
  refute_output --partial 'Argument list too long'
  assert_equal "$(cat "$LOG/picked")" 'sc-2'
}
