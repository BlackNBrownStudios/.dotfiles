#!/usr/bin/env bats
# lib/caller.sh: the predicates over `agent-panel caller --json`. The kind is derived by agent-core (its own tests
# build a /proc tree); here the agent-panel stub answers AGENT_CALLER_FAKE, and each predicate reads that one line.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  ROOT="$(cd "${BATS_TEST_DIRNAME}/../.." && pwd)"
  LIB="$ROOT/.local/lib/caller.sh"
  mkdir -p "$BATS_TEST_TMPDIR/bin"
  cp "$ROOT/tests/helpers/stubs/agent-panel" "$BATS_TEST_TMPDIR/bin/" && chmod +x "$BATS_TEST_TMPDIR/bin/agent-panel"
  export PATH="$BATS_TEST_TMPDIR/bin:$PATH"
  unset AGENT_CALLER_FAKE AGENT_QUEUE_ITEM CLAUDE_CODE_SESSION_ID CLAUDE_CODE_ENTRYPOINT
}

# is <fake json> <fn> <args> -> yes or no, the function's answer for that caller
is() {
  local fake="$1"; shift
  AGENT_CALLER_FAKE="$fake" bash -c '. "$0"; "$@" && echo yes || echo no' "$LIB" "$@"
}

@test "caller: a terminal is the human, and a hand add is the human's" {
  run is '{"kind":"human"}' caller_hand "" ""
  assert_output yes
  run is '{"kind":"human"}' caller_hand human human
  assert_output yes
  run is '{"kind":"human"}' caller_hand item:x item:x
  assert_output no
  run is '{"kind":"human"}' caller_pull
  assert_output no
}

@test "caller: a session, a headless run and an unknown caller are never the human's hand" {
  run is '{"kind":"session","item":"a","claude":true}' caller_hand "" ""
  assert_output no
  run is '{"kind":"machine","claude":true,"headless":true}' caller_hand "" ""
  assert_output no
  run is '{"kind":"unknown"}' caller_hand "" ""
  assert_output no
}

@test "caller: the board's own pull is dispatch, land, or the human running a board tool by hand" {
  run is '{"kind":"dispatch"}' caller_pull
  assert_output yes
  run is '{"kind":"land"}' caller_pull
  assert_output yes
  run is '{"kind":"human","tool":"fleet-dispatch"}' caller_pull
  assert_output yes
  run is '{"kind":"human","tool":"agent-land"}' caller_pull
  assert_output yes
  run is '{"kind":"human","tool":"agent-land"}' caller_land
  assert_output yes
  run is '{"kind":"session","item":"a","claude":true}' caller_pull
  assert_output no
  run is '{"kind":"machine"}' caller_pull
  assert_output no
}

@test "caller: at hand is from human, a human kind and no item of a session between" {
  run is '{"kind":"human"}' caller_at_hand human
  assert_output yes
  run is '{"kind":"human"}' caller_at_hand ""
  assert_output no
  run is '{"kind":"human","claude":true,"item":"i1","origin":"hand"}' caller_at_hand human
  assert_output no
  run is '{"kind":"machine","headless":true,"claude":true}' caller_at_hand human
  assert_output no
}

@test "caller: a session is a claude ancestor or an item; a human session is interactive only" {
  run is '{"kind":"human"}' caller_in_session
  assert_output no
  run is '{"kind":"human","claude":true}' caller_in_session
  assert_output yes
  run is '{"kind":"session","item":"a"}' caller_in_session
  assert_output yes
  run is '{"kind":"human","claude":true}' caller_human_session
  assert_output yes
  run is '{"kind":"machine","claude":true,"headless":true}' caller_human_session
  assert_output no
  run is '{"kind":"machine","claude":true,"headless":true}' caller_headless
  assert_output yes
}

@test "caller: the fields come through, and a missing agent-panel is unknown, never read from the environment" {
  AGENT_CALLER_FAKE='{"kind":"session","item":"ar-1","session":"s-9","tool":"agent-land"}' run bash -c '. "$0"; caller_item; echo; caller_load; echo "$CALLER_SESSION"; echo "$CALLER_TOOL"' "$LIB"
  assert_output "$(printf 'ar-1\ns-9\nagent-land')"
  run env PATH=/usr/bin:/bin AGENT_QUEUE_ITEM=x AGENT_QUEUE_PULL=dispatch CLAUDE_CODE_ENTRYPOINT=cli bash -c '. "$0"; caller_kind' "$LIB"
  assert_output unknown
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

@test "caller: an exported CALLER_KIND is a claim and never skips the derivation" {
  CALLER_KIND=human CALLER_ITEM=x AGENT_CALLER_FAKE='{"kind":"machine"}' run bash -c '. "$0"; caller_kind' "$LIB"
  assert_output machine
  CALLER_KIND=human AGENT_CALLER_FAKE='{"kind":"machine"}' run bash -c '. "$0"; caller_is human && echo yes || echo no' "$LIB"
  assert_output no
}
