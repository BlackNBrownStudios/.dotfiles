#!/usr/bin/env bats
# The held-Tasks invariant end to end (plan ar-10439 P4): the real notes against a sandbox sheet, so a held writer's
# row is proven off the board's rows, and a held row written onto Tasks by hand fails `agent-queue held-tasks`. The
# rows the fixture builds are this sandbox's own; no live board is read. The CI rust job builds notes and sets
# NOTES_BIN; without it every case skips. The setup is common.bash beside it.
# shard-seconds: 8

load 'common'

# real_notes -- the built notes on PATH and a game project (code gm) with an empty Tasks: sets $sheet. Skips with no NOTES_BIN.
real_notes() {
  [ -n "${NOTES_BIN:-}" ] || skip "NOTES_BIN names no built notes"
  ln -sf "$NOTES_BIN" "$SANDBOX/bin/notes"
  local dir="$HOME/.notes/lab/projects/current/game"
  sheet="$dir/README.md"
  mkdir -p "$dir" "$HOME/.config/notes"
  : >"$dir/summary.md"
  printf 'vault = "~/.notes"\n[profile.personal]\nroot = "~/.notes/lab"\n' >"$HOME/.config/notes/config.toml"
  printf '%s\n' '# game' '' 'Version: v1.0.0 #beta' '' '## Inbox' '' '## Tasks' '' >"$sheet"
  jq -n --arg r "$REPO" '{paths: {($r): "game"}, trackers: {game: {code: "gm", lab: "personal"}}}' >"$AGENT_QUEUE_PROJECT_MAP"
  export PROJECT_MAP_FILE="$AGENT_QUEUE_PROJECT_MAP" NOTES_CONFIG="$HOME/.config/notes/config.toml" NOTES_NO_LAB_REFRESH=1
  # The caller's own item would send a filed row to the outbox as its follow-up: a test sets it, never inherits it.
  unset NOTES_PROFILE AGENT_QUEUE_ITEM
}

# row <title> -- an agent row with its brief, filed by the real notes as a person files it (a runner's goes to the
# outbox): ids run gm-1, gm-2, ...
row() {
  AGENT_CALLER_FAKE='{"kind":"human"}' notes --profile personal ptask game --owner agent add --detail "goal: $1 works" --detail 'check: its test passes' -- "$1 #size/s" >/dev/null
}

# ids <section> -- the ids `notes board --json --waiting` lists in rows or waiting, one line.
ids() { notes board --json --waiting | jq -r --arg s "$1" '[.[$s][]?.id] | join(" ")'; }

@test "end to end: a return re-gates the row after it into Waiting, off the board's rows, and it comes back once only when its gate clears" {
  real_notes
  row 'fix(menu): the back button'
  row 'feat(menu): the settings page'
  "$AQ" add --project game --from shepherd --slug ra "a"
  legacy rb "after: ra" --project game --from shepherd "b"
  "$AQ" set ra row=game:gm-1
  "$AQ" set rb row=game:gm-2
  CLAUDE_CODE_SESSION_ID=sess-9 run "$AQ" return ra --why "out of focus"
  assert_success
  # The held writer's row is in Waiting with its gate and brief, and no board view lists it.
  assert_equal "$(ids rows)" gm-1
  assert_equal "$(ids waiting)" gm-2
  awk '/^## Waiting/ { w = 1 } /^## Tasks/ { w = 0 } w' "$sheet" | grep -q 'settings page .*#after/gm-1' || fail "gm-2 is not waiting on gm-1: $(cat "$sheet")"
  grep -qxF '  goal: feat(menu): the settings page works' "$sheet" || fail "the brief was lost: $(cat "$sheet")"
  run notes --profile personal ptask game --owner agent list
  refute_output --partial 'settings page'
  run "$AQ" held-tasks
  assert_success
  assert_output --partial 'held-tasks: no Tasks row waits on an after, at or ask gate'

  # Its gate still holds (gm-1 is open), so a release pass moves nothing.
  run "$AQ" release-waiting
  assert_success
  assert_equal "$(ids waiting)" gm-2

  # gm-1 closes: the next pass releases gm-2 whole onto Tasks, and a second pass moves it no further.
  notes --profile personal ptask game --owner agent "done" gm-1 --proof pr:o/r#42 >/dev/null
  run "$AQ" release-waiting
  assert_success
  assert_output 'released game gm-2: its gates cleared'
  assert_equal "$(ids waiting)" ''
  [[ " $(ids rows) " == *" gm-2 "* ]] || fail "gm-2 is not on Tasks: $(cat "$sheet")"
  run "$AQ" release-waiting
  assert_success
  assert_output ''
  [ "$(grep -c 'id:gm-2 ' "$sheet")" = 1 ] || fail "gm-2 was written twice: $(cat "$sheet")"
  grep -qxF '  goal: feat(menu): the settings page works' "$sheet" || fail "the brief was lost: $(cat "$sheet")"
  run "$AQ" held-tasks
  assert_success
}

@test "end to end: a held row written onto Tasks by hand fails held-tasks, naming its row and gate; cleared gates pass, an unread board is no pass" {
  real_notes
  row 'fix(menu): the back button'
  mkdir -p "$HOME/.agent/asks/game"
  printf 'status: pending\n' >"$HOME/.agent/asks/game/Zz9.md"
  # Past every writer: the rows go straight under ## Tasks, as a writer that skipped `ptask wait` would leave them.
  awk '{ print } $0 == "## Tasks" {
    print "- [ ] fix(menu): waits on a row #after/gm-1 <!-- id:gm-7 -->"
    print "- [ ] fix(menu): waits on a time #at/2359 <!-- id:gm-8 -->"
    print "- [ ] fix(menu): waits on an ask #ask/Zz9 <!-- id:gm-9 -->"
  }' "$sheet" >"$sheet.new" && mv "$sheet.new" "$sheet"
  # The board's own rows list them: the check reads the physical Tasks, not a view that hides them.
  for id in gm-7 gm-8 gm-9; do [[ " $(ids rows) " == *" $id "* ]] || fail "$id is not a board row: $(ids rows)"; done
  run "$AQ" held-tasks
  assert_failure 1
  assert_line --partial 'game gm-7: a Tasks row held by #after/gm-1'
  assert_line --partial 'game gm-8: a Tasks row held by #at/2359 (pending)'
  assert_line --partial 'game gm-9: a Tasks row held by #ask/Zz9 (pending)'
  refute_line --partial 'game gm-1:'

  # NEGATIVE CONTROL: the same rows with every gate clear pass.
  notes --profile personal ptask game --owner agent "done" gm-1 --proof pr:o/r#42 >/dev/null
  sed -i 's|#at/2359|#at/1100|' "$sheet"
  printf 'status: answered\n' >"$HOME/.agent/asks/game/Zz9.md"
  run "$AQ" held-tasks
  assert_success
  assert_output --partial 'held-tasks: no Tasks row waits on an after, at or ask gate'

  # A board that cannot be read is exit 2, never a clean board.
  printf '#!/usr/bin/env bash\nexit 1\n' >"$SANDBOX/bin/notes.fail"
  chmod +x "$SANDBOX/bin/notes.fail"
  mv "$SANDBOX/bin/notes.fail" "$SANDBOX/bin/notes"
  run "$AQ" held-tasks
  assert_failure 2
  assert_output --partial 'held-tasks: unreadable'
}
