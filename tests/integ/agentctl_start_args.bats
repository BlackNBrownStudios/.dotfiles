#!/usr/bin/env bats
# agentctl start <name> -- args (ar-3040): the arguments of one run go in a file the runner reads (`agent-core proof start-args`),
# never in the unit's command line. systemctl is a recording stub: no unit starts.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  sandbox_init basic
  printf 'NAME=jobby\nKIND=oneshot\nEFFECT=none\nCOMMAND=true\n' > "$AGENTCTL_CONF_DIR/jobby.conf"
  ARGS="$AGENTCTL_STATE_DIR/jobby/args"
  # show answers ActiveState from unit.state and InvocationID from unit.invocation.
  printf '#!/usr/bin/env bash\necho "systemctl $*" >> "$NOTES_FIXTURE/calls.log"\n[ "$2" != show ] || { [ "$4" = --property=InvocationID ] && cat "$NOTES_FIXTURE/unit.invocation" 2>/dev/null || cat "$NOTES_FIXTURE/unit.state" 2>/dev/null; }\nexit 0\n' > "$SANDBOX/bin/systemctl"
  chmod +x "$SANDBOX/bin/systemctl"
}

@test "start with arguments writes them one a line for the runner and starts the unit without them" {
  run "$AGENTCTL_BIN" start jobby --no-block -- all "a b"
  assert_success
  [ "$(cat "$ARGS")" = $'all\na b' ]
  assert_called "systemctl --user start --no-block agentctl@jobby.service"
  mapfile -t got < <("$REPO_ROOT/.local/bin/agent-core" proof start-args jobby)
  [ "${#got[@]}" -eq 2 ] && [ "${got[1]}" = "a b" ]
}

@test "start with no arguments writes none, and proof start-args prints nothing" {
  run "$AGENTCTL_BIN" start jobby --no-block
  assert_success
  [ ! -e "$ARGS" ]
  [ -z "$("$REPO_ROOT/.local/bin/agent-core" proof start-args jobby)" ]
}

@test "a start with arguments is refused while the unit runs, while an earlier start's arguments wait to be read, and for a line break" {
  echo active > "$NOTES_FIXTURE/unit.state"
  run "$AGENTCTL_BIN" start jobby -- x
  assert_failure
  assert_output --partial "is running"
  [ ! -e "$ARGS" ]
  echo inactive > "$NOTES_FIXTURE/unit.state"
  mkdir -p "$(dirname "$ARGS")"; echo first > "$ARGS"
  run "$AGENTCTL_BIN" start jobby -- second
  assert_failure
  assert_output --partial "not yet read"
  [ "$(cat "$ARGS")" = first ]
  # Negative control: arguments old enough to have been read are replaced.
  touch -d '-5 minutes' "$ARGS"
  run "$AGENTCTL_BIN" start jobby -- second
  assert_success
  [ "$(cat "$ARGS")" = second ]
  run "$AGENTCTL_BIN" start jobby -- $'two\nlines'
  assert_failure
  assert_output --partial "line break"
}

@test "the stop report removes the run's arguments" {
  mkdir -p "$(dirname "$ARGS")"; echo all > "$ARGS"
  run "$AGENTCTL_BIN" report --name jobby --lifecycle stop
  [ ! -e "$ARGS" ]
}

@test "the stop of a run started with arguments wakes a dispatch kick for the next job; a plain run and a skip wake none (ar-12166)" {
  export FLEET_DISPATCH_DIR="$SANDBOX/dispatch"
  run "$AGENTCTL_BIN" report --name jobby --lifecycle stop
  assert_success
  [ ! -e "$FLEET_DISPATCH_DIR/.wake" ] || fail "a run with no arguments woke dispatch"
  mkdir -p "$(dirname "$ARGS")"; echo all > "$ARGS"
  SERVICE_RESULT=exec-condition run "$AGENTCTL_BIN" report --name jobby --lifecycle stop
  [ ! -e "$FLEET_DISPATCH_DIR/.wake" ] || fail "a skipped start woke dispatch"
  echo all > "$ARGS"
  run "$AGENTCTL_BIN" report --name jobby --lifecycle stop
  assert_success
  grep -q 'jobby stopped: its runner is free for the next queued job' "$FLEET_DISPATCH_DIR/.wake" || fail "the job's stop woke no kick: $(cat "$FLEET_DISPATCH_DIR/.wake" 2>&1)"
}

@test "busy: a stopping unit is busy until its stop report marks this invocation, then a start with arguments goes in (ar-12166)" {
  echo deactivating > "$NOTES_FIXTURE/unit.state"; echo inv-2 > "$NOTES_FIXTURE/unit.invocation"
  run "$AGENTCTL_BIN" busy jobby
  assert_success
  run "$AGENTCTL_BIN" start jobby --no-block -- next
  assert_failure
  assert_output --partial "is running"
  # NEGATIVE CONTROL: an earlier invocation's mark leaves this one busy.
  INVOCATION_ID=inv-1 run "$AGENTCTL_BIN" report --name jobby --lifecycle stop
  run "$AGENTCTL_BIN" busy jobby
  assert_success
  INVOCATION_ID=inv-2 run "$AGENTCTL_BIN" report --name jobby --lifecycle stop
  run "$AGENTCTL_BIN" busy jobby
  assert_failure
  run "$AGENTCTL_BIN" start jobby --no-block -- next
  assert_success
  [ "$(cat "$ARGS")" = next ]
  for st in active activating; do
    echo "$st" > "$NOTES_FIXTURE/unit.state"
    run "$AGENTCTL_BIN" busy jobby
    assert_success
  done
  echo inactive > "$NOTES_FIXTURE/unit.state"
  run "$AGENTCTL_BIN" busy jobby
  assert_failure
}

@test "a start that systemctl refuses removes the arguments it wrote, so the next start does not wait behind them" {
  printf '#!/usr/bin/env bash\necho "systemctl $*" >> "$NOTES_FIXTURE/calls.log"\n[ "$2" != start ] || exit 1\nexit 0\n' > "$SANDBOX/bin/systemctl"
  run "$AGENTCTL_BIN" start jobby --no-block -- all beta
  assert_failure
  [ ! -e "$ARGS" ]
}
