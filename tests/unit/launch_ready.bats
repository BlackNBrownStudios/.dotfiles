#!/usr/bin/env bats
# agent-ask launch-ready (agent-core launch_ready): the one reader of a harness's `ready` (harnesses.json). The risk is a readiness that reads
# as "nothing to wait for" when the map merely failed to say, so the cases are the shapes that must say so:
# a missing entry, a missing ready, an unknown signal, a none with no why, a text that is no object of strings,
# an unreadable map. A start that gets rc 2 says it and does not wait; rc 0 with no text waits on nothing.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  sandbox_init basic
  launch_ready() { agent-ask launch-ready "$@"; }
  MAP="$BATS_TEST_TMPDIR/harnesses.json"
  jq -n '{harnesses: {
    claude: {ready: {signal: "pane-text", text: {bypassPermissions: "bypass permissions on", plan: "plan mode on"}}},
    codex: {ready: {signal: "none", why: "its brief is an argument of its command"}},
    bare: {}, loose: {ready: "now"}, odd: {ready: {signal: "sleep"}}, mute: {ready: {signal: "none"}},
    blank: {ready: {signal: "none", why: "  "}}, texty: {ready: {signal: "pane-text", text: "bypass permissions on"}},
    numeric: {ready: {signal: "pane-text", text: {plan: 1}}}}}' > "$MAP"
}

@test "a pane-text ready gives the text its mode shows, and nothing for a mode it does not list" {
  run launch_ready "$MAP" claude bypassPermissions
  assert_success
  assert_output 'bypass permissions on'
  run launch_ready "$MAP" claude plan
  assert_success
  assert_output 'plan mode on'
  run launch_ready "$MAP" claude acceptEdits
  assert_success
  assert_output ''
}

@test "a none ready with its why waits on nothing, in any mode" {
  run launch_ready "$MAP" codex bypassPermissions
  assert_success
  assert_output ''
}

@test "negative control: a missing entry, a missing or non-object ready, an unknown signal, a none with no why and a malformed text each say so and exit 2" {
  run launch_ready "$MAP" gone plan
  assert_failure 2
  assert_output "no entry for it (ready in $MAP)"
  run launch_ready "$MAP" bare plan
  assert_failure 2
  assert_output "it states no ready (ready in $MAP)"
  run launch_ready "$MAP" loose plan
  assert_failure 2
  assert_output "it states no ready (ready in $MAP)"
  run launch_ready "$MAP" odd plan
  assert_failure 2
  assert_output "its ready signal is not pane-text or none (ready in $MAP)"
  run launch_ready "$MAP" mute plan
  assert_failure 2
  assert_output "its ready none names no why (ready in $MAP)"
  run launch_ready "$MAP" blank plan
  assert_failure 2
  assert_output "its ready none names no why (ready in $MAP)"
  run launch_ready "$MAP" texty plan
  assert_failure 2
  assert_output "its ready text is not an object of strings (ready in $MAP)"
  run launch_ready "$MAP" numeric plan
  assert_failure 2
  assert_output "its ready text is not an object of strings (ready in $MAP)"
}

@test "negative control: an unreadable or absent map says so and exits 2, never an empty ready" {
  echo '{not json' > "$BATS_TEST_TMPDIR/broken.json"
  run launch_ready "$BATS_TEST_TMPDIR/broken.json" claude plan
  assert_failure 2
  assert_output "the map cannot be read (ready in $BATS_TEST_TMPDIR/broken.json)"
  run launch_ready "$BATS_TEST_TMPDIR/absent.json" claude plan
  assert_failure 2
  assert_output "the map cannot be read (ready in $BATS_TEST_TMPDIR/absent.json)"
  : > "$BATS_TEST_TMPDIR/empty.json"
  run launch_ready "$BATS_TEST_TMPDIR/empty.json" claude plan
  assert_failure 2
  assert_output "the map is empty (ready in $BATS_TEST_TMPDIR/empty.json)"
}
