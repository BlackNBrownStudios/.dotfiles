#!/usr/bin/env bats
# fleet-dispatch, the kick's room read (pass_room, ar-10364): where a kick keeps its reads. That it asks a worker session
# it found live once is `store room-sessions`' own test (fleet src/dispatch/snap.rs).
# One of the tests/unit/fleet_dispatch/*.bats files, split so CI shards can spread them (ar-6688);
# the fixtures and setup they share are in main.bash beside it.
# shard-seconds: 2 (estimated at 1.6 s a test, the rate its sibling files measured; tests/shard.sh reads it until main's table lists this file)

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
