#!/usr/bin/env bats
# fleet-dispatch, the kick's room read (pass_room, ar-10364): where a kick keeps its reads. That it asks a worker session
# it found live once is `store room-sessions`' own test (fleet src/dispatch/snap.rs).
# One of the tests/unit/fleet_dispatch/*.bats files, split so CI shards can spread them (ar-6688);
# the fixtures and setup they share are in main.bash beside it.
# shard-seconds: 4 (estimated at 1.6 s a test, the rate its sibling files measured; tests/shard.sh reads it until main's table lists this file)

load 'main'
bats_require_minimum_version 1.5.0

@test "kick_cache: a path in the kick's scratch, none outside a kick or with no scratch" {
  KICK=1 SCRATCH=/s run kick_cache live
  assert_output /s/kick-live
  KICK='' SCRATCH=/s run kick_cache live
  assert_output ''
  KICK=1 SCRATCH='' run kick_cache live
  assert_output ''
}

# ar-11873: a green PR waited for the next timed pass, 15 to 30 minutes, for the reap that lands it.
@test "kick_reap: the .green marker starts a reap in its own unit and is cleared; a failed start keeps it; no marker starts none" {
  stub systemd-run 'echo "systemd-run $*" >> "$NOTES_FIXTURE/calls.log"; exit "$(cat "$NOTES_FIXTURE/reap-unit.rc" 2>/dev/null || echo 0)"'
  mkdir -p "$DIR"; : > "$DIR/.green"
  run kick_reap
  assert_output --partial 'kick: a PR turned green, reap started in unit fleet-dispatch-reap'
  run grep -c -- '--unit fleet-dispatch-reap .*fleet-dispatch reap$' "$NOTES_FIXTURE/calls.log"
  assert_output 1
  assert [ ! -e "$DIR/.green" ]
  # A reap already running: the start fails, said, and the marker stays for the next kick
  echo 1 > "$NOTES_FIXTURE/reap-unit.rc"; : > "$DIR/.green"
  run kick_reap
  assert_success
  assert_output --partial 'no reap started (unit fleet-dispatch-reap runs already'
  assert [ -e "$DIR/.green" ]
  # NEGATIVE CONTROL: with no marker, whatever the wake says, no reap starts
  rm "$DIR/.green"; : > "$NOTES_FIXTURE/calls.log"
  KICK_WAKE='1800000000 pr-event o/game #9 green' run kick_reap
  assert_output ''
  [ ! -s "$NOTES_FIXTURE/calls.log" ] || fail "a reap started with no green marker: $(cat "$NOTES_FIXTURE/calls.log")"
}
