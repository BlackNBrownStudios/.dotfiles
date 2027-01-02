#!/usr/bin/env bats
# sessions manual-mode (fleet src/session_registry/manual_mode.rs): manual (default) permission mode is investigate-only, by a deny.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  HOOK="$BATS_TEST_DIRNAME/../../.local/bin/sessions"
  export XDG_STATE_HOME="$BATS_TEST_TMPDIR/state"
}

prompt() { printf '{"hook_event_name":"UserPromptSubmit","permission_mode":"%s","prompt":"why"}' "$1"; }
tool() { printf '{"hook_event_name":"PreToolUse","permission_mode":"%s","tool_name":"%s","tool_input":{}}' "$1" "$2"; }

@test "manual mode denies a tool the matcher routes here, the posture in the reason" {
  run "$HOOK" manual-mode <<< "$(tool default Edit)"
  assert_success
  assert_output --partial '"permissionDecision":"deny"'
  assert_output --partial '"permissionDecisionReason":"manual-mode-investigate: Manual mode is investigate-only'
}

@test "a prompt injects nothing, in manual mode or any other" {
  for m in default plan acceptEdits bypassPermissions; do
    run "$HOOK" manual-mode <<< "$(prompt "$m")"
    assert_success
    assert_output ""
  done
}

@test "an edit in bypass mode passes" {
  run "$HOOK" manual-mode <<< "$(tool bypassPermissions Edit)"
  assert_success
  assert_output ""
}

@test "a payload with no permission_mode is a no-op" {
  run "$HOOK" manual-mode <<< '{"hook_event_name":"PreToolUse","tool_name":"Edit"}'
  assert_success
  assert_output ""
}
