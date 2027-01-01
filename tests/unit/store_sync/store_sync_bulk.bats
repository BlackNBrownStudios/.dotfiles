#!/usr/bin/env bats
# store-sync's bulk paths (agent.attributes, store-sync=bulk): what a plain sync leaves to the timer's --bulk pass.
# One of the tests/unit/store_sync/*.bats files, split so CI shards can spread them; the fixtures and setup they share are in common.bash beside it.

load 'common'

@test "a plain sync leaves the growing logs to the bulk pass, and makes no commit when only they changed (ar-12658)" {
  # fleet-dispatch pushes the store with a plain sync on each start round and on each worker, and each one
  # committed every growing log whole: about 13k commits and 90 GB of blobs a day (2026-12-30).
  peer a
  mkdir -p "$SANDBOX/a/shepherd/watch.d" "$SANDBOX/a/sessions/p/sessions.d"
  echo 'line 1' > "$SANDBOX/a/shepherd/watch.d/live-a.log"
  echo '{"a":1}' > "$SANDBOX/a/sessions/p/sessions.jsonl"
  echo '{"a":2}' > "$SANDBOX/a/sessions/p/sessions.d/live-a.jsonl"
  local before
  before=$(tip "$SANDBOX/a")
  run on a
  assert_success
  assert_equal "$(tip "$SANDBOX/a")" "$before"
  run show "$ORIGIN" shepherd/watch.d/live-a.log
  assert_failure
  # A path outside the bulk list still goes with a plain sync, and the logs stay out of its commit.
  echo 'a note' > "$SANDBOX/a/sessions/p/note.md"
  run on a
  assert_success
  assert_equal "$(show "$ORIGIN" sessions/p/note.md)" 'a note'
  run show "$ORIGIN" sessions/p/sessions.jsonl
  assert_failure
  run show "$ORIGIN" sessions/p/sessions.d/live-a.jsonl
  assert_failure
  # The timer's bulk pass commits them.
  run on a --bulk
  assert_success
  assert_equal "$(show "$ORIGIN" shepherd/watch.d/live-a.log)" 'line 1'
  assert_equal "$(show "$ORIGIN" sessions/p/sessions.jsonl)" '{"a":1}'
  assert_equal "$(show "$ORIGIN" sessions/p/sessions.d/live-a.jsonl)" '{"a":2}'
}

@test "a log adopted into segments while a peer appended to its one file merges on a plain sync (ar-13264)" {
  peer a
  peer b
  mkdir -p "$SANDBOX/a/sessions/p"
  printf '{"n":%s}\n' 1 2 3 > "$SANDBOX/a/sessions/p/sessions.jsonl"
  run on a --bulk
  assert_success
  run on b
  assert_success
  echo '{"n":"late"}' >> "$SANDBOX/b/sessions/p/sessions.jsonl"
  run on b --bulk
  assert_success
  mkdir "$SANDBOX/a/sessions/p/sessions.d"
  mv "$SANDBOX/a/sessions/p/sessions.jsonl" "$SANDBOX/a/sessions/p/sessions.d/0000000000-adopted.jsonl"
  # A bare delete of the one file would conflict with the peer's append and stop the sync.
  run on a
  assert_success
  assert_equal "$(show "$ORIGIN" sessions/p/sessions.d/0000000000-adopted.jsonl)" \
    "$(printf '{"n":%s}\n' 1 2 3 '"late"')"
  run show "$ORIGIN" sessions/p/sessions.jsonl
  assert_failure
}
