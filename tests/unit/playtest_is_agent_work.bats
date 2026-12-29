#!/usr/bin/env bats
# A playtest or a device check is agent work (the human, 2026-12-22, row ar-9410). Each file here is
# read by a model that decides what reaches the human, and each once named a playtest as theirs.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  REPO_ROOT="$(cd "$BATS_TEST_DIRNAME/../.." && pwd)"
}

@test "the physical capability does not hold a playtest to the human" {
  run grep -E '^\| `physical` \|' "$REPO_ROOT/.local/src/docs/capabilities.md"
  assert_success
  refute_output --regexp '[Pp]laytest|device'
}

@test "every rule that sorts human work from agent work says a playtest is not the human's" {
  while IFS='|' read -r file rule says; do
    run grep -F -- "$rule" "$REPO_ROOT/$file"
    assert_success
    assert_output --partial "$says"
  done <<'ROWS'
.local/src/docs/capabilities.md|A playtest and a phone|are never asked of the human
.local/src/docs/stages.md|a playtest was finished before a game enters beta|the human is never asked to play
.config/agent-ask/policy.md|- (knowledge) |A playtest or a phone, screen or gamepad check is not one
.config/fleet-dispatch/policy.md|- (needs-person) |A playtest or a phone, screen or gamepad check is not one
.config/ask-sweep/prompt.md|human_only: |never a playtest or a device check
.config/inbox-triage/rules/agent-run.md|unless a step needs a person|never a playtest or a device check
ROWS
}
