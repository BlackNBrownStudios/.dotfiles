#!/usr/bin/env bats
# agentctl-inbox-triage pass: the inboxes a sweep gathers and the record it reads reach jq whole, however large,
# because they go on stdin or as a file, never as one argument past the kernel's 128 KB cap.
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

@test "a record whose seen and near maps are past 128 KB still lets fresh lines through, and keeps the seen one out" {
  record_seen() {
    jq -cn '{seen: (([range(4000) | {key: "scratch\tan old line \(.) \("x" * 40)", value: true}] | from_entries)
      + {"scratch\tthe seen line": true}), near: ([range(4000) | {key: "an old line \(.) \("x" * 40)", value: ["scratch"]}] | from_entries)}'
  }
  notes() { [ "$1 $2" = "outbox list" ] && echo '[{"raw": "- out", "text": "an outbox line"}]'; return 0; }
  read_board() { BOARD='{"projects":[{"project":"scratch","inbox":2}],"rows":[]}'; }
  project_inbox() {
    jq -cn '[{from: "scratch", raw: "- seen", text: "the seen line", details: [], typed: false},
      {from: "scratch", raw: "- fresh", text: "the fresh line", details: [], typed: false}]'
  }
  [ "$(record_seen | wc -c)" -gt 131072 ]
  run pass
  refute_output --partial 'Argument list too long'
  run cat "$LOG/routed"
  assert_output $'outbox 1\nscratch 1'
}

@test "a sweep of one project routes that project's lines and leaves the outbox alone" {
  ONLY=scratch
  notes() { [ "$1 $2" = "outbox list" ] && echo '[{"raw": "- out", "text": "an outbox line"}]'; return 0; }
  read_board() { BOARD='{"projects":[{"project":"scratch","inbox":1}],"rows":[]}'; }
  project_inbox() { jq -cn '[{from: "scratch", raw: "- fresh", text: "the fresh line", details: [], typed: false}]'; }
  run pass
  assert_success
  run cat "$LOG/routed"
  assert_output 'scratch 1'
}

@test "a record that reads empty fails the pass instead of passing every line as new" {
  record_seen() { :; }
  project_inbox() { jq -cn '[{from: "scratch", raw: "- fresh", text: "the fresh line", details: [], typed: false}]'; }
  run pass
  assert_failure
  [ ! -e "$LOG/routed" ]
}
