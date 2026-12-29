#!/usr/bin/env bats
# agent-land: the deploy-cmd gate (land/body.rs deploy_cmds): each After deploy: line of the body is one shell command,
# so agent-land files it as a deploy-step job and it never takes a session slot (ar-12004). gh, git and notes are
# stubbed (common.bash).

load 'common'

# ar-12004: on 2026-12-29 every oneshot after-deploy item in the queue was a prose step, one holding a lab session slot.
@test "deploy-cmd: a prose After deploy: line stops the landing before the checks, naming the word and the fix" {
  printf '%s\n' 'The change.' '' 'After deploy: true' 'After deploy: confirm the alert resolves on its next evaluation' \
    'Removed: none, a test body' >"$NOTES_FIXTURE/body"
  run "$LAND" 42 --item ship
  assert_failure 1
  assert_output --partial "deploy-cmd failed: \"After deploy: confirm the alert resolves on its next evaluation\": 'confirm' reads as prose"
  assert_output --partial 'Each After deploy: line is one shell command'
  refute_output --partial '"After deploy: true"'
  run grep -c 'pr checks\|pr merge' "$LOG"
  assert_output 0
}

@test "deploy-cmd: command lines, a fenced line and a placeholder land, and the gate says how many steps" {
  # NEGATIVE CONTROL: a fenced example and a placeholder are no steps, so their words are never read
  printf '%s\n' 'The change.' '' 'After deploy: true' 'After deploy: at:09:30 true' '```' 'After deploy: confirm it in a fence' '```' \
    'After deploy: <command>' 'Removed: none, a test body' >"$NOTES_FIXTURE/body"
  run "$LAND" 42 --item ship
  assert_success
  assert_line 'deploy-cmd: 2 After deploy: step(s), each a command'
  assert_line 'landed #42'
}
