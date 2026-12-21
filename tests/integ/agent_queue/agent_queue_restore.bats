#!/usr/bin/env bats
# agent-queue restore: a dropped item back on the queue, and the warning when the drop was on evidence.
# Everything lives in the sandbox HOME; tmux is the recording stub. The setup and fixtures are in common.bash beside it.
# shard-seconds: 4 (one test file of a few agent-queue calls, like agent_queue_comment.bats)

load 'common'

# ar-10978: restore had no test, and a drop on evidence (a merged PR, a live twin) lost it silently.
@test "restore puts a drop back on the queue; a drop on evidence warns that the evidence is kept in note: only" {
  export AGENT_QUEUE_PR_CACHE="$SANDBOX/pr-cache"
  gh_script "cat \"$SANDBOX/pr-\$3\""
  echo MERGED > "$SANDBOX/pr-8"
  "$AQ" add --project game --slug word "dropped on a word"
  "$AQ" add --project game --slug proof "dropped on a PR"
  run "$AQ" drop word --why "not needed"
  assert_success
  run "$AQ" drop proof --done-by Org/game#8 --why "its P3 did the change"
  assert_success
  [ "$(field "$(done_item proof)" cancel_as)" = done ]

  # A drop on a word restores to queued with its drop stamps gone, its note naming the drop, and no warning.
  run --separate-stderr "$AQ" restore word --why "needed after all"
  assert_success
  assert_output --partial "word: done -> queued (restored)"
  [ -z "$stderr" ]
  f="$(item queued word)"
  [ "$(field "$f" status)" = queued ]
  [ -z "$(field "$f" cancel_why)" ]
  [ "$(field "$f" note)" = "restored from a drop: not needed: needed after all" ]

  # A drop on evidence restores too, and says on stderr what the restore takes off its header.
  run --separate-stderr "$AQ" restore proof
  assert_success
  [[ "$stderr" == *"warning: proof was dropped on evidence (done by Org/game#8: its P3 did the change)"* ]]
  f="$(item queued proof)"
  [ -z "$(field "$f" cancel_as)" ]
  [ "$(field "$f" note)" = "restored from a drop as done: done by Org/game#8: its P3 did the change" ]

  # NEGATIVE CONTROL: an active item, and an item that closed failed, are no drop to restore.
  run "$AQ" restore word
  assert_failure; assert_output --partial "word is still active: nothing to restore"
  "$AQ" add --project game --slug fin "finished"
  "$AQ" move fin done --status failed >/dev/null
  run "$AQ" restore fin
  assert_failure; assert_output --partial "closed failed, not dropped"
}

# ar-10978: a bare drop from a script said only that it needs --why; it now names the form to run.
@test "a bare drop from a script names the drop form that closes it" {
  "$AQ" add --project game --from shepherd --slug bare "bare"
  AGENT_QUEUE_ITEM=sweeper run "$AQ" drop bare
  assert_failure
  assert_output --partial 'agent-queue drop <slug> --why "<reason>"'
  assert_output --partial "--dup-of <live twin> | --done-by <owner/repo#N>"
  [ -n "$(item queued bare)" ]
}
