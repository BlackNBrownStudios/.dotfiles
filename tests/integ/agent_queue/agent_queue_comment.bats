#!/usr/bin/env bats
# agent-queue comment (item-comments P1): a dated line in the item's `## Comments` block, returned by show --json as
# `comments` and kept out of `task`, its author, and the readers of the task that must not see it (fm_body, retask).
# shard-seconds: 4

load 'common'

# The body under the header's `---`.
body() { sed '1,/^---$/d' "$1"; }

@test "comment adds a dated line under one Comments block, show --json returns it apart from an unchanged task" {
  "$AQ" add --project game --slug c "fix the lobby" >/dev/null
  before="$("$AQ" show c --json)"
  [ "$(jq -c .comments <<<"$before")" = "[]" ]
  run "$AQ" comment c --by human "keep the old flag"
  assert_success; assert_output "c: commented"
  printf 'and the\nnew one\n' | "$AQ" comment c --by human
  f="$(item queued c)"
  [ "$(grep -c '^## Comments$' "$f")" = 1 ]
  run body "$f"
  assert_line --index 0 "fix the lobby"
  assert_line --regexp '^[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-9]{2}Z human: keep the old flag$'
  assert_line --regexp 'Z human: and the new one$'
  after="$("$AQ" show c --json)"
  [ "$(jq -r .task <<<"$after")" = "fix the lobby" ]
  [ "$(jq -r '[.comments[] | "\(.by)|\(.text)"] | join(",")' <<<"$after")" = "human|keep the old flag,human|and the new one" ]
  jq -e '.comments[0].at | test("^[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9:]{8}Z$")' <<<"$after" >/dev/null
  # Negative control: apart from comments, the item reads as it did before the first comment.
  [ "$(jq -S 'del(.comments)' <<<"$before")" = "$(jq -S 'del(.comments)' <<<"$after")" ]
  [ "$("$AQ" list --json --state queued | jq -r 'select(.slug == "c") | .task')" = "fix the lobby" ]
}

@test "the author is the calling session or item; a caller with neither names it with --by" {
  "$AQ" add --project game --running --slug r "run it" >/dev/null
  CLAUDE_CODE_SESSION_ID=sid-1 "$AQ" comment r "half done"
  AGENT_QUEUE_ITEM=other-item "$AQ" comment r -- "--flags stay text"
  "$AQ" comment r --by human "from a terminal"
  [ "$("$AQ" show r --json | jq -r '[.comments[] | "\(.by)|\(.text)"] | join(",")')" = \
    "sid-1|half done,other-item|--flags stay text,human|from a terminal" ]
  # No session, item or --by, and no terminal on stderr (bats): a script, refused rather than written as the human.
  run "$AQ" comment r "who am i"
  assert_failure; assert_output --partial "needs --by <author>"
  run env CLAUDE_CODE_SESSION_ID=sid-1 "$AQ" comment r --by human "as if"
  assert_failure; assert_output --partial "comment --by is for a caller with no session or item"
  run "$AQ" comment r --by "the human" "x"
  assert_failure; assert_output --partial "--by is one word"
  run "$AQ" comment r --by human "  "
  assert_failure; assert_output --partial "no comment"
  [ "$("$AQ" show r --json | jq '.comments | length')" = 3 ]
  "$AQ" move r done --status ok >/dev/null
  run "$AQ" comment r --by human "too late"
  assert_failure; assert_output --partial "nothing active with slug r"
  run "$AQ" comment nowhere --by human "x"
  assert_failure
}

@test "retask keeps the comments, and a task's own Comments heading with no comment line under it is task text" {
  "$AQ" add --project game --slug t "old words" >/dev/null
  "$AQ" comment t --by human "the human's word"
  "$AQ" retask t "new words" >/dev/null
  run "$AQ" show t --json
  [ "$(jq -r .task <<<"$output")" = "new words" ]
  [ "$(jq -r '.comments[0].text' <<<"$output")" = "the human's word" ]
  printf 'a task\n## Comments\nnone yet\n' | "$AQ" add --project game --slug h >/dev/null
  [ "$("$AQ" show h --json | jq -c '[.task, .comments]')" = '["a task\n## Comments\nnone yet",[]]' ]
  "$AQ" comment h --by human "a real one"
  [ "$("$AQ" show h --json | jq -c '[.task, (.comments | map(.text))]')" = '["a task\n## Comments\nnone yet",["a real one"]]' ]
}
