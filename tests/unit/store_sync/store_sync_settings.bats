#!/usr/bin/env bats
# store-sync and the settings overrides (settings-page P4, ar-6945): a runner switched by an override on
# another machine gets its timer armed or removed by this machine's pull, so the sync that brings
# settings/overrides in runs `agentctl reload --if-stale`.

load 'common'

# reload_stub <sh line>: the agentctl a sync calls.
reload_stub() { printf '#!/bin/sh\n%s\n' "$1" > "$SANDBOX/bin/agentctl"; chmod +x "$SANDBOX/bin/agentctl"; }

@test "a pull that changes settings/overrides runs agentctl reload --if-stale; our own write and a pull of another path run none" {
  reload_stub "echo \"\$*\" >> '$SANDBOX/reload.log'"
  peer a; peer b
  mkdir -p "$SANDBOX/b/settings"
  echo 'runner.dream.ENABLED|no|1800000000||hand' > "$SANDBOX/b/settings/overrides"
  run on b
  assert_success
  [ ! -e "$SANDBOX/reload.log" ] || fail "the clone that wrote the override reloaded for its own write"
  run on a
  assert_success
  grep -qx 'reload --if-stale' "$SANDBOX/reload.log" || fail "a pull of an override did not reload: $(cat "$SANDBOX/reload.log" 2>/dev/null)"
  # Negative control: a pull that changed nothing under settings/ reloads nothing.
  : > "$SANDBOX/reload.log"
  echo 'state: other' > "$SANDBOX/b/other.md"
  run on b
  run on a
  [ ! -s "$SANDBOX/reload.log" ] || fail "a pull of another path reloaded: $(cat "$SANDBOX/reload.log")"
}

@test "a failed reload is said and does not fail the sync" {
  reload_stub 'exit 1'
  peer a; peer b
  mkdir -p "$SANDBOX/b/settings"
  echo 'runner.dream.ENABLED|no|1800000000||hand' > "$SANDBOX/b/settings/overrides"
  run on b
  run on a
  assert_success
  assert_output --partial 'agentctl reload --if-stale failed'
}
