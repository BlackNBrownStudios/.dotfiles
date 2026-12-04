#!/usr/bin/env bats
# agent-queue the queue lock: a reader that waits, a writer that gets in, lock-miss lines, and what a child process inherits.
# Everything lives in the sandbox HOME; tmux is the recording stub. The setup and fixtures are in common.bash beside it.
# shard-seconds: 10 (split from the old agent_queue.bats and agent_queue_part2.bats, pro rata to their measured seconds)

load 'common'

@test "a slug is matched exactly, never as the tail of a longer one" {
  "$AQ" add --project game --slug x-first "x"
  "$AQ" add --project game --slug second --after first-missing "y" 2>/dev/null || true
  run "$AQ" add --project game --slug second --after first "y"
  assert_failure; assert_output --partial "no item has that slug"
  run "$AQ" cancel first
  assert_failure
  "$AQ" add --project game --slug first "f"
  run "$AQ" bump first urgent
  assert_success
  [ "$(field "$(item queued x-first)" priority)" = high ]
}

@test "a slow read works from a snapshot, so a writer goes in while it still derives holds (ar-2427)" {
  # The read stalls in its first rbw call, a hold it derives after reading the files: a fake rbw that
  # says it is in on one fifo and waits for the go on another. Events, not timing.
  mkfifo "$SANDBOX/rbw.in" "$SANDBOX/rbw.go"
  printf '#!/usr/bin/env bash\nif [ "$1" = unlocked ] && [ ! -e "%s/rbw.stalled" ]; then\n  : > "%s/rbw.stalled"; echo in > "%s/rbw.in"; read -r _ < "%s/rbw.go"\nfi\nexit 0\n' \
    "$SANDBOX" "$SANDBOX" "$SANDBOX" "$SANDBOX" > "$SANDBOX/rbw-fake"
  chmod +x "$SANDBOX/rbw-fake"
  export AGENT_QUEUE_RBW="$SANDBOX/rbw-fake"
  legacy held "tags: rbw:trading/key" --project game "deploy the key" >/dev/null
  "$AQ" list --json > "$SANDBOX/read.out" 3>&- &
  READER=$!
  # Opened read-write, a fifo never blocks the open: the read's timeout and the go are the only waits,
  # so a reader that never stalls, or a fake already killed, fails the test instead of hanging it.
  read -t 10 -r _ <> "$SANDBOX/rbw.in"
  # The reader is mid-derive. A writer must not wait on it (timeout: the guard, under the 10s give-up).
  run timeout 5 "$AQ" add --project game --slug later "added while the read runs"
  assert_success
  echo go 1<> "$SANDBOX/rbw.go"
  wait "$READER"
  # The read answers from what it read before the write, hold included.
  [ "$(jq -sr 'map(.slug) | join(",")' "$SANDBOX/read.out")" = held ]
  [ "$(jq -r .hold "$SANDBOX/read.out")" = "rbw:trading/key (not in rbw yet)" ]
  run "$AQ" list --json
  [ "$(jq -sr 'map(.slug) | sort | join(",")' <<<"$output")" = held,later ]
}

@test "a waiting writer holds the gate, so overlapping reads cannot starve it" {
  "$AQ" add --project game "one item" >/dev/null
  # A read already in holds .lock shared; a writer arrives and waits on it.
  exec 7> "$AGENT_QUEUE_DIR/.lock"
  flock -s 7
  # Admission off: a capped add first reads the held items, taking .gate for a moment, and the sample below
  # could catch that read in place of the writer's wait.
  AGENT_QUEUE_CAP=0 "$AQ" add --project game "two item" >/dev/null 2>&1 &
  WRITER=$!   # teardown frees it if an assert fails first
  # No event says another process took a flock, so sample it: one bounded loop, 50ms cadence.
  local i
  for i in $(seq 100); do flock -n "$AGENT_QUEUE_DIR/.gate" true || break; sleep 0.05; done
  run flock -n "$AGENT_QUEUE_DIR/.gate" true
  assert_failure
  # A new read queues behind the waiting writer instead of joining the shared hold.
  run timeout 1 "$AQ" list --json
  [ "$status" -eq 124 ]
  flock -u 7; exec 7>&-
  wait "$WRITER" || { cat "$SANDBOX/add.out"; timeout 1 cat <&6; false; }
  run "$AQ" list --json
  assert_success
  [ "$(jq -sr 'map(.slug) | sort | join(",")' <<<"$output")" = one-item,two-item ]
  # Once in, a taker drops the gate: nothing holds it after the writer is done.
  run flock -n "$AGENT_QUEUE_DIR/.gate" true
  assert_success
}

@test "a read waits for a writer, so a list never misses an item mid-move" {
  "$AQ" add --project game "one item" >/dev/null
  # Hold the writers' lock; a read must block on it, not read a half-moved store.
  exec 9> "$AGENT_QUEUE_DIR/.lock"
  flock 9
  run timeout 1 "$AQ" list --json
  [ "$status" -eq 124 ]
  flock -u 9
  run "$AQ" list --json
  assert_success
  [ "$(jq -r .slug <<<"$output")" = one-item ]
  # A store that does not exist yet reads as empty and is not created by the read.
  rm -rf "$AGENT_QUEUE_DIR"
  run "$AQ" list
  assert_success
  [ ! -e "$AGENT_QUEUE_DIR" ]
}

@test "a lock that stays busy past the wait exits 75, not 1, and writes nothing" {
  "$AQ" add --project game "one item" >/dev/null
  exec 9> "$AGENT_QUEUE_DIR/.lock"
  flock 9
  AGENT_QUEUE_LOCK_WAIT=1 run "$AQ" add --project game "two item"
  assert_failure 75
  assert_output --partial "the queue is locked by another writer"
  AGENT_QUEUE_LOCK_WAIT=1 run "$AQ" show one-item --json
  assert_failure 75
  flock -u 9
  run "$AQ" list --json
  [ "$(jq -sr 'map(.slug) | join(",")' <<<"$output")" = one-item ]
}

@test "lock-miss counts the timeouts in its window against its bound, the rotated log too; no log is no misses (ar-4471)" {
  mkdir -p "$AGENT_QUEUE_DIR"
  run "$AQ" lock-miss
  assert_success
  assert_output "0 queue lock misses in the last 1h (bound 3)"
  log="$AGENT_QUEUE_DIR/lock-miss.jsonl"
  now=$(date -u -Is) old=$(date -u -Is -d "-3 hours")
  for t in "$old" "$now" "$now"; do jq -nc --arg ts "$t" '{ts: $ts, cmd: "agent-queue list", caller: "hub"}'; done > "$log"
  jq -nc --arg ts "$now" '{ts: $ts, cmd: "agent-queue add", caller: "dispatch"}' > "$log.1"
  run "$AQ" lock-miss --max 3
  assert_success
  assert_output --partial "3 queue lock misses in the last 1h (bound 3); the latest at $now: agent-queue list from hub"
  run "$AQ" lock-miss --max 2
  assert_failure 1
  run "$AQ" lock-miss --hours 4 --max 3
  assert_failure 1
  assert_output --partial "4 queue lock misses in the last 4h"
}

# ar-5560: every line read "locks":[] on btrfs, so a 14 minute hold by an add stuck on notes named no holder.
@test "lock-miss names the pid and command holding .lock, the writer before a reader, never a waiter" {
  mkdir -p "$AGENT_QUEUE_DIR"
  jq -nc --arg ts "$(date -u -Is)" '{ts: $ts, cmd: "agent-queue show x", caller: "hub",
    locks: [".gate holds WRITE 11", ".lock holds READ 9", ".lock waits READ 12", ".lock holds WRITE 13"],
    procs: [{file: ".gate", pid: 11, cmd: "flock"}, {file: ".lock", pid: 12, cmd: "agent-queue list"},
      {file: ".lock", pid: 9, cmd: "agent-queue show y"},
      {file: ".gate", pid: 13, cmd: "agent-queue add --plan p"}, {file: ".lock", pid: 13, cmd: "agent-queue add --plan p"}]}' \
    > "$AGENT_QUEUE_DIR/lock-miss.jsonl"
  run "$AQ" lock-miss
  assert_success
  assert_output --partial "agent-queue show x from hub, held by 13 agent-queue add --plan p ("
}

# ar-7107: a capped add reads the held items before its lock. On a busy queue that read times out and the add
# stops there, so one add logs one miss. NEGATIVE CONTROL: with the timeout swallowed, it waited again and logged two.
@test "a capped add on a busy queue times out once, in its held-items read" {
  export AGENT_QUEUE_CAP=5
  "$AQ" add --project game "one item" >/dev/null
  mkfifo "$BATS_TEST_TMPDIR/hold"
  flock "$AGENT_QUEUE_DIR/.lock" cat "$BATS_TEST_TMPDIR/hold" &
  holder=$!
  exec 7> "$BATS_TEST_TMPDIR/hold"
  AGENT_QUEUE_LOCK_WAIT=1 run "$AQ" add --project game "two item" 7>&-
  exec 7>&-
  wait "$holder"
  assert_failure 75
  run jq -r .mode "$AGENT_QUEUE_DIR/lock-miss.jsonl"
  assert_output shared
}

# ar-3025: a timeout names who held the lock. NEGATIVE CONTROL: before it, nothing was written and
# 108 dispatch starts failed with no holder on record.
@test "a lock timeout appends one lock-miss line naming the holder, the taker and its mode" {
  "$AQ" add --project game "one item" >/dev/null
  # The holder stays alive while it holds: in a container's pid namespace the kernel hides a
  # /proc/locks entry whose taker has exited, as a bare `flock 9` does. cat opens the fifo only
  # after flock has the lock, so opening its write end here is the signal that the lock is held.
  mkfifo "$BATS_TEST_TMPDIR/hold"
  flock "$AGENT_QUEUE_DIR/.lock" cat "$BATS_TEST_TMPDIR/hold" &
  holder=$!
  exec 7> "$BATS_TEST_TMPDIR/hold"
  # Admission off, so the add's one wait is its exclusive lock: with the cap on, its held-items read before
  # the lock times out first, in shared mode, and the add stops there with one line.
  AGENT_QUEUE_CAP=0 AGENT_QUEUE_LOCK_WAIT=1 run "$AQ" add --project game "two item" 7>&-
  assert_failure 75
  assert_output --partial "lock-miss.jsonl"
  AGENT_QUEUE_LOCK_WAIT=1 run "$AQ" show one-item --json 7>&-
  assert_failure 75
  exec 7>&-
  wait "$holder"
  log="$AGENT_QUEUE_DIR/lock-miss.jsonl"
  [ "$(wc -l < "$log")" = 2 ]
  run jq -r --argjson me "$holder" -s '.[] | [.mode, .stage, (.cmd | test("agent-queue (add|show)")),
    (.locks | index(".lock holds WRITE \($me)") != null), (.procs | any(.pid == $me and .file == ".lock")),
    (.procs | all(.cmd | test("agent-queue") | not))] | map(tostring) | join(" ")' "$log"
  assert_line --index 0 "exclusive lock true true true true"
  assert_line --index 1 "shared lock true true true true"
  # Past 1 MB the log moves to .1 and starts again.
  head -c 1048576 /dev/zero > "$log"
  exec 9> "$AGENT_QUEUE_DIR/.lock"
  flock 9
  AGENT_QUEUE_LOCK_WAIT=1 run "$AQ" show one-item --json 9>&-
  assert_failure 75
  [ "$(stat -c %s "$log.1")" = 1048576 ]
  [ "$(wc -l < "$log")" = 1 ]
}

@test "a lock-miss line names the holder by inode, since on btrfs /proc/locks gives a device stat does not report (ar-3025, ar-5560)" {
  "$AQ" add --project game "one item" >/dev/null
  exec 9> "$AGENT_QUEUE_DIR/.lock"
  flock 9
  # A btrfs subvolume: /proc/locks says 00:24, stat says the subvolume device. The second line has the same device as stat and the next inode: it must not match.
  ino=$(stat -c %i "$AGENT_QUEUE_DIR/.lock")
  printf '1: FLOCK  ADVISORY  WRITE 4242 00:24:%s 0 EOF\n2: FLOCK  ADVISORY  WRITE 4343 %02x:%02x:%s 0 EOF\n' \
    "$ino" "$(stat -c %Hd "$AGENT_QUEUE_DIR/.lock")" "$(stat -c %Ld "$AGENT_QUEUE_DIR/.lock")" "$((ino + 1))" > "$BATS_TEST_TMPDIR/locks"
  AQ_PROC_LOCKS="$BATS_TEST_TMPDIR/locks" AGENT_QUEUE_LOCK_WAIT=1 run "$AQ" show one-item --json 9>&-
  exec 9>&-
  assert_failure 75
  run jq -c '.locks' "$AGENT_QUEUE_DIR/lock-miss.jsonl"
  assert_output '[".lock holds WRITE 4242"]'
}

@test "the store-sync a write starts on exit does not inherit the queue lock" {
  # A sync that held .lock waited out its own sync lock (300s) with every queue writer behind it (2026-11-18).
  printf '#!/usr/bin/env bash\nif [ -e /proc/$$/fd/8 ]; then echo "store-sync fd8=open" >> "$NOTES_FIXTURE/calls.log"; else echo "store-sync fd8=closed" >> "$NOTES_FIXTURE/calls.log"; fi\n' > "$SANDBOX/bin/store-sync"
  chmod +x "$SANDBOX/bin/store-sync"
  run "$AQ" add --project game "Menu: pick sides"
  assert_success
  run cat "$NOTES_FIXTURE/calls.log"
  assert_output --partial "store-sync fd8=closed"
  refute_output --partial "store-sync fd8=open"
}

@test "a queue call made under the write hook's own sync starts no second sync (ar-4050)" {
  # A store-sync stub that called agent-queue started the hook again from that call, and again,
  # ~600 processes that outlived their bats run. The stub stops itself at 3, so a miss fails here, not forever.
  printf '#!/usr/bin/env bash\necho "store-sync $*" >> "$NOTES_FIXTURE/sync.log"\n[ "$(wc -l < "$NOTES_FIXTURE/sync.log")" -ge 3 ] || %q list >/dev/null 2>&1\nexit 0\n' "$AQ" > "$SANDBOX/bin/store-sync"
  chmod +x "$SANDBOX/bin/store-sync"
  run "$AQ" add --project game "Menu: pick sides"
  assert_success
  assert_equal "$(cat "$NOTES_FIXTURE/sync.log")" "store-sync --now --bg"
}

@test "a listing that reads done/ lets the shared lock go before it reads the done index, so a writer is not held off by done/'s size (ar-5532)" {
  "$AQ" add --project game --slug live "one item"
  # A done file that is a fifo: the index (queue_index done) blocks at it until this test writes, so the test knows
  # where the reader is and never sleeps. --date lists one other day's done file, which waits on old, so the listing reads
  # old's header from the index (it reads only the done items a listed item waits on, ar-7521).
  d="$AGENT_QUEUE_DIR/done/2026-11-07"
  mkdir -p "$d" "$AGENT_QUEUE_DIR/done/2026-11-05"
  printf 'slug: shown\nafter: old\nstatus: ok\nfinished: 2026-11-05T00:00:00\n---\nshown\n' > "$AGENT_QUEUE_DIR/done/2026-11-05/20261105-000000-shown.md"
  mkfifo "$d/20261107-000000-old.md"
  "$AQ" list --json --state all --date 2026-11-05 > "$SANDBOX/all.json" &
  lister=$!
  # The writer is its own bounded process, so a listing that never reaches the fifo fails the test at the timeout, not the CI job.
  # Its open returns once the reader has the fifo, so the reader is past the lock it takes for the active states: an exclusive
  # taker gets in. It feeds the reader after the check, so a failed check still lets the reader exit. The feed ends at
  # "---": bash's printf writes a line at a time, and header_rows closes the file at "---", so a line after it can hit a
  # closed fifo and kill the writer with SIGPIPE (141).
  timeout 60 bash -c 'exec 3> "$1"; if flock -n -x "$2" true; then echo free; else echo held; fi > "$3"
    printf "slug: old\nstatus: ok\nfinished: 2026-11-07T00:00:00\n---\n" >&3' _ "$d/20261107-000000-old.md" "$AGENT_QUEUE_DIR/.lock" "$SANDBOX/lock-state"
  wait "$lister"
  [ "$(cat "$SANDBOX/lock-state")" = free ] || fail "the shared lock was held while the done index was read (or the listing never reached it)"
  run jq -rs 'map(.slug) | sort | join(",")' "$SANDBOX/all.json"
  assert_output live,shown
}

@test "backfill-outcome reads the done files without the queue lock, so a writer is not held off while it reads (ar-5532)" {
  # A done file that is a fifo: the read of every file blocks at it until this test writes, so the test knows where the
  # reader is and never sleeps. The writer is its own bounded process, so a backfill that never reaches the fifo fails
  # the test at the timeout, not the CI job. It feeds the reader after the check, so a failed check still lets it exit.
  # The feed ends at "---", as the listing test's does; backfill-outcome reads to EOF, so the body line was only unneeded.
  d="$AGENT_QUEUE_DIR/done/$(date +%F)"
  mkdir -p "$d"
  mkfifo "$d/20261107-000000-old.md"
  "$AQ" backfill-outcome > "$SANDBOX/bf.out" &
  backfill=$!
  timeout 60 bash -c 'exec 3> "$1"; if flock -n -x "$2" true; then echo free; else echo held; fi > "$3"
    printf "slug: old\nstatus: ok\nfinished: 2026-11-07T00:00:00\noutcome: no-pr\n---\n" >&3' _ "$d/20261107-000000-old.md" "$AGENT_QUEUE_DIR/.lock" "$SANDBOX/lock-state" || kill "$backfill"
  wait "$backfill" || true
  [ "$(cat "$SANDBOX/lock-state" 2>/dev/null)" = free ] || fail "the queue lock was held while backfill-outcome read the done files (or it never reached them)"
  assert_equal "$(cat "$SANDBOX/bf.out")" "$(sed -n 1p "$SANDBOX/bf.out")"
  grep -q '^stamped [0-9]* of 1 done items since' "$SANDBOX/bf.out"
}

@test "a writer gets in within LOCK_WAIT under 16 overlapping shared readers, each stalled in a board read (ar-5532)" {
  "$AQ" add --project game --slug one "one item" >/dev/null
  "$AQ" add --project game --slug two "two item" >/dev/null
  # A listing reads only the rows its items work (board_ids, ar-7521), so each item works one.
  sed -i '1a row: game:gm-1' "$(item queued one)" "$(item queued two)"
  # Every reader stalls in `notes board`: a show in its sizes read (sizing_join, the --points join hub and agent-web
  # read), a list first in its row priorities (row_prios), so all 16
  # overlap: the stub says it is in on a fifo the test holds open read-write (the open never blocks), then
  # waits on go.lock, which the test holds until the writer is done. Events, not timing; the stub's flock -w
  # is a guard, so a reader the test never releases cannot outlive the run.
  mkfifo "$SANDBOX/in.fifo"
  sed -i "2i [ \"\$1\" != board ] || { echo in > '$SANDBOX/in.fifo'; flock -s -w 60 '$SANDBOX/go.lock' true; echo '{\"rows\": [], \"done\": []}'; exit 0; }" "$SANDBOX/bin/notes"
  exec 5<> "$SANDBOX/in.fifo" 6> "$SANDBOX/go.lock"
  flock 6
  local i readers=()
  for i in $(seq 8); do
    "$AQ" show one --json --points > "$SANDBOX/show.$i" 3>&- 5>&- 6>&- &
    readers+=($!)
    "$AQ" list --json --points > "$SANDBOX/list.$i" 3>&- 5>&- 6>&- &
    readers+=($!)
  done
  for i in $(seq 16); do read -t 60 -r -u 5 _ || { flock -u 6; fail "only $((i - 1)) of 16 readers reached their sizes read"; }; done
  # All 16 are mid-read. A writer must not wait on any of them: one LOCK_WAIT of 2 s, under a guard.
  AGENT_QUEUE_LOCK_WAIT=2 run timeout 20 "$AQ" set two note=written 3>&- 5>&- 6>&-
  flock -u 6; exec 6>&-
  for i in "${readers[@]}"; do wait "$i"; done
  exec 5>&-
  assert_success
  [ "$(field "$(item queued two)" note)" = written ]
  for i in $(seq 8); do
    [ "$(jq -r .slug "$SANDBOX/show.$i")" = one ] || fail "show reader $i read: $(cat "$SANDBOX/show.$i")"
    [ "$(jq -sr 'map(.slug) | sort | join(",")' "$SANDBOX/list.$i")" = one,two ] || fail "list reader $i read: $(cat "$SANDBOX/list.$i")"
  done
}

@test "a child a lock holder starts does not keep .lock open: fuser on .lock lists only the holder (ar-5532)" {
  command -v fuser >/dev/null || skip "no fuser"
  # Every notes call asks fuser who has .lock open. The add records its event (item_event's notes ingest record)
  # under the exclusive lock, so there the holder ($PPID) must be listed; no notes call may ever be, since an
  # inherited fd 8 (and a detached child of it, such as lab-refresh) would keep .lock held after its holder let go.
  story_notes
  sed -i "2i printf '%s %s %s-%s :%s\\\\n' \"\$\$\" \"\$PPID\" \"\$1\" \"\${2-}\" \"\$(fuser \"\$AGENT_QUEUE_DIR/.lock\" 2>/dev/null)\" >> '$SANDBOX/holders'" "$SANDBOX/bin/notes"
  run "$AQ" add --running --project game --row lv-2 --slug held "feat(menu): the row's work"
  assert_success
  grep -q ' ingest-record :' "$SANDBOX/holders" || fail "the add recorded no event: $(cat "$SANDBOX/holders")"
  local self parent call pids
  while read -r self parent call pids; do
    [ "$call" != ingest-record ] || [[ " ${pids#:} " == *" $parent "* ]] || fail "the holder $parent did not have .lock open: ${pids#:}"
    [[ " ${pids#:} " != *" $self "* ]] || fail "notes $call ($self) kept .lock open: ${pids#:}"
  done < "$SANDBOX/holders"
}
