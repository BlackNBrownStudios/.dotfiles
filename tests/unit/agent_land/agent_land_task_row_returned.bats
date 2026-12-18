#!/usr/bin/env bats
# agent-land: a PR body's Task: row whose last item was returned unfinished, landed by another item (the stranded-PR
# sweep's adopt item), goes back to open with the PR noted instead of being linked and closed (ar-10399).
# gh, git and notes are stubbed; every call lands in calls.log in order. The setup and fixtures are in common.bash beside it.

load 'common'

NOTE='PR o/r#42 landed part of this; check the goal'

# returned_phase <slug> <row id>: a phase item on that dotfiles row, returned unfinished as reap returns one, its own
# board calls (return un-starts the row) cleared from the log so each test reads only the landing's.
returned_phase() {
  item "$1" "board:dotfiles:$2" agent personal
  agent-queue return "$1" --why "session dotfiles-agent-9 ended on ask hSxXoj: its board row waits on that ask" >/dev/null
  run agent-queue show "$1" --json
  assert_output --partial '"end_reason":"returned"'
  : >"$LOG"
}

board_rows() {
  jq -n '{rows: [{profile: "personal", project: "dotfiles", owner: "agent", id: "ar-1", state: "doing"},
    {profile: "personal", project: "dotfiles", owner: "agent", id: "ar-9", state: "doing"}]}' >"$NOTES_FIXTURE/board.json"
}

@test "the sweep's item lands a returned phase's PR: its Task: row goes back to open with the PR noted, its own row closes" {
  returned_phase p83 ar-1
  item pr-o-r-42 'board:dotfiles:ar-9' agent personal
  board_rows
  printf 'The change.\nTask: ar-1\n' >"$NOTES_FIXTURE/body"
  run "$LAND" 42 --item pr-o-r-42
  assert_success
  assert_line "item-row: Task: ar-1 is the row of p83, returned unfinished, so it is not linked: once #42 merges it goes back to open with \"$NOTE\""
  assert_line 'board: closed "ar-9" with pr:o/r#42 commit:fedcba987654'
  assert_line 'board: "ar-1" back to open, its item p83 was returned unfinished'
  assert_line "board: \"ar-1\" noted \"$NOTE\""
  assert_line 'landed #42'
  run board_calls
  assert_output --partial 'notes --profile personal ptask dotfiles --owner agent unstart ar-1'
  assert_output --partial "notes --profile personal ptask dotfiles --owner agent edit ar-1 --detail $NOTE"
  refute_output --partial 'done ar-1'
  refute_output --partial 'run ar-1'
}

@test "an item with no row does not link a returned phase's Task: row, and a row that already notes the PR is noted once" {
  returned_phase p83 ar-1
  item pr-o-r-42
  jq -n --arg n "$NOTE" '{rows: [{profile: "personal", project: "dotfiles", owner: "agent", id: "ar-1", state: "open", details: [$n]}]}' >"$NOTES_FIXTURE/board.json"
  printf 'The change.\nTask: ar-1\n' >"$NOTES_FIXTURE/body"
  run "$LAND" 42 --item pr-o-r-42
  assert_success
  assert_line 'board: "ar-1" already notes #42'
  assert_line 'landed #42'
  run board_calls
  assert_output --partial 'notes --profile personal ptask dotfiles --owner agent unstart ar-1'
  refute_output --partial ' edit '
  refute_output --partial 'done ar-1'
  run jq -r '.row // ""' <<<"$(agent-queue show pr-o-r-42 --json)"
  assert_output ''
}

@test "a returned row another open item works now is noted and left as it is" {
  returned_phase p83 ar-1
  item p83-again 'board:dotfiles:ar-1' agent personal
  item pr-o-r-42 'board:dotfiles:ar-9' agent personal
  board_rows
  printf 'The change.\nTask: ar-1\n' >"$NOTES_FIXTURE/body"
  run "$LAND" 42 --item pr-o-r-42
  assert_success
  assert_line 'board: "ar-1" left as is, p83-again works it now'
  assert_line "board: \"ar-1\" noted \"$NOTE\""
  run board_calls
  refute_output --partial 'unstart ar-1'
  refute_output --partial 'done ar-1'
}

@test "a Task: row whose last item was closed, not returned, links and closes as before" {
  item p83 'board:dotfiles:ar-1' agent personal
  agent-queue move p83 done --status cancelled --why "dropped by hand" >/dev/null
  item tidy-loader
  board_rows
  printf 'The change.\nTask: ar-1\n' >"$NOTES_FIXTURE/body"
  run "$LAND" 42 --item tidy-loader
  assert_success
  refute_line --partial 'returned unfinished'
  assert_line 'board: closed "ar-1" with pr:o/r#42 commit:fedcba987654'
  run board_calls
  refute_output --partial 'unstart ar-1'
  refute_output --partial ' edit '
}
