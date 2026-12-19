#!/usr/bin/env bats
# store-sync, the list keys of a queue item: landed_by: and sessions: set two ways merge as a union where no merge-item rule picks a side.
# One of the tests/unit/store_sync/*.bats files, split so CI shards can spread them; the fixtures and setup they share are in common.bash beside it.
# shard-seconds: 3 (estimated: one test of four peers; tests/shard.sh reads it until main's table lists this file)

load 'common'

# run_item <machine> <slug>: a running item as a worker's start writes it, on origin.
run_item() {
  mkdir -p "$SANDBOX/$1/queue/running"
  { printf 'slug: %s\nproject: p\nagent: ocfree\nqueued: 2026-11-23T21:19:07Z\nowner: agent\n' "$2"
    printf 'session: lab:w-29\naccount: ocfree\norigin: run\nmodel: beam\nhost: b\nstarted: 2026-11-23T21:38:06Z\n'
    printf 'sessions: ses_1\nlane_run: caff\n---\nfix(x): a task title long enough to read as one item\n'
    printf 'The body of the item, so a requeue that drops the run header is still the same file to git rename detection.\n'; } > "$SANDBOX/$1/queue/running/$2.md"
  on "$1" --now >/dev/null
}

@test "a running item two hosts each record a landing on keeps both landed_by: pairs and both sessions:, with no lost file, whichever syncs first (ar-10030)" {
  local s
  # ucp-4732: its worker's agent-land on the fleet home and a coordinator's land train on razer-laptop each wrote
  # their own <session>=<pr> pair on the running item, and the coordinator's went to lost (2026-12-18)
  lands() { sed -i "s/^sessions: .*/sessions: ses_1 $2/; s/^---\$/landed_by: $2=o\/r#4016\n---/" "$SANDBOX/$1/queue/running/$3.md"; }
  peer a; run_item a k1; peer b
  lands a w1 k1; lands b c1 k1
  on a --now; run on b --now
  assert_success
  peer c; run_item c k2; peer d
  lands c w1 k2; lands d c1 k2
  on d --now; run on c --now
  assert_success
  for s in k1 k2; do
    run show "$ORIGIN" "queue/running/$s.md"
    assert_line --regexp '^landed_by: (w1=o/r#4016 c1=o/r#4016|c1=o/r#4016 w1=o/r#4016)$'
    assert_line --regexp '^sessions: ses_1 (w1 c1|c1 w1)$'
    refute_output --partial '<<<<<<<'
  done
  for s in b c; do
    [ ! -d "$SANDBOX/$s/.sync/lost" ] || [ -z "$(ls -A "$SANDBOX/$s/.sync/lost")" ] || fail "$s wrote a lost file"
  done
  run grep -hE 'merge-item: queue/running/k[12].md set (sessions: landed_by:|landed_by: sessions:) two ways' "$SANDBOX/b/.sync/sync.log" "$SANDBOX/c/.sync/sync.log"
  assert_success
}
