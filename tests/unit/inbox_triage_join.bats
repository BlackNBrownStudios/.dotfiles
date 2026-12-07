#!/usr/bin/env bats
# agentctl-inbox-triage pass: the inboxes a sweep gathers and the record's seen map reach jq whole, however large,
# because they go on stdin or by file, never as one argument past the kernel's 128 KB cap.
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

@test "a seen map past 128 KB still reads the outbox: the fresh line reaches the router, the seen one does not" {
  record_seen() {
    jq -cn '{seen: (([range(3000) | {key: ("outbox\tseen line \(.) " + ("y" * 60)), value: true}] | from_entries) + {"outbox\tan old line seen": true}), near: {}}'
  }
  notes() { [ "$1 $2" = "outbox list" ] && jq -cn '[{raw: "- a new line to file", text: "a new line to file"}, {raw: "- an old line seen", text: "an old line seen"}]'; return 0; }
  project_inbox() { echo '[]'; }
  route() { jq -r '.[] | .from + ": " + .text' <<<"$1" >"$LOG/routed"; }
  run pass
  refute_output --partial 'Argument list too long'
  run cat "$LOG/routed"
  assert_output 'outbox: a new line to file'
}

@test "a pass for one project (--only) skips the outbox read and still reads that project's inbox" {
  ONLY=scratch
  project_inbox() { jq -cn '[{from: "scratch", raw: "- gun", text: "the gun sound is off", details: [], typed: false}]'; }
  run pass
  assert_success
  refute_output --partial 'could not be read'
  run cat "$LOG/routed"
  assert_output 'scratch 1'
}
