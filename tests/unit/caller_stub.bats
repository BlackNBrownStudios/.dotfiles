#!/usr/bin/env bats
# The agent-panel stub's own `caller` answer: what every suite's fake caller is unless AGENT_CALLER_FAKE names one.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  ROOT="$(cd "${BATS_TEST_DIRNAME}/../.." && pwd)"
  mkdir -p "$BATS_TEST_TMPDIR/bin"
  cp "$ROOT/tests/helpers/stubs/agent-panel" "$BATS_TEST_TMPDIR/bin/" && chmod +x "$BATS_TEST_TMPDIR/bin/agent-panel"
  export PATH="$BATS_TEST_TMPDIR/bin:$PATH"
  unset AGENT_CALLER_FAKE AGENT_QUEUE_ITEM CLAUDE_CODE_SESSION_ID CLAUDE_CODE_ENTRYPOINT
}

@test "caller stub: no fake derives from the test's own session environment" {
  run env AGENT_QUEUE_ITEM=w1 agent-panel caller --json
  assert_output --partial '"kind":"session"'
  run env CLAUDE_CODE_ENTRYPOINT=sdk-cli agent-panel caller --json
  assert_output --partial '"kind":"machine"'
  run agent-panel caller --json
  assert_output --partial '"kind":"human"'
  assert_output --partial '"claude":false'
}
