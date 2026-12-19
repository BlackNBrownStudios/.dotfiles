#!/usr/bin/env bats
# agent-queue list --json --brief and --keys (ar-9435): the two cuts of a listing a reader that reads no body takes.
# --brief leaves the first line of each task, the lines that order it and its last Blocked heading; --keys leaves the
# header keys it names, with state and file, and derives `by` and `row` as a full listing does.
# shard-seconds: 4

load 'common'

# <slug> <origin>: an item with a three-line body, a phase line and a Blocked heading, started by <origin>.
body_item() {
  "$AQ" add --project game --slug "$1" --from board:game:g1 $'first line\nsecond line\nPhase 2 of the plan /home/x/plans/p.md: build it\n## Blocked on the ask\nlast line'
  local f; f="$(item queued "$1")"
  awk -v o="$2" '/^---$/ && !d { print "origin: " o; d = 1 } { print }' "$f" > "$f.new" && mv "$f.new" "$f"
}

@test "list --json --brief gives every field of the full listing but a task cut to its first line and the lines the order and hold read" {
  body_item b run
  "$AQ" add --project game --slug plain "one line"
  full="$("$AQ" list --json --state queued)"
  brief="$("$AQ" list --json --state queued --brief)"
  [ "$(jq -S 'del(.task)' <<<"$full" | jq -s .)" = "$(jq -S 'del(.task)' <<<"$brief" | jq -s .)" ]
  [ "$(jq -r 'select(.slug == "b") | .task' <<<"$brief")" = $'first line\nPhase 2 of the plan /home/x/plans/p.md: build it\n## Blocked on the ask' ]
  [ "$(jq -r 'select(.slug == "plain") | .task' <<<"$brief")" = "one line" ]
  # the hold a body's Blocked heading sets is the full listing's
  [ "$(jq -r 'select(.slug == "b") | .hold' <<<"$brief")" = "$(jq -r 'select(.slug == "b") | .hold' <<<"$full")" ]
  jq -e 'select(.slug == "b") | .hold | startswith("blocked:")' <<<"$brief" >/dev/null
  # negative control: the full listing keeps the body
  jq -e 'select(.slug == "b") | .task | contains("last line")' <<<"$full" >/dev/null
  [ "$(jq -r .slug <<<"$full")" = "$(jq -r .slug <<<"$brief")" ]
}

@test "list --json --keys keeps the named header keys with state and file, and derives by and row only when named" {
  body_item k run
  run "$AQ" list --json --state queued --keys slug,project
  assert_success
  [ "$(jq -c 'keys' <<<"$output")" = '["file","project","slug","state"]' ]
  run "$AQ" list --json --state queued --keys slug,by,row
  assert_success
  [ "$(jq -cS 'del(.file)' <<<"$output")" = '{"by":"dispatch","row":"game:g1","slug":"k","state":"queued"}' ]
  # what the full listing says of those keys
  [ "$("$AQ" list --json --state queued | jq -c '{slug, by, row}')" = '{"slug":"k","by":"dispatch","row":"game:g1"}' ]
  # no body, hold or comments in a keys listing
  run "$AQ" list --json --state queued --keys slug
  refute_output --partial task
  refute_output --partial hold
}

@test "list --keys and --brief are --json options" {
  run "$AQ" list --keys slug
  assert_failure
  assert_output --partial "--json alone"
  run "$AQ" list --brief
  assert_failure
}

@test "show prints the state line, the file line with the item's path, then the file's own lines" {
  body_item s run
  f="$(item queued s)"
  run "$AQ" show s
  assert_success
  [ "${lines[0]}" = "state: queued" ]
  [ "${lines[1]}" = "file: $f" ]
  [ "${lines[2]}" = "slug: s" ]
}
