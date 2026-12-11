#!/usr/bin/env bats
# pr-view-nudge.py: a `gh pr view` that printed past 4 KB with nothing cutting it (no --jq, --template
# or pipe) gets one line of context naming the projection; every other call gets nothing.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  HOOK="$BATS_TEST_DIRNAME/../../.claude/hooks/pr-view-nudge.py"
  D="$BATS_TEST_TMPDIR"
  export SETTINGS_REGISTRY="$BATS_TEST_DIRNAME/../fixtures/settings/settings.json" SETTINGS_OVERRIDES="$D/overrides" SETTINGS_HOOK_REPORT="$D/hook-report.jsonl"
}

# nudge COMMAND CHARS: what the hook adds for a Bash call whose stdout was CHARS characters
nudge() {
  jq -nc --arg c "$1" --argjson n "$2" \
    '{hook_event_name:"PostToolUse", tool_name:"Bash", tool_input:{command:$c}, tool_response:{stdout:("x" * $n), stderr:""}}' \
    | python3 "$HOOK" | jq -r '.hookSpecificOutput.additionalContext // empty'
}

@test "a raw --json read and a bare gh pr view past 4 KB get the projection nudge" {
  run nudge 'gh pr view 12 --json state,statusCheckRollup,reviewDecision' 9000
  assert_output --partial 'pr-view-nudge: `gh pr view` printed 9,000 characters'
  assert_output --partial 'gh pr checks <n>'
  run nudge 'cd /tmp && gh pr view 12 -R o/r' 5000
  assert_output --partial 'pr-view-nudge: '
  run nudge 'gh -R o/r pr view 5 --json statusCheckRollup 2>&1' 20000
  assert_output --partial 'pr-view-nudge: '
}

@test "negative control: --jq, -q, --template, a pipe, --web and a small output get nothing" {
  run nudge 'gh pr view 12 --json body --jq .body' 9000
  assert_output ''
  run nudge 'gh pr view 12 --json body -q .body' 9000
  assert_output ''
  run nudge 'gh pr view 12 --json body -t "{{.body}}"' 9000
  assert_output ''
  run nudge 'gh pr view 12 --json body | head -20' 9000
  assert_output ''
  run nudge 'gh pr view 12 --web' 9000
  assert_output ''
  run nudge 'gh pr view 12 --json state' 4096
  assert_output ''
  run nudge 'gh pr checks 12' 9000
  assert_output ''
  run nudge 'gh pr view 12 --json body -q.body' 9000
  assert_output ''
  run nudge 'gh pr view 12 --json body 2>&1 | tail -c 6000' 9000
  assert_output ''
  run nudge 'gh pr diff 12; gh pr view 12 --json state' 60000
  assert_output ''
}

@test "a second raw gh pr view after a projected one still gets the nudge" {
  run nudge 'gh pr view 1 --json state --jq .state; gh pr view 2 --json files' 9000
  assert_output --partial 'pr-view-nudge: '
}

@test "report mode logs the nudge and prints nothing; off prints nothing; a bad payload fails open" {
  printf 'hook.pr-view-nudge.MODE|report||\n' > "$SETTINGS_OVERRIDES"
  run nudge 'gh pr view 12 --json files' 9000
  assert_output ''
  run jq -r .hook "$SETTINGS_HOOK_REPORT"
  assert_output pr-view-nudge
  printf 'hook.pr-view-nudge.MODE|off||\n' > "$SETTINGS_OVERRIDES"
  run nudge 'gh pr view 12 --json files' 9000
  assert_output ''
  run bash -c "echo 'not json' | python3 '$HOOK'"
  assert_success
  assert_output ''
}
