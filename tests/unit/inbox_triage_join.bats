#!/usr/bin/env bats
# agentctl-inbox-triage pass: the inboxes a sweep gathers reach the router whole, however large,
# because they are joined on stdin, never passed as one argument past the kernel's 128 KB cap.
# Sourced with notes, the board and the router stubbed, so it runs without a built notes; the sweep
# against a real notes is tests/integ/inbox_triage/inbox_triage_sweep.bats.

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
  note() { :; }
  split_waiting() { :; }
  budget_batch() { echo 40; }
  read_board() { BOARD='{"projects":[{"project":"other","inbox":30},{"project":"scratch","inbox":1}],"rows":[]}'; }
  notes() { [ "$1 $2" = "outbox list" ] && echo '[]'; return 0; }
  route() { jq -r '.[] | .from' <<<"$1" | sort | uniq -c | awk '{ print $2, $1 }' >"$LOG/routed"; }
}

@test "inboxes past 128 KB together reach the router whole: 30 lines of 5 KB from other, then scratch's line" {
  project_inbox() {
    case "$1" in
      other) jq -cn '[range(30) | {from: "other", raw: "- line \(.)", text: ("the other line \(.) " + ("x" * 5000)), details: [], typed: false}]' ;;
      scratch) jq -cn '[{from: "scratch", raw: "- gun", text: "the gun sound is off", details: [], typed: false}]' ;;
    esac
  }
  run pass
  refute_output --partial 'Argument list too long'
  run cat "$LOG/routed"
  assert_output $'other 30\nscratch 1'
}
