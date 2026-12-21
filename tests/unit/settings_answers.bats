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
  assert_equal "$bad" ""
}

# The answers hold these files' content, and tests/pick.sh picks a file only by a path its code names: unnamed,
# an edit to one leaves its answer stale until the next full run (kinds.json lost its core field in #6687).
@test "each repo file the answers read is named here, so a change to it picks this file" {
  run bash -c 'grep -oE "<repo>/[A-Za-z0-9_./-]+" "$1" | sort -u' _ "$FIXTURE"
  assert_output "$(printf '<repo>/%s\n' \
    .config/claude-acct/pace.conf .config/claude-acct/sources .config/fleet-dispatch/classes.json \
    .config/fleet-dispatch/kinds.json .config/fleet-dispatch/workers.json tests/fixtures/settings/settings.json)"
}
