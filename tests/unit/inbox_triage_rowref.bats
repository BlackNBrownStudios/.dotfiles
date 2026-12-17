#!/usr/bin/env bats
# agentctl-inbox-triage pass: an Inbox line that names a row already on a board is never filed again by
# the typed path, which files on the human lane (lib/rowref.sh; 342 returned rows came back as human
# rows on 2026-12-06, plan optimized-finding-falcon). Sourced with notes, the board and the router
# stubbed, so it runs without a built notes; the sweep against a real notes is
# tests/integ/inbox_triage/inbox_triage_sweep.bats.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  sandbox_init basic
  agent_conf_seed
  source_untraced "$REPO_ROOT/.local/bin/agentctl-inbox-triage"
  LOG="$BATS_TEST_TMPDIR"
  : >"$LOG/typed"; : >"$LOG/routed"; : >"$LOG/left"
  say() { :; }
  note() { [ "$1" = left ] && printf '%s\t%s\n' "$3" "$4" >>"$LOG/left"; return 0; }
  split_waiting() { :; }
  budget_batch() { echo 40; }
  read_board() { BOARD='{"projects":[{"project":"scratch","inbox":4}],"rows":[]}'; }
  SWITCHES=''
  notes() {
    case "$1 $2" in
      "outbox list") echo '[]' ;;
      "projects --switches") printf '%b' "$SWITCHES" ;;
    esac
    return 0
  }
  file_typed() { printf '%s\n' "$3" >>"$LOG/typed"; }
  route() { jq -r '.[] | .text' <<<"$1" >>"$LOG/routed"; }
  project_inbox() {
    jq -cn '[
      {from: "scratch", raw: "- [ ] fix(ci): the lane stalls #high (row sc-9)", text: "fix(ci): the lane stalls #high (row sc-9)", details: [], typed: true},
      {from: "scratch", raw: "- [ ] feat(ui): a team board #normal (was sc-7)", text: "feat(ui): a team board #normal (was sc-7)", details: [], typed: true},
      {from: "scratch", raw: "- [ ] feat(ui): a score board #normal (was sc-6, shape it)", text: "feat(ui): a score board #normal (was sc-6, shape it)", details: [], typed: true},
      {from: "scratch", raw: "- [ ] chore(build): drop the old cache #low", text: "chore(build): drop the old cache #low", details: [], typed: true}
    ]'
  }
}

@test "a typed (row <id>) line is left with its reopen and never reaches the typed path or the router" {
  run pass
  run cat "$LOG/typed" "$LOG/routed"
  refute_output --partial 'lane stalls'
  run cat "$LOG/left"
  assert_output --partial 'names its row sc-9, returned for you to look at: notes ptask scratch reopen --why <why> sc-9 takes it back'
}

@test "a typed (was <id>) line goes to the router, not the typed path; a plain typed line still takes the typed path" {
  run pass
  run cat "$LOG/typed"
  refute_output --partial 'team board'
  refute_output --partial 'score board'
  assert_output --partial 'chore(build): drop the old cache'
  run cat "$LOG/routed"
  assert_output --partial 'feat(ui): a team board #normal (was sc-7)'
  assert_output --partial 'feat(ui): a score board #normal (was sc-6, shape it)'
}

@test "a (was <id>) line of a project whose dispatch reads core or off is left with its reopen, never filed again" {
  SWITCHES='scratch\tdispatch\tcore\nother\tdispatch\toff\nthird\tdispatch\ton\n'
  run pass
  run cat "$LOG/typed" "$LOG/routed"
  refute_output --partial 'team board'
  refute_output --partial 'score board'
  assert_output --partial 'chore(build): drop the old cache'
  run cat "$LOG/left"
  assert_output --partial "unfiled: scratch: unfiled as sc-7 while scratch's dispatch switch reads core, so it waits here, not filed again: notes ptask scratch reopen --why <why> sc-7 takes it back"
  assert_output --partial 'unfiled as sc-6 while'
  assert_output --partial 'names its row sc-9'
}

@test "a failed switches read stops the pass before any line is filed or routed" {
  notes() { case "$1 $2" in "outbox list") echo '[]' ;; "projects --switches") echo boom >&2; return 2 ;; esac; return 0; }
  run pass
  assert_failure
  run cat "$LOG/typed" "$LOG/routed"
  assert_output ''
}

@test "the route prompt puts a line on lane human only for what only the person can do, and its examples file game work to agent" {
  run grep -c 'lane is human only when the line asks for something only the person can do' "$REPO_ROOT/.config/inbox-triage/route.md"
  assert_output 1
  run grep -c '"rows": \["fix(audio)[^]]*\].*"lane": "human"' "$REPO_ROOT/.config/inbox-triage/route.md"
  assert_output 0
}
