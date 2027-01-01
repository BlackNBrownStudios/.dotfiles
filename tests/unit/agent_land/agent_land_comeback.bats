#!/usr/bin/env bats
# agent-land: the comeback gate (land/gate/comeback.rs): a red item whose red an earlier merged PR fixed needs a
# "Came back: #N" line naming that PR and a test or check its diff adds to. gh, git and notes are stubbed (common.bash);
# the queue is the real agent-queue on the sandbox's store. head.files is what `git diff --name-only` prints, hunks.head
# what `git diff -U0` does, msg.<range> the branch's commit messages.

load 'common'

RED='fix(unit): x.service failed: exit-code'

# red_item <state dir> <slug> <queued, days ago> [key: value]...: an item of the red RED
red_item() {
  local dir=$AGENT_QUEUE_DIR/$1 slug=$2 at; at=$(date -u -d "-$3 days" +%FT%TZ); shift 3
  mkdir -p "$dir"
  {
    printf 'slug: %s\nproject: dotfiles\nmode: oneshot\npriority: low\nfrom: human\nagent: claude\ntags: red unit\ntitle: %s\nqueued: %s\nstarted: %s\n' "$slug" "$RED" "$at" "$at"
    [ $# -eq 0 ] || printf '%s\n' "$@"
    printf -- '---\n%s\n' "$RED"
  } >"$dir/$(date -u -d "$at" +%Y%m%d-%H%M%S)-$slug.md"
}

# fixed_before: #7 of the same repo fixed RED two days ago
fixed_before() {
  red_item "done/$(date -d '-3 days' +%F)" first 3 'status: ok' 'pr: o/r#7' 'merged: abc1234' "finished: $(date -u -d '-2 days' +%FT%TZ)"
}

no_merge() { run grep -c 'pr checks\|pr merge' "$LOG"; assert_output 0; }

@test "comeback: a second fix of one red is refused before the checks with no Came back: line and no test, naming the first" {
  fixed_before
  red_item running again 1
  printf 'src/a.sh\n' >"$NOTES_FIXTURE/head.files"
  run "$LAND" 42 --item again
  assert_failure 1
  assert_output --partial 'comeback failed: this red came back: o/r#7 (first) fixed it, finished '
  assert_output --partial 'add a line "Came back: o/r#7" in the PR body'
  assert_output --partial ', and a test or check in the diff'
  no_merge
}

@test "comeback: the line with no test is refused, and the line with a test lands" {
  fixed_before
  red_item running again 1
  printf 'The change.\nRemoved: none, a test body\nCame back: #7, it missed the retry\n' >"$NOTES_FIXTURE/body"
  printf 'src/a.sh\n' >"$NOTES_FIXTURE/head.files"
  printf '@@ -1 +1 @@\n-a\n+b\n' >"$NOTES_FIXTURE/hunks.head"
  run "$LAND" 42 --item again
  assert_failure 1
  assert_output --partial 'then add a test or check in the diff'
  no_merge

  printf 'src/a.sh\ntests/unit/a.bats\n' >"$NOTES_FIXTURE/head.files"
  run "$LAND" 42 --item again
  assert_success
  assert_line 'comeback: names o/r#7, adds to tests/unit/a.bats'
  assert_output --partial 'merge: #42 MERGED'
}

@test "comeback: a first fix lands untouched" {
  red_item running again 1
  printf 'src/a.sh\n' >"$NOTES_FIXTURE/head.files"
  run "$LAND" 42 --item again
  assert_success
  assert_line 'comeback: no earlier merged fix of this red'
  assert_output --partial 'merge: #42 MERGED'
}

@test "comeback: a PR that only reverts lands with neither" {
  fixed_before
  red_item running again 1
  printf 'src/a.sh\n' >"$NOTES_FIXTURE/head.files"
  printf 'Revert "x"\n\nThis reverts commit abc1234.\n\0' >"$NOTES_FIXTURE/msg.5eedbase5eedbase..HEAD"
  run "$LAND" 42 --item again
  assert_success
  assert_line 'comeback: this PR only reverts'
}

@test "comeback: an item not tagged red is not asked" {
  fixed_before
  red_item running again 1
  sed -i 's/^tags: .*/tags: unit/' "$AGENT_QUEUE_DIR"/running/*-again.md
  run "$LAND" 42 --item again
  assert_success
  refute_output --partial 'comeback:'
}
