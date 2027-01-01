#!/usr/bin/env bats
# .claude/settings.json is this repo's Claude project file and the work machine's user settings
# (work-machine/manifest). It holds the same env and a subset of the deny list of the fleet file,
# .claude/fleet/settings.json (a personal machine's ~/.claude/settings.json, by .stow-local-links), and no
# hook but large-read-guard and failed-output-note, so the two cannot drift and no fleet hook reaches a
# work machine (docs/operations/work-machine.md). A project file overrides the user file's values, so on
# a personal machine it must change nothing the fleet file sets.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  ROOT="$BATS_TEST_DIRNAME/../.."
  CORE="$ROOT/.claude/settings.json"
  FULL="$ROOT/.claude/fleet/settings.json"
  HAND="$ROOT/.config/claude/hand-settings.json"
}

@test "core env equals the personal env" {
  run jq -n --slurpfile c "$CORE" --slurpfile f "$FULL" '$c[0].env == $f[0].env'
  assert_output true
}

# Opus 5.6 prints about six times what 5.5 does per command, and each later turn re-reads it: Bash was 14.4M of
# 18.5M tool chars in hand sessions before their first compaction (2026-12-28), so the cap is 6000 (ar-12211).
# The env name BASH_MAX_OUTPUT_LENGTH is ignored while bashOutputMaxChars is set, so it must not come back as the cap.
@test "both settings cap a command's output in the context, and neither sets the env name that does not" {
  run jq -r '[.bashOutputMaxChars, (.env | has("BASH_MAX_OUTPUT_LENGTH"))] | join(" ")' "$CORE" "$FULL"
  assert_success
  assert_output $'6000 false\n6000 false'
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

# High effort is for the sessions the human opens, which alone load the hand file (claude-acct run). In the fleet file
# it also reached each dispatched session on that model, once dispatch ran it.
@test "only the hand settings save an effort level, high for Opus 5.6" {
  run jq -c '.modelSettings | map_values(.effortLevel)' "$HAND"
  assert_success
  assert_output '{"claude-opus-5-6":"high"}'
  run jq -r 'select(has("modelSettings")) | input_filename' "$CORE" "$FULL"
  assert_success
  assert_output ''
}

# A one-hour cache write costs 2x input, a five-minute one 1.25x. 34 of about 29,000 gaps between subagent replies
# passed five minutes (3 days to 2026-12-31), and the last 14 days repriced at five minutes cost 17.7% less.
@test "no settings file buys subagents a longer prompt cache than the default" {
  run jq -r 'select(has("subagentPromptCacheTtl")) | input_filename' "$CORE" "$FULL" "$HAND"
  assert_success
  assert_output ''
}

# A full id goes stale at each release: the chain named 4.x models until 2026-12-31, and Sonnet 4.6 holds 200K tokens
# where a hand session holds 400K.
@test "the backup models are aliases, which follow each release" {
  run jq -c '.fallbackModel' "$FULL"
  assert_success
  assert_output '["sonnet","haiku"]'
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

@test "the core hooks are large-read-guard and failed-output-note, nothing else" {
  run jq -r '[.hooks | to_entries[] | .key as $e | .value[].hooks[] | "\($e) \(.command)"] | sort | join("\n")' "$CORE"
  assert_output "$(printf '%s\n' \
    'PostToolUseFailure python3 ~/.claude/hooks/failed-output-note.py || true' \
    'PreToolUse python3 ~/.claude/hooks/large-read-guard.py || true')"
}

@test "every core value the fleet file also sets is the fleet file's, so the project file overrides nothing on a personal machine" {
  run jq -rn --slurpfile c "$CORE" --slurpfile f "$FULL" '
    ($c[0] | del(.hooks, .permissions.allow, .permissions.deny, .enabledPlugins)) as $core
    | [$core | paths(scalars) | select(. as $p | $f[0] | getpath($p) != null)
       | select(. as $p | ($core | getpath($p)) != ($f[0] | getpath($p))) | join(".")] | .[]'
  assert_success
  assert_output ''
}

@test "each core hook is the fleet file's hook, byte for byte, so a personal machine runs it once" {
  run jq -rn --slurpfile c "$CORE" --slurpfile f "$FULL" '
    [$f[0].hooks | to_entries[] | .key as $e | .value[] | .matcher as $m | .hooks[] | "\($e) \($m) \(.command)"] as $fleet
    | $c[0].hooks | to_entries[] | .key as $e | .value[] | .matcher as $m | .hooks[]
    | "\($e) \($m) \(.command)" | select(IN($fleet[]) | not)'
  assert_success
  assert_output ''
}
