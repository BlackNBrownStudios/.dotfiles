#!/usr/bin/env bats
# The settings layer is `agent-core settings` (P170, P187): every call in tests/fixtures/settings-answers.jsonl
# answers as the bash body did when the fixture was recorded, its exit, stdout, stderr and the files it wrote
# (tests/helpers/settings_answers.bash). SETTINGS_ANSWERS_RECORD=1 rewrites the answers instead.

bats_require_minimum_version 1.5.0

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  load '../helpers/settings_seed'
  load '../helpers/settings_answers'
  sandbox_init basic
  export SETTINGS_OVERRIDES="$SANDBOX/overrides" SETTINGS_HISTORY="$SANDBOX/history.jsonl" \
    SETTINGS_HOOK_REPORT="$SANDBOX/hook-report.jsonl" SETTINGS_NOW=1800000000 TZ=UTC
  unset CLAUDE_CODE_SESSION_ID CLAUDECODE CODEX_THREAD_ID GEMINI_CLI OPENCODE AGENT_QUEUE_ITEM
  seed_runner_confs
  settings_answers_seed
  FIXTURE="$REPO_ROOT/tests/fixtures/settings-answers.jsonl"
}

@test "each settings call answers as the fixture recorded it" {
  local line got n=0 bad=""
  if [[ -n "${SETTINGS_ANSWERS_RECORD-}" ]]; then
    while IFS= read -r line; do settings_answer_of "$line"; done < "$FIXTURE" > "$BATS_TEST_TMPDIR/new"
    mv "$BATS_TEST_TMPDIR/new" "$FIXTURE"
    skip "recorded $(wc -l < "$FIXTURE") answers"
  fi
  while IFS= read -r line; do
    n=$((n + 1))
    got=$(settings_answer_of "$line")
    [[ "$got" == "$line" ]] || bad+="want $line"$'\n'"got  $got"$'\n'
  done < "$FIXTURE"
  [ "$n" -gt 150 ]
  [[ -z "$bad" ]] || fail "${bad}each got line above differs from its recorded answer: when the change meant it, re-record with SETTINGS_ANSWERS_RECORD=1 (four PRs sat red on one stale count, #6732)"
}

# tests/pick.sh reads a test's code, not its fixture, so the repo files the answers hold are named here: a
# change to kinds.json (#6687), then one to the registry fixture (#6710, 271 keys to 256), left a recorded
# answer stale and merged with this file unpicked.
@test "each repo file the fixture's answers read is named here, so a change to one picks this file" {
  local -a confs=(
    .config/claude-acct/pace.conf
    .config/claude-acct/sources
    .config/fleet-dispatch/classes.json
    .config/fleet-dispatch/kinds.json
    .config/fleet-dispatch/workers.json
    tests/fixtures/settings/settings.json
  )
  run bash -c 'grep -o "<repo>/[A-Za-z0-9._][A-Za-z0-9._/-]*" "$1" | sed "s,^<repo>/,," | LC_ALL=C sort -u' _ "$FIXTURE"
  assert_success
  assert_output "$(printf '%s\n' "${confs[@]}")"
}
