#!/usr/bin/env bats
# .claude/core/settings.json, the work machine's Claude settings, holds the same env and a subset of
# the deny list of .claude/settings.json, and no hook but large-read-guard, failed-output-note and the wind-down pair, so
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

# Opus 5.6 prints about six times what 5.5 does per command, and each later turn re-reads it. The env
# name BASH_MAX_OUTPUT_LENGTH is ignored while bashOutputMaxChars is set, so it must not come back as the cap.
@test "both settings cap a command's output in the context, and neither sets the env name that does not" {
  run jq -r '[.bashOutputMaxChars, (.env | has("BASH_MAX_OUTPUT_LENGTH"))] | join(" ")' "$CORE" "$FULL"
  assert_success
  assert_output $'12000 false\n12000 false'
}

# A context edit that drops old history rewrites the cached conversation from that point on each
# new turn: clear_thinking keep 3 made messages_changed cache misses ten times as frequent and
# raised cost_per_pr (ar-10996).
@test "neither settings env overrides context_management" {
  run jq -r 'select(.env.CLAUDE_CODE_EXTRA_BODY // "" | contains("context_management")) | input_filename' "$CORE" "$FULL"
  assert_success
  assert_output ''
}

# The personal file is also this repo's project settings: the user-level key is ignored by Opus and Sonnet 5.5 and
# newer, the project-level one is not, so a top-level effort applied to dotfiles sessions alone.
@test "neither settings file sets a top-level effortLevel" {
  run jq -r 'select(has("effortLevel")) | input_filename' "$CORE" "$FULL"
  assert_success
  assert_output ''
}

# The human's own sessions run Opus 5.6 and dispatch pins 5.5 (DISPATCH_OPUS_MODEL), so a level saved for 5.6 alone
# raises theirs and leaves every dispatched session at the default. An entry for another model would raise the fleet.
@test "only Opus 5.6 has a saved effort level, and it is high" {
  run jq -c '.modelSettings | map_values(.effortLevel)' "$FULL"
  assert_success
  assert_output '{"claude-opus-5-6":"high"}'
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

@test "the core hooks are large-read-guard, failed-output-note and the wind-down disarm and fire, nothing else" {
  run jq -r '[.hooks | to_entries[] | .key as $e | .value[].hooks[] | "\($e) \(.command)"] | sort | join("\n")' "$CORE"
  assert_output "$(printf '%s\n' \
    'PostToolUseFailure python3 ~/.claude/hooks/failed-output-note.py || true' \
    'PreToolUse python3 ~/.claude/hooks/large-read-guard.py || true' \
    'Stop bash ~/.claude/hooks/stop-post.d/95-wind-down.sh' \
    'UserPromptSubmit bash ~/.dotfiles/.local/src/tmux/wind-down.sh disarm')"
}
