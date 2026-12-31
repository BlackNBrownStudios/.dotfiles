#!/usr/bin/env bats
# session-snapshot down/up: the planned-reboot spin-down and the boot-time spin-up. The contract
# is that up undoes exactly what down set, never a hold somebody else put up. agent-hold is the
# real one behind a recording stub; fleet-dispatch and agent-notify are recording stubs.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  sandbox_init basic
  SNAP="$REPO_ROOT/.local/bin/session-snapshot"
  export AGENT_HOLD_DIR="$HOME/.agent/holds" AGENT_MAINTENANCE="$HOME/.agent/maintenance"
  export SESSION_SNAPSHOT_LOCK="$SANDBOX/snapshot.lock"
  H="runners.$(uname -n | cut -d. -f1)"   # this machine's runners hold, the one down sets
  CALLS="$SANDBOX/calls.log"
  stub agent-hold "exec \"$REPO_ROOT/.local/bin/agent-hold\" \"\$@\""
  stub fleet-dispatch '[ "$1" != restore ] || { echo "restore: handed 2 conversation(s) on 1 lost record(s) to fleet-restore.service"; [ -z "${RESTORE_FAILS:-}" ]; }'
  stub agent-notify ''
}

# stub <name> <body> - a command that appends its argv to $CALLS, then runs the body.
stub() {
  stub_bin "$1" "echo \"$1 \$*\" >> \"$CALLS\""$'\n'"$2"
}

# held <resource> - exit 0 while agent-hold lists it as held.
held() { grep -q "^$1"$'\t' <<<"$("$REPO_ROOT/.local/bin/agent-hold" list)"; }

@test "down holds dispatch and the runners, records the panes and writes what it set" {
  run "$SNAP" down "kernel upgrade"
  assert_success
  held dispatch || fail "dispatch not held"
  held "$H" || fail "runners not held"
  ! held runners || fail "down stopped every machine's runners, not this one's"
  grep -q '^fleet-dispatch record' "$CALLS" || fail "no final pane record"
  run cat "$AGENT_MAINTENANCE"
  assert_line 'reason: kernel upgrade'
  assert_line "set: dispatch-hold $H-hold"
}

@test "up hands the reopens to the walk before it releases, then clears the marker and pages once" {
  "$SNAP" down
  : > "$CALLS"
  run "$SNAP" up
  assert_success
  run grep -nE '^(fleet-dispatch restore|agent-hold release)' "$CALLS"
  assert_line --index 0 --partial 'fleet-dispatch restore --defer'
  assert_line --index 1 --partial "agent-hold release $H"
  assert_line --index 2 --partial 'agent-hold release dispatch'
  ! held dispatch || fail "dispatch still held"
  ! held "$H" || fail "runners still held"
  [ ! -e "$AGENT_MAINTENANCE" ] || fail "marker left behind"
  run grep -c '^agent-notify -p low -t back up after: planned reboot restore: handed 2 conversation(s) .*Reopened now: 0' "$CALLS"
  assert_output 1
}

# 2026-11-19: a walk inside session-snapshot-up.service reopened 12 of 23 conversations before the unit's
# 600s start timeout killed up, so dispatch stayed held and the runners stopped (ar-3601). A walk here
# never ends (its reopen waits on a fifo nobody writes), so up returns only by not waiting on it.
@test "up with 23 lost conversations and a walk that never ends returns at once with both levers undone" {
  mkfifo "$SANDBOX/never"
  stub fleet-dispatch 'case "$*" in
  "restore --defer") echo "restore: handed 23 conversation(s) on 2 lost record(s) to fleet-restore.service" ;;
  restore*) read -r < "'"$SANDBOX/never"'" ;;
esac'
  "$SNAP" down
  run timeout 60 "$SNAP" up
  assert_success
  ! held dispatch || fail "dispatch still held"
  ! held "$H" || fail "runners still held"
  [ ! -e "$AGENT_MAINTENANCE" ] || fail "marker left behind"
  grep -q '^agent-notify -p low .*handed 23 conversation(s).*Reopened now: 0; what is still to reopen: session-snapshot status' "$CALLS" ||
    fail "the page does not say the reopens are still to come"
}

@test "holds that were already up stay up after up" {
  "$REPO_ROOT/.local/bin/agent-hold" set dispatch --by human --until "+12 hours" "hot hour" >/dev/null
  "$REPO_ROOT/.local/bin/agent-hold" set "$H" --by human --until "+12 hours" "hot hour" >/dev/null
  "$SNAP" down
  run cat "$AGENT_MAINTENANCE"
  assert_line 'set: '
  "$SNAP" up
  held dispatch || fail "the human's hold was lifted"
  held "$H" || fail "the human's runners hold was lifted"
}

@test "a failed reopen still undoes both holds, and pages at normal" {
  "$SNAP" down
  RESTORE_FAILS=1 run "$SNAP" up
  assert_failure 1
  ! held "$H" || fail "a failed reopen kept the runners held"
  ! held dispatch || fail "a failed reopen kept dispatch held"
  grep -q '^agent-notify -p normal .*fleet-dispatch restore' "$CALLS" || fail "no normal page naming the retry"
}

@test "negative control: with no marker, up touches nothing" {
  "$REPO_ROOT/.local/bin/agent-hold" set dispatch --by human --until "+12 hours" "hot hour" >/dev/null
  : > "$CALLS"
  run "$SNAP" up
  assert_success
  assert_output --partial 'no planned reboot in progress'
  run grep -E '^(fleet-dispatch|agent-hold release|agent-notify)' "$CALLS"
  assert_output ''
  held dispatch || fail "up lifted a hold with no marker"
}

@test "a lever that refuses on up stays on the marker and pages high" {
  "$SNAP" down
  stub agent-hold "[ \"\$*\" != 'release $H' ] || exit 1; exec \"$REPO_ROOT/.local/bin/agent-hold\" \"\$@\""
  run "$SNAP" up
  assert_failure 1
  run cat "$AGENT_MAINTENANCE"
  assert_line "set: $H-hold"
  grep -q "^agent-notify -p high .*Still set: $H-hold" "$CALLS" || fail "no high page naming what is still set"
  ! held dispatch || fail "the lever that did not refuse was left set"
}

@test "a failed runners hold on down lifts the dispatch hold it took and writes no marker" {
  stub agent-hold "[ \"\$1 \$2\" != 'set $H' ] || exit 1; exec \"$REPO_ROOT/.local/bin/agent-hold\" \"\$@\""
  run "$SNAP" down
  assert_failure 1
  assert_output --partial "down: agent-hold set $H failed; nothing left set"
  [ ! -e "$AGENT_MAINTENANCE" ] || fail "marker written after a failed hold"
  ! held dispatch || fail "the hold was left up"
}

@test "a marker down cannot write lifts the holds it took" {
  mkdir -p "$SANDBOX/ro" && chmod a-w "$SANDBOX/ro"
  AGENT_MAINTENANCE="$SANDBOX/ro/maintenance" run "$SNAP" down
  assert_failure 1
  assert_output --partial "nothing left set"
  ! held dispatch || fail "dispatch left held with no marker to undo it"
  ! held "$H" || fail "runners left held with no marker to undo it"
}

@test "down waits on another down or up holding the lock, and sets nothing when it times out" {
  exec 8>"$SESSION_SNAPSHOT_LOCK"
  flock 8
  SESSION_SNAPSHOT_LOCK_WAIT=0 run "$SNAP" down --dry-run
  assert_success
  assert_output --partial 'would hold dispatch'
  SESSION_SNAPSHOT_LOCK_WAIT=0 run "$SNAP" down "setup swap"
  exec 8>&-
  assert_failure 75
  assert_output --partial 'still holds'
  ! held dispatch || fail "dispatch held without the lock"
  ! held "$H" || fail "runners held without the lock"
  [ ! -e "$AGENT_MAINTENANCE" ] || fail "marker written without the lock"
}

@test "what down and up start gets neither the lock fd nor the skip-lock flag" {
  stub fleet-dispatch 'echo "fds:$(ls -l /proc/$$/fd | grep -c snapshot.lock) flag:${SESSION_SNAPSHOT_LOCKED:-unset}" >> "'"$CALLS"'"
[ "$1" != restore ] || echo "hub: reopened 2, failed 0"'
  "$SNAP" down
  "$SNAP" up
  run grep '^fds:' "$CALLS"
  assert_line --index 0 'fds:0 flag:unset'
  assert_line --index 1 'fds:0 flag:unset'
  # The lock is free again once up exits.
  flock -n "$SESSION_SNAPSHOT_LOCK" true || fail "lock still held after up"
}

@test "flags parse in any order: a reason then --dry-run is still a dry run" {
  run "$SNAP" down "kernel upgrade" --dry-run
  assert_success
  [ ! -e "$AGENT_MAINTENANCE" ] || fail "a trailing --dry-run ran a real down"
  run "$SNAP" up -n
  assert_failure 2
}

@test "the count reads only live pane records, not lost or restored ones" {
  mkdir -p "$HOME/.agent/dispatch/panes"
  echo '{"panes":[{"claude":"a"},{"claude":""}]}' > "$HOME/.agent/dispatch/panes/hub.json"
  echo '{"panes":[{"claude":"b"}]}' > "$HOME/.agent/dispatch/panes/lab.restored.json"
  run "$SNAP" down --dry-run
  assert_output --partial 'would reopen 1 conversation(s)'
}

@test "down --dry-run changes nothing, and status reads down only after a real down" {
  run "$SNAP" down --dry-run
  assert_success
  assert_output --partial 'would hold dispatch'
  [ ! -e "$AGENT_MAINTENANCE" ] && ! held "$H" && ! held dispatch || fail "dry run changed state"
  run "$SNAP" status
  assert_success
  "$SNAP" down
  run "$SNAP" status
  assert_failure 1
  assert_output --partial 'undo with: session-snapshot up'
}

@test "status after up names the conversations still on lost pane records" {
  run "$SNAP" status
  refute_output --partial 'still to reopen'
  mkdir -p "$HOME/.agent/dispatch/panes"
  echo '{"panes":[{"claude":"a"},{"claude":"b"},{"claude":""}]}' > "$HOME/.agent/dispatch/panes/hub.lost.json"
  echo '{"panes":[{"claude":"c"}]}' > "$HOME/.agent/dispatch/panes/lab.restored.json"
  run "$SNAP" status
  assert_success
  assert_output --partial 'still to reopen here: 2 conversation(s) on lost pane records'
}
