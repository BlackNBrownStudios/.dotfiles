#!/usr/bin/env bats
# agent-queue restore: a dropped item back on the queue, and the warning when the drop was on evidence.
# Everything lives in the sandbox HOME; tmux is the recording stub. The setup and fixtures are in common.bash beside it.
# shard-seconds: 6 (a few agent-queue calls per test, like agent_queue_comment.bats)

load 'common'
bats_require_minimum_version 1.5.0

# ar-10978: restore had no test, and a drop on evidence (a merged PR, a live twin) lost it silently.
@test "restore puts a word drop back on the queue: stamps off, note names the drop, no warning" {
  "$AQ" add --project game --slug word "dropped on a word"
  run "$AQ" drop word --why "not needed"
  assert_success
  run --separate-stderr "$AQ" restore word --why "needed after all"
  assert_success
  assert_output --partial "word: done -> queued (restored)"
  [ -z "$stderr" ]
  f="$(item queued word)"
  [ -z "$(field "$f" status)" ]  # a queued item carries no status: the drop's cancelled is off
  [ -z "$(field "$f" cancel_why)" ]
  [ "$(field "$f" note)" = "restored from a drop: not needed: needed after all" ]
}

@test "restore of a --done-by drop warns that the evidence stays in note: as text only" {
  export AGENT_QUEUE_PR_CACHE="$SANDBOX/pr-cache"
  gh_script "cat \"$SANDBOX/pr-\$3\""
  echo MERGED > "$SANDBOX/pr-8"
  "$AQ" add --project game --slug proof "dropped on a PR"
  run "$AQ" drop proof --done-by Org/game#8 --why "its P3 did the change"
  assert_success
  run --separate-stderr "$AQ" restore proof
  assert_success
  [[ "$stderr" == *"warning: proof was dropped on evidence (done by Org/game#8: its P3 did the change)"* ]]
  f="$(item queued proof)"
  [ -z "$(field "$f" cancel_as)" ]
  [ "$(field "$f" note)" = "restored from a drop as done: done by Org/game#8: its P3 did the change" ]
}

@test "restore of a --dup-of drop warns the same; a plain --as done drop with other words does not" {
  "$AQ" add --project game --slug twin "the live twin"
  "$AQ" add --project game --slug dup "dropped as a duplicate"
  "$AQ" add --project game --slug hand "done by hand"
  run "$AQ" drop dup --dup-of twin --why "same change"
  assert_success
  run "$AQ" drop hand --as done --why "done by hand last week"
  assert_success
  run --separate-stderr "$AQ" restore dup
  assert_success
  [[ "$stderr" == *"warning: dup was dropped on evidence (duplicate of twin: same change)"* ]]
  run --separate-stderr "$AQ" restore hand
  assert_success
  [ -z "$stderr" ]
}

@test "restore refuses an active item and a close that was not a drop, and warns of nothing" {
  "$AQ" add --project game --slug act "still queued"
  run --separate-stderr "$AQ" restore act
  assert_failure
  [[ "$stderr" == *"act is still active: nothing to restore"* ]]
  "$AQ" add --project game --slug fin "failed"
  "$AQ" move fin done --status failed >/dev/null
  run --separate-stderr "$AQ" restore fin
  assert_failure
  [[ "$stderr" == *"closed failed, not dropped"* ]]
  [ -n "$(done_item fin)" ]
}

# ar-10978: a bare drop from a script said only that it needs --why; it now names the form to run.
@test "a bare drop or move cancelled from a script names the drop form that closes it" {
  "$AQ" add --project game --from shepherd --slug bare "bare"
  AGENT_QUEUE_ITEM=sweeper run "$AQ" drop bare
  assert_failure
  assert_output --partial 'agent-queue drop <slug> --why "<reason>"'
  assert_output --partial "--dup-of <live twin> | --done-by <owner/repo#N>"
  AGENT_QUEUE_ITEM=sweeper run "$AQ" move bare done --status cancelled
  assert_failure
  assert_output --partial 'agent-queue drop <slug> --why "<reason>"'
  [ -n "$(item queued bare)" ]
}
