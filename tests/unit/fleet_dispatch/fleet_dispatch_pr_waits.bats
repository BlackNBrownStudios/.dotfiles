#!/usr/bin/env bats
# fleet-dispatch, PR waits: a session parked on its PR (claude-acct park --why pr, ledger why=pr) is
# resumed on that PR's merge, close or red head (pr_event, unpark_pr_waits), and at no other time.
# One of the tests/unit/fleet_dispatch/*.bats files, split so CI shards can spread them;
# the fixtures and setup they share are in common.bash beside it.

load 'common'

# pr_ledger <session> <why> [pr] -- a park ledger as claude-acct writes it, parked at epoch 1.
pr_ledger() {
  mkdir -p "$HOME/.agent/parked"
  printf 'session=%s\nserver=lab\nwhy=%s\npr=%s\nparked=1\n' "$1" "$2" "${3:-}" > "$HOME/.agent/parked/$1"
}

# pr_store <state> [ci] -- the PR store's answer for o/r#7: `schedules-sync prs o/r` lists it with that
# state, and `--checks` adds its head's ci. Each call is logged to calls.log.
pr_store() {
  printf '[{"repo":"o/r","number":7,"state":"%s","ci":"%s"},{"repo":"o/r","number":8,"state":"MERGED","ci":"PASS"}]\n' \
    "$1" "${2:-PENDING}" > "$NOTES_FIXTURE/prs.json"
  stub schedules-sync 'echo "schedules-sync $*" >> "$NOTES_FIXTURE/calls.log"
[ "$1 $2" = "prs o/r" ] || exit 3
case " $* " in *" --checks "*) cat "$NOTES_FIXTURE/prs.json" ;; *) jq -c "map(del(.ci))" "$NOTES_FIXTURE/prs.json" ;; esac'
}

# acct_unpark -- claude-acct unpark logs to calls.log and removes the ledger, as the real one does; every
# other verb goes to the acct stub, so a whole pass still reads its room.
acct_unpark() {
  mv "$SANDBOX/bin/claude-acct" "$SANDBOX/bin/claude-acct-room"
  stub claude-acct '[ "$1" = unpark ] || exec claude-acct-room "$@"
echo "claude-acct $*" >> "$NOTES_FIXTURE/calls.log"; rm -f "$HOME/.agent/parked/$2"'
}

@test "pr_event: merged, closed, red on a FAIL head, wait while open, pending or the store cannot say" {
  pr_ledger s1 pr o/r#7
  local f="$HOME/.agent/parked/s1"
  pr_store MERGED; run pr_event "$f"; assert_output merged
  pr_store CLOSED; run pr_event "$f"; assert_output closed
  pr_store OPEN FAIL; run pr_event "$f"; assert_output red
  pr_store OPEN PENDING; run pr_event "$f"; assert_output wait
  pr_store OPEN PASS; run pr_event "$f"; assert_output wait
  # the checks are asked of the open list only
  assert_called 'schedules-sync prs o/r --state open --checks'
  pr_ledger s1 pr o/other#7; run pr_event "$f"; assert_output wait
  pr_ledger s1 pr o/r; run pr_event "$f"; assert_output wait
}

@test "unpark_pr_waits: a why=pr ledger resumes on its PR's merge or red head, the event in the resume and its output" {
  acct_unpark
  pr_ledger s1 pr o/r#7
  pr_store MERGED
  DRY=0 run unpark_pr_waits
  assert_success
  assert_called 'claude-acct unpark s1 --event merged'
  assert_output --partial 'unparked s1: PR o/r#7 merged'
  [ ! -e "$HOME/.agent/parked/s1" ] || fail "the resumed ledger is still there"
  pr_ledger s2 pr o/r#7
  pr_store OPEN FAIL
  DRY=0 run unpark_pr_waits
  assert_called 'claude-acct unpark s2 --event red'
}

@test "unpark_pr_waits: an open PR with checks pending or passing keeps its ledger, and so do park, human, budget and preempt ledgers" {
  acct_unpark
  pr_ledger s1 pr o/r#7
  pr_store OPEN PENDING
  DRY=0 run unpark_pr_waits
  assert_success
  assert_not_called 'claude-acct unpark'
  # The negative control: the other owners' ledgers, beside a PR that merged, are never touched.
  pr_store MERGED
  local w
  for w in park human budget preempt; do pr_ledger "o-$w" "$w" o/r#7; done
  rm "$HOME/.agent/parked/s1"
  DRY=0 run unpark_pr_waits
  assert_success
  assert_not_called 'claude-acct unpark'
  for w in park human budget preempt; do [ -e "$HOME/.agent/parked/o-$w" ] || fail "the $w ledger went"; done
}

@test "unpark_pr_waits: a dispatch hold or a spent wake budget leaves a merged PR's ledger in place" {
  acct_unpark
  pr_ledger s1 pr o/r#7
  pr_store MERGED
  stub agent-hold '[ "$1 $2" = "check dispatch" ] && exit 1; exit 0'
  DRY=0 run unpark_pr_waits
  assert_success
  assert_not_called 'claude-acct unpark'
  stub agent-hold 'exit 0'
  sed 's/^WAKE_BUDGET=.*/WAKE_BUDGET=0/' "$REPO_ROOT/.config/claude-acct/pace.conf" > "$BATS_TEST_TMPDIR/pace.conf"
  CLAUDE_ACCT_PACE_CONF="$BATS_TEST_TMPDIR/pace.conf" DRY=0 run unpark_pr_waits
  assert_success
  assert_not_called 'claude-acct unpark'
  assert_output --partial 'unpark s1 (PR o/r#7 merged) waits for the wake budget'
  [ -e "$HOME/.agent/parked/s1" ] || fail "the ledger went past the hold or the budget"
}

@test "unpark_pr_waits: a resume that failed is not tried again for the same park and event, so it spends no wake on every kick" {
  mv "$SANDBOX/bin/claude-acct" "$SANDBOX/bin/claude-acct-room"
  stub claude-acct '[ "$1" = unpark ] || exec claude-acct-room "$@"
echo "claude-acct $*" >> "$NOTES_FIXTURE/calls.log"; echo "its pane is gone" >&2; exit 1'
  pr_ledger s1 pr o/r#7
  pr_store MERGED
  DRY=0 run unpark_pr_waits
  assert_output --partial 'unpark s1 (PR o/r#7 merged) failed: its pane is gone'
  : > "$NOTES_FIXTURE/calls.log"
  DRY=0 run unpark_pr_waits
  assert_not_called 'claude-acct unpark'
  # A new event on the same park is tried again.
  pr_store OPEN FAIL
  DRY=0 run unpark_pr_waits
  assert_called 'claude-acct unpark s1 --event red'
}

@test "run --dry-run says it would unpark a merged PR's ledger and resumes nothing" {
  acct_unpark
  pr_ledger s1 pr o/r#7
  pr_store MERGED
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run --dry-run
  assert_output --partial 'would unpark s1: PR o/r#7 merged'
  assert_not_called 'claude-acct unpark'
  [ -e "$HOME/.agent/parked/s1" ]
}

@test "kick: a merged PR's ledger resumes in the kick, before its room is read" {
  acct_unpark
  pr_ledger s1 pr o/r#7
  pr_store MERGED
  run "$REPO_ROOT/.local/bin/fleet-dispatch" kick
  assert_called 'claude-acct unpark s1 --event merged'
}
