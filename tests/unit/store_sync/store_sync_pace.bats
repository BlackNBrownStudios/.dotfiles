#!/usr/bin/env bats
# What keeps the agent store's commits down (ar-13273): a background sync waits out its host's pace, and `fresh`, a read, commits the coordination paths alone.
# The wait itself is unit-tested in the fleet crate (store_sync/pace.rs); here a held .sync/pace-wait stands for the sync that waits, so nothing sleeps.
# One of the tests/unit/store_sync/*.bats files, split so CI shards can spread them; the fixtures and setup they share are in common.bash beside it.

load 'common'

# waiting <machine>: a paced sync waits there, holding the pace lock on fd 7.
waiting() {
  mkdir -p "$SANDBOX/$1/.sync"
  exec 7>"$SANDBOX/$1/.sync/pace-wait"
  flock 7
}

@test "a background write beside a sync waiting out the pace is left to it, and goes with the next one" {
  export STORE_SYNC_PACE_S=60
  peer a
  waiting a
  local before; before=$(tip "$ORIGIN")
  echo 'state: done' > "$SANDBOX/a/queue/item.md"
  run on a --now --bg
  assert_success
  assert_equal "$(tip "$ORIGIN")" "$before"
  assert_equal "$(tip "$SANDBOX/a")" "$before"
  # The waiter's turn: no commit of this host is younger than the pace, so it goes at once.
  exec 7>&-
  run on a --now --bg
  assert_success
  assert_equal "$(show "$ORIGIN" queue/item.md)" 'state: done'
}

@test "a hold, a watch request and a foreground --now never wait for the pace" {
  export STORE_SYNC_PACE_S=60
  peer a
  waiting a
  mkdir -p "$SANDBOX/a/holds" "$SANDBOX/a/watch-requests"
  echo 'by: me' > "$SANDBOX/a/holds/dispatch"
  run on a --now --bg
  assert_success
  assert_equal "$(show "$ORIGIN" holds/dispatch)" 'by: me'
  echo 'answer' > "$SANDBOX/a/watch-requests/r1"
  run on a --now --bg
  assert_success
  assert_equal "$(show "$ORIGIN" watch-requests/r1)" 'answer'
  echo 'state: done' > "$SANDBOX/a/queue/item.md"
  run on a --now
  assert_success
  assert_equal "$(show "$ORIGIN" queue/item.md)" 'state: done'
}

@test "fresh merges origin and commits the coordination paths, and leaves every other dirty file to the full syncs" {
  peer a; peer b
  echo 'state: done' > "$SANDBOX/a/queue/item.md"
  on a
  mkdir -p "$SANDBOX/b/asks/p" "$SANDBOX/b/sessions/p"
  echo 'mine' > "$SANDBOX/b/asks/p/A2.md"
  echo 'a note' > "$SANDBOX/b/sessions/p/note.md"
  run on b fresh
  assert_success
  assert_equal "$(cat "$SANDBOX/b/queue/item.md")" 'state: done'
  assert_equal "$(show "$ORIGIN" asks/p/A2.md)" 'mine'
  run show "$ORIGIN" sessions/p/note.md
  assert_failure
  assert_equal "$(cat "$SANDBOX/b/sessions/p/note.md")" 'a note'
  # Negative control: the plain sync takes it.
  run on b
  assert_success
  assert_equal "$(show "$ORIGIN" sessions/p/note.md)" 'a note'
}

@test "two background writes in a row are committed a pace apart: the pace reads the commits the engine writes" {
  # Real time, 2 s of it: the wait is the engine's own, and this is what fails when a commit subject changes here and not in pace.rs.
  export STORE_SYNC_PACE_S=2
  peer a
  echo 'state: one' > "$SANDBOX/a/queue/item.md"
  on a --now --bg
  local first; first=$(git -C "$SANDBOX/a" log -1 --no-merges --format=%ct)
  echo 'state: two' > "$SANDBOX/a/queue/item.md"
  run on a --now --bg
  assert_success
  assert_equal "$(show "$ORIGIN" queue/item.md)" 'state: two'
  local second; second=$(git -C "$SANDBOX/a" log -1 --no-merges --format=%ct)
  assert [ "$second" -ge $((first + 2)) ]
}
