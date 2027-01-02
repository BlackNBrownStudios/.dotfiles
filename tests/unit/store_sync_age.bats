#!/usr/bin/env bats
# store-sync-age: the probe behind the store-sync-fresh Sentinel watch. It reads the newest
# COMPLETE line of store-sync's sync.log (BACKUP, SKIP and ERROR lines never count as a sync), the
# conflict file beside it, and with --peers each worker's own store over a stub ssh.

setup() {
  bats_require_minimum_version 1.5.0
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  BIN="$BATS_TEST_DIRNAME/../../.local/bin/store-sync-age"
  LOG="$BATS_TEST_TMPDIR/sync.log"
  # A fixed clock: 2026-11-17 12:00:00 local, so no test reads the wall time.
  NOW="$(date -d '2026-11-17 12:00:00' +%s)"
  export STORE_SYNC_NOW="$NOW"
}

@test "a COMPLETE line 10 minutes old is current" {
  printf '[2026-11-17 11:50:00] [h] COMPLETE: Sync finished\n' > "$LOG"
  run "$BIN" "$LOG"
  assert_success
  assert_output --partial "10 min ago"
}

@test "a COMPLETE line 45 minutes old is stale and exits 1" {
  printf '[2026-11-17 11:15:00] [h] COMPLETE: Sync finished\n' > "$LOG"
  run "$BIN" "$LOG"
  assert_failure 1
  assert_output --partial "stale"
}

@test "later SKIP and ERROR lines do not refresh the last COMPLETE" {
  {
    printf '[2026-11-17 10:00:00] [h] COMPLETE: Sync finished\n'
    printf '[2026-11-17 11:45:00] [h] SKIP: origin unreachable: 403\n'
    printf '[2026-11-17 11:59:00] [h] ERROR: Fetch failed\n'
  } > "$LOG"
  run "$BIN" "$LOG"
  assert_failure 1
  assert_output --partial "120 min ago"
}

@test "--max-min moves the limit" {
  printf '[2026-11-17 11:15:00] [h] COMPLETE: Sync finished\n' > "$LOG"
  run "$BIN" --max-min 60 "$LOG"
  assert_success
}

@test "a run of NUL bytes from an unclean shutdown does not hide the COMPLETE line it runs into" {
  {
    printf '[2026-11-17 09:00:00] [h] COMPLETE: Sync finished\n'
    # The NULs run into the newest line, as on razer-laptop's sync.log line 5545.
    head -c 227 /dev/zero
    printf '[2026-11-17 11:50:00] [h] COMPLETE: Sync finished\n'
  } > "$LOG"
  run --separate-stderr "$BIN" "$LOG"
  assert_success
  assert_output --partial "10 min ago"
  assert_equal "$stderr" ""
}

@test "a stale log with a NUL run still names its last SKIP or ERROR line" {
  {
    printf '[2026-11-17 10:00:00] [h] COMPLETE: Sync finished\n'
    head -c 227 /dev/zero
    printf '[2026-11-17 11:59:00] [h] ERROR: Fetch failed\n'
  } > "$LOG"
  run "$BIN" "$LOG"
  assert_failure 1
  assert_output --partial "last problem: [2026-11-17 11:59:00] [h] ERROR: Fetch failed"
}

@test "a missing log is unreadable, not a pass" {
  run "$BIN" "$BATS_TEST_TMPDIR/none.log"
  assert_failure 1
  assert_output --regexp '^unreadable: '
}

@test "a log with no COMPLETE line is unreadable" {
  printf '[2026-11-17 11:59:00] [h] ERROR: Fetch failed\n' > "$LOG"
  run "$BIN" "$LOG"
  assert_failure 1
  assert_output --regexp '^unreadable: '
}

@test "a bad --max-min is a usage error" {
  run "$BIN" --max-min soon "$LOG"
  assert_failure 2
}

@test "the newest COMPLETE line wins over an older one" {
  {
    printf '[2026-11-17 08:00:00] [h] COMPLETE: Sync finished\n'
    printf '[2026-11-17 11:55:00] [h] COMPLETE: Sync finished\n'
  } > "$LOG"
  run "$BIN" "$LOG"
  assert_success
  assert_output --partial "5 min ago"
}

@test "a stamp in the future is unreadable, never current" {
  printf '[2026-11-17 13:00:00] [h] COMPLETE: Sync finished\n' > "$LOG"
  run "$BIN" "$LOG"
  assert_failure 1
  assert_output --regexp '^unreadable: '
}

@test "a stale trip names the last SKIP or ERROR line" {
  {
    printf '[2026-11-17 10:00:00] [h] COMPLETE: Sync finished\n'
    printf '[2026-11-17 11:45:00] [h] SKIP: origin unreachable: 403\n'
  } > "$LOG"
  run "$BIN" "$LOG"
  assert_failure 1
  assert_output --partial "last problem: [2026-11-17 11:45:00] [h] SKIP: origin unreachable: 403"
}

@test "an unknown flag and a --max-min with no value are usage errors" {
  run "$BIN" --nope
  assert_failure 2
  run "$BIN" --max-min
  assert_failure 2
}

@test "a merge conflict with origin is stuck even beside a fresh COMPLETE" {
  {
    printf '[2026-11-17 11:30:00] [h] ERROR: merging origin conflicts in queue/a.md daylog/x.json ; resolve by hand in ~/.agent (local commits kept, nothing pushed)\n'
    printf '[2026-11-17 11:45:00] [h] ERROR: merging origin conflicts in the same files as last time; resolve by hand\n'
    printf '[2026-11-17 11:55:00] [h] COMPLETE: Sync finished\n'
  } > "$LOG"
  printf 'abc def\n' > "$BATS_TEST_TMPDIR/conflict"
  run "$BIN" "$LOG"
  assert_failure 1
  assert_output --regexp '^store sync stuck: '
  # Negative control: the same log with the conflict resolved is current.
  rm "$BATS_TEST_TMPDIR/conflict"
  run "$BIN" "$LOG"
  assert_success
}

@test "a conflict on a store that never completed a sync is stuck, not unreadable" {
  printf '[2026-11-17 11:30:00] [h] ERROR: merging origin conflicts in queue/a.md ; resolve by hand\n' > "$LOG"
  : > "$BATS_TEST_TMPDIR/conflict"
  run "$BIN" "$LOG"
  assert_failure 1
  refute_output --regexp '^unreadable: '
}

# --peers: a stub ssh runs the worker's command here, with HOME at that worker's own fake home,
# so each peer reads its own .agent/.sync. peer.rc-<dest> makes ssh itself fail.
peers_setup() {
  export FLEET_HOST=home
  export FLEET_HOSTS_JSON='{"name":"home","dest":"kb@home","port":22}
{"name":"razer-laptop","dest":"kb@razer","port":22}
{"name":"hp-victus","dest":"kb@victus","port":22}'
  mkdir -p "$BATS_TEST_TMPDIR/bin"
  cat > "$BATS_TEST_TMPDIR/bin/ssh" <<STUB
#!/usr/bin/env bash
for a; do case "\$a" in kb@*) dest=\${a#kb@} ;; esac; done
echo "\$dest" >> "$BATS_TEST_TMPDIR/ssh.log"
[ ! -f "$BATS_TEST_TMPDIR/peer.rc-\$dest" ] || exit "\$(cat "$BATS_TEST_TMPDIR/peer.rc-\$dest")"
unset NOTES_SYNC_LOG   # a worker reads its own notes log, never this machine's override
HOME="$BATS_TEST_TMPDIR/home-\$dest" exec sh -c "\${*: -2}"
STUB
  chmod +x "$BATS_TEST_TMPDIR/bin/ssh"
  export PATH="$BATS_TEST_TMPDIR/bin:$PATH"
  local h
  for h in razer victus; do
    mkdir -p "$BATS_TEST_TMPDIR/home-$h/.agent/.sync" "$BATS_TEST_TMPDIR/home-$h/.local/bin"
    ln -s "$BIN" "$BATS_TEST_TMPDIR/home-$h/.local/bin/store-sync-age"
    : > "$BATS_TEST_TMPDIR/home-$h/.agent/.sync/peer"
    printf '[2026-11-17 11:55:00] [%s] COMPLETE: origin at abc\n' "$h" > "$BATS_TEST_TMPDIR/home-$h/.agent/.sync/sync.log"
  done
  printf '[2026-11-17 11:50:00] [home] COMPLETE: Sync finished\n' > "$LOG"
}

@test "--peers: every store current is green (negative control)" {
  peers_setup
  run "$BIN" --peers "$LOG"
  assert_success
  assert_output "store sync current: last COMPLETE 10 min ago (limit 30)"
  run cat "$BATS_TEST_TMPDIR/ssh.log"
  assert_output $'razer\nvictus'
}

# commits_at <clone> <count> <when>: <count> empty commits dated <when>, on one line of history.
commits_at() {
  local at n
  at=$(date -d "$3" +%s)
  for ((n = 0; n < $2; n++)); do
    printf 'commit refs/heads/master\ncommitter t <t@example.invalid> %s +0000\ndata 1\nx\n' "$at"
    [ "$n" -gt 0 ] || ! git -C "$1" rev-parse -q --verify refs/heads/master >/dev/null || printf 'from refs/heads/master^0\n'
  done | git -C "$1" fast-import --quiet
}

@test "--peers: a day of too many store commits is red while it lasts, and a quiet last hour clears it (ar-13273)" {
  peers_setup
  local store="$BATS_TEST_TMPDIR/store"
  git init -q -b master "$store"
  mkdir -p "$store/.sync"
  cp "$LOG" "$store/.sync/sync.log"
  commits_at "$store" 10001 '2026-11-17 08:00:00'
  run "$BIN" --peers "$store/.sync/sync.log"
  assert_success
  commits_at "$store" 500 '2026-11-17 11:30:00'
  run "$BIN" --peers "$store/.sync/sync.log"
  assert_failure 1
  assert_line --index 0 "store sync red on home: store sync commits: 10501 in 24 h (limit 10000) and 500 in the last hour; what makes them: agent-queue docs/troubleshooting.md"
  assert_line --index 1 --partial "store sync current"
  # Dispatch's own read of the store asks about origin alone.
  run "$BIN" --origin "$store/.sync/sync.log"
  assert_success
}

# big_file_commits <clone> <path> <count> <when>: <count> commits dated <when>, each a new 30 MB version of <path>.
# bigFileThreshold: git then tries no delta between versions, which halves the import's time.
big_file_commits() {
  local at n
  at=$(date -d "$4" +%s)
  for ((n = 0; n < $3; n++)); do
    printf 'commit refs/heads/master\ncommitter t <t@example.invalid> %s +0000\ndata 1\nx\n' "$at"
    [ "$n" -gt 0 ] || ! git -C "$1" rev-parse -q --verify refs/heads/master >/dev/null || printf 'from refs/heads/master^0\n'
    printf 'M 100644 inline %s\ndata 30000000\n%-30000000s\n' "$2" "$at $n"
  done | git -C "$1" -c core.bigFileThreshold=1m fast-import --quiet
}

@test "--peers: a file over the cap rewritten by many commits is red by name, and a quiet last hour clears it (ar-13265)" {
  peers_setup
  local store="$BATS_TEST_TMPDIR/store"
  git init -q -b master "$store"
  mkdir -p "$store/.sync"
  cp "$LOG" "$store/.sync/sync.log"
  big_file_commits "$store" shepherd/watch.log 72 '2026-11-17 08:00:00'
  run "$BIN" --peers "$store/.sync/sync.log"
  assert_success
  big_file_commits "$store" shepherd/watch.log 4 '2026-11-17 11:30:00'
  run "$BIN" --peers "$store/.sync/sync.log"
  assert_failure 1
  assert_line --index 0 "store sync red on home: store sync big files: shepherd/watch.log 2174 MiB in 76 commits in 24 h (limit 2048 MiB a file); keep each as segments: agent-queue docs/troubleshooting.md"
  assert_line --index 1 --partial "store sync current"
}

@test "--peers: a worker stuck in a conflict turns the check red, and leads the output" {
  peers_setup
  : > "$BATS_TEST_TMPDIR/home-razer/.agent/.sync/conflict"
  run "$BIN" --peers "$LOG"
  assert_failure 1
  assert_line --index 0 --regexp '^store sync red on razer-laptop: store sync stuck: '
  assert_line --index 1 --partial "store sync current"
}

@test "--peers: a stale worker is red" {
  peers_setup
  printf '[2026-11-17 09:00:00] [victus] COMPLETE: origin at abc\n' > "$BATS_TEST_TMPDIR/home-victus/.agent/.sync/sync.log"
  run "$BIN" --peers "$LOG"
  assert_failure 1
  assert_line --index 0 --partial "store sync red on hp-victus: store sync stale: last COMPLETE 180 min ago"
}

@test "--peers: a red worker is never hidden behind this machine's unreadable log" {
  peers_setup
  rm "$LOG"
  : > "$BATS_TEST_TMPDIR/home-razer/.agent/.sync/conflict"
  run "$BIN" --peers "$LOG"
  assert_failure 1
  refute_line --regexp '^unreadable: '
  assert_line --partial "this machine: unreadable: "
}

@test "--peers: a worker ssh cannot reach, or one that never joined the store, is not red" {
  peers_setup
  echo 255 > "$BATS_TEST_TMPDIR/peer.rc-razer"
  rm "$BATS_TEST_TMPDIR/home-victus/.agent/.sync/peer"
  printf '[2026-11-17 09:00:00] [victus] COMPLETE: origin at abc\n' > "$BATS_TEST_TMPDIR/home-victus/.agent/.sync/sync.log"
  run "$BIN" --peers "$LOG"
  assert_success
  assert_line "did not answer (fleet-liveness reports it): razer-laptop"
}

@test "without --peers only this machine is read" {
  peers_setup
  : > "$BATS_TEST_TMPDIR/home-razer/.agent/.sync/conflict"
  run "$BIN" "$LOG"
  assert_success
  [ ! -e "$BATS_TEST_TMPDIR/ssh.log" ]
}

@test "--peers: a worker that joined the store but has no sync log is red, not could-not-check" {
  peers_setup
  rm "$BATS_TEST_TMPDIR/home-razer/.agent/.sync/sync.log"
  run "$BIN" --peers "$LOG"
  assert_failure 1
  assert_line --index 0 --regexp '^store sync red on razer-laptop: unreadable: '
  refute_line --regexp '^unreadable: '
}

@test "--peers: a worker whose probe fails for another reason is red, and its stderr says why" {
  peers_setup
  rm "$BATS_TEST_TMPDIR/home-razer/.local/bin/store-sync-age"
  printf '#!/bin/sh\necho "store-sync-age: broken here" >&2\nexit 3\n' > "$BATS_TEST_TMPDIR/home-razer/.local/bin/store-sync-age"
  chmod +x "$BATS_TEST_TMPDIR/home-razer/.local/bin/store-sync-age"
  run "$BIN" --peers "$LOG"
  assert_failure 1
  assert_line --index 0 "store sync red on razer-laptop: store-sync-age: broken here"
}

@test "--peers: no fleet roster checks no worker, so a green check reads could-not-check, never green" {
  peers_setup
  export FLEET_HOSTS_JSON=''
  run "$BIN" --peers "$LOG"
  assert_failure 1
  assert_line --index 1 --regexp '^unreadable: no fleet roster'
  # A red one stays red: no line may read could-not-check over it.
  rm "$LOG"
  : > "$BATS_TEST_TMPDIR/conflict"
  run "$BIN" --peers "$LOG"
  assert_failure 1
  assert_line --index 0 --regexp '^store sync red on home: store sync stuck: '
  refute_line --regexp '^unreadable: '
}

# ar-10911: the probe runs on the fleet-lease holder, a worker when the lease is pinned there, so a red line
# about its own stores names the host as a worker's line does.
@test "--peers: this host's own conflict names the host, as a worker's does" {
  peers_setup
  : > "$BATS_TEST_TMPDIR/conflict"
  run "$BIN" --peers "$LOG"
  assert_failure 1
  assert_line --index 0 --regexp '^store sync red on home: store sync stuck: a merge conflict'
  # Negative control: without --peers the line is about this host alone and stays bare.
  run "$BIN" "$LOG"
  assert_failure 1
  assert_output --regexp '^store sync stuck: '
}

# --notes: the notes store's sync.log (store-sync --store notes, outside the vault) is judged too.
notes_setup() {
  mkdir -p "$BATS_TEST_TMPDIR/notes-sync"
  export NOTES_SYNC_LOG="$BATS_TEST_TMPDIR/notes-sync/sync.log"
  printf '[2026-11-17 11:50:00] [h] COMPLETE: Sync finished\n' > "$LOG"
  printf '[2026-11-17 11:55:00] [h] COMPLETE: Sync finished\n' > "$NOTES_SYNC_LOG"
}

@test "--notes: both stores current is green, one line each" {
  notes_setup
  run "$BIN" --notes "$LOG"
  assert_success
  assert_output $'store sync current: last COMPLETE 10 min ago (limit 30)\nnotes store sync current: last COMPLETE 5 min ago (limit 30)'
}

@test "--notes: a stale notes store turns the check red and says it is the notes store" {
  notes_setup
  printf '[2026-11-16 12:00:00] [h] COMPLETE: Sync finished\n[2026-11-17 11:59:00] [h] ERROR: Fetch failed\n' > "$NOTES_SYNC_LOG"
  run "$BIN" --notes "$LOG"
  assert_failure 1
  assert_line --index 1 --regexp '^notes store sync stale: last COMPLETE 1440 min ago.*ERROR: Fetch failed'
}

@test "--notes: a notes merge conflict is stuck" {
  notes_setup
  : > "$BATS_TEST_TMPDIR/notes-sync/conflict"
  run "$BIN" --notes "$LOG"
  assert_failure 1
  assert_line --index 1 --regexp '^notes store sync stuck: '
}

@test "without --notes a stale notes store is not read (negative control)" {
  notes_setup
  printf '[2026-11-16 12:00:00] [h] COMPLETE: Sync finished\n' > "$NOTES_SYNC_LOG"
  run "$BIN" "$LOG"
  assert_success
  assert_output "store sync current: last COMPLETE 10 min ago (limit 30)"
}

@test "--notes: a red notes store is never hidden behind the agent store's unreadable log" {
  notes_setup
  rm "$LOG"
  : > "$BATS_TEST_TMPDIR/notes-sync/conflict"
  run "$BIN" --notes "$LOG"
  assert_failure 1
  refute_line --regexp '^unreadable: '
  assert_line --index 0 --partial "agent store: unreadable: "
}

@test "--notes: a red agent store is never hidden behind the notes store's unreadable log" {
  notes_setup
  : > "$BATS_TEST_TMPDIR/conflict"
  rm "$NOTES_SYNC_LOG"
  run "$BIN" --notes "$LOG"
  assert_failure 1
  refute_line --regexp '^unreadable: '
  assert_line --index 1 --partial "notes store: unreadable: "
}

@test "--notes: a missing notes log with a current agent store is could-not-check" {
  notes_setup
  rm "$NOTES_SYNC_LOG"
  run "$BIN" --notes "$LOG"
  assert_failure 1
  assert_line --index 1 --regexp '^unreadable: .*notes-sync/sync.log is missing'
}

# --peers --notes: each worker's own notes store is judged beside its agent store (ar-7897).
peer_notes_setup() {
  peers_setup
  notes_setup
  local h
  for h in razer victus; do
    mkdir -p "$BATS_TEST_TMPDIR/home-$h/.local/state/notes-sync"
    printf '[2026-11-17 11:55:00] [%s] COMPLETE: Sync finished\n' "$h" > "$BATS_TEST_TMPDIR/home-$h/.local/state/notes-sync/sync.log"
  done
}

@test "--peers --notes: every notes store current is green (negative control)" {
  peer_notes_setup
  run "$BIN" --peers --notes "$LOG"
  assert_success
  refute_output --partial "red on"
}

@test "--peers --notes: a worker's notes store in a merge conflict is red and names the host" {
  peer_notes_setup
  : > "$BATS_TEST_TMPDIR/home-razer/.local/state/notes-sync/conflict"
  run "$BIN" --peers --notes "$LOG"
  assert_failure 1
  assert_line --index 0 --regexp '^store sync red on razer-laptop: notes store sync stuck: a merge conflict'
  refute_output --partial "hp-victus"
}

@test "--peers --notes: this host's own notes conflict names the host (ar-10911)" {
  peer_notes_setup
  : > "$BATS_TEST_TMPDIR/notes-sync/conflict"
  run "$BIN" --peers --notes "$LOG"
  assert_failure 1
  assert_line --regexp '^store sync red on home: notes store sync stuck: a merge conflict'
  assert_line --index 0 --partial "store sync current"
}

@test "--peers --notes: a worker's stale notes store is red beside a current agent store" {
  peer_notes_setup
  printf '[2026-11-16 09:00:00] [victus] COMPLETE: Sync finished\n' > "$BATS_TEST_TMPDIR/home-victus/.local/state/notes-sync/sync.log"
  run "$BIN" --peers --notes "$LOG"
  assert_failure 1
  assert_line --index 0 --regexp '^store sync red on hp-victus: notes store sync stale: last COMPLETE '
}

@test "--peers --notes: a worker red in both stores names both" {
  peer_notes_setup
  : > "$BATS_TEST_TMPDIR/home-razer/.local/state/notes-sync/conflict"
  : > "$BATS_TEST_TMPDIR/home-razer/.agent/.sync/conflict"
  run "$BIN" --peers --notes "$LOG"
  assert_failure 1
  assert_line --index 0 --regexp '^store sync red on razer-laptop: store sync stuck: .*; notes store sync stuck: '
}

@test "--peers --notes: a worker with no notes sync.log yet has no notes store to judge" {
  peer_notes_setup
  rm "$BATS_TEST_TMPDIR/home-razer/.local/state/notes-sync/sync.log"
  run "$BIN" --peers --notes "$LOG"
  assert_success
}

@test "--peers --notes: a worker that never joined the agent store still has its notes store read" {
  peer_notes_setup
  rm "$BATS_TEST_TMPDIR/home-razer/.agent/.sync/peer"
  : > "$BATS_TEST_TMPDIR/home-razer/.local/state/notes-sync/conflict"
  run "$BIN" --peers --notes "$LOG"
  assert_failure 1
  assert_line --index 0 --regexp '^store sync red on razer-laptop: notes store sync stuck: '
}

@test "--peers --notes: an ssh warning on a red worker's stderr is not part of the red text" {
  peer_notes_setup
  rm "$BATS_TEST_TMPDIR/home-razer/.local/bin/store-sync-age"
  printf '#!/bin/sh\necho "Warning: Permanently added razer to known hosts." >&2\necho "notes store sync stuck: a merge conflict"\nexit 1\n' > "$BATS_TEST_TMPDIR/home-razer/.local/bin/store-sync-age"
  chmod +x "$BATS_TEST_TMPDIR/home-razer/.local/bin/store-sync-age"
  run "$BIN" --peers --notes "$LOG"
  assert_failure 1
  assert_line --index 0 "store sync red on razer-laptop: notes store sync stuck: a merge conflict"
}

@test "--peers without --notes does not read a worker's notes store" {
  peer_notes_setup
  : > "$BATS_TEST_TMPDIR/home-razer/.local/state/notes-sync/conflict"
  run "$BIN" --peers "$LOG"
  assert_success
}

@test "--origin reads a lost side as current, since the sync goes on; without it the lost side is red (ar-7271)" {
  printf '[2026-11-17 11:50:00] [h] COMPLETE: Sync finished\n' > "$LOG"
  mkdir -p "$BATS_TEST_TMPDIR/lost" && : > "$BATS_TEST_TMPDIR/lost/queue__running__x.md.lost-1"
  run "$BIN" "$LOG"
  assert_failure 1
  assert_output --partial "lost a side"
  run "$BIN" --origin "$LOG"
  assert_success
  assert_output --partial "10 min ago"
  # A conflict and a stale sync stay red under --origin.
  : > "$BATS_TEST_TMPDIR/conflict"
  run "$BIN" --origin "$LOG"
  assert_failure 1
  assert_output --partial "merge conflict"
  rm "$BATS_TEST_TMPDIR/conflict"
  printf '[2026-11-17 11:15:00] [h] COMPLETE: Sync finished\n' > "$LOG"
  run "$BIN" --origin "$LOG"
  assert_failure 1
  assert_output --partial "stale"
}

@test "--if-peer says nothing and exits 0 on a machine that never joined the store, and reads one that did" {
  printf '[2026-11-17 09:00:00] [h] COMPLETE: Sync finished\n' > "$LOG"
  run "$BIN" --if-peer "$LOG"
  assert_success
  assert_output ""
  : > "$BATS_TEST_TMPDIR/peer"
  run "$BIN" --if-peer "$LOG"
  assert_failure 1
  assert_output --partial "stale"
}
