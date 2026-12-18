#!/usr/bin/env bats
# store-sync, the backup: snapshot lineage, files over the host's limit, the failure streak, its pacing and its page.
# One of the tests/unit/store_sync/*.bats files, split so CI shards can spread them; the fixtures and setup they share are in common.bash beside it.
# shard-seconds: 10 (estimated by test share of store_sync_clone.bats)

load 'common'

@test "a dead backup pages once after an hour, not while offline, and once on recovery" {
  notes_clone n
  local fails="$SANDBOX/home-n/.local/state/notes-sync/backup-failures"
  printf '#!/bin/sh\nexit 1\n' > "$BACKUP/hooks/pre-receive"
  chmod +x "$BACKUP/hooks/pre-receive"
  echo 1 > "$SANDBOX/n/today.md"; notes_on n >/dev/null
  [ -s "$fails" ]
  # Just inside the hour: no page however many syncs run.
  echo "$(( $(date +%s) - 3500 ))" > "$fails"
  echo 2 > "$SANDBOX/n/today.md"; notes_on n >/dev/null
  echo 3 > "$SANDBOX/n/today.md"; notes_on n >/dev/null
  assert_equal "$(pages)" 0
  # Negative control: offline, origin and backup both unreachable, so the streak is not judged.
  echo "$(( $(date +%s) - 3700 ))" > "$fails"
  mv "$ORIGIN" "$R/origin.down"; mv "$BACKUP" "$R/backup.down"
  notes_on n >/dev/null
  mv "$R/origin.down" "$ORIGIN"; mv "$R/backup.down" "$BACKUP"
  assert_equal "$(pages)" 0
  notes_on n >/dev/null
  echo 4 > "$SANDBOX/n/today.md"; notes_on n >/dev/null
  assert_equal "$(pages)" 1
  grep -q 'agent-notify.*-p high.*has not taken a write.*for 6[0-9] minutes' "$NOTES_FIXTURE/calls.log"
  rm "$BACKUP/hooks/pre-receive"
  touch -d '-31 minutes' "${fails%/*}/backup-tried"
  run notes_on n
  assert_output --partial "backup at"
  assert_equal "$(pages)" 2
  grep -q 'agent-notify.*-p normal.*took HEAD again' "$NOTES_FIXTURE/calls.log"
  [ ! -e "$fails" ]
}

@test "a backup that keeps refusing HEAD is retried once per half hour, and origin still syncs" {
  notes_clone n
  local tried="$SANDBOX/home-n/.local/state/notes-sync/backup-tried"
  printf '#!/bin/sh\necho try >> "%s"\nexit 1\n' "$R/backup-tries" > "$BACKUP/hooks/pre-receive"
  chmod +x "$BACKUP/hooks/pre-receive"
  # The sync that starts the streak tries backup; the next one already waits.
  echo 1 > "$SANDBOX/n/today.md"; notes_on n >/dev/null
  local tries; tries=$(wc -l < "$R/backup-tries")
  echo 3 > "$SANDBOX/n/today.md"
  run notes_on n
  assert_output --partial "COMPLETE: origin at"
  assert_output --partial "retried every 30 min"
  assert_equal "$(show "$ORIGIN" today.md)" "3"
  assert_equal "$(wc -l < "$R/backup-tries")" "$tries"
  # Past the half hour the next sync tries backup again.
  touch -d '-31 minutes' "$tried"
  echo 4 > "$SANDBOX/n/today.md"; notes_on n >/dev/null
  [ "$(wc -l < "$R/backup-tries")" -gt "$tries" ]
}

@test "a history holding a file over backup's limit pushes a snapshot that leaves it out, and backup's master stays put (ar-10056)" {
  notes_clone n
  local master; master=$(tip "$BACKUP")
  printf '#!/bin/sh\necho try >> "%s"\n' "$R/backup-tries" > "$BACKUP/hooks/pre-receive"
  chmod +x "$BACKUP/hooks/pre-receive"
  head -c 2048 /dev/zero > "$SANDBOX/n/big file.bin"
  echo 1 > "$SANDBOX/n/today.md"
  git -C "$SANDBOX/n" add -A && git -C "$SANDBOX/n" commit -q -m big
  # Gone from HEAD, still in history: only the tree the snapshot is built from counts.
  git -C "$SANDBOX/n" rm -q "big file.bin" && git -C "$SANDBOX/n" commit -q -m drop
  head -c 2048 /dev/zero > "$SANDBOX/n/kept big.bin"
  run env STORE_BACKUP_MAX_FILE_BYTES=1024 HOME="$SANDBOX/home-n" NOTES_DIR="$SANDBOX/n" "$BIN" --store notes
  assert_success
  assert_output --partial "COMPLETE: origin at"
  assert_output --partial "backup at"
  assert_output --partial "leaves out 1 file(s) over its 0 MB file limit: kept big.bin (0 MB)"
  git -C "$ORIGIN" cat-file -e "master:kept big.bin"
  assert_equal "$(on_snap "$BACKUP" today.md)" "1"
  run git -C "$BACKUP" cat-file -e "snapshot:kept big.bin"
  assert_failure
  # The snapshot's only parent is backup's master, so none of origin's history, the big file included, went up.
  assert_equal "$(git -C "$BACKUP" rev-parse snapshot^)" "$master"
  run git -C "$BACKUP" rev-parse -q --verify "snapshot^2"
  assert_failure
  assert_equal "$(tip "$BACKUP")" "$master"
  assert_equal "$(wc -l < "$R/backup-tries")" 1
  [ ! -e "$SANDBOX/home-n/.local/state/notes-sync/backup-failures" ]
  # A second sync with no change pushes nothing and logs the left-out file no more.
  run env STORE_BACKUP_MAX_FILE_BYTES=1024 HOME="$SANDBOX/home-n" NOTES_DIR="$SANDBOX/n" "$BIN" --store notes
  assert_success
  assert_output --partial "backup at"
  refute_output --partial "leaves out"
  assert_equal "$(wc -l < "$R/backup-tries")" 1
  assert_equal "$(tip "$BACKUP")" "$master"
}

@test "a new write lands on backup as the next snapshot on the last one, still leaving the big file out (ar-10056)" {
  notes_clone n
  head -c 2048 /dev/zero > "$SANDBOX/n/big.bin"
  echo 1 > "$SANDBOX/n/today.md"
  env STORE_BACKUP_MAX_FILE_BYTES=1024 HOME="$SANDBOX/home-n" NOTES_DIR="$SANDBOX/n" "$BIN" --store notes >/dev/null
  local first; first=$(git -C "$BACKUP" rev-parse snapshot)
  echo 2 > "$SANDBOX/n/today.md"
  run env STORE_BACKUP_MAX_FILE_BYTES=1024 HOME="$SANDBOX/home-n" NOTES_DIR="$SANDBOX/n" "$BIN" --store notes
  assert_success
  assert_output --partial "backup at"
  assert_equal "$(git -C "$BACKUP" rev-parse snapshot^)" "$first"
  assert_equal "$(on_snap "$BACKUP" today.md)" "2"
  run git -C "$BACKUP" cat-file -e "snapshot:big.bin"
  assert_failure
}

@test "a machine behind a peer's snapshot pushes nothing over it, and takes it on once origin brings the peer's write (ar-10056)" {
  peer a; peer b
  echo a > "$SANDBOX/a/queue/a.md"
  run on a --now
  assert_success
  local first; first=$(git -C "$BACKUP" rev-parse snapshot)
  # b cannot reach origin, so it has not merged a's write: its tree would drop queue/a.md from backup.
  mv "$ORIGIN" "$R/origin.down"
  echo b > "$SANDBOX/b/queue/b.md"
  run on b --now
  assert_failure
  assert_output --partial "which this clone has not merged yet"
  assert_equal "$(git -C "$BACKUP" rev-parse snapshot)" "$first"
  assert_equal "$(on_snap "$BACKUP" queue/a.md)" a
  mv "$R/origin.down" "$ORIGIN"
  run on b
  assert_success
  assert_output --partial "COMPLETE"
  assert_equal "$(git -C "$BACKUP" rev-parse snapshot^)" "$first"
  assert_equal "$(on_snap "$BACKUP" queue/a.md)" a
  assert_equal "$(on_snap "$BACKUP" queue/b.md)" b
}

@test "a sync whose origin refused HEAD starts no backup failure streak, as backup follows origin (after-deploy 6045)" {
  peer a
  local fails="$SANDBOX/a/.sync/backup-failures"
  printf '#!/bin/sh\nexit 1\n' > "$ORIGIN/hooks/pre-receive"
  printf '#!/bin/sh\nexit 1\n' > "$BACKUP/hooks/pre-receive"
  chmod +x "$ORIGIN/hooks/pre-receive" "$BACKUP/hooks/pre-receive"
  echo 'state: open' > "$SANDBOX/a/queue/one.md"
  run on a
  assert_failure
  assert_output --partial "ERROR: origin did not take"
  assert_output --partial "backup failed"
  [ ! -e "$fails" ]
  # Negative control: once origin takes HEAD, a backup that still refuses it starts the streak.
  rm "$ORIGIN/hooks/pre-receive"
  run on a
  assert_success
  assert_output --partial "backup failed"
  [ -s "$fails" ]
}

@test "a --now sync with a backup retry due leaves it to the timer's bulk pass, so the write is not held behind it (hc-2065)" {
  peer a
  local tried="$SANDBOX/a/.sync/backup-tried"
  printf '#!/bin/sh\necho try >> "%s"\nexit 1\n' "$R/backup-tries" > "$BACKUP/hooks/pre-receive"
  chmod +x "$BACKUP/hooks/pre-receive"
  # A bulk sync starts the streak: its own backup push fails, so backup is behind from here on.
  echo 'state: open' > "$SANDBOX/a/queue/one.md"
  on a >/dev/null
  local tries; tries=$(wc -l < "$R/backup-tries")
  # Past the half hour the retry is due, but a --now sync (a write hook's) never waits on it: each
  # try holds the lock for its whole upload, and a worker's queue item queued behind one reached
  # the fleet home 7 minutes after the notes sync had carried its started row (2026-12-11).
  touch -d '-31 minutes' "$tried"
  echo 'state: running' > "$SANDBOX/a/queue/one.md"
  run on a --now
  assert_success
  assert_output --partial "COMPLETE: origin at"
  assert_output --partial "retried every 30 min by the bulk pass"
  assert_equal "$(show "$ORIGIN" queue/one.md)" "state: running"
  assert_equal "$(wc -l < "$R/backup-tries")" "$tries"
  # The stamp was left untouched, so the retry is still due: the timer's bulk pass tries backup.
  [ -z "$(find "$tried" -mmin -30)" ]
  echo 'state: done' > "$SANDBOX/a/queue/one.md"
  on a >/dev/null
  [ "$(wc -l < "$R/backup-tries")" -gt "$tries" ]
}
