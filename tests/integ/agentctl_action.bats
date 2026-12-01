#!/usr/bin/env bats
# agentctl's front door to the action table: a word that is not one of its own subcommands goes
# to agent-action (hub-core's CLI reader of action_table), with every argument as given, so
# `agentctl intake` and `agentctl park target=...` run the rows the hub and agent-web run.
# agent-action is a stub here; its own tests are the hub-core crate's.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  sandbox_init basic
  cat > "$SANDBOX/bin/agent-action" <<'EOF'
#!/usr/bin/env bash
printf 'agent-action'; printf ' [%s]' "$@"; echo
[ "${1:-}" = list ] && echo 'NAME RECORD KIND'
exit "${AGENT_ACTION_RC:-0}"
EOF
  chmod +x "$SANDBOX/bin/agent-action"
}

@test "a word agentctl does not own runs that action, arguments as given" {
  run "$AGENTCTL_BIN" park 'target=lab/x:1' --yes
  assert_success
  assert_output 'agent-action [park] [target=lab/x:1] [--yes]'
}

@test "the action's exit code is agentctl's" {
  AGENT_ACTION_RC=2 run "$AGENTCTL_BIN" no-such-row
  assert_failure 2
  assert_output 'agent-action [no-such-row]'
}

@test "agentctl's own subcommands never reach the table" {
  run "$AGENTCTL_BIN" help
  assert_success
  assert_output --partial 'agentctl <action> [k=v ...]'
  assert_output --partial 'agent-action [list]'
  refute_output --partial 'agent-action [help]'
}

@test "negative control: with no agent-action on PATH the word is an unknown subcommand, named so" {
  rm "$SANDBOX/bin/agent-action"
  PATH="$SANDBOX/bin:/usr/local/bin:/usr/bin:/bin" run "$AGENTCTL_BIN" intake
  assert_failure
  assert_output --partial 'unknown subcommand: intake'
  assert_output --partial 'agent-action'
}

@test "negative control: with no agent-action on PATH help still succeeds" {
  rm "$SANDBOX/bin/agent-action"
  PATH="$SANDBOX/bin:/usr/local/bin:/usr/bin:/bin" run "$AGENTCTL_BIN" help
  assert_success
  assert_output --partial 'agentctl <action> [k=v ...]'
}
