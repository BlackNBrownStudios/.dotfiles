#!/usr/bin/env bats
# settings.sh is wrappers over `agent-core settings` (P170): every call in tests/fixtures/settings-answers.jsonl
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

@test "each settings.sh call answers as the fixture recorded it" {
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
  assert_equal "$bad" ""
}
