#!/usr/bin/env bats

load 'common'

review_author() {
  pr_item MERGED
  agent-queue set fix-crash "merged=$OID" >/dev/null
  agent-queue move fix-crash done --status ok >/dev/null
}

@test "start closes a queued validate item moot when review_pr already merged and starts no session (ar-13206)" {
  review_author
  agent-queue add --project game --slug val-merged --tags validate --after fix-crash --pr o/game#12 "validate PR 12" >/dev/null
  assert_equal "$(agent-queue show val-merged --json | jq -r '.review_pr')" 'o/game#12'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item val-merged
  assert_failure 4
  assert_equal "$(agent-queue show val-merged --json | jq -r '[.state, .status, .cancel_as] | join("|")')" 'done|cancelled|moot'
  assert_output --partial 'review PR o/game#12 already merged'
  assert_not_called 'wt new'
  assert_not_called 'claude '
  assert_not_called 'systemd-run '
  assert_equal "$(agent-queue show fix-crash --json | jq -r '.state')" done
}

@test "start keeps a validate item with an open or closed-unmerged review PR (ar-13206)" {
  review_author
  stub wt 'printf "wt %s\n" "$*" >> "$NOTES_FIXTURE/calls.log"; echo "game-agent-2"'
  local state
  for state in OPEN CLOSED; do
    printf '%s -\n' "$state" > "$NOTES_FIXTURE/pr.state"
    agent-queue add --project game --slug "val-${state,,}" --tags validate --after fix-crash --pr o/game#12 "validate PR 12" >/dev/null
    run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item "val-${state,,}"
    assert_success
    assert_equal "$(agent-queue show "val-${state,,}" --json | jq -r '.state')" running
    refute_output --partial 'closed moot'
  done
}

@test "start does not cancel a validate item when review_pr is unreadable or absent (ar-13206)" {
  review_author
  stub wt 'printf "wt %s\n" "$*" >> "$NOTES_FIXTURE/calls.log"; echo "game-agent-2"'
  rm "$NOTES_FIXTURE/pr.state"
  agent-queue add --project game --slug val-unread --tags validate --after fix-crash --pr o/game#12 "validate PR 12" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item val-unread
  assert_success
  assert_equal "$(agent-queue show val-unread --json | jq -r '.state')" running
  printf 'MERGED %s\n' "$OID" > "$NOTES_FIXTURE/pr.state"
  agent-queue add --project game --slug val-absent --tags validate --after fix-crash "validate without a PR" >/dev/null
  agent-queue set val-absent pr=o/game#12 >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item val-absent
  assert_success
  assert_equal "$(agent-queue show val-absent --json | jq -r '.state')" running
}
