#!/usr/bin/env bats
# fleet-dispatch, the kick's room read (pass_room, ar-10364): a kick asks a worker session it found live once, and its
# room step names the reads it spent its seconds on.
# One of the tests/unit/fleet_dispatch/*.bats files, split so CI shards can spread them (ar-6688);
# the fixtures and setup they share are in main.bash beside it.
# shard-seconds: 6 (estimated at 1.6 s a test, the rate its sibling files measured; tests/shard.sh reads it until main's table lists this file)

load 'main'
bats_require_minimum_version 1.5.0

# worker_stub -- host_sessions as a worker answers it: s1 is live (rc 0) and s2 is gone (rc 1); each ask is logged to asked.log.
worker_stub() {
  fleet_hosts() { :; }
  host_sessions() { echo "$1 $2" >> "$NOTES_FIXTURE/asked.log"; local t; for t in $2; do case "$t" in *:s2) echo 1 ;; *) echo 0 ;; esac; done; }
}
two_sessions() {
  printf '%s\n' '{"slug":"a","state":"running","host":"w1","session":"srv:s1"}' '{"slug":"b","state":"running","host":"w1","session":"srv:s2"}'
}
asked() { grep -c . "$NOTES_FIXTURE/asked.log" 2>/dev/null || true; }

@test "room_sessions: a kick does not ask a session it found live again, and asks a dead one again" {
  worker_stub
  KICK=1 SCRATCH=$BATS_TEST_TMPDIR
  run room_sessions "$(two_sessions)"
  assert_success
  assert_line 'w1|srv|s1 0'
  assert_line 'w1|srv|s2 1'
  assert_equal "$(asked)" 1
  assert_equal "$(cat "$NOTES_FIXTURE/asked.log")" 'w1  srv:s1 srv:s2'
  # The live answer (rc 0) is kept in the kick's file: the next read of the kick asks only the one it did not find live.
  assert_equal "$(cat "$BATS_TEST_TMPDIR/kick-live")" 'w1|srv|s1'
  : > "$NOTES_FIXTURE/asked.log"
  run room_sessions "$(two_sessions)"
  assert_line 'w1|srv|s1 0'
  assert_line 'w1|srv|s2 1'
  assert_equal "$(cat "$NOTES_FIXTURE/asked.log")" 'w1  srv:s2'
  # With nothing left to ask, no ssh at all.
  : > "$NOTES_FIXTURE/asked.log"
  run room_sessions '{"slug":"a","state":"running","host":"w1","session":"srv:s1"}'
  assert_output 'w1|srv|s1 0'
  assert_equal "$(asked)" 0
}

@test "room_sessions: outside a kick every session is asked, whatever the kick's file holds (negative control)" {
  worker_stub
  KICK='' SCRATCH=$BATS_TEST_TMPDIR
  echo 'w1|srv|s1' > "$BATS_TEST_TMPDIR/kick-live"
  run room_sessions "$(two_sessions)"
  assert_success
  assert_equal "$(cat "$NOTES_FIXTURE/asked.log")" 'w1  srv:s1 srv:s2'
  assert_equal "$(cat "$BATS_TEST_TMPDIR/kick-live")" 'w1|srv|s1'   # nor is anything added to it
}

@test "room_sessions: a worker that did not answer is live to this read but not kept for the kick (cannot-tell)" {
  fleet_hosts() { :; }
  host_sessions() { echo "$1 $2" >> "$NOTES_FIXTURE/asked.log"; }   # the ssh failed: no answer at all
  KICK=1 SCRATCH=$BATS_TEST_TMPDIR
  run room_sessions "$(two_sessions)"
  assert_success
  assert_line 'w1|srv|s1 0'
  assert_line 'w1|srv|s2 0'
  [ ! -s "$BATS_TEST_TMPDIR/kick-live" ]
}

@test "kick_cache: a path in the kick's scratch, none outside a kick or with no scratch" {
  KICK=1 SCRATCH=/s run kick_cache live
  assert_output /s/kick-live
  KICK='' SCRATCH=/s run kick_cache live
  assert_output ''
  KICK=1 SCRATCH='' run kick_cache live
  assert_output ''
}
