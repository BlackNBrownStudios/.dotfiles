#!/usr/bin/env bats
# inbox-epics.sh: a row keeps an #of/ only when it names an open epic of the row's own project.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  sandbox_init basic
  # shellcheck source=/dev/null
  . "$REPO_ROOT/.local/lib/inbox-epics.sh"
  BOARD='{"rows": [
    {"id": "gm-1", "project": "game", "type": "epic", "state": "open", "text": "epic(ui): menus"},
    {"id": "gm-2", "project": "game", "type": "epic", "state": "done", "text": "epic(ui): old"},
    {"id": "gm-3", "project": "game", "type": "fix", "state": "open", "text": "fix(ui): a row"},
    {"id": "ap-1", "project": "app", "type": "epic", "state": "doing", "text": "epic(api): auth"},
    {"id": null, "project": "app", "type": "epic", "state": "open", "text": "epic(api): no id"}]}'
  EPICS="$(epics_open "$BOARD")"
}

@test "only open epics with an id are listed" {
  assert_equal "$EPICS" "$(printf 'gm-1\tgame\tepic(ui): menus\nap-1\tapp\tepic(api): auth')"
  assert_equal "$(epics_of app "$EPICS")" "$(printf 'ap-1\tapp\tepic(api): auth')"
}

@test "own_parent names the line's own #of/ only when it is an open row of the project" {
  run own_parent 'feat(ui): a child #of/gm-3 #size/s' game "$BOARD"
  assert_success
  assert_output 'gm-3'
  run own_parent 'feat(ui): a child #of/gm-1' game "$BOARD"
  assert_output 'gm-1'
  for id in gm-2 gm-404 ap-1; do
    run own_parent "feat(ui): a child #of/$id" game "$BOARD"
    assert_failure
    assert_output ''
  done
  run own_parent 'feat(ui): no parent at all' game "$BOARD"
  assert_failure
}

@test "row_checked files a split's rows under the line's own parent, over the model's epic or none" {
  local line='feat(ui): the stage cells #of/gm-3 #agent'
  run row_checked 'feat(ui): show the cells #size/s #of/gm-1' game "$EPICS" "$line" "$BOARD"
  assert_output 'feat(ui): show the cells #size/s #of/gm-3'
  run row_checked 'feat(ui): show the legend #size/s' game "$EPICS" "$line" "$BOARD"
  assert_output 'feat(ui): show the legend #size/s #of/gm-3'
  # negative controls: an empty row, an epic row, and a line whose #of/ is no open row of the project
  run row_checked '' game "$EPICS" "$line" "$BOARD"
  assert_output ''
  run row_checked 'epic(ui): a new pass #of/gm-1' game "$EPICS" "$line" "$BOARD"
  assert_output 'epic(ui): a new pass #of/gm-1'
  run row_checked 'feat(ui): show the cells #of/gm-1' game "$EPICS" 'a line #of/gm-2' "$BOARD"
  assert_output 'feat(ui): show the cells #of/gm-1'
  run row_checked 'feat(ui): show the cells #of/gm-3' game "$EPICS" 'a line' "$BOARD"
  assert_output 'feat(ui): show the cells'
}

@test "row_checked drops a retired #pts/ the model wrote and files the row" {
  run row_checked 'feat(ui): show the cells #pts/3 #size/m' game "$EPICS" 'feat(ui): the cells #pts/5' "$BOARD"
  assert_output 'feat(ui): show the cells #size/m'
  # negative control: a row with no #pts/ is untouched
  run row_checked 'feat(ui): show the cells #size/m' game "$EPICS" 'feat(ui): the cells' "$BOARD"
  assert_output 'feat(ui): show the cells #size/m'
}

@test "row_checked keeps the line's #after/ on every row, and each row its own #size/ (ar-5551)" {
  local line='feat(ui): the stage cells #of/gm-3 #size/l #after/gm-9 #agent'
  run row_checked 'feat(ui): show the cells #size/m' game "$EPICS" "$line" "$BOARD"
  assert_output 'feat(ui): show the cells #size/m #of/gm-3 #after/gm-9'
  run row_checked 'feat(ui): show the legend #size/s' game "$EPICS" "$line" "$BOARD"
  assert_output 'feat(ui): show the legend #size/s #of/gm-3 #after/gm-9'
  # negative controls: a gate the row already has is not doubled, and an empty row stays empty
  run row_checked 'feat(ui): show the cells #after/gm-9' game "$EPICS" "$line" "$BOARD"
  assert_output 'feat(ui): show the cells #after/gm-9 #of/gm-3'
  run row_checked '' game "$EPICS" "$line" "$BOARD"
  assert_output ''
}

@test "row_checked keeps the line's #at/, #pr/ and #hold/ gates, which the model's row leaves out (ar-11238)" {
  local line='fix(ci): own the entry to its end #at/2026-12-26/0900 #pr/org/repo/12 #hold/forge #agent'
  run row_checked 'fix(ci): prove the budget green #size/s' game "$EPICS" "$line" "$BOARD"
  assert_output 'fix(ci): prove the budget green #size/s #at/2026-12-26/0900 #pr/org/repo/12 #hold/forge'
  # negative controls: a gate the row has is not doubled, and words that only name the tag are no gate
  run row_checked 'fix(ci): b #at/2026-12-26/0900' game "$EPICS" 'fix(ci): b #at/2026-12-26/0900' "$BOARD"
  assert_output 'fix(ci): b #at/2026-12-26/0900'
  run row_checked 'fix(ci): b' game "$EPICS" 'fix(ci): a row drops its #at/<date> or #at/. gate' "$BOARD"
  assert_output 'fix(ci): b'
}

@test "row_checked keeps the line's #needs/, so its row starts only where it can run (ar-11375)" {
  run row_checked 'check(deploy): read the pods #normal' game "$EPICS" '#agent #from/x-1 check(deploy): read the pods #high #at/2026-12-26/0900 #needs/cluster' "$BOARD"
  assert_output 'check(deploy): read the pods #normal #at/2026-12-26/0900 #needs/cluster'
  # negative control: words that only name the tag
  run row_checked 'fix(ci): b' game "$EPICS" 'fix(ci): a row drops its #needs/<x> or #needs/ tag, not `#needs/cluster`' "$BOARD"
  assert_output 'fix(ci): b'
}

@test "row_checked copies a gate only in its reader's whole form, never one a code span quotes (ar-11238)" {
  # The writer refuses a dateless or hourless #at/, and a #hold/ that is only quoted would hold the row.
  local bad
  for bad in '#at/2026-12-26' '#at/2026-13-01/0900' '#at/2500' '#pr/12' '#pr/org/repo' '#hold/' '`#hold/forge`' '`wait #hold/forge`' '`#at/0900 or #pr/o/r/1`'; do
    run row_checked 'fix(ci): b' game "$EPICS" "fix(ci): a row names $bad in its words" "$BOARD"
    assert_output 'fix(ci): b'
  done
  # negative control: a whole gate that ends a clause is kept, without the punctuation
  run row_checked 'fix(ci): b' game "$EPICS" 'fix(ci): wait (#pr/org/my.repo/12 #hold/forge), then #at/2026-12-26/0900, or #at/0930.' "$BOARD"
  assert_output 'fix(ci): b #hold/forge #at/2026-12-26/0900 #at/0930'
}

@test "with_reason prices a row by its reason, and an epic gets the reason alone (ar-11141)" {
  REASONS_TSV="$BATS_TEST_TMPDIR/reasons.tsv"
  printf 'red-main\thigh\tm\n' >"$REASONS_TSV"
  # a row that only mentions an epic is no epic
  run with_reason 'fix(notes): file an epic(x) title as a row #normal' '#why/red-main'
  assert_output 'fix(notes): file an epic(x) title as a row #why/red-main #high'
  run with_reason '#agent epic(ui): menus #normal' '#why/red-main'
  assert_output '#agent epic(ui): menus #why/red-main'
  run with_reason 'epic(ui): menus' '#why/red-main'
  assert_output 'epic(ui): menus #why/red-main'
}

@test "unparented: a new epic is for a row with no parent" {
  run unparented 'fix(ui): a #of/gm-3' 'fix(ui): b'
  assert_success
  run unparented 'fix(ui): a #of/gm-3' 'fix(ui): b #size/s #of/gm-1'
  assert_failure
  run unparented
  assert_failure
}

@test "a row keeps an open epic of its project, tags in place" {
  run epic_checked 'fix(ui): a bug #size/s #of/gm-1 #high' game "$EPICS"
  assert_output 'fix(ui): a bug #size/s #of/gm-1 #high'
}

@test "an invented, closed, non-epic or other project's parent comes off and the words stay" {
  for id in gm-404 gm-2 gm-3 ap-1; do
    run epic_checked "fix(ui): a bug #of/$id #size/s" game "$EPICS"
    assert_output 'fix(ui): a bug #size/s'
  done
}

@test "a row with no #of/ and a word that globs pass through, with no epics at all too" {
  run epic_checked 'fix(ui): the * menu' game ''
  assert_output 'fix(ui): the * menu'
  run epic_known gm-1 game ''
  assert_failure
  run epic_known '' game "$EPICS"
  assert_failure
}

@test "reparent_args: tag re-parents only an unparented row or one under its standing epic, onto a feature epic" {
  local epics
  epics="$(printf 'gm-1\tgame\tepic(ui): menus\ngm-5\tgame\tepic(ui): ui to standard\ngm-6\tgame\tepic(ci): ci to standard\nap-1\tapp\tepic(api): auth')"
  run reparent_args game '' gm-1 "$epics"
  assert_output $'--add\nof/gm-1'
  run reparent_args game '' gm-5 "$epics"
  assert_output $'--add\nof/gm-5'
  run reparent_args game gm-5 gm-1 "$epics"
  assert_output $'--remove\nof/gm-5\n--add\nof/gm-1'
  # negative controls: the same parent, a standing pick over a standing parent, a chosen parent
  # (a feature epic, or a split's row that is no epic), a pick that is no open epic of the project
  for args in 'gm-1 gm-1' 'gm-5 gm-6' 'gm-1 gm-5' 'gm-3 gm-1' ' gm-404' ' ap-1' 'gm-5 '; do
    run reparent_args game "${args%% *}" "${args#* }" "$epics"
    assert_failure
    assert_output ''
  done
}

@test "parent_word and no_parent read and strip the #of/ words, other tags in place" {
  assert_equal "$(parent_word 'fix(ui): a bug #of/gm-1 #size/s #of/gm-5')" gm-5
  assert_equal "$(parent_word 'fix(ui): a bug #size/s')" ''
  assert_equal "$(no_parent 'fix(ui): a bug #of/gm-1 #size/s #of/gm-5')" 'fix(ui): a bug #size/s'
}

@test "row_checked completes a truncated #why/ slug to its reason, so notes does not refuse the row (ar-8464)" {
  local line='fix(ui): the cells flicker #agent'
  run row_checked 'fix(ui): the cells flicker #why/runtim' game "$EPICS" "$line" "$BOARD"
  assert_output 'fix(ui): the cells flicker #why/runtime-fault'
  run row_checked 'fix(ui): the cells flicker #why/ru #size/s' game "$EPICS" "$line" "$BOARD"
  assert_output 'fix(ui): the cells flicker #why/runtime-fault #size/s'
  run row_checked 'fix(ui): the cells flicker #why/runtime_fault' game "$EPICS" "$line" "$BOARD"
  assert_output 'fix(ui): the cells flicker #why/runtime-fault'
  # the model's cut at 150 characters lands inside the slug
  local long cut
  long="fix(ui): $(printf 'x%.0s' {1..130}) #why/runtime-fault"
  cut="$(cut -c1-150 <<<"$long")"
  run row_checked "$cut" game "$EPICS" "$line" "$BOARD"
  assert_output "${cut%#why/*}#why/runtime-fault"
}

@test "row_checked drops a #why/ slug that names no one reason, and the line's own reason takes its place (ar-8464)" {
  # negative controls: an ambiguous prefix (fault, feature, firing-alert), an unknown slug, a full slug kept
  run row_checked 'fix(ui): a #why/f' game "$EPICS" 'fix(ui): a #why/requested #agent' "$BOARD"
  assert_output 'fix(ui): a #why/requested #high'
  run row_checked 'fix(ui): a #why/no-such-reason' game "$EPICS" 'fix(ui): a #agent' "$BOARD"
  assert_output 'fix(ui): a'
  run row_checked 'fix(ui): a #why/fault' game "$EPICS" 'fix(ui): a #why/requested' "$BOARD"
  assert_output 'fix(ui): a #why/fault'
}

@test "row_checked drops a #why/ cut at the slash, never completes to a verify-pass-only reason, and checks the line's own slug (ar-8464)" {
  run row_checked 'fix(ui): a #why/' game "$EPICS" 'fix(ui): a #why/requested' "$BOARD"
  assert_output 'fix(ui): a #why/requested #high'
  run row_checked 'fix(ui): a #why/qu' game "$EPICS" 'fix(ui): a #agent' "$BOARD"
  assert_output 'fix(ui): a'
  run row_checked 'fix(ui): a #why/fi' game "$EPICS" 'fix(ui): a #agent' "$BOARD"
  assert_output 'fix(ui): a'
  # the row names none, and the line's own slug is the cut one
  run row_checked 'fix(ui): a' game "$EPICS" 'fix(ui): a #why/runtim' "$BOARD"
  assert_output 'fix(ui): a #why/runtime-fault #high'
  # negative control: the full verify-pass-only slug stays
  run row_checked 'fix(ui): a #why/quick-fault' game "$EPICS" 'fix(ui): a' "$BOARD"
  assert_output 'fix(ui): a #why/quick-fault'
}

@test "row_checked puts the line's reason back with its priority, over the one the model typed (ar-10096)" {
  local line='#agent #from/hc-2207 fix(ci): unity trees go unscheduled #size/m #why/red-main #of/hc-182 #high'
  run row_checked 'fix(ci): unity trees go unscheduled #normal #size/m' home "$EPICS" "$line" "$BOARD"
  assert_output 'fix(ci): unity trees go unscheduled #size/m #why/red-main #high'
  run row_checked 'feat(ui): a menu #HIGH #size/s' game "$EPICS" 'feat(ui): a menu #why/feature #normal' "$BOARD"
  assert_output 'feat(ui): a menu #size/s #why/feature #normal'
  # a cut line slug is completed before its priority is read
  run row_checked 'fix(ui): a #low' game "$EPICS" 'fix(ui): a #why/runtim' "$BOARD"
  assert_output 'fix(ui): a #why/runtime-fault #high'
  # negative controls: a row with no priority gets the reason alone, the model's own reason keeps the
  # model's priority, and a line slug the list does not have changes nothing
  run row_checked 'fix(ui): a #size/s' game "$EPICS" 'fix(ui): a #why/red-main #high' "$BOARD"
  assert_output 'fix(ui): a #size/s #why/red-main #high'
  run row_checked 'fix(ui): a #why/fault #normal' game "$EPICS" 'fix(ui): a #why/red-main #high' "$BOARD"
  assert_output 'fix(ui): a #why/fault #normal'
  run row_checked 'fix(ui): a #normal' game "$EPICS" 'fix(ui): a #why/no-such-reason' "$BOARD"
  assert_output 'fix(ui): a #normal'
}
