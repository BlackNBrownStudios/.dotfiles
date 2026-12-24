#!/usr/bin/env bats
# failed-output-note.py: a failed Bash command that filled the read-back limit gets one line of context
# saying its ending is missing; a failure whose ending arrived gets nothing.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  HOOK="$BATS_TEST_DIRNAME/../../.claude/hooks/failed-output-note.py"
  export CLAUDE_CONFIG_DIR="$BATS_TEST_TMPDIR"
  export SETTINGS_REGISTRY="$BATS_TEST_DIRNAME/../fixtures/settings/settings.json" SETTINGS_OVERRIDES="$BATS_TEST_TMPDIR/overrides"
  echo '{"bashOutputMaxChars": 12000}' > "$CLAUDE_CONFIG_DIR/settings.json"
}

# note CHAR KEPT [CUT] [TOOL]: what the hook adds to a failure showing KEPT times CHAR, with Claude Code's
# mark for CUT left-out characters in the middle when CUT is not 0
note() {
  jq -nc --arg c "$1" --argjson n "$2" --argjson cut "${3:-0}" --arg tool "${4:-Bash}" \
    '($c * ($n / 2)) as $half
     | {hook_event_name:"PostToolUseFailure", tool_name:$tool, tool_input:{command:"make"},
        error:("Exit code 1\n" + $half + (if $cut > 0 then "\n\n... [\($cut) characters truncated] ...\n\n" else "" end) + $half)}' \
    | python3 "$HOOK"
}

@test "a failure that filled the limit is told its ending is missing" {
  # the sizes of a live 20,000-character failure on 2026-12-23
  run note x 9988 2012
  assert_success
  assert_output --partial '"hookEventName": "PostToolUseFailure"'
  assert_output --partial 'failed-output-note: this command printed at least the 12,000 bytes'
}

@test "the limit is bytes: two-byte text fills it with no mark in the output" {
  run note é 6000
  assert_output --partial 'failed-output-note: '
}

@test "negative control: a middle-only cut, a short failure and another tool get nothing" {
  run note x 9988 1612
  assert_output ''
  run note x 5000
  assert_output ''
  run note x 9988 2012 Read
  assert_output ''
}

@test "off, no cap, no settings file and a bad payload print nothing" {
  printf 'hook.failed-output-note.MODE|off||\n' > "$SETTINGS_OVERRIDES"
  run note x 9988 2012
  assert_output ''
  rm "$SETTINGS_OVERRIDES"
  echo '{}' > "$CLAUDE_CONFIG_DIR/settings.json"
  run note x 9988 2012
  assert_success
  assert_output ''
  rm "$CLAUDE_CONFIG_DIR/settings.json"
  run note x 9988 2012
  assert_success
  assert_output ''
  run bash -c "echo 'not json' | python3 '$HOOK'"
  assert_success
  assert_output ''
}
