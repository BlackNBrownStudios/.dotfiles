#!/usr/bin/env bats
# agentctl-inbox-plan's waiting_lines: an Inbox line left for the planner waits until it is planned,
# or until a refusal of the same words comes after its `left` record. A refusal before it does not
# count: intake refused the hc-182 slot-wait line under the #6122 fault, triage then left it for the
# planner, and the planner skipped it for good (ar-10096). Sourced with notes stubbed.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  sandbox_init basic
  agent_conf_seed
  source_untraced "$REPO_ROOT/.local/bin/agentctl-inbox-plan"
  LOG="$BATS_TEST_TMPDIR"
  RECORD="$LOG/ingest.jsonl"
  ONLY=""
  say() { :; }
  proof_why() { :; }
  notes() { case "$1 ${2:-} ${3:-}" in "projects --switches ") printf "${SWITCHES:-}" ;; "ptask scratch inbox") printf '[{"text":"fix(ci): slot wait","raw":"- [ ] fix(ci): slot wait"}]\n' ;; *) return 1 ;; esac; }
  BOARD='{"projects":[{"project":"scratch","inbox":1}]}'
}

ev() { printf '{"ts":"%s","action":"%s","from":"scratch","text":"fix(ci): slot wait","why":"%s"}\n' "$1" "$2" "$3" >>"$RECORD"; }

@test "a refusal before the line's left record does not hold it: the planner picks it (ar-10096)" {
  ev 2026-12-17T00:08:32Z refused 'needs info'
  ev 2026-12-17T16:08:36Z left 'plan: lane agent; project home-config'
  run waiting_lines "$BOARD"
  assert_success
  assert_output --partial '"text":"fix(ci): slot wait"'
  assert_output --partial '"project":"home-config"'
}

@test "negative control: a refusal after the left record holds the line until its words change" {
  ev 2026-12-17T16:08:36Z left 'plan: lane agent'
  ev 2026-12-17T17:00:00Z refused 'plan: no split for a size l'
  run waiting_lines "$BOARD"
  assert_success
  assert_output ''
}

@test "order, not stamps, decides: a refusal appended later with an older stamp still holds the line" {
  ev 2026-12-17T16:08:36Z left 'plan: lane agent'
  ev 2026-12-17T01:00:00Z refused 'plan: no split for a size l'
  run waiting_lines "$BOARD"
  assert_output ''
}

@test "a planned record takes the line off, and a later left record puts it back" {
  ev 2026-12-17T16:08:36Z left 'plan: lane agent'
  ev 2026-12-17T17:00:00Z planned ''
  run waiting_lines "$BOARD"
  assert_output ''
  ev 2026-12-18T09:00:00Z left 'plan: lane agent'
  run waiting_lines "$BOARD"
  assert_output --partial '"text":"fix(ci): slot wait"'
}

@test "a line a paused board did not take waits, with no model call, until that board reopens" {
  ev 2026-12-17T16:08:36Z left 'plan: lane agent; project home-config'
  ev 2026-12-17T17:00:00Z left 'paused: home-config: home-config is paused for intake'
  SWITCHES='home-config\tintake\tpaused\n' run waiting_lines "$BOARD"
  assert_success
  assert_output ''
  # Another board's pause, or this one's dispatch switch, holds nothing.
  SWITCHES='scratch\tintake\tpaused\nhome-config\tdispatch\toff\n' run waiting_lines "$BOARD"
  assert_output --partial '"text":"fix(ci): slot wait"'
  assert_output --partial '"project":"home-config"'
}

@test "negative control: a pause alone holds no line the board has not turned away, since the gate may still take it" {
  ev 2026-12-17T16:08:36Z left 'plan: lane agent; project home-config'
  SWITCHES='home-config\tintake\tpaused\n' run waiting_lines "$BOARD"
  assert_output --partial '"text":"fix(ci): slot wait"'
}
