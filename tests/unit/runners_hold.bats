#!/usr/bin/env bats
# .local/lib/runners-hold.sh: the one reader of the runners holds, `runners` (every machine) and
# `runners.<host>` (this one), for agentctl, inbox-triage and session-snapshot. agentctl@.service
# checks the same two in its ExecCondition (the private repo's tests/agentctl-unit.sh).

setup() {
  bats_require_minimum_version 1.5.0
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  sandbox_init basic
  # shellcheck source=../../.local/lib/runners-hold.sh
  . "$REPO_ROOT/.local/lib/runners-hold.sh"
  HOLD="$REPO_ROOT/.local/bin/agent-hold"
}

@test "the host hold is runners.<uname -n to its first dot>, systemd's %l" {
  assert_equal "$RUNNERS_HOLD_HOST" "runners.$(uname -n | cut -d. -f1)"
  assert_equal "${RUNNERS_HOLDS[*]}" "runners $RUNNERS_HOLD_HOST"
}

@test "either hold is held, its line on stdout and its name in RUNNERS_HELD; neither, exit 1 (negative control)" {
  run runners_held
  assert_failure 1
  assert_output ''
  for r in runners "$RUNNERS_HOLD_HOST"; do
    "$HOLD" set "$r" --by test "hot box" >/dev/null
    runners_held >"$BATS_TEST_TMPDIR/out" || fail "$r held, runners_held said free"
    assert_equal "$RUNNERS_HELD" "$r"
    run cat "$BATS_TEST_TMPDIR/out"
    assert_output --regexp "^held: ${r//./\\.} since .* by test: hot box$"
    assert_equal "$(runners_held_res "$output")" "$r"
    "$HOLD" release "$r" >/dev/null
  done
  run runners_held
  assert_failure 1
}

@test "an expired hold stops nothing" {
  "$HOLD" set runners --by test --until '+1 hour' "hot box" >/dev/null
  sed -i "s/^until: .*/until: $(date -d '-1 minute' -Iseconds)/" "$RUNNERS_HOLD_DIR/runners"
  run runners_held
  assert_failure 1
}

# Only check's exit 1 is a hold, as in the unit: a broken agent-hold stops no start, and says so.
@test "a check that cannot run is exit 2 on stderr, unless the other hold is held" {
  # shellcheck disable=SC2016 # the stub's $2 and $@ are its own
  printf '#!/bin/sh\n[ "$2" = runners ] && exit 3\nexec %q "$@"\n' "$HOLD" >"$BATS_TEST_TMPDIR/agent-hold"
  chmod +x "$BATS_TEST_TMPDIR/agent-hold"
  RUNNERS_HOLD_BIN="$BATS_TEST_TMPDIR/agent-hold"
  run --separate-stderr runners_held
  assert_failure 2
  assert_equal "$stderr" 'agent-hold check runners failed (exit 3)'
  "$HOLD" set "$RUNNERS_HOLD_HOST" --by test "reboot" >/dev/null
  run --separate-stderr runners_held
  assert_success
  assert_output --partial "held: $RUNNERS_HOLD_HOST since"
}
