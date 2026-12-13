#!/usr/bin/env bats
# A part of fleet_dispatch_kick.bats (see its header), split so each part fits one pool shard, under tests/shard.sh's SHARD_POOL_SECONDS (ar-9351).
# shard-seconds: 67 (main run 49034096808's per-test JUnit times for these tests; tests/shard.sh reads it until main's table lists this file)
load 'common'
bats_require_minimum_version 1.5.0
load 'fleet_dispatch_kick'


# ar-7894: a close during a pass's starts woke a kick that stood down ("a pass is in its start phase"), and
# the pass had read its room before the close, so nothing read it until the next writer or pass.
@test "a wake that lands during a pass's starts starts a kick once the pass opens its window again (ar-7894)" {
  two_items
  mkdir -p "$FLEET_DISPATCH_DIR"; echo "1 item-added before" > "$FLEET_DISPATCH_DIR/.wake"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run   # negative control: no wake during the starts
  assert_success
  assert_called 'wt new'
  assert_not_called 'agentctl start fleet-dispatch-kick --no-block'
  agent-queue add --project game --slug fix-more "fix more"
  # The start writes a wake, as a close landing during the pass's starts would.
  stub wt 'echo "wt $*" >> "$NOTES_FIXTURE/calls.log"; touch -d "+1 second" "$FLEET_DISPATCH_DIR/.wake"; echo "game-agent-1"'
  : > "$NOTES_FIXTURE/calls.log"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_called 'wt new'
  assert_output --partial 'dispatch_kick_start: a wake landed while this pass was starting ('   # the words are the reap's close
  assert_called 'agentctl start fleet-dispatch-kick --no-block'
}


@test "a pass whose window a kick still holds past KICK_WAIT_S starts nothing (ar-6547)" {
  two_items
  export KICK_WAIT_S=0
  # The triage stub takes .beside and hands it to a child that lives until the pass ends, as a slow kick would.
  stub fleet-triage '[ "${1:-}" = triage ] || exit 0
exec 9>"$FLEET_DISPATCH_DIR/.beside"; flock 9
tail --pid="$(cat "$FLEET_DISPATCH_DIR/.beside-open")" -f /dev/null >/dev/null 2>&1 3>&- &'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'a kick is still starting beside this pass'
  assert_not_called 'wt new'
  [ -n "$(qitem queued fix-game)" ] || fail "the pass started while a kick held .beside"
}


@test "a close during a pass's starts gets its slot in the same pass, its own start counted live (ar-7893)" {
  close_during_starts
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'a wake landed during the pass'\''s starts (1796000000 test: a session closed): 1 more fit (1 of 2 live)'
  [ -n "$(qitem running fix-game)" ] || fail "the pass did not start its first item"
  [ -n "$(qitem running fix-app)" ] || fail "the slot the close freed waited for the next pass"
  refute_output --partial 'dispatch_kick_start'   # the re-read noted the wake it served, so the reopen starts no kick
}
