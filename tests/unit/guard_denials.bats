#!/usr/bin/env bats
# hooklib.record_denial: every guard's denial lands in the one record, a line per guard the deny names, and an
# allowed call adds nothing. fleet-bench guards reads it (src/bench/native/guards.rs pins the path).

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  ROOT="$BATS_TEST_DIRNAME/../.."
  HOOKS="$ROOT/.claude/hooks"
  export XDG_STATE_HOME="$BATS_TEST_TMPDIR/state"
  REC="$XDG_STATE_HOME/guards/denials.jsonl"
  unset CODEX_THREAD_ID
}

# payload TOOL COMMAND [MODE]
payload() {
  jq -nc --arg t "$1" --arg c "$2" --arg m "${3:-bypassPermissions}" \
    '{session_id:"s-1", hook_event_name:"PreToolUse", tool_name:$t, permission_mode:$m, cwd:"/tmp", tool_input:{command:$c, file_path:"/tmp/x"}}'
}

@test "walker-guards records each guard its one deny names, with session and tool" {
  run bash -c "$(declare -f payload); payload Bash 'pip install foo; git stash pop' | python3 '$HOOKS/walker-guards.py'"
  assert_success
  assert_output --partial '"permissionDecision": "deny"'
  run jq -r '[.guard, .session, .tool, (.ts | type)] | join(" ")' "$REC"
  assert_output "shared-state-guard s-1 Bash number
block-pip s-1 Bash number"
}

@test "a PermissionRequest refusal and a shell hook's deny record through the same writer" {
  payload Bash 'rm -rf "$T"/x' | python3 "$HOOKS/bash-prompt-guard.py" >/dev/null
  payload Edit '' default | bash "$HOOKS/manual-mode-investigate.sh" >/dev/null
  run jq -r '.guard + " " + .tool' "$REC"
  assert_output "bash-prompt-guard Bash
manual-mode-investigate Edit"
}

@test "negative control: an allowed command and a context note add nothing" {
  payload Bash 'ls -la' | python3 "$HOOKS/walker-guards.py" >/dev/null
  payload Edit '' bypassPermissions | bash "$HOOKS/manual-mode-investigate.sh" >/dev/null
  [ ! -e "$REC" ]
}

@test "an unwritable record leaves the deny as it was" {
  mkdir -p "$XDG_STATE_HOME"
  : >"$XDG_STATE_HOME/guards"   # a file where the dir should be
  run bash -c "$(declare -f payload); payload Bash 'pip install foo' | python3 '$HOOKS/walker-guards.py'"
  assert_success
  assert_output --partial 'block-pip: '
}

@test "a blank line in a quoted command never reads as a guard: only a joined guard's lead counts" {
  run python3 -c "
import sys; sys.path.insert(0, '$HOOKS'); import hooklib
hooklib.record_denial({'session_id': 's-1', 'tool_name': 'Bash'}, 'forge-guard: refused cat <<EOF\n\nwait: x\nEOF', ('forge-guard', 'block-pip'))
hooklib.record_denial({}, 'forge-guard: one\n\nblock-pip: two\n\nwait: three', ('forge-guard', 'block-pip'))"
  assert_success
  run jq -r .guard "$REC"
  assert_output "forge-guard
forge-guard
block-pip"
}
