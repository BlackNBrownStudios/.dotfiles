#!/usr/bin/env bats
# The reader of admission.json (agent-core's src/admission.rs, which the fleet crate's src/queue/admission.rs asks), run through the built agent-queue on the public fixture.
# Apart from admission_table.bats, which the private repo's queue doc job and agent-land's overlay gate also run, with no
# built binary: this file needs one (CI's fleet front binaries), so it runs in the fast tier only.

setup() {
  load '../../vendor/bats-support/load'
  load '../../vendor/bats-assert/load'
  REPO_ROOT="$(cd "${BATS_TEST_DIRNAME}/../../.." && pwd)"
  FIXTURE="$REPO_ROOT/tests/fixtures/admission/admission.json"
  AQ_BIN="$REPO_ROOT/.local/bin/agent-queue"
}

@test "the crate's reader: a row is an exemption only while it is listed and active, and a missing table exempts nothing" {
  AGENT_ADMISSION_FILE="$FIXTURE" run "$AQ_BIN" store admission-exempt aq-pull-running
  assert_success
  AGENT_ADMISSION_FILE="$FIXTURE" run "$AQ_BIN" store admission-exempt aq-pull-nothing
  assert_failure
  jq '(.exemptions[] | select(.id == "aq-pull-running") | .active) = false' "$FIXTURE" >"$BATS_TEST_TMPDIR/off.json"
  AGENT_ADMISSION_FILE="$BATS_TEST_TMPDIR/off.json" run "$AQ_BIN" store admission-exempt aq-pull-running
  assert_failure
  AGENT_ADMISSION_FILE="$BATS_TEST_TMPDIR/none.json" run "$AQ_BIN" store admission-exempt aq-pull-running
  assert_failure
  assert_output --partial 'is unreadable, so no intake exemption applies'
}

@test "agent-queue admission --exemptions prints a line for each row, on or off" {
  jq '(.exemptions[] | select(.id == "aq-pull-plan") | .active) = false' "$FIXTURE" >"$BATS_TEST_TMPDIR/off.json"
  AGENT_ADMISSION_FILE="$BATS_TEST_TMPDIR/off.json" run "$REPO_ROOT/.local/src/agent-queue/agent-queue" admission --exemptions
  assert_success
  [ "${#lines[@]}" = "$(jq '.exemptions | length' "$FIXTURE")" ] || fail "a line per row: $output"
  assert_line --regexp '^aq-pull-plan	off	'
  assert_line --regexp '^aq-pull-running	on	'
}
