#!/usr/bin/env bats
# .claude/core/settings.json, the work machine's Claude settings, holds the same env and a subset of
# the deny list of .claude/settings.json, and no hook but large-read-guard and the wind-down pair, so
# the two cannot drift and no fleet hook reaches a work machine (docs/operations/work-machine.md).

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  ROOT="$BATS_TEST_DIRNAME/../.."
  CORE="$ROOT/.claude/core/settings.json"
  FULL="$ROOT/.claude/settings.json"
}

@test "core env equals the personal env" {
  run jq -n --slurpfile c "$CORE" --slurpfile f "$FULL" '$c[0].env == $f[0].env'
  assert_output true
}

@test "every core deny rule is in the personal deny list" {
  run jq -rn --slurpfile c "$CORE" --slurpfile f "$FULL" '$c[0].permissions.deny - $f[0].permissions.deny | .[]'
  assert_success
  assert_output ''
}

@test "core keeps the force-push and secret denies" {
  run jq -r '.permissions.deny[]' "$CORE"
  assert_line 'Bash(git push --force*)'
  assert_line 'Read(**/.env)'
}

@test "the core hooks are large-read-guard and the wind-down disarm and fire, nothing else" {
  run jq -r '[.hooks | to_entries[] | .key as $e | .value[].hooks[] | "\($e) \(.command)"] | sort | join("\n")' "$CORE"
  assert_output "$(printf '%s\n' \
    'PreToolUse python3 ~/.claude/hooks/large-read-guard.py || true' \
    'Stop bash ~/.claude/hooks/stop-post.d/95-wind-down.sh' \
    'UserPromptSubmit bash ~/.dotfiles/.local/src/tmux/wind-down.sh disarm')"
}
