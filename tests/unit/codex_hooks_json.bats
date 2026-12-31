#!/usr/bin/env bats
# .config/codex/hooks.json, the file `agent-core ai-sync run` renders into ~/.codex: it names only
# scripts the repos ship, only events Codex has, and gives a Codex run the Claude guards. The render
# itself is tested in .local/src/fleet/src/core_cli/ai_sync/tests.rs.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  PUB="$(cd "${BATS_TEST_DIRNAME}/../.." && pwd)"
}

@test "hooks: the real hooks.json names only scripts the repos ship, and no event Codex lacks" {
  run jq -r '.hooks | keys[]' "$PUB/.config/codex/hooks.json"
  assert_success
  for e in $output; do
    case "$e" in SessionStart|PreToolUse|PostToolUse|UserPromptSubmit|Stop|PreCompact|PostCompact|SessionEnd|PermissionRequest|SubagentStart|SubagentStop) ;; *) fail "unknown Codex hook event $e" ;; esac
  done
  run bash -c "jq -r '.hooks[][].hooks[].command' '$PUB/.config/codex/hooks.json' | grep -oE '\\\$HOME/[^ ]+\\.(sh|py)'"
  assert_success
  for p in $output; do
    rel=${p#\$HOME/}
    case "$rel" in
      .config/shared-hooks/*) [ -f "$PUB/$rel" ] || fail "missing $PUB/$rel" ;;
      .claude/hooks/*) [ -f "$PUB/$rel" ] || fail "missing $PUB/$rel" ;;
      *) fail "a hook outside the repo: $p" ;;
    esac
  done
}

@test "hooks: a Codex run gets the Claude shell guards and the Stop check that it closed its queue item" {
  run jq -r '.hooks.PreToolUse[] | select(.matcher == "Bash") | .hooks[].command' "$PUB/.config/codex/hooks.json"
  for g in hand_methods.py walker-guards.py deny-list-guard.py; do
    assert_output --partial "/.claude/hooks/$g"
  done
  run jq -r '.hooks.Stop[].hooks[].command' "$PUB/.config/codex/hooks.json"
  assert_output "$(printf '%s\n' '$HOME/.local/bin/sessions stop --checks-only' 'bash $HOME/.claude/hooks/codex-item-stop.sh')"
}
