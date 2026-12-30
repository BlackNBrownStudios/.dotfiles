#!/usr/bin/env bats
# bash-prompt-guard.py: a Bash command Claude Code is about to ask the human about is denied with the
# rewrites, in every permission mode, and no other prompt is touched.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  ROOT="$BATS_TEST_DIRNAME/../.."
  HOOK="$ROOT/.claude/hooks/bash-prompt-guard.py"
  unset CODEX_THREAD_ID AGENT_QUEUE_ITEM
}

# ask TOOL MODE COMMAND: the hook's answer to a prompt
ask() {
  jq -nc --arg t "$1" --arg m "$2" --arg c "$3" \
    '{hook_event_name:"PermissionRequest", tool_name:$t, permission_mode:$m, cwd:"/tmp", tool_input:{command:$c}}' | python3 "$HOOK"
}

@test "each form that prompted is denied, in every permission mode, with the rewrites" {
  local c m
  # the first is dotfiles:8 on 2026-12-29: a search with no rm, which waited 75 minutes
  for c in 'f=$(rg -l foo .); for x in ${(f)f}; do rg -n foo "$x"; done' 'rm -rf "$T"/x' "bash -c 'rm -f /tmp/x'" \
    "sed -n '/^## A/,/^## B/p' ~/.claude/plans/x.md"; do
    for m in default plan acceptEdits bypassPermissions; do
      run ask Bash "$m" "$c"
      assert_success
      assert_equal "$(jq -r '.hookSpecificOutput | [.hookEventName, .decision.behavior] | join(" ")' <<<"$output")" 'PermissionRequest deny'
    done
  done
  run jq -r '.hookSpecificOutput.decision.message' <<<"$output"
  assert_output --regexp '^bash-prompt-guard: '
  assert_output --partial 'then rm the literal path as its own command'
  assert_output --partial 'while IFS= read -r x'
  assert_output --partial 'Do not send the same command again'
  # a prompt raised for what the command does is the human's to answer, never one to rewrite around
  assert_output --partial "do not reach the same effect another way: it needs the human's yes"
  assert_output --partial 'kblab ask add'
}

@test "negative control: a plan approval, a question, a Codex session and a bad payload get nothing" {
  local t
  for t in ExitPlanMode AskUserQuestion Edit; do
    run ask "$t" plan ''
    assert_success
    assert_output ''
  done
  CODEX_THREAD_ID=0b7e5a00-0000-4000-8000-00000000cccc run ask Bash default 'rm -rf "$T"/x'
  assert_output ''
  run bash -c "echo 'not json' | python3 '$HOOK'"
  assert_success
  assert_output ''
}

@test "settings.json runs it on a Bash prompt and on no other, fail-open" {
  run jq -c '[.hooks.PermissionRequest[] | [.matcher, .hooks[].command]]' "$ROOT/.claude/fleet/settings.json"
  assert_output '[["Bash","python3 ~/.claude/hooks/bash-prompt-guard.py || true"]]'
}
