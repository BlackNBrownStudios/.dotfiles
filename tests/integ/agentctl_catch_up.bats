#!/usr/bin/env bats
# `agentctl catch-up` (runners-catch-up.path): a start a runners hold skipped runs once the hold lifts,
# not at the lane's next fire. A nightly sweep skipped through the 2026-12-23..28 pause left 40 closed rows
# past the Done window for a day after the release (ar-11820). systemctl is the sandbox stub (calls.log).

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  sandbox_init basic
  HOLD="$REPO_ROOT/.local/bin/agent-hold"
  local n
  for n in swept other; do
    printf 'NAME=%s\nKIND=oneshot\nLANE=maintain\nSCHEDULE=daily\nDESCRIPTION=\047test runner %s\047\nEFFECT=none\nCOMMAND=/bin/true\n' "$n" "$n" > "$AGENTCTL_CONF_DIR/$n.conf"
    mkdir -p "$AGENTCTL_STATE_DIR/$n"
  done
  printf 'state=idle\ndetail=held: runners\n' > "$AGENTCTL_STATE_DIR/swept/status"
  printf 'state=ok\ndetail=refreshed\n' > "$AGENTCTL_STATE_DIR/other/status"
}

starts() { grep -c "start --no-block agentctl@$1.service" "$NOTES_FIXTURE/calls.log" 2>/dev/null || :; }

@test "with the hold lifted, only the runner a runners hold skipped starts" {
  run "$AGENTCTL_BIN" catch-up
  assert_success
  assert_line 'catch-up: started swept, its last start skipped by runners'
  assert_line 'catch-up: 1 started'
  assert_equal "$(starts swept)" 1
  assert_equal "$(starts other)" 0
}

@test "while a runners hold stands nothing starts (negative control)" {
  "$HOLD" set runners --by test "pause" >/dev/null
  run "$AGENTCTL_BIN" catch-up
  assert_success
  assert_output 'catch-up: runners is held, nothing started'
  assert_equal "$(starts swept)" 0
}

@test "a held start of a runner with no SCHEDULE (a called or path-started one) is not replayed" {
  sed -i '/^SCHEDULE=/d' "$AGENTCTL_CONF_DIR/swept.conf"
  run "$AGENTCTL_BIN" catch-up
  assert_success
  assert_line 'catch-up: 0 started'
  assert_equal "$(starts swept)" 0
}

@test "a held: detail that names no runners hold, or a singleton another machine holds the lease of, is not caught up" {
  printf 'state=idle\ndetail=held: intake since today by test: x\n' > "$AGENTCTL_STATE_DIR/other/status"
  run "$AGENTCTL_BIN" catch-up
  assert_line 'catch-up: 1 started'
  assert_equal "$(starts other)" 0
  FLEET_LEASE_STUB_RC=1 run "$AGENTCTL_BIN" catch-up
  assert_success
  assert_line 'catch-up: 0 started'
  assert_equal "$(starts swept)" 1
}

@test "runners-catch-up.path watches the holds store, starts catch-up, and is wanted by default.target" {
  local u="$REPO_ROOT/.config/systemd/user"
  grep -qxF 'PathChanged=%h/.agent/holds' "$u/runners-catch-up.path"
  grep -qxF 'Unit=runners-catch-up.service' "$u/runners-catch-up.path"
  grep -qxF 'ExecStart=%h/.local/bin/agentctl catch-up' "$u/runners-catch-up.service"
  [ "$(readlink "$u/default.target.wants/runners-catch-up.path")" = ../runners-catch-up.path ] || fail "the .path is not wanted by default.target"
}
