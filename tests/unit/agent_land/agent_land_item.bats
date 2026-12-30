#!/usr/bin/env bats
# agent-land: the one item case that needs gh's real output path: a success hint on stderr. The rest run as Rust tests in .local/src/fleet/src/land/run/item/ on the scripted-calls harness.
# gh, git and notes are stubbed; every call lands in calls.log in order. The setup and fixtures are in common.bash beside it.

load 'common'

@test "a hint gh writes to stderr on success reads into no PR field and no attributed file" {
  # gh 2.105 prints an "event listen" hint on every successful pr view and api call; read with the
  # PR's fields it put "hint:" where the state was and stopped the landing at head (2026-11-19).
  touch "$NOTES_FIXTURE/hint"
  export AGENT_QUEUE_PROJECT_MAP="$SANDBOX/map.json"
  jq -n '{paths: {"/x/game": "game"}, trackers: {"arena": {repo: "game", path: "Assets/Arena"}}}' >"$AGENT_QUEUE_PROJECT_MAP"
  item hinted
  sed -i 's/^project: dotfiles$/project: game/' "$AGENT_QUEUE_DIR/running/20261103-100000-hinted.md"
  printf '%s\n' Assets/Arena/A.cs >"$NOTES_FIXTURE/files"
  run "$LAND" 42 --item hinted
  assert_success
  assert_line 'item: hinted done with pr:o/r#42, credited to arena (touches arena)'
  assert_line 'landed #42'
  refute_output --partial 'hint:'
}
