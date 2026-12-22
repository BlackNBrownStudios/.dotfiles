#!/usr/bin/env bats
# agent-queue: one board row never has two items at work, however an item comes back to it (ar-11242).
# Everything lives in the sandbox HOME; tmux is the recording stub. The setup and fixtures are in common.bash beside it.
# shard-seconds: 6 (a few agent-queue calls per test, like agent_queue_restore.bats)

load 'common'

# on_row <slug> <row>: a queued item on that board row.
on_row() {
  "$AQ" add --project game --slug "$1" "work on $1" >/dev/null
  "$AQ" set "$1" "row=$2" >/dev/null
}
# failed_then_promoted <newer row>: `old` ran on row gm-7 and closed failed, then `newer` was queued.
failed_then_promoted() {
  on_row old game:gm-7
  "$AQ" move old running >/dev/null
  "$AQ" move old done --status failed >/dev/null
  on_row newer "$1"
  # queued: is to the second, and of two queued items the later one is the newer.
  sed -i 's/^queued: .*/queued: 2030-01-01T00:00:00Z/' "$(item queued newer)"
}
held() { "$AQ" show "$1" --json | jq -r '.hold // "free"'; }

@test "a failed item requeued while a newer item holds its board row does not start, queued or running" {
  failed_then_promoted game:gm-7
  run "$AQ" reopen old --queue
  assert_success
  # Both queued: only the newer can start.
  assert_equal "$(held old)" "row game:gm-7: newer is queued on it"
  assert_equal "$(held newer)" free
  run "$AQ" move old running
  assert_failure; assert_output --partial "row game:gm-7: newer is queued on it"
  assert_output --partial "a row wait by closing the item it names"
  # The newer one running, the old one still waits.
  "$AQ" move newer running >/dev/null
  assert_equal "$(held old)" "row game:gm-7: newer is running on it"
  run "$AQ" move old running
  assert_failure
  [ -n "$(item queued old)" ] || fail "a refused start moved the item"
  # It is free again once the row is.
  "$AQ" move newer done --status failed >/dev/null
  assert_equal "$(held old)" free
  run "$AQ" move old running
  assert_success
}

@test "a reopen straight to running is refused while another item is at work on the row, and holds a queued one" {
  failed_then_promoted game:gm-7
  "$AQ" move newer running >/dev/null
  run "$AQ" reopen old
  assert_failure
  assert_output --partial "old cannot run on row gm-7, and newer works that row now: land under it (agent-land <N> --item newer)"
  # Only queued, the newer one waits behind the reopened item instead.
  "$AQ" move newer queued >/dev/null
  run "$AQ" reopen old
  assert_success
  assert_equal "$(held newer)" "row game:gm-7: old is running on it"
}

@test "items on different rows do not wait on each other" {
  failed_then_promoted game:gm-8
  "$AQ" move newer running >/dev/null
  run "$AQ" reopen old --queue
  assert_success
  assert_equal "$(held old)" free
  run "$AQ" move old running
  assert_success
}
