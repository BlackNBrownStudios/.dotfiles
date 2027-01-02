#!/usr/bin/env bats
# store-sync, the clone: joins, merges, conflicts, remotes, locks and the notes store; the backup is store_sync_backup.bats.
# One of the tests/unit/store_sync/*.bats files, split so CI shards can spread them; the fixtures and setup they share are in common.bash beside it.

load 'common'

# wrap_up <name> <line>: a session on that machine appends its wrap-up block with wind-down,
# as the wind-down skill does; prints the note's path inside the store.
wrap_up() {
  mkdir -p "$SANDBOX/home-$1" "$SANDBOX/proj"
  ln -sfn "$SANDBOX/$1" "$SANDBOX/home-$1/.agent"
  local f draft="$SANDBOX/draft-$1.md"
  printf '# Session wrap-up\n\n%s\n' "$2" > "$draft"
  # One fixed day, so a run across midnight still has both machines write one note.
  mkdir -p "$SANDBOX/datebin"
  printf '#!/bin/sh\n[ "$1" = +%%Y-%%m-%%d ] && { echo 2026-01-02; exit; }\nexec %s "$@"\n' "$(command -v date)" > "$SANDBOX/datebin/date"
  chmod +x "$SANDBOX/datebin/date"
  f=$(PATH="$SANDBOX/datebin:$PATH" HOME="$SANDBOX/home-$1" CLAUDE_PROJECT_DIR="$SANDBOX/proj" \
    "$REPO_ROOT/.local/bin/wind-down" note "$draft") || return 1
  echo "${f#"$SANDBOX/home-$1/.agent/"}"
}

# add_shim <fails>: a git on PATH whose first <fails> `add` calls die as a file vanishing mid-walk does.
add_shim() {
  local real; real=$(command -v git)
  mkdir -p "$SANDBOX/shim"
  cat > "$SANDBOX/shim/git" <<SH
#!/bin/bash
for a in "\$@"; do
  if [ "\$a" = add ]; then
    n=\$(cat "$SANDBOX/adds" 2>/dev/null || echo 0)
    echo \$((n + 1)) > "$SANDBOX/adds"
    if [ "\$n" -lt "$1" ]; then echo "fatal: unable to stat 'queue/gone.md': No such file or directory" >&2; exit 128; fi
    break
  fi
done
exec "$real" "\$@"
SH
  chmod +x "$SANDBOX/shim/git"
}

@test "a clean clone at origin's tip joins in place and its write lands on origin and backup's snapshot" {
  git clone -q "$ORIGIN" "$SANDBOX/a"
  run on a join
  assert_success
  assert_output --partial "peer clone in place"
  [ -f "$SANDBOX/a/.sync/peer" ]
  echo 'state: done' > "$SANDBOX/a/queue/item.md"
  run on a
  assert_success
  assert_output --partial "COMPLETE: origin at"
  assert_equal "$(show "$ORIGIN" queue/item.md)" "state: done"
  assert_equal "$(snap "$BACKUP")" "$(master_tree "$ORIGIN")"
}

@test "a sync whose TMPDIR is unusable still pushes the whole store: its scratch is in the clone (ar-10345)" {
  peer a
  echo 'state: done' > "$SANDBOX/a/queue/item.md"
  : > "$SANDBOX/notdir"   # a file where a directory is expected, so anything that reads TMPDIR fails
  TMPDIR="$SANDBOX/notdir" run on a
  assert_success
  assert_output --partial "COMPLETE: origin at"
  assert_equal "$(show "$ORIGIN" queue/item.md)" "state: done"
  assert_equal "$(snap "$BACKUP")" "$(master_tree "$ORIGIN")"
}

@test "a clone with commits origin lacks is replaced by a fresh clone that merges them, and the old one is kept" {
  git clone -q "$ORIGIN" "$SANDBOX/a"
  echo stale > "$SANDBOX/a/queue/stale.md"
  git -C "$SANDBOX/a" add -A && git -C "$SANDBOX/a" commit -q -m stale
  local before; before=$(tip "$ORIGIN")
  run on a join
  assert_success
  assert_output --partial "fresh peer clone"
  assert_output --partial "the old store is kept at $SANDBOX/a.pre-peer-"
  assert_output --partial "merged the old store's writes"
  ls "$SANDBOX"/a.pre-peer-*/queue/stale.md
  assert_equal "$(cat "$SANDBOX/a/queue/stale.md")" stale
  git -C "$SANDBOX/a" merge-base --is-ancestor "$before" HEAD
  run on a
  assert_success
  assert_equal "$(show "$ORIGIN" queue/stale.md)" stale
}

@test "a stale store's join re-adds none of the files and rows origin deleted, and carries its own writes (ar-9342)" {
  peer b
  # Before a's clone: a file and a row origin adds and then drops, which a still holds by hand later.
  mkdir -p "$SANDBOX/b/gone" && echo early > "$SANDBOX/b/gone/early.md"
  printf '{"n":0}\n{"n":"old"}\n' > "$SANDBOX/b/queue/events.jsonl"
  on b --bulk >/dev/null
  rm -r "$SANDBOX/b/gone"
  printf '{"n":0}\n{"n":1}\n' > "$SANDBOX/b/queue/events.jsonl"
  mkdir -p "$SANDBOX/b/sessions/agent" && printf '{"s":1}\n' > "$SANDBOX/b/sessions/agent/sessions.jsonl"
  on b --bulk >/dev/null
  git clone -q "$ORIGIN" "$SANDBOX/a"
  # After it: origin deletes sessions/agent and a row, and appends one.
  rm -r "$SANDBOX/b/sessions/agent"
  printf '{"n":0}\n{"n":2}\n' > "$SANDBOX/b/queue/events.jsonl"
  on b --bulk >/dev/null
  local before; before=$(tip "$ORIGIN")
  # The stale store: the dropped file and rows back as dirty and untracked leftovers, beside its own writes.
  mkdir -p "$SANDBOX/a/gone" && echo early > "$SANDBOX/a/gone/early.md"
  printf '{"n":"old"}\n{"n":"a"}\n' >> "$SANDBOX/a/queue/events.jsonl"
  printf '{"s":"a"}\n' >> "$SANDBOX/a/sessions/agent/sessions.jsonl"
  echo own > "$SANDBOX/a/queue/own.md"
  run on a join
  assert_success
  assert_output --partial "fresh peer clone"
  assert_output --partial "left out 2 path(s) and 2 row(s) origin had deleted"
  run on a --bulk
  assert_success
  assert_output --partial "COMPLETE"
  # Since origin's deletions, the first sync's commits add only a's own file and row.
  assert_equal "$(git -C "$ORIGIN" diff --name-only --diff-filter=A "$before" master)" queue/own.md
  run show "$ORIGIN" sessions/agent/sessions.jsonl
  assert_failure
  run show "$ORIGIN" gone/early.md
  assert_failure
  assert_equal "$(show "$ORIGIN" queue/events.jsonl | sort)" "$(printf '{"n":"a"}\n{"n":0}\n{"n":2}\n' | sort)"
  assert_equal "$(show "$ORIGIN" queue/own.md)" own
  # The old store keeps all of it.
  grep -qF '{"s":"a"}' "$SANDBOX"/a.pre-peer-*/sessions/agent/sessions.jsonl
  grep -qF '{"n":"old"}' "$SANDBOX"/a.pre-peer-*/queue/events.jsonl
}

@test "a fresh-clone join keeps the machine's no-lease marker, so the new peer never takes the lease" {
  # As the fleet-agent entrypoint leaves a container's store: no clone, only the marker.
  mkdir -p "$SANDBOX/a/.sync" && touch "$SANDBOX/a/.sync/no-lease"
  run on a join
  assert_success
  assert_output --partial "fresh peer clone"
  [ -f "$SANDBOX/a/.sync/peer" ]
  [ -f "$SANDBOX/a/.sync/no-lease" ]
}

@test "a fresh-clone join of a store with no marker writes none" {
  mkdir -p "$SANDBOX/a/queue"
  run on a join
  assert_success
  [ -f "$SANDBOX/a/.sync/peer" ]
  [ ! -e "$SANDBOX/a/.sync/no-lease" ]
}

@test "a machine with no store joins by a fresh clone" {
  run on new join
  assert_success
  assert_output --partial "fresh peer clone"
  refute_output --partial "old store"
  [ -f "$SANDBOX/new/queue/item.md" ]
  assert_equal "$(git -C "$SANDBOX/new" remote get-url backup)" "$BACKUP"
}

@test "an unjoined clone never pushes: the timer says so and the write hook stays quiet" {
  git clone -q "$ORIGIN" "$SANDBOX/a"
  local before; before=$(tip "$ORIGIN")
  echo 'state: done' > "$SANDBOX/a/queue/item.md"
  run on a
  assert_failure
  assert_output --partial "not a peer clone yet"
  run on a --now --bg
  assert_success
  assert_output ""
  assert_equal "$(tip "$ORIGIN")" "$before"
  assert_equal "$(tip "$BACKUP")" "$before"
  run git -C "$BACKUP" rev-parse -q --verify snapshot
  assert_failure
}

@test "two machines writing in the same minute both land, merged rather than rebased" {
  peer a; peer b
  echo a > "$SANDBOX/a/queue/a.md"
  echo b > "$SANDBOX/b/queue/b.md"
  run on a --now
  assert_success
  run on b --now
  assert_success
  assert_output --partial "COMPLETE"
  assert_equal "$(show "$ORIGIN" queue/a.md)" a
  assert_equal "$(show "$ORIGIN" queue/b.md)" b
  # b merged a's commit: a merge commit, and a's commit is unchanged on origin.
  git -C "$ORIGIN" merge-base --is-ancestor "$(git -C "$SANDBOX/a" rev-parse HEAD)" master
  assert_equal "$(git -C "$ORIGIN" rev-list --merges --count master)" 1
  # b built its snapshot on a's, so backup's snapshot branch only ever fast-forwards.
  assert_equal "$(snap "$BACKUP")" "$(master_tree "$ORIGIN")"
  assert_equal "$(git -C "$BACKUP" rev-list --count snapshot)" 3
}

@test "two machines appending the same jsonl both keep their lines" {
  peer a; peer b
  echo '{"n":"a"}' >> "$SANDBOX/a/queue/events.jsonl"
  echo '{"n":"b"}' >> "$SANDBOX/b/queue/events.jsonl"
  on a --now
  run on b --now
  assert_success
  run show "$ORIGIN" queue/events.jsonl
  assert_line '{"n":"a"}'
  assert_line '{"n":"b"}'
}

@test "two machines appending a wrap-up block to one day's wind-down note keep both, and the earlier block (ar-4023)" {
  peer a; peer b
  note=$(wrap_up a 'block 0')
  on a
  on b
  [ "$(git -C "$SANDBOX/b" show "HEAD:$note" | grep -c '^# Session wrap-up')" = 1 ]
  wrap_up a 'block a'
  wrap_up b 'block b'
  on a
  run on b
  assert_success
  assert_output --partial "COMPLETE"
  run show "$ORIGIN" "$note"
  assert_line 'block 0'
  assert_line 'block a'
  assert_line 'block b'
  refute_output --partial '<<<<<<<'
  # The seed's tracked merge=union, the store's line before the note driver, keeps "block a" and
  # "block b" but folds them under one header: 2 here, not 3.
  assert_equal "$(grep -c '^# Session wrap-up' <<<"$output")" 3
}

@test "a wind-down block fixed in place on the merging machine while another appended is kept once, as fixed (ar-4023)" {
  # The merge re-adds only blocks the other side added since the base, so the other side's
  # unchanged copy of the fixed block stays out. Merged the other way round, both copies stay.
  peer a; peer b
  note=$(wrap_up a 'block 0')
  on a
  on b
  wrap_up a 'block a'
  sed -i 's/^block 0$/block 0 fixed/' "$SANDBOX/b/$note"
  on a
  run on b
  assert_success
  run show "$ORIGIN" "$note"
  assert_line 'block 0 fixed'
  refute_line 'block 0'
  assert_line 'block a'
  assert_equal "$(grep -c '^# Session wrap-up' <<<"$output")" 2
}

@test "two machines regenerating the same snapshot both sync, and the merging machine's copy wins whole" {
  peer a; peer b
  # Lines far apart would merge hunk by hunk as text; a snapshot must never mix two passes.
  sed -i 's/"head": 0/"head": "a"/' "$SANDBOX/a/daylog/d.json"
  sed -i 's/"tail": 0/"tail": "b"/' "$SANDBOX/b/daylog/d.json"
  on a --bulk
  run on b --bulk
  assert_success
  assert_output --partial "COMPLETE"
  run show "$ORIGIN" daylog/d.json
  assert_line ' "head": 0,'
  assert_line ' "tail": "b"'
  [ ! -e "$SANDBOX/b/.sync/conflict" ]
}

# ar-3625: razer-laptop held the fleet lease 09:55-10:10 on 2026-11-19 and ran the singleton lanes, then
# cachyos-x8664-main took it back and ran them too; both copies met in a text merge and the sync stopped.
@test "two lease holders in a row both write singleton state: the sync merges it and the holder's copy wins whole" {
  printf '#!/bin/sh\nexit "${LEASE_RC:-0}"\n' > "$SANDBOX/bin/fleet-lease"; chmod +x "$SANDBOX/bin/fleet-lease"
  peer a; peer b
  # a holds the lease now; b held it before and wrote its own pass.
  local m
  for m in a b; do
    printf 'due %s\n' $m > "$SANDBOX/$m/shepherd/.due"; printf '{"could_start":"%s"}\n' $m > "$SANDBOX/$m/dispatch/headroom.json"
    printf '%s\n' $m > "$SANDBOX/$m/bench/findings.last"; printf 'id: %s\n' $m > "$SANDBOX/$m/shepherd/0bb7fbc0"; printf '{"as_of":"%s"}\n' $m > "$SANDBOX/$m/bench/prs.json"
    printf '1\nk=%s\n' $m > "$SANDBOX/$m/bench/chain.0.counts"
    printf '1\nk=%s\n' $m > "$SANDBOX/$m/bench/chain.1796.counts"
    printf '1\np:%s-1\t1\n' $m > "$SANDBOX/$m/bench/chain.orphans.tsv"
    printf '1\np:%s-1\t1\n' $m > "$SANDBOX/$m/bench/chain.ready.tsv"
  done
  run on a --bulk
  assert_success
  git -C "$SANDBOX/b" commit -qam "b pass"
  git -C "$SANDBOX/b" fetch -q origin
  # Negative control: without the lease driver (b has not synced since it joined) these copies conflict as text.
  git -C "$SANDBOX/b" config --unset-all merge.lease.driver || :
  run git -C "$SANDBOX/b" merge-tree --write-tree --name-only HEAD origin/master
  assert_failure 1
  assert_line 'shepherd/.due'
  # b does not hold the lease, so it takes the holder's copy whole.
  LEASE_RC=1 run on b --bulk
  assert_success
  assert_output --partial "COMPLETE"
  [ ! -e "$SANDBOX/b/.sync/conflict" ]
  assert_equal "$(show "$ORIGIN" shepherd/.due)" 'due a'
  assert_equal "$(show "$ORIGIN" dispatch/headroom.json)" '{"could_start":"a"}'
  assert_equal "$(show "$ORIGIN" bench/findings.last)" a
  assert_equal "$(show "$ORIGIN" bench/prs.json)" '{"as_of":"a"}'
  assert_equal "$(show "$ORIGIN" bench/chain.0.counts)" $'1\nk=a'
  assert_equal "$(show "$ORIGIN" bench/chain.1796.counts)" $'1\nk=a'
  assert_equal "$(show "$ORIGIN" bench/chain.orphans.tsv)" $'1\np:a-1\t1'
  assert_equal "$(show "$ORIGIN" bench/chain.ready.tsv)" $'1\np:a-1\t1'
  assert_equal "$(show "$ORIGIN" shepherd/0bb7fbc0)" 'id: a'
  run git -C "$SANDBOX/b" status --porcelain
  assert_output ''
  # The holder keeps its own copy when it merges a peer's.
  printf 'due a2\n' > "$SANDBOX/a/shepherd/.due"; printf 'due b2\n' > "$SANDBOX/b/shepherd/.due"
  LEASE_RC=1 on b --bulk >/dev/null
  run on a --bulk
  assert_success
  [ ! -e "$SANDBOX/a/.sync/conflict" ]
  assert_equal "$(show "$ORIGIN" shepherd/.due)" 'due a2'
  # A machine that cannot tell who holds it (held exits 2) keeps its own copy, still with no conflict.
  printf 'due a3\n' > "$SANDBOX/a/shepherd/.due"; printf 'due b3\n' > "$SANDBOX/b/shepherd/.due"
  on a --bulk >/dev/null
  LEASE_RC=2 run on b --bulk
  assert_success
  [ ! -e "$SANDBOX/b/.sync/conflict" ]
  assert_equal "$(show "$ORIGIN" shepherd/.due)" 'due b3'
  # The shepherd's own log still keeps both sides' lines.
  echo 'pass a' >> "$SANDBOX/a/shepherd/log.md"; echo 'pass b' >> "$SANDBOX/b/shepherd/log.md"
  on a --bulk >/dev/null
  LEASE_RC=1 run on b --bulk
  assert_success
  run show "$ORIGIN" shepherd/log.md
  assert_line 'pass a'
  assert_line 'pass b'
}

# ar-7628: a quarantine is one record in the store that every machine reads. A session on a worker renews
# it while the lease holder's Sentinel pass ends it (emptied, never deleted, so an edit never meets a delete).
@test "a quarantine renewed on a worker while the lease holder ended it merges, the holder's end winning (ar-7628)" {
  printf '#!/bin/sh\nexit "${LEASE_RC:-0}"\n' > "$SANDBOX/bin/fleet-lease"; chmod +x "$SANDBOX/bin/fleet-lease"
  peer a; peer b
  mkdir -p "$SANDBOX/a/quarantine"
  printf '100 ar-1 50 waits\n' > "$SANDBOX/a/quarantine/w.quarantine"
  run on a --now
  assert_success
  assert_equal "$(show "$ORIGIN" quarantine/w.quarantine)" '100 ar-1 50 waits'
  LEASE_RC=1 on b >/dev/null
  printf '200 ar-1 50 waits\n' > "$SANDBOX/b/quarantine/w.quarantine"
  : > "$SANDBOX/a/quarantine/w.quarantine"
  LEASE_RC=1 on b --now >/dev/null
  run on a --now
  assert_success
  [ ! -e "$SANDBOX/a/.sync/conflict" ]
  assert_equal "$(show "$ORIGIN" quarantine/w.quarantine)" ''
}

# ar-10158: the lease holder deleted a stale bench/chain.<epoch>.counts while a worker edited it (2026-12-17 13:00). A
# delete against an edit never reaches a merge driver, so ctl-hel1's sync stopped on it until a hand merge.
@test "a lease holder's delete against a worker's edit of singleton state merges by the lease rule (ar-10158)" {
  printf '#!/bin/sh\nexit "${LEASE_RC:-0}"\n' > "$SANDBOX/bin/fleet-lease"; chmod +x "$SANDBOX/bin/fleet-lease"
  peer a; peer b
  LEASE_RC=1 on b >/dev/null
  # a holds the lease and drops the stale epoch; b, a worker, edits it.
  git -C "$SANDBOX/a" rm -q bench/chain.0.counts
  run on a
  assert_success
  printf '1\nk=b\n' > "$SANDBOX/b/bench/chain.0.counts"
  git -C "$SANDBOX/b" commit -qam "b edit"
  git -C "$SANDBOX/b" fetch -q origin
  # Negative control: the lease driver is set, and the delete against the edit still conflicts.
  assert_equal "$(git -C "$SANDBOX/b" check-attr merge -- bench/chain.0.counts)" "bench/chain.0.counts: merge: lease"
  run git -C "$SANDBOX/b" merge-tree --write-tree --name-only HEAD origin/master
  assert_failure 1
  assert_line 'bench/chain.0.counts'
  # b does not hold the lease, so the holder's delete stands.
  LEASE_RC=1 run on b
  assert_success
  assert_output --partial "COMPLETE"
  [ ! -e "$SANDBOX/b/.sync/conflict" ]
  run show "$ORIGIN" bench/chain.0.counts
  assert_failure
  [ ! -e "$SANDBOX/b/bench/chain.0.counts" ]
  run git -C "$SANDBOX/b" status --porcelain
  assert_output ''
  # The other way round: a worker's delete against the holder's edit keeps the holder's copy, on the holder.
  printf '2\nk=a\n' > "$SANDBOX/a/bench/chain.1796.counts"
  git -C "$SANDBOX/b" rm -q bench/chain.1796.counts
  LEASE_RC=1 on b >/dev/null
  run on a
  assert_success
  [ ! -e "$SANDBOX/a/.sync/conflict" ]
  assert_equal "$(show "$ORIGIN" bench/chain.1796.counts)" $'2\nk=a'
  # And on the worker, which takes it whole.
  LEASE_RC=1 run on b
  assert_success
  assert_equal "$(cat "$SANDBOX/b/bench/chain.1796.counts")" $'2\nk=a'
  # A lease conflict beside one that is not a lease path stays a conflict: nothing else settles by this rule.
  git -C "$SANDBOX/a" rm -q bench/chain.orphans.tsv; printf 'state: a\n' > "$SANDBOX/a/queue/item.md"
  on a >/dev/null
  printf '2\n' > "$SANDBOX/b/bench/chain.orphans.tsv"; printf 'state: b\n' > "$SANDBOX/b/queue/item.md"
  LEASE_RC=1 run on b
  [ -e "$SANDBOX/b/.sync/conflict" ]
  assert_equal "$(show "$ORIGIN" queue/item.md)" 'state: a'
}

# ar-10158: fleet-dispatch's reap marks (lib/settle.sh) had no merge rule, so two hosts' copies of one mark met in a
# text merge, or a holder's reap_seen delete met a worker's write, and each stopped ctl-hel1's sync and dispatch.
@test "dispatch host-miss, reap-miss and stuck marks merge by the lease rule (ar-10158)" {
  printf '#!/bin/sh\nexit "${LEASE_RC:-0}"\n' > "$SANDBOX/bin/fleet-lease"; chmod +x "$SANDBOX/bin/fleet-lease"
  peer a; peer b
  local m
  for m in a b; do
    mkdir -p "$SANDBOX/$m/dispatch/host-miss" "$SANDBOX/$m/dispatch/reap-miss"
    printf '%s\n' "1$m" > "$SANDBOX/$m/dispatch/host-miss/razer-laptop"
    printf '%s\n' "2$m" > "$SANDBOX/$m/dispatch/reap-miss/ar-1"
  done
  run on a
  assert_success
  LEASE_RC=1 run on b
  assert_success
  [ ! -e "$SANDBOX/b/.sync/conflict" ]
  assert_equal "$(git -C "$SANDBOX/b" check-attr merge -- dispatch/host-miss/razer-laptop)" "dispatch/host-miss/razer-laptop: merge: lease"
  assert_equal "$(git -C "$SANDBOX/b" check-attr merge -- dispatch/reap-miss/ar-1)" "dispatch/reap-miss/ar-1: merge: lease"
  assert_equal "$(git -C "$SANDBOX/b" check-attr merge -- dispatch/stuck/ar-1)" "dispatch/stuck/ar-1: merge: lease"
  assert_equal "$(show "$ORIGIN" dispatch/host-miss/razer-laptop)" 1a
  assert_equal "$(show "$ORIGIN" dispatch/reap-miss/ar-1)" 2a
  # The holder's reap saw the item (reap_seen) and the host answered, removing both marks, while the worker rewrote them.
  rm "$SANDBOX/a/dispatch/reap-miss/ar-1" "$SANDBOX/a/dispatch/host-miss/razer-laptop"
  on a >/dev/null
  printf '3b\n' > "$SANDBOX/b/dispatch/reap-miss/ar-1"; printf '3b\n' > "$SANDBOX/b/dispatch/host-miss/razer-laptop"
  LEASE_RC=1 run on b
  assert_success
  [ ! -e "$SANDBOX/b/.sync/conflict" ]
  run show "$ORIGIN" dispatch/reap-miss/ar-1
  assert_failure
  run show "$ORIGIN" dispatch/host-miss/razer-laptop
  assert_failure
}

# ar-11122: files two hosts were writing with no merge rule (`agent-store-check --merges`, 2026-12-21). Each now has one.
@test "the files agent-store-check --merges found two hosts writing merge by a rule (ar-11122)" {
  printf '#!/bin/sh\nexit "${LEASE_RC:-0}"\n' > "$SANDBOX/bin/fleet-lease"; chmod +x "$SANDBOX/bin/fleet-lease"
  peer a; peer b
  local m f files=(dispatch/orphans.tsv dispatch/lane-cache dreams/p/checkpoint.json machine-mode.env event-catalogue/p.json dreams/trial.tsv handoffs/x.md)
  for m in a b; do
    for f in "${files[@]}"; do mkdir -p "$SANDBOX/$m/$(dirname "$f")"; printf '%s\n' "$m" > "$SANDBOX/$m/$f"; done
  done
  run on a
  assert_success
  LEASE_RC=1 run on b
  assert_success
  [ ! -e "$SANDBOX/b/.sync/conflict" ]
  # b does not hold the lease: singleton state is the holder's, an appended file both sides'.
  for f in dispatch/orphans.tsv dispatch/lane-cache dreams/p/checkpoint.json machine-mode.env event-catalogue/p.json; do assert_equal "$(show "$ORIGIN" "$f")" a; done
  for f in dreams/trial.tsv handoffs/x.md; do assert_equal "$(show "$ORIGIN" "$f" | sort)" $'a\nb'; done
  # A hand-edited file is a text merge, declared, so the check reads a rule.
  for f in watches/w.yaml; do
    assert_equal "$(git -C "$SANDBOX/b" check-attr merge -- "$f")" "$f: merge: text"
  done
  # The fleet's orders, a line each: any session on any host appends one (ar-12387).
  assert_equal "$(git -C "$SANDBOX/b" check-attr merge -- shepherd/orders.md)" "shepherd/orders.md: merge: lesson"
  # A catalogue file one build deleted against the holder's rewrite reaches no driver; the lease rule settles it.
  on a >/dev/null
  echo a2 > "$SANDBOX/a/event-catalogue/p.json"; rm "$SANDBOX/b/event-catalogue/p.json"
  on a >/dev/null
  LEASE_RC=1 run on b
  assert_success
  [ ! -e "$SANDBOX/b/.sync/conflict" ]
  assert_equal "$(show "$ORIGIN" event-catalogue/p.json)" a2
}

# mode <machine> <mode> <by> <part>: the state file machine-mode writes there.
mode() { printf 'MACHINE_MODE=%s\nMODE_BY=%s\nCLOCK_PART=%s\n' "$2" "$3" "$4" > "$SANDBOX/$1/machine-mode.env"; }

@test "a machine mode set by hand stands over another machine's clock write, from either side and whoever holds the lease (ar-11122)" {
  printf '#!/bin/sh\nexit "${LEASE_RC:-0}"\n' > "$SANDBOX/bin/fleet-lease"; chmod +x "$SANDBOX/bin/fleet-lease"
  peer a; peer b
  local hand clock
  for pair in "a b" "b a"; do
    read -r hand clock <<<"$pair"
    # a holds the lease in both rounds, so in the second the hand mode is the other machine's.
    mode a open clock day
    on a >/dev/null; LEASE_RC=1 on b >/dev/null; on a >/dev/null
    mode "$hand" reserved hand day; mode "$clock" full clock night
    on a >/dev/null
    LEASE_RC=1 run on b
    assert_success
    [ ! -e "$SANDBOX/b/.sync/conflict" ] || fail "b recorded a merge conflict ($pair)"
    assert_equal "$(show "$ORIGIN" machine-mode.env)" $'MACHINE_MODE=reserved\nMODE_BY=hand\nCLOCK_PART=day'
  done
}

# ar-5591: the lease holder's schedules-sync pass rewrote every repo's PR store entry, a worker's agent-land
# `sync-prs` rewrote one, and the tracked `derived` line kept the worker's copy whole, so release-links read the
# holder's 25 fresh repos as 45 minutes unsynced (2026-12-06). The holder's copy now wins, on both machines.
@test "a worker's one-repo PR store write does not drop the lease holder's pass (ar-5591)" {
  printf '#!/bin/sh\nexit "${LEASE_RC:-0}"\n' > "$SANDBOX/bin/fleet-lease"; chmod +x "$SANDBOX/bin/fleet-lease"
  peer a; peer b
  mkdir -p "$SANDBOX/a/prs"
  echo 'prs/sync.json merge=derived' >> "$SANDBOX/a/.gitattributes"
  printf '{"repos":{"o/x":"t0","o/y":"t0"}}\n' > "$SANDBOX/a/prs/sync.json"
  on a --bulk >/dev/null
  LEASE_RC=1 on b --bulk >/dev/null
  printf '{"repos":{"o/x":"t1","o/y":"t1"}}\n' > "$SANDBOX/a/prs/sync.json"
  printf '{"repos":{"o/x":"t0","o/y":"t2"}}\n' > "$SANDBOX/b/prs/sync.json"
  on a --bulk >/dev/null
  # Negative control: under the tracked `derived` line alone the worker keeps its own copy whole.
  git -C "$SANDBOX/b" commit -qam "b sync-prs"
  git -C "$SANDBOX/b" fetch -q origin
  git -C "$SANDBOX/b" config --unset-all merge.lease.driver || :
  git -C "$SANDBOX/b" config merge.derived.driver true
  sed -i '/^prs\/sync.json /d' "$SANDBOX/b/.git/info/attributes"
  assert_equal "$(git -C "$SANDBOX/b" check-attr merge -- prs/sync.json)" "prs/sync.json: merge: derived"
  run git -C "$SANDBOX/b" merge-tree --write-tree HEAD origin/master
  assert_success
  assert_equal "$(git -C "$SANDBOX/b" show "${lines[0]}:prs/sync.json")" '{"repos":{"o/x":"t0","o/y":"t2"}}'
  # With the lease driver the worker takes the holder's pass, and so does the store.
  LEASE_RC=1 run on b --bulk
  assert_success
  assert_equal "$(git -C "$SANDBOX/b" check-attr merge -- prs/sync.json)" "prs/sync.json: merge: lease"
  [ ! -e "$SANDBOX/b/.sync/conflict" ]
  assert_equal "$(show "$ORIGIN" prs/sync.json)" '{"repos":{"o/x":"t1","o/y":"t1"}}'
  assert_equal "$(cat "$SANDBOX/b/prs/sync.json")" '{"repos":{"o/x":"t1","o/y":"t1"}}'
}

@test "a derived anchor keeps the other machine's hand edits, even beside the auto block both rewrote" {
  peer a; peer b
  sed -i -e 's/^- d1$/- d1\n- d2/' -e 's/^hand$/hand\nhand a/' -e 's/^gen 0$/gen a/' "$SANDBOX/a/anchors/p.md"
  sed -i 's/^gen 0$/gen b/' "$SANDBOX/b/anchors/p.md"
  on a --bulk
  run on b --bulk
  assert_success
  run show "$ORIGIN" anchors/p.md
  assert_line -- '- d2'
  assert_line 'hand a'
  assert_line 'gen b'
  refute_line 'gen a'
  refute_output --partial '<<<<<<<'
  assert_equal "$(grep -c 'AUTO:' <<<"$output")" 2
}

@test "two machines' clashing hand edits to a derived anchor still conflict" {
  peer a; peer b
  sed -i 's/^hand$/hand a/' "$SANDBOX/a/anchors/p.md"
  sed -i 's/^hand$/hand b/' "$SANDBOX/b/anchors/p.md"
  on a --bulk
  run on b --bulk
  assert_failure
  assert_output --partial "conflicts in anchors/p.md"
  assert_equal "$(git -C "$SANDBOX/b" show HEAD:anchors/p.md | grep '^hand')" "hand b"
}

@test "a conflict keeps every local commit, takes nothing from the remote, and says where" {
  peer a; peer b
  echo 'state: a' > "$SANDBOX/a/queue/item.md"
  echo 'state: b' > "$SANDBOX/b/queue/item.md"
  on a --now
  run on b --now
  assert_failure
  assert_output --partial "conflicts in queue/item.md"
  assert_output --partial "local commits kept"
  assert_equal "$(cat "$SANDBOX/b/queue/item.md")" "state: b"
  assert_equal "$(git -C "$SANDBOX/b" show HEAD:queue/item.md)" "state: b"
  [ -z "$(git -C "$SANDBOX/b" status --porcelain --untracked-files=no)" ]
  assert_equal "$(show "$ORIGIN" queue/item.md)" "state: a"
  # The same pair is not merged again until something changes.
  run on b
  assert_failure
  assert_output --partial "the same files as last time"
}

@test "a merge whose git a signal ended is no conflict: nothing pages, and the next sync merges" {
  peer a; peer b
  echo 'state: done' > "$SANDBOX/a/queue/item.md"; on a >/dev/null
  echo 'mine' > "$SANDBOX/b/lessons/b.md"
  local real; real=$(command -v git)
  mkdir -p "$SANDBOX/shim"
  printf '#!/usr/bin/env bash\ncase " $* " in *" merge-tree "*) kill -TERM $$ ;; esac\nexec "%s" "$@"\n' "$real" > "$SANDBOX/shim/git"
  chmod +x "$SANDBOX/shim/git"
  PATH="$SANDBOX/shim:$PATH" run on b
  assert_failure
  assert_output --partial "stopped before the merge ended"
  [ ! -e "$SANDBOX/b/.sync/conflict" ]
  assert_equal "$(pages)" 0
  run on b
  assert_success
  assert_equal "$(show "$ORIGIN" lessons/b.md)" mine
  assert_equal "$(show "$ORIGIN" queue/item.md)" 'state: done'
}

# refused_ff <machine>: a git whose fast-forward finds queue/item.md edited under it, as a write that lands mid-sync
# does; the edit is gone again after, so each round meets the same refusal and never a conflict.
refused_ff() {
  local real f="$SANDBOX/$1/queue/item.md"; real=$(command -v git)
  mkdir -p "$SANDBOX/shim"
  cat > "$SANDBOX/shim/git" <<SH
#!/usr/bin/env bash
case " \$* " in *" --ff-only "*) ;; *) exec "$real" "\$@" ;; esac
cp "$f" "$SANDBOX/item.was"
echo 'mid-sync edit' > "$f"
"$real" "\$@"; rc=\$?
cp "$SANDBOX/item.was" "$f"
exit \$rc
SH
  chmod +x "$SANDBOX/shim/git"
}

@test "a merge refused in two syncs in a row pages once with the file named, and a clean merge resets the count (ar-13549)" {
  peer a; peer b
  echo 'state: queued' > "$SANDBOX/a/queue/item.md"; on a >/dev/null; on b >/dev/null
  echo 'state: done' > "$SANDBOX/a/queue/item.md"; on a >/dev/null
  echo 'mine' > "$SANDBOX/b/lessons/b.md"
  refused_ff b
  PATH="$SANDBOX/shim:$PATH" run on b
  assert_failure
  assert_output --partial "would be overwritten by merge: queue/item.md"
  assert_equal "$(pages)" 0
  PATH="$SANDBOX/shim:$PATH" run on b
  assert_failure
  assert_equal "$(pages)" 1
  grep '^agent-notify' "$NOTES_FIXTURE/calls.log" | grep -q 'could not merge origin in 2 syncs in a row.*queue/item.md' \
    || fail "the page names no file: $(cat "$NOTES_FIXTURE/calls.log")"
  PATH="$SANDBOX/shim:$PATH" run on b
  assert_failure
  assert_equal "$(pages)" 1
  [ ! -e "$SANDBOX/b/.sync/conflict" ]
  run on b
  assert_success
  assert_equal "$(cat "$SANDBOX/b/queue/item.md")" 'state: done'
  assert_equal "$(show "$ORIGIN" lessons/b.md)" mine
  [ ! -e "$SANDBOX/b/.sync/merge-refused-origin" ]
  assert_equal "$(pages)" 1
}

@test "a refused fast-forward with no local commit names its file too (ar-13549)" {
  peer a; peer b
  echo 'state: queued' > "$SANDBOX/a/queue/item.md"; on a >/dev/null; on b >/dev/null
  echo 'state: done' > "$SANDBOX/a/queue/item.md"; on a >/dev/null
  refused_ff b
  PATH="$SANDBOX/shim:$PATH" run on b
  assert_failure
  assert_output --partial "would be overwritten by merge: queue/item.md"
  assert_equal "$(cat "$SANDBOX/b/.sync/merge-refused-origin")" 1
  assert_equal "$(pages)" 0
}

@test "a sync still waiting for the lock ends on a TERM and commits nothing" {
  peer a
  echo 'state: done' > "$SANDBOX/a/queue/item.md"
  local head; head=$(git -C "$SANDBOX/a" rev-parse HEAD)
  exec 7>"$SANDBOX/a/.sync/lock"
  flock 7
  # timeout's own 2 s is the TERM; its -k 20 only bounds a run that ignores it, which then reports 137.
  AGENT_STORE_DIR="$SANDBOX/a" run timeout -k 20 2 "$BIN" 7>&-
  exec 7>&-
  assert_equal "$status" 124
  assert_equal "$(git -C "$SANDBOX/a" rev-parse HEAD)" "$head"
}

@test "a conflict never starts a merge in the working tree, so a queue write mid-sync cannot strand one" {
  peer a; peer b
  echo 'state: a' > "$SANDBOX/a/queue/item.md"
  echo 'state: new' > "$SANDBOX/a/queue/new.md"
  echo 'state: b' > "$SANDBOX/b/queue/item.md"
  on a --now
  # A git whose working-tree merge is followed at once by a queue write to the file it brought in,
  # as agent-queue did on razer-laptop between store-sync's merge and its abort (ar-3439).
  local real; real=$(command -v git)
  mkdir -p "$SANDBOX/bin"
  cat > "$SANDBOX/bin/git" <<EOF
#!/usr/bin/env bash
"$real" "\$@"; rc=\$?
for a in "\$@"; do case "\$a" in merge) [ -f "$SANDBOX/b/queue/new.md" ] && echo 'state: written' >> "$SANDBOX/b/queue/new.md"; break ;; merge-tree|merge-base|--abort) break ;; esac; done
exit \$rc
EOF
  chmod +x "$SANDBOX/bin/git"
  PATH="$SANDBOX/bin:$PATH" run on b --now
  assert_failure
  assert_output --partial "conflicts in queue/item.md"
  run git -C "$SANDBOX/b" rev-parse -q --verify MERGE_HEAD
  assert_failure
  [ ! -e "$SANDBOX/b/queue/new.md" ]
  # Once origin moves on, the next sync tries again instead of reading a stranded merge as hand work.
  echo 'state: b2' > "$SANDBOX/b/queue/item.md"
  git -C "$SANDBOX/b" commit -q -am b2
  echo 'state: b2' > "$SANDBOX/a/queue/item.md"
  on a --now
  PATH="$SANDBOX/bin:$PATH" run on b
  assert_success
  assert_output --partial "COMPLETE: origin at"
}

@test "an item requeued while a sync merges is in one state directory after it, as no merge runs in the working tree (ar-10566)" {
  peer a; peer b
  local q="$SANDBOX/b/queue" n=20261218-133619-ar-10545.md
  mkdir -p "$q/running" "$q/queued"
  printf 'slug: ar-10545\nsession: lab:dotfiles-agent-14\nstarted: 2026-12-18T23:20:53Z\n---\ntask\n' > "$q/running/$n"
  on b --now
  echo 'state: a' > "$SANDBOX/a/queue/other.md"
  on a --now
  echo 'state: b' > "$q/item.md"
  git -C "$SANDBOX/b" commit -q -am b
  # The requeue lands mid-merge: inside a merge strategy (where a `git merge` in the working tree runs it, and a
  # failed one puts back the stash it took first: razer-laptop, 2026-12-18, ar-10545), or just before a fast-forward.
  mkdir -p "$SANDBOX/bin"
  cat > "$SANDBOX/bin/requeue" <<EOF
#!/usr/bin/env bash
[ -e "$q/running/$n" ] || exit 0
{ sed -n '/^---\$/q;p' "$q/running/$n" | grep -v '^started:'; printf 'end_reason: provider\n'; sed -n '/^---\$/,\$p' "$q/running/$n"; } > "$q/queued/$n"
rm "$q/running/$n"
EOF
  printf '#!/usr/bin/env bash\n"%s/bin/requeue"\nexit 2\n' "$SANDBOX" > "$SANDBOX/bin/git-merge-requeue"
  local real; real=$(command -v git)
  printf '#!/usr/bin/env bash\ncase " $* " in *" merge "*" --ff-only "*) "%s/bin/requeue" ;; esac\nexec "%s" "$@"\n' "$SANDBOX" "$real" > "$SANDBOX/bin/git"
  chmod +x "$SANDBOX/bin/requeue" "$SANDBOX/bin/git-merge-requeue" "$SANDBOX/bin/git"
  git -C "$SANDBOX/b" config pull.twohead requeue
  PATH="$SANDBOX/bin:$PATH" run on b --now
  assert_equal "$(cd "$q" && ls queued running | grep -c ar-10545)" 1
  grep -qx 'end_reason: provider' "$q/queued/$n"
  assert_success
  assert_equal "$(show "$ORIGIN" queue/other.md)" "state: a"
}

@test "an origin with unrelated history stops the sync like a conflict, never a silent retry" {
  peer b
  local other="$SANDBOX/other"
  git init -q -b master "$other"
  echo x > "$other/x.md"
  git -C "$other" add -A && git -C "$other" commit -q -m other
  git init -q --bare -b master "$R/other.git"
  git -C "$other" push -q "$R/other.git" master
  conf "$R/other.git"
  echo 'state: b' > "$SANDBOX/b/queue/item.md"
  run on b
  assert_failure
  assert_output --partial "merging origin conflicts in (git merge-tree exit"
  [ -f "$SANDBOX/b/.sync/conflict" ]
}

@test "a retry on a moved pair keeps the conflict file's first time, so the page says when it stuck" {
  peer b
  local other="$SANDBOX/other"
  git init -q -b master "$other"
  echo x > "$other/x.md"
  git -C "$other" add -A && git -C "$other" commit -q -m other
  git init -q --bare -b master "$R/other.git"
  git -C "$other" push -q "$R/other.git" master
  conf "$R/other.git"
  echo 'state: b' > "$SANDBOX/b/queue/item.md"
  run on b
  assert_failure
  touch -d '2026-12-01 09:58:00' "$SANDBOX/b/.sync/conflict"
  # A new local commit moves the pair, so the next sync rewrites the file.
  echo 'state: b2' > "$SANDBOX/b/queue/item.md"
  git -C "$SANDBOX/b" commit -q -am b2
  run on b
  assert_failure
  assert_equal "$(git -C "$SANDBOX/b" rev-parse HEAD) $(git -C "$SANDBOX/b" rev-parse origin/master)" "$(cat "$SANDBOX/b/.sync/conflict")"
  assert_equal "$(date -r "$SANDBOX/b/.sync/conflict" '+%Y-%m-%d %H:%M')" "2026-12-01 09:58"
  [ ! -e "$SANDBOX/b/.sync/conflict.new" ]
}

@test "a merge being resolved by hand is left alone: no sync stages its conflicted files" {
  peer a; peer b
  echo 'state: a' > "$SANDBOX/a/queue/item.md"
  echo 'state: b' > "$SANDBOX/b/queue/item.md"
  on a --now
  run on b --now
  assert_failure
  run git -C "$SANDBOX/b" merge origin/master
  assert_failure
  echo 'state: new' > "$SANDBOX/b/queue/other.md"
  run on b --now
  assert_failure
  assert_output --partial "a merge is in progress"
  assert_equal "$(git -C "$SANDBOX/b" diff --name-only --diff-filter=U)" "queue/item.md"
  git -C "$SANDBOX/b" rev-parse -q --verify MERGE_HEAD
  grep -q '^<<<<<<<' "$SANDBOX/b/queue/item.md"
  echo 'state: ab' > "$SANDBOX/b/queue/item.md"
  git -C "$SANDBOX/b" add queue/item.md && git -C "$SANDBOX/b" commit -q --no-edit
  run on b
  assert_success
  assert_output --partial "COMPLETE: origin at"
  assert_equal "$(show "$ORIGIN" queue/item.md)" "state: ab"
  assert_equal "$(show "$ORIGIN" queue/other.md)" "state: new"
}

@test "with origin down the write lands on backup's snapshot, and the next sync carries it to origin" {
  peer a
  local master; master=$(tip "$BACKUP")
  mv "$ORIGIN" "$R/origin.down"
  echo 'state: done' > "$SANDBOX/a/queue/item.md"
  run on a --now
  assert_success
  assert_output --partial "BACKUP: origin unreachable"
  assert_equal "$(on_snap "$BACKUP" queue/item.md)" "state: done"
  assert_equal "$(tip "$BACKUP")" "$master"
  mv "$R/origin.down" "$ORIGIN"
  run on a
  assert_success
  assert_output --partial "COMPLETE"
  assert_equal "$(show "$ORIGIN" queue/item.md)" "state: done"
}

@test "with no remote reachable the write stays committed and the next sync pushes it" {
  peer a
  mv "$ORIGIN" "$R/origin.down"; mv "$BACKUP" "$R/backup.down"
  echo 'state: done' > "$SANDBOX/a/queue/item.md"
  run on a --now
  assert_success
  assert_output --partial "SKIP: no remote reachable"
  assert_output --partial "1 commit(s) kept"
  mv "$R/origin.down" "$ORIGIN"; mv "$R/backup.down" "$BACKUP"
  run on a
  assert_success
  assert_output --partial "COMPLETE"
  assert_equal "$(show "$ORIGIN" queue/item.md)" "state: done"
}

@test "--now pushes only the coordination paths; the timer's pass takes the rest" {
  peer a
  echo 'state: done' > "$SANDBOX/a/queue/item.md"
  echo '{"x":1}' > "$SANDBOX/a/bench/progress.jsonl"
  run on a --now
  assert_success
  assert_equal "$(show "$ORIGIN" queue/item.md)" "state: done"
  run git -C "$ORIGIN" cat-file -e master:bench/progress.jsonl
  assert_failure
  run on a --bulk
  assert_success
  assert_equal "$(show "$ORIGIN" bench/progress.jsonl)" '{"x":1}'
}

@test "a close and its plan tick reach the other machines in one --now push (ar-10505)" {
  # plans/ waited for the 15-minute pass, so a peer read a phase closed minutes before with its box still open.
  peer a
  mkdir -p "$SANDBOX/a/plans/_live"
  printf '## Phases\n- [ ] P1 one\n' > "$SANDBOX/a/plans/_live/p.md"
  run on a
  assert_success
  close_item a ok
  sed -i 's/^- \[ \] P1 one/- [x] P1 one (o\/r#1)/' "$SANDBOX/a/plans/_live/p.md"
  run on a --now
  assert_success
  assert_equal "$(show "$ORIGIN" plans/_live/p.md)" $'## Phases\n- [x] P1 one (o/r#1)'
  run git -C "$ORIGIN" log --format=%H -1 master -- plans/_live/p.md
  tick=$output
  run git -C "$ORIGIN" log --format=%H -1 master -- queue/done
  assert_output "$tick"
}

@test "a hold set and released on one machine reaches the other with each --now push, with no bulk pass (ar-8390)" {
  peer a; peer b
  mkdir -p "$SANDBOX/a/holds"
  printf 'by: fleet-dispatch\nreason: pod docker\n' > "$SANDBOX/a/holds/arc-pod-docker"
  # A write in flight: agent-hold and fm_set write a temp beside the hold and rename it over.
  echo 'by: half' > "$SANDBOX/a/holds/.arc-pod-docker.Ab12Cd"
  run on a --now
  assert_success
  assert_equal "$(show "$ORIGIN" holds/arc-pod-docker)" "$(printf 'by: fleet-dispatch\nreason: pod docker')"
  run git -C "$ORIGIN" cat-file -e master:holds/.arc-pod-docker.Ab12Cd
  assert_failure
  rm "$SANDBOX/a/holds/.arc-pod-docker.Ab12Cd"
  # b is the lease holder: its own next write hook pulls what a pushed.
  echo 'state: queued' > "$SANDBOX/b/queue/one.md"
  run on b --now
  assert_success
  [ -f "$SANDBOX/b/holds/arc-pod-docker" ]
  rm "$SANDBOX/a/holds/arc-pod-docker"
  run on a --now
  assert_success
  run git -C "$ORIGIN" cat-file -e master:holds/arc-pod-docker
  assert_failure
  echo 'state: running' > "$SANDBOX/b/queue/one.md"
  run on b --now
  assert_success
  [ ! -e "$SANDBOX/b/holds/arc-pod-docker" ]
}

@test "the write hook does nothing when the coordination paths are clean" {
  peer a
  echo '{"x":1}' > "$SANDBOX/a/bench/progress.jsonl"
  run on a --now --bg
  assert_success
  assert_output ""
  run grep -c COMPLETE "$SANDBOX/a/.sync/sync.log"
  assert_output 0
  echo 'state: done' > "$SANDBOX/a/queue/item.md"
  run on a --now --bg
  assert_success
  assert_output ""
  assert_equal "$(show "$ORIGIN" queue/item.md)" "state: done"
}

@test "the clone's old remote is replaced by the conf's, so a dead house ingress costs nothing" {
  peer a
  # Negative control: an https remote that cannot resolve. Were it still used, origin would be
  # down and the write would only reach backup.
  git -C "$SANDBOX/a" remote set-url origin https://git.house.invalid/x/store.git
  echo 'state: done' > "$SANDBOX/a/queue/item.md"
  run on a --now
  assert_success
  assert_output --partial "COMPLETE"
  assert_equal "$(git -C "$SANDBOX/a" remote get-url origin)" "$ORIGIN"
  assert_equal "$(show "$ORIGIN" queue/item.md)" "state: done"
}

@test "agent-queue and agent-ask start the write hook only for the store's own state" {
  # Each arms it for a write verb alone (a read verb starts none: agent_queue_read_sync.bats,
  # agent_ask_read_sync.bats), so its calls here write to an id that does not exist: it dies, and the hook still runs as it exits.
  mkdir -p "$SANDBOX/bin"
  printf '#!/bin/sh\necho "$0 $*" >> "%s"\n' "$SANDBOX/hook.log" > "$SANDBOX/bin/store-sync"
  chmod +x "$SANDBOX/bin/store-sync"
  export AGENT_STORE_DIR="$HOME/.agent"
  mkdir -p "$HOME/.agent/queue"
  PATH="$SANDBOX/bin:$PATH" "$REPO_ROOT/.local/bin/agent-queue" set nosuch note=x >/dev/null 2>&1 || true
  PATH="$SANDBOX/bin:$PATH" "$REPO_ROOT/.local/bin/agent-ask" drop nosuch >/dev/null 2>&1 || true
  run cat "$SANDBOX/hook.log"
  assert_equal "${#lines[@]}" 2
  assert_line --index 0 --partial "store-sync --now --bg"
  : > "$SANDBOX/hook.log"
  mkdir -p "$SANDBOX/elsewhere/queue"
  AGENT_QUEUE_DIR="$SANDBOX/elsewhere/queue" PATH="$SANDBOX/bin:$PATH" "$REPO_ROOT/.local/bin/agent-queue" set nosuch note=x >/dev/null 2>&1 || true
  AGENT_ASK_ROOT="$SANDBOX/elsewhere/asks" PATH="$SANDBOX/bin:$PATH" "$REPO_ROOT/.local/bin/agent-ask" drop nosuch >/dev/null 2>&1 || true
  assert_equal "$(cat "$SANDBOX/hook.log")" ""
  # Run under the hook's own sync (AGENT_STORE_HOOK), neither starts another one (ar-4050).
  AGENT_STORE_HOOK=1 PATH="$SANDBOX/bin:$PATH" "$REPO_ROOT/.local/bin/agent-queue" set nosuch note=x >/dev/null 2>&1 || true
  AGENT_STORE_HOOK=1 PATH="$SANDBOX/bin:$PATH" "$REPO_ROOT/.local/bin/agent-ask" drop nosuch >/dev/null 2>&1 || true
  assert_equal "$(cat "$SANDBOX/hook.log")" ""
}

@test "in a service's cgroup the background sync gets its own scope, elsewhere a plain setsid (ar-4685)" {
  # In the runner's cgroup, a fork started after systemd's stop sweep (the EXIT hook of an agent-queue
  # the sweep TERMed) sat in flock -w unsignalled until the stop timeout SIGKILLed it and failed the
  # unit. The stubs log the detach and start nothing, so no sync runs behind the test.
  local det="$SANDBOX/detach.log" cg="$SANDBOX/cgroup"
  mkdir -p "$SANDBOX/bin"
  printf '#!/bin/sh\necho "systemd-run $*" >> "%s"\nexit "${STUB_RC:-0}"\n' "$det" > "$SANDBOX/bin/systemd-run"
  printf '#!/bin/sh\necho "setsid $*" >> "%s"\n' "$det" > "$SANDBOX/bin/setsid"
  chmod +x "$SANDBOX/bin/systemd-run" "$SANDBOX/bin/setsid"
  peer a
  echo 'state: done' > "$SANDBOX/a/queue/item.md"
  fork_sync() { STORE_SYNC_CGROUP="$cg" STORE_SYNC_FG=0 PATH="$SANDBOX/bin:$PATH" on a --now --bg; }

  echo '0::/user.slice/user-1000.slice/user@1000.service/app.slice/agentctl@comms.service' > "$cg"
  run fork_sync
  assert_success
  run cat "$det"
  assert_equal "${#lines[@]}" 1
  assert_line --index 0 --regexp "^systemd-run --user --scope --expand-environment=no --quiet --collect setsid -f .*store-sync --store [a-z]+ --now --paced$"

  # A session a unit's tmux spawned carries INVOCATION_ID but lives in its own scope.
  : > "$det"
  echo '0::/user.slice/user-1000.slice/user@1000.service/app.slice/tmux-spawn-1.scope' > "$cg"
  INVOCATION_ID=abc run fork_sync
  run cat "$det"
  assert_equal "${#lines[@]}" 1
  assert_line --index 0 --regexp "^setsid -f .*store-sync --store [a-z]+ --now --paced$"

  # No user bus: the sync still forks, and the log says it runs in the service's cgroup.
  : > "$det"
  echo '0::/system.slice/some.service' > "$cg"
  STUB_RC=1 run fork_sync
  run cat "$det"
  assert_equal "${#lines[@]}" 2
  assert_line --index 0 --regexp "^systemd-run "
  assert_line --index 1 --regexp "^setsid -f .*store-sync --store [a-z]+ --now --paced$"
  run grep -c "WARN: systemd-run gave the background sync no scope; it runs in /system.slice/some.service" "$SANDBOX/a/.sync/sync.log"
  assert_output 1
}

@test "a store-sync that writes the queue or the asks runs once per write, never starting itself again (ar-4241)" {
  # The loop a bats fixture's stub made (ar-4050, ar-4241): a sync that calls agent-queue started the
  # hook again, and ~300 to ~2,000 processes outlived their run. The stub calls its writer back on
  # every run; the cap of 5 turns a regression into a count of 5, not a hang.
  export AGENT_STORE_DIR="$HOME/.agent"
  mkdir -p "$HOME/.agent/queue" "$SANDBOX/bin"
  cat > "$SANDBOX/bin/store-sync" <<EOF
#!/usr/bin/env bash
echo "\$*" >> "$SANDBOX/hook.log"
[ "\$(wc -l < "$SANDBOX/hook.log")" -ge 5 ] || "\$WRITER" \$WRITE_ARGS >/dev/null 2>&1
EOF
  chmod +x "$SANDBOX/bin/store-sync"
  # Each writer by a verb that arms its hook: neither list does (agent_queue_read_sync.bats, agent_ask_read_sync.bats).
  for w in agent-queue agent-ask; do
    : > "$SANDBOX/hook.log"
    if [ "$w" = agent-queue ]; then WRITE_ARGS="set nosuch note=x"; else WRITE_ARGS="drop nosuch"; fi
    export WRITE_ARGS
    # shellcheck disable=SC2086 # WRITE_ARGS is a word list
    WRITER="$REPO_ROOT/.local/bin/$w" PATH="$SANDBOX/bin:$PATH" "$REPO_ROOT/.local/bin/$w" $WRITE_ARGS >/dev/null 2>&1 || true
    run cat "$SANDBOX/hook.log"
    assert_equal "$w ${#lines[@]}" "$w 1"
    assert_line --index 0 "--now --bg"
  done
}

@test "the background sync drops its caller's descriptors, so it holds no caller's lock" {
  # The fork waits up to LOCK_WAIT_S on the sync lock: an inherited agent-queue fd 8 held every queue
  # write behind it (2026-11-18, agent-land's record refused while a long sync ran).
  peer a
  echo 'state: done' > "$SANDBOX/a/queue/item.md"
  mkdir -p "$SANDBOX/a/.sync"
  exec 7>"$SANDBOX/a/.sync/lock"
  flock 7
  ( flock 8 && STORE_SYNC_FG=0 on a --now --bg ) 8>"$SANDBOX/caller.lock"
  run flock -n "$SANDBOX/caller.lock" true
  # Leave the fork nothing to push, so it exits once it has the lock.
  git -C "$SANDBOX/a" checkout -q -- queue/item.md
  exec 7>&-
  assert_success
}

@test "a --now sync that finds another one waiting leaves its write to that one (ar-3191)" {
  # The waiter commits only once it holds the lock, so it carries this write; a second waiter would
  # only queue behind it, and 500+ of them SKIPped at 300s.
  peer a
  local before; before=$(tip "$ORIGIN")
  echo 'state: done' > "$SANDBOX/a/queue/item.md"
  mkdir -p "$SANDBOX/a/.sync"
  exec 7>"$SANDBOX/a/.sync/lock" 6>"$SANDBOX/a/.sync/now-wait"
  flock 7
  flock 6
  run on a --now
  assert_success
  assert_equal "$(tip "$ORIGIN")" "$before"
  # Negative control: with no sync waiting or running, the same write goes out at once and leaves
  # now-wait free for the next writer.
  exec 6>&- 7>&-
  run on a --now
  assert_success
  assert_equal "$(show "$ORIGIN" queue/item.md)" 'state: done'
  run flock -n "$SANDBOX/a/.sync/now-wait" true
  assert_success
}

@test "a bulk pass that finds the lock busy leaves its paths to the next --now sync (ar-8782)" {
  # flock keeps no turn order: on 2026-12-08 every 15-minute pass lost the lock to 80 s --now syncs,
  # and the paths outside NOW_PATHS sat uncommitted for an hour.
  peer a
  mkdir -p "$SANDBOX/a/shepherd" "$SANDBOX/a/.sync"
  echo 'bulk 1' > "$SANDBOX/a/shepherd/watch.log"
  echo 'state: done' > "$SANDBOX/a/queue/item.md"
  # Negative control: with no bulk pass waiting, a --now sync leaves a bulk path uncommitted.
  run on a --now
  assert_success
  assert_equal "$(show "$ORIGIN" queue/item.md)" 'state: done'
  run show "$ORIGIN" shepherd/watch.log
  assert_failure
  exec 7>"$SANDBOX/a/.sync/lock"
  flock 7
  # A plain sync that finds the lock busy asks for no turn: only the bulk pass carries the bulk paths (ar-12658).
  STORE_SYNC_LOCK_WAIT_S=1 run on a
  assert_success
  assert [ ! -e "$SANDBOX/a/.sync/bulk-want" ]
  STORE_SYNC_LOCK_WAIT_S=1 run on a --bulk
  assert_success
  assert_output --partial "the first sync through it carries this pass's paths"
  assert [ -e "$SANDBOX/a/.sync/bulk-want" ]
  exec 7>&-
  echo 'state: review' > "$SANDBOX/a/queue/item.md"
  run on a --now
  assert_success
  assert_equal "$(show "$ORIGIN" shepherd/watch.log)" 'bulk 1'
  assert_equal "$(show "$ORIGIN" queue/item.md)" 'state: review'
  assert [ ! -e "$SANDBOX/a/.sync/bulk-want" ]
  # A bulk pass that gets the lock takes its own request, so the next --now stays narrow.
  echo 'bulk 2' > "$SANDBOX/a/shepherd/watch.log"
  : > "$SANDBOX/a/.sync/bulk-want"
  run on a --bulk
  assert_success
  assert [ ! -e "$SANDBOX/a/.sync/bulk-want" ]
  echo 'bulk 3' > "$SANDBOX/a/shepherd/watch.log"
  echo 'state: done' > "$SANDBOX/a/queue/item.md"
  run on a --now
  assert_success
  assert_equal "$(show "$ORIGIN" shepherd/watch.log)" 'bulk 2'
}

@test "a full sync pushes its write though a --now one waits, so a caller that needs origin to hold it gets it (ar-3439)" {
  # fleet-dispatch's worker start pushes this way before the worker pulls: its --now push returned at
  # once behind a waiter, the worker pulled a stale queued copy, and its session's move conflicted.
  peer a
  echo 'state: running' > "$SANDBOX/a/queue/item.md"
  mkdir -p "$SANDBOX/a/.sync"
  local before; before=$(tip "$ORIGIN")
  exec 6>"$SANDBOX/a/.sync/now-wait"
  flock 6
  # Negative control: the --now push the start used returns with origin unchanged.
  run on a --now
  assert_success
  assert_equal "$(tip "$ORIGIN")" "$before"
  run on a
  exec 6>&-
  assert_success
  assert_equal "$(show "$ORIGIN" queue/item.md)" 'state: running'
}

@test "fresh pulls an item origin moved before a transition, and costs a fetch when origin left it alone (ar-3439)" {
  # The dispatcher started an item on one host; a worker still holding the queued copy claimed it 12s
  # after origin had the start, and that second start went to lost/ (2026-12-03).
  peer a
  peer b
  mkdir -p "$SANDBOX/a/queue/queued"
  printf 'slug: x\n---\ntask\n' > "$SANDBOX/a/queue/queued/20261203-103536-x.md"
  printf 'slug: p1-x\n---\ntask\n' > "$SANDBOX/a/queue/queued/20261203-103536-p1-x.md"
  on a
  on b
  mkdir -p "$SANDBOX/a/queue/running"
  mv "$SANDBOX/a/queue/queued/20261203-103536-x.md" "$SANDBOX/a/queue/running/"
  on a
  # Negative control: another item (its slug ending in this one's) leaves b's copy as it was, merging nothing.
  local head; head=$(git -C "$SANDBOX/b" rev-parse HEAD)
  run on b fresh p1-x
  assert_success
  assert_equal "$(git -C "$SANDBOX/b" rev-parse HEAD)" "$head"
  assert [ -f "$SANDBOX/b/queue/queued/20261203-103536-x.md" ]
  run on b fresh x
  assert_success
  assert [ -f "$SANDBOX/b/queue/running/20261203-103536-x.md" ]
  assert [ ! -e "$SANDBOX/b/queue/queued/20261203-103536-x.md" ]
  # Already current: nothing to merge, so no sync runs.
  local n; n=$(grep -c COMPLETE "$SANDBOX/b/.sync/sync.log")
  run on b fresh x
  assert_success
  assert_equal "$(grep -c COMPLETE "$SANDBOX/b/.sync/sync.log")" "$n"
  # A second finish on one day is named <stamp>-<slug>-2.md: its slug: header, not its name, says whose it is.
  mkdir -p "$SANDBOX/a/queue/done/2026-12-03"
  printf 'slug: x\n---\ntask\n' > "$SANDBOX/a/queue/done/2026-12-03/20261203-103536-x-2.md"
  on a
  run on b fresh x
  assert_success
  assert [ -f "$SANDBOX/b/queue/done/2026-12-03/20261203-103536-x-2.md" ]
}

@test "fresh with no slug: origin in HEAD costs a fetch, origin ahead merges it with the backup push left out, origin gone fails (ar-8263)" {
  peer a
  peer b
  on a >/dev/null; on b >/dev/null
  # Negative control: backup refuses every push, as GitHub did the 160 MB bundles (2026-12-08).
  printf '#!/bin/sh\necho try >> "%s"\nexit 1\n' "$R/backup-tries" > "$BACKUP/hooks/pre-receive"
  chmod +x "$BACKUP/hooks/pre-receive"
  mkdir -p "$SANDBOX/a/queue/queued"
  printf 'slug: x\n---\ntask\n' > "$SANDBOX/a/queue/queued/20261208-100000-x.md"
  on a >/dev/null
  assert [ -f "$R/backup-tries" ]
  local tries n; tries=$(wc -l < "$R/backup-tries")
  # b is behind origin: the sync merges it, and never pushes to backup.
  n=$(grep -c COMPLETE "$SANDBOX/b/.sync/sync.log")
  run on b fresh
  assert_success
  assert [ -f "$SANDBOX/b/queue/queued/20261208-100000-x.md" ]
  assert_equal "$(wc -l < "$R/backup-tries")" "$tries"
  assert_equal "$(grep -c COMPLETE "$SANDBOX/b/.sync/sync.log")" $((n + 1))
  run grep 'COMPLETE.*backup left to the timer' "$SANDBOX/b/.sync/sync.log"
  assert_success
  assert [ ! -e "$SANDBOX/b/.sync/backup-failures" ]
  # b now holds origin: the next one costs the fetch alone, no sync.
  run on b fresh
  assert_success
  assert_equal "$(grep -c COMPLETE "$SANDBOX/b/.sync/sync.log")" $((n + 1))
  assert_equal "$(git -C "$SANDBOX/b" for-each-ref refs/store-sync | wc -l)" 0
  # Origin gone: nothing says this clone is current.
  mv "$ORIGIN" "$R/origin.down"
  run on b fresh
  assert_failure
  mv "$R/origin.down" "$ORIGIN"
}

@test "fresh with no slug fails on a clone that never joined, and on the notes store pulls what origin holds (ar-8263)" {
  git clone -q "$ORIGIN" "$SANDBOX/lone"
  run on lone fresh
  assert_failure
  notes_clone n; notes_clone m
  echo 'from m' > "$SANDBOX/m/today.md"
  notes_on m >/dev/null
  run notes_on n fresh
  assert_success
  assert_equal "$(cat "$SANDBOX/n/today.md")" "from m"
  run notes_on n fresh slug
  assert_failure
}

@test "agent-queue reads origin before a transition of the store's own items, never before a read it can answer (ar-3439)" {
  mkdir -p "$SANDBOX/bin"
  printf '#!/bin/sh\necho "$*" >> "%s"\n' "$SANDBOX/hook.log" > "$SANDBOX/bin/store-sync"
  chmod +x "$SANDBOX/bin/store-sync"
  export AGENT_STORE_DIR="$HOME/.agent"
  mkdir -p "$HOME/.agent/queue"
  local v
  for v in claim drop return move requeue handoff start reopen restore; do
    PATH="$SANDBOX/bin:$PATH" "$REPO_ROOT/.local/bin/agent-queue" "$v" some-item >/dev/null 2>&1 || true
    run grep -cx "fresh some-item" "$SANDBOX/hook.log"
    assert_output 1
    : > "$SANDBOX/hook.log"
  done
  # A show that finds the item here answers from this clone; only a miss reads origin (agent_queue_read_sync.bats, ar-8035).
  mkdir -p "$HOME/.agent/queue/queued"
  printf 'slug: some-item\nproject: dotfiles\nmode: oneshot\npriority: normal\nfrom: human\nagent: claude\nqueued: 2026-12-07T20:00:00Z\n---\ntask\n' > "$HOME/.agent/queue/queued/20261207-120000-some-item.md"
  PATH="$SANDBOX/bin:$PATH" "$REPO_ROOT/.local/bin/agent-queue" show some-item >/dev/null 2>&1 || true
  PATH="$SANDBOX/bin:$PATH" "$REPO_ROOT/.local/bin/agent-queue" move --help >/dev/null 2>&1 || true
  run grep -c fresh "$SANDBOX/hook.log"
  assert_output 0
  mkdir -p "$SANDBOX/elsewhere/queue"
  AGENT_QUEUE_DIR="$SANDBOX/elsewhere/queue" PATH="$SANDBOX/bin:$PATH" "$REPO_ROOT/.local/bin/agent-queue" move some-item running >/dev/null 2>&1 || true
  AGENT_STORE_HOOK=1 PATH="$SANDBOX/bin:$PATH" "$REPO_ROOT/.local/bin/agent-queue" move some-item running >/dev/null 2>&1 || true
  run grep -c fresh "$SANDBOX/hook.log"
  assert_output 0
}

@test "the deploy key goes to ssh as one word, even from a path with a space" {
  mkdir -p "$SANDBOX/bin"
  printf '#!/bin/sh\nprintf "%%s\\n" "$@" > "%s"\nexit 255\n' "$SANDBOX/ssh.args" > "$SANDBOX/bin/ssh"
  chmod +x "$SANDBOX/bin/ssh"
  peer a
  touch "$SANDBOX/id key"
  conf "ssh://git@forge.invalid:2222/x/store.git"
  echo 'state: done' > "$SANDBOX/a/queue/item.md"
  STORE_SYNC_SSH_KEY="$SANDBOX/id key" PATH="$SANDBOX/bin:$PATH" run on a --now
  assert_success
  assert_output --partial "BACKUP: origin unreachable"
  run cat "$SANDBOX/ssh.args"
  assert_line "$SANDBOX/id key"
  assert_line IdentitiesOnly=yes
  assert_line ControlMaster=auto
  assert_line --regexp "^ControlPath=$XDG_RUNTIME_DIR/store-ssh-"
}

# A master answers with the key that opened it, and a Forgejo deploy key opens one repo: the notes store's fetch
# through the agent key's master was refused, and every dispatch fill held from 2026-12-15 20:40. So each key gets
# its own shared connection, and the same key keeps sharing one.
@test "two deploy keys never share one ssh connection; one key keeps its own" {
  mkdir -p "$SANDBOX/bin"
  printf '#!/bin/sh\nprintf "%%s\\n" "$@" > "%s"\nexit 255\n' "$SANDBOX/ssh.args" > "$SANDBOX/bin/ssh"
  chmod +x "$SANDBOX/bin/ssh"
  peer a
  touch "$SANDBOX/id_agent" "$SANDBOX/id_notes"
  conf "ssh://git@forge.invalid:2222/x/store.git"
  echo 'state: done' > "$SANDBOX/a/queue/item.md"
  local p1 p2 p3
  STORE_SYNC_SSH_KEY="$SANDBOX/id_agent" PATH="$SANDBOX/bin:$PATH" on a --now >/dev/null 2>&1 || true
  p1=$(grep '^ControlPath=' "$SANDBOX/ssh.args")
  echo 'state: notes' > "$SANDBOX/a/queue/item.md"
  STORE_SYNC_SSH_KEY="$SANDBOX/id_notes" PATH="$SANDBOX/bin:$PATH" on a --now >/dev/null 2>&1 || true
  p2=$(grep '^ControlPath=' "$SANDBOX/ssh.args")
  echo 'state: agent' > "$SANDBOX/a/queue/item.md"
  STORE_SYNC_SSH_KEY="$SANDBOX/id_agent" PATH="$SANDBOX/bin:$PATH" on a --now >/dev/null 2>&1 || true
  p3=$(grep '^ControlPath=' "$SANDBOX/ssh.args")
  [ -n "$p1" ] && [ -n "$p2" ]
  [ "$p1" != "$p2" ]
  assert_equal "$p3" "$p1"
}

# A shared connection's socket needs a dir only this user writes: with no XDG_RUNTIME_DIR, /tmp would be the
# only place, so each call connects on its own (ar-9667).
@test "with no runtime dir, a store call keeps its ssh connection to itself" {
  mkdir -p "$SANDBOX/bin"
  printf '#!/bin/sh\nprintf "%%s\\n" "$@" > "%s"\nexit 255\n' "$SANDBOX/ssh.args" > "$SANDBOX/bin/ssh"
  chmod +x "$SANDBOX/bin/ssh"
  peer a
  conf "ssh://git@forge.invalid:2222/x/store.git"
  echo 'state: done' > "$SANDBOX/a/queue/item.md"
  XDG_RUNTIME_DIR='' PATH="$SANDBOX/bin:$PATH" run on a --now
  assert_success
  run cat "$SANDBOX/ssh.args"
  assert_line BatchMode=yes
  refute_line ControlMaster=auto
}

@test "a join whose origin clone fails reports the clone's real error and leaves no partial store" {
  # Origin answers (a real clone of it would work), but cloning it fails with an invalid pack. backup is
  # never cloned, as its snapshot lineage is not origin's history (ar-10056).
  local real; real=$(command -v git)
  mkdir -p "$SANDBOX/bin"
  cat > "$SANDBOX/bin/git" <<SH
#!/bin/bash
for a; do
  if [ "\$a" = clone ]; then
    for u; do
      [ "\$u" = "$ORIGIN" ] && { echo 'fatal: invalid index-pack output' >&2; exit 128; }
    done
  fi
done
exec "$real" "\$@"
SH
  chmod +x "$SANDBOX/bin/git"
  PATH="$SANDBOX/bin:$PATH" run on new join
  assert_failure
  assert_output --partial "fatal: invalid index-pack output"
  refute_output --partial "origin unreachable"
  [ ! -e "$SANDBOX/new" ]
}

@test "the notes store syncs with no join and logs where notes doctor reads it" {
  notes_clone n
  echo 'a note' > "$SANDBOX/n/today.md"
  run notes_on n
  assert_success
  assert_output --partial "COMPLETE: origin at"
  assert_equal "$(show "$ORIGIN" today.md)" "a note"
  assert_equal "$(snap "$BACKUP")" "$(master_tree "$ORIGIN")"
  grep -q COMPLETE "$SANDBOX/home-n/.local/state/notes-sync/sync.log"
  [ ! -e "$SANDBOX/n/.sync" ]
  run notes_on n join
  assert_failure
  assert_output --partial "has no join"
}

@test "a notes conflict keeps the local commit and pages once, not on every retry" {
  notes_clone a; notes_clone b
  echo 'from a' > "$SANDBOX/a/today.md"
  echo 'from b' > "$SANDBOX/b/today.md"
  notes_on a >/dev/null
  run notes_on b
  assert_failure
  assert_output --partial "conflicts in today.md"
  assert_equal "$(git -C "$SANDBOX/b" show HEAD:today.md)" "from b"
  assert_equal "$(show "$ORIGIN" today.md)" "from a"
  assert_equal "$(pages)" 1
  run notes_on b
  assert_failure
  assert_equal "$(pages)" 1
}

@test "two hosts' renders of a generated status page merge with no conflict, keeping the local copy" {
  notes_clone a; notes_clone b
  mkdir -p "$SANDBOX/a/status" "$SANDBOX/b/status"
  printf -- '---\nid: status-inbox\ngenerated: true\n---\n\n# Inbox\n\nfrom a\n' > "$SANDBOX/a/status/inbox.md"
  printf -- '---\nid: status-inbox\ngenerated: true\n---\n\n# Inbox\n\nfrom b\n' > "$SANDBOX/b/status/inbox.md"
  echo 'b note' > "$SANDBOX/b/today.md"
  notes_on a >/dev/null
  run notes_on b
  assert_success
  assert_equal "$(show "$ORIGIN" today.md)" "b note"
  grep -q 'from b' "$SANDBOX/b/status/inbox.md"
  assert_equal "$(pages)" 0
}

@test "a clone on another branch syncs nothing" {
  notes_clone n
  git -C "$SANDBOX/n" checkout -q -b side
  echo 'on side' > "$SANDBOX/n/today.md"
  run notes_on n
  assert_failure
  assert_output --partial "is on side, not master; nothing synced"
  run git -C "$ORIGIN" show master:today.md
  assert_failure
}

@test "an index.lock a killed git left over 10 minutes ago is removed, and the write lands" {
  command -v fuser >/dev/null || skip "no fuser"
  peer a
  echo 'state: done' > "$SANDBOX/a/queue/item.md"
  : > "$SANDBOX/a/.git/index.lock"
  touch -d '20 minutes ago' "$SANDBOX/a/.git/index.lock"
  run on a
  assert_success
  assert_output --partial "WARN: removed $SANDBOX/a/.git/index.lock"
  assert_output --partial "COMPLETE: origin at"
  [ ! -e "$SANDBOX/a/.git/index.lock" ]
  assert_equal "$(show "$ORIGIN" queue/item.md)" "state: done"
}

@test "ref locks a crash left mid-commit or mid-fetch are removed, and the write lands (ar-2940)" {
  command -v fuser >/dev/null || skip "no fuser"
  peer a
  local lk locks=("$SANDBOX/a/.git/HEAD.lock" "$SANDBOX/a/.git/refs/heads/master.lock"
    "$SANDBOX/a/.git/refs/remotes/origin/master.lock")
  echo 'state: done' > "$SANDBOX/a/queue/item.md"
  for lk in "${locks[@]}"; do
    git -C "$SANDBOX/a" rev-parse HEAD > "$lk"
    touch -d '20 minutes ago' "$lk"
  done
  run on a
  assert_success
  for lk in "${locks[@]}"; do
    assert_output --partial "WARN: removed $lk"
    [ ! -e "$lk" ]
  done
  assert_equal "$(show "$ORIGIN" queue/item.md)" "state: done"
}

@test "a maintenance.lock a killed gc left is removed, so auto gc can run again; a held one stays (ar-10933)" {
  command -v fuser >/dev/null || skip "no fuser"
  peer a
  local lk="$SANDBOX/a/.git/objects/maintenance.lock" fd
  exec {fd}>"$lk"
  touch -d '20 minutes ago' "$lk"
  run on a
  exec {fd}>&-
  refute_output --partial "removed $lk"
  [ -e "$lk" ]
  touch -d '20 minutes ago' "$lk"
  run on a
  assert_success
  assert_output --partial "WARN: removed $lk"
  [ ! -e "$lk" ]
}

@test "no git that can start a detached gc inherits the sync lock, so a long gc never blocks the next sync (ar-10933)" {
  peer a
  local real; real=$(command -v git)
  mkdir -p "$SANDBOX/shim"
  cat > "$SANDBOX/shim/git" <<EOF
#!/usr/bin/env bash
for w in "\$@"; do case "\$w" in fetch|commit|push) verb=\$w; break ;; esac; done
if [ -n "\${verb-}" ]; then
  echo "\$verb" >> "$SANDBOX/verbs"
  for fd in /proc/\$\$/fd/*; do
    case "\$(readlink "\$fd")" in */.sync/lock|*/.sync/now-wait) echo "\$verb \$fd" >> "$SANDBOX/leaks" ;; esac
  done
fi
exec "$real" "\$@"
EOF
  chmod +x "$SANDBOX/shim/git"
  echo 'state: done' > "$SANDBOX/a/queue/item.md"
  PATH="$SANDBOX/shim:$PATH" run on a
  assert_success
  assert_equal "$(sort -u "$SANDBOX/verbs" | paste -sd' ')" "commit fetch push"
  [ ! -e "$SANDBOX/leaks" ] || fail "holds a sync lock fd: $(sort -u "$SANDBOX/leaks")"
}

@test "no git a write's sync starts expires the reflog; the timer's pass does, under the sync lock (ar-11512)" {
  peer a
  local reflog="$SANDBOX/a/.git/logs/HEAD" old
  old=$(head -1 "$reflog" | sed -E 's/> [0-9]+ ([+-][0-9]{4})/> 1700000000 \1/')
  for _ in $(seq 150); do printf '%s\n' "$old"; done > "$reflog"
  echo 'state: done' > "$SANDBOX/a/queue/item.md"
  # git's auto maintenance in the foreground: what a commit, merge or fetch would start detached runs inside the sync.
  export GIT_CONFIG_COUNT=1 GIT_CONFIG_KEY_0=maintenance.autoDetach GIT_CONFIG_VALUE_0=false
  run on a --now
  assert_success
  assert_equal "$(show "$ORIGIN" queue/item.md)" "state: done"
  assert_equal "$(grep -c '> 1700000000 ' "$reflog")" 150
  run on a --bulk
  assert_success
  assert_equal "$(grep -c '> 1700000000 ' "$reflog")" 0
}

@test "the gc task a write's sync starts expires no reflog either, under maintenance.strategy=gc (ar-11512)" {
  peer a
  local reflog="$SANDBOX/a/.git/logs/HEAD" old i
  old=$(head -1 "$reflog" | sed -E 's/> [0-9]+ ([+-][0-9]{4})/> 1700000000 \1/')
  for _ in $(seq 150); do printf '%s\n' "$old"; done > "$reflog"
  mkdir -p "$SANDBOX/blobs"
  for i in $(seq 3000); do echo "$i" > "$SANDBOX/blobs/$i"; done
  ls -d "$SANDBOX"/blobs/* | git -C "$SANDBOX/a" hash-object -w --stdin-paths > /dev/null
  echo 'state: done' > "$SANDBOX/a/queue/item.md"
  # gc as the auto task, in the foreground, with a threshold these loose objects pass.
  export GIT_CONFIG_COUNT=3 GIT_CONFIG_KEY_0=maintenance.autoDetach GIT_CONFIG_VALUE_0=false \
    GIT_CONFIG_KEY_1=maintenance.strategy GIT_CONFIG_VALUE_1=gc GIT_CONFIG_KEY_2=gc.auto GIT_CONFIG_VALUE_2=1
  touch "$SANDBOX/before"
  run on a --now
  assert_success
  [ -n "$(find "$SANDBOX/a/.git/objects/pack" -name '*.pack' -newer "$SANDBOX/before")" ] || fail "gc wrote no pack, so it did not run"
  assert_equal "$(grep -c '> 1700000000 ' "$reflog")" 150
}

@test "a young branch ref lock stays, as a git may still be renaming it (ar-2940)" {
  peer a
  local lk="$SANDBOX/a/.git/refs/heads/master.lock"
  echo 'state: done' > "$SANDBOX/a/queue/item.md"
  git -C "$SANDBOX/a" rev-parse HEAD > "$lk"
  run on a
  assert_failure 3
  refute_output --partial "removed"
  [ -e "$lk" ]
  assert_equal "$(show "$ORIGIN" queue/item.md)" "state: open"
}

@test "a file that vanishes while git add walks the tree costs a retry, never the unit (ar-4583)" {
  peer a
  echo 'state: done' > "$SANDBOX/a/queue/item.md"
  add_shim 2
  PATH="$SANDBOX/shim:$PATH" run on a
  assert_success
  assert_equal "$(cat "$SANDBOX/adds")" 3
  assert_equal "$(show "$ORIGIN" queue/item.md)" "state: done"
}

@test "a git add that keeps failing still fails the unit with 3 (ar-4583)" {
  peer a
  echo 'state: done' > "$SANDBOX/a/queue/item.md"
  add_shim 99
  PATH="$SANDBOX/shim:$PATH" run on a
  assert_failure 3
  assert_output --partial "ERROR: could not commit ."
  assert_equal "$(cat "$SANDBOX/adds")" 3
}

@test "a held or young index.lock stays, and the commit it blocks fails the unit with 3" {
  peer a
  local lk="$SANDBOX/a/.git/index.lock" fd
  echo 'state: done' > "$SANDBOX/a/queue/item.md"
  # Negative control: an old lock a live process holds open is that process's, never removed.
  exec {fd}>"$lk"
  touch -d '20 minutes ago' "$lk"
  run on a
  exec {fd}>&-
  assert_failure 3
  assert_output --partial "ERROR: could not commit ."
  refute_output --partial "removed"
  [ -e "$lk" ]
  # A young lock is a git still at work.
  touch "$lk"
  run on a
  assert_failure 3
  refute_output --partial "removed"
  [ -e "$lk" ]
  assert_equal "$(show "$ORIGIN" queue/item.md)" "state: open"
}

@test "rotating the log keeps the newest COMPLETE line, so a flood of errors still reads stale" {
  peer a
  local log="$SANDBOX/a/.sync/sync.log" pad
  pad=$(printf '%01000d' 0)
  { echo "[2026-01-01 00:00:00] [h] COMPLETE: origin at abc1234 (backup at abc1234)"
    for _ in $(seq 1100); do echo "[2026-01-01 00:00:01] [h] ERROR: could not commit . $pad"; done; } > "$log"
  : > "$SANDBOX/a/.git/index.lock"
  echo 'state: done' > "$SANDBOX/a/queue/item.md"
  run on a
  assert_failure 3
  assert_equal "$(grep -c '\] COMPLETE:' "$log")" 1
  assert_equal "$(wc -l < "$log")" 1001
  run env AGENT_SYNC_LOG="$log" "$REPO_ROOT/.local/bin/store-sync-age"
  assert_failure
  assert_output --partial "store sync stale"
}

@test "rotating a log with a NUL run keeps the newest COMPLETE line and drops the NULs" {
  peer a
  local log="$SANDBOX/a/.sync/sync.log" pad
  pad=$(printf '%01000d' 0)
  { head -c 227 /dev/zero
    echo "[2026-01-01 00:00:00] [h] COMPLETE: origin at abc1234 (backup at abc1234)"
    for _ in $(seq 1050); do echo "[2026-01-01 00:00:01] [h] ERROR: could not commit . $pad"; done
    head -c 227 /dev/zero
    for _ in $(seq 50); do echo "[2026-01-01 00:00:02] [h] ERROR: could not commit . $pad"; done; } > "$log"
  : > "$SANDBOX/a/.git/index.lock"
  echo 'state: done' > "$SANDBOX/a/queue/item.md"
  run on a
  assert_failure 3
  assert_equal "$(grep -ac '\] COMPLETE:' "$log")" 1
  assert_equal "$(tr -cd '\0' < "$log" | wc -c)" 0
}

@test "an item closed ok with a merge on one machine and failed on another keeps the ok close, whichever syncs first (ar-4091)" {
  peer a; peer b
  close_item a ok
  close_item b failed
  on a --now
  run on b --now
  assert_success
  run show "$ORIGIN" queue/done/2026-11-20/x.md
  assert_line 'status: ok'
  assert_line 'merged: abc123'
  refute_line 'status: failed'
  refute_output --partial '<<<<<<<'
  # the other order: the failed close pushed first, the ok close merges over it
  peer c; peer d
  rm -rf "$SANDBOX/c/queue/done" "$SANDBOX/d/queue/done"
  mkdir -p "$SANDBOX/c/queue/done/2026-11-22" "$SANDBOX/d/queue/done/2026-11-22"
  printf 'slug: y\nstatus: failed\nnote: c\n---\n' > "$SANDBOX/c/queue/done/2026-11-22/y.md"
  printf 'slug: y\nstatus: ok\nnote: d\n---\n' > "$SANDBOX/d/queue/done/2026-11-22/y.md"
  on c --now
  run on d --now
  assert_success
  run show "$ORIGIN" queue/done/2026-11-22/y.md
  assert_line 'status: ok'
}
